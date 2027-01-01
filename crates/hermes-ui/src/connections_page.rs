//! Modern Hermes Desktop-parity Connections page: saved machines & gateways,
//! live auth status pills, connection testing, OAuth sign-in/sign-out,
//! collapsible Add/Edit editor (SSH + Remote URL), Hermes Cloud machines, and Web Access.

use gpui::{Context, FontWeight, SharedString, Window, div, prelude::*, px};
use hermes_gateway::connections::normalize_ws_from_origin;
use hermes_gateway::{ConnectionKind, RemoteAuthStatus, SavedConnection};
use hermes_theme::{FONT_DISPLAY, FONT_MONO, TYPE_BODY, TYPE_DISPLAY_SM, TYPE_META, to_hsla};
use serde_json::Value;

use crate::app_view::HermesAppView;
use crate::bridge::AppCommand;
use crate::primitives::{PortalIcon, TextInput, render_icon, render_smooth_spinner};
use crate::state::{ConnEditorKind, ConnectionBanner};

pub fn render_connections(
    view: &HermesAppView,
    window: &mut Window,
    cx: &mut Context<HermesAppView>,
) -> gpui::Div {
    let p = &view.state.palette;
    let hover = to_hsla(p.surface_hover);

    let (conn_label, conn_dot) = match &view.state.connection {
        ConnectionBanner::Connected => ("Connected", p.status_online),
        ConnectionBanner::Connecting | ConnectionBanner::Booting => ("Connecting…", p.badge_amber_ink),
        ConnectionBanner::Reconnecting { .. } => ("Reconnecting…", p.badge_amber_ink),
        ConnectionBanner::Degraded(_) | ConnectionBanner::Exhausted(_) => ("Offline", p.text_danger),
    };

    let header = div()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_start()
        .justify_between()
        .gap(px(12.0))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(10.0))
                        .child(
                            div()
                                .font_family(FONT_DISPLAY)
                                .text_size(hermes_theme::ui_px(TYPE_DISPLAY_SM))
                                .text_color(to_hsla(p.text_primary))
                                .child("CONNECTIONS"),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(5.0))
                                .px(px(8.0))
                                .py(px(2.0))
                                .rounded(px(999.0))
                                .bg(to_hsla(p.surface_machine))
                                .border_1()
                                .border_color(to_hsla(p.stroke_hairline))
                                .child(
                                    div()
                                        .w(px(6.0))
                                        .h(px(6.0))
                                        .rounded_full()
                                        .bg(to_hsla(conn_dot)),
                                )
                                .child(
                                    div()
                                        .text_size(hermes_theme::ui_px(10.5))
                                        .text_color(to_hsla(p.text_secondary))
                                        .child(conn_label),
                                ),
                        ),
                )
                .child(
                    div()
                        .text_size(hermes_theme::ui_px(TYPE_META))
                        .text_color(to_hsla(p.text_tertiary))
                        .child("Manage this PC, SSH hosts, remote Hermes gateways, Hermes Cloud machines, and auth."),
                ),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .child(
                    div()
                        .px(px(7.0))
                        .py(px(3.0))
                        .rounded(px(4.0))
                        .bg(to_hsla(p.surface_machine))
                        .border_1()
                        .border_color(to_hsla(p.stroke_hairline))
                        .text_size(hermes_theme::ui_px(10.5))
                        .text_color(to_hsla(p.text_quaternary))
                        .child(format!("Keyring: {}", hermes_host::credential_backend_name())),
                )
                .child(
                    div()
                        .id("conn-refresh-all")
                        .cursor_pointer()
                        .px(px(10.0))
                        .py(px(6.0))
                        .rounded(px(6.0))
                        .bg(to_hsla(p.surface_keycap))
                        .border_1()
                        .border_color(to_hsla(p.stroke_hairline))
                        .text_size(hermes_theme::ui_px(TYPE_META))
                        .text_color(to_hsla(p.text_secondary))
                        .hover(move |s| s.bg(hover))
                        .on_click(cx.listener(|this, _, _win, cx| {
                            this.refresh_connections_page(cx);
                        }))
                        .child("Refresh"),
                )
                .child(
                    div()
                        .id("conn-open-add")
                        .cursor_pointer()
                        .px(px(12.0))
                        .py(px(6.0))
                        .rounded(px(6.0))
                        .bg(to_hsla(p.surface_brand))
                        .text_size(hermes_theme::ui_px(TYPE_META))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(to_hsla(p.text_on_brand))
                        .on_click(cx.listener(|this, _, win, cx| {
                            if this.state.conn_editor_open && this.state.conn_editor_edit_id.is_none()
                            {
                                this.state.conn_editor_open = false;
                                cx.notify();
                            } else {
                                this.begin_add_connection(ConnEditorKind::RemoteUrl, win, cx);
                            }
                        }))
                        .child("+ Add connection"),
                ),
        );

    let mut page = div()
        .flex()
        .flex_col()
        .gap(px(16.0))
        .child(header);

    if let Some(msg) = &view.state.conn_status_msg {
        page = page.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .px(px(12.0))
                .py(px(8.0))
                .rounded(px(8.0))
                .bg(to_hsla(p.surface_brand_selected))
                .border_1()
                .border_color(to_hsla(p.stroke_brand))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(hermes_theme::ui_px(TYPE_META))
                        .text_color(to_hsla(p.text_brand))
                        .child(msg.clone()),
                )
                .child(
                    div()
                        .id("conn-status-dismiss")
                        .cursor_pointer()
                        .text_size(hermes_theme::ui_px(11.0))
                        .text_color(to_hsla(p.text_tertiary))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.state.conn_status_msg = None;
                            cx.notify();
                        }))
                        .child("×"),
                ),
        );
    }

    if view.state.conn_editor_open {
        page = page.child(render_connection_editor(view, window, cx));
    }

    page = page
        .child(render_saved_connections_card(view, cx))
        .child(render_cloud_machines_section(view, cx))
        .child(render_webapp_access_card(view, cx));

    page
}

