use std::collections::HashMap;

use gpui::{Context, FontWeight, MouseButton, SharedString, Window, div, prelude::*, px};
use hermes_theme::{FONT_MONO, PortalPalette, TYPE_META, to_hsla};
use serde_json::Value;

use crate::app_view::HermesAppView;
use crate::bridge::AppCommand;
use crate::bot_pages::input_field;
use crate::primitives::{PortalIcon, render_icon, render_markdown, render_smooth_spinner};
use crate::shell_sidebar::{agent_tile_color, parse_hex_color, render_bot_avatar};
use crate::state::KanbanDetailTab;

#[derive(Clone)]
struct DraggedKanbanTask {
    task_id: String,
    title: String,
    from_lane: String,
}

struct DraggedKanbanTaskView {
    title: String,
    bg: gpui::Rgba,
    border: gpui::Rgba,
    text: gpui::Rgba,
}

impl gpui::Render for DraggedKanbanTaskView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .max_w(px(260.0))
            .px(px(12.0))
            .py(px(8.0))
            .rounded(px(8.0))
            .bg(to_hsla(self.bg))
            .border_1()
            .border_color(to_hsla(self.border))
            .shadow_lg()
            .text_size(hermes_theme::ui_px(TYPE_META))
            .font_weight(FontWeight::MEDIUM)
            .text_color(to_hsla(self.text))
            .truncate()
            .child(self.title.clone())
    }
}

pub const KANBAN_LANES: &[(&str, &str)] = &[
    ("triage", "Triage"),
    ("todo", "To Do"),
    ("scheduled", "Scheduled"),
    ("ready", "Ready"),
    ("running", "Running"),
    ("blocked", "Blocked"),
    ("review", "Review"),
    ("done", "Done"),
];

const QUICK_CREATE_LANES: &[(&str, &str)] = &[
    ("triage", "Triage"),
    ("todo", "To Do"),
    ("ready", "Ready"),
];

fn lane_display_label(key: &str) -> String {
    match key {
        "triage" => "Triage".to_string(),
        "todo" => "To Do".to_string(),
        "scheduled" => "Scheduled".to_string(),
        "ready" => "Ready".to_string(),
        "running" => "Running".to_string(),
        "blocked" => "Blocked".to_string(),
        "review" => "Review".to_string(),
        "done" => "Done".to_string(),
        "archived" => "Archived".to_string(),
        other => {
            let mut chars = other.chars();
            match chars.next() {
                Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
                None => "Unknown".to_string(),
            }
        }
    }
}

fn normalize_lane_key(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "backlog" | "triage" => "triage".to_string(),
        "todo" | "pending" => "todo".to_string(),
        "scheduled" => "scheduled".to_string(),
        "ready" | "queued" => "ready".to_string(),
        "running" | "in_progress" | "active" => "running".to_string(),
        "blocked" => "blocked".to_string(),
        "review" => "review".to_string(),
        "done" | "completed" | "complete" => "done".to_string(),
        "archived" => "archived".to_string(),
        other => other.to_string(),
    }
}

fn short_id(id: &str) -> String {
    let trimmed = id.trim();
    if trimmed.chars().count() <= 8 {
        trimmed.to_string()
    } else {
        trimmed.chars().take(8).collect()
    }
}

fn priority_label(priority: u8) -> &'static str {
    match priority {
        1 => "Low",
        2 => "Med",
        3 => "High",
        _ => "None",
    }
}

fn priority_chip(priority: u8, p: &PortalPalette) -> Option<(&'static str, gpui::Rgba, gpui::Rgba)> {
    match priority {
        1 => Some(("P1", p.surface_keycap, p.text_secondary)),
        2 => Some(("P2", p.badge_amber_fill, p.badge_amber_ink)),
        3 => Some(("P3", p.danger_tint, p.text_danger)),
        _ => None,
    }
}

fn lane_accent_color(lane: &str, p: &PortalPalette) -> gpui::Rgba {
    match lane {
        "running" => p.status_online,
        "blocked" => p.status_error,
        "review" => p.status_attention,
        "ready" => p.text_brand,
        "scheduled" => p.status_pending,
        "done" => p.text_tertiary,
        "archived" => p.text_quaternary,
        _ => p.text_secondary,
    }
}

/// Extract ordered `(lane_key, lane_label, tasks)` columns from a backend board snapshot.
/// Handles both `{ columns: [{ name, tasks }] }` and flat `{ tasks: [...] }` shapes.
pub fn kanban_columns_from_board(
    board: Option<&Value>,
    include_archived: bool,
) -> Vec<(String, String, Vec<Value>)> {
    let mut grouped: HashMap<String, Vec<Value>> = HashMap::new();
    let mut extra_order: Vec<String> = Vec::new();

    if let Some(b) = board {
        if let Some(cols) = b.get("columns").and_then(Value::as_array) {
            for col in cols {
                let raw_name = col
                    .get("name")
                    .or_else(|| col.get("id"))
                    .and_then(Value::as_str)
                    .unwrap_or("todo");
                let key = normalize_lane_key(raw_name);
                if key == "archived" && !include_archived {
                    continue;
                }
                if !KANBAN_LANES.iter().any(|(k, _)| *k == key)
                    && key != "archived"
                    && !extra_order.contains(&key)
                {
                    extra_order.push(key.clone());
                }
                if let Some(tasks) = col.get("tasks").and_then(Value::as_array) {
                    grouped.entry(key).or_default().extend(tasks.iter().cloned());
                }
            }
        } else if let Some(tasks) = b.get("tasks").and_then(Value::as_array) {
            for task in tasks {
                let raw_status = task
                    .get("status")
                    .or_else(|| task.get("lane"))
                    .and_then(Value::as_str)
                    .unwrap_or("todo");
                let key = normalize_lane_key(raw_status);
                if key == "archived" && !include_archived {
                    continue;
                }
                if !KANBAN_LANES.iter().any(|(k, _)| *k == key)
                    && key != "archived"
                    && !extra_order.contains(&key)
                {
                    extra_order.push(key.clone());
                }
                grouped.entry(key).or_default().push(task.clone());
            }
        }
    }

    let mut out = Vec::new();
    for &(key, label) in KANBAN_LANES {
        out.push((
            key.to_string(),
            label.to_string(),
            grouped.remove(key).unwrap_or_default(),
        ));
    }
    for key in extra_order {
        let label = lane_display_label(&key);
        out.push((
            key.clone(),
            label,
            grouped.remove(&key).unwrap_or_default(),
        ));
    }
    if include_archived || grouped.contains_key("archived") {
        out.push((
            "archived".to_string(),
            "Archived".to_string(),
            grouped.remove("archived").unwrap_or_default(),
        ));
    }
    out
}

/// Filter tasks by free-text query and optional assignee filter (`""` = all, `"__unassigned__"` = none).
pub fn filter_kanban_tasks<'a>(
    tasks: &'a [Value],
    query: &str,
    assignee_filter: &str,
) -> Vec<&'a Value> {
    let q = query.trim().to_ascii_lowercase();
    let af = assignee_filter.trim();
    tasks
        .iter()
        .filter(|task| {
            let asg = task
                .get("assignee")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim();
            if af == "__unassigned__" {
                if !asg.is_empty() {
                    return false;
                }
            } else if !af.is_empty() && asg != af {
                return false;
            }
            if q.is_empty() {
                return true;
            }
            let title = task.get("title").and_then(Value::as_str).unwrap_or("");
            let body = task
                .get("body")
                .or_else(|| task.get("description"))
                .and_then(Value::as_str)
                .unwrap_or("");
            let id = task.get("id").and_then(Value::as_str).unwrap_or("");
            let summary = task
                .get("latest_summary")
                .and_then(Value::as_str)
                .unwrap_or("");
            title.to_ascii_lowercase().contains(&q)
                || body.to_ascii_lowercase().contains(&q)
                || id.to_ascii_lowercase().contains(&q)
                || summary.to_ascii_lowercase().contains(&q)
                || asg.to_ascii_lowercase().contains(&q)
        })
        .collect()
}

/// Extract a linked `(profile, session_id)` from a Kanban task or its latest run.
pub(crate) fn extract_kanban_session_ref(
    task: Option<&Value>,
    runs: &[Value],
) -> Option<(String, String)> {
    let task_profile = task
        .and_then(|t| t.get("assignee").or_else(|| t.get("profile")))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("default");

    if let Some(t) = task {
        for key in ["session_id", "child_session_id", "last_session_id"] {
            if let Some(sid) = t
                .get(key)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                return Some((task_profile.to_string(), sid.to_string()));
            }
        }
    }

    for run in runs.iter().rev() {
        for key in ["session_id", "child_session_id"] {
            if let Some(sid) = run
                .get(key)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                let prof = run
                    .get("profile")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or(task_profile);
                return Some((prof.to_string(), sid.to_string()));
            }
        }
    }
    None
}

/// Format a backend `task_events` row into `(label, optional_detail)`.
pub fn format_kanban_event(event: &Value) -> (String, Option<String>) {
    let kind = event.get("kind").and_then(Value::as_str).unwrap_or("event");
    let payload: Value = match event.get("payload") {
        Some(Value::String(s)) => serde_json::from_str(s).unwrap_or(Value::Null),
        Some(v) => v.clone(),
        None => Value::Null,
    };
    let s = |k: &str| {
        payload
            .get(k)
            .and_then(Value::as_str)
            .filter(|v| !v.is_empty())
    };
    match kind {
        "created" => {
            let status = s("status").map(lane_display_label).unwrap_or_default();
            let assignee = s("assignee").map(|a| format!("@{a}"));
            let label = if status.is_empty() {
                "Created task".to_string()
            } else {
                format!("Created in {status}")
            };
            (label, assignee)
        }
        "status" => {
            let status = s("status").map(lane_display_label).unwrap_or_else(|| "?".to_string());
            (format!("Moved to {status}"), s("reason").map(ToString::to_string))
        }
        "assigned" => {
            if let Some(a) = s("assignee") {
                (format!("Assigned to @{a}"), None)
            } else {
                ("Unassigned".to_string(), None)
            }
        }
        "commented" => (
            format!("Comment by {}", s("author").unwrap_or("someone")),
            None,
        ),
        "claimed" => {
            let src = s("source_status").unwrap_or("");
            let lbl = if src == "review" {
                "Claimed for review"
            } else {
                "Claimed by worker"
            };
            (lbl.to_string(), None)
        }
        "spawned" => {
            let pid = payload.get("pid").and_then(Value::as_u64).map(|p| format!("pid {p}"));
            ("Worker started".to_string(), pid)
        }
        "completed" => ("Completed".to_string(), None),
        "blocked" => ("Blocked".to_string(), s("reason").map(ToString::to_string)),
        "unblocked" => {
            let status = s("status").map(lane_display_label).unwrap_or_default();
            (
                if status.is_empty() {
                    "Unblocked".to_string()
                } else {
                    format!("Unblocked → {status}")
                },
                None,
            )
        }
        "reclaimed" => ("Reclaimed".to_string(), s("reason").map(ToString::to_string)),
        "archived" => ("Archived".to_string(), None),
        "reprioritized" => {
            let pr = payload.get("priority").and_then(Value::as_u64).unwrap_or(0);
            (format!("Priority set to P{pr}"), None)
        }
        other => (other.replace('_', " "), None),
    }
}

