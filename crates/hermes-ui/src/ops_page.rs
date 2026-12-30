use gpui::{ClipboardItem, Context, FontWeight, SharedString, Window, div, prelude::*, px};
use hermes_theme::{FONT_MONO, TYPE_BODY, TYPE_META, to_hsla};
use serde_json::Value;

use crate::app_view::HermesAppView;
use crate::bridge::AppCommand;
use crate::pages::page_header;
use crate::state::{ActivePage, OpsTab};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InboxRow {
    pub session_id: String,
    pub job_name: String,
    pub preview: String,
    pub unread: bool,
    pub running: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WebhookRow {
    pub name: String,
    pub url: String,
    pub events: Vec<String>,
    pub deliver: String,
    pub enabled: bool,
}

pub fn parse_inbox_rows(items: &[Value]) -> Vec<InboxRow> {
    items
        .iter()
        .filter_map(|v| {
            let sid = v.get("session_id")?.as_str()?.to_string();
            Some(InboxRow {
                session_id: sid,
                job_name: v
                    .get("job_name")
                    .and_then(Value::as_str)
                    .unwrap_or("Routine run")
                    .to_string(),
                preview: v
                    .get("preview")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                unread: v.get("unread").and_then(Value::as_bool).unwrap_or(false),
                running: v.get("running").and_then(Value::as_bool).unwrap_or(false),
            })
        })
        .collect()
}

pub fn parse_webhook_rows(data: Option<&Value>) -> (bool, String, Vec<WebhookRow>) {
    let Some(v) = data else {
        return (false, String::new(), Vec::new());
    };
    let enabled = v.get("enabled").and_then(Value::as_bool).unwrap_or(false);
    let base_url = v
        .get("base_url")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let rows = v
        .get("subscriptions")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|sub| {
                    let name = sub.get("name")?.as_str()?.to_string();
                    let url = sub
                        .get("url")
                        .and_then(Value::as_str)
                        .map(ToString::to_string)
                        .unwrap_or_else(|| {
                            if base_url.is_empty() {
                                format!("/webhooks/{name}")
                            } else {
                                format!("{}/{name}", base_url.trim_end_matches('/'))
                            }
                        });
                    let events = sub
                        .get("events")
                        .and_then(Value::as_array)
                        .map(|ea| {
                            ea.iter()
                                .filter_map(Value::as_str)
                                .map(ToString::to_string)
                                .collect()
                        })
                        .unwrap_or_default();
                    let deliver = sub
                        .get("deliver")
                        .and_then(Value::as_str)
                        .unwrap_or("log")
                        .to_string();
                    let row_enabled = sub
                        .get("enabled")
                        .and_then(Value::as_bool)
                        .unwrap_or(true);
                    Some(WebhookRow {
                        name,
                        url,
                        events,
                        deliver,
                        enabled: row_enabled,
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    (enabled, base_url, rows)
}

pub fn filter_log_lines(lines: &[String], level: &str) -> Vec<String> {
    let lv = level.trim().to_ascii_uppercase();
    if lv.is_empty() || lv == "ALL" {
        return lines.to_vec();
    }
    lines
        .iter()
        .filter(|line| {
            let up = line.to_ascii_uppercase();
            if lv == "WARNING" {
                up.contains("WARN")
            } else {
                up.contains(&lv)
            }
        })
        .cloned()
        .collect()
}

pub fn render_ops_page(
    view: &HermesAppView,
    window: &mut Window,
    cx: &mut Context<HermesAppView>,
) -> gpui::Div {
    let p = &view.state.palette;
    let hover = to_hsla(p.surface_hover);
    let unread = view.state.inbox_unread_count;
    let inbox_label = if unread > 0 {
        format!("Inbox ({unread})")
    } else {
        "Inbox".to_string()
    };

    let tab_bar = div()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(6.0))
        .pb(px(6.0))
        .border_b_1()
        .border_color(to_hsla(p.stroke_divider))
        .children(
            [
                (OpsTab::Inbox, inbox_label),
                (OpsTab::Webhooks, "Webhooks".to_string()),
                (OpsTab::CommandCenter, "Command Center".to_string()),
                (OpsTab::Usage, "Provider Usage".to_string()),
            ]
            .into_iter()
            .map(|(tab, label)| {
                let active = view.state.ops_tab == tab;
                div()
                    .id(SharedString::from(format!("ops-tab-{label}")))
                    .cursor_pointer()
                    .px(px(12.0))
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
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::NORMAL
                    })
                    .text_color(to_hsla(if active {
                        p.text_brand
                    } else {
                        p.text_secondary
                    }))
                    .hover(move |s| s.bg(hover))
                    .on_click(cx.listener(move |this, _, _win, cx| {
                        this.state.ops_tab = tab;
                        this.fetch_active_ops_tab();
                        cx.notify();
                    }))
                    .child(label)
            }),
        );

    let body = match view.state.ops_tab {
        OpsTab::Inbox => render_inbox_tab(view, cx),
        OpsTab::Webhooks => render_webhooks_tab(view, window, cx),
        OpsTab::CommandCenter => render_command_center_tab(view, cx),
        OpsTab::Usage => crate::usage_page::render_provider_usage_panel(view, cx),
    };

    div()
        .flex()
        .flex_col()
        .gap(px(16.0))
        .child(page_header(
            "INBOX & OPS",
            "Routine notifications, webhook triggers, gateway status, usage analytics, and logs.",
            p,
        ))
        .child(tab_bar)
        .when_some(view.state.ops_notice.clone(), |d, note| {
            d.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .px(px(10.0))
                    .py(px(6.0))
                    .rounded(px(6.0))
                    .bg(to_hsla(p.surface_brand_selected))
                    .text_size(hermes_theme::ui_px(TYPE_META))
                    .text_color(to_hsla(p.text_brand))
                    .child(div().flex_1().min_w_0().child(note))
                    .child(
                        div()
                            .id("ops-notice-dismiss")
                            .cursor_pointer()
                            .flex_shrink_0()
                            .px(px(4.0))
                            .rounded(px(4.0))
                            .text_color(to_hsla(p.text_brand))
                            .hover(move |s| s.bg(hover))
                            .on_click(cx.listener(|this, _, _win, cx| {
                                this.state.ops_notice = None;
                                cx.notify();
                            }))
                            .child("×"),
                    ),
            )
        })
        .child(body)
}

