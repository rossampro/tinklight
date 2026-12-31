//! Hermes Desktop parity presentation helpers for tool calls and multi-tool runs.

use serde_json::Value;

use crate::state::ToolCallItem;

/// Display metadata for one tool call row (quiet inline scaffold row + structured drawer).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolDisplayInfo {
    pub verb: String,
    pub target: Option<String>,
    pub device_badge: Option<String>,
    pub duration_label: Option<String>,
    pub formatted_args: Option<String>,
    pub copy_text: Option<String>,
    pub has_details: bool,
}

/// Summary header for a multi-tool run (`2+` tool calls in one assistant message).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolRunSummary {
    pub label: String,
    pub step_count: usize,
    pub duration_label: Option<String>,
    pub live: bool,
    pub has_error: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum RunCategory {
    Edit,
    Explore,
    Search,
    Read,
    Browse,
    Interact,
    Analyze,
    Run,
    Delegate,
    Other,
}

const CATEGORY_ORDER: &[RunCategory] = &[
    RunCategory::Edit,
    RunCategory::Explore,
    RunCategory::Search,
    RunCategory::Read,
    RunCategory::Browse,
    RunCategory::Interact,
    RunCategory::Analyze,
    RunCategory::Run,
    RunCategory::Delegate,
    RunCategory::Other,
];

fn category_copy(cat: RunCategory) -> (&'static str, &'static str, &'static str, &'static str) {
    // (past, present, singular, plural)
    match cat {
        RunCategory::Edit => ("Edited", "Editing", "file", "files"),
        RunCategory::Explore => ("Explored", "Exploring", "file", "files"),
        RunCategory::Search => ("Searched", "Searching", "query", "queries"),
        RunCategory::Read => ("Read", "Reading", "page", "pages"),
        RunCategory::Browse => ("Opened", "Opening", "page", "pages"),
        RunCategory::Interact => (
            "Performed",
            "Performing",
            "browser action",
            "browser actions",
        ),
        RunCategory::Analyze => ("Analyzed", "Analyzing", "image", "images"),
        RunCategory::Run => ("Ran", "Running", "command", "commands"),
        RunCategory::Delegate => ("Delegated", "Delegating", "task", "tasks"),
        RunCategory::Other => ("Used", "Using", "tool", "tools"),
    }
}

fn tool_category(name: &str) -> RunCategory {
    match name {
        "edit_file" | "write_file" | "patch" => RunCategory::Edit,
        "read_file" | "list_files" | "search_files" => RunCategory::Explore,
        "web_search" | "session_search_recall" | "tool_search" => RunCategory::Search,
        "web_extract" => RunCategory::Read,
        "browser_navigate" => RunCategory::Browse,
        "vision_analyze" => RunCategory::Analyze,
        "terminal" | "execute_code" => RunCategory::Run,
        "delegate_task" => RunCategory::Delegate,
        n if n.starts_with("browser_") => RunCategory::Interact,
        _ => RunCategory::Other,
    }
}

fn compact_chars(raw: &str, max_chars: usize) -> String {
    let single = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut chars = single.chars();
    let head: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{head}…")
    } else {
        head
    }
}

fn prettify_tool_name(name: &str) -> String {
    let cleaned = name.replace(['_', '-'], " ");
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        "tool".to_string()
    } else {
        trimmed.to_string()
    }
}

fn basename_of(path: &str) -> String {
    let norm = path.trim().replace('\\', "/");
    norm.split('/')
        .rev()
        .find(|s| !s.is_empty())
        .unwrap_or(&norm)
        .to_string()
}

fn hostname_of(raw_url: &str) -> String {
    let trimmed = raw_url.trim();
    let without_scheme = trimmed
        .strip_prefix("https://")
        .or_else(|| trimmed.strip_prefix("http://"))
        .unwrap_or(trimmed);
    let host_and_path = without_scheme
        .split(['?', '#'])
        .next()
        .unwrap_or(without_scheme)
        .trim_end_matches('/');
    compact_chars(host_and_path, 48)
}

fn first_str_field<'a>(obj: &'a Value, keys: &[&str]) -> Option<&'a str> {
    for key in keys {
        if let Some(s) = obj.get(*key).and_then(Value::as_str) {
            let trimmed = s.trim();
            if !trimmed.is_empty() {
                return Some(trimmed);
            }
        }
    }
    None
}