fn task_card_snippet(task: &Value) -> Option<String> {
    let raw = task
        .get("latest_summary")
        .or_else(|| task.get("body"))
        .or_else(|| task.get("description"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())?;
    let first_line = raw.lines().find(|l| !l.trim().is_empty()).unwrap_or(raw).trim();
    let snippet: String = first_line.chars().take(120).collect();
    Some(if first_line.chars().count() > 120 {
        format!("{snippet}…")
    } else {
        snippet
    })
}

fn deduplicated_boards(boards: &[Value]) -> Vec<(String, String, Option<u64>)> {
    let mut out: Vec<(String, String, Option<u64>)> = Vec::new();
    let mut has_default = false;
    for b in boards {
        let b_slug = b
            .get("slug")
            .or_else(|| b.get("id"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        if b_slug.is_empty() {
            continue;
        }
        let b_name = b
            .get("name")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(&b_slug)
            .to_string();
        let count = b.get("total").and_then(Value::as_u64);
        if b_slug == "default" {
            has_default = true;
        }
        if !out.iter().any(|(s, _, _)| s == &b_slug) {
            out.push((b_slug, b_name, count));
        }
    }
    if !has_default {
        out.insert(0, ("default".to_string(), "Default".to_string(), None));
    }
    out
}

pub fn render_board_page(
    view: &HermesAppView,
    window: &mut Window,
    cx: &mut Context<HermesAppView>,
) -> gpui::Div {
    let p = &view.state.palette;
    let hover = to_hsla(p.surface_hover);
    let slug = view.state.kanban_slug.clone();
    let include_archived = view.state.kanban_include_archived;
    let hide_empty = view.state.kanban_hide_empty_lanes;
    let columns = kanban_columns_from_board(view.state.kanban_board.as_ref(), include_archived);
    let total_tasks: usize = columns.iter().map(|(_, _, t)| t.len()).sum();

    let boards = deduplicated_boards(&view.state.kanban_boards);
    let active_board_key = if slug.is_empty() { "default" } else { slug.as_str() };
    let active_board_label = boards
        .iter()
        .find(|(s, _, _)| s == active_board_key)
        .map(|(_, name, _)| name.clone())
        .unwrap_or_else(|| "Default".to_string());

    let active_filter_label = if view.state.kanban_filter_assignee.is_empty() {
        "All bots".to_string()
    } else if view.state.kanban_filter_assignee == "__unassigned__" {
        "Unassigned".to_string()
    } else {
        view.state
            .profiles
            .iter()
            .find(|pr| pr.name == view.state.kanban_filter_assignee)
            .map(hermes_protocol::ProfileRow::display_label)
            .unwrap_or_else(|| view.state.kanban_filter_assignee.clone())
    };

    // Single-line Linear-style header toolbar.
    let toolbar = div()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .w_full()
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .child(
                    div()
                        .id("kb-board-picker-btn")
                        .cursor_pointer()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(8.0))
                        .px(px(12.0))
                        .py(px(6.0))
                        .rounded(px(8.0))
                        .bg(to_hsla(p.surface_machine))
                        .border_1()
                        .border_color(to_hsla(if view.state.kanban_board_menu_open {
                            p.stroke_brand
                        } else {
                            p.stroke_hairline
                        }))
                        .hover(move |s| s.bg(hover))
                        .on_click(cx.listener(|this, _, _win, cx| {
                            this.state.kanban_board_menu_open = !this.state.kanban_board_menu_open;
                            this.state.kanban_assignee_menu_open = false;
                            cx.notify();
                        }))
                        .child(
                            div()
                                .text_size(hermes_theme::ui_px(15.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(to_hsla(p.text_primary))
                                .child(active_board_label),
                        )
                        .child(
                            div()
                                .px(px(6.0))
                                .py(px(1.0))
                                .rounded(px(999.0))
                                .bg(to_hsla(p.surface_keycap))
                                .font_family(FONT_MONO)
                                .text_size(hermes_theme::ui_px(10.0))
                                .text_color(to_hsla(p.text_secondary))
                                .child(total_tasks.to_string()),
                        )
                        .child(render_icon(
                            if view.state.kanban_board_menu_open {
                                PortalIcon::ChevronDown
                            } else {
                                PortalIcon::ChevronRight
                            },
                            12.0,
                            p.text_tertiary,
                        )),
                )
                .child(div().w(px(190.0)).child(input_field(
                    "kb-filter-search",
                    &view.kanban_search_input,
                    window,
                    p,
                    false,
                    cx,
                )))
                .child(
                    div()
                        .id("kb-assignee-picker-btn")
                        .cursor_pointer()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(5.0))
                        .px(px(9.0))
                        .py(px(6.0))
                        .rounded(px(6.0))
                        .bg(to_hsla(if !view.state.kanban_filter_assignee.is_empty() {
                            p.surface_brand_selected
                        } else {
                            p.surface_keycap
                        }))
                        .text_size(hermes_theme::ui_px(11.0))
                        .text_color(to_hsla(if !view.state.kanban_filter_assignee.is_empty() {
                            p.text_brand
                        } else {
                            p.text_secondary
                        }))
                        .hover(move |s| s.bg(hover))
                        .on_click(cx.listener(|this, _, _win, cx| {
                            this.state.kanban_assignee_menu_open =
                                !this.state.kanban_assignee_menu_open;
                            this.state.kanban_board_menu_open = false;
                            cx.notify();
                        }))
                        .child(active_filter_label)
                        .child("▾"),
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
                        .id("kb-toggle-empty")
                        .cursor_pointer()
                        .px(px(8.0))
                        .py(px(5.0))
                        .rounded(px(6.0))
                        .bg(to_hsla(if hide_empty {
                            p.surface_brand_selected
                        } else {
                            p.surface_keycap
                        }))
                        .text_size(hermes_theme::ui_px(11.0))
                        .text_color(to_hsla(if hide_empty {
                            p.text_brand
                        } else {
                            p.text_secondary
                        }))
                        .hover(move |s| s.bg(hover))
                        .on_click(cx.listener(|this, _, _win, cx| {
                            this.state.kanban_hide_empty_lanes =
                                !this.state.kanban_hide_empty_lanes;
                            cx.notify();
                        }))
                        .child(if hide_empty {
                            "Show empty"
                        } else {
                            "Hide empty"
                        }),
                )
                .child(
                    div()
                        .id("kb-toggle-archived")
                        .cursor_pointer()
                        .px(px(8.0))
                        .py(px(5.0))
                        .rounded(px(6.0))
                        .bg(to_hsla(if include_archived {
                            p.surface_brand_selected
                        } else {
                            p.surface_keycap
                        }))
                        .text_size(hermes_theme::ui_px(11.0))
                        .text_color(to_hsla(if include_archived {
                            p.text_brand
                        } else {
                            p.text_secondary
                        }))
                        .hover(move |s| s.bg(hover))
                        .on_click(cx.listener(|this, _, _win, cx| {
                            this.state.kanban_include_archived =
                                !this.state.kanban_include_archived;
                            let _ = this.cmd_tx.send(AppCommand::FetchKanban {
                                board: this.state.kanban_slug.clone(),
                                include_archived: this.state.kanban_include_archived,
                            });
                            cx.notify();
                        }))
                        .child(if include_archived {
                            "Hide archived"
                        } else {
                            "Archived"
                        }),
                )
                .child(
                    div()
                        .id("kb-dispatch-btn")
                        .cursor_pointer()
                        .px(px(9.0))
                        .py(px(5.0))
                        .rounded(px(6.0))
                        .bg(to_hsla(p.surface_keycap))
                        .text_size(hermes_theme::ui_px(11.0))
                        .text_color(to_hsla(p.text_brand))
                        .hover(move |s| s.bg(hover))
                        .on_click(cx.listener({
                            let sl = slug.clone();
                            move |this, _, _win, cx| {
                                let _ = this
                                    .cmd_tx
                                    .send(AppCommand::DispatchKanban { board: sl.clone() });
                                cx.notify();
                            }
                        }))
                        .child("Dispatch"),
                )
                .child(
                    div()
                        .id("kb-refresh-btn")
                        .cursor_pointer()
                        .px(px(9.0))
                        .py(px(5.0))
                        .rounded(px(6.0))
                        .bg(to_hsla(p.surface_keycap))
                        .text_size(hermes_theme::ui_px(11.0))
                        .text_color(to_hsla(p.text_secondary))
                        .hover(move |s| s.bg(hover))
                        .on_click(cx.listener({
                            let sl = slug.clone();
                            move |this, _, _win, cx| {
                                let _ = this.cmd_tx.send(AppCommand::FetchKanban {
                                    board: sl.clone(),
                                    include_archived: this.state.kanban_include_archived,
                                });
                                cx.notify();
                            }
                        }))
                        .child("Refresh"),
                )
                .child(
                    div()
                        .id("kb-toggle-create")
                        .cursor_pointer()
                        .px(px(11.0))
                        .py(px(5.0))
                        .rounded(px(6.0))
                        .bg(to_hsla(p.surface_brand))
                        .text_size(hermes_theme::ui_px(11.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(to_hsla(p.text_on_brand))
                        .on_click(cx.listener(|this, _, _win, cx| {
                            this.state.kanban_create_open = !this.state.kanban_create_open;
                            cx.notify();
                        }))
                        .child(if view.state.kanban_create_open {
                            "× Close"
                        } else {
                            "+ Task"
                        }),
                ),
        );

    let board_menu = view.state.kanban_board_menu_open.then(|| {
        div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .p(px(10.0))
            .rounded(px(10.0))
            .bg(to_hsla(p.floating))
            .border_1()
            .border_color(to_hsla(p.stroke_floating))
            .shadow_md()
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .gap(px(6.0))
                    .children(boards.iter().enumerate().map(|(bi, (b_slug, b_name, count))| {
                        let active = b_slug == active_board_key;
                        let target_slug = if b_slug == "default" {
                            String::new()
                        } else {
                            b_slug.clone()
                        };
                        let label = match count {
                            Some(n) => format!("{b_name} · {n}"),
                            None => b_name.clone(),
                        };
                        div()
                            .id(SharedString::from(format!("kb-board-{bi}")))
                            .cursor_pointer()
                            .px(px(10.0))
                            .py(px(5.0))
                            .rounded(px(6.0))
                            .bg(to_hsla(if active {
                                p.surface_brand_selected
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
                                p.text_brand
                            } else {
                                p.text_secondary
                            }))
                            .hover(move |s| s.bg(hover))
                            .on_click(cx.listener(move |this, _, _win, cx| {
                                this.state.kanban_slug = target_slug.clone();
                                this.state.kanban_confirm_delete_board = None;
                                this.state.kanban_board_menu_open = false;
                                let _ = this.cmd_tx.send(AppCommand::FetchKanban {
                                    board: target_slug.clone(),
                                    include_archived: this.state.kanban_include_archived,
                                });
                                cx.notify();
                            }))
                            .child(label)
                    })),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(6.0))
                    .pt(px(4.0))
                    .border_t_1()
                    .border_color(to_hsla(p.stroke_hairline))
                    .child(div().w(px(190.0)).child(input_field(
                        "kb-new-board",
                        &view.kanban_board_input,
                        window,
                        p,
                        false,
                        cx,
                    )))
                    .child(
                        div()
                            .id("kb-add-board")
                            .cursor_pointer()
                            .px(px(10.0))
                            .py(px(5.0))
                            .rounded(px(6.0))
                            .bg(to_hsla(p.surface_brand))
                            .text_size(hermes_theme::ui_px(11.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(to_hsla(p.text_on_brand))
                            .on_click(cx.listener(|this, _, _win, cx| {
                                let name =
                                    this.kanban_board_input.read(cx).text.trim().to_string();
                                if name.is_empty() {
                                    return;
                                }
                                this.kanban_board_input.update(cx, |i, cx| i.clear(cx));
                                this.state.kanban_board_menu_open = false;
                                let _ = this.cmd_tx.send(AppCommand::CreateKanbanBoard { name });
                                cx.notify();
                            }))
                            .child("+ New board"),
                    )
                    .child(div().flex_1())
                    .when(!slug.is_empty() && slug != "default", |row| {
                        let confirming =
                            view.state.kanban_confirm_delete_board.as_deref() == Some(slug.as_str());
                        let sl_del = slug.clone();
                        let sl_arm = slug.clone();
                        if confirming {
                            row.child(
                                div()
                                    .id("kb-del-board-confirm")
                                    .cursor_pointer()
                                    .px(px(8.0))
                                    .py(px(4.0))
                                    .rounded(px(5.0))
                                    .bg(to_hsla(p.danger_tint))
                                    .text_size(hermes_theme::ui_px(11.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(to_hsla(p.text_danger))
                                    .on_click(cx.listener(move |this, _, _win, cx| {
                                        this.state.kanban_confirm_delete_board = None;
                                        this.state.kanban_board_menu_open = false;
                                        this.state.kanban_slug.clear();
                                        let _ = this.cmd_tx.send(AppCommand::DeleteKanbanBoard {
                                            slug: sl_del.clone(),
                                        });
                                        cx.notify();
                                    }))
                                    .child("Confirm archive"),
                            )
                            .child(
                                div()
                                    .id("kb-del-board-cancel")
                                    .cursor_pointer()
                                    .px(px(7.0))
                                    .py(px(4.0))
                                    .rounded(px(5.0))
                                    .bg(to_hsla(p.surface_keycap))
                                    .text_size(hermes_theme::ui_px(11.0))
                                    .text_color(to_hsla(p.text_secondary))
                                    .on_click(cx.listener(|this, _, _win, cx| {
                                        this.state.kanban_confirm_delete_board = None;
                                        cx.notify();
                                    }))
                                    .child("Cancel"),
                            )
                        } else {
                            row.child(
                                div()
                                    .id("kb-del-board")
                                    .cursor_pointer()
                                    .px(px(8.0))
                                    .py(px(4.0))
                                    .rounded(px(5.0))
                                    .bg(to_hsla(p.surface_keycap))
                                    .text_size(hermes_theme::ui_px(11.0))
                                    .text_color(to_hsla(p.text_tertiary))
                                    .hover(move |s| s.bg(hover))
                                    .on_click(cx.listener(move |this, _, _win, cx| {
                                        this.state.kanban_confirm_delete_board =
                                            Some(sl_arm.clone());
                                        cx.notify();
                                    }))
                                    .child("Archive board"),
                            )
                        }
                    }),
            )
    });

    let assignee_menu = view.state.kanban_assignee_menu_open.then(|| {
        div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(6.0))
            .p(px(8.0))
            .rounded(px(8.0))
            .bg(to_hsla(p.floating))
            .border_1()
            .border_color(to_hsla(p.stroke_floating))
            .shadow_md()
            .child(
                div()
                    .id("kb-filter-all")
                    .cursor_pointer()
                    .px(px(8.0))
                    .py(px(4.0))
                    .rounded(px(5.0))
                    .bg(to_hsla(if view.state.kanban_filter_assignee.is_empty() {
                        p.surface_brand_selected
                    } else {
                        p.surface_keycap
                    }))
                    .text_size(hermes_theme::ui_px(11.0))
                    .text_color(to_hsla(if view.state.kanban_filter_assignee.is_empty() {
                        p.text_brand
                    } else {
                        p.text_secondary
                    }))
                    .on_click(cx.listener(|this, _, _win, cx| {
                        this.state.kanban_filter_assignee.clear();
                        this.state.kanban_assignee_menu_open = false;
                        cx.notify();
                    }))
                    .child("All bots"),
            )
            .child(
                div()
                    .id("kb-filter-unassigned")
                    .cursor_pointer()
                    .px(px(8.0))
                    .py(px(4.0))
                    .rounded(px(5.0))
                    .bg(to_hsla(
                        if view.state.kanban_filter_assignee == "__unassigned__" {
                            p.surface_brand_selected
                        } else {
                            p.surface_keycap
                        },
                    ))
                    .text_size(hermes_theme::ui_px(11.0))
                    .text_color(to_hsla(
                        if view.state.kanban_filter_assignee == "__unassigned__" {
                            p.text_brand
                        } else {
                            p.text_secondary
                        },
                    ))
                    .on_click(cx.listener(|this, _, _win, cx| {
                        this.state.kanban_filter_assignee = "__unassigned__".to_string();
                        this.state.kanban_assignee_menu_open = false;
                        cx.notify();
                    }))
                    .child("Unassigned"),
            )
            .children(view.state.ordered_profiles().into_iter().map(|prof| {
                let active = view.state.kanban_filter_assignee == prof.name;
                let pname = prof.name.clone();
                let label = prof.display_label();
                let color = prof
                    .bot_meta_color()
                    .and_then(parse_hex_color)
                    .unwrap_or_else(|| agent_tile_color(&pname));
                let avatar = view.state.profile_avatars.get(&pname);
                div()
                    .id(SharedString::from(format!("kb-flt-{pname}")))
                    .cursor_pointer()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(5.0))
                    .px(px(8.0))
                    .py(px(4.0))
                    .rounded(px(5.0))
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
                        this.state.kanban_filter_assignee = pname.clone();
                        this.state.kanban_assignee_menu_open = false;
                        cx.notify();
                    }))
                    .child(render_bot_avatar(avatar, &label, color, 14.0, 999.0))
                    .child(label)
            }))
    });

    let quick_add = view.state.kanban_create_open.then(|| {
        div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .p(px(10.0))
            .rounded(px(10.0))
            .bg(to_hsla(p.surface_machine))
            .border_1()
            .border_color(to_hsla(p.stroke_brand))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .child(div().flex_1().min_w_0().child(input_field(
                        "kb-new-title",
                        &view.kanban_title_input,
                        window,
                        p,
                        false,
                        cx,
                    )))
                    .child(
                        div()
                            .id("kb-create-priority")
                            .cursor_pointer()
                            .flex_shrink_0()
                            .px(px(8.0))
                            .py(px(6.0))
                            .rounded(px(5.0))
                            .bg(to_hsla(p.surface_keycap))
                            .font_family(FONT_MONO)
                            .text_size(hermes_theme::ui_px(11.0))
                            .text_color(to_hsla(p.text_secondary))
                            .hover(move |s| s.bg(hover))
                            .on_click(cx.listener(|this, _, _win, cx| {
                                this.state.kanban_create_priority =
                                    (this.state.kanban_create_priority + 1) % 4;
                                cx.notify();
                            }))
                            .child(format!(
                                "Priority: {}",
                                priority_label(view.state.kanban_create_priority)
                            )),
                    )
                    .child(
                        div()
                            .id("kb-add-btn")
                            .cursor_pointer()
                            .flex_shrink_0()
                            .px(px(12.0))
                            .py(px(6.0))
                            .rounded(px(6.0))
                            .bg(to_hsla(p.surface_brand))
                            .text_size(hermes_theme::ui_px(TYPE_META))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(to_hsla(p.text_on_brand))
                            .on_click(cx.listener({
                                let sl = slug.clone();
                                move |this, _, _win, cx| {
                                    let title =
                                        this.kanban_title_input.read(cx).text.trim().to_string();
                                    if title.is_empty() {
                                        return;
                                    }
                                    let assignee = (!this.state.kanban_assignee.is_empty())
                                        .then(|| this.state.kanban_assignee.clone());
                                    let status = this.state.kanban_create_lane.clone();
                                    let priority = (this.state.kanban_create_priority > 0)
                                        .then_some(this.state.kanban_create_priority);
                                    this.kanban_title_input.update(cx, |i, cx| i.clear(cx));
                                    this.state.kanban_create_open = false;
                                    let _ = this.cmd_tx.send(AppCommand::CreateKanbanTask {
                                        board: sl.clone(),
                                        title,
                                        body: None,
                                        assignee,
                                        status,
                                        priority,
                                    });
                                    cx.notify();
                                }
                            }))
                            .child("Create"),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .gap(px(4.0))
                    .child(
                        div()
                            .text_size(hermes_theme::ui_px(10.0))
                            .text_color(to_hsla(p.text_quaternary))
                            .pr(px(2.0))
                            .child("Lane:"),
                    )
                    .children(QUICK_CREATE_LANES.iter().map(|&(lk, ll)| {
                        let active = view.state.kanban_create_lane == lk;
                        let lk_s = lk.to_string();
                        div()
                            .id(SharedString::from(format!("kb-clane-{lk}")))
                            .cursor_pointer()
                            .px(px(6.0))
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
                                p.text_secondary
                            }))
                            .on_click(cx.listener(move |this, _, _win, cx| {
                                this.state.kanban_create_lane = lk_s.clone();
                                cx.notify();
                            }))
                            .child(ll)
                    }))
                    .child(
                        div()
                            .text_size(hermes_theme::ui_px(10.0))
                            .text_color(to_hsla(p.text_quaternary))
                            .pl(px(8.0))
                            .pr(px(2.0))
                            .child("Assignee:"),
                    )
                    .child(
                        div()
                            .id("kb-asg-none")
                            .cursor_pointer()
                            .px(px(6.0))
                            .py(px(2.0))
                            .rounded(px(4.0))
                            .bg(to_hsla(if view.state.kanban_assignee.is_empty() {
                                p.surface_brand_selected
                            } else {
                                p.surface_keycap
                            }))
                            .text_size(hermes_theme::ui_px(10.0))
                            .text_color(to_hsla(if view.state.kanban_assignee.is_empty() {
                                p.text_brand
                            } else {
                                p.text_secondary
                            }))
                            .on_click(cx.listener(|this, _, _win, cx| {
                                this.state.kanban_assignee.clear();
                                cx.notify();
                            }))
                            .child("None"),
                    )
                    .children(view.state.ordered_profiles().into_iter().map(|prof| {
                        let active = view.state.kanban_assignee == prof.name;
                        let pname = prof.name.clone();
                        div()
                            .id(SharedString::from(format!("kb-asg-{pname}")))
                            .cursor_pointer()
                            .px(px(6.0))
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
                                p.text_secondary
                            }))
                            .on_click(cx.listener(move |this, _, _win, cx| {
                                this.state.kanban_assignee = pname.clone();
                                cx.notify();
                            }))
                            .child(prof.display_label())
                    })),
            )
    });

    let mut cols_row = div()
        .id("kb-cols-scroll")
        .flex()
        .flex_row()
        .items_start()
        .gap(px(10.0))
        .w_full()
        .min_w_0()
        .pb(px(8.0))
        .overflow_x_scroll();

    let lane_keys: Vec<String> = columns.iter().map(|(k, _, _)| k.clone()).collect();
    let mut hidden_empty_count = 0usize;
    for (lane_idx, (lane_key, lane_label, lane_raw_tasks)) in columns.iter().enumerate() {
        let filtered = filter_kanban_tasks(
            lane_raw_tasks,
            &view.state.kanban_filter_query,
            &view.state.kanban_filter_assignee,
        );
        if hide_empty && filtered.is_empty() {
            hidden_empty_count += 1;
            continue;
        }
        let accent = lane_accent_color(lane_key, p);
        let lane_key_over = lane_key.clone();
        let lane_key_drop = lane_key.clone();
        let lane_key_add = lane_key.clone();
        let board_drop = slug.clone();
        let drop_border = to_hsla(p.stroke_brand);

        let mut col = div()
            .id(SharedString::from(format!("kb-lane-{lane_key}")))
            .flex_shrink_0()
            .w(px(276.0))
            .min_h(px(260.0))
            .flex()
            .flex_col()
            .gap(px(8.0))
            .p(px(10.0))
            .rounded(px(10.0))
            .bg(to_hsla(p.surface_machine))
            .border_1()
            .border_color(to_hsla(p.stroke_hairline))
            .drag_over::<DraggedKanbanTask>(move |style, dragged, _win, _cx| {
                if dragged.from_lane != lane_key_over {
                    style.border_color(drop_border)
                } else {
                    style
                }
            })
            .on_drop(cx.listener(move |this, dragged: &DraggedKanbanTask, _win, cx| {
                if dragged.from_lane != lane_key_drop {
                    if lane_key_drop == "done" {
                        this.state.kanban_done_celebrate = Some((
                            dragged.task_id.clone(),
                            std::time::Instant::now() + std::time::Duration::from_millis(950),
                        ));
                        if this.state.prefs.sound_effects {
                            hermes_host::play_ui_chime(hermes_host::UiSoundCue::KanbanDone);
                        }
                    }
                    let _ = this.cmd_tx.send(AppCommand::MoveKanbanTask {
                        board: board_drop.clone(),
                        task_id: dragged.task_id.clone(),
                        status: lane_key_drop.clone(),
                    });
                    cx.notify();
                }
            }))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .px(px(2.0))
                    .pb(px(4.0))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(7.0))
                            .child(div().w(px(7.0)).h(px(7.0)).rounded_full().bg(to_hsla(accent)))
                            .child(
                                div()
                                    .text_size(hermes_theme::ui_px(TYPE_META))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(to_hsla(p.text_primary))
                                    .child(lane_label.clone()),
                            )
                            .child(
                                div()
                                    .px(px(6.0))
                                    .py(px(1.0))
                                    .rounded(px(999.0))
                                    .bg(to_hsla(p.surface_keycap))
                                    .font_family(FONT_MONO)
                                    .text_size(hermes_theme::ui_px(10.0))
                                    .text_color(to_hsla(p.text_tertiary))
                                    .child(filtered.len().to_string()),
                            ),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("kb-lane-add-{lane_key}")))
                            .cursor_pointer()
                            .px(px(6.0))
                            .py(px(1.0))
                            .rounded(px(4.0))
                            .text_size(hermes_theme::ui_px(13.0))
                            .text_color(to_hsla(p.text_quaternary))
                            .hover(move |s| s.bg(hover))
                            .on_click(cx.listener(move |this, _, _win, cx| {
                                this.state.kanban_create_lane = lane_key_add.clone();
                                this.state.kanban_create_open = true;
                                cx.notify();
                            }))
                            .child("+"),
                    ),
            );

        if filtered.is_empty() {
            col = col.child(
                div()
                    .px(px(6.0))
                    .py(px(14.0))
                    .text_size(hermes_theme::ui_px(11.0))
                    .text_color(to_hsla(p.text_quaternary))
                    .child("Drop tasks here"),
            );
        }

        for task in filtered {
            let tid = task
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let title = task
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or("(untitled)")
                .to_string();
            let assignee = task
                .get("assignee")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let priority = task.get("priority").and_then(Value::as_u64).unwrap_or(0) as u8;
            let block_kind = (lane_key == "blocked")
                .then(|| {
                    task.get("block_kind")
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                        .map(ToString::to_string)
                })
                .flatten();
            let comment_count = task
                .get("comment_count")
                .and_then(Value::as_u64)
                .unwrap_or(0);
            let warn_count = task
                .get("warnings")
                .and_then(|w| w.get("count"))
                .and_then(Value::as_u64)
                .unwrap_or(0);
            let progress = task.get("progress").and_then(|pr| {
                let done = pr.get("done").and_then(Value::as_u64)?;
                let total = pr.get("total").and_then(Value::as_u64)?;
                (total > 0).then_some((done, total))
            });
            let snippet = task_card_snippet(task);
            let prev_lane = lane_idx.checked_sub(1).and_then(|i| lane_keys.get(i).cloned());
            let next_lane = lane_keys.get(lane_idx + 1).cloned();
            let is_running = lane_key == "running";
            let can_quick_ready = matches!(lane_key.as_str(), "triage" | "todo");
            let selected = view.state.kanban_selected_task_id.as_deref() == Some(tid.as_str())
                && !tid.is_empty();

            let tid_open = tid.clone();
            let tid_l = tid.clone();
            let tid_r = tid.clone();
            let tid_q = tid.clone();
            let sl_l = slug.clone();
            let sl_r = slug.clone();
            let sl_q = slug.clone();

            let drag_bg = p.floating;
            let drag_border = p.stroke_brand;
            let drag_text = p.text_primary;
            let has_top_badges = is_running || priority > 0 || warn_count > 0;
            let assignee_profile = (!assignee.is_empty()).then(|| {
                let prof = view.state.profiles.iter().find(|pr| pr.name == assignee);
                let label = prof
                    .map(hermes_protocol::ProfileRow::display_label)
                    .unwrap_or_else(|| assignee.clone());
                let color = prof
                    .and_then(hermes_protocol::ProfileRow::bot_meta_color)
                    .and_then(parse_hex_color)
                    .unwrap_or_else(|| agent_tile_color(&assignee));
                let avatar = view.state.profile_avatars.get(&assignee);
                (label, color, avatar)
            });

            let celebrating = view
                .state
                .kanban_done_celebrate
                .as_ref()
                .is_some_and(|(id, until)| id == &tid && *until > std::time::Instant::now());
            col = col.child(
                div()
                    .id(SharedString::from(format!("kb-card-{tid}")))
                    .cursor_pointer()
                    .w_full()
                    .min_w_0()
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .p(px(11.0))
                    .rounded(px(8.0))
                    .bg(to_hsla(p.elevated))
                    .border_1()
                    .border_color(to_hsla(if celebrating {
                        p.status_online
                    } else if selected {
                        p.stroke_brand
                    } else {
                        p.stroke_hairline
                    }))
                    .when(celebrating, |c| {
                        c.child(
                            div()
                                .text_size(hermes_theme::ui_px(9.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(to_hsla(p.status_online))
                                .child("✓ Done"),
                        )
                    })
                    .hover(move |s| s.bg(hover))
                    .on_drag(
                        DraggedKanbanTask {
                            task_id: tid.clone(),
                            title: title.clone(),
                            from_lane: lane_key.clone(),
                        },
                        move |drag, _pos, _win, cx| {
                            cx.new(|_| DraggedKanbanTaskView {
                                title: drag.title.clone(),
                                bg: drag_bg,
                                border: drag_border,
                                text: drag_text,
                            })
                        },
                    )
                    .on_click(cx.listener(move |this, _, _win, cx| {
                        if !tid_open.is_empty() {
                            this.open_kanban_task(tid_open.clone(), cx);
                        }
                    }))
                    .when(has_top_badges, |d| {
                        d.child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(5.0))
                                .when(is_running, |r| {
                                    r.child(render_smooth_spinner(
                                        SharedString::from(format!("kb-card-spin-{tid}")),
                                        10.0,
                                        p.status_online,
                                    ))
                                })
                                .when_some(priority_chip(priority, p), |r, (lbl, bg, ink)| {
                                    r.child(
                                        div()
                                            .px(px(5.0))
                                            .py(px(1.0))
                                            .rounded(px(3.0))
                                            .bg(to_hsla(bg))
                                            .font_family(FONT_MONO)
                                            .text_size(hermes_theme::ui_px(9.0))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(to_hsla(ink))
                                            .child(lbl),
                                    )
                                })
                                .when(warn_count > 0, |r| {
                                    r.child(
                                        div()
                                            .px(px(5.0))
                                            .py(px(1.0))
                                            .rounded(px(3.0))
                                            .bg(to_hsla(p.danger_tint))
                                            .font_family(FONT_MONO)
                                            .text_size(hermes_theme::ui_px(9.0))
                                            .text_color(to_hsla(p.text_danger))
                                            .child(format!("!{warn_count}")),
                                    )
                                }),
                        )
                    })
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .text_size(hermes_theme::ui_px(13.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(to_hsla(p.text_primary))
                            .child(title),
                    )
                    .when_some(snippet, |d, s| {
                        d.child(
                            div()
                                .w_full()
                                .min_w_0()
                                .truncate()
                                .text_size(hermes_theme::ui_px(11.5))
                                .text_color(to_hsla(p.text_tertiary))
                                .child(s),
                        )
                    })
                    .when_some(block_kind, |d, bk| {
                        d.child(
                            div()
                                .self_start()
                                .px(px(5.0))
                                .py(px(1.0))
                                .rounded(px(4.0))
                                .bg(to_hsla(p.danger_tint))
                                .font_family(FONT_MONO)
                                .text_size(hermes_theme::ui_px(10.0))
                                .text_color(to_hsla(p.text_danger))
                                .child(format!("blocked: {bk}")),
                        )
                    })
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .gap(px(4.0))
                            .pt(px(2.0))
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(6.0))
                                    .min_w_0()
                                    .when_some(assignee_profile, |d, (label, color, avatar)| {
                                        d.child(
                                            div()
                                                .flex()
                                                .flex_row()
                                                .items_center()
                                                .gap(px(4.0))
                                                .min_w_0()
                                                .child(render_bot_avatar(
                                                    avatar, &label, color, 16.0, 999.0,
                                                ))
                                                .child(
                                                    div()
                                                        .truncate()
                                                        .text_size(hermes_theme::ui_px(10.5))
                                                        .text_color(to_hsla(p.text_secondary))
                                                        .child(label),
                                                ),
                                        )
                                    })
                                    .when_some(progress, |d, (done, total)| {
                                        d.child(
                                            div()
                                                .font_family(FONT_MONO)
                                                .text_size(hermes_theme::ui_px(10.0))
                                                .text_color(to_hsla(p.text_tertiary))
                                                .child(format!("{done}/{total}")),
                                        )
                                    })
                                    .when(comment_count > 0, |d| {
                                        d.child(
                                            div()
                                                .font_family(FONT_MONO)
                                                .text_size(hermes_theme::ui_px(10.0))
                                                .text_color(to_hsla(p.text_quaternary))
                                                .child(format!("{comment_count}c")),
                                        )
                                    }),
                            )
                            .when(!tid.is_empty(), |d| {
                                d.child(
                                    div()
                                        .flex()
                                        .flex_row()
                                        .flex_shrink_0()
                                        .gap(px(3.0))
                                        .when(can_quick_ready, |r| {
                                            r.child(
                                                div()
                                                    .id(SharedString::from(format!("kb-run-{tid}")))
                                                    .cursor_pointer()
                                                    .px(px(5.0))
                                                    .rounded(px(3.0))
                                                    .bg(to_hsla(p.surface_brand_selected))
                                                    .text_size(hermes_theme::ui_px(10.0))
                                                    .text_color(to_hsla(p.text_brand))
                                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                        cx.stop_propagation();
                                                    })
                                                    .on_click(cx.listener(move |this, _, _win, cx| {
                                                        cx.stop_propagation();
                                                        let _ = this.cmd_tx.send(
                                                            AppCommand::MoveKanbanTask {
                                                                board: sl_q.clone(),
                                                                task_id: tid_q.clone(),
                                                                status: "ready".to_string(),
                                                            },
                                                        );
                                                        cx.notify();
                                                    }))
                                                    .child("▶"),
                                            )
                                        })
                                        .when_some(prev_lane, |r, target| {
                                            r.child(
                                                div()
                                                    .id(SharedString::from(format!("kb-prev-{tid}")))
                                                    .cursor_pointer()
                                                    .px(px(5.0))
                                                    .rounded(px(3.0))
                                                    .bg(to_hsla(p.surface_keycap))
                                                    .text_size(hermes_theme::ui_px(10.0))
                                                    .text_color(to_hsla(p.text_secondary))
                                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                        cx.stop_propagation();
                                                    })
                                                    .on_click(cx.listener(move |this, _, _win, cx| {
                                                        cx.stop_propagation();
                                                        let _ = this.cmd_tx.send(
                                                            AppCommand::MoveKanbanTask {
                                                                board: sl_l.clone(),
                                                                task_id: tid_l.clone(),
                                                                status: target.clone(),
                                                            },
                                                        );
                                                        cx.notify();
                                                    }))
                                                    .child("←"),
                                            )
                                        })
                                        .when_some(next_lane, |r, target| {
                                            r.child(
                                                div()
                                                    .id(SharedString::from(format!("kb-next-{tid}")))
                                                    .cursor_pointer()
                                                    .px(px(5.0))
                                                    .rounded(px(3.0))
                                                    .bg(to_hsla(p.surface_keycap))
                                                    .text_size(hermes_theme::ui_px(10.0))
                                                    .text_color(to_hsla(p.text_secondary))
                                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                        cx.stop_propagation();
                                                    })
                                                    .on_click(cx.listener(move |this, _, _win, cx| {
                                                        cx.stop_propagation();
                                                        if target == "done" {
                                                            this.state.kanban_done_celebrate = Some((
                                                                tid_r.clone(),
                                                                std::time::Instant::now()
                                                                    + std::time::Duration::from_millis(950),
                                                            ));
                                                            if this.state.prefs.sound_effects {
                                                                hermes_host::play_ui_chime(
                                                                    hermes_host::UiSoundCue::KanbanDone,
                                                                );
                                                            }
                                                        }
                                                        let _ = this.cmd_tx.send(
                                                            AppCommand::MoveKanbanTask {
                                                                board: sl_r.clone(),
                                                                task_id: tid_r.clone(),
                                                                status: target.clone(),
                                                            },
                                                        );
                                                        cx.notify();
                                                    }))
                                                    .child("→"),
                                            )
                                        }),
                                )
                            }),
                    ),
            );
        }
        cols_row = cols_row.child(col);
    }
    if hidden_empty_count > 0 {
        cols_row = cols_row.child(
            div()
                .id("kb-show-empty-chip")
                .cursor_pointer()
                .flex_shrink_0()
                .px(px(12.0))
                .py(px(10.0))
                .rounded(px(10.0))
                .bg(to_hsla(p.surface_keycap))
                .text_size(hermes_theme::ui_px(11.0))
                .text_color(to_hsla(p.text_tertiary))
                .hover(move |s| s.bg(hover))
                .on_click(cx.listener(|this, _, _win, cx| {
                    this.state.kanban_hide_empty_lanes = false;
                    cx.notify();
                }))
                .child(format!("Show {hidden_empty_count} empty")),
        );
    }

    div()
        .flex()
        .flex_col()
        .w_full()
        .min_w_0()
        .gap(px(12.0))
        .when_some(view.state.kanban_status_msg.clone(), |d, msg| {
            d.child(
                div()
                    .px(px(10.0))
                    .py(px(6.0))
                    .rounded(px(6.0))
                    .bg(to_hsla(p.danger_tint))
                    .text_size(hermes_theme::ui_px(TYPE_META))
                    .text_color(to_hsla(p.text_danger))
                    .child(msg),
            )
        })
        .child(toolbar)
        .children(board_menu)
        .children(assignee_menu)
        .children(quick_add)
        .child(cols_row)
}

