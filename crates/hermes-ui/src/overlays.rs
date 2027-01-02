use gpui::{Context, FontWeight, SharedString, Window, div, prelude::*, px};
use hermes_protocol::fuzzy_rank;
use hermes_theme::{
    FONT_DISPLAY, FONT_MONO, PortalAccent, SidebarStyle, TYPE_BODY, TYPE_DISPLAY_SM, TYPE_META,
    to_hsla,
};

use crate::app_view::HermesAppView;
use crate::primitives::TextInput;
use crate::state::{ActiveOverlay, ConnectionBanner};

/// Compute the child index inside `#model-list-scroll` corresponding to `selected`,
/// accounting for provider header divs rendered when `query` is empty.
pub fn model_picker_scroll_index(
    flat: &[(String, String, String, String)],
    ranked_indices: &[usize],
    query: &str,
    selected: usize,
) -> usize {
    if !query.trim().is_empty() {
        return selected;
    }
    let mut headers = 0usize;
    let mut last_provider = "";
    for (row_i, &idx) in ranked_indices.iter().enumerate() {
        let prov = flat[idx].0.as_str();
        if prov != last_provider {
            last_provider = prov;
            headers += 1;
        }
        if row_i == selected {
            break;
        }
    }
    selected + headers
}

pub(crate) fn is_nous_reauth_error(msg: &str) -> bool {
    let lower = msg.to_ascii_lowercase();
    lower.contains("insufficient_scope")
        || lower.contains("sign in to nous")
        || (lower.contains("cloud machine pass")
            && (lower.contains("401") || lower.contains("403")))
}

pub fn render_status_banner(
    view: &HermesAppView,
    cx: &mut Context<HermesAppView>,
) -> Option<gpui::Div> {
    let p = &view.state.palette;
    let (label, bg, ink, show_retry, show_nous_reauth) = match &view.state.connection {
        ConnectionBanner::Connected => return None,
        ConnectionBanner::Booting => (
            "Starting Hermes gateway…".to_string(),
            p.surface_brand_selected,
            p.text_primary,
            false,
            false,
        ),
        ConnectionBanner::Connecting => (
            "Connecting to Hermes gateway…".to_string(),
            p.surface_brand_selected,
            p.text_primary,
            false,
            false,
        ),
        ConnectionBanner::Reconnecting {
            attempt,
            next_retry_ms,
        } => (
            format!(
                "Reconnecting (attempt {attempt}) in {}s…",
                (*next_retry_ms as f32 / 1000.0).ceil()
            ),
            p.badge_amber_fill,
            p.badge_amber_ink,
            true,
            false,
        ),
        ConnectionBanner::Degraded(msg) => (
            format!("Degraded: {msg}"),
            p.danger_tint,
            p.text_danger,
            true,
            is_nous_reauth_error(msg),
        ),
        ConnectionBanner::Exhausted(msg) => (
            format!("Could not connect to gateway: {msg}"),
            p.danger_tint,
            p.text_danger,
            true,
            is_nous_reauth_error(msg),
        ),
    };

    Some(
        div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .w_full()
            .px(px(16.0))
            .py(px(6.0))
            .bg(to_hsla(bg))
            .border_b_1()
            .border_color(to_hsla(p.stroke_divider))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(hermes_theme::ui_px(TYPE_META))
                    .text_color(to_hsla(ink))
                    .child(label),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_shrink_0()
                    .gap(px(8.0))
                    .when(show_nous_reauth, |d| {
                        d.child(
                            div()
                                .id("banner-nous-reauth")
                                .cursor_pointer()
                                .px(px(8.0))
                                .py(px(2.0))
                                .rounded(px(4.0))
                                .bg(to_hsla(p.surface_brand))
                                .text_size(hermes_theme::ui_px(TYPE_META))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(to_hsla(p.text_on_brand))
                                .on_click(cx.listener(|this, _, _win, cx| {
                                    this.state.active_page = crate::state::ActivePage::Settings;
                                    this.state.settings_tab = crate::state::SettingsTab::Accounts;
                                    if this.state.connection_id != "local" {
                                        if let Some(local_conn) = this
                                            .state
                                            .connection_registry
                                            .connections
                                            .iter()
                                            .find(|c| {
                                                c.kind == hermes_gateway::ConnectionKind::Local
                                            })
                                            .cloned()
                                        {
                                            this.switch_connection(local_conn, None, cx);
                                        }
                                        this.state.oauth_notice = Some(
                                            "Switched to This PC — click Re-auth on Nous Portal below."
                                                .to_string(),
                                        );
                                    } else {
                                        let _ = this.cmd_tx.send(
                                            crate::bridge::AppCommand::StartOAuthLogin {
                                                profile: "default".to_string(),
                                                provider_id: "nous".to_string(),
                                            },
                                        );
                                        this.state.oauth_notice = Some(
                                            "Opening Nous Portal sign-in…".to_string(),
                                        );
                                    }
                                    cx.notify();
                                }))
                                .child("Re-sign in to Nous"),
                        )
                    })
                    .when(show_retry, |d| {
                        d.child(
                            div()
                                .id("banner-retry")
                                .cursor_pointer()
                                .px(px(8.0))
                                .py(px(2.0))
                                .rounded(px(4.0))
                                .bg(to_hsla(p.surface_brand))
                                .text_size(hermes_theme::ui_px(TYPE_META))
                                .text_color(to_hsla(p.text_on_brand))
                                .on_click(cx.listener(|this, _, _win, cx| {
                                    this.request_reconnect(cx);
                                }))
                                .child("Retry"),
                        )
                    })
                    .child(
                        div()
                            .id("banner-logs")
                            .cursor_pointer()
                            .px(px(8.0))
                            .py(px(2.0))
                            .rounded(px(4.0))
                            .bg(to_hsla(p.surface_keycap))
                            .text_size(hermes_theme::ui_px(TYPE_META))
                            .text_color(to_hsla(p.text_secondary))
                            .on_click(|_, _, _| {
                                let _ = hermes_host::open_logs_dir();
                            })
                            .child("Logs"),
                    ),
            ),
    )
}

pub fn render_overlay(
    view: &HermesAppView,
    window: &mut Window,
    cx: &mut Context<HermesAppView>,
) -> Option<gpui::AnyElement> {
    match view.state.overlay {
        ActiveOverlay::None => None,
        ActiveOverlay::CommandPalette => {
            Some(render_command_palette(view, window, cx).into_any_element())
        }
        ActiveOverlay::ModelPicker => {
            Some(render_model_picker(view, window, cx).into_any_element())
        }
        ActiveOverlay::SessionPicker => {
            Some(render_session_picker(view, window, cx).into_any_element())
        }
        ActiveOverlay::FindBar => Some(render_find_bar(view, window, cx).into_any_element()),
        ActiveOverlay::ImageLightbox => {
            Some(render_image_lightbox(view, window, cx).into_any_element())
        }
        ActiveOverlay::VideoPlayer => {
            Some(render_video_player_modal(view, window, cx).into_any_element())
        }
        ActiveOverlay::Shortcuts => {
            Some(render_shortcuts_modal(view, cx).into_any_element())
        }
        ActiveOverlay::PreviewVaultPicker => {
            Some(render_preview_vault_picker(view, window, cx).into_any_element())
        }
    }
}

#[derive(Clone)]
pub enum PaletteCmd {
    NewChat,
    ModelPicker,
    SessionPicker,
    ToggleRightSidebar,
    ToggleSplit,
    ToggleTheme,
    SetAccent(PortalAccent),
    SetDensity(SidebarStyle),
    OpenPage(crate::state::ActivePage),
    OpenOpsTab(crate::state::OpsTab),
    Reconnect,
    OpenLogs,
    ToggleTimestamps,
    ChatFontLarger,
    ChatFontSmaller,
    ChatFontReset,
    UiTextLarger,
    UiTextSmaller,
    UiTextReset,
    ToggleSmoothAnimations,
    PopOutWindow,
    FindInPage,
    Shortcuts,
}

