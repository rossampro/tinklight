use std::collections::HashSet;
use std::path::Path;

use gpui::{Context, FontWeight, SharedString, Window, div, prelude::*, px};
use hermes_protocol::ServerRequestKind;
use hermes_theme::{FONT_DISPLAY, FONT_MONO, TYPE_META, to_hsla};
use serde_json::Value;

use crate::app_view::HermesAppView;
use crate::bridge::AppCommand;
use crate::primitives::{PortalIcon, extract_markdown_items, render_icon};
use crate::shell_sidebar::{agent_tile_color, parse_hex_color, render_bot_avatar};
use crate::state::{ActivePage, ChatMessage, ConnectionBanner, OverviewItemFilter, PendingRequest};

/// Strict 7-state agent status priority matching Electron's `overview-status.ts`:
/// `Offline > NeedsYou > Working > Thinking > StillWorking > Background > Ready`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverviewStatus {
    Offline,
    NeedsYou,
    Working,
    Thinking,
    StillWorking,
    Background,
    Ready,
}

impl OverviewStatus {
    pub fn label(self) -> &'static str {
        match self {
            Self::Offline => "Offline",
            Self::NeedsYou => "Needs you",
            Self::Working => "Working",
            Self::Thinking => "Thinking",
            Self::StillWorking => "Still working",
            Self::Background => "Running in background",
            Self::Ready => "Ready",
        }
    }
}