pub fn render_kanban_task_modal(
    view: &HermesAppView,
    window: &mut Window,
    cx: &mut Context<HermesAppView>,
) -> Option<gpui::Stateful<gpui::Div>> {
    let task_id = view.state.kanban_selected_task_id.clone()?;
    let p = &view.state.palette;
    let hover = to_hsla(p.surface_hover);
    let slug = view.state.kanban_slug.clone();

    let detail = view.state.kanban_task_detail.as_ref();
    let task = detail.map(|d| d.get("task").unwrap_or(d));
    let cur_status = task
        .and_then(|t| t.get("status"))
        .and_then(Value::as_str)
        .map(normalize_lane_key)
        .unwrap_or_else(|| "todo".to_string());
    let cur_assignee = task
        .and_then(|t| t.get("assignee"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let cur_priority = task
        .and_then(|t| t.get("priority"))
        .and_then(Value::as_u64)
        .unwrap_or(0) as u8;
    let result_text = task
        .and_then(|t| t.get("result"))
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .map(ToString::to_string);
    let last_error = task
        .and_then(|t| t.get("last_failure_error"))
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .map(ToString::to_string);
    let workspace_path = task
        .and_then(|t| t.get("workspace_path"))
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .map(ToString::to_string);
    let branch_name = task
        .and_then(|t| t.get("branch_name"))
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .map(ToString::to_string);
    let diagnostics: Vec<Value> = task
        .and_then(|t| t.get("diagnostics"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let comments: Vec<Value> = detail
        .and_then(|d| d.get("comments"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let runs: Vec<Value> = detail
        .and_then(|d| d.get("runs"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let events: Vec<Value> = detail
        .and_then(|d| d.get("events"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let log_content = view
        .state
        .kanban_task_log
        .as_ref()
        .and_then(|l| l.get("content"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();

    let linked_session = extract_kanban_session_ref(task, &runs);
    let desc_preview = view.state.kanban_desc_preview;
    let tab = view.state.kanban_detail_tab;
    let tab_btn = |id: &'static str, lbl: String, t: KanbanDetailTab, cx: &mut Context<HermesAppView>| {
        let active = tab == t;
        div()
            .id(id)
            .cursor_pointer()
            .px(px(9.0))
            .py(px(4.0))
            .rounded(px(5.0))
            .bg(to_hsla(if active {
                p.surface_brand_selected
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
                p.text_brand
            } else {
                p.text_secondary
            }))
            .hover(move |s| s.bg(hover))
            .on_click(cx.listener(move |this, _, _win, cx| {
                this.state.kanban_detail_tab = t;
                cx.notify();
            }))
            .child(lbl)
    };

    let tab_body = match tab {
        KanbanDetailTab::Comments => div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .w_full()
            .min_w_0()
            .children(comments.iter().map(|c| {
                let author = c
                    .get("author")
                    .and_then(Value::as_str)
                    .unwrap_or("user")
                    .to_string();
                let body = c
                    .get("body")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                div()
                    .w_full()
                    .min_w_0()
                    .overflow_hidden()
                    .p(px(8.0))
                    .rounded(px(6.0))
                    .bg(to_hsla(p.canvas))
                    .border_1()
                    .border_color(to_hsla(p.stroke_hairline))
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .child(
                        div()
                            .text_size(hermes_theme::ui_px(10.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(to_hsla(p.text_brand))
                            .child(author),
                    )
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .overflow_hidden()
                            .text_size(hermes_theme::ui_px(TYPE_META))
                            .text_color(to_hsla(p.text_primary))
                            .child(body),
                    )
            }))
            .when(comments.is_empty(), |d| {
                d.child(
                    div()
                        .text_size(hermes_theme::ui_px(11.0))
                        .text_color(to_hsla(p.text_quaternary))
                        .child("No comments yet."),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(6.0))
                    .child(div().flex_1().min_w_0().child(input_field(
                        "kb-comment-input",
                        &view.kanban_comment_input,
                        window,
                        p,
                        false,
                        cx,
                    )))
                    .child(
                        div()
                            .id("kb-comment-send")
                            .cursor_pointer()
                            .px(px(10.0))
                            .py(px(6.0))
                            .rounded(px(5.0))
                            .bg(to_hsla(p.surface_brand))
                            .text_size(hermes_theme::ui_px(11.0))
                            .text_color(to_hsla(p.text_on_brand))
                            .on_click(cx.listener({
                                let sl = slug.clone();
                                let tid = task_id.clone();
                                move |this, _, _win, cx| {
                                    let body = this
                                        .kanban_comment_input
                                        .read(cx)
                                        .text
                                        .trim()
                                        .to_string();
                                    if body.is_empty() {
                                        return;
                                    }
                                    this.kanban_comment_input.update(cx, |i, cx| i.clear(cx));
                                    let _ = this.cmd_tx.send(AppCommand::AddKanbanComment {
                                        board: sl.clone(),
                                        task_id: tid.clone(),
                                        body,
                                    });
                                    cx.notify();
                                }
                            }))
                            .child("Post"),
                    ),
            ),
        KanbanDetailTab::Runs => div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .w_full()
            .min_w_0()
            .children(runs.iter().rev().map(|r| {
                let status = r
                    .get("status")
                    .or_else(|| r.get("outcome"))
                    .and_then(Value::as_str)
                    .unwrap_or("unknown")
                    .to_string();
                let prof = r
                    .get("profile")
                    .and_then(Value::as_str)
                    .unwrap_or("default")
                    .to_string();
                let summary = r
                    .get("summary")
                    .or_else(|| r.get("error"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let run_sid = r
                    .get("session_id")
                    .or_else(|| r.get("child_session_id"))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string);
                let run_ref = run_sid.map(|sid| format!("{prof}/{sid}"));
                div()
                    .w_full()
                    .min_w_0()
                    .overflow_hidden()
                    .p(px(8.0))
                    .rounded(px(6.0))
                    .bg(to_hsla(p.canvas))
                    .border_1()
                    .border_color(to_hsla(p.stroke_hairline))
                    .flex()
                    .flex_col()
                    .gap(px(3.0))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .font_family(FONT_MONO)
                                    .text_size(hermes_theme::ui_px(10.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(to_hsla(p.text_primary))
                                    .child(status),
                            )
                            .child(
                                div()
                                    .text_size(hermes_theme::ui_px(10.0))
                                    .text_color(to_hsla(p.text_brand))
                                    .child(format!("@{prof}")),
                            )
                            .when_some(run_ref, |row, sref| {
                                row.child(div().flex_1()).child(
                                    div()
                                        .id(SharedString::from(format!("kb-run-open-{sref}")))
                                        .cursor_pointer()
                                        .text_size(hermes_theme::ui_px(10.0))
                                        .text_color(to_hsla(p.text_brand))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.state.kanban_selected_task_id = None;
                                            this.open_session_ref(&sref, cx);
                                        }))
                                        .child("Open session →"),
                                )
                            }),
                    )
                    .when(!summary.is_empty(), |d| {
                        d.child(
                            div()
                                .w_full()
                                .min_w_0()
                                .text_size(hermes_theme::ui_px(11.0))
                                .text_color(to_hsla(p.text_secondary))
                                .child(summary),
                        )
                    })
            }))
            .when(runs.is_empty(), |d| {
                d.child(
                    div()
                        .text_size(hermes_theme::ui_px(11.0))
                        .text_color(to_hsla(p.text_quaternary))
                        .child("No runs recorded yet."),
                )
            }),
        KanbanDetailTab::Log => div()
            .w_full()
            .min_w_0()
            .overflow_hidden()
            .p(px(10.0))
            .rounded(px(6.0))
            .bg(to_hsla(p.canvas))
            .border_1()
            .border_color(to_hsla(p.stroke_hairline))
            .font_family(FONT_MONO)
            .text_size(hermes_theme::ui_px(11.0))
            .text_color(to_hsla(if log_content.is_empty() {
                p.text_quaternary
            } else {
                p.text_secondary
            }))
            .child(if log_content.is_empty() {
                "No worker log available yet.".to_string()
            } else {
                log_content
            }),
        KanbanDetailTab::Activity => div()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .w_full()
            .min_w_0()
            .children(events.iter().rev().map(|ev| {
                let (label, detail_txt) = format_kanban_event(ev);
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(6.0))
                    .py(px(3.0))
                    .border_b_1()
                    .border_color(to_hsla(p.stroke_hairline))
                    .child(
                        div()
                            .text_size(hermes_theme::ui_px(11.0))
                            .text_color(to_hsla(p.text_primary))
                            .child(label),
                    )
                    .when_some(detail_txt, |d, dt| {
                        d.child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .font_family(FONT_MONO)
                                .text_size(hermes_theme::ui_px(10.0))
                                .text_color(to_hsla(p.text_tertiary))
                                .child(dt),
                        )
                    })
            }))
            .when(events.is_empty(), |d| {
                d.child(
                    div()
                        .text_size(hermes_theme::ui_px(11.0))
                        .text_color(to_hsla(p.text_quaternary))
                        .child("No activity events yet."),
                )
            }),
    };

    let tab_comments = tab_btn("kb-tab-comments", format!("Comments ({})", comments.len()), KanbanDetailTab::Comments, cx);
    let tab_runs = tab_btn("kb-tab-runs", format!("Runs ({})", runs.len()), KanbanDetailTab::Runs, cx);
    let tab_log = tab_btn("kb-tab-log", "Log".to_string(), KanbanDetailTab::Log, cx);
    let tab_activity = tab_btn("kb-tab-activity", format!("Activity ({})", events.len()), KanbanDetailTab::Activity, cx);

    let sl_save = slug.clone();
    let tid_save = task_id.clone();
    let sl_ready = slug.clone();
    let tid_ready = task_id.clone();
    let sl_reclaim = slug.clone();
    let tid_reclaim = task_id.clone();
    let sl_ref = slug.clone();
    let tid_ref = task_id.clone();
    let sl_del = slug.clone();
    let tid_del = task_id.clone();
    let tid_arm = task_id.clone();
    let confirming_del =
        view.state.kanban_confirm_delete_task.as_deref() == Some(task_id.as_str());

    let modal_card = div()
        .id("kb-task-modal-card")
        .w(px(900.0))
        .max_w(gpui::relative(0.92))
        .max_h(gpui::relative(0.86))
        .overflow_hidden()
        .rounded(px(12.0))
        .bg(to_hsla(p.floating))
        .border_1()
        .border_color(to_hsla(p.stroke_floating))
        .shadow_lg()
        .flex()
        .flex_col()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        // Header
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .px(px(16.0))
                .py(px(12.0))
                .border_b_1()
                .border_color(to_hsla(p.stroke_divider))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(8.0))
                        .child(
                            div()
                                .font_family(FONT_MONO)
                                .text_size(hermes_theme::ui_px(11.0))
                                .text_color(to_hsla(p.text_quaternary))
                                .child(short_id(&task_id)),
                        )
                        .child(
                            div()
                                .px(px(6.0))
                                .py(px(2.0))
                                .rounded(px(4.0))
                                .bg(to_hsla(p.surface_keycap))
                                .text_size(hermes_theme::ui_px(11.0))
                                .text_color(to_hsla(lane_accent_color(&cur_status, p)))
                                .child(lane_display_label(&cur_status)),
                        )
                        .when(view.state.kanban_task_detail_loading, |d| {
                            d.child(render_smooth_spinner("kb-modal-spin", 12.0, p.text_brand))
                        }),
                )
                .child(
                    div()
                        .id("kb-modal-close")
                        .cursor_pointer()
                        .p(px(4.0))
                        .rounded(px(5.0))
                        .hover(move |s| s.bg(hover))
                        .on_click(cx.listener(|this, _, _win, cx| {
                            this.state.kanban_selected_task_id = None;
                            this.state.kanban_confirm_delete_task = None;
                            cx.notify();
                        }))
                        .child(render_icon(PortalIcon::WindowClose, 12.0, p.text_secondary)),
                ),
        )
        // Two-column body
        .child(
            div()
                .flex()
                .flex_row()
                .flex_1()
                .min_h_0()
                .overflow_hidden()
                // Left column
                .child(
                    div()
                        .id("kb-modal-left-scroll")
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .overflow_y_scroll()
                        .p(px(16.0))
                        .gap(px(12.0))
                        .when_some(view.state.kanban_task_detail_error.clone(), |d, err| {
                            d.child(
                                div()
                                    .p(px(8.0))
                                    .rounded(px(6.0))
                                    .bg(to_hsla(p.danger_tint))
                                    .text_size(hermes_theme::ui_px(TYPE_META))
                                    .text_color(to_hsla(p.text_danger))
                                    .child(err),
                            )
                        })
                        .when(!diagnostics.is_empty() || last_error.is_some(), |d| {
                            let msg = last_error.clone().unwrap_or_else(|| {
                                diagnostics
                                    .first()
                                    .and_then(|x| x.get("detail").or_else(|| x.get("title")))
                                    .and_then(Value::as_str)
                                    .unwrap_or("Worker warning")
                                    .to_string()
                            });
                            d.child(
                                div()
                                    .p(px(10.0))
                                    .rounded(px(6.0))
                                    .bg(to_hsla(p.danger_tint))
                                    .border_1()
                                    .border_color(to_hsla(p.status_error))
                                    .flex()
                                    .flex_col()
                                    .gap(px(6.0))
                                    .child(
                                        div()
                                            .text_size(hermes_theme::ui_px(11.0))
                                            .text_color(to_hsla(p.text_danger))
                                            .child(msg),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .flex_row()
                                            .gap(px(6.0))
                                            .child(
                                                div()
                                                    .id("kb-diag-reclaim")
                                                    .cursor_pointer()
                                                    .px(px(8.0))
                                                    .py(px(3.0))
                                                    .rounded(px(4.0))
                                                    .bg(to_hsla(p.canvas))
                                                    .text_size(hermes_theme::ui_px(10.0))
                                                    .text_color(to_hsla(p.text_primary))
                                                    .on_click(cx.listener({
                                                        let sl = slug.clone();
                                                        let tid = task_id.clone();
                                                        move |this, _, _, cx| {
                                                            let _ = this.cmd_tx.send(
                                                                AppCommand::ReclaimKanbanTask {
                                                                    board: sl.clone(),
                                                                    task_id: tid.clone(),
                                                                },
                                                            );
                                                            cx.notify();
                                                        }
                                                    }))
                                                    .child("Reclaim"),
                                            )
                                            .child(
                                                div()
                                                    .id("kb-diag-ready")
                                                    .cursor_pointer()
                                                    .px(px(8.0))
                                                    .py(px(3.0))
                                                    .rounded(px(4.0))
                                                    .bg(to_hsla(p.canvas))
                                                    .text_size(hermes_theme::ui_px(10.0))
                                                    .text_color(to_hsla(p.text_brand))
                                                    .on_click(cx.listener({
                                                        let sl = slug.clone();
                                                        let tid = task_id.clone();
                                                        move |this, _, _, cx| {
                                                            let _ = this.cmd_tx.send(
                                                                AppCommand::MoveKanbanTask {
                                                                    board: sl.clone(),
                                                                    task_id: tid.clone(),
                                                                    status: "ready".to_string(),
                                                                },
                                                            );
                                                            cx.notify();
                                                        }
                                                    }))
                                                    .child("Move to Ready"),
                                            ),
                                    ),
                            )
                        })
                        .child({
                            let preview_title = view
                                .kanban_edit_title_input
                                .read(cx)
                                .text
                                .trim()
                                .to_string();
                            let preview_body = view.kanban_edit_desc_input.read(cx).text.clone();
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(6.0))
                                .child(
                                    div()
                                        .flex()
                                        .flex_row()
                                        .items_center()
                                        .justify_between()
                                        .child(
                                            div()
                                                .text_size(hermes_theme::ui_px(10.0))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(to_hsla(p.text_quaternary))
                                                .child("TITLE & DESCRIPTION"),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .flex_row()
                                                .gap(px(2.0))
                                                .child(
                                                    div()
                                                        .id("kb-desc-mode-preview")
                                                        .cursor_pointer()
                                                        .px(px(7.0))
                                                        .py(px(2.0))
                                                        .rounded(px(4.0))
                                                        .bg(to_hsla(if desc_preview {
                                                            p.surface_brand_selected
                                                        } else {
                                                            p.surface_keycap
                                                        }))
                                                        .text_size(hermes_theme::ui_px(10.0))
                                                        .text_color(to_hsla(if desc_preview {
                                                            p.text_brand
                                                        } else {
                                                            p.text_secondary
                                                        }))
                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                            this.state.kanban_desc_preview = true;
                                                            cx.notify();
                                                        }))
                                                        .child("Preview"),
                                                )
                                                .child(
                                                    div()
                                                        .id("kb-desc-mode-edit")
                                                        .cursor_pointer()
                                                        .px(px(7.0))
                                                        .py(px(2.0))
                                                        .rounded(px(4.0))
                                                        .bg(to_hsla(if !desc_preview {
                                                            p.surface_brand_selected
                                                        } else {
                                                            p.surface_keycap
                                                        }))
                                                        .text_size(hermes_theme::ui_px(10.0))
                                                        .text_color(to_hsla(if !desc_preview {
                                                            p.text_brand
                                                        } else {
                                                            p.text_secondary
                                                        }))
                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                            this.state.kanban_desc_preview = false;
                                                            cx.notify();
                                                        }))
                                                        .child("Edit"),
                                                ),
                                        ),
                                )
                                .when(desc_preview, |d| {
                                    d.child(
                                        div()
                                            .text_size(hermes_theme::ui_px(15.0))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(to_hsla(p.text_primary))
                                            .child(if preview_title.is_empty() {
                                                "Untitled task".to_string()
                                            } else {
                                                preview_title
                                            }),
                                    )
                                    .child(if preview_body.trim().is_empty() {
                                        div()
                                            .text_size(hermes_theme::ui_px(TYPE_META))
                                            .text_color(to_hsla(p.text_quaternary))
                                            .child("No description — switch to Edit to add one.")
                                    } else {
                                        div().w_full().min_w_0().overflow_hidden().child(
                                            render_markdown(
                                                &preview_body,
                                                p,
                                                12.5 * view.state.prefs.ui_text_scale,
                                                &format!("kb-desc-{task_id}"),
                                                &view.state.remote_images,
                                                view.state.copied_feedback.as_deref(),
                                                None,
                                                None,
                                                None,
                                                None,
                                            ),
                                        )
                                    })
                                })
                                .when(!desc_preview, |d| {
                                    d.child(input_field(
                                        "kb-edit-title",
                                        &view.kanban_edit_title_input,
                                        window,
                                        p,
                                        false,
                                        cx,
                                    ))
                                    .child(input_field(
                                        "kb-edit-desc",
                                        &view.kanban_edit_desc_input,
                                        window,
                                        p,
                                        true,
                                        cx,
                                    ))
                                    .child(
                                        div()
                                            .flex()
                                            .flex_row()
                                            .justify_end()
                                            .child(
                                                div()
                                                    .id("kb-edit-save")
                                                    .cursor_pointer()
                                                    .px(px(12.0))
                                                    .py(px(5.0))
                                                    .rounded(px(5.0))
                                                    .bg(to_hsla(p.surface_brand))
                                                    .text_size(hermes_theme::ui_px(11.0))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(to_hsla(p.text_on_brand))
                                                    .on_click(cx.listener(
                                                        move |this, _, _win, cx| {
                                                            let title = this
                                                                .kanban_edit_title_input
                                                                .read(cx)
                                                                .text
                                                                .trim()
                                                                .to_string();
                                                            let body = this
                                                                .kanban_edit_desc_input
                                                                .read(cx)
                                                                .text
                                                                .clone();
                                                            if title.is_empty() {
                                                                return;
                                                            }
                                                            let _ = this.cmd_tx.send(
                                                                AppCommand::UpdateKanbanTask {
                                                                    board: sl_save.clone(),
                                                                    task_id: tid_save.clone(),
                                                                    title: Some(title),
                                                                    body: Some(body),
                                                                    assignee: None,
                                                                    status: None,
                                                                    priority: None,
                                                                },
                                                            );
                                                            this.state.kanban_desc_preview = true;
                                                            cx.notify();
                                                        },
                                                    ))
                                                    .child("Save changes"),
                                            ),
                                    )
                                })
                        })
                        .when_some(result_text, |d, res| {
                            d.child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(6.0))
                                    .p(px(10.0))
                                    .rounded(px(7.0))
                                    .bg(to_hsla(p.surface_machine))
                                    .border_1()
                                    .border_color(to_hsla(p.stroke_hairline))
                                    .child(
                                        div()
                                            .text_size(hermes_theme::ui_px(10.0))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(to_hsla(p.text_quaternary))
                                            .child("RESULT"),
                                    )
                                    .child(
                                        div()
                                            .w_full()
                                            .min_w_0()
                                            .overflow_hidden()
                                            .child(render_markdown(
                                                &res,
                                                p,
                                                12.5 * view.state.prefs.ui_text_scale,
                                                &format!("kb-res-{task_id}"),
                                                &view.state.remote_images,
                                                view.state.copied_feedback.as_deref(),
                                                None,
                                                None,
                                                None,
                                                None,
                                            )),
                                    ),
                            )
                        })
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(8.0))
                                .child(
                                    div()
                                        .flex()
                                        .flex_row()
                                        .flex_wrap()
                                        .gap(px(4.0))
                                        .child(tab_comments)
                                        .child(tab_runs)
                                        .child(tab_log)
                                        .child(tab_activity),
                                )
                                .child(tab_body),
                        ),
                )
                // Right metadata sidebar
                .child(
                    div()
                        .w(px(236.0))
                        .flex_shrink_0()
                        .border_l_1()
                        .border_color(to_hsla(p.stroke_divider))
                        .p(px(14.0))
                        .flex()
                        .flex_col()
                        .gap(px(14.0))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(5.0))
                                .child(
                                    div()
                                        .text_size(hermes_theme::ui_px(10.0))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(to_hsla(p.text_quaternary))
                                        .child("STATUS"),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .flex_row()
                                        .flex_wrap()
                                        .gap(px(4.0))
                                        .children(KANBAN_LANES.iter().map(|&(lk, ll)| {
                                            let active = cur_status == lk;
                                            let sl = slug.clone();
                                            let tid = task_id.clone();
                                            let lk_s = lk.to_string();
                                            div()
                                                .id(SharedString::from(format!("kb-mst-{lk}")))
                                                .cursor_pointer()
                                                .px(px(6.0))
                                                .py(px(3.0))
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
                                                    p.text_secondary
                                                }))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    let _ = this.cmd_tx.send(
                                                        AppCommand::UpdateKanbanTask {
                                                            board: sl.clone(),
                                                            task_id: tid.clone(),
                                                            title: None,
                                                            body: None,
                                                            assignee: None,
                                                            status: Some(lk_s.clone()),
                                                            priority: None,
                                                        },
                                                    );
                                                    cx.notify();
                                                }))
                                                .child(ll)
                                        })),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(5.0))
                                .child(
                                    div()
                                        .text_size(hermes_theme::ui_px(10.0))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(to_hsla(p.text_quaternary))
                                        .child("ASSIGNEE"),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .flex_row()
                                        .flex_wrap()
                                        .gap(px(4.0))
                                        .child(
                                            div()
                                                .id("kb-masg-none")
                                                .cursor_pointer()
                                                .px(px(6.0))
                                                .py(px(3.0))
                                                .rounded(px(4.0))
                                                .bg(to_hsla(if cur_assignee.is_empty() {
                                                    p.surface_brand_selected
                                                } else {
                                                    p.surface_keycap
                                                }))
                                                .text_size(hermes_theme::ui_px(10.0))
                                                .text_color(to_hsla(if cur_assignee.is_empty() {
                                                    p.text_brand
                                                } else {
                                                    p.text_secondary
                                                }))
                                                .on_click(cx.listener({
                                                    let sl = slug.clone();
                                                    let tid = task_id.clone();
                                                    move |this, _, _, cx| {
                                                        let _ = this.cmd_tx.send(
                                                            AppCommand::UpdateKanbanTask {
                                                                board: sl.clone(),
                                                                task_id: tid.clone(),
                                                                title: None,
                                                                body: None,
                                                                assignee: Some(String::new()),
                                                                status: None,
                                                                priority: None,
                                                            },
                                                        );
                                                        cx.notify();
                                                    }
                                                }))
                                                .child("Unassigned"),
                                        )
                                        .children(view.state.profiles.iter().map(|prof| {
                                            let active = cur_assignee == prof.name;
                                            let pname = prof.name.clone();
                                            let sl = slug.clone();
                                            let tid = task_id.clone();
                                            div()
                                                .id(SharedString::from(format!("kb-masg-{pname}")))
                                                .cursor_pointer()
                                                .px(px(6.0))
                                                .py(px(3.0))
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
                                                    p.text_secondary
                                                }))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    let _ = this.cmd_tx.send(
                                                        AppCommand::ReassignKanbanTask {
                                                            board: sl.clone(),
                                                            task_id: tid.clone(),
                                                            profile: pname.clone(),
                                                        },
                                                    );
                                                    cx.notify();
                                                }))
                                                .child(format!("@{}", prof.display_label()))
                                        })),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(5.0))
                                .child(
                                    div()
                                        .text_size(hermes_theme::ui_px(10.0))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(to_hsla(p.text_quaternary))
                                        .child("PRIORITY"),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .flex_row()
                                        .flex_wrap()
                                        .gap(px(4.0))
                                        .children((0u8..=3).map(|pr| {
                                            let active = cur_priority == pr;
                                            let sl = slug.clone();
                                            let tid = task_id.clone();
                                            div()
                                                .id(SharedString::from(format!("kb-mpr-{pr}")))
                                                .cursor_pointer()
                                                .px(px(6.0))
                                                .py(px(3.0))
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
                                                    p.text_secondary
                                                }))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    let _ = this.cmd_tx.send(
                                                        AppCommand::UpdateKanbanTask {
                                                            board: sl.clone(),
                                                            task_id: tid.clone(),
                                                            title: None,
                                                            body: None,
                                                            assignee: None,
                                                            status: None,
                                                            priority: Some(pr),
                                                        },
                                                    );
                                                    cx.notify();
                                                }))
                                                .child(priority_label(pr))
                                        })),
                                ),
                        )
                        .when(workspace_path.is_some() || branch_name.is_some(), |d| {
                            d.child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(3.0))
                                    .child(
                                        div()
                                            .text_size(hermes_theme::ui_px(10.0))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(to_hsla(p.text_quaternary))
                                            .child("WORKSPACE"),
                                    )
                                    .when_some(branch_name, |w, b| {
                                        w.child(
                                            div()
                                                .font_family(FONT_MONO)
                                                .text_size(hermes_theme::ui_px(10.0))
                                                .text_color(to_hsla(p.text_brand))
                                                .child(b),
                                        )
                                    })
                                    .when_some(workspace_path, |w, wp| {
                                        w.child(
                                            div()
                                                .w_full()
                                                .min_w_0()
                                                .overflow_hidden()
                                                .font_family(FONT_MONO)
                                                .text_size(hermes_theme::ui_px(10.0))
                                                .text_color(to_hsla(p.text_tertiary))
                                                .child(wp),
                                        )
                                    }),
                            )
                        })
                        .child(div().flex_1())
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(5.0))
                                .when_some(linked_session, |col, (prof, sid)| {
                                    let sref = format!("{prof}/{sid}");
                                    col.child(
                                        div()
                                            .id("kb-m-open-session")
                                            .cursor_pointer()
                                            .px(px(8.0))
                                            .py(px(5.0))
                                            .rounded(px(5.0))
                                            .bg(to_hsla(p.surface_brand))
                                            .text_size(hermes_theme::ui_px(11.0))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(to_hsla(p.text_on_brand))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.state.kanban_selected_task_id = None;
                                                this.open_session_ref(&sref, cx);
                                            }))
                                            .child("Open Agent Session"),
                                    )
                                })
                                .child(
                                    div()
                                        .id("kb-m-ready")
                                        .cursor_pointer()
                                        .px(px(8.0))
                                        .py(px(5.0))
                                        .rounded(px(5.0))
                                        .bg(to_hsla(p.surface_brand_selected))
                                        .text_size(hermes_theme::ui_px(11.0))
                                        .text_color(to_hsla(p.text_brand))
                                        .hover(move |s| s.bg(hover))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            let _ = this.cmd_tx.send(AppCommand::MoveKanbanTask {
                                                board: sl_ready.clone(),
                                                task_id: tid_ready.clone(),
                                                status: "ready".to_string(),
                                            });
                                            cx.notify();
                                        }))
                                        .child("Move to Ready & Dispatch"),
                                )
                                .child(
                                    div()
                                        .id("kb-m-reclaim")
                                        .cursor_pointer()
                                        .px(px(8.0))
                                        .py(px(5.0))
                                        .rounded(px(5.0))
                                        .bg(to_hsla(p.surface_keycap))
                                        .text_size(hermes_theme::ui_px(11.0))
                                        .text_color(to_hsla(p.text_secondary))
                                        .hover(move |s| s.bg(hover))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            let _ = this.cmd_tx.send(AppCommand::ReclaimKanbanTask {
                                                board: sl_reclaim.clone(),
                                                task_id: tid_reclaim.clone(),
                                            });
                                            cx.notify();
                                        }))
                                        .child("Reclaim"),
                                )
                                .child(
                                    div()
                                        .id("kb-m-refresh")
                                        .cursor_pointer()
                                        .px(px(8.0))
                                        .py(px(5.0))
                                        .rounded(px(5.0))
                                        .bg(to_hsla(p.surface_keycap))
                                        .text_size(hermes_theme::ui_px(11.0))
                                        .text_color(to_hsla(p.text_secondary))
                                        .hover(move |s| s.bg(hover))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.state.kanban_task_detail_loading = true;
                                            let _ = this.cmd_tx.send(
                                                AppCommand::FetchKanbanTaskDetail {
                                                    board: sl_ref.clone(),
                                                    task_id: tid_ref.clone(),
                                                },
                                            );
                                            cx.notify();
                                        }))
                                        .child("Refresh"),
                                )
                                .child(if confirming_del {
                                    div()
                                        .flex()
                                        .flex_row()
                                        .gap(px(4.0))
                                        .child(
                                            div()
                                                .id("kb-m-del-confirm")
                                                .cursor_pointer()
                                                .flex_1()
                                                .px(px(8.0))
                                                .py(px(5.0))
                                                .rounded(px(5.0))
                                                .bg(to_hsla(p.danger_tint))
                                                .text_size(hermes_theme::ui_px(11.0))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(to_hsla(p.text_danger))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.state.kanban_selected_task_id = None;
                                                    this.state.kanban_confirm_delete_task = None;
                                                    let _ = this.cmd_tx.send(
                                                        AppCommand::DeleteKanbanTask {
                                                            board: sl_del.clone(),
                                                            task_id: tid_del.clone(),
                                                        },
                                                    );
                                                    cx.notify();
                                                }))
                                                .child("Confirm delete"),
                                        )
                                        .child(
                                            div()
                                                .id("kb-m-del-cancel")
                                                .cursor_pointer()
                                                .px(px(7.0))
                                                .py(px(5.0))
                                                .rounded(px(5.0))
                                                .bg(to_hsla(p.surface_keycap))
                                                .text_size(hermes_theme::ui_px(11.0))
                                                .text_color(to_hsla(p.text_secondary))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.state.kanban_confirm_delete_task = None;
                                                    cx.notify();
                                                }))
                                                .child("No"),
                                        )
                                        .into_any_element()
                                } else {
                                    div()
                                        .id("kb-m-del")
                                        .cursor_pointer()
                                        .px(px(8.0))
                                        .py(px(5.0))
                                        .rounded(px(5.0))
                                        .bg(to_hsla(p.surface_keycap))
                                        .text_size(hermes_theme::ui_px(11.0))
                                        .text_color(to_hsla(p.text_danger))
                                        .hover(move |s| s.bg(hover))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.state.kanban_confirm_delete_task =
                                                Some(tid_arm.clone());
                                            cx.notify();
                                        }))
                                        .child("Delete task")
                                        .into_any_element()
                                }),
                        ),
                ),
        );

    Some(
        div()
            .id("kb-task-modal-backdrop")
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .bottom_0()
            .bg(gpui::hsla(0.0, 0.0, 0.0, 0.45))
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.state.kanban_selected_task_id = None;
                    this.state.kanban_confirm_delete_task = None;
                    cx.notify();
                }),
            )
            .child(modal_card),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn kanban_columns_from_board_supports_columns_and_flat_tasks() {
        let col_board = json!({
            "columns": [
                { "name": "triage", "tasks": [{ "id": "t1", "title": "Spec" }] },
                { "name": "running", "tasks": [{ "id": "t2", "title": "Build" }] },
                { "name": "custom_lane", "tasks": [{ "id": "t3", "title": "Extra" }] },
                { "name": "archived", "tasks": [{ "id": "t4", "title": "Old" }] }
            ]
        });
        let cols = kanban_columns_from_board(Some(&col_board), false);
        assert!(cols.iter().any(|(k, _, t)| k == "triage" && t.len() == 1));
        assert!(cols.iter().any(|(k, _, t)| k == "running" && t.len() == 1));
        assert!(cols.iter().any(|(k, _, t)| k == "custom_lane" && t.len() == 1));
        assert!(!cols.iter().any(|(k, _, _)| k == "archived"));

        let cols_arch = kanban_columns_from_board(Some(&col_board), true);
        assert!(cols_arch.iter().any(|(k, _, t)| k == "archived" && t.len() == 1));

        let flat = json!({
            "tasks": [
                { "id": "f1", "title": "One", "status": "in_progress" },
                { "id": "f2", "title": "Two", "status": "backlog" }
            ]
        });
        let fcols = kanban_columns_from_board(Some(&flat), false);
        assert!(fcols.iter().any(|(k, _, t)| k == "running" && t.len() == 1));
        assert!(fcols.iter().any(|(k, _, t)| k == "triage" && t.len() == 1));
    }

    #[test]
    fn filter_kanban_tasks_matches_query_and_assignee() {
        let tasks = vec![
            json!({ "id": "a1", "title": "Fix login", "assignee": "alice", "body": "oauth" }),
            json!({ "id": "b2", "title": "Add metrics", "assignee": "", "latest_summary": "done" }),
        ];
        assert_eq!(filter_kanban_tasks(&tasks, "", "").len(), 2);
        assert_eq!(filter_kanban_tasks(&tasks, "", "__unassigned__").len(), 1);
        assert_eq!(filter_kanban_tasks(&tasks, "oauth", "alice").len(), 1);
        assert_eq!(filter_kanban_tasks(&tasks, "oauth", "bob").len(), 0);
    }

    #[test]
    fn format_kanban_event_humanizes_known_kinds() {
        let (lbl, det) = format_kanban_event(&json!({
            "kind": "status",
            "payload": "{\"status\":\"ready\",\"reason\":\"unblocked\"}"
        }));
        assert_eq!(lbl, "Moved to Ready");
        assert_eq!(det.as_deref(), Some("unblocked"));

        let (lbl2, det2) = format_kanban_event(&json!({
            "kind": "spawned",
            "payload": { "pid": 4321 }
        }));
        assert_eq!(lbl2, "Worker started");
        assert_eq!(det2.as_deref(), Some("pid 4321"));
    }

    #[test]
    fn extract_kanban_session_ref_prefers_task_then_latest_run() {
        let task = json!({ "assignee": "miri", "session_id": "s-task" });
        let runs = vec![json!({ "profile": "echo", "session_id": "s-run-1" })];
        assert_eq!(
            extract_kanban_session_ref(Some(&task), &runs),
            Some(("miri".to_string(), "s-task".to_string()))
        );

        let task_no_sid = json!({ "assignee": "miri" });
        let runs_multi = vec![
            json!({ "profile": "echo", "session_id": "s-old" }),
            json!({ "profile": "lyra", "child_session_id": "s-new" }),
        ];
        assert_eq!(
            extract_kanban_session_ref(Some(&task_no_sid), &runs_multi),
            Some(("lyra".to_string(), "s-new".to_string()))
        );
        assert_eq!(extract_kanban_session_ref(None, &[]), None);
    }
}
