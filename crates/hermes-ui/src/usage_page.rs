use gpui::{Context, FontWeight, SharedString, div, prelude::*, px};
use hermes_theme::{FONT_MONO, TYPE_BODY, TYPE_META, to_hsla};

use crate::app_view::HermesAppView;
use crate::bridge::AppCommand;
use crate::state::{ProviderUsageCard, ProviderUsageStatus, UsageWindowRow};

pub fn format_token_count(tokens: u64) -> String {
    if tokens >= 1_000_000 {
        format!("{:.1}M", tokens as f64 / 1_000_000.0)
    } else if tokens >= 1_000 {
        format!("{:.1}k", tokens as f64 / 1_000.0)
    } else {
        tokens.to_string()
    }
}

pub fn render_provider_usage_panel(
    view: &HermesAppView,
    cx: &mut Context<HermesAppView>,
) -> gpui::Div {
    let p = &view.state.palette;
    let hover = to_hsla(p.surface_hover);
    let loading = view.state.provider_usage_loading;
    let days = view.state.provider_usage_days;
    let profile_refresh = view.state.active_profile.clone();
    let profile_empty = view.state.active_profile.clone();

    let header = div()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap(px(10.0))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .child(
                    div()
                        .text_size(hermes_theme::ui_px(TYPE_BODY))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(to_hsla(p.text_primary))
                        .child("Provider Usage & Quotas"),
                )
                .child(
                    div()
                        .text_size(hermes_theme::ui_px(TYPE_META))
                        .text_color(to_hsla(p.text_tertiary))
                        .child(if loading && !view.state.provider_usage_cards.is_empty() {
                            if let Some(ts) = &view.state.provider_usage_checked_at {
                                format!("Cached {ts} · Refreshing providers…")
                            } else {
                                "Refreshing providers…".to_string()
                            }
                        } else if loading {
                            "Checking attached providers…".to_string()
                        } else if let Some(ts) = &view.state.provider_usage_checked_at {
                            format!(
                                "Live account rate limits and local Hermes usage · Cached {ts}"
                            )
                        } else {
                            "Live account rate limits and local Hermes usage across attached providers."
                                .to_string()
                        }),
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
                        .flex()
                        .flex_row()
                        .gap(px(4.0))
                        .children([7u32, 30, 365].into_iter().map(|d| {
                            let active = days == d;
                            div()
                                .id(SharedString::from(format!("usage-days-{d}")))
                                .cursor_pointer()
                                .px(px(8.0))
                                .py(px(4.0))
                                .rounded(px(5.0))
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
                                .text_size(hermes_theme::ui_px(11.0))
                                .text_color(to_hsla(if active {
                                    p.text_brand
                                } else {
                                    p.text_secondary
                                }))
                                .hover(move |s| s.bg(hover))
                                .on_click(cx.listener(move |this, _, _win, cx| {
                                    this.state.provider_usage_days = d;
                                    this.state.provider_usage_loading = true;
                                    let _ = this.cmd_tx.send(AppCommand::FetchProviderUsage {
                                        profile: this.state.active_profile.clone(),
                                        days: d,
                                    });
                                    cx.notify();
                                }))
                                .child(format!("{d}d"))
                        })),
                )
                .child(
                    div()
                        .id("usage-refresh-btn")
                        .cursor_pointer()
                        .px(px(10.0))
                        .py(px(4.0))
                        .rounded(px(5.0))
                        .bg(to_hsla(p.surface_brand))
                        .text_size(hermes_theme::ui_px(TYPE_META))
                        .text_color(to_hsla(p.text_on_brand))
                        .on_click(cx.listener(move |this, _, _win, cx| {
                            this.state.provider_usage_loading = true;
                            this.state.provider_usage_notice = None;
                            let _ = this.cmd_tx.send(AppCommand::FetchAccountStatus);
                            let _ = this.cmd_tx.send(AppCommand::FetchProviderUsage {
                                profile: profile_refresh.clone(),
                                days: this.state.provider_usage_days,
                            });
                            cx.notify();
                        }))
                        .child(if loading { "Checking…" } else { "Refresh" }),
                ),
        );

    let mut body = div()
        .flex()
        .flex_col()
        .gap(px(12.0))
        .child(header)
        .when_some(view.state.provider_usage_notice.clone(), |d, note| {
            d.child(
                div()
                    .px(px(10.0))
                    .py(px(6.0))
                    .rounded(px(6.0))
                    .bg(to_hsla(p.surface_brand_selected))
                    .text_size(hermes_theme::ui_px(TYPE_META))
                    .text_color(to_hsla(p.text_brand))
                    .child(note),
            )
        });

    if view.state.provider_usage_cards.is_empty() {
        body = body.child(
            div()
                .flex()
                .flex_col()
                .items_start()
                .gap(px(10.0))
                .p(px(16.0))
                .rounded(px(8.0))
                .bg(to_hsla(p.surface_machine))
                .border_1()
                .border_color(to_hsla(p.stroke_hairline))
                .child(
                    div()
                        .text_size(hermes_theme::ui_px(TYPE_META))
                        .text_color(to_hsla(p.text_tertiary))
                        .child(if loading {
                            "Querying attached providers (ChatGPT, Claude, Nous, OpenRouter)…"
                        } else {
                            "No provider usage data loaded yet."
                        }),
                )
                .when(!loading, |d| {
                    d.child(
                        div()
                            .id("usage-empty-check-btn")
                            .cursor_pointer()
                            .px(px(10.0))
                            .py(px(5.0))
                            .rounded(px(5.0))
                            .bg(to_hsla(p.surface_keycap))
                            .border_1()
                            .border_color(to_hsla(p.stroke_hairline))
                            .text_size(hermes_theme::ui_px(TYPE_META))
                            .text_color(to_hsla(p.text_primary))
                            .hover(move |s| s.bg(hover))
                            .on_click(cx.listener(move |this, _, _win, cx| {
                                this.state.provider_usage_loading = true;
                                let _ = this.cmd_tx.send(AppCommand::FetchProviderUsage {
                                    profile: profile_empty.clone(),
                                    days: this.state.provider_usage_days,
                                });
                                cx.notify();
                            }))
                            .child("Check provider usage"),
                    )
                }),
        );
    } else {
        for (idx, card) in view.state.provider_usage_cards.iter().enumerate() {
            body = body.child(render_usage_card(card, idx, days, view, cx));
        }
    }

    body
}