fn render_inbox_tab(view: &HermesAppView, cx: &mut Context<HermesAppView>) -> gpui::Div {
    let p = &view.state.palette;
    let hover = to_hsla(p.surface_hover);
    let profile = if view.state.inbox_profile.is_empty() {
        view.state.active_profile.clone()
    } else {
        view.state.inbox_profile.clone()
    };

    let needs_you: Vec<(String, String, String)> = view
        .state
        .transcripts
        .iter()
        .filter(|(_, tr)| {
            !tr.pending_requests.is_empty()
                || tr
                    .pending_connection
                    .as_ref()
                    .is_some_and(|c| !c.settled)
        })
        .map(|(k, tr)| {
            let conn_n = usize::from(
                tr.pending_connection
                    .as_ref()
                    .is_some_and(|c| !c.settled),
            );
            let count = tr.pending_requests.len() + conn_n;
            let title = tr
                .title
                .clone()
                .unwrap_or_else(|| k.session_id.clone());
            (
                k.profile.clone(),
                k.session_id.clone(),
                format!("{title} — {count} pending request(s)"),
            )
        })
        .collect();

    let rows = parse_inbox_rows(&view.state.inbox_items);
    let mut list = div().flex().flex_col().gap(px(8.0));

    if !needs_you.is_empty() {
        let mut ny = div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .p(px(12.0))
            .rounded(px(8.0))
            .bg(to_hsla(p.badge_amber_fill))
            .child(
                div()
                    .text_size(hermes_theme::ui_px(TYPE_META))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(to_hsla(p.badge_amber_ink))
                    .child("Needs your attention"),
            );
        for (idx, (prof, sid, label)) in needs_you.into_iter().enumerate() {
            ny = ny.child(
                div()
                    .id(SharedString::from(format!("inbox-ny-{idx}")))
                    .cursor_pointer()
                    .px(px(8.0))
                    .py(px(5.0))
                    .rounded(px(5.0))
                    .bg(to_hsla(p.canvas))
                    .text_size(hermes_theme::ui_px(TYPE_META))
                    .text_color(to_hsla(p.text_primary))
                    .on_click(cx.listener(move |this, _, _win, cx| {
                        this.state.active_page = ActivePage::Chat;
                        this.resume_session(&prof, &sid, cx);
                    }))
                    .child(label),
            );
        }
        list = list.child(ny);
    }

    if let Some(err) = &view.state.inbox_error {
        list = list.child(
            div()
                .p(px(12.0))
                .rounded(px(8.0))
                .bg(to_hsla(p.danger_tint))
                .text_size(hermes_theme::ui_px(TYPE_META))
                .text_color(to_hsla(p.text_danger))
                .child(err.clone()),
        );
    } else if rows.is_empty() {
        list = list.child(
            div()
                .p(px(16.0))
                .rounded(px(8.0))
                .bg(to_hsla(p.surface_machine))
                .border_1()
                .border_color(to_hsla(p.stroke_hairline))
                .text_size(hermes_theme::ui_px(TYPE_META))
                .text_color(to_hsla(p.text_tertiary))
                .child("Inbox is clear. Finished routine runs will appear here."),
        );
    } else {
        for (idx, row) in rows.into_iter().enumerate() {
            let sid_open = row.session_id.clone();
            let sid_read = row.session_id.clone();
            let prof_open = profile.clone();
            let prof_read = profile.clone();
            let was_unread = row.unread;
            let next_unread = !row.unread;
            list = list.child(
                div()
                    .id(SharedString::from(format!("inbox-row-{idx}")))
                    .cursor_pointer()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(px(10.0))
                    .p(px(12.0))
                    .rounded(px(8.0))
                    .bg(to_hsla(p.surface_machine))
                    .border_1()
                    .border_color(to_hsla(if row.unread {
                        p.stroke_brand
                    } else {
                        p.stroke_hairline
                    }))
                    .hover(move |s| s.bg(hover))
                    .on_click(cx.listener(move |this, _, _win, cx| {
                        if was_unread {
                            this.state
                                .set_session_unread_local(&prof_open, &sid_open, false);
                            let _ = this.cmd_tx.send(AppCommand::MarkInboxRead {
                                profile: prof_open.clone(),
                                session_id: sid_open.clone(),
                                unread: false,
                            });
                        }
                        this.state.active_page = ActivePage::Chat;
                        this.resume_session(&prof_open, &sid_open, cx);
                    }))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .gap(px(2.0))
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(6.0))
                                    .when(row.unread, |d| {
                                        d.child(
                                            div()
                                                .w(px(7.0))
                                                .h(px(7.0))
                                                .rounded_full()
                                                .bg(to_hsla(p.surface_brand)),
                                        )
                                    })
                                    .child(
                                        div()
                                            .text_size(hermes_theme::ui_px(TYPE_BODY))
                                            .font_weight(if row.unread {
                                                FontWeight::SEMIBOLD
                                            } else {
                                                FontWeight::NORMAL
                                            })
                                            .text_color(to_hsla(p.text_primary))
                                            .child(row.job_name),
                                    )
                                    .when(row.running, |d| {
                                        d.child(
                                            div()
                                                .px(px(5.0))
                                                .py(px(1.0))
                                                .rounded(px(4.0))
                                                .bg(to_hsla(p.badge_amber_fill))
                                                .text_size(hermes_theme::ui_px(10.0))
                                                .text_color(to_hsla(p.badge_amber_ink))
                                                .child("running"),
                                        )
                                    }),
                            )
                            .when(!row.preview.is_empty(), |d| {
                                d.child(
                                    div()
                                        .text_size(hermes_theme::ui_px(TYPE_META))
                                        .text_color(to_hsla(p.text_tertiary))
                                        .truncate()
                                        .child(row.preview),
                                )
                            }),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("inbox-rd-{idx}")))
                            .cursor_pointer()
                            .flex_shrink_0()
                            .px(px(8.0))
                            .py(px(3.0))
                            .rounded(px(4.0))
                            .bg(to_hsla(p.surface_keycap))
                            .text_size(hermes_theme::ui_px(11.0))
                            .text_color(to_hsla(p.text_secondary))
                            .on_click(cx.listener(move |this, _, _win, cx| {
                                cx.stop_propagation();
                                this.state.set_session_unread_local(
                                    &prof_read,
                                    &sid_read,
                                    next_unread,
                                );
                                let _ = this.cmd_tx.send(AppCommand::MarkInboxRead {
                                    profile: prof_read.clone(),
                                    session_id: sid_read.clone(),
                                    unread: next_unread,
                                });
                                cx.notify();
                            }))
                            .child(if row.unread { "Mark read" } else { "Unread" }),
                    ),
            );
        }
    }

    div()
        .flex()
        .flex_col()
        .gap(px(10.0))
        .child(
            div()
                .flex()
                .flex_row()
                .justify_end()
                .child(
                    div()
                        .id("inbox-refresh")
                        .cursor_pointer()
                        .px(px(10.0))
                        .py(px(4.0))
                        .rounded(px(5.0))
                        .bg(to_hsla(p.surface_keycap))
                        .text_size(hermes_theme::ui_px(TYPE_META))
                        .text_color(to_hsla(p.text_secondary))
                        .hover(move |s| s.bg(hover))
                        .on_click(cx.listener(|this, _, _win, cx| {
                            this.state.ops_notice = None;
                            let _ = this.cmd_tx.send(AppCommand::FetchInbox {
                                profile: this.state.active_profile.clone(),
                            });
                            cx.notify();
                        }))
                        .child("Refresh"),
                ),
        )
        .child(list)
}