fn render_saved_connections_card(
    view: &HermesAppView,
    cx: &mut Context<HermesAppView>,
) -> gpui::Div {
    let p = &view.state.palette;
    let hover = to_hsla(p.surface_hover);

    let mut card = div()
        .flex()
        .flex_col()
        .w_full()
        .rounded(px(10.0))
        .bg(to_hsla(p.surface_machine))
        .border_1()
        .border_color(to_hsla(p.stroke_hairline))
        .overflow_hidden();

    for (idx, conn) in view.state.connection_registry.connections.iter().enumerate() {
        let active = conn.id == view.state.connection_id;
        let is_local = conn.kind == ConnectionKind::Local;
        let is_cloud = conn.cloud_machine_id.is_some();
        let is_shared = conn.shared_id.is_some() || conn.id.starts_with("shared-");
        let is_oauth = conn.kind == ConnectionKind::RemoteUrl
            && conn.auth_mode.as_deref() == Some("oauth")
            && !is_cloud;
        let auth_status = view
            .state
            .conn_auth_status
            .get(&conn.id)
            .cloned()
            .unwrap_or_else(|| {
                let present = view
                    .state
                    .conn_has_saved_token
                    .get(&conn.id)
                    .copied()
                    .unwrap_or(false);
                hermes_gateway::inspect_connection_auth_status(conn, present)
            });
        let can_sign_out = matches!(
            auth_status,
            RemoteAuthStatus::OAuthSignedIn { .. }
                | RemoteAuthStatus::OAuthRefreshable { .. }
                | RemoteAuthStatus::TokenSaved
        );
        let is_testing = view.state.conn_testing_id.as_deref() == Some(conn.id.as_str());
        let test_res = view.state.conn_test_results.get(&conn.id).cloned();
        let confirm_rm = view.state.conn_confirm_remove_id.as_deref() == Some(conn.id.as_str());

        let (auth_bg, auth_fg) = match &auth_status {
            RemoteAuthStatus::OAuthSignedIn { .. } | RemoteAuthStatus::TokenSaved => {
                (p.surface_brand_selected, p.text_brand)
            }
            RemoteAuthStatus::OAuthRefreshable { .. } | RemoteAuthStatus::CloudManaged => {
                (p.surface_keycap, p.text_secondary)
            }
            RemoteAuthStatus::OAuthNeedsSignIn => (p.danger_tint, p.text_danger),
            RemoteAuthStatus::Local | RemoteAuthStatus::Ssh | RemoteAuthStatus::NoToken => {
                (p.surface_keycap, p.text_tertiary)
            }
        };

        let kind_icon = match conn.kind {
            ConnectionKind::Local => PortalIcon::Agents,
            ConnectionKind::Ssh => PortalIcon::Connections,
            ConnectionKind::RemoteUrl => PortalIcon::Connections,
        };
        let address = match conn.kind {
            ConnectionKind::Local => "Local multiplexed gateway (Win32 named pipe)".to_string(),
            ConnectionKind::Ssh => conn.ssh_summary(),
            ConnectionKind::RemoteUrl => conn
                .api_origin
                .clone()
                .or_else(|| conn.ws_url.clone())
                .unwrap_or_else(|| "Remote gateway".to_string()),
        };

        let c_test = conn.clone();
        let c_signin = conn.clone();
        let c_signout = conn.clone();
        let c_edit = conn.clone();
        let c_use = conn.clone();
        let c_del = conn.clone();
        let cid_rm = conn.id.clone();

        let mut badges = div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(5.0));
        if active {
            badges = badges.child(pill("Active", p.surface_brand_selected, p.text_brand));
        }
        if is_cloud {
            badges = badges.child(pill("Cloud", p.surface_keycap, p.text_secondary));
        }
        if is_shared {
            badges = badges.child(pill("Shared", p.surface_keycap, p.text_tertiary));
        }
        badges = badges.child(pill(&auth_status.label(), auth_bg, auth_fg));

        let mut right_actions = div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .justify_end()
            .gap(px(6.0))
            .flex_shrink_0();

        right_actions = right_actions.child(
            div()
                .id(SharedString::from(format!("conn-test-{idx}")))
                .cursor_pointer()
                .px(px(8.0))
                .py(px(4.0))
                .rounded(px(5.0))
                .bg(to_hsla(p.surface_keycap))
                .border_1()
                .border_color(to_hsla(p.stroke_hairline))
                .text_size(hermes_theme::ui_px(TYPE_META))
                .text_color(to_hsla(p.text_secondary))
                .hover(move |s| s.bg(hover))
                .on_click(cx.listener(move |this, _, _win, cx| {
                    this.test_connection(c_test.clone(), cx);
                }))
                .child(if is_testing { "Testing…" } else { "Test" }),
        );

        if is_oauth {
            let sign_label = if matches!(auth_status, RemoteAuthStatus::OAuthSignedIn { .. }) {
                "Re-sign in"
            } else {
                "Sign in"
            };
            right_actions = right_actions.child(
                div()
                    .id(SharedString::from(format!("conn-signin-{idx}")))
                    .cursor_pointer()
                    .px(px(9.0))
                    .py(px(4.0))
                    .rounded(px(5.0))
                    .bg(to_hsla(p.surface_keycap))
                    .border_1()
                    .border_color(to_hsla(p.stroke_brand))
                    .text_size(hermes_theme::ui_px(TYPE_META))
                    .text_color(to_hsla(p.text_brand))
                    .hover(move |s| s.bg(hover))
                    .on_click(cx.listener(move |this, _, _win, cx| {
                        this.sign_in_remote_gateway(c_signin.clone(), cx);
                    }))
                    .child(sign_label),
            );
        }

        if can_sign_out {
            right_actions = right_actions.child(
                div()
                    .id(SharedString::from(format!("conn-signout-{idx}")))
                    .cursor_pointer()
                    .px(px(8.0))
                    .py(px(4.0))
                    .rounded(px(5.0))
                    .bg(to_hsla(p.surface_keycap))
                    .border_1()
                    .border_color(to_hsla(p.stroke_hairline))
                    .text_size(hermes_theme::ui_px(TYPE_META))
                    .text_color(to_hsla(p.text_tertiary))
                    .hover(move |s| s.bg(hover))
                    .on_click(cx.listener(move |this, _, _win, cx| {
                        this.sign_out_remote_gateway(c_signout.clone(), cx);
                    }))
                    .child("Sign out"),
            );
        }

        if !is_local && !is_shared {
            right_actions = right_actions.child(
                div()
                    .id(SharedString::from(format!("conn-edit-{idx}")))
                    .cursor_pointer()
                    .px(px(8.0))
                    .py(px(4.0))
                    .rounded(px(5.0))
                    .bg(to_hsla(p.surface_keycap))
                    .border_1()
                    .border_color(to_hsla(p.stroke_hairline))
                    .text_size(hermes_theme::ui_px(TYPE_META))
                    .text_color(to_hsla(p.text_secondary))
                    .hover(move |s| s.bg(hover))
                    .on_click(cx.listener(move |this, _, win, cx| {
                        this.begin_edit_connection(c_edit.clone(), win, cx);
                    }))
                    .child("Edit"),
            );
        }

        right_actions = right_actions.child(
            div()
                .id(SharedString::from(format!("conn-use-{idx}")))
                .cursor_pointer()
                .px(px(10.0))
                .py(px(4.0))
                .rounded(px(5.0))
                .bg(to_hsla(if active {
                    p.surface_brand_selected
                } else {
                    p.surface_brand
                }))
                .border_1()
                .border_color(to_hsla(if active {
                    p.stroke_brand
                } else {
                    p.surface_brand
                }))
                .text_size(hermes_theme::ui_px(TYPE_META))
                .font_weight(FontWeight::MEDIUM)
                .text_color(to_hsla(if active {
                    p.text_brand
                } else {
                    p.text_on_brand
                }))
                .on_click(cx.listener(move |this, _, _win, cx| {
                    this.switch_connection(c_use.clone(), None, cx);
                }))
                .child(if active { "Active" } else { "Connect" }),
        );

        if !is_local {
            if confirm_rm {
                right_actions = right_actions
                    .child(
                        div()
                            .id(SharedString::from(format!("conn-del-yes-{idx}")))
                            .cursor_pointer()
                            .px(px(8.0))
                            .py(px(4.0))
                            .rounded(px(5.0))
                            .bg(to_hsla(p.danger_tint))
                            .text_size(hermes_theme::ui_px(TYPE_META))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(to_hsla(p.text_danger))
                            .on_click(cx.listener(move |this, _, _win, cx| {
                                this.state.conn_confirm_remove_id = None;
                                let _ = hermes_gateway::sign_out_remote_gateway(&c_del);
                                this.state
                                    .connection_registry
                                    .connections
                                    .retain(|c| c.id != c_del.id);
                                let _ = this.state.connection_registry.save();
                                this.state.refresh_saved_token_flags();
                                cx.notify();
                            }))
                            .child("Confirm"),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("conn-del-no-{idx}")))
                            .cursor_pointer()
                            .px(px(8.0))
                            .py(px(4.0))
                            .rounded(px(5.0))
                            .bg(to_hsla(p.surface_keycap))
                            .text_size(hermes_theme::ui_px(TYPE_META))
                            .text_color(to_hsla(p.text_secondary))
                            .on_click(cx.listener(|this, _, _win, cx| {
                                this.state.conn_confirm_remove_id = None;
                                cx.notify();
                            }))
                            .child("Cancel"),
                    );
            } else {
                right_actions = right_actions.child(
                    div()
                        .id(SharedString::from(format!("conn-del-{idx}")))
                        .cursor_pointer()
                        .px(px(8.0))
                        .py(px(4.0))
                        .rounded(px(5.0))
                        .bg(to_hsla(p.surface_keycap))
                        .text_size(hermes_theme::ui_px(TYPE_META))
                        .text_color(to_hsla(p.text_danger))
                        .hover(move |s| s.bg(hover))
                        .on_click(cx.listener(move |this, _, _win, cx| {
                            this.state.conn_confirm_remove_id = Some(cid_rm.clone());
                            cx.notify();
                        }))
                        .child("Remove"),
                );
            }
        }

        let row = div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(12.0))
            .px(px(14.0))
            .py(px(12.0))
            .when(idx > 0, |d| {
                d.border_t_1().border_color(to_hsla(p.stroke_hairline))
            })
            .when(active, |d| d.bg(to_hsla(p.surface_hover)))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_start()
                    .gap(px(10.0))
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .mt(px(2.0))
                            .w(px(26.0))
                            .h(px(26.0))
                            .rounded(px(6.0))
                            .bg(to_hsla(p.surface_keycap))
                            .border_1()
                            .border_color(to_hsla(if active {
                                p.stroke_brand
                            } else {
                                p.stroke_hairline
                            }))
                            .flex()
                            .items_center()
                            .justify_center()
                            .flex_shrink_0()
                            .child(render_icon(
                                kind_icon,
                                13.0,
                                if active {
                                    p.text_brand
                                } else {
                                    p.text_secondary
                                },
                            )),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(4.0))
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .flex_wrap()
                                    .items_center()
                                    .gap(px(6.0))
                                    .child(
                                        div()
                                            .text_size(hermes_theme::ui_px(TYPE_BODY))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(to_hsla(p.text_primary))
                                            .child(conn.label.clone()),
                                    )
                                    .child(badges),
                            )
                            .child(
                                div()
                                    .font_family(FONT_MONO)
                                    .text_size(hermes_theme::ui_px(11.0))
                                    .text_color(to_hsla(p.text_tertiary))
                                    .truncate()
                                    .child(address),
                            )
                            .when_some(test_res, |d, (ok, msg)| {
                                d.child(
                                    div()
                                        .text_size(hermes_theme::ui_px(11.0))
                                        .text_color(to_hsla(if ok {
                                            p.status_online
                                        } else {
                                            p.text_danger
                                        }))
                                        .child(if ok {
                                            format!("✓ {msg}")
                                        } else {
                                            format!("! {msg}")
                                        }),
                                )
                            }),
                    ),
            )
            .child(right_actions);

        card = card.child(row);
    }

    div()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(section_label("Saved machines & gateways", p))
        .child(card)
}