fn render_usage_card(
    card: &ProviderUsageCard,
    idx: usize,
    days: u32,
    view: &HermesAppView,
    cx: &mut Context<HermesAppView>,
) -> gpui::Div {
    let p = &view.state.palette;
    let hover = to_hsla(p.surface_hover);

    let (status_label, status_bg, status_fg) = match card.status {
        ProviderUsageStatus::Ok => ("Active", p.badge_green_fill, p.badge_green_ink),
        ProviderUsageStatus::RateLimited => ("Rate limited", p.danger_tint, p.text_danger),
        ProviderUsageStatus::AuthExpired => ("Auth expired", p.badge_amber_fill, p.badge_amber_ink),
        ProviderUsageStatus::Unavailable => ("Unavailable", p.badge_neutral_fill, p.badge_neutral_ink),
        ProviderUsageStatus::Error => ("Error", p.danger_tint, p.text_danger),
    };

    let show_refresh_auth = card.can_refresh_auth
        && matches!(
            card.status,
            ProviderUsageStatus::AuthExpired | ProviderUsageStatus::Error
        );
    let prov_for_refresh = card.provider_id.clone();
    let banked_resets = if card.provider_id == "openai-codex" {
        card.banked_resets.unwrap_or(0)
    } else {
        0
    };

    let mut el = div()
        .flex()
        .flex_col()
        .gap(px(10.0))
        .p(px(14.0))
        .rounded(px(8.0))
        .bg(to_hsla(p.surface_machine))
        .border_1()
        .border_color(to_hsla(p.stroke_hairline))
        .child(
            div()
                .flex()
                .flex_row()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .flex_wrap()
                        .items_center()
                        .gap(px(7.0))
                        .child(
                            div()
                                .text_size(hermes_theme::ui_px(TYPE_BODY))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(to_hsla(p.text_primary))
                                .child(card.display_name.clone()),
                        )
                        .child(
                            div()
                                .px(px(7.0))
                                .py(px(1.0))
                                .rounded(px(999.0))
                                .bg(to_hsla(status_bg))
                                .text_size(hermes_theme::ui_px(10.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(to_hsla(status_fg))
                                .child(status_label),
                        )
                        .when_some(card.plan_label.clone(), |d, plan| {
                            d.child(
                                div()
                                    .px(px(7.0))
                                    .py(px(1.0))
                                    .rounded(px(999.0))
                                    .bg(to_hsla(p.surface_brand_selected))
                                    .text_size(hermes_theme::ui_px(10.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(to_hsla(p.text_brand))
                                    .child(plan),
                            )
                        })
                        .when_some(card.auth_source.clone(), |d, src| {
                            d.child(
                                div()
                                    .px(px(6.0))
                                    .py(px(1.0))
                                    .rounded(px(4.0))
                                    .bg(to_hsla(p.surface_keycap))
                                    .font_family(FONT_MONO)
                                    .text_size(hermes_theme::ui_px(10.0))
                                    .text_color(to_hsla(p.text_tertiary))
                                    .child(src),
                            )
                        }),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(8.0))
                        .when_some(card.checked_at.clone(), |d, ts| {
                            d.child(
                                div()
                                    .font_family(FONT_MONO)
                                    .text_size(hermes_theme::ui_px(10.0))
                                    .text_color(to_hsla(p.text_tertiary))
                                    .child(format!("Cached {ts}")),
                            )
                        })
                        .when(banked_resets > 0, |d| {
                            d.child(
                                div()
                                    .id(SharedString::from(format!("usage-redeem-reset-{idx}")))
                                    .cursor_pointer()
                                    .px(px(8.0))
                                    .py(px(3.0))
                                    .rounded(px(5.0))
                                    .bg(to_hsla(p.surface_brand_selected))
                                    .border_1()
                                    .border_color(to_hsla(p.stroke_brand))
                                    .text_size(hermes_theme::ui_px(11.0))
                                    .text_color(to_hsla(p.text_brand))
                                    .hover(move |s| s.bg(hover))
                                    .on_click(cx.listener(move |this, _, _win, cx| {
                                        this.state.provider_usage_notice =
                                            Some("Checking banked reset eligibility…".to_string());
                                        let _ = this.cmd_tx.send(AppCommand::RedeemCodexReset {
                                            profile: this.state.active_profile.clone(),
                                            force: false,
                                        });
                                        cx.notify();
                                    }))
                                    .child(format!("Redeem reset ({banked_resets})")),
                            )
                        })
                        .when(show_refresh_auth, |d| {
                            d.child(
                                div()
                                    .id(SharedString::from(format!("usage-refresh-auth-{idx}")))
                                    .cursor_pointer()
                                    .px(px(8.0))
                                    .py(px(3.0))
                                    .rounded(px(5.0))
                                    .bg(to_hsla(p.surface_keycap))
                                    .border_1()
                                    .border_color(to_hsla(p.stroke_hairline))
                                    .text_size(hermes_theme::ui_px(11.0))
                                    .text_color(to_hsla(p.text_primary))
                                    .hover(move |s| s.bg(hover))
                                    .on_click(cx.listener(move |this, _, _win, cx| {
                                        this.state.provider_usage_notice = Some(format!(
                                            "Refreshing auth for {prov_for_refresh}…"
                                        ));
                                        let _ = this.cmd_tx.send(AppCommand::RefreshProviderAuth {
                                            profile: this.state.active_profile.clone(),
                                            provider: prov_for_refresh.clone(),
                                        });
                                        cx.notify();
                                    }))
                                    .child("Refresh auth"),
                            )
                        }),
                ),
        );

    if !card.windows.is_empty() {
        let mut col = div().flex().flex_col().gap(px(9.0));
        for win in &card.windows {
            col = col.child(render_usage_window(win, p));
        }
        el = el.child(col);
    }

    if !card.details.is_empty() {
        el = el.child(
            div()
                .flex()
                .flex_row()
                .flex_wrap()
                .gap(px(8.0))
                .children(card.details.iter().map(|line| {
                    div()
                        .px(px(8.0))
                        .py(px(3.0))
                        .rounded(px(5.0))
                        .bg(to_hsla(p.canvas))
                        .font_family(FONT_MONO)
                        .text_size(hermes_theme::ui_px(11.0))
                        .text_color(to_hsla(p.text_secondary))
                        .child(line.clone())
                })),
        );
    }

    if let Some(note) = &card.cooldown_note {
        el = el.child(
            div()
                .px(px(10.0))
                .py(px(6.0))
                .rounded(px(6.0))
                .bg(to_hsla(p.badge_amber_fill))
                .text_size(hermes_theme::ui_px(TYPE_META))
                .text_color(to_hsla(p.badge_amber_ink))
                .child(note.clone()),
        );
    }

    if let Some(err) = &card.error {
        let is_unavail = card.status == ProviderUsageStatus::Unavailable;
        el = el.child(
            div()
                .px(px(10.0))
                .py(px(6.0))
                .rounded(px(6.0))
                .bg(to_hsla(if is_unavail {
                    p.canvas
                } else {
                    p.danger_tint
                }))
                .text_size(hermes_theme::ui_px(TYPE_META))
                .text_color(to_hsla(if is_unavail {
                    p.text_tertiary
                } else {
                    p.text_danger
                }))
                .child(err.clone()),
        );
    }

    let mut local_parts = Vec::new();
    if let Some(req) = card.local_requests {
        local_parts.push(format!("Pool requests: {req}"));
    }
    if let Some(sess) = card.local_sessions {
        local_parts.push(format!("Sessions ({days}d): {sess}"));
    }
    if let Some(tok) = card.local_tokens {
        local_parts.push(format!("Tokens ({days}d): {}", format_token_count(tok)));
    }
    if let Some(cost) = card.local_cost_usd {
        local_parts.push(format!("Est. cost ({days}d): ${cost:.4}"));
    }
    if !local_parts.is_empty() {
        el = el.child(
            div()
                .pt(px(6.0))
                .border_t_1()
                .border_color(to_hsla(p.stroke_divider))
                .font_family(FONT_MONO)
                .text_size(hermes_theme::ui_px(11.0))
                .text_color(to_hsla(p.text_tertiary))
                .child(local_parts.join(" · ")),
        );
    }

    el
}

fn render_usage_window(win: &UsageWindowRow, p: &hermes_theme::PortalPalette) -> gpui::Div {
    let used = win.used_percent.unwrap_or(0.0).clamp(0.0, 100.0);
    let left = (100.0 - used).clamp(0.0, 100.0);
    let frac = used / 100.0;
    let bar_color = if used >= 90.0 {
        p.status_error
    } else if used >= 70.0 {
        p.status_attention
    } else {
        p.status_online
    };

    let mut right_parts = Vec::new();
    if win.used_percent.is_some() {
        right_parts.push(format!("{used:.0}% used · {left:.0}% left"));
    } else {
        right_parts.push("unavailable".to_string());
    }
    if let Some(reset) = &win.reset_label {
        right_parts.push(format!("resets {reset}"));
    }

    div()
        .flex()
        .flex_col()
        .gap(px(4.0))
        .child(
            div()
                .flex()
                .flex_row()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(6.0))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .child(
                            div()
                                .text_size(hermes_theme::ui_px(TYPE_META))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(to_hsla(p.text_primary))
                                .child(win.label.clone()),
                        )
                        .when(win.model_scoped, |d| {
                            d.child(
                                div()
                                    .px(px(5.0))
                                    .py(px(1.0))
                                    .rounded(px(4.0))
                                    .bg(to_hsla(p.surface_keycap))
                                    .text_size(hermes_theme::ui_px(9.0))
                                    .text_color(to_hsla(p.text_tertiary))
                                    .child("model"),
                            )
                        }),
                )
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(hermes_theme::ui_px(11.0))
                        .text_color(to_hsla(p.text_tertiary))
                        .child(right_parts.join(" · ")),
                ),
        )
        .child(
            div()
                .w_full()
                .h(px(7.0))
                .rounded(px(999.0))
                .bg(to_hsla(p.canvas))
                .overflow_hidden()
                .child(
                    div()
                        .h_full()
                        .w(gpui::relative(frac))
                        .rounded(px(999.0))
                        .bg(to_hsla(bar_color)),
                ),
        )
        .when_some(win.detail.clone(), |d, detail| {
            d.child(
                div()
                    .font_family(FONT_MONO)
                    .text_size(hermes_theme::ui_px(10.0))
                    .text_color(to_hsla(p.text_tertiary))
                    .child(detail),
            )
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_token_count_scales_units() {
        assert_eq!(format_token_count(0), "0");
        assert_eq!(format_token_count(950), "950");
        assert_eq!(format_token_count(12_400), "12.4k");
        assert_eq!(format_token_count(2_350_000), "2.4M");
    }
}
