use gpui::{
    Context, FontWeight, MouseButton, SharedString, Window, WindowControlArea, div, prelude::*, px,
    rgb,
};
use hermes_theme::{FONT_MONO, TITLEBAR_HEIGHT, TYPE_KEYCAP, TYPE_META, to_hsla};

use crate::app_view::HermesAppView;
use crate::primitives::{PortalIcon, render_icon, render_smooth_spinner};
use crate::state::{
    ActiveOverlay, ActivePage, AttentionLevel, ConnectionBanner, TabContextMenuState,
};

pub fn render_titlebar(
    view: &HermesAppView,
    window: &mut Window,
    cx: &mut Context<HermesAppView>,
) -> gpui::Div {
    let p = &view.state.palette;
    let hover = to_hsla(p.surface_hover);
    let primary = to_hsla(p.text_primary);
    let is_maximized = window.is_maximized();
    let close_hover = to_hsla(rgb(0xc42b1c));
    let close_icon_hover = to_hsla(rgb(0xffffff));
    let conn_color = match view.state.connection {
        ConnectionBanner::Connected => p.status_online,
        ConnectionBanner::Booting
        | ConnectionBanner::Connecting
        | ConnectionBanner::Reconnecting { .. } => p.status_pending,
        ConnectionBanner::Degraded(_) | ConnectionBanner::Exhausted(_) => p.status_error,
    };

    let model_label = if view.state.active_model.is_empty() {
        "Model".to_string()
    } else {
        view.state
            .active_model
            .rsplit('/')
            .next()
            .unwrap_or(&view.state.active_model)
            .to_string()
    };

    let mut tabs_zone = div()
        .id("titlebar-tabs-scroll")
        .flex()
        .flex_row()
        .flex_1()
        .items_center()
        .gap(px(4.0))
        .pl(px(10.0))
        .h_full()
        .min_w_0()
        .max_w_full()
        .overflow_x_scroll();

    if view.state.active_page == ActivePage::Chat {
        for (idx, tab) in view.state.tabs.iter().enumerate() {
            let active = view.state.active_tab == Some(idx);
            let prof_row = view
                .state
                .profiles
                .iter()
                .find(|pr| pr.name == tab.key.profile);
            let bot_label = prof_row
                .map(hermes_protocol::ProfileRow::display_label)
                .unwrap_or_else(|| tab.key.profile.clone());
            let bot_color = prof_row
                .and_then(hermes_protocol::ProfileRow::bot_meta_color)
                .and_then(crate::shell_sidebar::parse_hex_color)
                .unwrap_or_else(|| crate::shell_sidebar::agent_tile_color(&tab.key.profile));
            let bot_avatar = view.state.profile_avatars.get(&tab.key.profile);
            let display_title = if tab.title.trim().eq_ignore_ascii_case("bot chat") {
                format!("{bot_label} · Bot Chat")
            } else {
                tab.title.clone()
            };
            let tab_attn = view
                .state
                .session_attention(&tab.key.profile, &tab.key.session_id);
            let tab_dot = match tab_attn {
                AttentionLevel::Approval => Some(p.status_attention),
                AttentionLevel::Input => Some(p.status_pending),
                AttentionLevel::Failure => Some(p.status_error),
                AttentionLevel::Unread => Some(p.status_online),
                AttentionLevel::Running | AttentionLevel::None => None,
            };
            tabs_zone = tabs_zone.child(
                div()
                    .id(SharedString::from(format!("tab-{idx}")))
                    .cursor_pointer()
                    .flex()
                    .flex_row()
                    .flex_shrink_0()
                    .items_center()
                    .gap(px(6.0))
                    .h(px(28.0))
                    .px(px(10.0))
                    .rounded(px(6.0))
                    .bg(to_hsla(if active {
                        p.surface_brand_selected
                    } else {
                        p.canvas
                    }))
                    .border_1()
                    .border_color(to_hsla(if active {
                        p.stroke_brand
                    } else {
                        p.stroke_hairline
                    }))
                    .hover(move |s| s.bg(hover))
                    .on_mouse_down(
                        MouseButton::Middle,
                        cx.listener(move |this, _, _win, cx| {
                            cx.stop_propagation();
                            this.close_tab_at(idx, cx);
                        }),
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, ev: &gpui::MouseDownEvent, _win, cx| {
                            cx.stop_propagation();
                            this.state.context_menu_session = None;
                            this.state.confirm_delete_session = None;
                            this.state.tab_context_menu = Some(TabContextMenuState {
                                tab_idx: idx,
                                anchor_x: f32::from(ev.position.x),
                                confirm_delete: false,
                            });
                            cx.notify();
                        }),
                    )
                    .on_click(cx.listener(move |this, _, _win, cx| {
                        this.select_tab(idx, cx);
                    }))
                    .child(crate::shell_sidebar::render_bot_avatar(
                        bot_avatar,
                        &bot_label,
                        bot_color,
                        16.0,
                        999.0,
                    ))
                    .when(tab_attn == AttentionLevel::Running, |d| {
                        d.child(render_smooth_spinner(
                            SharedString::from(format!("tab-spin-{idx}")),
                            11.0,
                            p.text_brand,
                        ))
                    })
                    .when_some(tab_dot, |d, color| {
                        d.child(
                            div()
                                .flex_shrink_0()
                                .w(px(6.0))
                                .h(px(6.0))
                                .rounded_full()
                                .bg(to_hsla(color)),
                        )
                    })
                    .child(
                        div()
                            .max_w(px(220.0))
                            .truncate()
                            .text_size(hermes_theme::ui_px(TYPE_META))
                            .font_weight(if active {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::NORMAL
                            })
                            .text_color(to_hsla(if active {
                                p.text_primary
                            } else {
                                p.text_secondary
                            }))
                            .child(display_title),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("tab-close-{idx}")))
                            .cursor_pointer()
                            .text_size(hermes_theme::ui_px(11.0))
                            .text_color(to_hsla(p.text_quaternary))
                            .on_click(cx.listener(move |this, _, _win, cx| {
                                cx.stop_propagation();
                                this.close_tab_at(idx, cx);
                            }))
                            .child("×"),
                    ),
            );
        }
        tabs_zone = tabs_zone.child(
            div()
                .id("tab-new")
                .cursor_pointer()
                .flex()
                .flex_shrink_0()
                .items_center()
                .justify_center()
                .w(px(26.0))
                .h(px(26.0))
                .rounded(px(5.0))
                .text_size(hermes_theme::ui_px(14.0))
                .text_color(to_hsla(p.text_tertiary))
                .hover(move |s| s.bg(hover))
                .on_click(cx.listener(|this, _, _win, cx| {
                    let prof = this.state.active_profile.clone();
                    this.create_session(&prof, cx);
                }))
                .child("+"),
        );
    } else {
        tabs_zone = tabs_zone.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .pl(px(6.0))
                .child(div().w(px(6.0)).h(px(6.0)).rounded_full().bg(to_hsla(conn_color)))
                .child(
                    div()
                        .text_size(hermes_theme::ui_px(TYPE_META))
                        .text_color(to_hsla(p.text_tertiary))
                        .child("Hermes /"),
                )
                .child(
                    div()
                        .text_size(hermes_theme::ui_px(TYPE_META))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(to_hsla(p.text_primary))
                        .child(view.state.active_page.label()),
                ),
        );
    }

    div()
        .flex()
        .flex_row()
        .items_center()
        .w_full()
        .h(px(TITLEBAR_HEIGHT))
        .bg(to_hsla(p.canvas))
        .border_b_1()
        .border_color(to_hsla(p.stroke_divider))
        .when(
            view.state.active_page == ActivePage::Chat && !view.state.sidebar_open,
            |d| {
                d.child(
                    div()
                        .id("tb-expand-chats")
                        .cursor_pointer()
                        .flex()
                        .flex_row()
                        .flex_shrink_0()
                        .items_center()
                        .gap(px(5.0))
                        .h(px(26.0))
                        .ml(px(8.0))
                        .px(px(8.0))
                        .rounded(px(5.0))
                        .bg(to_hsla(p.surface_keycap))
                        .border_1()
                        .border_color(to_hsla(p.stroke_hairline))
                        .text_size(hermes_theme::ui_px(TYPE_META))
                        .text_color(to_hsla(p.text_secondary))
                        .hover(move |s| s.bg(hover))
                        .on_click(cx.listener(|this, _, _win, cx| {
                            this.toggle_sidebar(cx);
                        }))
                        .child(render_icon(PortalIcon::ExpandRight, 13.0, p.text_secondary))
                        .child("Chats"),
                )
            },
        )
        .child(tabs_zone)
        // Dedicated drag spacer so tabs/buttons remain 100% clickable.
        .child(
            div()
                .flex_shrink_0()
                .w(px(72.0))
                .h_full()
                .window_control_area(WindowControlArea::Drag),
        )
        // Right utility controls + native Win11 window buttons.
        .child(
            div()
                .flex()
                .flex_row()
                .flex_shrink_0()
                .items_center()
                .h_full()
                .gap(px(4.0))
                .when(
                    view.state.active_page == ActivePage::Chat && view.state.active_key().is_some(),
                    |d| {
                        let split_on = view.state.split_session.is_some();
                        d.child(
                            div()
                                .id("tb-split")
                                .cursor_pointer()
                                .px(px(7.0))
                                .py(px(4.0))
                                .rounded(px(5.0))
                                .bg(to_hsla(if split_on {
                                    p.surface_brand_selected
                                } else {
                                    p.canvas
                                }))
                                .font_family(FONT_MONO)
                                .text_size(hermes_theme::ui_px(11.0))
                                .text_color(to_hsla(if split_on {
                                    p.text_brand
                                } else {
                                    p.text_tertiary
                                }))
                                .hover(move |s| s.bg(hover))
                                .on_click(cx.listener(|this, _, _win, cx| {
                                    this.toggle_split_pane(cx);
                                }))
                                .child("Split"),
                        )
                        .child(
                            div()
                                .id("tab-popout")
                                .cursor_pointer()
                                .px(px(7.0))
                                .py(px(4.0))
                                .rounded(px(5.0))
                                .font_family(FONT_MONO)
                                .text_size(hermes_theme::ui_px(11.0))
                                .text_color(to_hsla(p.text_tertiary))
                                .hover(move |s| s.bg(hover))
                                .on_click(cx.listener(|this, _, _win, cx| {
                                    this.pop_out_active_session(cx);
                                }))
                                .child("Pop"),
                        )
                    },
                )
                .child(
                    div()
                        .id("tb-model")
                        .cursor_pointer()
                        .max_w(px(160.0))
                        .truncate()
                        .px(px(8.0))
                        .py(px(4.0))
                        .rounded(px(5.0))
                        .text_size(hermes_theme::ui_px(TYPE_META))
                        .text_color(to_hsla(p.text_secondary))
                        .hover(move |s| s.bg(hover))
                        .on_click(cx.listener(|this, _, win, cx| {
                            this.open_overlay(ActiveOverlay::ModelPicker, win, cx);
                        }))
                        .child(model_label),
                )
                .when(view.state.active_page == ActivePage::Chat, |d| {
                    d.child(
                        div()
                            .id("tb-right-pane")
                            .cursor_pointer()
                            .px(px(8.0))
                            .py(px(4.0))
                            .rounded(px(5.0))
                            .bg(to_hsla(if view.state.right_open {
                                p.surface_brand_selected
                            } else {
                                p.canvas
                            }))
                            .text_size(hermes_theme::ui_px(TYPE_META))
                            .text_color(to_hsla(if view.state.right_open {
                                p.text_brand
                            } else {
                                p.text_secondary
                            }))
                            .hover(move |s| s.bg(hover))
                            .on_click(cx.listener(|this, _, win, cx| {
                                this.toggle_right_sidebar(win, cx);
                            }))
                            .child(view.state.right_tab.label()),
                    )
                })
                .child(
                    div()
                        .id("tb-palette")
                        .cursor_pointer()
                        .flex()
                        .flex_row()
                        .items_center()
                        .px(px(7.0))
                        .py(px(3.0))
                        .rounded(px(5.0))
                        .bg(to_hsla(p.surface_keycap))
                        .border_1()
                        .border_color(to_hsla(p.stroke_keycap))
                        .hover(move |s| s.bg(hover))
                        .on_click(cx.listener(|this, _, win, cx| {
                            this.open_overlay(ActiveOverlay::CommandPalette, win, cx);
                        }))
                        .child(
                            div()
                                .font_family(FONT_MONO)
                                .text_size(hermes_theme::ui_px(TYPE_KEYCAP))
                                .text_color(to_hsla(p.text_tertiary))
                                .child("Ctrl+K"),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .flex_shrink_0()
                        .items_center()
                        .h_full()
                        .ml(px(4.0))
                        .gap(px(0.0))
                        .child(
                            div()
                                .id("win-min")
                                .group("win-min")
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .justify_center()
                                .w(px(46.0))
                                .h_full()
                                .window_control_area(WindowControlArea::Min)
                                .hover(move |s| s.bg(hover))
                                .on_click(|_, win, _| win.minimize_window())
                                .child(
                                    render_icon(PortalIcon::WindowMinimize, 12.0, p.text_secondary)
                                        .group_hover("win-min", move |s| s.text_color(primary)),
                                ),
                        )
                        .child(
                            div()
                                .id("win-max")
                                .group("win-max")
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .justify_center()
                                .w(px(46.0))
                                .h_full()
                                .window_control_area(WindowControlArea::Max)
                                .hover(move |s| s.bg(hover))
                                .on_click(|_, win, _| win.zoom_window())
                                .child(
                                    render_icon(
                                        if is_maximized {
                                            PortalIcon::WindowRestore
                                        } else {
                                            PortalIcon::WindowMaximize
                                        },
                                        12.0,
                                        p.text_secondary,
                                    )
                                    .group_hover("win-max", move |s| s.text_color(primary)),
                                ),
                        )
                        .child(
                            div()
                                .id("win-close")
                                .group("win-close")
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .justify_center()
                                .w(px(46.0))
                                .h_full()
                                .window_control_area(WindowControlArea::Close)
                                .hover(move |s| s.bg(close_hover))
                                .on_click(|_, win, _| win.remove_window())
                                .child(
                                    render_icon(PortalIcon::WindowClose, 12.0, p.text_secondary)
                                        .group_hover("win-close", move |s| {
                                            s.text_color(close_icon_hover)
                                        }),
                                ),
                        ),
                ),
        )
}