pub fn compute_overview_status(
    reachable: bool,
    needs_input: bool,
    running: bool,
    has_payload_or_tool: bool,
    stalled: bool,
    background_subagents: bool,
) -> OverviewStatus {
    if !reachable {
        return OverviewStatus::Offline;
    }
    if needs_input {
        return OverviewStatus::NeedsYou;
    }
    if running && has_payload_or_tool {
        return OverviewStatus::Working;
    }
    if running {
        return OverviewStatus::Thinking;
    }
    if stalled {
        return OverviewStatus::StillWorking;
    }
    if background_subagents {
        return OverviewStatus::Background;
    }
    OverviewStatus::Ready
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CronJobRow {
    pub id: String,
    pub name: String,
    pub schedule: String,
    pub prompt: String,
    pub deliver: String,
    pub status: String,
    pub profile: String,
    pub paused: bool,
}

fn cron_job_from_value(job: &Value) -> Option<CronJobRow> {
    let obj = job.as_object()?;
    let id = obj
        .get("id")
        .or_else(|| obj.get("job_id"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let name = obj
        .get("name")
        .or_else(|| obj.get("title"))
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("Routine")
        .to_string();
    let schedule = obj
        .get("schedule")
        .or_else(|| obj.get("cron"))
        .map(|v| match v {
            Value::String(s) => s.clone(),
            Value::Object(map) => map
                .get("display")
                .or_else(|| map.get("expr"))
                .or_else(|| map.get("cron"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            _ => String::new(),
        })
        .unwrap_or_default();
    let status = obj
        .get("status")
        .or_else(|| obj.get("state"))
        .and_then(Value::as_str)
        .unwrap_or("idle")
        .to_string();
    let profile = obj
        .get("profile")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("default")
        .to_string();
    let paused = status.eq_ignore_ascii_case("paused")
        || obj.get("paused").and_then(Value::as_bool) == Some(true)
        || obj.get("enabled").and_then(Value::as_bool) == Some(false);
    let prompt = obj
        .get("prompt")
        .or_else(|| obj.get("message"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let deliver = obj
        .get("deliver")
        .or_else(|| obj.get("delivery_target"))
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("local")
        .to_string();
    Some(CronJobRow {
        id,
        name,
        schedule,
        prompt,
        deliver,
        status,
        profile,
        paused,
    })
}

/// Parse cron jobs from top-level array, `{ "jobs": [...] }`, or `{ "routines": [...] }`.
pub(crate) fn parse_cron_jobs(data: &Value) -> Vec<CronJobRow> {
    let arr = data
        .as_array()
        .or_else(|| data.get("jobs").and_then(Value::as_array))
        .or_else(|| data.get("routines").and_then(Value::as_array));
    let Some(items) = arr else {
        return Vec::new();
    };
    items.iter().filter_map(cron_job_from_value).collect()
}

pub(crate) fn filter_routines_for_profile(jobs: &[CronJobRow], profile: &str) -> Vec<CronJobRow> {
    let target = if profile.trim().is_empty() {
        "default"
    } else {
        profile.trim()
    };
    let mut rows: Vec<CronJobRow> = jobs
        .iter()
        .filter(|j| j.profile == target)
        .cloned()
        .collect();
    rows.sort_by(|a, b| {
        a.paused
            .cmp(&b.paused)
            .then_with(|| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()))
    });
    rows
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionArtifactItem {
    pub kind: String,
    pub title: String,
    pub content: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionFileItem {
    pub label: String,
    pub target: String,
    pub is_image: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionLinkItem {
    pub label: String,
    pub href: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SessionItems {
    pub artifacts: Vec<SessionArtifactItem>,
    pub files: Vec<SessionFileItem>,
    pub links: Vec<SessionLinkItem>,
}

impl SessionItems {
    pub fn total(&self) -> usize {
        self.artifacts.len() + self.files.len() + self.links.len()
    }
}

/// Extract deduplicated artifacts, files/images, and `http(s)` links from transcript (newest first).
pub fn extract_session_items(messages: &[ChatMessage]) -> SessionItems {
    let mut out = SessionItems::default();
    let mut seen_artifacts = HashSet::new();
    let mut seen_files = HashSet::new();
    let mut seen_links = HashSet::new();

    for msg in messages.iter().rev() {
        let extracted = extract_markdown_items(&msg.text);
        for (kind, title, content) in extracted.artifacts {
            let key = format!("{kind}\0{title}\0{}", content.len());
            if seen_artifacts.insert(key) {
                out.artifacts.push(SessionArtifactItem {
                    kind,
                    title,
                    content,
                });
            }
        }
        for (label, target, is_image) in extracted.files {
            if seen_files.insert(target.clone()) {
                out.files.push(SessionFileItem {
                    label,
                    target,
                    is_image,
                });
            }
        }
        for media_url in &msg.media_paths {
            let trimmed = media_url.trim();
            if !trimmed.is_empty() && seen_files.insert(trimmed.to_string()) {
                let label = trimmed
                    .rsplit(['/', '\\'])
                    .next()
                    .unwrap_or("media")
                    .to_string();
                let lower = trimmed.to_ascii_lowercase();
                let is_image = lower.ends_with(".png")
                    || lower.ends_with(".jpg")
                    || lower.ends_with(".jpeg")
                    || lower.ends_with(".webp")
                    || lower.ends_with(".gif");
                out.files.push(SessionFileItem {
                    label,
                    target: trimmed.to_string(),
                    is_image,
                });
            }
        }
        for (label, href) in extracted.links {
            if seen_links.insert(href.clone()) {
                out.links.push(SessionLinkItem { label, href });
            }
        }
    }
    out
}

fn pending_request_summary(req: &PendingRequest) -> String {
    match &req.kind {
        ServerRequestKind::Approval(ap) => ap
            .command
            .as_deref()
            .or(ap.path.as_deref())
            .or(ap.description.as_deref())
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("Approval needed")
            .to_string(),
        ServerRequestKind::Clarify(cl) => cl
            .questions
            .first()
            .map(|q| q.question.as_str())
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("Question needs your answer")
            .to_string(),
        ServerRequestKind::Sudo(sd) => {
            if sd.command.trim().is_empty() {
                "Administrator password".to_string()
            } else {
                sd.command.clone()
            }
        }
        ServerRequestKind::DisplayInstallSudo(d) => d
            .description
            .clone()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "Bot Screen install password".to_string()),
        ServerRequestKind::Secret(sc) => {
            if !sc.prompt.trim().is_empty() {
                sc.prompt.clone()
            } else if !sc.env_var.trim().is_empty() {
                sc.env_var.clone()
            } else {
                "Secret required".to_string()
            }
        }
        ServerRequestKind::VaultUnlock(v) => {
            let name = if v.display_name.trim().is_empty() {
                v.backend.as_str()
            } else {
                v.display_name.as_str()
            };
            format!("Unlock vault: {name}")
        }
        ServerRequestKind::VaultSaveLogin(v) => format!("Save login: {}", v.site),
        ServerRequestKind::VaultCode(v) => format!(
            "2FA code{}",
            v.site
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .map(|s| format!(": {s}"))
                .unwrap_or_default()
        ),
        ServerRequestKind::ThemePick(tp) => format!("Pick {} theme", tp.picker),
        ServerRequestKind::SetupBeat(sb) => sb
            .question
            .clone()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| format!("Setup: {}", sb.beat)),
        ServerRequestKind::DeviceAuthorize(da) => format!("Device access: {}", da.summary),
        ServerRequestKind::DeviceExec(de) => format!("Device exec: {}", de.exec_id),
        ServerRequestKind::DeviceCancel(dc) => format!("Device cancel: {}", dc.exec_id),
        ServerRequestKind::DeviceRelease(_) => "Device grant release".to_string(),
        ServerRequestKind::Connection(_) => "Connection request".to_string(),
        ServerRequestKind::Other { method, .. } => format!("Request: {method}"),
    }
}

fn item_meta_tag(target: &str, is_image: bool) -> String {
    let base = target.split(['?', '#']).next().unwrap_or(target);
    if let Some((_, ext)) = base.rsplit_once('.')
        && !ext.is_empty()
        && ext.len() <= 5
        && ext.chars().all(|c| c.is_ascii_alphanumeric())
    {
        return ext.to_ascii_uppercase();
    }
    if is_image {
        "IMG".to_string()
    } else {
        "FILE".to_string()
    }
}

pub fn render_overview_tab(
    view: &HermesAppView,
    _window: &mut Window,
    cx: &mut Context<HermesAppView>,
) -> gpui::Div {
    let p = &view.state.palette;
    let hover = to_hsla(p.surface_hover);
    let profile_name = view.state.active_profile.clone();
    let prof_row = view.state.profiles.iter().find(|r| r.name == profile_name);
    let display_label = prof_row
        .map(|r| r.display_label())
        .unwrap_or_else(|| profile_name.clone());
    let tile_color = prof_row
        .and_then(|r| r.bot_meta_color())
        .and_then(parse_hex_color)
        .unwrap_or_else(|| agent_tile_color(&profile_name));
    let avatar = view.state.profile_avatars.get(&profile_name);

    let tr = view.state.active_transcript();
    let reachable = matches!(view.state.connection, ConnectionBanner::Connected);
    let pending_reqs = tr
        .map(|t| t.pending_requests.as_slice())
        .unwrap_or(&[]);
    let needs_input = !pending_reqs.is_empty();
    let running = tr.is_some_and(|t| t.running);
    let has_payload_or_tool = tr.is_some_and(|t| {
        t.messages
            .last()
            .is_some_and(|m| m.streaming && (!m.text.is_empty() || !m.tools.is_empty()))
    });
    let background_subagents = tr.is_some_and(|t| t.subagents.iter().any(|s| s.is_live()));
    let stalled = running
        && tr
            .and_then(|t| t.last_event_at)
            .is_some_and(|t| t.elapsed() >= std::time::Duration::from_secs(20));
    let status = compute_overview_status(
        reachable,
        needs_input,
        running,
        has_payload_or_tool,
        stalled,
        background_subagents,
    );

    let (dot_bg, dot_border) = match status {
        OverviewStatus::Ready => (to_hsla(p.status_online), None),
        OverviewStatus::Working => (to_hsla(p.text_brand), None),
        OverviewStatus::Thinking => (to_hsla(p.text_tertiary), None),
        OverviewStatus::NeedsYou => (to_hsla(p.status_attention), None),
        OverviewStatus::StillWorking => (to_hsla(p.sidebar), Some(to_hsla(p.text_brand))),
        OverviewStatus::Background => (to_hsla(p.sidebar), Some(to_hsla(p.text_tertiary))),
        OverviewStatus::Offline => (to_hsla(p.text_quaternary), None),
    };

    let model_short = view
        .state
        .active_model
        .rsplit('/')
        .next()
        .unwrap_or(&view.state.active_model)
        .trim()
        .to_string();

    // 1) Centered Agent Header
    let mut header = div()
        .flex()
        .flex_col()
        .items_center()
        .w_full()
        .min_w_0()
        .gap(px(10.0))
        .pt(px(8.0))
        .pb(px(4.0))
        .child(
            div()
                .flex_shrink_0()
                .rounded_full()
                .border_1()
                .border_color(to_hsla(p.stroke_hairline))
                .child(render_bot_avatar(avatar, &display_label, tile_color, 88.0, 44.0)),
        )
        .child(
            div()
                .w_full()
                .min_w_0()
                .text_center()
                .font_family(FONT_DISPLAY)
                .text_size(hermes_theme::ui_px(24.0))
                .line_height(px(26.0))
                .text_color(to_hsla(p.text_primary))
                .child(display_label),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .child(
                    div()
                        .w(px(7.0))
                        .h(px(7.0))
                        .rounded_full()
                        .bg(dot_bg)
                        .when_some(dot_border, |d, bc| d.border_1().border_color(bc)),
                )
                .child(
                    div()
                        .text_size(hermes_theme::ui_px(TYPE_META))
                        .text_color(to_hsla(p.text_secondary))
                        .child(status.label()),
                ),
        );
    if !model_short.is_empty() {
        header = header.child(
            div()
                .max_w_full()
                .truncate()
                .px(px(8.0))
                .py(px(2.0))
                .rounded(px(99.0))
                .bg(to_hsla(p.surface_keycap))
                .border_1()
                .border_color(to_hsla(p.stroke_hairline))
                .font_family(FONT_MONO)
                .text_size(hermes_theme::ui_px(10.0))
                .text_color(to_hsla(p.text_tertiary))
                .child(model_short),
        );
    }

    let mut inner = div()
        .flex()
        .flex_col()
        .w_full()
        .min_w_0()
        .gap(px(18.0))
        .child(header);

    // 2) Needs you (conditional)
    if !pending_reqs.is_empty() {
        let mut needs_card = div()
            .flex()
            .flex_col()
            .w_full()
            .min_w_0()
            .gap(px(6.0))
            .p(px(10.0))
            .rounded(px(10.0))
            .bg(to_hsla(p.surface_machine))
            .border_1()
            .border_color(to_hsla(p.status_attention));
        for (idx, req) in pending_reqs.iter().enumerate() {
            let summary = pending_request_summary(req);
            needs_card = needs_card.child(
                div()
                    .flex()
                    .flex_row()
                    .w_full()
                    .min_w_0()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .flex_1()
                            .min_w_0()
                            .items_center()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .w(px(6.0))
                                    .h(px(6.0))
                                    .rounded_full()
                                    .bg(to_hsla(p.status_attention)),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(hermes_theme::ui_px(TYPE_META))
                                    .text_color(to_hsla(p.text_primary))
                                    .child(summary),
                            ),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("ov-review-{idx}")))
                            .cursor_pointer()
                            .flex_shrink_0()
                            .px(px(8.0))
                            .py(px(3.0))
                            .rounded(px(5.0))
                            .bg(to_hsla(p.surface_keycap))
                            .border_1()
                            .border_color(to_hsla(p.stroke_hairline))
                            .text_size(hermes_theme::ui_px(11.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(to_hsla(p.text_primary))
                            .hover(move |s| s.bg(hover))
                            .on_click(cx.listener(|this, _, _win, cx| {
                                this.transcript_list.scroll_to_end();
                                cx.notify();
                            }))
                            .child("Review"),
                    ),
            );
        }
        inner = inner.child(
            div()
                .flex()
                .flex_col()
                .w_full()
                .min_w_0()
                .gap(px(6.0))
                .child(
                    div()
                        .text_size(hermes_theme::ui_px(TYPE_META))
                        .text_color(to_hsla(p.text_quaternary))
                        .child("Needs you"),
                )
                .child(needs_card),
        );
    }

    // 3) Routines (filtered to active agent profile)
    let all_jobs = view
        .state
        .cron_data
        .as_ref()
        .map(parse_cron_jobs)
        .unwrap_or_default();
    let routines = filter_routines_for_profile(&all_jobs, &profile_name);
    let mut routines_card = div()
        .flex()
        .flex_col()
        .w_full()
        .min_w_0()
        .gap(px(4.0))
        .p(px(10.0))
        .rounded(px(10.0))
        .bg(to_hsla(p.surface_machine));

    if let Some(err) = &view.state.cron_error
        && routines.is_empty()
    {
        routines_card = routines_card.child(
            div()
                .flex()
                .flex_col()
                .items_start()
                .gap(px(8.0))
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .text_size(hermes_theme::ui_px(TYPE_META))
                        .text_color(to_hsla(p.text_danger))
                        .child(err.clone()),
                )
                .child(
                    div()
                        .id("ov-routines-retry")
                        .cursor_pointer()
                        .px(px(10.0))
                        .py(px(4.0))
                        .rounded(px(5.0))
                        .bg(to_hsla(p.surface_keycap))
                        .border_1()
                        .border_color(to_hsla(p.stroke_hairline))
                        .text_size(hermes_theme::ui_px(11.0))
                        .text_color(to_hsla(p.text_primary))
                        .hover(move |s| s.bg(hover))
                        .on_click(cx.listener(|this, _, _win, cx| {
                            this.state.cron_error = None;
                            let _ = this.cmd_tx.send(AppCommand::FetchCron);
                            cx.notify();
                        }))
                        .child("Retry"),
                ),
        );
    } else if routines.is_empty() {
        routines_card = routines_card.child(
            div()
                .flex()
                .flex_col()
                .items_start()
                .gap(px(8.0))
                .child(
                    div()
                        .text_size(hermes_theme::ui_px(TYPE_META))
                        .text_color(to_hsla(p.text_tertiary))
                        .child("No routines yet"),
                )
                .child(
                    div()
                        .id("ov-routines-new-empty")
                        .cursor_pointer()
                        .px(px(10.0))
                        .py(px(4.0))
                        .rounded(px(5.0))
                        .bg(to_hsla(p.surface_keycap))
                        .border_1()
                        .border_color(to_hsla(p.stroke_hairline))
                        .text_size(hermes_theme::ui_px(11.0))
                        .text_color(to_hsla(p.text_primary))
                        .hover(move |s| s.bg(hover))
                        .on_click(cx.listener(|this, _, win, cx| {
                            this.open_page(ActivePage::Routines, win, cx);
                            let fh = this.cron_name_input.read(cx).focus_handle.clone();
                            win.focus(&fh, cx);
                        }))
                        .child("+ New routine"),
                ),
        );
    } else {
        for (idx, job) in routines.iter().enumerate() {
            let is_pending = !job.id.is_empty() && view.state.cron_pending_ids.contains(&job.id);
            let job_id = job.id.clone();
            let job_profile = job.profile.clone();
            let job_paused = job.paused;
            let enabled = !job.paused;
            routines_card = routines_card.child(
                div()
                    .flex()
                    .flex_row()
                    .w_full()
                    .min_w_0()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .h(px(32.0))
                    .px(px(4.0))
                    .rounded(px(6.0))
                    .hover(move |s| s.bg(hover))
                    .child(
                        div()
                            .id(SharedString::from(format!("ov-routine-row-{idx}")))
                            .cursor_pointer()
                            .flex()
                            .flex_row()
                            .flex_1()
                            .min_w_0()
                            .items_center()
                            .gap(px(7.0))
                            .on_click(cx.listener(|this, _, win, cx| {
                                this.open_page(ActivePage::Routines, win, cx);
                            }))
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(render_icon(PortalIcon::Routines, 14.0, p.text_tertiary)),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(hermes_theme::ui_px(TYPE_META))
                                    .text_color(to_hsla(if enabled {
                                        p.text_primary
                                    } else {
                                        p.text_tertiary
                                    }))
                                    .child(job.name.clone()),
                            ),
                    )
                    .when(!job.id.is_empty(), |d| {
                        d.child(
                            div()
                                .id(SharedString::from(format!("ov-routine-tog-{idx}")))
                                .cursor_pointer()
                                .flex_shrink_0()
                                .px(px(8.0))
                                .py(px(2.0))
                                .rounded(px(99.0))
                                .bg(to_hsla(if enabled {
                                    p.surface_brand_selected
                                } else {
                                    p.surface_keycap
                                }))
                                .border_1()
                                .border_color(to_hsla(if enabled {
                                    p.stroke_brand
                                } else {
                                    p.stroke_hairline
                                }))
                                .text_size(hermes_theme::ui_px(10.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(to_hsla(if is_pending {
                                    p.text_quaternary
                                } else if enabled {
                                    p.text_brand
                                } else {
                                    p.text_tertiary
                                }))
                                .on_click(cx.listener(move |this, _, _win, cx| {
                                    if is_pending {
                                        return;
                                    }
                                    this.state.cron_pending_ids.insert(job_id.clone());
                                    let _ = this.cmd_tx.send(AppCommand::ToggleCron {
                                        job_id: job_id.clone(),
                                        paused: job_paused,
                                        profile: Some(job_profile.clone()),
                                    });
                                    cx.notify();
                                }))
                                .child(if is_pending {
                                    "…"
                                } else if enabled {
                                    "On"
                                } else {
                                    "Off"
                                }),
                        )
                    }),
            );
        }
    }

    inner = inner.child(
        div()
            .flex()
            .flex_col()
            .w_full()
            .min_w_0()
            .gap(px(6.0))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .id("ov-routines-link")
                            .cursor_pointer()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(4.0))
                            .text_size(hermes_theme::ui_px(TYPE_META))
                            .text_color(to_hsla(p.text_brand))
                            .on_click(cx.listener(|this, _, win, cx| {
                                this.open_page(ActivePage::Routines, win, cx);
                            }))
                            .child("Routines")
                            .child("›"),
                    )
                    .child(
                        div()
                            .id("ov-routines-add")
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .justify_center()
                            .w(px(22.0))
                            .h(px(22.0))
                            .rounded(px(5.0))
                            .text_size(hermes_theme::ui_px(14.0))
                            .text_color(to_hsla(p.text_quaternary))
                            .hover(move |s| s.bg(hover))
                            .on_click(cx.listener(|this, _, win, cx| {
                                this.open_page(ActivePage::Routines, win, cx);
                                let fh = this.cron_name_input.read(cx).focus_handle.clone();
                                win.focus(&fh, cx);
                            }))
                            .child("+"),
                    ),
            )
            .child(routines_card),
    );

    // 4) Items from this chat (purely derived from active transcript)
    let items = tr
        .map(|t| extract_session_items(&t.messages))
        .unwrap_or_default();
    let total_items = items.total();
    let kinds_count = usize::from(!items.artifacts.is_empty())
        + usize::from(!items.files.is_empty())
        + usize::from(!items.links.is_empty());
    let active_filter = match view.state.overview_item_filter {
        OverviewItemFilter::Artifacts if !items.artifacts.is_empty() => {
            OverviewItemFilter::Artifacts
        }
        OverviewItemFilter::Files if !items.files.is_empty() => OverviewItemFilter::Files,
        OverviewItemFilter::Links if !items.links.is_empty() => OverviewItemFilter::Links,
        _ => OverviewItemFilter::All,
    };

    let mut items_section = div()
        .flex()
        .flex_col()
        .w_full()
        .min_w_0()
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
                        .text_color(to_hsla(p.text_quaternary))
                        .child("Items"),
                )
                .when(total_items > 0, |d| {
                    d.child(
                        div()
                            .px(px(6.0))
                            .py(px(1.0))
                            .rounded(px(99.0))
                            .bg(to_hsla(p.surface_brand_selected))
                            .font_family(FONT_MONO)
                            .text_size(hermes_theme::ui_px(10.0))
                            .text_color(to_hsla(p.text_brand))
                            .child(total_items.to_string()),
                    )
                }),
        );

    if kinds_count >= 2 {
        let mut chips = div()
            .flex()
            .flex_row()
            .flex_wrap()
            .gap(px(4.0))
            .child(filter_chip(
                "ov-filter-all",
                "All".to_string(),
                OverviewItemFilter::All,
                active_filter == OverviewItemFilter::All,
                p,
                cx,
            ));
        if !items.artifacts.is_empty() {
            chips = chips.child(filter_chip(
                "ov-filter-artifacts",
                format!("Artifacts {}", items.artifacts.len()),
                OverviewItemFilter::Artifacts,
                active_filter == OverviewItemFilter::Artifacts,
                p,
                cx,
            ));
        }
        if !items.files.is_empty() {
            chips = chips.child(filter_chip(
                "ov-filter-files",
                format!("Files {}", items.files.len()),
                OverviewItemFilter::Files,
                active_filter == OverviewItemFilter::Files,
                p,
                cx,
            ));
        }
        if !items.links.is_empty() {
            chips = chips.child(filter_chip(
                "ov-filter-links",
                format!("Web {}", items.links.len()),
                OverviewItemFilter::Links,
                active_filter == OverviewItemFilter::Links,
                p,
                cx,
            ));
        }
        items_section = items_section.child(chips);
    }

    let mut items_card = div()
        .flex()
        .flex_col()
        .w_full()
        .min_w_0()
        .gap(px(2.0))
        .p(px(10.0))
        .rounded(px(10.0))
        .bg(to_hsla(p.surface_machine));

    let show_artifacts = matches!(
        active_filter,
        OverviewItemFilter::All | OverviewItemFilter::Artifacts
    );
    let show_files = matches!(
        active_filter,
        OverviewItemFilter::All | OverviewItemFilter::Files
    );
    let show_links = matches!(
        active_filter,
        OverviewItemFilter::All | OverviewItemFilter::Links
    );

    if total_items == 0 {
        items_card = items_card.child(
            div()
                .text_size(hermes_theme::ui_px(TYPE_META))
                .text_color(to_hsla(p.text_tertiary))
                .child("Files from this chat show up here"),
        );
    } else {
        if show_artifacts {
            for (i, art) in items.artifacts.iter().enumerate() {
                let kind = art.kind.clone();
                let content = art.content.clone();
                let meta = art.kind.to_ascii_uppercase();
                items_card = items_card.child(
                    div()
                        .id(SharedString::from(format!("ov-art-{i}")))
                        .cursor_pointer()
                        .flex()
                        .flex_row()
                        .w_full()
                        .min_w_0()
                        .items_center()
                        .justify_between()
                        .gap(px(8.0))
                        .h(px(30.0))
                        .px(px(6.0))
                        .rounded(px(5.0))
                        .hover(move |s| s.bg(hover))
                        .on_click(cx.listener(move |this, _, win, cx| {
                            if kind == "html" || kind == "svg" {
                                this.preview_html_artifact(content.clone(), win, cx);
                            } else {
                                cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                    content.clone(),
                                ));
                            }
                        }))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(hermes_theme::ui_px(TYPE_META))
                                .text_color(to_hsla(p.text_primary))
                                .child(art.title.clone()),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .font_family(FONT_MONO)
                                .text_size(hermes_theme::ui_px(10.0))
                                .text_color(to_hsla(p.text_tertiary))
                                .child(meta),
                        ),
                );
            }
        }
        if show_files {
            for (i, file) in items.files.iter().enumerate() {
                let target = file.target.clone();
                let meta = item_meta_tag(&file.target, file.is_image);
                items_card = items_card.child(
                    div()
                        .id(SharedString::from(format!("ov-file-{i}")))
                        .cursor_pointer()
                        .flex()
                        .flex_row()
                        .w_full()
                        .min_w_0()
                        .items_center()
                        .justify_between()
                        .gap(px(8.0))
                        .h(px(30.0))
                        .px(px(6.0))
                        .rounded(px(5.0))
                        .hover(move |s| s.bg(hover))
                        .on_click(move |_, _, _| {
                            if target.starts_with("http://") || target.starts_with("https://") {
                                let _ = hermes_host::open_external_url(&target);
                            } else {
                                let _ = hermes_host::open_local_file(Path::new(&target));
                            }
                        })
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(hermes_theme::ui_px(TYPE_META))
                                .text_color(to_hsla(p.text_primary))
                                .child(file.label.clone()),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .font_family(FONT_MONO)
                                .text_size(hermes_theme::ui_px(10.0))
                                .text_color(to_hsla(p.text_tertiary))
                                .child(meta),
                        ),
                );
            }
        }
        if show_links {
            for (i, link) in items.links.iter().enumerate() {
                let href = link.href.clone();
                items_card = items_card.child(
                    div()
                        .id(SharedString::from(format!("ov-link-{i}")))
                        .cursor_pointer()
                        .flex()
                        .flex_row()
                        .w_full()
                        .min_w_0()
                        .items_center()
                        .justify_between()
                        .gap(px(8.0))
                        .h(px(30.0))
                        .px(px(6.0))
                        .rounded(px(5.0))
                        .hover(move |s| s.bg(hover))
                        .on_click(move |_, _, _| {
                            let _ = hermes_host::open_external_url(&href);
                        })
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(hermes_theme::ui_px(TYPE_META))
                                .text_color(to_hsla(p.text_brand))
                                .child(link.label.clone()),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .font_family(FONT_MONO)
                                .text_size(hermes_theme::ui_px(10.0))
                                .text_color(to_hsla(p.text_tertiary))
                                .child("LINK"),
                        ),
                );
            }
        }
    }

    items_section = items_section.child(items_card);
    inner = inner.child(items_section);

    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .w_full()
        .overflow_hidden()
        .child(
            div()
                .id("overview-pane-scroll")
                .flex_1()
                .min_h_0()
                .w_full()
                .overflow_y_scroll()
                .px(px(16.0))
                .py(px(18.0))
                .child(inner),
        )
}