fn render_connection_editor(
    view: &HermesAppView,
    window: &mut Window,
    cx: &mut Context<HermesAppView>,
) -> gpui::Div {
    let p = &view.state.palette;
    let hover = to_hsla(p.surface_hover);
    let is_edit = view.state.conn_editor_edit_id.is_some();
    let kind = view.state.conn_editor_kind;
    let auth_mode = view.state.conn_editor_auth_mode.clone();

    let field_box = |id: &'static str,
                     input: &gpui::Entity<TextInput>,
                     cx: &mut Context<HermesAppView>| {
        let fh = input.read(cx).focus_handle.clone();
        let focused = fh.is_focused(window);
        let inp_k = input.clone();
        let inp_c = input.clone();
        div()
            .id(id)
            .cursor_text()
            .px(px(10.0))
            .py(px(7.0))
            .rounded(px(6.0))
            .bg(to_hsla(p.surface_keycap))
            .border_1()
            .border_color(to_hsla(if focused {
                p.stroke_brand
            } else {
                p.stroke_field
            }))
            .track_focus(&fh)
            .on_click(cx.listener(move |_this, _, win, cx| {
                let h = inp_c.read(cx).focus_handle.clone();
                win.focus(&h, cx);
            }))
            .on_key_down(cx.listener(move |_this, ev, win, cx| {
                inp_k.update(cx, |i, cx| i.handle_key_down(ev, win, cx));
            }))
            .child(TextInput::interactive_box(input, p, focused, cx))
    };

    let mut card = div()
        .flex()
        .flex_col()
        .gap(px(12.0))
        .p(px(14.0))
        .rounded(px(10.0))
        .bg(to_hsla(p.surface_machine))
        .border_1()
        .border_color(to_hsla(p.stroke_brand))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_size(hermes_theme::ui_px(TYPE_BODY))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(to_hsla(p.text_primary))
                        .child(if is_edit {
                            "Edit connection"
                        } else {
                            "Add connection"
                        }),
                )
                .child(
                    div()
                        .id("conn-ed-close")
                        .cursor_pointer()
                        .px(px(8.0))
                        .py(px(3.0))
                        .rounded(px(5.0))
                        .text_size(hermes_theme::ui_px(TYPE_META))
                        .text_color(to_hsla(p.text_tertiary))
                        .hover(move |s| s.bg(hover))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.state.conn_editor_open = false;
                            this.state.conn_editor_edit_id = None;
                            cx.notify();
                        }))
                        .child("Cancel"),
                ),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .gap(px(6.0))
                .child(editor_tab(
                    "conn-tab-remote",
                    "Remote URL",
                    kind == ConnEditorKind::RemoteUrl,
                    is_edit,
                    p,
                    |this, _, cx| {
                        this.state.conn_editor_kind = ConnEditorKind::RemoteUrl;
                        cx.notify();
                    },
                    cx,
                ))
                .child(editor_tab(
                    "conn-tab-ssh",
                    "SSH host",
                    kind == ConnEditorKind::Ssh,
                    is_edit,
                    p,
                    |this, _, cx| {
                        this.state.conn_editor_kind = ConnEditorKind::Ssh;
                        cx.notify();
                    },
                    cx,
                )),
        );

    if kind == ConnEditorKind::RemoteUrl {
        let is_oauth = auth_mode == "oauth";
        card = card
            .child(field_box("conn-ed-label", &view.conn_label_input, cx))
            .child(field_box("conn-ed-url", &view.conn_url_input, cx))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .gap(px(6.0))
                    .child(
                        div()
                            .text_size(hermes_theme::ui_px(TYPE_META))
                            .text_color(to_hsla(p.text_secondary))
                            .mr(px(4.0))
                            .child("Authentication:"),
                    )
                    .child(editor_tab(
                        "conn-auth-oauth",
                        "Browser sign-in (OAuth)",
                        is_oauth,
                        false,
                        p,
                        |this, _, cx| {
                            this.state.conn_editor_auth_mode = "oauth".to_string();
                            cx.notify();
                        },
                        cx,
                    ))
                    .child(editor_tab(
                        "conn-auth-token",
                        "Session token",
                        !is_oauth,
                        false,
                        p,
                        |this, _, cx| {
                            this.state.conn_editor_auth_mode = "token".to_string();
                            cx.notify();
                        },
                        cx,
                    )),
            );

        if is_oauth {
            card = card.child(
                div()
                    .text_size(hermes_theme::ui_px(TYPE_META))
                    .text_color(to_hsla(p.text_tertiary))
                    .child("Uses RFC 8252 PKCE loopback sign-in in your default browser and saves auto-refreshing tokens to gateway-connection-tokens.json."),
            );
        } else {
            card = card.child(field_box("conn-ed-tok", &view.conn_token_input, cx));
        }

        let mut btns = div().flex().flex_row().gap(px(8.0));
        btns = btns.child(
            div()
                .id("conn-ed-save-primary")
                .cursor_pointer()
                .px(px(12.0))
                .py(px(6.0))
                .rounded(px(6.0))
                .bg(to_hsla(p.surface_brand))
                .text_size(hermes_theme::ui_px(TYPE_META))
                .font_weight(FontWeight::MEDIUM)
                .text_color(to_hsla(p.text_on_brand))
                .on_click(cx.listener(|this, _, _win, cx| {
                    save_remote_connection(this, true, cx);
                }))
                .child(if is_oauth {
                    "Save & Sign in"
                } else {
                    "Save & Connect"
                }),
        );
        btns = btns.child(
            div()
                .id("conn-ed-save-only")
                .cursor_pointer()
                .px(px(12.0))
                .py(px(6.0))
                .rounded(px(6.0))
                .bg(to_hsla(p.surface_keycap))
                .border_1()
                .border_color(to_hsla(p.stroke_hairline))
                .text_size(hermes_theme::ui_px(TYPE_META))
                .text_color(to_hsla(p.text_secondary))
                .hover(move |s| s.bg(hover))
                .on_click(cx.listener(|this, _, _win, cx| {
                    save_remote_connection(this, false, cx);
                }))
                .child("Save"),
        );
        card = card.child(btns);
    } else {
        card = card
            .child(
                div()
                    .text_size(hermes_theme::ui_px(TYPE_META))
                    .text_color(to_hsla(p.text_tertiary))
                    .child("Attaches to the remote host's running Hermes gateway via `hermes gateway tickets --serve` over SSH. Host accepts `host` or `user@host:port`."),
            )
            .child(field_box("conn-ssh-label", &view.ssh_label_input, cx))
            .child(field_box("conn-ssh-host", &view.ssh_host_input, cx))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap(px(8.0))
                    .child(div().flex_1().child(field_box(
                        "conn-ssh-user",
                        &view.ssh_user_input,
                        cx,
                    )))
                    .child(div().w(px(140.0)).child(field_box(
                        "conn-ssh-port",
                        &view.ssh_port_input,
                        cx,
                    ))),
            )
            .child(field_box("conn-ssh-key", &view.ssh_key_input, cx))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap(px(8.0))
                    .child(
                        div()
                            .id("conn-ssh-add-btn")
                            .cursor_pointer()
                            .px(px(12.0))
                            .py(px(6.0))
                            .rounded(px(6.0))
                            .bg(to_hsla(p.surface_brand))
                            .text_size(hermes_theme::ui_px(TYPE_META))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(to_hsla(p.text_on_brand))
                            .on_click(cx.listener(|this, _, _win, cx| {
                                save_ssh_connection(this, true, cx);
                            }))
                            .child("Save & Connect"),
                    )
                    .child(
                        div()
                            .id("conn-ssh-save-only")
                            .cursor_pointer()
                            .px(px(12.0))
                            .py(px(6.0))
                            .rounded(px(6.0))
                            .bg(to_hsla(p.surface_keycap))
                            .border_1()
                            .border_color(to_hsla(p.stroke_hairline))
                            .text_size(hermes_theme::ui_px(TYPE_META))
                            .text_color(to_hsla(p.text_secondary))
                            .hover(move |s| s.bg(hover))
                            .on_click(cx.listener(|this, _, _win, cx| {
                                save_ssh_connection(this, false, cx);
                            }))
                            .child("Save"),
                    ),
            );
    }

    card
}