pub(crate) fn menu_divider(color: gpui::Rgba) -> gpui::Div {
    div()
        .my(px(4.0))
        .mx(px(4.0))
        .h(px(1.0))
        .bg(to_hsla(color))
}

pub(crate) fn menu_item(
    id: &'static str,
    label: String,
    disabled: bool,
    danger: bool,
    p: &hermes_theme::PortalPalette,
    on_click: impl Fn(&mut HermesAppView, &mut Window, &mut Context<HermesAppView>) + 'static,
    cx: &mut Context<HermesAppView>,
) -> gpui::Stateful<gpui::Div> {
    let hover = to_hsla(if danger {
        p.danger_tint
    } else {
        p.surface_hover
    });
    let text_color = to_hsla(if disabled {
        p.text_quaternary
    } else if danger {
        p.text_danger
    } else {
        p.text_primary
    });
    div()
        .id(id)
        .w_full()
        .flex()
        .flex_row()
        .items_center()
        .px(px(8.0))
        .py(px(5.0))
        .rounded(px(5.0))
        .text_size(hermes_theme::ui_px(TYPE_META))
        .text_color(text_color)
        .when(!disabled, |d| {
            d.cursor_pointer()
                .hover(move |s| s.bg(hover))
                .on_click(cx.listener(move |this, _, win, cx| {
                    on_click(this, win, cx);
                }))
        })
        .child(div().flex_1().min_w_0().truncate().child(label))
}