pub fn palette_items() -> Vec<(String, PaletteCmd)> {
    let mut items = vec![
        ("New chat (Ctrl+N)".to_string(), PaletteCmd::NewChat),
        ("Keyboard shortcuts (Ctrl+/)".to_string(), PaletteCmd::Shortcuts),
        ("Switch chat (Ctrl+P)".to_string(), PaletteCmd::SessionPicker),
        ("Switch model".to_string(), PaletteCmd::ModelPicker),
        (
            "Toggle right sidebar (Ctrl+\\)".to_string(),
            PaletteCmd::ToggleRightSidebar,
        ),
        (
            "Toggle split pane (Ctrl+Shift+\\)".to_string(),
            PaletteCmd::ToggleSplit,
        ),
        (
            "Toggle dark / light mode".to_string(),
            PaletteCmd::ToggleTheme,
        ),
        (
            "Find in transcript (Ctrl+F)".to_string(),
            PaletteCmd::FindInPage,
        ),
        ("Toggle timestamps".to_string(), PaletteCmd::ToggleTimestamps),
        (
            "Increase chat text size (Ctrl+=)".to_string(),
            PaletteCmd::ChatFontLarger,
        ),
        (
            "Decrease chat text size (Ctrl+-)".to_string(),
            PaletteCmd::ChatFontSmaller,
        ),
        (
            "Reset chat text size (Ctrl+0)".to_string(),
            PaletteCmd::ChatFontReset,
        ),
        (
            "Increase interface text scale".to_string(),
            PaletteCmd::UiTextLarger,
        ),
        (
            "Decrease interface text scale".to_string(),
            PaletteCmd::UiTextSmaller,
        ),
        (
            "Reset interface text scale (100%)".to_string(),
            PaletteCmd::UiTextReset,
        ),
        (
            "Toggle smooth chat animations".to_string(),
            PaletteCmd::ToggleSmoothAnimations,
        ),
        (
            "Pop out active chat window".to_string(),
            PaletteCmd::PopOutWindow,
        ),
        ("Reconnect gateway".to_string(), PaletteCmd::Reconnect),
        ("Open logs folder".to_string(), PaletteCmd::OpenLogs),
        (
            "Open Webhooks".to_string(),
            PaletteCmd::OpenOpsTab(crate::state::OpsTab::Webhooks),
        ),
        (
            "Open Command Center".to_string(),
            PaletteCmd::OpenOpsTab(crate::state::OpsTab::CommandCenter),
        ),
        (
            "Open Provider Usage".to_string(),
            PaletteCmd::OpenOpsTab(crate::state::OpsTab::Usage),
        ),
    ];
    for &pg in crate::state::ActivePage::ALL {
        items.push((format!("Go to: {}", pg.label()), PaletteCmd::OpenPage(pg)));
    }
    for &st in SidebarStyle::ALL {
        items.push((
            format!("Sidebar: {}", st.label()),
            PaletteCmd::SetDensity(st),
        ));
    }
    for &ac in PortalAccent::ALL {
        items.push((format!("Accent: {}", ac.label()), PaletteCmd::SetAccent(ac)));
    }
    items
}

fn render_command_palette(
    view: &HermesAppView,
    window: &mut Window,
    cx: &mut Context<HermesAppView>,
) -> gpui::Stateful<gpui::Div> {
    let p = &view.state.palette;
    let query = view.palette_input.read(cx).text.clone();
    let focused = view.palette_input.read(cx).focus_handle.is_focused(window);
    let fh = view.palette_input.read(cx).focus_handle.clone();
    let all = palette_items();
    let ranked = fuzzy_rank(&query, &all, |(label, _)| label);
    let hover = to_hsla(p.surface_hover);

    let sel = if ranked.is_empty() {
        0
    } else {
        view.state.overlay_selected.min(ranked.len() - 1)
    };

    let mut list = div()
        .id("palette-list-scroll")
        .flex()
        .flex_col()
        .gap(px(2.0))
        .max_h(px(340.0))
        .overflow_y_scroll()
        .track_scroll(&view.palette_scroll);

    for (row_i, (idx, _)) in ranked.iter().enumerate() {
        let (label, cmd) = all[*idx].clone();
        let is_sel = row_i == sel;
        list = list.child(
            div()
                .id(SharedString::from(format!("pal-{row_i}")))
                .cursor_pointer()
                .flex_shrink_0()
                .px(px(12.0))
                .py(px(8.0))
                .rounded(px(6.0))
                .bg(to_hsla(if is_sel {
                    p.surface_brand_selected
                } else {
                    p.elevated
                }))
                .hover(move |s| s.bg(hover))
                .on_click(cx.listener(move |this, _, win, cx| {
                    cx.stop_propagation();
                    this.exec_palette_cmd(cmd.clone(), win, cx);
                }))
                .text_size(hermes_theme::ui_px(TYPE_BODY))
                .text_color(to_hsla(p.text_primary))
                .truncate()
                .child(label),
        );
    }

    div()
        .id("palette-backdrop")
        .absolute()
        .top_0()
        .left_0()
        .right_0()
        .bottom_0()
        .flex()
        .items_start()
        .justify_center()
        .pt(px(88.0))
        .bg(to_hsla(p.backdrop))
        .on_click(cx.listener(|this, _, win, cx| {
            this.close_overlay(win, cx);
        }))
        .child(
            div()
                .id("palette-card")
                .w(px(540.0))
                .max_w(px(680.0))
                .p(px(16.0))
                .rounded(px(10.0))
                .bg(to_hsla(p.elevated))
                .border_1()
                .border_color(to_hsla(p.stroke_floating))
                .overflow_hidden()
                .flex()
                .flex_col()
                .gap(px(10.0))
                // Prevent clicks inside card from dismissing via backdrop handler.
                .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(|_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .font_family(FONT_DISPLAY)
                        .text_size(hermes_theme::ui_px(TYPE_DISPLAY_SM))
                        .text_color(to_hsla(p.text_primary))
                        .child("COMMAND PALETTE"),
                )
                .child(
                    div()
                        .id("palette-input")
                        .cursor_text()
                        .px(px(10.0))
                        .py(px(8.0))
                        .rounded(px(6.0))
                        .bg(to_hsla(p.surface_keycap))
                        .border_1()
                        .border_color(to_hsla(if focused {
                            p.stroke_brand
                        } else {
                            p.stroke_field
                        }))
                        .track_focus(&fh)
                        .on_click(cx.listener(|this, _, win, cx| {
                            cx.stop_propagation();
                            let h = this.palette_input.read(cx).focus_handle.clone();
                            win.focus(&h, cx);
                        }))
                        .on_key_down(cx.listener(|this, ev: &gpui::KeyDownEvent, win, cx| {
                            if ev.keystroke.key == "escape" {
                                cx.stop_propagation();
                                this.close_overlay(win, cx);
                                return;
                            }
                            this.palette_input
                                .update(cx, |inp, cx| inp.handle_key_down(ev, win, cx));
                        }))
                        .child(TextInput::interactive_box(&view.palette_input, p, focused, cx)),
                )
                .child(list),
        )
}