fn save_remote_connection(
    this: &mut HermesAppView,
    activate: bool,
    cx: &mut Context<HermesAppView>,
) {
    let raw_url = this.conn_url_input.read(cx).text.trim().to_string();
    let Some(ws_url) = normalize_ws_from_origin(&raw_url) else {
        this.state.conn_status_msg =
            Some("Enter a valid https://, http://, wss://, or ws:// gateway URL.".to_string());
        cx.notify();
        return;
    };
    let api_origin = if raw_url.starts_with("http://") || raw_url.starts_with("https://") {
        Some(raw_url.trim_end_matches('/').to_string())
    } else {
        raw_url
            .strip_prefix("wss://")
            .map(|r| format!("https://{}", r.trim_end_matches('/')))
            .or_else(|| {
                raw_url
                    .strip_prefix("ws://")
                    .map(|r| format!("http://{}", r.trim_end_matches('/')))
            })
            .map(|s| s.strip_suffix("/api/ws").unwrap_or(&s).to_string())
    };
    let label_raw = this.conn_label_input.read(cx).text.trim().to_string();
    let label = if label_raw.is_empty() {
        api_origin.clone().unwrap_or_else(|| ws_url.clone())
    } else {
        label_raw
    };
    let tok = this.conn_token_input.read(cx).text.trim().to_string();
    let is_oauth = this.state.conn_editor_auth_mode == "oauth";
    let auth_mode = is_oauth.then(|| "oauth".to_string());

    let conn = if let Some(edit_id) = this.state.conn_editor_edit_id.take() {
        let mut updated = None;
        if let Some(existing) = this
            .state
            .connection_registry
            .connections
            .iter_mut()
            .find(|c| c.id == edit_id)
        {
            existing.label = label;
            existing.ws_url = Some(ws_url);
            existing.api_origin = api_origin;
            existing.auth_mode = auth_mode;
            updated = Some(existing.clone());
        }
        let Some(c) = updated else {
            this.state.conn_editor_open = false;
            cx.notify();
            return;
        };
        c
    } else {
        let c = SavedConnection {
            id: format!("remote-{}", uuid::Uuid::new_v4().simple()),
            label,
            kind: ConnectionKind::RemoteUrl,
            ws_url: Some(ws_url),
            api_origin,
            auth_mode,
            ..SavedConnection::local_default()
        };
        this.state.connection_registry.connections.push(c.clone());
        c
    };

    let _ = this.state.connection_registry.save();
    let store_error = (!is_oauth && !tok.is_empty())
        .then(|| hermes_host::store_secret(&hermes_host::credential_target(&conn.id), &tok))
        .and_then(Result::err)
        .map(|e| format!("Token for {} was not saved: {e}", conn.label));
    this.state.refresh_saved_token_flags();
    this.state.conn_editor_open = false;
    this.conn_label_input.update(cx, |i, cx| i.clear(cx));
    this.conn_url_input.update(cx, |i, cx| i.clear(cx));
    this.conn_token_input.update(cx, |i, cx| i.clear(cx));

    if activate {
        if is_oauth {
            this.sign_in_remote_gateway(conn, cx);
        } else {
            this.switch_connection(conn, (!tok.is_empty()).then_some(tok), cx);
        }
    } else {
        this.state.conn_status_msg = Some(format!("Saved {}", conn.label));
        cx.notify();
    }
    // Set last so "Saved"/"Switched" messages do not hide the failure.
    if store_error.is_some() {
        this.state.conn_status_msg = store_error;
        cx.notify();
    }
}

