use gpui::{Context, FontWeight, SharedString, Window, div, prelude::*, px};
use hermes_theme::{FONT_MONO, color_mix, to_hsla};

use crate::app_view::HermesAppView;
use crate::bridge::AppCommand;
use crate::primitives::make_tooltip;
use crate::state::{ActiveOverlay, ActivePage, ConnectionBanner, ProviderUsageCard, SettingsTab};

pub const STATUSBAR_HEIGHT: f32 = 28.0;

pub fn statusbar_height(ui_text_scale: f32) -> f32 {
    (STATUSBAR_HEIGHT * ui_text_scale.max(1.0)).round()
}

pub fn format_statusbar_quota_chips(cards: &[ProviderUsageCard]) -> Vec<(String, f32)> {
    let mut out = Vec::new();
    for (id, label) in [
        ("openai-codex", "Codex"),
        ("anthropic", "Claude"),
        ("nous", "Nous"),
    ] {
        let Some(card) = cards.iter().find(|c| c.provider_id == id) else {
            continue;
        };
        let worst = card
            .windows
            .iter()
            .filter(|w| !w.model_scoped)
            .filter_map(|w| w.used_percent)
            .reduce(f32::max)
            .or_else(|| {
                card.windows
                    .iter()
                    .filter_map(|w| w.used_percent)
                    .reduce(f32::max)
            });
        if let Some(pct) = worst {
            out.push((label.to_string(), pct.clamp(0.0, 100.0)));
            if out.len() >= 2 {
                break;
            }
        }
    }
    out
}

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
    let context_fill = tr.and_then(|t| t.effective_context_fill());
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
    let quota_chips = format_statusbar_quota_chips(&view.state.provider_usage_cards);
    let show_quota_chip =
        !quota_chips.is_empty() || view.state.connection == ConnectionBanner::Connected;
    let sidebar_active = view.state.active_page == ActivePage::Chat && view.state.sidebar_open;

    let workspace_path_str = view.state.workspace_root.display().to_string();
    let bar_bg = color_mix(p.canvas, 0.72, p.sidebar);
    let sb_stroke = to_hsla(p.stroke_hairline);
    let sb_divider = to_hsla(p.stroke_divider);
    let sb_sep = move || div().w(px(1.0)).h(px(12.0)).bg(sb_divider);

    div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .flex_shrink_0()
        .w_full()
        .h(px(statusbar_height(view.state.prefs.ui_text_scale)))
        .px(px(10.0))
        .bg(to_hsla(bar_bg))
        .border_t_1()
        .border_color(to_hsla(p.stroke_divider))
        .font_family(FONT_MONO)
        .text_size(hermes_theme::ui_px(11.0))
        .text_color(to_hsla(p.text_tertiary))
        // Left cluster
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .min_w_0()
                .child(
                    div()
                        .id("sb-toggle-chats")
                        .cursor_pointer()
                        .px(px(7.0))
                        .py(px(2.0))
                        .rounded(px(6.0))
                        .bg(to_hsla(if sidebar_active {
                            p.surface_brand_selected
                        } else {
                            bar_bg
                        }))
                        .text_color(to_hsla(if sidebar_active {
                            p.text_brand
                        } else {
                            p.text_secondary
                        }))
                        .hover(move |s| s.bg(hover))
                        .tooltip(make_tooltip(
                            Some("Toggle Chats sidebar".into()),
                            vec!["Ctrl+B".into()],
                            *p,
                        ))
                        .on_click(cx.listener(|this, _, _win, cx| {
                            this.toggle_sidebar(cx);
                        }))
                        .child("Chats"),
                )
                .child(sb_sep())
                .child(
                    div()
                        .id("sb-workspace")
                        .cursor_pointer()
                        .max_w(hermes_theme::ui_px(180.0))
                        .truncate()
                        .px(px(6.0))
                        .py(px(2.0))
                        .rounded(px(6.0))
                        .text_color(to_hsla(p.text_secondary))
                        .hover(move |s| s.bg(hover))
                        .tooltip(make_tooltip(
                            Some("Workspace folder".into()),
                            vec![workspace_path_str],
                            *p,
                        ))
                        .on_click(cx.listener(|this, _, _win, cx| {
                            this.prompt_workspace_folder(cx);
                        }))
                        .child(workspace_name),
                )
                .when_some(git_branch, |d, branch| {
                    d.child(
                        div()
                            .max_w(hermes_theme::ui_px(160.0))
                            .truncate()
                            .text_color(to_hsla(p.text_brand))
                            .child(format!("@{branch}")),
                    )
                })
                .child(sb_sep())
                .child(
                    div()
                        .max_w(hermes_theme::ui_px(160.0))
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
                .gap(px(8.0))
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
                            .px(px(6.0))
                            .py(px(1.0))
                            .rounded_full()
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
                        let (running_n, total_n) = view
                            .state
                            .active_transcript()
                            .map(|t| {
                                (
                                    t.bg_processes.iter().filter(|p| p.is_running()).count(),
                                    t.bg_processes.len(),
                                )
                            })
                            .unwrap_or((0, 0));
                        let label = if running_n > 0 {
                            format!("{running_n} bg")
                        } else {
                            format!("{total_n} bg")
                        };
                        d.child(
                            div()
                                .id("sb-bg-procs")
                                .cursor_pointer()
                                .px(px(6.0))
                                .py(px(1.0))
                                .rounded_full()
                                .bg(to_hsla(if running_n > 0 {
                                    p.badge_amber_fill
                                } else {
                                    p.surface_keycap
                                }))
                                .text_color(to_hsla(if running_n > 0 {
                                    p.badge_amber_ink
                                } else {
                                    p.text_secondary
                                }))
                                .on_click(cx.listener(|this, _, _win, cx| {
                                    if let Some(key) = this.state.active_key().cloned() {
                                        if let Some(tr) = this.state.transcripts.get_mut(&key) {
                                            tr.bg_processes_collapsed = false;
                                        }
                                        let _ = this.cmd_tx.send(
                                            crate::bridge::AppCommand::FetchBgProcesses {
                                                profile: key.profile,
                                                session_id: key.session_id,
                                            },
                                        );
                                        cx.notify();
                                    }
                                }))
                                .child(label),
                        )
                    },
                )
                .when_some(context_fill, |d, cf| {
                    let bar_color = if cf.percent >= 85.0 {
                        p.status_error
                    } else if cf.percent >= 70.0 {
                        p.status_attention
                    } else {
                        p.surface_brand
                    };
                    let pct_color = if cf.percent >= 85.0 {
                        p.text_danger
                    } else if cf.percent >= 70.0 {
                        p.status_attention
                    } else {
                        p.text_secondary
                    };
                    let lines = if cf.max > 0 {
                        vec![
                            format!(
                                "{} / {} tok ({:.0}%)",
                                fmt_tokens(cf.used),
                                fmt_tokens(cf.max),
                                cf.percent
                            ),
                            "Click for breakdown & compress".to_string(),
                        ]
                    } else {
                        vec![
                            format!("{:.0}% full", cf.percent),
                            "Click for breakdown & compress".to_string(),
                        ]
                    };
                    d.child(
                        div()
                            .id("sb-context")
                            .cursor_pointer()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(5.0))
                            .px(px(6.0))
                            .py(px(2.0))
                            .rounded(px(6.0))
                            .hover(move |s| s.bg(hover))
                            .tooltip(make_tooltip(Some("Context window".into()), lines, *p))
                            .on_click(cx.listener(|this, _, _win, cx| {
                                this.state.active_page = ActivePage::Chat;
                                this.state.context_popover_open = true;
                                if let Some(key) = this.state.active_key().cloned() {
                                    let _ = this.cmd_tx.send(
                                        crate::bridge::AppCommand::FetchContextBreakdown {
                                            profile: key.profile,
                                            session_id: key.session_id,
                                        },
                                    );
                                }
                                cx.notify();
                            }))
                            .child(
                                div()
                                    .w(px(28.0))
                                    .h(px(4.0))
                                    .rounded_full()
                                    .overflow_hidden()
                                    .bg(to_hsla(p.surface_keycap))
                                    .child(
                                        div()
                                            .h_full()
                                            .w(gpui::relative((cf.percent / 100.0).clamp(0.03, 1.0)))
                                            .rounded_full()
                                            .bg(to_hsla(bar_color)),
                                    ),
                            )
                            .child(
                                div()
                                    .text_color(to_hsla(pct_color))
                                    .child(format!("Ctx {:.0}%", cf.percent)),
                            ),
                    )
                })
                .when_some(tokens, |d, (inp, out)| {
                    d.child(
                        div()
                            .id("sb-session-tokens")
                            .text_color(to_hsla(p.text_quaternary))
                            .tooltip(make_tooltip(
                                Some("Session token totals".into()),
                                vec![format!("{inp} input · {out} output")],
                                *p,
                            ))
                            .child(format!("{} in · {} out", fmt_tokens(inp), fmt_tokens(out))),
                    )
                })
                .child(sb_sep())
                .when(show_thinking_pill, |d| {
                    d.child(
                        div()
                            .id("sb-effort")
                            .cursor_pointer()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(4.0))
                            .px(px(7.0))
                            .py(px(2.0))
                            .rounded(px(6.0))
                            .bg(to_hsla(p.surface_keycap))
                            .border_1()
                            .border_color(sb_stroke)
                            .text_color(to_hsla(p.text_secondary))
                            .hover(move |s| s.bg(hover))
                            .tooltip(make_tooltip(
                                Some("Thinking effort".into()),
                                vec!["Click to adjust reasoning level".into()],
                                *p,
                            ))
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
                .when(
                    view.state.device_bridge_remote && view.state.device_bridge_supported,
                    |d| {
                        let (label, dot) = match view.state.prefs.device_bridge_mode {
                            hermes_host::DeviceBridgeDefaultMode::Off => {
                                ("PC off", p.text_quaternary)
                            }
                            hermes_host::DeviceBridgeDefaultMode::Ask => {
                                ("PC ask", p.status_attention)
                            }
                            hermes_host::DeviceBridgeDefaultMode::Always => {
                                ("PC linked", p.status_online)
                            }
                        };
                        d.child(
                            div()
                                .id("sb-device-bridge")
                                .cursor_pointer()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(4.0))
                                .px(px(6.0))
                                .py(px(2.0))
                                .rounded(px(6.0))
                                .bg(to_hsla(p.surface_keycap))
                                .border_1()
                                .border_color(sb_stroke)
                                .text_color(to_hsla(p.text_secondary))
                                .hover(move |s| s.bg(hover))
                                .on_click(cx.listener(|this, _, win, cx| {
                                    this.state.settings_tab = SettingsTab::General;
                                    this.open_page(ActivePage::Settings, win, cx);
                                }))
                                .child(
                                    div()
                                        .w(px(5.0))
                                        .h(px(5.0))
                                        .rounded_full()
                                        .bg(to_hsla(dot)),
                                )
                                .child(label),
                        )
                    },
                )
                .when_some(view.state.app_update_available.clone(), |d, upd| {
                    let url = upd.html_url.clone();
                    d.child(
                        div()
                            .id("sb-app-update")
                            .cursor_pointer()
                            .px(px(7.0))
                            .py(px(2.0))
                            .rounded(px(6.0))
                            .bg(to_hsla(p.surface_brand))
                            .text_color(to_hsla(p.text_on_brand))
                            .on_click(move |_, _, _| {
                                let _ = hermes_host::open_external_url(&url);
                            })
                            .child(format!("Update v{}", upd.version)),
                    )
                })
                .child(
                    div()
                        .id("sb-shortcuts")
                        .cursor_pointer()
                        .px(px(5.0))
                        .py(px(2.0))
                        .rounded(px(6.0))
                        .text_color(to_hsla(p.text_quaternary))
                        .hover(move |s| s.bg(hover))
                        .tooltip(make_tooltip(
                            Some("Keyboard shortcuts".into()),
                            vec!["Ctrl+/ or Ctrl+?".into()],
                            *p,
                        ))
                        .on_click(cx.listener(|this, _, win, cx| {
                            this.open_overlay(ActiveOverlay::Shortcuts, win, cx);
                        }))
                        .child("?"),
                )
                .when(show_quota_chip, |d| {
                    d.child(
                        div()
                            .id("sb-quota-chip")
                            .cursor_pointer()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(8.0))
                            .px(px(7.0))
                            .py(px(2.0))
                            .rounded(px(6.0))
                            .bg(to_hsla(p.surface_keycap))
                            .border_1()
                            .border_color(sb_stroke)
                            .text_color(to_hsla(p.text_secondary))
                            .hover(move |s| s.bg(hover))
                            .tooltip(make_tooltip(
                                Some("Provider usage".into()),
                                vec!["Click to open · Right-click to refresh".into()],
                                *p,
                            ))
                            .on_mouse_down(
                                gpui::MouseButton::Right,
                                cx.listener(|this, _, _win, cx| {
                                    cx.stop_propagation();
                                    this.state.provider_usage_loading = true;
                                    let _ = this.cmd_tx.send(AppCommand::FetchProviderUsage {
                                        profile: this.state.active_profile.clone(),
                                        days: this.state.provider_usage_days,
                                    });
                                    cx.notify();
                                }),
                            )
                            .on_click(cx.listener(|this, _, win, cx| {
                                this.state.settings_tab = SettingsTab::Usage;
                                this.state.provider_usage_loading = true;
                                let _ = this.cmd_tx.send(AppCommand::FetchProviderUsage {
                                    profile: this.state.active_profile.clone(),
                                    days: this.state.provider_usage_days,
                                });
                                this.open_page(ActivePage::Settings, win, cx);
                            }))
                            .children(if quota_chips.is_empty() {
                                vec![div().child("Usage".to_string()).into_any_element()]
                            } else {
                                quota_chips
                                    .iter()
                                    .map(|(lbl, pct)| {
                                        let dot = if *pct >= 90.0 {
                                            p.status_error
                                        } else if *pct >= 70.0 {
                                            p.status_attention
                                        } else {
                                            p.status_online
                                        };
                                        div()
                                            .flex()
                                            .flex_row()
                                            .items_center()
                                            .gap(px(5.0))
                                            .child(
                                                div()
                                                    .w(px(5.0))
                                                    .h(px(5.0))
                                                    .rounded_full()
                                                    .bg(to_hsla(dot)),
                                            )
                                            .child(format!("{lbl} {:.0}%", pct))
                                            .into_any_element()
                                    })
                                    .collect()
                            }),
                    )
                })
                .child(
                    div()
                        .id("sb-model")
                        .cursor_pointer()
                        .max_w(hermes_theme::ui_px(180.0))
                        .truncate()
                        .px(px(7.0))
                        .py(px(2.0))
                        .rounded(px(6.0))
                        .bg(to_hsla(p.surface_keycap))
                        .border_1()
                        .border_color(sb_stroke)
                        .text_color(to_hsla(p.text_secondary))
                        .hover(move |s| s.bg(hover))
                        .tooltip(make_tooltip(
                            Some("Switch model".into()),
                            vec![view.state.active_model.clone()],
                            *p,
                        ))
                        .on_click(cx.listener(|this, _, win, cx| {
                            this.open_overlay(ActiveOverlay::ModelPicker, win, cx);
                        }))
                        .child(model_label),
                )
                .child(sb_sep())
                .child(
                    div()
                        .id(SharedString::from("sb-conn"))
                        .cursor_pointer()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(5.0))
                        .hover(move |s| s.bg(hover))
                        .px(px(6.0))
                        .py(px(2.0))
                        .rounded(px(6.0))
                        .tooltip(make_tooltip(
                            Some("Gateway connection".into()),
                            vec!["Click to manage connections".into()],
                            *p,
                        ))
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::{ProviderUsageStatus, UsageWindowRow};

    fn mk_card(id: &str, windows: Vec<(&str, f32, bool)>) -> ProviderUsageCard {
        ProviderUsageCard {
            provider_id: id.into(),
            display_name: id.into(),
            plan_label: None,
            auth_source: None,
            status: ProviderUsageStatus::Ok,
            windows: windows
                .into_iter()
                .map(|(lbl, pct, ms)| UsageWindowRow {
                    label: lbl.into(),
                    used_percent: Some(pct),
                    reset_label: None,
                    detail: None,
                    model_scoped: ms,
                })
                .collect(),
            details: Vec::new(),
            local_requests: None,
            local_sessions: None,
            local_tokens: None,
            local_cost_usd: None,
            cooldown_note: None,
            error: None,
            can_refresh_auth: false,
            banked_resets: None,
            checked_at: None,
        }
    }

    #[test]
    fn statusbar_height_scales_above_default() {
        assert_eq!(statusbar_height(0.85), 28.0);
        assert_eq!(statusbar_height(1.0), 28.0);
        assert_eq!(statusbar_height(1.3), 36.0);
        assert_eq!(statusbar_height(1.5), 42.0);
    }

    #[test]
    fn quota_chips_prioritize_codex_claude_and_ignore_model_scoped_when_account_exists() {
        let cards = vec![
            mk_card("nous", vec![("Monthly", 12.0, false)]),
            mk_card(
                "anthropic",
                vec![
                    ("5h Session", 40.0, false),
                    ("7d Weekly", 62.0, false),
                    ("Opus Weekly", 99.0, true),
                ],
            ),
            mk_card("openai-codex", vec![("5h Session", 25.0, false)]),
        ];
        let chips = format_statusbar_quota_chips(&cards);
        assert_eq!(chips.len(), 2);
        assert_eq!(chips[0], ("Codex".to_string(), 25.0));
        assert_eq!(chips[1], ("Claude".to_string(), 62.0));
    }
}