fn first_url_in_value(val: &Value) -> Option<String> {
    match val {
        Value::String(s) => {
            let t = s.trim();
            if t.starts_with("http://") || t.starts_with("https://") {
                Some(t.to_string())
            } else {
                None
            }
        }
        Value::Array(arr) => arr.iter().find_map(first_url_in_value),
        Value::Object(map) => ["url", "urls"]
            .iter()
            .filter_map(|k| map.get(*k))
            .find_map(first_url_in_value)
            .or_else(|| map.values().find_map(first_url_in_value)),
        _ => None,
    }
}

fn read_line_label(args: &Value) -> Option<String> {
    let offset = args.get("offset").and_then(Value::as_i64).filter(|n| *n > 0)?;
    let limit = args.get("limit").and_then(Value::as_i64);
    match limit {
        Some(l) if l > 1 => Some(format!("L{offset}-{}", offset + l - 1)),
        _ => Some(format!("L{offset}")),
    }
}

pub fn format_duration(duration_s: Option<f64>) -> Option<String> {
    let secs = duration_s?;
    if !secs.is_finite() || secs < 0.0 {
        return None;
    }
    if secs >= 60.0 {
        let total = secs.round() as u64;
        let m = total / 60;
        let s = total % 60;
        Some(format!("{m}m {s}s"))
    } else {
        Some(format!("{secs:.1}s"))
    }
}

fn verb_for_tool(name: &str, done: bool) -> String {
    let pair = match name {
        "execute_code" => Some(("Scripting", "Ran code")),
        "vision_analyze" => Some(("Analyzing image", "Analyzed image")),
        "terminal" => Some(("Running command", "Ran command")),
        "read_file" => Some(("Reading file", "Read file")),
        "edit_file" | "write_file" => Some(("Editing file", "Edited file")),
        "patch" => Some(("Patching file", "Patched file")),
        "search_files" => Some(("Searching files", "Searched files")),
        "list_files" => Some(("Listing files", "Listed files")),
        "web_search" => Some(("Searching web", "Searched web")),
        "web_extract" => Some(("Reading webpage", "Read webpage")),
        "image_generate" => Some(("Generating image", "Generated image")),
        "browser_navigate" => Some(("Opening page", "Opened page")),
        "browser_click" => Some(("Clicking page element", "Clicked page element")),
        "browser_fill" => Some(("Filling form field", "Filled form field")),
        "browser_type" => Some(("Typing on page", "Typed on page")),
        "browser_snapshot" => Some(("Capturing page snapshot", "Captured page snapshot")),
        "browser_take_screenshot" => Some(("Capturing screenshot", "Captured screenshot")),
        "memory" => Some(("Saving to memory", "Saved to memory")),
        "cronjob" => Some(("Scheduling cron job", "Cron job")),
        "session_search_recall" => {
            Some(("Searching session history", "Searched session history"))
        }
        "delegate_task" => Some(("Delegating task", "Delegated task")),
        "clarify" => Some(("Asking a question", "Asked a question")),
        "todo" => Some(("Updating todos", "Updated todos")),
        "tool_search" => Some(("Searching tools", "Searched tools")),
        "skill_view" => Some(("Loading skill", "Loaded skill")),
        _ => None,
    };
    match pair {
        Some((pending, past)) => {
            if done {
                past.to_string()
            } else {
                pending.to_string()
            }
        }
        None => {
            let pretty = prettify_tool_name(name);
            if done {
                format!("Used {pretty}")
            } else {
                format!("Using {pretty}")
            }
        }
    }
}