fn render_model_picker(
    view: &HermesAppView,
    window: &mut Window,
    cx: &mut Context<HermesAppView>,
) -> gpui::Stateful<gpui::Div> {
    let p = &view.state.palette;
    let query = view.model_input.read(cx).text.clone();
    let focused = view.model_input.read(cx).focus_handle.is_focused(window);
    let fh = view.model_input.read(cx).focus_handle.clone();
    let hover = to_hsla(p.surface_hover);

    let flat = view.state.flattened_models();
    let ranked = fuzzy_rank(&query, &flat, |(_, _, _, s)| s);
    let sel = if ranked.is_empty() {
        0
    } else {
        view.state.overlay_selected.min(ranked.len() - 1)
    };

    let mut list = div()
        .id("model-list-scroll")
        .flex()
        .flex_col()
        .gap(px(2.0))
        .max_h(px(360.0))
        .overflow_y_scroll()
        .track_scroll(&view.model_scroll);

    if ranked.is_empty() {
        list = list.child(
            div()
                .p(px(12.0))
                .text_size(hermes_theme::ui_px(TYPE_META))
                .text_color(to_hsla(p.text_tertiary))
                .child("No matching models reported by gateway."),
        );
    } else {
        let mut last_provider = String::new();
        for (row_i, (idx, _)) in ranked.iter().enumerate() {
            let (prov_slug, prov_name, model, _) = flat[*idx].clone();
            if query.trim().is_empty() && prov_slug != last_provider {
                last_provider = prov_slug.clone();
                list = list.child(
                    div()
                        .flex_shrink_0()
                        .px(px(10.0))
                        .pt(px(8.0))
                        .pb(px(3.0))
                        .text_size(hermes_theme::ui_px(11.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(to_hsla(p.text_quaternary))
                        .child(prov_name.to_ascii_uppercase()),
                );
            }
            let active = if view.state.model_picker_for_bot {
                model == view.state.bot_model_pick
            } else {
                model == view.state.active_model
            };
            let model_click = model.clone();
            let is_sel = row_i == sel;
            let bg = if is_sel {
                p.surface_brand_selected
            } else {
                p.elevated
            };
            list = list.child(
                div()
                    .id(SharedString::from(format!("mdl-{row_i}")))
                    .cursor_pointer()
                    .flex_shrink_0()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(10.0))
                    .w_full()
                    .px(px(12.0))
                    .py(px(7.0))
                    .rounded(px(6.0))
                    .bg(to_hsla(bg))
                    .when(active && !is_sel, |d| {
                        d.border_1().border_color(to_hsla(p.stroke_brand))
                    })
                    .hover(move |s| s.bg(hover))
                    .on_click(cx.listener(move |this, _, win, cx| {
                        cx.stop_propagation();
                        this.select_model(&prov_slug, &model_click, win, cx);
                    }))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_family(FONT_MONO)
                            .text_size(hermes_theme::ui_px(TYPE_META))
                            .text_color(to_hsla(p.text_primary))
                            .child(model.clone()),
                    )
                    .when(active, |d| {
                        d.child(
                            div()
                                .flex_shrink_0()
                                .px(px(6.0))
                                .py(px(1.0))
                                .rounded(px(4.0))
                                .bg(to_hsla(p.surface_brand))
                                .text_size(hermes_theme::ui_px(10.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(to_hsla(p.text_on_brand))
                                .child("Active"),
                        )
                    }),
            );
        }
    }

    div()
        .id("model-backdrop")
        .absolute()
        .top_0()
        .left_0()
        .right_0()
        .bottom_0()
        .flex()
        .items_start()
        .justify_center()
        .pt(px(88.0))
        .bg(to_hsla(p.backdrop))
        .on_click(cx.listener(|this, _, win, cx| {
            this.close_overlay(win, cx);
        }))
        .child(
            div()
                .id("model-card")
                .w(px(580.0))
                .p(px(16.0))
                .rounded(px(10.0))
                .bg(to_hsla(p.elevated))
                .border_1()
                .border_color(to_hsla(p.stroke_floating))
                .overflow_hidden()
                .flex()
                .flex_col()
                .gap(px(10.0))
                .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(|_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .font_family(FONT_DISPLAY)
                                .text_size(hermes_theme::ui_px(TYPE_DISPLAY_SM))
                                .text_color(to_hsla(p.text_primary))
                                .child(if view.state.model_picker_for_bot {
                                    "BOT DEFAULT MODEL"
                                } else {
                                    "SELECT MODEL (SESSION)"
                                }),
                        )
                        .child(
                            div()
                                .text_size(hermes_theme::ui_px(TYPE_META))
                                .text_color(to_hsla(p.text_quaternary))
                                .child(format!("{} models", ranked.len())),
                        ),
                )
                .child(
                    div()
                        .id("model-input")
                        .cursor_text()
                        .px(px(10.0))
                        .py(px(8.0))
                        .rounded(px(6.0))
                        .bg(to_hsla(p.surface_keycap))
                        .border_1()
                        .border_color(to_hsla(if focused {
                            p.stroke_brand
                        } else {
                            p.stroke_field
                        }))
                        .track_focus(&fh)
                        .on_click(cx.listener(|this, _, win, cx| {
                            cx.stop_propagation();
                            let h = this.model_input.read(cx).focus_handle.clone();
                            win.focus(&h, cx);
                        }))
                        .on_key_down(cx.listener(|this, ev: &gpui::KeyDownEvent, win, cx| {
                            if ev.keystroke.key == "escape" {
                                cx.stop_propagation();
                                this.close_overlay(win, cx);
                                return;
                            }
                            this.model_input
                                .update(cx, |inp, cx| inp.handle_key_down(ev, win, cx));
                        }))
                        .child(TextInput::interactive_box(&view.model_input, p, focused, cx)),
                )
                .child(list),
        )
}

fn render_find_bar(
    view: &HermesAppView,
    window: &mut Window,
    cx: &mut Context<HermesAppView>,
) -> gpui::Div {
    let p = &view.state.palette;
    let focused = view.find_input.read(cx).focus_handle.is_focused(window);
    let fh = view.find_input.read(cx).focus_handle.clone();
    let count_lbl = if view.state.find_matches.is_empty() {
        "0".to_string()
    } else {
        format!(
            "{}/{}",
            view.state.find_cursor + 1,
            view.state.find_matches.len()
        )
    };

    div()
        .absolute()
        .top(px(82.0))
        .right(px(24.0))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .px(px(10.0))
        .py(px(6.0))
        .rounded(px(8.0))
        .bg(to_hsla(p.floating))
        .border_1()
        .border_color(to_hsla(p.stroke_floating))
        .child(
            div()
                .id("find-input")
                .cursor_text()
                .w(px(210.0))
                .px(px(6.0))
                .py(px(2.0))
                .rounded(px(4.0))
                .track_focus(&fh)
                .on_click(cx.listener(|this, _, win, cx| {
                    cx.stop_propagation();
                    let h = this.find_input.read(cx).focus_handle.clone();
                    win.focus(&h, cx);
                }))
                .on_key_down(cx.listener(|this, ev: &gpui::KeyDownEvent, win, cx| {
                    if ev.keystroke.key == "escape" {
                        cx.stop_propagation();
                        this.close_overlay(win, cx);
                        return;
                    }
                    if ev.keystroke.key == "enter" && ev.keystroke.modifiers.shift {
                        cx.stop_propagation();
                        this.step_find_match(-1, cx);
                        return;
                    }
                    this.find_input
                        .update(cx, |inp, cx| inp.handle_key_down(ev, win, cx));
                }))
                .child(TextInput::interactive_box(&view.find_input, p, focused, cx)),
        )
        .child(
            div()
                .font_family(FONT_MONO)
                .text_size(hermes_theme::ui_px(TYPE_META))
                .text_color(to_hsla(p.text_tertiary))
                .child(count_lbl),
        )
        .child(
            div()
                .id("find-prev")
                .cursor_pointer()
                .px(px(4.0))
                .text_size(hermes_theme::ui_px(TYPE_META))
                .text_color(to_hsla(p.text_secondary))
                .on_click(cx.listener(|this, _, _win, cx| {
                    this.step_find_match(-1, cx);
                }))
                .child("↑"),
        )
        .child(
            div()
                .id("find-next")
                .cursor_pointer()
                .px(px(4.0))
                .text_size(hermes_theme::ui_px(TYPE_META))
                .text_color(to_hsla(p.text_secondary))
                .on_click(cx.listener(|this, _, _win, cx| {
                    this.step_find_match(1, cx);
                }))
                .child("↓"),
        )
        .child(
            div()
                .id("find-close")
                .cursor_pointer()
                .px(px(4.0))
                .text_color(to_hsla(p.text_secondary))
                .on_click(cx.listener(|this, _, win, cx| {
                    this.close_overlay(win, cx);
                }))
                .child("×"),
        )
}

fn render_session_picker(
    view: &HermesAppView,
    window: &mut Window,
    cx: &mut Context<HermesAppView>,
) -> gpui::Stateful<gpui::Div> {
    let p = &view.state.palette;
    let query = view.session_picker_input.read(cx).text.trim().to_string();
    let q_low = query.to_ascii_lowercase();
    let focused = view
        .session_picker_input
        .read(cx)
        .focus_handle
        .is_focused(window);
    let fh = view.session_picker_input.read(cx).focus_handle.clone();
    let hover = to_hsla(p.surface_hover);

    let mut rows: Vec<(String, String, String)> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for (prof, srows) in &view.state.sessions_by_profile {
        for r in srows {
            let title = r.display_title().to_string();
            if (q_low.is_empty() || title.to_ascii_lowercase().contains(&q_low))
                && seen.insert(r.id.clone())
            {
                rows.push((prof.clone(), r.id.clone(), title));
            }
        }
    }
    for r in &view.state.session_search_results {
        if seen.insert(r.id.clone()) {
            rows.push((
                view.state.active_profile.clone(),
                r.id.clone(),
                r.display_title().to_string(),
            ));
        }
    }

    let mut list = div()
        .id("sp-list-scroll")
        .flex()
        .flex_col()
        .gap(px(2.0))
        .max_h(px(340.0))
        .overflow_y_scroll();

    if rows.is_empty() {
        list = list.child(
            div()
                .px(px(12.0))
                .py(px(10.0))
                .text_size(hermes_theme::ui_px(TYPE_META))
                .text_color(to_hsla(p.text_tertiary))
                .child("No matching chats."),
        );
    }
    for (i, (prof, sid, title)) in rows.into_iter().take(40).enumerate() {
        let prof_click = prof.clone();
        list = list.child(
            div()
                .id(SharedString::from(format!("sp-row-{i}")))
                .cursor_pointer()
                .flex_shrink_0()
                .flex()
                .flex_row()
                .justify_between()
                .gap(px(8.0))
                .px(px(12.0))
                .py(px(7.0))
                .rounded(px(6.0))
                .hover(move |s| s.bg(hover))
                .on_click(cx.listener(move |this, _, win, cx| {
                    cx.stop_propagation();
                    this.close_overlay(win, cx);
                    this.resume_session(&prof_click, &sid, cx);
                }))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(hermes_theme::ui_px(TYPE_BODY))
                        .text_color(to_hsla(p.text_primary))
                        .child(title),
                )
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(hermes_theme::ui_px(10.0))
                        .text_color(to_hsla(p.text_tertiary))
                        .child(prof),
                ),
        );
    }

    div()
        .id("sp-backdrop")
        .absolute()
        .top_0()
        .left_0()
        .right_0()
        .bottom_0()
        .flex()
        .items_start()
        .justify_center()
        .pt(px(88.0))
        .bg(to_hsla(p.backdrop))
        .on_click(cx.listener(|this, _, win, cx| {
            this.close_overlay(win, cx);
        }))
        .child(
            div()
                .id("sp-card")
                .w(px(540.0))
                .max_w(px(680.0))
                .p(px(16.0))
                .rounded(px(10.0))
                .bg(to_hsla(p.elevated))
                .border_1()
                .border_color(to_hsla(p.stroke_floating))
                .flex()
                .flex_col()
                .gap(px(10.0))
                .on_click(|_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .font_family(FONT_DISPLAY)
                        .text_size(hermes_theme::ui_px(TYPE_DISPLAY_SM))
                        .text_color(to_hsla(p.text_primary))
                        .child("SWITCH CHAT"),
                )
                .child(
                    div()
                        .id("sp-input-box")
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
                        .on_key_down(cx.listener(|this, ev, win, cx| {
                            this.session_picker_input
                                .update(cx, |inp, cx| inp.handle_key_down(ev, win, cx));
                        }))
                        .child(TextInput::interactive_box(
                            &view.session_picker_input,
                            p,
                            focused,
                            cx,
                        )),
                )
                .child(list),
        )
}