fn filter_chip(
    id: &'static str,
    label: String,
    value: OverviewItemFilter,
    active: bool,
    p: &hermes_theme::PortalPalette,
    cx: &mut Context<HermesAppView>,
) -> gpui::Stateful<gpui::Div> {
    let hover = to_hsla(p.surface_hover);
    div()
        .id(id)
        .cursor_pointer()
        .px(px(8.0))
        .py(px(2.0))
        .rounded(px(99.0))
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
        .text_size(hermes_theme::ui_px(10.0))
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
            this.state.overview_item_filter = value;
            cx.notify();
        }))
        .child(label)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn overview_status_follows_strict_priority() {
        assert_eq!(
            compute_overview_status(false, true, true, true, true, true),
            OverviewStatus::Offline
        );
        assert_eq!(
            compute_overview_status(true, true, true, true, true, true),
            OverviewStatus::NeedsYou
        );
        assert_eq!(
            compute_overview_status(true, false, true, true, true, true),
            OverviewStatus::Working
        );
        assert_eq!(
            compute_overview_status(true, false, true, false, true, true),
            OverviewStatus::Thinking
        );
        assert_eq!(
            compute_overview_status(true, false, false, false, true, true),
            OverviewStatus::StillWorking
        );
        assert_eq!(
            compute_overview_status(true, false, false, false, false, true),
            OverviewStatus::Background
        );
        assert_eq!(
            compute_overview_status(true, false, false, false, false, false),
            OverviewStatus::Ready
        );
    }

    #[test]
    fn parse_and_filter_routines_handles_array_and_profiles() {
        let raw_arr = json!([
            { "id": "1", "name": "Zeta", "schedule": "0 9 * * *", "status": "idle", "profile": "mother" },
            { "id": "2", "name": "Alpha", "schedule": "0 8 * * *", "status": "paused", "profile": "mother" },
            { "id": "3", "name": "Beta", "schedule": { "display": "daily" }, "enabled": true }
        ]);
        let jobs = parse_cron_jobs(&raw_arr);
        assert_eq!(jobs.len(), 3);
        let mother = filter_routines_for_profile(&jobs, "mother");
        assert_eq!(mother.len(), 2);
        // Active first, paused second.
        assert_eq!(mother[0].name, "Zeta");
        assert!(!mother[0].paused);
        assert_eq!(mother[1].name, "Alpha");
        assert!(mother[1].paused);

        let default_jobs = filter_routines_for_profile(&jobs, "default");
        assert_eq!(default_jobs.len(), 1);
        assert_eq!(default_jobs[0].schedule, "daily");
    }

    #[test]
    fn extract_session_items_collects_artifacts_files_and_links_deduped() {
        let mut msg1 = ChatMessage::assistant_streaming();
        msg1.streaming = false;
        msg1.text = "See [Docs](https://example.com/docs) and https://example.com/docs\n\n\
             ```html\n<html><head><title>Demo</title></head><body>Hi</body></html>\n```\n\n\
             MEDIA:C:/tmp/out.png"
            .to_string();
        msg1.media_paths
            .push("https://cdn.test/pic.webp".to_string());
        let mut msg2 = ChatMessage::assistant_streaming();
        msg2.streaming = false;
        msg2.text = "```rust\nfn a() {}\nfn b() {}\nfn c() {}\nfn d() {}\n```\n".to_string();
        let items = extract_session_items(&[msg1, msg2]);
        assert_eq!(items.artifacts.len(), 2);
        assert_eq!(items.artifacts[0].kind, "code");
        assert_eq!(items.artifacts[1].kind, "html");
        assert_eq!(items.artifacts[1].title, "Demo");
        assert_eq!(items.links.len(), 1);
        assert_eq!(items.links[0].href, "https://example.com/docs");
        assert_eq!(items.files.len(), 2);
        assert!(items.files.iter().any(|f| f.target == "C:/tmp/out.png"));
        assert!(items.files.iter().any(|f| f.target == "https://cdn.test/pic.webp"));
    }
}