fn parse_ssh_composite(raw: &str) -> (Option<String>, String, Option<u16>) {
    let trimmed = raw.trim();
    let (user, rest) = match trimmed.rsplit_once('@') {
        Some((u, h)) if !u.trim().is_empty() => (Some(u.trim().to_string()), h.trim()),
        _ => (None, trimmed),
    };
    if let Some((h, p_str)) = rest.rsplit_once(':')
        && !h.is_empty()
        && let Ok(port) = p_str.parse::<u16>()
        && port > 0
    {
        return (user, h.to_string(), Some(port));
    }
    (user, rest.to_string(), None)
}

fn save_ssh_connection(
    this: &mut HermesAppView,
    activate: bool,
    cx: &mut Context<HermesAppView>,
) {
    let raw_host = this.ssh_host_input.read(cx).text.trim().to_string();
    let (comp_user, host, comp_port) = parse_ssh_composite(&raw_host);
    if host.is_empty() || host.starts_with('-') || host.chars().any(char::is_whitespace) {
        this.state.conn_status_msg = Some("Enter a valid SSH host or IP address.".to_string());
        cx.notify();
        return;
    }
    let port_raw = this.ssh_port_input.read(cx).text.trim().to_string();
    let ssh_port = if !port_raw.is_empty() {
        match port_raw.parse::<u16>() {
            Ok(p) if p > 0 => Some(p),
            _ => {
                this.state.conn_status_msg =
                    Some("SSH port must be a number from 1 to 65535.".to_string());
                cx.notify();
                return;
            }
        }
    } else {
        comp_port
    };
    let user_raw = this.ssh_user_input.read(cx).text.trim().to_string();
    let ssh_user = if !user_raw.is_empty() {
        Some(user_raw)
    } else {
        comp_user
    };
    let label_raw = this.ssh_label_input.read(cx).text.trim().to_string();
    let label = if label_raw.is_empty() {
        host.clone()
    } else {
        label_raw
    };
    let ssh_key_path = Some(this.ssh_key_input.read(cx).text.trim().to_string())
        .filter(|s| !s.is_empty());

    let conn = if let Some(edit_id) = this.state.conn_editor_edit_id.take() {
        let mut updated = None;
        if let Some(existing) = this
            .state
            .connection_registry
            .connections
            .iter_mut()
            .find(|c| c.id == edit_id)
        {
            existing.label = label;
            existing.ssh_host = Some(host);
            existing.ssh_user = ssh_user;
            existing.ssh_port = ssh_port;
            existing.ssh_key_path = ssh_key_path;
            updated = Some(existing.clone());
        }
        let Some(c) = updated else {
            this.state.conn_editor_open = false;
            cx.notify();
            return;
        };
        c
    } else {
        let c = SavedConnection {
            id: format!("ssh-{}", uuid::Uuid::new_v4().simple()),
            label,
            kind: ConnectionKind::Ssh,
            ssh_host: Some(host),
            ssh_user,
            ssh_port,
            ssh_key_path,
            ..SavedConnection::local_default()
        };
        this.state.connection_registry.connections.push(c.clone());
        c
    };

    let _ = this.state.connection_registry.save();
    this.state.refresh_saved_token_flags();
    this.state.conn_editor_open = false;
    this.ssh_label_input.update(cx, |i, cx| i.clear(cx));
    this.ssh_host_input.update(cx, |i, cx| i.clear(cx));
    this.ssh_user_input.update(cx, |i, cx| i.clear(cx));
    this.ssh_port_input.update(cx, |i, cx| i.clear(cx));
    this.ssh_key_input.update(cx, |i, cx| i.clear(cx));

    if activate {
        this.switch_connection(conn, None, cx);
    } else {
        this.state.conn_status_msg = Some(format!("Saved {}", conn.label));
        cx.notify();
    }
}