/// Deterministic centered geometry `(x, y, width, height)` for the embedded video player modal.
pub fn video_modal_rect(vp_w: f32, vp_h: f32) -> (f32, f32, f32, f32) {
    let w = (vp_w * 0.84)
        .clamp(360.0, 1120.0)
        .min((vp_w - 24.0).max(200.0));
    let h = (vp_h * 0.80)
        .clamp(260.0, 760.0)
        .min((vp_h - 24.0).max(160.0));
    let x = ((vp_w - w) * 0.5).max(0.0);
    let y = ((vp_h - h) * 0.5).max(0.0);
    (x, y, w, h)
}

fn unique_download_path(dir: &std::path::Path, raw_name: &str) -> std::path::PathBuf {
    let base_name = std::path::Path::new(raw_name)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("image.png");
    let sanitized: String = base_name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let clean = if sanitized.trim_matches('.').is_empty() {
        "image.png".to_string()
    } else {
        sanitized
    };
    let candidate = dir.join(&clean);
    if !candidate.exists() {
        return candidate;
    }
    let p = std::path::Path::new(&clean);
    let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("image");
    let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("png");
    for i in 1..1000u32 {
        let next = dir.join(format!("{stem}-{i}.{ext}"));
        if !next.exists() {
            return next;
        }
    }
    dir.join(format!("{stem}-copy.{ext}"))
}