fn render_webhooks_tab(
    view: &HermesAppView,
    window: &mut Window,
    cx: &mut Context<HermesAppView>,
) -> gpui::Div {
    let p = &view.state.palette;
    let hover = to_hsla(p.surface_hover);
    let profile = view.state.active_profile.clone();
    let (enabled, base_url, rows) = parse_webhook_rows(view.state.webhooks_data.as_ref());

    let n_f = view.wh_name_input.read(cx).focus_handle.is_focused(window);
    let n_fh = view.wh_name_input.read(cx).focus_handle.clone();
    let e_f = view.wh_events_input.read(cx).focus_handle.is_focused(window);
    let e_fh = view.wh_events_input.read(cx).focus_handle.clone();
    let p_f = view.wh_prompt_input.read(cx).focus_handle.is_focused(window);
    let p_fh = view.wh_prompt_input.read(cx).focus_handle.clone();
    let d_f = view.wh_deliver_input.read(cx).focus_handle.is_focused(window);
    let d_fh = view.wh_deliver_input.read(cx).focus_handle.clone();

    let prof_en = profile.clone();
    let prof_create = profile.clone();

    div()
        .flex()
        .flex_col()
        .gap(px(14.0))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .p(px(14.0))
                .rounded(px(8.0))
                .bg(to_hsla(p.surface_machine))
                .border_1()
                .border_color(to_hsla(p.stroke_hairline))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .child(
                            div()
                                .text_size(hermes_theme::ui_px(TYPE_BODY))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(if enabled {
                                    "Webhooks enabled"
                                } else {
                                    "Webhooks disabled"
                                }),
                        )
                        .when(!base_url.is_empty(), |d| {
                            d.child(
                                div()
                                    .font_family(FONT_MONO)
                                    .text_size(hermes_theme::ui_px(11.0))
                                    .text_color(to_hsla(p.text_tertiary))
                                    .child(base_url),
                            )
                        }),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .gap(px(6.0))
                        .when(!enabled, |d| {
                            d.child(
                                div()
                                    .id("wh-enable")
                                    .cursor_pointer()
                                    .px(px(10.0))
                                    .py(px(4.0))
                                    .rounded(px(5.0))
                                    .bg(to_hsla(p.surface_brand))
                                    .text_size(hermes_theme::ui_px(TYPE_META))
                                    .text_color(to_hsla(p.text_on_brand))
                                    .on_click(cx.listener(move |this, _, _win, _cx| {
                                        let _ = this.cmd_tx.send(AppCommand::EnableWebhooks {
                                            profile: prof_en.clone(),
                                        });
                                    }))
                                    .child("Enable"),
                            )
                        })
                        .child(
                            div()
                                .id("wh-refresh")
                                .cursor_pointer()
                                .px(px(10.0))
                                .py(px(4.0))
                                .rounded(px(5.0))
                                .bg(to_hsla(p.surface_keycap))
                                .text_size(hermes_theme::ui_px(TYPE_META))
                                .text_color(to_hsla(p.text_secondary))
                                .hover(move |s| s.bg(hover))
                                .on_click(cx.listener(|this, _, _win, _cx| {
                                    let _ = this.cmd_tx.send(AppCommand::FetchWebhooks {
                                        profile: this.state.active_profile.clone(),
                                    });
                                }))
                                .child("Refresh"),
                        ),
                ),
        )
        .when_some(
            view.state.webhook_created_secret.clone(),
            |d, (name, secret)| {
                let copy_sec = secret.clone();
                d.child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap(px(8.0))
                        .p(px(12.0))
                        .rounded(px(8.0))
                        .bg(to_hsla(p.badge_amber_fill))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .flex_1()
                                .min_w_0()
                                .gap(px(2.0))
                                .child(
                                    div()
                                        .text_size(hermes_theme::ui_px(TYPE_META))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(to_hsla(p.badge_amber_ink))
                                        .child(format!(
                                            "One-time signing secret for '{name}' — copy now:"
                                        )),
                                )
                                .child(
                                    div()
                                        .font_family(FONT_MONO)
                                        .text_size(hermes_theme::ui_px(11.0))
                                        .text_color(to_hsla(p.text_primary))
                                        .truncate()
                                        .child(secret),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .gap(px(6.0))
                                .child(
                                    div()
                                        .id("wh-sec-copy")
                                        .cursor_pointer()
                                        .px(px(8.0))
                                        .py(px(3.0))
                                        .rounded(px(4.0))
                                        .bg(to_hsla(p.canvas))
                                        .text_size(hermes_theme::ui_px(11.0))
                                        .on_click(move |_, _, cx| {
                                            cx.write_to_clipboard(ClipboardItem::new_string(
                                                copy_sec.clone(),
                                            ));
                                        })
                                        .child("Copy"),
                                )
                                .child(
                                    div()
                                        .id("wh-sec-dismiss")
                                        .cursor_pointer()
                                        .px(px(8.0))
                                        .py(px(3.0))
                                        .rounded(px(4.0))
                                        .text_size(hermes_theme::ui_px(11.0))
                                        .on_click(cx.listener(|this, _, _win, cx| {
                                            this.state.webhook_created_secret = None;
                                            cx.notify();
                                        }))
                                        .child("Dismiss"),
                                ),
                        ),
                )
            },
        )
        .children(rows.into_iter().enumerate().map(|(idx, row)| {
            let prof_tog = profile.clone();
            let prof_del = profile.clone();
            let name_tog = row.name.clone();
            let name_del = row.name.clone();
            let url_copy = row.url.clone();
            let next_en = !row.enabled;
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .p(px(12.0))
                .rounded(px(8.0))
                .bg(to_hsla(p.surface_machine))
                .border_1()
                .border_color(to_hsla(p.stroke_hairline))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .gap(px(2.0))
                        .child(
                            div()
                                .text_size(hermes_theme::ui_px(TYPE_BODY))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(row.name),
                        )
                        .child(
                            div()
                                .font_family(FONT_MONO)
                                .text_size(hermes_theme::ui_px(11.0))
                                .text_color(to_hsla(p.text_tertiary))
                                .truncate()
                                .child(format!(
                                    "{} · deliver: {} · events: {}",
                                    row.url,
                                    row.deliver,
                                    if row.events.is_empty() {
                                        "any".to_string()
                                    } else {
                                        row.events.join(", ")
                                    }
                                )),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .flex_shrink_0()
                        .gap(px(6.0))
                        .child(
                            div()
                                .id(SharedString::from(format!("wh-cp-{idx}")))
                                .cursor_pointer()
                                .px(px(7.0))
                                .py(px(3.0))
                                .rounded(px(4.0))
                                .bg(to_hsla(p.surface_keycap))
                                .text_size(hermes_theme::ui_px(11.0))
                                .on_click(move |_, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(
                                        url_copy.clone(),
                                    ));
                                })
                                .child("Copy URL"),
                        )
                        .child(
                            div()
                                .id(SharedString::from(format!("wh-tog-{idx}")))
                                .cursor_pointer()
                                .px(px(8.0))
                                .py(px(3.0))
                                .rounded(px(4.0))
                                .bg(to_hsla(if row.enabled {
                                    p.surface_brand
                                } else {
                                    p.surface_keycap
                                }))
                                .text_size(hermes_theme::ui_px(11.0))
                                .text_color(to_hsla(if row.enabled {
                                    p.text_on_brand
                                } else {
                                    p.text_secondary
                                }))
                                .on_click(cx.listener(move |this, _, _win, _cx| {
                                    let _ = this.cmd_tx.send(AppCommand::ToggleWebhook {
                                        profile: prof_tog.clone(),
                                        name: name_tog.clone(),
                                        enabled: next_en,
                                    });
                                }))
                                .child(if row.enabled { "On" } else { "Off" }),
                        )
                        .child(
                            div()
                                .id(SharedString::from(format!("wh-del-{idx}")))
                                .cursor_pointer()
                                .px(px(8.0))
                                .py(px(3.0))
                                .rounded(px(4.0))
                                .bg(to_hsla(p.danger_tint))
                                .text_size(hermes_theme::ui_px(11.0))
                                .text_color(to_hsla(p.text_danger))
                                .on_click(cx.listener(move |this, _, _win, _cx| {
                                    let _ = this.cmd_tx.send(AppCommand::DeleteWebhook {
                                        profile: prof_del.clone(),
                                        name: name_del.clone(),
                                    });
                                }))
                                .child("Delete"),
                        ),
                )
        }))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(8.0))
                .p(px(14.0))
                .rounded(px(8.0))
                .bg(to_hsla(p.surface_machine))
                .border_1()
                .border_color(to_hsla(p.stroke_hairline))
                .child(
                    div()
                        .text_size(hermes_theme::ui_px(TYPE_BODY))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("Create webhook subscription"),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .gap(px(6.0))
                        .child(
                            div()
                                .id("wh-name-box")
                                .cursor_text()
                                .flex_1()
                                .px(px(8.0))
                                .py(px(5.0))
                                .rounded(px(5.0))
                                .bg(to_hsla(p.surface_keycap))
                                .border_1()
                                .border_color(to_hsla(if n_f {
                                    p.stroke_brand
                                } else {
                                    p.stroke_field
                                }))
                                .track_focus(&n_fh)
                                .on_click(cx.listener(|this, _, win, cx| {
                                    let h = this.wh_name_input.read(cx).focus_handle.clone();
                                    win.focus(&h, cx);
                                }))
                                .on_key_down(cx.listener(|this, ev, win, cx| {
                                    this.wh_name_input
                                        .update(cx, |i, cx| i.handle_key_down(ev, win, cx));
                                }))
                                .child(crate::primitives::TextInput::interactive_box(&view.wh_name_input, p, n_f, cx)),
                        )
                        .child(
                            div()
                                .id("wh-events-box")
                                .cursor_text()
                                .flex_1()
                                .px(px(8.0))
                                .py(px(5.0))
                                .rounded(px(5.0))
                                .bg(to_hsla(p.surface_keycap))
                                .border_1()
                                .border_color(to_hsla(if e_f {
                                    p.stroke_brand
                                } else {
                                    p.stroke_field
                                }))
                                .track_focus(&e_fh)
                                .on_click(cx.listener(|this, _, win, cx| {
                                    let h = this.wh_events_input.read(cx).focus_handle.clone();
                                    win.focus(&h, cx);
                                }))
                                .on_key_down(cx.listener(|this, ev, win, cx| {
                                    this.wh_events_input
                                        .update(cx, |i, cx| i.handle_key_down(ev, win, cx));
                                }))
                                .child(crate::primitives::TextInput::interactive_box(&view.wh_events_input, p, e_f, cx)),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .gap(px(6.0))
                        .child(
                            div()
                                .id("wh-prompt-box")
                                .cursor_text()
                                .flex_1()
                                .px(px(8.0))
                                .py(px(5.0))
                                .rounded(px(5.0))
                                .bg(to_hsla(p.surface_keycap))
                                .border_1()
                                .border_color(to_hsla(if p_f {
                                    p.stroke_brand
                                } else {
                                    p.stroke_field
                                }))
                                .track_focus(&p_fh)
                                .on_click(cx.listener(|this, _, win, cx| {
                                    let h = this.wh_prompt_input.read(cx).focus_handle.clone();
                                    win.focus(&h, cx);
                                }))
                                .on_key_down(cx.listener(|this, ev, win, cx| {
                                    this.wh_prompt_input
                                        .update(cx, |i, cx| i.handle_key_down(ev, win, cx));
                                }))
                                .child(crate::primitives::TextInput::interactive_box(&view.wh_prompt_input, p, p_f, cx)),
                        )
                        .child(
                            div()
                                .id("wh-deliver-box")
                                .cursor_text()
                                .w(px(140.0))
                                .px(px(8.0))
                                .py(px(5.0))
                                .rounded(px(5.0))
                                .bg(to_hsla(p.surface_keycap))
                                .border_1()
                                .border_color(to_hsla(if d_f {
                                    p.stroke_brand
                                } else {
                                    p.stroke_field
                                }))
                                .track_focus(&d_fh)
                                .on_click(cx.listener(|this, _, win, cx| {
                                    let h = this.wh_deliver_input.read(cx).focus_handle.clone();
                                    win.focus(&h, cx);
                                }))
                                .on_key_down(cx.listener(|this, ev, win, cx| {
                                    this.wh_deliver_input
                                        .update(cx, |i, cx| i.handle_key_down(ev, win, cx));
                                }))
                                .child(crate::primitives::TextInput::interactive_box(&view.wh_deliver_input, p, d_f, cx)),
                        )
                        .child(
                            div()
                                .id("wh-create-btn")
                                .cursor_pointer()
                                .px(px(12.0))
                                .py(px(5.0))
                                .rounded(px(5.0))
                                .bg(to_hsla(p.surface_brand))
                                .text_size(hermes_theme::ui_px(TYPE_META))
                                .text_color(to_hsla(p.text_on_brand))
                                .on_click(cx.listener(move |this, _, _win, cx| {
                                    let name = this.wh_name_input.read(cx).text.trim().to_string();
                                    if name.is_empty() {
                                        return;
                                    }
                                    let events: Vec<String> = this
                                        .wh_events_input
                                        .read(cx)
                                        .text
                                        .split(',')
                                        .map(|s| s.trim().to_string())
                                        .filter(|s| !s.is_empty())
                                        .collect();
                                    let prompt =
                                        this.wh_prompt_input.read(cx).text.trim().to_string();
                                    let deliver =
                                        this.wh_deliver_input.read(cx).text.trim().to_string();
                                    this.wh_name_input.update(cx, |i, cx| i.clear(cx));
                                    this.wh_prompt_input.update(cx, |i, cx| i.clear(cx));
                                    let _ = this.cmd_tx.send(AppCommand::CreateWebhook {
                                        profile: prof_create.clone(),
                                        name,
                                        events,
                                        prompt,
                                        deliver: if deliver.is_empty() {
                                            "log".to_string()
                                        } else {
                                            deliver
                                        },
                                    });
                                    cx.notify();
                                }))
                                .child("Create"),
                        ),
                ),
        )
}