fn render_cloud_machines_section(
    view: &HermesAppView,
    cx: &mut Context<HermesAppView>,
) -> gpui::Div {
    let p = &view.state.palette;
    let hover = to_hsla(p.surface_hover);

    let mut sec = div()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(section_label("Hermes Cloud", p));

    if view.state.cloud_machines_loading && view.state.cloud_machines.is_none() {
        return sec.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .p(px(14.0))
                .rounded(px(10.0))
                .bg(to_hsla(p.surface_machine))
                .border_1()
                .border_color(to_hsla(p.stroke_hairline))
                .child(render_smooth_spinner("cloud-loading-spin", 12.0, p.text_brand))
                .child(
                    div()
                        .text_size(hermes_theme::ui_px(TYPE_META))
                        .text_color(to_hsla(p.text_tertiary))
                        .child("Loading Hermes Cloud machines…"),
                ),
        );
    }

    let accounts = view
        .state
        .cloud_machines
        .as_ref()
        .and_then(|v| v.get("accounts"))
        .and_then(Value::as_array);

    let Some(accounts) = accounts.filter(|a| !a.is_empty()) else {
        let msg = view
            .state
            .cloud_machines_error
            .clone()
            .unwrap_or_else(|| "Sign in with Nous via Hermes to see Cloud machines here.".to_string());
        return sec.child(
            div()
                .p(px(14.0))
                .rounded(px(10.0))
                .bg(to_hsla(p.surface_machine))
                .border_1()
                .border_color(to_hsla(p.stroke_hairline))
                .text_size(hermes_theme::ui_px(TYPE_META))
                .text_color(to_hsla(p.text_tertiary))
                .child(msg),
        );
    };

    for (ai, entry) in accounts.iter().enumerate() {
        let acct = entry.get("account").unwrap_or(entry);
        let acct_id = acct
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let team = acct
            .get("teamName")
            .or_else(|| acct.get("orgName"))
            .or_else(|| acct.get("label"))
            .and_then(Value::as_str)
            .unwrap_or("Nous Account")
            .to_string();
        let acct_refresh = acct_id.clone();

        let mut card = div()
            .flex()
            .flex_col()
            .rounded(px(10.0))
            .bg(to_hsla(p.surface_machine))
            .border_1()
            .border_color(to_hsla(p.stroke_hairline))
            .overflow_hidden()
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .px(px(14.0))
                    .py(px(10.0))
                    .child(
                        div()
                            .text_size(hermes_theme::ui_px(TYPE_BODY))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(to_hsla(p.text_primary))
                            .child(team),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("cloud-ref-{ai}")))
                            .cursor_pointer()
                            .px(px(8.0))
                            .py(px(3.0))
                            .rounded(px(5.0))
                            .bg(to_hsla(p.surface_keycap))
                            .border_1()
                            .border_color(to_hsla(p.stroke_hairline))
                            .text_size(hermes_theme::ui_px(TYPE_META))
                            .text_color(to_hsla(p.text_secondary))
                            .hover(move |s| s.bg(hover))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.state.cloud_machines_loading = true;
                                let _ = this.cmd_tx.send(AppCommand::RefreshCloudMachines {
                                    account_id: acct_refresh.clone(),
                                });
                                cx.notify();
                            }))
                            .child("Refresh"),
                    ),
            );

        if let Some(machines) = entry.get("machines").and_then(Value::as_array) {
            for (mi, m) in machines.iter().enumerate() {
                let mid = m
                    .get("id")
                    .or_else(|| m.get("machineId"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let mname = m
                    .get("name")
                    .or_else(|| m.get("label"))
                    .and_then(Value::as_str)
                    .unwrap_or(&mid)
                    .to_string();
                let status = m
                    .get("status")
                    .or_else(|| m.get("state"))
                    .and_then(Value::as_str)
                    .unwrap_or("unknown")
                    .to_string();
                let status_l = status.to_ascii_lowercase();
                let (st_bg, st_fg) = if status_l == "running" || status_l == "online" {
                    (p.surface_brand_selected, p.status_online)
                } else if status_l == "sleeping" || status_l == "starting" {
                    (p.surface_keycap, p.badge_amber_ink)
                } else {
                    (p.surface_keycap, p.text_tertiary)
                };
                let matching_conn = view
                    .state
                    .connection_registry
                    .connections
                    .iter()
                    .find(|c| c.cloud_machine_id.as_deref() == Some(mid.as_str()))
                    .cloned();
                let can_start = matches!(status_l.as_str(), "stopped" | "sleeping" | "paused");
                let acct_start = acct_id.clone();
                let mid_start = mid.clone();

                card = card.child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap(px(10.0))
                        .px(px(14.0))
                        .py(px(10.0))
                        .border_t_1()
                        .border_color(to_hsla(p.stroke_hairline))
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(8.0))
                                .min_w_0()
                                .child(
                                    div()
                                        .text_size(hermes_theme::ui_px(TYPE_BODY))
                                        .text_color(to_hsla(p.text_primary))
                                        .truncate()
                                        .child(mname),
                                )
                                .child(pill(&status, st_bg, st_fg)),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .gap(px(6.0))
                                .when(can_start && !acct_id.is_empty() && !mid.is_empty(), |d| {
                                    d.child(
                                        div()
                                            .id(SharedString::from(format!("cloud-start-{ai}-{mi}")))
                                            .cursor_pointer()
                                            .px(px(8.0))
                                            .py(px(4.0))
                                            .rounded(px(5.0))
                                            .bg(to_hsla(p.surface_keycap))
                                            .border_1()
                                            .border_color(to_hsla(p.stroke_hairline))
                                            .text_size(hermes_theme::ui_px(TYPE_META))
                                            .text_color(to_hsla(p.text_secondary))
                                            .hover(move |s| s.bg(hover))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                let _ = this.cmd_tx.send(
                                                    AppCommand::StartCloudMachine {
                                                        account_id: acct_start.clone(),
                                                        machine_id: mid_start.clone(),
                                                    },
                                                );
                                                this.state.conn_status_msg =
                                                    Some("Starting Cloud machine…".to_string());
                                                cx.notify();
                                            }))
                                            .child("Start"),
                                    )
                                })
                                .when_some(matching_conn, |d, mc| {
                                    let is_act = mc.id == view.state.connection_id;
                                    d.child(
                                        div()
                                            .id(SharedString::from(format!("cloud-use-{ai}-{mi}")))
                                            .cursor_pointer()
                                            .px(px(10.0))
                                            .py(px(4.0))
                                            .rounded(px(5.0))
                                            .bg(to_hsla(if is_act {
                                                p.surface_brand_selected
                                            } else {
                                                p.surface_brand
                                            }))
                                            .text_size(hermes_theme::ui_px(TYPE_META))
                                            .text_color(to_hsla(if is_act {
                                                p.text_brand
                                            } else {
                                                p.text_on_brand
                                            }))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.switch_connection(mc.clone(), None, cx);
                                            }))
                                            .child(if is_act { "Active" } else { "Connect" }),
                                    )
                                }),
                        ),
                );
            }
        }
        sec = sec.child(card);
    }

    sec
}