fn render_image_lightbox(
    view: &HermesAppView,
    _window: &mut Window,
    cx: &mut Context<HermesAppView>,
) -> gpui::Stateful<gpui::Div> {
    let p = &view.state.palette;
    let hover = to_hsla(p.surface_hover);
    let Some(lb) = view.state.image_lightbox.clone() else {
        return div().id("img-lightbox-empty");
    };
    let zoom = lb.zoom;
    let zoom_label = lb.zoom_label();
    let local_ext = lb.local_path.clone();
    let remote_ext = lb.remote_url.clone();
    let has_ext = local_ext.is_some() || remote_ext.is_some();
    let save_local = lb.local_path.clone();
    let save_remote = lb.remote_url.clone();
    let save_label = lb.label.clone();
    let save_source = lb.source.clone();

    let stage = if zoom <= 0.0 {
        div()
            .id("img-lb-stage-fit")
            .flex_1()
            .w_full()
            .h_full()
            .flex()
            .items_center()
            .justify_center()
            .overflow_hidden()
            .cursor_pointer()
            .on_scroll_wheel(cx.listener(|this, ev: &gpui::ScrollWheelEvent, _win, cx| {
                let dy = ev.delta.pixel_delta(px(20.0)).y;
                if let Some(ref mut s) = this.state.image_lightbox {
                    if dy > px(0.0) {
                        s.step_zoom_in();
                    } else if dy < px(0.0) {
                        s.step_zoom_out();
                    }
                }
                cx.notify();
            }))
            .on_click(cx.listener(|this, _, _win, cx| {
                cx.stop_propagation();
                if let Some(ref mut s) = this.state.image_lightbox {
                    s.zoom = 1.5;
                }
                cx.notify();
            }))
            .child(
                gpui::img(lb.source)
                    .max_w_full()
                    .max_h_full()
                    .object_fit(gpui::ObjectFit::Contain),
            )
    } else {
        let w = (920.0 * zoom).clamp(220.0, 3680.0);
        let h = (640.0 * zoom).clamp(160.0, 2560.0);
        div()
            .id("img-lb-stage-zoom")
            .flex_1()
            .w_full()
            .h_full()
            .overflow_scroll()
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .on_scroll_wheel(cx.listener(|this, ev: &gpui::ScrollWheelEvent, _win, cx| {
                let dy = ev.delta.pixel_delta(px(20.0)).y;
                if let Some(ref mut s) = this.state.image_lightbox {
                    if dy > px(0.0) {
                        s.step_zoom_in();
                    } else if dy < px(0.0) {
                        s.step_zoom_out();
                    }
                }
                cx.notify();
            }))
            .on_click(cx.listener(|this, _, _win, cx| {
                cx.stop_propagation();
                if let Some(ref mut s) = this.state.image_lightbox {
                    s.reset_fit();
                }
                cx.notify();
            }))
            .child(
                gpui::img(lb.source)
                    .w(px(w))
                    .h(px(h))
                    .object_fit(gpui::ObjectFit::Contain),
            )
    };

    div()
        .id("img-lightbox-backdrop")
        .absolute()
        .top_0()
        .left_0()
        .w_full()
        .h_full()
        .flex()
        .flex_col()
        .bg(gpui::rgba(0x000000d4))
        .on_click(cx.listener(|this, _, win, cx| {
            this.close_overlay(win, cx);
        }))
        .child(
            div()
                .id("img-lb-toolbar")
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(10.0))
                .w_full()
                .h(px(44.0))
                .px(px(14.0))
                .bg(to_hsla(p.elevated))
                .border_b_1()
                .border_color(to_hsla(p.stroke_divider))
                .on_click(|_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .font_family(FONT_MONO)
                        .text_size(hermes_theme::ui_px(TYPE_META))
                        .text_color(to_hsla(p.text_primary))
                        .child(lb.label),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(4.0))
                        .flex_shrink_0()
                        .child(
                            div()
                                .id("img-lb-out")
                                .cursor_pointer()
                                .px(px(8.0))
                                .py(px(3.0))
                                .rounded(px(4.0))
                                .bg(to_hsla(p.surface_keycap))
                                .text_size(hermes_theme::ui_px(TYPE_META))
                                .text_color(to_hsla(p.text_primary))
                                .hover(move |s| s.bg(hover))
                                .on_click(cx.listener(|this, _, _win, cx| {
                                    if let Some(ref mut s) = this.state.image_lightbox {
                                        s.step_zoom_out();
                                    }
                                    cx.notify();
                                }))
                                .child("−"),
                        )
                        .child(
                            div()
                                .id("img-lb-fit")
                                .cursor_pointer()
                                .px(px(8.0))
                                .py(px(3.0))
                                .rounded(px(4.0))
                                .bg(to_hsla(if zoom <= 0.0 {
                                    p.surface_brand_selected
                                } else {
                                    p.surface_keycap
                                }))
                                .text_size(hermes_theme::ui_px(TYPE_META))
                                .text_color(to_hsla(if zoom <= 0.0 {
                                    p.text_brand
                                } else {
                                    p.text_secondary
                                }))
                                .on_click(cx.listener(|this, _, _win, cx| {
                                    if let Some(ref mut s) = this.state.image_lightbox {
                                        s.reset_fit();
                                    }
                                    cx.notify();
                                }))
                                .child("Fit"),
                        )
                        .child(
                            div()
                                .id("img-lb-100")
                                .cursor_pointer()
                                .px(px(8.0))
                                .py(px(3.0))
                                .rounded(px(4.0))
                                .bg(to_hsla(if (zoom - 1.0).abs() < 0.01 {
                                    p.surface_brand_selected
                                } else {
                                    p.surface_keycap
                                }))
                                .text_size(hermes_theme::ui_px(TYPE_META))
                                .text_color(to_hsla(p.text_secondary))
                                .on_click(cx.listener(|this, _, _win, cx| {
                                    if let Some(ref mut s) = this.state.image_lightbox {
                                        s.zoom = 1.0;
                                    }
                                    cx.notify();
                                }))
                                .child("100%"),
                        )
                        .child(
                            div()
                                .id("img-lb-in")
                                .cursor_pointer()
                                .px(px(8.0))
                                .py(px(3.0))
                                .rounded(px(4.0))
                                .bg(to_hsla(p.surface_keycap))
                                .text_size(hermes_theme::ui_px(TYPE_META))
                                .text_color(to_hsla(p.text_primary))
                                .hover(move |s| s.bg(hover))
                                .on_click(cx.listener(|this, _, _win, cx| {
                                    if let Some(ref mut s) = this.state.image_lightbox {
                                        s.step_zoom_in();
                                    }
                                    cx.notify();
                                }))
                                .child("+"),
                        )
                        .child(
                            div()
                                .px(px(7.0))
                                .py(px(3.0))
                                .rounded(px(4.0))
                                .bg(to_hsla(p.surface_machine))
                                .font_family(FONT_MONO)
                                .text_size(hermes_theme::ui_px(11.0))
                                .text_color(to_hsla(p.text_tertiary))
                                .child(zoom_label),
                        )
                        .when(has_ext, |d| {
                            d.child(
                                div()
                                    .id("img-lb-ext")
                                    .cursor_pointer()
                                    .px(px(8.0))
                                    .py(px(3.0))
                                    .rounded(px(4.0))
                                    .bg(to_hsla(p.surface_keycap))
                                    .text_size(hermes_theme::ui_px(TYPE_META))
                                    .text_color(to_hsla(p.text_brand))
                                    .hover(move |s| s.bg(hover))
                                    .on_click(move |_, _, _| {
                                        if let Some(ref path) = local_ext {
                                            let _ = hermes_host::open_local_file(path);
                                        } else if let Some(ref url) = remote_ext {
                                            let _ = hermes_host::open_external_url(url);
                                        }
                                    })
                                    .child("Open"),
                            )
                        })
                        .child(
                            div()
                                .id("img-lb-save")
                                .cursor_pointer()
                                .px(px(8.0))
                                .py(px(3.0))
                                .rounded(px(4.0))
                                .bg(to_hsla(p.surface_keycap))
                                .text_size(hermes_theme::ui_px(TYPE_META))
                                .text_color(to_hsla(p.text_primary))
                                .hover(move |s| s.bg(hover))
                                .on_click(cx.listener(move |this, _, _win, cx| {
                                    let Some(dir) = dirs::download_dir().or_else(dirs::home_dir)
                                    else {
                                        return;
                                    };
                                    let dest = unique_download_path(&dir, &save_label);
                                    let saved = if let Some(ref lp) = save_local {
                                        std::fs::copy(lp, &dest).is_ok()
                                    } else if let Some(ref rurl) = save_remote
                                        && let Some(gpui::ImageSource::Image(img)) =
                                            this.state.remote_images.get(rurl)
                                    {
                                        std::fs::write(&dest, img.bytes()).is_ok()
                                    } else if let gpui::ImageSource::Image(img) = &save_source {
                                        std::fs::write(&dest, img.bytes()).is_ok()
                                    } else {
                                        false
                                    };
                                    if saved {
                                        let name = dest
                                            .file_name()
                                            .and_then(|n| n.to_str())
                                            .unwrap_or("image");
                                        this.state.copied_feedback =
                                            Some(format!("Saved {name}"));
                                        cx.notify();
                                    }
                                }))
                                .child("Save"),
                        )
                        .child(
                            div()
                                .id("img-lb-close")
                                .cursor_pointer()
                                .px(px(9.0))
                                .py(px(3.0))
                                .rounded(px(4.0))
                                .bg(to_hsla(p.surface_keycap))
                                .text_size(hermes_theme::ui_px(TYPE_META))
                                .text_color(to_hsla(p.text_primary))
                                .hover(move |s| s.bg(hover))
                                .on_click(cx.listener(|this, _, win, cx| {
                                    this.close_overlay(win, cx);
                                }))
                                .child("×"),
                        ),
                ),
        )
        .child(stage)
}