pub fn render_tab_context_menu(
    view: &HermesAppView,
    window: &Window,
    cx: &mut Context<HermesAppView>,
) -> Option<gpui::Stateful<gpui::Div>> {
    let menu = view.state.tab_context_menu.clone()?;
    let tab = view.state.tabs.get(menu.tab_idx)?.clone();
    let p = &view.state.palette;
    let menu_w = 224.0_f32;
    let vp_w = f32::from(window.viewport_size().width).max(menu_w + 16.0);
    let left_x = menu.anchor_x.clamp(8.0, (vp_w - menu_w - 8.0).max(8.0));

    let idx = menu.tab_idx;
    let tab_count = view.state.tabs.len();
    let profile = tab.key.profile.clone();
    let sid = tab.key.session_id.clone();
    let title = tab.title.clone();
    let is_local = view.state.connection_registry.active().kind
        == hermes_gateway::ConnectionKind::Local;
    let already_split = view.state.split_session.as_ref() == Some(&tab.key);
    let is_pinned = view.state.pinned_set.contains(&sid);
    let is_unread = view.state.is_session_unread(&profile, &sid);
    let copied_id = view.state.copied_feedback.as_deref() == Some(&format!("sid-{sid}"));

    let mut card = div()
        .id("tab-ctx-card")
        .absolute()
        .left(px(left_x))
        .top(px(TITLEBAR_HEIGHT + 2.0))
        .w(px(menu_w))
        .p(px(4.0))
        .rounded(px(8.0))
        .bg(to_hsla(p.floating))
        .border_1()
        .border_color(to_hsla(p.stroke_floating))
        .shadow_lg()
        .flex()
        .flex_col()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
        // Header
        .child({
            let prof_row = view.state.profiles.iter().find(|pr| pr.name == profile);
            let bot_label = prof_row
                .map(hermes_protocol::ProfileRow::display_label)
                .unwrap_or_else(|| profile.clone());
            let bot_color = prof_row
                .and_then(hermes_protocol::ProfileRow::bot_meta_color)
                .and_then(crate::shell_sidebar::parse_hex_color)
                .unwrap_or_else(|| crate::shell_sidebar::agent_tile_color(&profile));
            let bot_avatar = view.state.profile_avatars.get(&profile);
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .px(px(8.0))
                .py(px(5.0))
                .child(crate::shell_sidebar::render_bot_avatar(
                    bot_avatar,
                    &bot_label,
                    bot_color,
                    14.0,
                    999.0,
                ))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(hermes_theme::ui_px(11.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(to_hsla(p.text_secondary))
                        .child(title.clone()),
                )
                .when(profile != "default", |d| {
                    d.child(
                        div()
                            .flex_shrink_0()
                            .px(px(5.0))
                            .py(px(1.0))
                            .rounded(px(4.0))
                            .bg(to_hsla(p.surface_keycap))
                            .text_size(hermes_theme::ui_px(10.0))
                            .text_color(to_hsla(p.text_tertiary))
                            .child(profile.clone()),
                    )
                })
        })
        .child(menu_divider(p.stroke_divider))
        // Open
        .child(menu_item(
            "tctx-split",
            if already_split {
                "Open in split (active)".to_string()
            } else {
                "Open in split".to_string()
            },
            already_split,
            false,
            p,
            {
                let prof = profile.clone();
                let s = sid.clone();
                move |this, _, cx| {
                    this.state.tab_context_menu = None;
                    this.open_in_split(&prof, &s, cx);
                }
            },
            cx,
        ))
        .child(menu_item(
            "tctx-popout",
            "Open in new window".to_string(),
            false,
            false,
            p,
            {
                let prof = profile.clone();
                let s = sid.clone();
                move |this, _, cx| {
                    this.state.tab_context_menu = None;
                    let _ = this.cmd_tx.send(crate::bridge::AppCommand::PopOutSession {
                        profile: prof.clone(),
                        session_id: s.clone(),
                    });
                    cx.notify();
                }
            },
            cx,
        ))
        .when(is_local, |d| {
            let prof = profile.clone();
            let s = sid.clone();
            d.child(menu_item(
                "tctx-terminal",
                "Open in terminal".to_string(),
                false,
                false,
                p,
                move |this, _, cx| {
                    this.state.tab_context_menu = None;
                    this.open_session_in_terminal(&prof, &s, cx);
                },
                cx,
            ))
        })
        .child(menu_divider(p.stroke_divider))
        // Identity
        .child(menu_item(
            "tctx-rename",
            "Rename…".to_string(),
            false,
            false,
            p,
            {
                let prof = profile.clone();
                let s = sid.clone();
                let t = title.clone();
                move |this, win, cx| {
                    this.begin_rename_session_from_tab(prof.clone(), s.clone(), t.clone(), win, cx);
                }
            },
            cx,
        ))
        .child(menu_item(
            "tctx-pin",
            if is_pinned {
                "Unpin chat".to_string()
            } else {
                "Pin chat".to_string()
            },
            false,
            false,
            p,
            {
                let s = sid.clone();
                move |this, _, cx| {
                    this.state.tab_context_menu = None;
                    this.state.toggle_pin_session(&s);
                    cx.notify();
                }
            },
            cx,
        ))
        .child(menu_item(
            "tctx-unread",
            if is_unread {
                "Mark as read".to_string()
            } else {
                "Mark as unread".to_string()
            },
            false,
            false,
            p,
            {
                let prof = profile.clone();
                let s = sid.clone();
                move |this, _, cx| {
                    this.state.tab_context_menu = None;
                    this.toggle_session_unread(&prof, &s, cx);
                }
            },
            cx,
        ))
        .child(menu_item(
            "tctx-copy-id",
            if copied_id {
                "Copied ID ✓".to_string()
            } else {
                "Copy session ID".to_string()
            },
            false,
            false,
            p,
            {
                let s = sid.clone();
                move |this, _, cx| {
                    this.state.tab_context_menu = None;
                    this.copy_session_id(&s, cx);
                }
            },
            cx,
        ))
        .child(menu_divider(p.stroke_divider))
        // Work
        .child(menu_item(
            "tctx-project",
            "Move to project…".to_string(),
            false,
            false,
            p,
            {
                let prof = profile.clone();
                let s = sid.clone();
                move |this, _, cx| {
                    this.open_move_to_project_modal(prof.clone(), s.clone(), cx);
                }
            },
            cx,
        ))
        .child(menu_item(
            "tctx-branch",
            "Branch chat".to_string(),
            false,
            false,
            p,
            {
                let prof = profile.clone();
                let s = sid.clone();
                move |this, _, cx| {
                    this.state.tab_context_menu = None;
                    this.branch_session_for(&prof, &s, cx);
                }
            },
            cx,
        ))
        .child(menu_item(
            "tctx-export",
            "Export chat…".to_string(),
            false,
            false,
            p,
            {
                let prof = profile.clone();
                let s = sid.clone();
                move |this, _, cx| {
                    this.state.tab_context_menu = None;
                    this.prompt_export_session(prof.clone(), s.clone(), cx);
                }
            },
            cx,
        ))
        .child(menu_divider(p.stroke_divider))
        // Tab
        .child(menu_item(
            "tctx-reload",
            "Reload tab".to_string(),
            false,
            false,
            p,
            {
                let prof = profile.clone();
                let s = sid.clone();
                move |this, _, cx| {
                    this.state.tab_context_menu = None;
                    this.resume_session(&prof, &s, cx);
                }
            },
            cx,
        ))
        .child(menu_item(
            "tctx-close",
            "Close".to_string(),
            false,
            false,
            p,
            move |this, _, cx| {
                this.close_tab_at(idx, cx);
            },
            cx,
        ))
        .child(menu_item(
            "tctx-close-others",
            "Close others".to_string(),
            tab_count <= 1,
            false,
            p,
            move |this, _, cx| {
                this.close_other_tabs_at(idx, cx);
            },
            cx,
        ))
        .child(menu_item(
            "tctx-close-right",
            "Close to the right".to_string(),
            idx + 1 >= tab_count,
            false,
            p,
            move |this, _, cx| {
                this.close_tabs_to_right_of(idx, cx);
            },
            cx,
        ))
        .child(menu_item(
            "tctx-close-all",
            "Close all".to_string(),
            tab_count == 0,
            false,
            p,
            |this, _, cx| {
                this.close_all_tabs(cx);
            },
            cx,
        ))
        .child(menu_divider(p.stroke_divider))
        // Danger
        .child(menu_item(
            "tctx-archive",
            "Archive".to_string(),
            false,
            false,
            p,
            {
                let prof = profile.clone();
                let s = sid.clone();
                move |this, _, cx| {
                    this.state.tab_context_menu = None;
                    this.archive_session(&prof, &s, cx);
                }
            },
            cx,
        ));

    if menu.confirm_delete {
        let hover_cancel = to_hsla(p.surface_hover);
        let hover_del = to_hsla(p.danger_tint);
        let prof = profile.clone();
        let s = sid.clone();
        card = card.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(4.0))
                .px(px(4.0))
                .pt(px(2.0))
                .child(
                    div()
                        .id("tctx-delete-confirm")
                        .cursor_pointer()
                        .flex_1()
                        .px(px(8.0))
                        .py(px(5.0))
                        .rounded(px(5.0))
                        .bg(to_hsla(p.danger_tint))
                        .text_size(hermes_theme::ui_px(TYPE_META))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(to_hsla(p.text_danger))
                        .hover(move |st| st.bg(hover_del))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.state.tab_context_menu = None;
                            this.delete_session(&prof, &s, cx);
                        }))
                        .child("Confirm delete"),
                )
                .child(
                    div()
                        .id("tctx-delete-cancel")
                        .cursor_pointer()
                        .px(px(8.0))
                        .py(px(5.0))
                        .rounded(px(5.0))
                        .text_size(hermes_theme::ui_px(TYPE_META))
                        .text_color(to_hsla(p.text_secondary))
                        .hover(move |st| st.bg(hover_cancel))
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some(m) = &mut this.state.tab_context_menu {
                                m.confirm_delete = false;
                            }
                            cx.notify();
                        }))
                        .child("Cancel"),
                ),
        );
    } else {
        card = card.child(menu_item(
            "tctx-delete",
            "Delete".to_string(),
            false,
            true,
            p,
            |this, _, cx| {
                if let Some(m) = &mut this.state.tab_context_menu {
                    m.confirm_delete = true;
                }
                cx.notify();
            },
            cx,
        ));
    }

    Some(
        div()
            .id("tab-ctx-backdrop")
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .bottom_0()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.state.tab_context_menu = None;
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.state.tab_context_menu = None;
                    cx.notify();
                }),
            )
            .child(card),
    )
}