fn extract_target(tool: &ToolCallItem) -> Option<String> {
    if !tool.done
        && let Some(prog) = tool.progress.as_deref().map(str::trim).filter(|s| !s.is_empty())
    {
        return Some(compact_chars(prog, 56));
    }

    let parsed_preview: Option<Value> = if tool.args_json.is_none() {
        tool.args_preview
            .as_deref()
            .and_then(|s| serde_json::from_str::<Value>(s).ok())
    } else {
        None
    };
    let args = tool.args_json.as_ref().or(parsed_preview.as_ref());

    match tool.name.as_str() {
        "terminal" => args
            .and_then(|a| first_str_field(a, &["command", "cmd"]))
            .or(tool.context.as_deref())
            .and_then(|s| s.lines().find(|l| !l.trim().is_empty()))
            .map(|s| compact_chars(s, 56)),
        "execute_code" => tool
            .context
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .map(|s| compact_chars(s, 56))
            .or_else(|| {
                args.and_then(|a| first_str_field(a, &["code", "script"]))
                    .and_then(|s| {
                        s.lines()
                            .map(str::trim)
                            .find(|l| !l.is_empty() && !l.starts_with('#') && !l.starts_with("//"))
                            .or_else(|| s.lines().map(str::trim).find(|l| !l.is_empty()))
                    })
                    .map(|s| compact_chars(s, 56))
            }),
        "vision_analyze" => args
            .and_then(|a| {
                first_str_field(a, &["image_path", "path", "file", "image_url", "url"])
                    .map(basename_of)
                    .or_else(|| {
                        first_str_field(a, &["question", "prompt"])
                            .map(|q| format!("“{}”", compact_chars(q, 48)))
                    })
            })
            .or_else(|| {
                tool.context
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .map(|s| compact_chars(s, 48))
            }),
        "read_file" => args
            .and_then(|a| {
                let p = first_str_field(a, &["path", "file", "filepath"])?;
                let base = basename_of(p);
                match read_line_label(a) {
                    Some(l) => Some(format!("{base} {l}")),
                    None => Some(base),
                }
            })
            .or_else(|| {
                tool.context
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .map(|s| compact_chars(s, 56))
            }),
        "edit_file" | "write_file" | "patch" | "list_files" => args
            .and_then(|a| first_str_field(a, &["path", "file", "filepath", "dir"]))
            .map(basename_of)
            .or_else(|| {
                tool.context
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .map(|s| compact_chars(s, 56))
            }),
        "web_search" | "search_files" | "session_search_recall" | "tool_search" => args
            .and_then(|a| first_str_field(a, &["query", "pattern", "search_term"]))
            .map(|q| format!("“{}”", compact_chars(q, 48)))
            .or_else(|| {
                tool.context
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .map(|s| compact_chars(s, 48))
            }),
        "web_extract" | "browser_navigate" => args
            .and_then(first_url_in_value)
            .map(|u| hostname_of(&u))
            .or_else(|| {
                tool.context
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .map(hostname_of)
            }),
        "image_generate" => args
            .and_then(|a| first_str_field(a, &["prompt", "description"]))
            .map(|q| format!("“{}”", compact_chars(q, 48)))
            .or_else(|| {
                tool.context
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .map(|s| compact_chars(s, 48))
            }),
        "delegate_task" => args
            .and_then(|a| {
                first_str_field(a, &["goal", "task", "prompt"]).or_else(|| {
                    a.get("tasks")
                        .and_then(Value::as_array)
                        .and_then(|arr| arr.first())
                        .and_then(|t| first_str_field(t, &["goal", "task", "prompt"]))
                })
            })
            .or(tool.context.as_deref())
            .filter(|s| !s.trim().is_empty())
            .map(|s| compact_chars(s, 56)),
        _ => tool
            .context
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .map(|s| compact_chars(s, 56))
            .or_else(|| {
                args.and_then(|a| first_str_field(a, &["path", "query", "command", "name", "url"]))
                    .map(|s| compact_chars(s, 48))
            }),
    }
}

fn format_args(tool: &ToolCallItem) -> Option<String> {
    if let Some(ref val) = tool.args_json {
        if tool.name == "execute_code"
            && let Some(code) = first_str_field(val, &["code", "script"])
        {
            return Some(code.to_string());
        }
        if tool.name == "terminal"
            && let Some(cmd) = first_str_field(val, &["command", "cmd"])
        {
            return Some(format!("$ {cmd}"));
        }
        if let Ok(pretty) = serde_json::to_string_pretty(val) {
            return Some(pretty);
        }
    }
    tool.args_preview
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
}

fn extract_device_badge(tool: &ToolCallItem) -> Option<String> {
    let dev = tool
        .args_json
        .as_ref()
        .and_then(|v| v.get("device"))
        .and_then(Value::as_str)
        .or_else(|| {
            tool.args_preview.as_deref().and_then(|raw| {
                let parsed: Value = serde_json::from_str(raw).ok()?;
                let d = parsed.get("device").and_then(Value::as_str)?;
                if matches!(d, "user" | "client") {
                    Some("user")
                } else {
                    None
                }
            })
        });
    match dev.map(str::trim).map(str::to_ascii_lowercase).as_deref() {
        Some("user" | "client") => Some("Your computer".to_string()),
        _ => None,
    }
}