fn render_video_player_modal(
    view: &HermesAppView,
    window: &mut Window,
    cx: &mut Context<HermesAppView>,
) -> gpui::Stateful<gpui::Div> {
    let p = &view.state.palette;
    let hover = to_hsla(p.surface_hover);
    let Some(vp_state) = view.state.video_player.clone() else {
        return div().id("vid-modal-empty");
    };
    let vp = window.viewport_size();
    let (mx, my, mw, mh) = video_modal_rect(f32::from(vp.width), f32::from(vp.height));
    let local_ext = vp_state.local_path.clone();
    let remote_ext = vp_state.remote_url.clone();
    let has_ext = local_ext.is_some() || remote_ext.is_some();

    div()
        .id("vid-modal-backdrop")
        .absolute()
        .top_0()
        .left_0()
        .w_full()
        .h_full()
        .bg(gpui::rgba(0x000000cc))
        .on_click(cx.listener(|this, _, win, cx| {
            this.close_overlay(win, cx);
        }))
        .child(
            div()
                .id("vid-modal-frame")
                .absolute()
                .left(px(mx))
                .top(px(my))
                .w(px(mw))
                .h(px(mh))
                .flex()
                .flex_col()
                .rounded(px(10.0))
                .border_1()
                .border_color(to_hsla(p.stroke_divider))
                .bg(gpui::rgb(0x000000))
                .overflow_hidden()
                .on_click(|_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap(px(10.0))
                        .w_full()
                        .h(px(44.0))
                        .flex_shrink_0()
                        .px(px(14.0))
                        .bg(to_hsla(p.elevated))
                        .border_b_1()
                        .border_color(to_hsla(p.stroke_divider))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .font_family(FONT_MONO)
                                .text_size(hermes_theme::ui_px(TYPE_META))
                                .text_color(to_hsla(p.text_primary))
                                .child(vp_state.label),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(6.0))
                                .flex_shrink_0()
                                .when(has_ext, |d| {
                                    d.child(
                                        div()
                                            .id("vid-modal-ext")
                                            .cursor_pointer()
                                            .px(px(8.0))
                                            .py(px(3.0))
                                            .rounded(px(4.0))
                                            .bg(to_hsla(p.surface_keycap))
                                            .text_size(hermes_theme::ui_px(TYPE_META))
                                            .text_color(to_hsla(p.text_brand))
                                            .hover(move |s| s.bg(hover))
                                            .on_click(move |_, _, _| {
                                                if let Some(ref path) = local_ext {
                                                    let _ = hermes_host::open_local_file(path);
                                                } else if let Some(ref url) = remote_ext {
                                                    let _ = hermes_host::open_external_url(url);
                                                }
                                            })
                                            .child("Open externally"),
                                    )
                                })
                                .child(
                                    div()
                                        .id("vid-modal-close")
                                        .cursor_pointer()
                                        .px(px(9.0))
                                        .py(px(3.0))
                                        .rounded(px(4.0))
                                        .bg(to_hsla(p.surface_keycap))
                                        .text_size(hermes_theme::ui_px(TYPE_META))
                                        .text_color(to_hsla(p.text_primary))
                                        .hover(move |s| s.bg(hover))
                                        .on_click(cx.listener(|this, _, win, cx| {
                                            this.close_overlay(win, cx);
                                        }))
                                        .child("×"),
                                ),
                        ),
                )
                .when(vp_state.is_audio, |d| {
                    let cur_vibe = view.state.prefs.audio_visualizer;
                    d.child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(6.0))
                            .w_full()
                            .h(px(36.0))
                            .flex_shrink_0()
                            .px(px(12.0))
                            .bg(to_hsla(p.sidebar))
                            .border_b_1()
                            .border_color(to_hsla(p.stroke_divider))
                            .overflow_hidden()
                            .children(crate::state::AudioVisualizerMode::ALL.iter().map(
                                |&mode| {
                                    let active = cur_vibe == mode;
                                    div()
                                        .id(SharedString::from(format!(
                                            "aud-vibe-{}",
                                            mode.slug()
                                        )))
                                        .cursor_pointer()
                                        .flex_shrink_0()
                                        .px(px(8.0))
                                        .py(px(3.0))
                                        .rounded_full()
                                        .bg(to_hsla(if active {
                                            p.surface_brand
                                        } else {
                                            p.surface_keycap
                                        }))
                                        .text_size(hermes_theme::ui_px(11.0))
                                        .font_weight(if active {
                                            FontWeight::SEMIBOLD
                                        } else {
                                            FontWeight::NORMAL
                                        })
                                        .text_color(to_hsla(if active {
                                            p.text_on_brand
                                        } else {
                                            p.text_secondary
                                        }))
                                        .hover(move |s| s.bg(hover))
                                        .on_click(cx.listener(move |this, _, _win, cx| {
                                            this.set_audio_visualizer(mode, cx);
                                        }))
                                        .child(mode.label())
                                },
                            )),
                    )
                })
                .child(
                    div()
                        .flex_1()
                        .w_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(gpui::rgb(0x000000))
                        .text_size(hermes_theme::ui_px(TYPE_META))
                        .text_color(to_hsla(p.text_tertiary))
                        .child(if let Some(ref err) = view.video_webview_error {
                            err.clone()
                        } else if !cfg!(windows) {
                            "Embedded WebView2 video playback is Windows-only. Click Open externally."
                                .to_string()
                        } else if view.video_webview_creating || view.video_webview.is_none() {
                            "Loading video player…".to_string()
                        } else {
                            String::new()
                        }),
                ),
        )
}