fn render_webapp_access_card(
    view: &HermesAppView,
    cx: &mut Context<HermesAppView>,
) -> gpui::Div {
    let p = &view.state.palette;
    let prof_wa = view.state.active_profile.clone();
    let prof_tog = prof_wa.clone();
    let prof_rot = prof_wa.clone();
    let wa = view.state.webapp_access.as_ref();
    let enabled = wa
        .and_then(|v| v.get("enabled"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let url = wa
        .and_then(|v| v.get("url").or_else(|| v.get("public_url")))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let url_copy = url.clone();
    let url_open = url.clone();

    div()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(section_label("Web Access", p))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(8.0))
                .p(px(14.0))
                .rounded(px(10.0))
                .bg(to_hsla(p.surface_machine))
                .border_1()
                .border_color(to_hsla(p.stroke_hairline))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_size(hermes_theme::ui_px(TYPE_BODY))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(to_hsla(p.text_primary))
                                .child("Browser access to this gateway"),
                        )
                        .child(pill(
                            if enabled { "Enabled" } else { "Disabled" },
                            if enabled {
                                p.surface_brand_selected
                            } else {
                                p.surface_keycap
                            },
                            if enabled {
                                p.status_online
                            } else {
                                p.text_tertiary
                            },
                        )),
                )
                .when(!url.is_empty(), |d| {
                    d.child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .font_family(FONT_MONO)
                                    .text_size(hermes_theme::ui_px(11.0))
                                    .text_color(to_hsla(p.text_secondary))
                                    .child(url),
                            )
                            .child(
                                div()
                                    .id("wa-copy-url")
                                    .cursor_pointer()
                                    .text_size(hermes_theme::ui_px(11.0))
                                    .text_color(to_hsla(p.text_brand))
                                    .on_click(move |_, _, cx| {
                                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                            url_copy.clone(),
                                        ));
                                    })
                                    .child("Copy"),
                            )
                            .child(
                                div()
                                    .id("wa-open-url")
                                    .cursor_pointer()
                                    .text_size(hermes_theme::ui_px(11.0))
                                    .text_color(to_hsla(p.text_brand))
                                    .on_click(move |_, _, _| {
                                        let _ = hermes_host::open_external_url(&url_open);
                                    })
                                    .child("Open"),
                            ),
                    )
                })
                .when_some(view.state.webapp_notice.clone(), |d, note| {
                    d.child(
                        div()
                            .text_size(hermes_theme::ui_px(TYPE_META))
                            .text_color(to_hsla(p.text_brand))
                            .child(note),
                    )
                })
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .gap(px(6.0))
                        .child(
                            div()
                                .id("wa-toggle")
                                .cursor_pointer()
                                .px(px(10.0))
                                .py(px(4.0))
                                .rounded(px(5.0))
                                .bg(to_hsla(if enabled {
                                    p.danger_tint
                                } else {
                                    p.surface_brand
                                }))
                                .text_size(hermes_theme::ui_px(TYPE_META))
                                .text_color(to_hsla(if enabled {
                                    p.text_danger
                                } else {
                                    p.text_on_brand
                                }))
                                .on_click(cx.listener(move |this, _, _win, _cx| {
                                    let _ = this.cmd_tx.send(AppCommand::SetWebappAccessEnabled {
                                        profile: prof_tog.clone(),
                                        enabled: !enabled,
                                    });
                                }))
                                .child(if enabled { "Disable" } else { "Enable" }),
                        )
                        .child(
                            div()
                                .id("wa-rotate")
                                .cursor_pointer()
                                .px(px(10.0))
                                .py(px(4.0))
                                .rounded(px(5.0))
                                .bg(to_hsla(p.surface_keycap))
                                .border_1()
                                .border_color(to_hsla(p.stroke_hairline))
                                .text_size(hermes_theme::ui_px(TYPE_META))
                                .text_color(to_hsla(p.text_secondary))
                                .on_click(cx.listener(move |this, _, _win, _cx| {
                                    let _ = this.cmd_tx.send(AppCommand::RotateWebappToken {
                                        profile: prof_rot.clone(),
                                    });
                                }))
                                .child("Rotate token"),
                        ),
                ),
        )
}