/// Convert a `ToolCallItem` into Hermes Desktop-style display fields.
pub fn describe_tool(tool: &ToolCallItem) -> ToolDisplayInfo {
    let verb = verb_for_tool(&tool.name, tool.done);
    let target = extract_target(tool);
    let device_badge = extract_device_badge(tool);
    let duration_label = if tool.done {
        format_duration(tool.duration_s)
    } else {
        None
    };
    let formatted_args = format_args(tool);
    let result = tool
        .result_text
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let has_image = tool
        .image_path
        .as_deref()
        .is_some_and(|s| !s.trim().is_empty());
    let has_details = formatted_args.is_some() || result.is_some() || has_image;
    let copy_text = result
        .map(ToString::to_string)
        .or_else(|| formatted_args.clone());

    ToolDisplayInfo {
        verb,
        target,
        device_badge,
        duration_label,
        formatted_args,
        copy_text,
        has_details,
    }
}

fn lower_first(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(c) => format!("{}{}", c.to_lowercase(), chars.as_str()),
        None => String::new(),
    }
}

/// Collapse a multi-tool run into a single quiet summary line mirroring Hermes Desktop `run-summary.ts`.
pub fn summarize_tool_run(tools: &[ToolCallItem]) -> ToolRunSummary {
    let live = tools.iter().any(|t| !t.done);
    let has_error = tools.iter().any(|t| t.error);
    let total_secs: f64 = tools.iter().filter_map(|t| t.duration_s).sum();
    let duration_label = if total_secs > 0.0 && !live {
        format_duration(Some(total_secs))
    } else {
        None
    };

    let active_cat = tools
        .iter()
        .rev()
        .find(|t| !t.done)
        .map(|t| tool_category(&t.name));

    let mut clauses = Vec::new();
    for &cat in CATEGORY_ORDER {
        let bucket: Vec<&ToolCallItem> = tools
            .iter()
            .filter(|t| tool_category(&t.name) == cat)
            .collect();
        if bucket.is_empty() {
            continue;
        }
        let cat_live = active_cat == Some(cat);
        let (past, present, singular, plural) = category_copy(cat);
        let verb = if cat_live { present } else { past };
        let count = bucket.len();
        let clause = if count == 1 && (cat_live || cat != RunCategory::Run) && cat != RunCategory::Interact
        {
            if let Some(target) = extract_target(bucket[0]) {
                format!("{verb} {target}")
            } else {
                format!("{verb} 1 {singular}")
            }
        } else {
            format!("{verb} {count} {}", if count == 1 { singular } else { plural })
        };
        clauses.push(clause);
    }

    let label = if clauses.is_empty() {
        if live {
            "Working…".to_string()
        } else {
            "Used tools".to_string()
        }
    } else {
        clauses
            .into_iter()
            .enumerate()
            .map(|(i, c)| if i == 0 { c } else { lower_first(&c) })
            .collect::<Vec<_>>()
            .join(", ")
    };

    ToolRunSummary {
        label,
        step_count: tools.len(),
        duration_label,
        live,
        has_error,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn make_tool(name: &str, args: Option<Value>, done: bool, dur: Option<f64>) -> ToolCallItem {
        ToolCallItem {
            tool_id: format!("id-{name}"),
            name: name.into(),
            context: None,
            args_preview: args.as_ref().and_then(|v| serde_json::to_string(v).ok()),
            args_json: args,
            progress: None,
            result_text: Some("ok".into()),
            duration_s: dur,
            image_path: None,
            done,
            error: false,
            expanded: false,
            created_at: None,
            risk_warning: None,
        }
    }

    #[test]
    fn describe_tool_maps_verbs_and_targets_for_hermes_parity() {
        let exec_run = make_tool(
            "execute_code",
            Some(json!({ "code": "# comment\nprint('hi')\nprint('bye')" })),
            false,
            None,
        );
        let d = describe_tool(&exec_run);
        assert_eq!(d.verb, "Scripting");
        assert_eq!(d.target.as_deref(), Some("print('hi')"));
        assert_eq!(d.duration_label, None);
        assert_eq!(
            d.formatted_args.as_deref(),
            Some("# comment\nprint('hi')\nprint('bye')")
        );

        let exec_done = make_tool("execute_code", Some(json!({ "code": "x = 1" })), true, Some(4.7));
        assert_eq!(describe_tool(&exec_done).verb, "Ran code");
        assert_eq!(describe_tool(&exec_done).duration_label.as_deref(), Some("4.7s"));

        let vision = make_tool(
            "vision_analyze",
            Some(json!({ "image_path": "C:\\shots\\banner.png" })),
            true,
            Some(2.1),
        );
        let vd = describe_tool(&vision);
        assert_eq!(vd.verb, "Analyzed image");
        assert_eq!(vd.target.as_deref(), Some("banner.png"));

        let read = make_tool(
            "read_file",
            Some(json!({ "path": "crates/hermes-ui/src/state.rs", "offset": 10, "limit": 20 })),
            true,
            Some(0.2),
        );
        let rd = describe_tool(&read);
        assert_eq!(rd.verb, "Read file");
        assert_eq!(rd.target.as_deref(), Some("state.rs L10-29"));

        let search = make_tool("web_search", Some(json!({ "query": "gpui animations" })), true, None);
        assert_eq!(describe_tool(&search).verb, "Searched web");
        assert_eq!(describe_tool(&search).target.as_deref(), Some("“gpui animations”"));

        let extract = make_tool(
            "web_extract",
            Some(json!({ "urls": ["https://example.com/docs/intro?ref=1"] })),
            true,
            None,
        );
        assert_eq!(describe_tool(&extract).verb, "Read webpage");
        assert_eq!(describe_tool(&extract).target.as_deref(), Some("example.com/docs/intro"));

        let unknown = make_tool("custom_mcp_fetch", None, true, None);
        assert_eq!(describe_tool(&unknown).verb, "Used custom mcp fetch");
    }

    #[test]
    fn summarize_tool_run_groups_categories_and_tracks_live_state() {
        let tools = vec![
            make_tool("read_file", Some(json!({ "path": "a.rs" })), true, Some(0.5)),
            make_tool("search_files", Some(json!({ "query": "foo" })), true, Some(0.8)),
            make_tool("vision_analyze", Some(json!({ "image_path": "/tmp/ui.png" })), true, Some(1.7)),
            make_tool("execute_code", Some(json!({ "code": "print(1)" })), true, Some(2.0)),
            make_tool("terminal", Some(json!({ "command": "cargo test" })), true, Some(1.4)),
        ];
        let s = summarize_tool_run(&tools);
        assert_eq!(s.label, "Explored 2 files, analyzed ui.png, ran 2 commands");
        assert_eq!(s.step_count, 5);
        assert_eq!(s.duration_label.as_deref(), Some("6.4s"));
        assert!(!s.live);
        assert!(!s.has_error);

        let mut live_tools = tools;
        live_tools.push(make_tool("execute_code", Some(json!({ "code": "run()" })), false, None));
        let sl = summarize_tool_run(&live_tools);
        assert!(sl.live);
        assert_eq!(sl.duration_label, None);
        assert!(sl.label.contains("running 3 commands"));
    }

    #[test]
    fn format_duration_scales_minutes() {
        assert_eq!(format_duration(Some(0.42)), Some("0.4s".into()));
        assert_eq!(format_duration(Some(72.0)), Some("1m 12s".into()));
        assert_eq!(format_duration(None), None);
    }

    #[test]
    fn describe_tool_marks_image_only_row_as_expandable() {
        let mut t = make_tool("browser_screenshot", None, true, Some(0.3));
        t.result_text = None;
        t.image_path = Some("C:/tmp/shot.png".into());
        let info = describe_tool(&t);
        assert!(info.has_details);
    }

    #[test]
    fn describe_tool_detects_user_device_badge() {
        let t = make_tool(
            "terminal",
            Some(json!({ "command": "hostname", "device": "user" })),
            true,
            Some(0.2),
        );
        assert_eq!(
            describe_tool(&t).device_badge.as_deref(),
            Some("Your computer")
        );

        let agent = make_tool(
            "terminal",
            Some(json!({ "command": "hostname", "device": "agent" })),
            true,
            Some(0.2),
        );
        assert_eq!(describe_tool(&agent).device_badge, None);
    }
}
