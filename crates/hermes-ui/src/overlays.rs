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

pub fn render_status_banner(
    view: &HermesAppView,
    cx: &mut Context<HermesAppView>,
) -> Option<gpui::Div> {
    let p = &view.state.palette;
    let (label, bg, ink, show_retry) = match &view.state.connection {
        ConnectionBanner::Connected => return None,
        ConnectionBanner::Booting => (
            "Starting Hermes gateway…".to_string(),
            p.surface_brand_selected,
            p.text_primary,
            false,
        ),
        ConnectionBanner::Connecting => (
            "Connecting to Hermes gateway…".to_string(),
            p.surface_brand_selected,
            p.text_primary,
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
        ),
        ConnectionBanner::Degraded(msg) => (
            format!("Degraded: {msg}"),
            p.danger_tint,
            p.text_danger,
            true,
        ),
        ConnectionBanner::Exhausted(msg) => (
            format!("Could not connect to gateway: {msg}"),
            p.danger_tint,
            p.text_danger,
            true,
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
                    .text_size(px(TYPE_META))
                    .text_color(to_hsla(ink))
                    .child(label),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_shrink_0()
                    .gap(px(8.0))
                    .when(show_retry, |d| {
                        d.child(
                            div()
                                .id("banner-retry")
                                .cursor_pointer()
                                .px(px(8.0))
                                .py(px(2.0))
                                .rounded(px(4.0))
                                .bg(to_hsla(p.surface_brand))
                                .text_size(px(TYPE_META))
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
                            .text_size(px(TYPE_META))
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
    PopOutWindow,
    FindInPage,
}

pub fn palette_items() -> Vec<(String, PaletteCmd)> {
    let mut items = vec![
        ("New chat (Ctrl+N)".to_string(), PaletteCmd::NewChat),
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
                .text_size(px(TYPE_BODY))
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
                        .text_size(px(TYPE_DISPLAY_SM))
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
                .text_size(px(TYPE_META))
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
                        .text_size(px(11.0))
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
                            .text_size(px(TYPE_META))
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
                                .text_size(px(10.0))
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
                                .text_size(px(TYPE_DISPLAY_SM))
                                .text_color(to_hsla(p.text_primary))
                                .child(if view.state.model_picker_for_bot {
                                    "BOT DEFAULT MODEL"
                                } else {
                                    "SELECT MODEL (SESSION)"
                                }),
                        )
                        .child(
                            div()
                                .text_size(px(TYPE_META))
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
                .text_size(px(TYPE_META))
                .text_color(to_hsla(p.text_tertiary))
                .child(count_lbl),
        )
        .child(
            div()
                .id("find-prev")
                .cursor_pointer()
                .px(px(4.0))
                .text_size(px(TYPE_META))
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
                .text_size(px(TYPE_META))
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
                .text_size(px(TYPE_META))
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
                        .text_size(px(TYPE_BODY))
                        .text_color(to_hsla(p.text_primary))
                        .child(title),
                )
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(px(10.0))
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
                        .text_size(px(TYPE_DISPLAY_SM))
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
}
