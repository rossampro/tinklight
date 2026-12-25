use gpui::{Context, FontWeight, SharedString, Window, div, prelude::*, px};
use hermes_theme::{FONT_MONO, to_hsla};

use crate::app_view::HermesAppView;
use crate::state::{ActiveOverlay, ActivePage, ConnectionBanner};

pub const STATUSBAR_HEIGHT: f32 = 26.0;

fn fmt_tokens(n: u64) -> String {
    if n >= 1_000_000 {
        format!("{:.1}m", n as f64 / 1_000_000.0)
    } else if n >= 1_000 {
        format!("{:.1}k", n as f64 / 1_000.0)
    } else {
        n.to_string()
    }
}

pub fn render_status_bar(
    view: &HermesAppView,
    _window: &mut Window,
    cx: &mut Context<HermesAppView>,
) -> gpui::Div {
    let p = &view.state.palette;
    let hover = to_hsla(p.surface_hover);

    let workspace_name = view
        .state
        .workspace_root
        .file_name()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("workspace")
        .to_string();

    let git_branch = view
        .state
        .git_snapshot
        .as_ref()
        .map(|s| s.branch.clone())
        .filter(|s| !s.is_empty());

    let bot_label = view
        .state
        .profiles
        .iter()
        .find(|pr| pr.name == view.state.active_profile)
        .map(|pr| pr.display_label())
        .unwrap_or_else(|| view.state.active_profile.clone());

    let tr = view.state.active_transcript();
    let is_running = tr.is_some_and(|t| t.running);
    let live_subagents = tr
        .map(|t| t.subagents.iter().filter(|s| s.is_live()).count())
        .unwrap_or(0);
    let tokens = tr.and_then(|t| t.total_tokens);
    let effort_label = crate::state::reasoning_pill_label(
        tr.and_then(|t| t.reasoning_effort.as_deref()),
        tr.and_then(|t| t.reasoning_effort_wire.as_deref()),
    );

    let model_label = if view.state.active_model.is_empty() {
        "model".to_string()
    } else {
        view.state
            .active_model
            .rsplit('/')
            .next()
            .unwrap_or(&view.state.active_model)
            .to_string()
    };

    let (conn_color, conn_label) = match &view.state.connection {
        ConnectionBanner::Connected => (p.status_online, "Connected".to_string()),
        ConnectionBanner::Booting => (p.status_pending, "Booting".to_string()),
        ConnectionBanner::Connecting => (p.status_pending, "Connecting".to_string()),
        ConnectionBanner::Reconnecting { attempt, .. } => {
            (p.status_pending, format!("Retry {attempt}"))
        }
        ConnectionBanner::Degraded(_) => (p.status_error, "Degraded".to_string()),
        ConnectionBanner::Exhausted(_) => (p.status_error, "Offline".to_string()),
    };

    let show_thinking_pill = view.state.active_key().is_some()
        && crate::state::model_reasoning_caps(
            &view.state.model_providers,
            &view.state.active_provider,
            &view.state.active_model,
        )
        .supports_reasoning;
    let sidebar_active = view.state.active_page == ActivePage::Chat && view.state.sidebar_open;

    div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .flex_shrink_0()
        .w_full()
        .h(px(STATUSBAR_HEIGHT))
        .px(px(10.0))
        .bg(to_hsla(p.canvas))
        .border_t_1()
        .border_color(to_hsla(p.stroke_divider))
        .font_family(FONT_MONO)
        .text_size(px(11.0))
        .text_color(to_hsla(p.text_tertiary))
        // Left cluster
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(10.0))
                .min_w_0()
                .child(
                    div()
                        .id("sb-toggle-chats")
                        .cursor_pointer()
                        .px(px(6.0))
                        .py(px(2.0))
                        .rounded(px(4.0))
                        .bg(to_hsla(if sidebar_active {
                            p.surface_brand_selected
                        } else {
                            p.canvas
                        }))
                        .text_color(to_hsla(if sidebar_active {
                            p.text_brand
                        } else {
                            p.text_secondary
                        }))
                        .hover(move |s| s.bg(hover))
                        .on_click(cx.listener(|this, _, _win, cx| {
                            this.toggle_sidebar(cx);
                        }))
                        .child("Chats"),
                )
                .child(
                    div()
                        .id("sb-workspace")
                        .cursor_pointer()
                        .max_w(px(180.0))
                        .truncate()
                        .px(px(4.0))
                        .rounded(px(4.0))
                        .text_color(to_hsla(p.text_secondary))
                        .hover(move |s| s.bg(hover))
                        .on_click(cx.listener(|this, _, _win, cx| {
                            this.prompt_workspace_folder(cx);
                        }))
                        .child(workspace_name),
                )
                .when_some(git_branch, |d, branch| {
                    d.child(
                        div()
                            .max_w(px(160.0))
                            .truncate()
                            .text_color(to_hsla(p.text_brand))
                            .child(format!("@{branch}")),
                    )
                })
                .child(
                    div()
                        .max_w(px(160.0))
                        .truncate()
                        .text_color(to_hsla(p.text_quaternary))
                        .child(bot_label),
                ),
        )
        // Right cluster
        .child(
            div()
                .flex()
                .flex_row()
                .flex_shrink_0()
                .items_center()
                .gap(px(10.0))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(5.0))
                        .child(
                            div()
                                .w(px(6.0))
                                .h(px(6.0))
                                .rounded_full()
                                .bg(to_hsla(if is_running {
                                    p.status_pending
                                } else {
                                    p.status_online
                                })),
                        )
                        .child(if is_running { "Running" } else { "Ready" }),
                )
                .when(live_subagents > 0, |d| {
                    d.child(
                        div()
                            .px(px(5.0))
                            .py(px(1.0))
                            .rounded(px(4.0))
                            .bg(to_hsla(p.badge_amber_fill))
                            .text_color(to_hsla(p.badge_amber_ink))
                            .child(format!("⚡{live_subagents}")),
                    )
                })
                .when(
                    view.state
                        .active_transcript()
                        .is_some_and(|t| !t.bg_processes.is_empty()),
                    |d| {
                        let bg_n = view
                            .state
                            .active_transcript()
                            .map(|t| t.bg_processes.len())
                            .unwrap_or(0);
                        d.child(
                            div()
                                .px(px(5.0))
                                .py(px(1.0))
                                .rounded(px(4.0))
                                .bg(to_hsla(p.surface_keycap))
                                .text_color(to_hsla(p.text_secondary))
                                .child(format!("{bg_n} bg")),
                        )
                    },
                )
                .when_some(tokens, |d, (inp, out)| {
                    d.child(
                        div()
                            .text_color(to_hsla(p.text_quaternary))
                            .child(format!("{} / {} tok", fmt_tokens(inp), fmt_tokens(out))),
                    )
                })
                .when(show_thinking_pill, |d| {
                    d.child(
                        div()
                            .id("sb-effort")
                            .cursor_pointer()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(4.0))
                            .px(px(6.0))
                            .py(px(1.0))
                            .rounded(px(4.0))
                            .bg(to_hsla(p.surface_keycap))
                            .text_color(to_hsla(p.text_secondary))
                            .hover(move |s| s.bg(hover))
                            .on_click(cx.listener(|this, _, _win, cx| {
                                cx.stop_propagation();
                                this.state.active_page = ActivePage::Chat;
                                this.toggle_reasoning_menu(cx);
                            }))
                            .child(format!("Thinking: {effort_label}"))
                            .child(crate::primitives::render_icon(
                                crate::primitives::PortalIcon::ChevronDown,
                                10.0,
                                p.text_tertiary,
                            )),
                    )
                })
                .child(
                    div()
                        .id("sb-model")
                        .cursor_pointer()
                        .max_w(px(180.0))
                        .truncate()
                        .px(px(6.0))
                        .py(px(1.0))
                        .rounded(px(4.0))
                        .bg(to_hsla(p.surface_keycap))
                        .text_color(to_hsla(p.text_secondary))
                        .hover(move |s| s.bg(hover))
                        .on_click(cx.listener(|this, _, win, cx| {
                            this.open_overlay(ActiveOverlay::ModelPicker, win, cx);
                        }))
                        .child(model_label),
                )
                .child(
                    div()
                        .id(SharedString::from("sb-conn"))
                        .cursor_pointer()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(5.0))
                        .hover(move |s| s.bg(hover))
                        .px(px(4.0))
                        .py(px(1.0))
                        .rounded(px(4.0))
                        .on_click(cx.listener(|this, _, win, cx| {
                            this.open_page(ActivePage::Connections, win, cx);
                        }))
                        .child(
                            div()
                                .w(px(6.0))
                                .h(px(6.0))
                                .rounded_full()
                                .bg(to_hsla(conn_color)),
                        )
                        .child(
                            div()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(to_hsla(p.text_secondary))
                                .child(conn_label),
                        ),
                ),
        )
}