fn render_command_center_tab(view: &HermesAppView, cx: &mut Context<HermesAppView>) -> gpui::Div {
    let p = &view.state.palette;
    let hover = to_hsla(p.surface_hover);
    let profile = view.state.active_profile.clone();

    let status_text = view
        .state
        .cc_status
        .as_ref()
        .map(|s| {
            let ver = s.get("version").and_then(Value::as_str).unwrap_or("—");
            let active = s
                .get("active_sessions")
                .and_then(Value::as_u64)
                .unwrap_or(0);
            format!("Version: {ver} · Active sessions: {active}")
        })
        .unwrap_or_else(|| "Gateway status not loaded yet.".to_string());

    let totals = view.state.cc_analytics.as_ref().and_then(|a| a.get("totals"));
    let total_sessions = totals
        .and_then(|t| t.get("sessions").or_else(|| t.get("session_count")))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let total_tokens = totals
        .and_then(|t| t.get("total_tokens"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let total_cost = totals
        .and_then(|t| t.get("cost_usd").or_else(|| t.get("total_cost")))
        .and_then(Value::as_f64)
        .unwrap_or(0.0);
    let top_models: Vec<String> = view
        .state
        .cc_analytics
        .as_ref()
        .and_then(|a| a.get("by_model"))
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .take(5)
                .filter_map(|m| {
                    let name = m.get("model")?.as_str()?;
                    let tok = m.get("total_tokens").and_then(Value::as_u64).unwrap_or(0);
                    Some(format!("{name} ({tok} tok)"))
                })
                .collect()
        })
        .unwrap_or_default();

    let log_lines = filter_log_lines(&view.state.cc_logs, &view.state.cc_log_level);
    let empty_count = view.state.cc_empty_count.unwrap_or(0);
    let prof_restart = profile.clone();
    let prof_empty = profile.clone();
    let prof_dry = profile.clone();
    let prof_prune = profile.clone();
    let prof_doc = profile.clone();
    let prof_sec = profile.clone();
    let prof_dbg = profile.clone();

    div()
        .flex()
        .flex_col()
        .gap(px(14.0))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .p(px(14.0))
                .rounded(px(8.0))
                .bg(to_hsla(p.surface_machine))
                .border_1()
                .border_color(to_hsla(p.stroke_hairline))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .child(
                            div()
                                .text_size(hermes_theme::ui_px(TYPE_BODY))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child("System & Gateway"),
                        )
                        .child(
                            div()
                                .font_family(FONT_MONO)
                                .text_size(hermes_theme::ui_px(11.0))
                                .text_color(to_hsla(p.text_tertiary))
                                .child(status_text),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .gap(px(6.0))
                        .child(
                            div()
                                .id("cc-refresh")
                                .cursor_pointer()
                                .px(px(10.0))
                                .py(px(4.0))
                                .rounded(px(5.0))
                                .bg(to_hsla(p.surface_keycap))
                                .text_size(hermes_theme::ui_px(TYPE_META))
                                .hover(move |s| s.bg(hover))
                                .on_click(cx.listener(|this, _, _win, _cx| {
                                    this.fetch_active_ops_tab();
                                }))
                                .child("Refresh"),
                        )
                        .child(
                            div()
                                .id("cc-restart")
                                .cursor_pointer()
                                .px(px(10.0))
                                .py(px(4.0))
                                .rounded(px(5.0))
                                .bg(to_hsla(p.danger_tint))
                                .text_size(hermes_theme::ui_px(TYPE_META))
                                .text_color(to_hsla(p.text_danger))
                                .on_click(cx.listener(move |this, _, _win, _cx| {
                                    let _ = this.cmd_tx.send(AppCommand::RestartGateway {
                                        profile: prof_restart.clone(),
                                    });
                                }))
                                .child("Restart gateway"),
                        ),
                ),
        )
        .child(
            div()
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
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(8.0))
                                .child(
                                    div()
                                        .text_size(hermes_theme::ui_px(TYPE_BODY))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child("Usage & Analytics"),
                                )
                                .child(
                                    div()
                                        .id("cc-live-quotas-btn")
                                        .cursor_pointer()
                                        .px(px(7.0))
                                        .py(px(2.0))
                                        .rounded(px(4.0))
                                        .bg(to_hsla(p.surface_brand_selected))
                                        .text_size(hermes_theme::ui_px(10.0))
                                        .text_color(to_hsla(p.text_brand))
                                        .on_click(cx.listener(|this, _, _win, cx| {
                                            this.state.ops_tab = OpsTab::Usage;
                                            this.state.provider_usage_loading = true;
                                            this.fetch_active_ops_tab();
                                            cx.notify();
                                        }))
                                        .child("Live quotas →"),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .gap(px(4.0))
                                .children([7u32, 30, 365].into_iter().map(|days| {
                                    let active = view.state.cc_days == days;
                                    div()
                                        .id(SharedString::from(format!("cc-days-{days}")))
                                        .cursor_pointer()
                                        .px(px(8.0))
                                        .py(px(2.0))
                                        .rounded(px(4.0))
                                        .bg(to_hsla(if active {
                                            p.surface_brand_selected
                                        } else {
                                            p.surface_keycap
                                        }))
                                        .text_size(hermes_theme::ui_px(11.0))
                                        .text_color(to_hsla(if active {
                                            p.text_brand
                                        } else {
                                            p.text_secondary
                                        }))
                                        .on_click(cx.listener(move |this, _, _win, cx| {
                                            this.state.cc_days = days;
                                            this.fetch_active_ops_tab();
                                            cx.notify();
                                        }))
                                        .child(format!("{days}d"))
                                })),
                        ),
                )
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(hermes_theme::ui_px(12.0))
                        .text_color(to_hsla(p.text_primary))
                        .child(format!(
                            "Sessions: {total_sessions} · Tokens: {total_tokens} · Est. cost: ${total_cost:.4}"
                        )),
                )
                .when(!top_models.is_empty(), |d| {
                    d.child(
                        div()
                            .text_size(hermes_theme::ui_px(11.0))
                            .text_color(to_hsla(p.text_tertiary))
                            .child(format!("Top models: {}", top_models.join(", "))),
                    )
                }),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(8.0))
                .p(px(14.0))
                .rounded(px(8.0))
                .bg(to_hsla(p.surface_machine))
                .border_1()
                .border_color(to_hsla(p.stroke_hairline))
                .child(
                    div()
                        .text_size(hermes_theme::ui_px(TYPE_BODY))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("Maintenance"),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .flex_wrap()
                        .gap(px(8.0))
                        .child(
                            div()
                                .id("cc-del-empty")
                                .cursor_pointer()
                                .px(px(10.0))
                                .py(px(5.0))
                                .rounded(px(5.0))
                                .bg(to_hsla(p.surface_keycap))
                                .text_size(hermes_theme::ui_px(TYPE_META))
                                .hover(move |s| s.bg(hover))
                                .on_click(cx.listener(move |this, _, _win, _cx| {
                                    let _ = this.cmd_tx.send(AppCommand::DeleteEmptySessions {
                                        profile: prof_empty.clone(),
                                    });
                                }))
                                .child(format!("Delete empty ({empty_count})")),
                        )
                        .child(
                            div()
                                .id("cc-prune-dry")
                                .cursor_pointer()
                                .px(px(10.0))
                                .py(px(5.0))
                                .rounded(px(5.0))
                                .bg(to_hsla(p.surface_keycap))
                                .text_size(hermes_theme::ui_px(TYPE_META))
                                .hover(move |s| s.bg(hover))
                                .on_click(cx.listener(move |this, _, _win, _cx| {
                                    let _ = this.cmd_tx.send(AppCommand::PruneOldSessions {
                                        profile: prof_dry.clone(),
                                        older_than_days: 30,
                                        dry_run: true,
                                    });
                                }))
                                .child("Preview prune 30d+"),
                        )
                        .child(
                            div()
                                .id("cc-prune-run")
                                .cursor_pointer()
                                .px(px(10.0))
                                .py(px(5.0))
                                .rounded(px(5.0))
                                .bg(to_hsla(p.danger_tint))
                                .text_size(hermes_theme::ui_px(TYPE_META))
                                .text_color(to_hsla(p.text_danger))
                                .on_click(cx.listener(move |this, _, _win, _cx| {
                                    let _ = this.cmd_tx.send(AppCommand::PruneOldSessions {
                                        profile: prof_prune.clone(),
                                        older_than_days: 30,
                                        dry_run: false,
                                    });
                                }))
                                .child("Prune 30d+"),
                        ),
                ),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(8.0))
                .p(px(14.0))
                .rounded(px(8.0))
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
                                .font_weight(FontWeight::SEMIBOLD)
                                .child("Diagnostics & Security"),
                        )
                        .when(view.state.ops_diag_running, |d| {
                            d.child(
                                div()
                                    .text_size(hermes_theme::ui_px(11.0))
                                    .text_color(to_hsla(p.text_brand))
                                    .child("Running…"),
                            )
                        }),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .flex_wrap()
                        .gap(px(8.0))
                        .child(
                            div()
                                .id("cc-diag-doctor")
                                .cursor_pointer()
                                .px(px(10.0))
                                .py(px(5.0))
                                .rounded(px(5.0))
                                .bg(to_hsla(p.surface_keycap))
                                .text_size(hermes_theme::ui_px(TYPE_META))
                                .hover(move |s| s.bg(hover))
                                .on_click(cx.listener(move |this, _, _win, cx| {
                                    this.state.ops_diag_running = true;
                                    let _ = this.cmd_tx.send(AppCommand::RunOpsDoctor {
                                        profile: prof_doc.clone(),
                                    });
                                    cx.notify();
                                }))
                                .child("Run Doctor"),
                        )
                        .child(
                            div()
                                .id("cc-diag-sec")
                                .cursor_pointer()
                                .px(px(10.0))
                                .py(px(5.0))
                                .rounded(px(5.0))
                                .bg(to_hsla(p.surface_keycap))
                                .text_size(hermes_theme::ui_px(TYPE_META))
                                .hover(move |s| s.bg(hover))
                                .on_click(cx.listener(move |this, _, _win, cx| {
                                    this.state.ops_diag_running = true;
                                    let _ = this.cmd_tx.send(AppCommand::RunSecurityAudit {
                                        profile: prof_sec.clone(),
                                    });
                                    cx.notify();
                                }))
                                .child("Security Audit"),
                        )
                        .child(
                            div()
                                .id("cc-diag-dbg")
                                .cursor_pointer()
                                .px(px(10.0))
                                .py(px(5.0))
                                .rounded(px(5.0))
                                .bg(to_hsla(p.surface_keycap))
                                .text_size(hermes_theme::ui_px(TYPE_META))
                                .hover(move |s| s.bg(hover))
                                .on_click(cx.listener(move |this, _, _win, cx| {
                                    this.state.ops_diag_running = true;
                                    let _ = this.cmd_tx.send(AppCommand::GenerateDebugShare {
                                        profile: prof_dbg.clone(),
                                    });
                                    cx.notify();
                                }))
                                .child("Debug Bundle"),
                        ),
                )
                .when_some(view.state.ops_diag_output.clone(), |d, out| {
                    let kind = view
                        .state
                        .ops_diag_kind
                        .clone()
                        .unwrap_or_else(|| "Result".to_string());
                    let copy_text = out.clone();
                    let ok = view.state.ops_diag_ok;
                    d.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(4.0))
                            .p(px(8.0))
                            .rounded(px(6.0))
                            .bg(to_hsla(p.code_bg))
                            .border_1()
                            .border_color(to_hsla(if ok {
                                p.stroke_hairline
                            } else {
                                p.status_error
                            }))
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .font_family(FONT_MONO)
                                            .text_size(hermes_theme::ui_px(10.0))
                                            .text_color(to_hsla(if ok {
                                                p.text_brand
                                            } else {
                                                p.text_danger
                                            }))
                                            .child(kind),
                                    )
                                    .child(
                                        div()
                                            .id("cc-diag-copy")
                                            .cursor_pointer()
                                            .text_size(hermes_theme::ui_px(10.0))
                                            .text_color(to_hsla(p.text_secondary))
                                            .on_click(move |_, _, cx| {
                                                cx.write_to_clipboard(
                                                    gpui::ClipboardItem::new_string(
                                                        copy_text.clone(),
                                                    ),
                                                );
                                            })
                                            .child("Copy"),
                                    ),
                            )
                            .child(
                                div()
                                    .id("cc-diag-out")
                                    .max_h(px(180.0))
                                    .overflow_y_scroll()
                                    .font_family(FONT_MONO)
                                    .text_size(hermes_theme::ui_px(10.0))
                                    .text_color(to_hsla(p.text_secondary))
                                    .child(out),
                            ),
                    )
                }),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(8.0))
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
                                .gap(px(4.0))
                                .children(
                                    ["desktop", "agent", "gateway", "errors"]
                                        .into_iter()
                                        .map(|f| {
                                            let active = view.state.cc_log_file == f;
                                            div()
                                                .id(SharedString::from(format!("cc-lf-{f}")))
                                                .cursor_pointer()
                                                .px(px(8.0))
                                                .py(px(2.0))
                                                .rounded(px(4.0))
                                                .bg(to_hsla(if active {
                                                    p.surface_brand_selected
                                                } else {
                                                    p.surface_keycap
                                                }))
                                                .text_size(hermes_theme::ui_px(11.0))
                                                .text_color(to_hsla(if active {
                                                    p.text_brand
                                                } else {
                                                    p.text_secondary
                                                }))
                                                .on_click(cx.listener(move |this, _, _win, cx| {
                                                    this.state.cc_log_file = f.to_string();
                                                    this.fetch_active_ops_tab();
                                                    cx.notify();
                                                }))
                                                .child(f)
                                        }),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .gap(px(4.0))
                                .children(
                                    ["ALL", "INFO", "WARNING", "ERROR"]
                                        .into_iter()
                                        .map(|lv| {
                                            let active = view.state.cc_log_level == lv;
                                            div()
                                                .id(SharedString::from(format!("cc-lv-{lv}")))
                                                .cursor_pointer()
                                                .px(px(7.0))
                                                .py(px(2.0))
                                                .rounded(px(4.0))
                                                .bg(to_hsla(if active {
                                                    p.surface_brand_selected
                                                } else {
                                                    p.surface_keycap
                                                }))
                                                .text_size(hermes_theme::ui_px(10.0))
                                                .text_color(to_hsla(if active {
                                                    p.text_brand
                                                } else {
                                                    p.text_tertiary
                                                }))
                                                .on_click(cx.listener(move |this, _, _win, cx| {
                                                    this.state.cc_log_level = lv.to_string();
                                                    cx.notify();
                                                }))
                                                .child(lv)
                                        }),
                                ),
                        ),
                )
                .child(
                    div()
                        .id("cc-logs-scroll")
                        .max_h(px(260.0))
                        .overflow_y_scroll()
                        .p(px(8.0))
                        .rounded(px(6.0))
                        .bg(to_hsla(p.code_bg))
                        .font_family(FONT_MONO)
                        .text_size(hermes_theme::ui_px(11.0))
                        .line_height(px(16.0))
                        .text_color(to_hsla(p.text_secondary))
                        .children(if log_lines.is_empty() {
                            vec![div().child("No matching log lines.")]
                        } else {
                            log_lines
                                .into_iter()
                                .rev()
                                .take(120)
                                .rev()
                                .map(|line| div().child(line))
                                .collect()
                        }),
                ),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parse_inbox_and_webhook_rows_extract_expected_fields() {
        let items = vec![json!({
            "session_id": "cron-1",
            "job_name": "Morning Digest",
            "preview": "3 PRs merged",
            "unread": true,
            "running": false
        })];
        let parsed = parse_inbox_rows(&items);
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].job_name, "Morning Digest");
        assert!(parsed[0].unread);

        let wh = json!({
            "enabled": true,
            "base_url": "http://127.0.0.1:8642/webhooks",
            "subscriptions": [
                { "name": "gh-pr", "events": ["pull_request"], "deliver": "discord", "enabled": true }
            ]
        });
        let (en, base, rows) = parse_webhook_rows(Some(&wh));
        assert!(en);
        assert_eq!(base, "http://127.0.0.1:8642/webhooks");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].url, "http://127.0.0.1:8642/webhooks/gh-pr");
    }

    #[test]
    fn filter_log_lines_matches_warning_and_error_levels() {
        let lines = vec![
            "2026 [INFO] booted".to_string(),
            "2026 [WARN] slow socket".to_string(),
            "2026 [ERROR] request failed".to_string(),
        ];
        assert_eq!(filter_log_lines(&lines, "ALL").len(), 3);
        assert_eq!(filter_log_lines(&lines, "WARNING").len(), 1);
        assert_eq!(filter_log_lines(&lines, "ERROR").len(), 1);
    }
}