fn section_label(label: &str, p: &hermes_theme::PortalPalette) -> gpui::Div {
    div()
        .text_size(hermes_theme::ui_px(TYPE_META))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(to_hsla(p.text_secondary))
        .child(label.to_string())
}

fn pill(label: &str, bg: gpui::Rgba, fg: gpui::Rgba) -> gpui::Div {
    div()
        .flex_shrink_0()
        .px(px(6.0))
        .py(px(1.5))
        .rounded(px(999.0))
        .bg(to_hsla(bg))
        .text_size(hermes_theme::ui_px(10.0))
        .font_weight(FontWeight::MEDIUM)
        .text_color(to_hsla(fg))
        .child(label.to_string())
}

fn editor_tab(
    id: &'static str,
    label: &'static str,
    active: bool,
    disabled: bool,
    p: &hermes_theme::PortalPalette,
    on_click: impl Fn(&mut HermesAppView, &mut Window, &mut Context<HermesAppView>) + 'static,
    cx: &mut Context<HermesAppView>,
) -> gpui::Stateful<gpui::Div> {
    let hover = to_hsla(p.surface_hover);
    div()
        .id(id)
        .px(px(10.0))
        .py(px(5.0))
        .rounded(px(6.0))
        .bg(to_hsla(if active {
            p.surface_brand_selected
        } else {
            p.surface_keycap
        }))
        .border_1()
        .border_color(to_hsla(if active {
            p.stroke_brand
        } else {
            p.stroke_hairline
        }))
        .text_size(hermes_theme::ui_px(TYPE_META))
        .font_weight(if active {
            FontWeight::MEDIUM
        } else {
            FontWeight::NORMAL
        })
        .text_color(to_hsla(if disabled {
            p.text_quaternary
        } else if active {
            p.text_brand
        } else {
            p.text_secondary
        }))
        .when(!disabled, |d| {
            d.cursor_pointer()
                .hover(move |s| s.bg(hover))
                .on_click(cx.listener(move |this, _, win, cx| {
                    on_click(this, win, cx);
                }))
        })
        .child(label)
}