pub fn render_tab_rename_modal(
    view: &HermesAppView,
    cx: &mut Context<HermesAppView>,
) -> Option<gpui::Stateful<gpui::Div>> {
    if !view.state.renaming_from_tab || view.state.renaming_session.is_none() {
        return None;
    }
    let p = &view.state.palette;
    let hover = to_hsla(p.surface_hover);
    let modal = div()
        .id("tab-rename-card")
        .mt(px(72.0))
        .w(px(360.0))
        .p(px(16.0))
        .rounded(px(10.0))
        .bg(to_hsla(p.floating))
        .border_1()
        .border_color(to_hsla(p.stroke_floating))
        .shadow_lg()
        .flex()
        .flex_col()
        .gap(px(10.0))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(
            div()
                .text_size(hermes_theme::ui_px(14.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(to_hsla(p.text_primary))
                .child("Rename chat"),
        )
        .child(
            div()
                .w_full()
                .px(px(8.0))
                .py(px(6.0))
                .rounded(px(6.0))
                .bg(to_hsla(p.stage))
                .border_1()
                .border_color(to_hsla(p.stroke_control))
                .child(view.rename_input.clone()),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .justify_end()
                .gap(px(6.0))
                .child(
                    div()
                        .id("tab-rename-cancel")
                        .cursor_pointer()
                        .px(px(10.0))
                        .py(px(5.0))
                        .rounded(px(6.0))
                        .text_size(hermes_theme::ui_px(TYPE_META))
                        .text_color(to_hsla(p.text_secondary))
                        .hover(move |s| s.bg(hover))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.cancel_rename_session(cx);
                        }))
                        .child("Cancel"),
                )
                .child(
                    div()
                        .id("tab-rename-save")
                        .cursor_pointer()
                        .px(px(12.0))
                        .py(px(5.0))
                        .rounded(px(6.0))
                        .bg(to_hsla(p.surface_brand_selected))
                        .border_1()
                        .border_color(to_hsla(p.stroke_brand))
                        .text_size(hermes_theme::ui_px(TYPE_META))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(to_hsla(p.text_brand))
                        .hover(move |s| s.bg(hover))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.commit_rename_session(cx);
                        }))
                        .child("Save"),
                ),
        );

    Some(
        div()
            .id("tab-rename-backdrop")
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .bottom_0()
            .bg(gpui::hsla(0.0, 0.0, 0.0, 0.35))
            .flex()
            .flex_col()
            .items_center()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.cancel_rename_session(cx);
                }),
            )
            .child(modal),
    )
}