fn render_shortcuts_modal(
    view: &HermesAppView,
    cx: &mut Context<HermesAppView>,
) -> gpui::Stateful<gpui::Div> {
    let p = &view.state.palette;
    let sections: &[(&str, &[(&str, &str)])] = &[
        (
            "Chat & Tabs",
            &[
                ("New chat", "Ctrl+N"),
                ("Close active tab", "Ctrl+W"),
                ("Cycle tabs", "Ctrl+Tab / Ctrl+Shift+Tab"),
                ("Move active tab", "Ctrl+Shift+PgUp / PgDn"),
                ("Find in transcript", "Ctrl+F"),
            ],
        ),
        (
            "Overlays & Navigation",
            &[
                ("Command palette", "Ctrl+K"),
                ("Switch chat", "Ctrl+P"),
                ("Keyboard shortcuts", "Ctrl+/ or Ctrl+?"),
                ("Close overlay", "Esc"),
            ],
        ),
        (
            "Layout & Typography",
            &[
                ("Toggle left sidebar", "Ctrl+B"),
                ("Toggle right sidebar", "Ctrl+\\"),
                ("Toggle split pane", "Ctrl+Shift+\\"),
                ("Chat text size", "Ctrl++ / Ctrl+- / Ctrl+0"),
            ],
        ),
        (
            "Composer",
            &[
                ("Send message", "Enter"),
                ("New line", "Shift+Enter"),
                ("Paste image", "Ctrl+V"),
                ("Attach files", "Drag & drop onto window"),
            ],
        ),
    ];
    let mut grid = div().flex().flex_col().gap(px(12.0));
    for (title, rows) in sections {
        let mut sec = div()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(
                div()
                    .text_size(hermes_theme::ui_px(TYPE_META))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(to_hsla(p.text_brand))
                    .child(*title),
            );
        for (label, keys) in *rows {
            sec = sec.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(12.0))
                    .px(px(8.0))
                    .py(px(4.0))
                    .rounded(px(5.0))
                    .bg(to_hsla(p.surface_keycap))
                    .child(
                        div()
                            .text_size(hermes_theme::ui_px(TYPE_BODY))
                            .text_color(to_hsla(p.text_primary))
                            .child(*label),
                    )
                    .child(
                        div()
                            .font_family(FONT_MONO)
                            .text_size(hermes_theme::ui_px(11.0))
                            .text_color(to_hsla(p.text_secondary))
                            .child(*keys),
                    ),
            );
        }
        grid = grid.child(sec);
    }

    div()
        .id("shortcuts-backdrop")
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .bg(gpui::hsla(0.0, 0.0, 0.0, 0.55))
        .on_click(cx.listener(|this, _, _win, cx| {
            this.state.overlay = ActiveOverlay::None;
            cx.notify();
        }))
        .child(
            div()
                .id("shortcuts-card")
                .flex()
                .flex_col()
                .gap(px(14.0))
                .w(px(480.0))
                .max_w(px(560.0))
                .p(px(18.0))
                .rounded(px(12.0))
                .bg(to_hsla(p.elevated))
                .border_1()
                .border_color(to_hsla(p.stroke_divider))
                .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .font_family(FONT_DISPLAY)
                                .text_size(hermes_theme::ui_px(TYPE_DISPLAY_SM))
                                .text_color(to_hsla(p.text_primary))
                                .child("KEYBOARD SHORTCUTS"),
                        )
                        .child(
                            div()
                                .id("shortcuts-close")
                                .cursor_pointer()
                                .px(px(8.0))
                                .py(px(3.0))
                                .rounded(px(4.0))
                                .bg(to_hsla(p.surface_keycap))
                                .text_size(hermes_theme::ui_px(TYPE_META))
                                .text_color(to_hsla(p.text_secondary))
                                .on_click(cx.listener(|this, _, _win, cx| {
                                    this.state.overlay = ActiveOverlay::None;
                                    cx.notify();
                                }))
                                .child("Esc"),
                        ),
                )
                .child(grid),
        )
}

fn render_preview_vault_picker(
    view: &HermesAppView,
    window: &mut Window,
    cx: &mut Context<HermesAppView>,
) -> gpui::Stateful<gpui::Div> {
    let p = &view.state.palette;
    let pv = &view.state.preview_vault_ui;
    let hover = to_hsla(p.surface_hover);
    let host_label = pv
        .origin
        .strip_prefix("https://")
        .or_else(|| pv.origin.strip_prefix("http://"))
        .unwrap_or(&pv.origin)
        .to_string();

    let card = div()
        .id("preview-vault-card")
        .flex()
        .flex_col()
        .w(px(400.0))
        .max_h(px(480.0))
        .p(px(16.0))
        .gap(px(10.0))
        .rounded(px(10.0))
        .bg(to_hsla(p.sidebar))
        .border_1()
        .border_color(to_hsla(p.stroke_field))
        .on_click(|_, _, cx| cx.stop_propagation())
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_size(hermes_theme::ui_px(TYPE_BODY))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(to_hsla(p.text_primary))
                        .child(if let Some(ref src) = pv.unlock_target {
                            format!("Unlock {}", src.display_name)
                        } else {
                            format!("Autofill · {host_label}")
                        }),
                )
                .child(
                    div()
                        .id("preview-vault-close")
                        .cursor_pointer()
                        .px(px(8.0))
                        .py(px(3.0))
                        .rounded(px(4.0))
                        .bg(to_hsla(p.surface_keycap))
                        .text_size(hermes_theme::ui_px(TYPE_META))
                        .text_color(to_hsla(p.text_secondary))
                        .hover(move |s| s.bg(hover))
                        .on_click(cx.listener(|this, _, win, cx| {
                            this.close_overlay(win, cx);
                        }))
                        .child("Esc"),
                ),
        );

    let body = if pv.unlock_target.is_some() {
        let pw_focused = view
            .preview_vault_pw_input
            .read(cx)
            .focus_handle
            .is_focused(window);
        let pw_fh = view.preview_vault_pw_input.read(cx).focus_handle.clone();
        let busy = pv.unlock_busy;
        let can_submit = !busy && !view.preview_vault_pw_input.read(cx).text.is_empty();
        card.child(
            div()
                .text_size(hermes_theme::ui_px(TYPE_META))
                .text_color(to_hsla(p.text_secondary))
                .child("Enter your master password to unlock this manager for the session."),
        )
        .child(
            div()
                .id("preview-vault-pw-box")
                .w_full()
                .px(px(10.0))
                .py(px(6.0))
                .rounded(px(6.0))
                .bg(to_hsla(p.surface_keycap))
                .border_1()
                .border_color(to_hsla(if pw_focused {
                    p.stroke_brand
                } else {
                    p.stroke_field
                }))
                .track_focus(&pw_fh)
                .on_click(cx.listener(|this, _, win, cx| {
                    let fh = this.preview_vault_pw_input.read(cx).focus_handle.clone();
                    win.focus(&fh, cx);
                }))
                .on_key_down(cx.listener(|this, ev, win, cx| {
                    this.preview_vault_pw_input
                        .update(cx, |inp, cx| inp.handle_key_down(ev, win, cx));
                }))
                .child(TextInput::interactive_box(
                    &view.preview_vault_pw_input,
                    p,
                    pw_focused,
                    cx,
                )),
        )
        .when_some(pv.unlock_error.clone(), |d, err| {
            d.child(
                div()
                    .px(px(8.0))
                    .py(px(5.0))
                    .rounded(px(5.0))
                    .bg(to_hsla(p.danger_tint))
                    .text_size(hermes_theme::ui_px(TYPE_META))
                    .text_color(to_hsla(p.text_danger))
                    .child(err),
            )
        })
        .child(
            div()
                .flex()
                .flex_row()
                .justify_end()
                .gap(px(8.0))
                .child(
                    div()
                        .id("preview-vault-unlock-back")
                        .cursor_pointer()
                        .px(px(10.0))
                        .py(px(5.0))
                        .rounded(px(5.0))
                        .bg(to_hsla(p.surface_keycap))
                        .text_size(hermes_theme::ui_px(TYPE_META))
                        .text_color(to_hsla(p.text_secondary))
                        .hover(move |s| s.bg(hover))
                        .on_click(cx.listener(|this, _, _win, cx| {
                            this.preview_vault_pw_input.update(cx, |i, cx| i.clear(cx));
                            this.state.preview_vault_ui.unlock_target = None;
                            this.state.preview_vault_ui.unlock_error = None;
                            this.state.preview_vault_ui.unlock_busy = false;
                            cx.notify();
                        }))
                        .child("Back"),
                )
                .child(
                    div()
                        .id("preview-vault-unlock-submit")
                        .px(px(12.0))
                        .py(px(5.0))
                        .rounded(px(5.0))
                        .bg(to_hsla(if can_submit {
                            p.surface_brand
                        } else {
                            p.surface_keycap
                        }))
                        .text_size(hermes_theme::ui_px(TYPE_META))
                        .text_color(to_hsla(if can_submit {
                            p.text_on_brand
                        } else {
                            p.text_tertiary
                        }))
                        .when(can_submit, |d| {
                            d.cursor_pointer().on_click(cx.listener(|this, _, _win, cx| {
                                this.submit_preview_vault_unlock(cx);
                            }))
                        })
                        .child(if busy { "Unlocking…" } else { "Unlock" }),
                ),
        )
    } else {
        let mut list = div()
            .id("preview-vault-list")
            .flex()
            .flex_col()
            .gap(px(4.0))
            .overflow_y_scroll();

        if pv.loading {
            list = list.child(
                div()
                    .py(px(12.0))
                    .text_size(hermes_theme::ui_px(TYPE_META))
                    .text_color(to_hsla(p.text_tertiary))
                    .child("Loading saved logins…"),
            );
        } else if pv.logins.is_empty() {
            list = list.child(
                div()
                    .py(px(10.0))
                    .text_size(hermes_theme::ui_px(TYPE_META))
                    .text_color(to_hsla(p.text_tertiary))
                    .child("No saved logins for this origin."),
            );
        } else {
            for (idx, login) in pv.logins.iter().enumerate() {
                let handle = login.id.clone();
                let label = if login.label.is_empty() {
                    login
                        .identifier
                        .clone()
                        .unwrap_or_else(|| "Saved login".to_string())
                } else {
                    login.label.clone()
                };
                let primary = login
                    .identifier
                    .clone()
                    .unwrap_or_else(|| label.clone());
                let backend = login.backend.clone();
                list = list.child(
                    div()
                        .id(SharedString::from(format!("preview-vault-login-{idx}")))
                        .cursor_pointer()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap(px(8.0))
                        .px(px(10.0))
                        .py(px(7.0))
                        .rounded(px(6.0))
                        .bg(to_hsla(p.surface_keycap))
                        .hover(move |s| s.bg(hover))
                        .on_click(cx.listener(move |this, _, win, cx| {
                            this.trigger_preview_vault_fill(
                                handle.clone(),
                                label.clone(),
                                win,
                                cx,
                            );
                        }))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .min_w_0()
                                .flex_1()
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(hermes_theme::ui_px(TYPE_META))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(to_hsla(p.text_primary))
                                        .child(primary),
                                )
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(hermes_theme::ui_px(11.0))
                                        .text_color(to_hsla(p.text_tertiary))
                                        .child(login.label.clone()),
                                ),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .px(px(6.0))
                                .py(px(2.0))
                                .rounded(px(4.0))
                                .bg(to_hsla(p.surface_brand_selected))
                                .text_size(hermes_theme::ui_px(11.0))
                                .text_color(to_hsla(p.text_brand))
                                .child(backend),
                        ),
                );
            }
        }

        if !pv.locked_sources.is_empty() {
            list = list.child(
                div()
                    .w_full()
                    .h(px(1.0))
                    .my(px(4.0))
                    .bg(to_hsla(p.stroke_field)),
            );
            for (idx, src) in pv.locked_sources.iter().enumerate() {
                let src_clone = src.clone();
                let label = format!("Unlock {}…", src.display_name);
                list = list.child(
                    div()
                        .id(SharedString::from(format!("preview-vault-src-{idx}")))
                        .cursor_pointer()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .px(px(10.0))
                        .py(px(6.0))
                        .rounded(px(6.0))
                        .hover(move |s| s.bg(hover))
                        .on_click(cx.listener(move |this, _, win, cx| {
                            this.start_preview_vault_unlock(src_clone.clone(), win, cx);
                        }))
                        .child(
                            div()
                                .text_size(hermes_theme::ui_px(TYPE_META))
                                .text_color(to_hsla(p.text_secondary))
                                .child(label),
                        ),
                );
            }
        }

        card.when_some(pv.error.clone(), |d, err| {
            d.child(
                div()
                    .px(px(8.0))
                    .py(px(5.0))
                    .rounded(px(5.0))
                    .bg(to_hsla(p.danger_tint))
                    .text_size(hermes_theme::ui_px(TYPE_META))
                    .text_color(to_hsla(p.text_danger))
                    .child(err),
            )
        })
        .child(list)
    };

    div()
        .id("preview-vault-backdrop")
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .bg(gpui::hsla(0.0, 0.0, 0.0, 0.45))
        .on_click(cx.listener(|this, _, win, cx| {
            this.close_overlay(win, cx);
        }))
        .child(body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_picker_scroll_index_accounts_for_provider_headers() {
        let flat = vec![
            ("openai".into(), "OpenAI".into(), "gpt-4".into(), "openai gpt-4".into()),
            ("openai".into(), "OpenAI".into(), "gpt-5".into(), "openai gpt-5".into()),
            ("anthropic".into(), "Anthropic".into(), "claude".into(), "anthropic claude".into()),
        ];
        let ranked = vec![0, 1, 2];
        assert_eq!(model_picker_scroll_index(&flat, &ranked, "", 0), 1);
        assert_eq!(model_picker_scroll_index(&flat, &ranked, "", 1), 2);
        assert_eq!(model_picker_scroll_index(&flat, &ranked, "", 2), 4);
        assert_eq!(model_picker_scroll_index(&flat, &ranked, "gpt", 2), 2);
    }

    #[test]
    fn image_lightbox_zoom_stepping_and_video_modal_rect() {
        let mut lb = crate::state::ImageLightboxState {
            source: gpui::ImageSource::from(std::path::PathBuf::from("demo.png")),
            label: "demo.png".into(),
            local_path: None,
            remote_url: None,
            zoom: 0.0,
        };
        assert_eq!(lb.zoom_label(), "Fit");
        lb.step_zoom_in();
        assert_eq!(lb.zoom_label(), "125%");
        lb.step_zoom_out();
        assert_eq!(lb.zoom_label(), "100%");
        lb.reset_fit();
        assert_eq!(lb.zoom_label(), "Fit");

        let (x, y, w, h) = video_modal_rect(1280.0, 720.0);
        assert!((360.0..=1120.0).contains(&w));
        assert!((260.0..=760.0).contains(&h));
        assert!((x + w * 0.5 - 640.0).abs() < 1.0);
        assert!((y + h * 0.5 - 360.0).abs() < 1.0);
    }

    #[test]
    fn nous_reauth_error_detection_matches_scope_and_cloud_pass_errors() {
        assert!(is_nous_reauth_error("HTTP 403 insufficient_scope"));
        assert!(is_nous_reauth_error("Sign in to Nous again to open machines"));
        assert!(is_nous_reauth_error("failed to mint cloud machine pass for 'Lifeboat': HTTP 403"));
        assert!(!is_nous_reauth_error("connection refused"));
        assert!(!is_nous_reauth_error("failed to mint cloud machine pass: timeout"));
    }

    #[test]
    fn unique_download_path_sanitizes_and_dedupes() {
        let dir = std::env::temp_dir().join(format!("tinklight_dl_test_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let first = unique_download_path(&dir, "my photo (1).png");
        assert_eq!(first.file_name().unwrap().to_str().unwrap(), "my_photo__1_.png");
        std::fs::write(&first, b"img").unwrap();
        let second = unique_download_path(&dir, "my photo (1).png");
        assert_eq!(second.file_name().unwrap().to_str().unwrap(), "my_photo__1_-1.png");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
