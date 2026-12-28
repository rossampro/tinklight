use gpui::{Context, FontWeight, SharedString, Window, div, prelude::*, px};
use hermes_theme::{FONT_MONO, TYPE_BODY, TYPE_META, to_hsla};
use serde_json::Value;

use crate::app_view::HermesAppView;
use crate::bridge::AppCommand;
use crate::state::CapabilitiesTab;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct McpServerRow {
    pub name: String,
    pub transport: String,
    pub target: String,
    pub enabled: bool,
    pub connected: bool,
}

pub(crate) fn parse_mcp_servers(data: &Value) -> Vec<McpServerRow> {
    let arr = data
        .as_array()
        .or_else(|| data.get("servers").and_then(Value::as_array));
    let Some(items) = arr else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|item| {
            let obj = item.as_object()?;
            let name = obj.get("name").and_then(Value::as_str)?.trim().to_string();
            if name.is_empty() {
                return None;
            }
            let url = obj.get("url").and_then(Value::as_str).unwrap_or("");
            let cmd = obj.get("command").and_then(Value::as_str).unwrap_or("");
            let transport = obj
                .get("transport")
                .and_then(Value::as_str)
                .map(ToString::to_string)
                .unwrap_or_else(|| {
                    if !url.is_empty() {
                        "http".to_string()
                    } else {
                        "stdio".to_string()
                    }
                });
            let target = if !url.is_empty() {
                url.to_string()
            } else {
                cmd.to_string()
            };
            let enabled = obj.get("enabled").and_then(Value::as_bool).unwrap_or(true);
            let connected = obj
                .get("connected")
                .and_then(Value::as_bool)
                .unwrap_or(false)
                || obj.get("status").and_then(Value::as_str) == Some("connected");
            Some(McpServerRow {
                name,
                transport,
                target,
                enabled,
                connected,
            })
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ToolsetRow {
    pub name: String,
    pub label: String,
    pub description: String,
    pub enabled: bool,
    pub configured: bool,
    pub tool_count: usize,
    pub is_plugin: bool,
    pub version: Option<String>,
}

/// Split `/api/tools/toolsets` response into built-in toolsets vs plugin-provided ones.
pub(crate) fn partition_toolsets_and_plugins(data: &Value) -> (Vec<ToolsetRow>, Vec<ToolsetRow>) {
    let arr = data
        .as_array()
        .or_else(|| data.get("toolsets").and_then(Value::as_array));
    let Some(items) = arr else {
        return (Vec::new(), Vec::new());
    };
    let mut toolsets = Vec::new();
    let mut plugins = Vec::new();
    for item in items {
        let Some(obj) = item.as_object() else {
            continue;
        };
        let Some(name) = obj.get("name").and_then(Value::as_str).map(str::trim) else {
            continue;
        };
        if name.is_empty() {
            continue;
        }
        let label = obj
            .get("label")
            .or_else(|| obj.get("display_name"))
            .and_then(Value::as_str)
            .unwrap_or(name)
            .to_string();
        let description = obj
            .get("description")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let enabled = obj.get("enabled").and_then(Value::as_bool).unwrap_or(false);
        let configured = obj
            .get("configured")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let tool_count = obj
            .get("tools")
            .and_then(Value::as_array)
            .map(Vec::len)
            .or_else(|| obj.get("tool_count").and_then(Value::as_u64).map(|n| n as usize))
            .unwrap_or(0);
        let is_plugin = obj.get("source").and_then(Value::as_str) == Some("plugin")
            || obj.get("is_plugin").and_then(Value::as_bool) == Some(true)
            || obj.get("plugin").is_some_and(|v| !v.is_null());
        let version = obj
            .get("version")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let row = ToolsetRow {
            name: name.to_string(),
            label,
            description,
            enabled,
            configured,
            tool_count,
            is_plugin,
            version,
        };
        if is_plugin {
            plugins.push(row);
        } else {
            toolsets.push(row);
        }
    }
    (toolsets, plugins)
}

pub fn render_capabilities_tab_bar(
    view: &HermesAppView,
    cx: &mut Context<HermesAppView>,
) -> gpui::Div {
    let p = &view.state.palette;
    let hover = to_hsla(p.surface_hover);
    let profile = view.state.active_profile.clone();

    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .pb(px(6.0))
        .border_b_1()
        .border_color(to_hsla(p.stroke_divider))
        .children(
            [
                (CapabilitiesTab::Skills, "Skills"),
                (CapabilitiesTab::Hub, "Skills Hub"),
                (CapabilitiesTab::Mcp, "MCP"),
                (CapabilitiesTab::Toolsets, "Toolsets"),
                (CapabilitiesTab::Plugins, "Plugins"),
            ]
            .into_iter()
            .map(|(tab, label)| {
                let active = view.state.capabilities_tab == tab;
                let prof = profile.clone();
                div()
                    .id(SharedString::from(format!("cap-tab-{label}")))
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
                        this.state.capabilities_tab = tab;
                        match tab {
                            CapabilitiesTab::Skills => {
                                let _ = this.cmd_tx.send(AppCommand::FetchSkills {
                                    profile: prof.clone(),
                                });
                            }
                            CapabilitiesTab::Hub => {
                                let _ = this.cmd_tx.send(AppCommand::FetchSkillsHub {
                                    profile: prof.clone(),
                                });
                            }
                            CapabilitiesTab::Mcp => {
                                let _ = this.cmd_tx.send(AppCommand::FetchMcpServers {
                                    profile: prof.clone(),
                                });
                            }
                            CapabilitiesTab::Toolsets | CapabilitiesTab::Plugins => {
                                let _ = this.cmd_tx.send(AppCommand::FetchToolsets {
                                    profile: prof.clone(),
                                });
                            }
                        }
                        cx.notify();
                    }))
                    .child(label)
            }),
        )
}

pub fn render_mcp_tab(
    view: &HermesAppView,
    window: &mut Window,
    cx: &mut Context<HermesAppView>,
) -> gpui::Div {
    let p = &view.state.palette;
    let hover = to_hsla(p.surface_hover);
    let profile = view.state.active_profile.clone();
    let servers = view
        .state
        .mcp_data
        .as_ref()
        .map(parse_mcp_servers)
        .unwrap_or_default();

    let name_foc = view.mcp_name_input.read(cx).focus_handle.is_focused(window);
    let name_fh = view.mcp_name_input.read(cx).focus_handle.clone();
    let tgt_foc = view.mcp_target_input.read(cx).focus_handle.is_focused(window);
    let tgt_fh = view.mcp_target_input.read(cx).focus_handle.clone();
    let args_foc = view.mcp_args_input.read(cx).focus_handle.is_focused(window);
    let args_fh = view.mcp_args_input.read(cx).focus_handle.clone();

    let prof_add = profile.clone();
    let prof_refresh = profile.clone();

    let mut root = div().flex().flex_col().gap(px(14.0));

    if let Some(notice) = &view.state.mcp_notice {
        let is_err = notice.to_ascii_lowercase().contains("error")
            || notice.to_ascii_lowercase().contains("fail");
        root = root.child(
            div()
                .px(px(12.0))
                .py(px(8.0))
                .rounded(px(6.0))
                .bg(to_hsla(if is_err {
                    p.danger_tint
                } else {
                    p.surface_brand_selected
                }))
                .text_size(hermes_theme::ui_px(TYPE_META))
                .text_color(to_hsla(if is_err {
                    p.text_danger
                } else {
                    p.text_primary
                }))
                .child(notice.clone()),
        );
    }

    // Add MCP Server form
    root = root.child(
        div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .p(px(12.0))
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
                            .child("Add MCP Server"),
                    )
                    .child(
                        div()
                            .id("mcp-refresh")
                            .cursor_pointer()
                            .px(px(10.0))
                            .py(px(4.0))
                            .rounded(px(5.0))
                            .bg(to_hsla(p.surface_keycap))
                            .text_size(hermes_theme::ui_px(11.0))
                            .hover(move |s| s.bg(hover))
                            .on_click(cx.listener(move |this, _, _win, _cx| {
                                let _ = this.cmd_tx.send(AppCommand::FetchMcpServers {
                                    profile: prof_refresh.clone(),
                                });
                            }))
                            .child("Refresh"),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap(px(8.0))
                    .child(
                        div()
                            .id("mcp-add-name")
                            .cursor_text()
                            .w(px(160.0))
                            .px(px(8.0))
                            .py(px(5.0))
                            .rounded(px(5.0))
                            .bg(to_hsla(p.surface_keycap))
                            .border_1()
                            .border_color(to_hsla(if name_foc {
                                p.stroke_brand
                            } else {
                                p.stroke_field
                            }))
                            .track_focus(&name_fh)
                            .on_click(cx.listener(|this, _, win, cx| {
                                let h = this.mcp_name_input.read(cx).focus_handle.clone();
                                win.focus(&h, cx);
                            }))
                            .on_key_down(cx.listener(|this, ev, win, cx| {
                                this.mcp_name_input
                                    .update(cx, |i, cx| i.handle_key_down(ev, win, cx));
                            }))
                            .child(crate::primitives::TextInput::interactive_box(&view.mcp_name_input, p, name_foc, cx)),
                    )
                    .child(
                        div()
                            .id("mcp-add-target")
                            .cursor_text()
                            .flex_1()
                            .px(px(8.0))
                            .py(px(5.0))
                            .rounded(px(5.0))
                            .bg(to_hsla(p.surface_keycap))
                            .border_1()
                            .border_color(to_hsla(if tgt_foc {
                                p.stroke_brand
                            } else {
                                p.stroke_field
                            }))
                            .track_focus(&tgt_fh)
                            .on_click(cx.listener(|this, _, win, cx| {
                                let h = this.mcp_target_input.read(cx).focus_handle.clone();
                                win.focus(&h, cx);
                            }))
                            .on_key_down(cx.listener(|this, ev, win, cx| {
                                this.mcp_target_input
                                    .update(cx, |i, cx| i.handle_key_down(ev, win, cx));
                            }))
                            .child(crate::primitives::TextInput::interactive_box(&view.mcp_target_input, p, tgt_foc, cx)),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap(px(8.0))
                    .child(
                        div()
                            .id("mcp-add-args")
                            .cursor_text()
                            .flex_1()
                            .px(px(8.0))
                            .py(px(5.0))
                            .rounded(px(5.0))
                            .bg(to_hsla(p.surface_keycap))
                            .border_1()
                            .border_color(to_hsla(if args_foc {
                                p.stroke_brand
                            } else {
                                p.stroke_field
                            }))
                            .track_focus(&args_fh)
                            .on_click(cx.listener(|this, _, win, cx| {
                                let h = this.mcp_args_input.read(cx).focus_handle.clone();
                                win.focus(&h, cx);
                            }))
                            .on_key_down(cx.listener(|this, ev, win, cx| {
                                this.mcp_args_input
                                    .update(cx, |i, cx| i.handle_key_down(ev, win, cx));
                            }))
                            .child(crate::primitives::TextInput::interactive_box(&view.mcp_args_input, p, args_foc, cx)),
                    )
                    .child(
                        div()
                            .id("mcp-add-btn")
                            .cursor_pointer()
                            .px(px(12.0))
                            .py(px(5.0))
                            .rounded(px(5.0))
                            .bg(to_hsla(p.surface_brand))
                            .text_size(hermes_theme::ui_px(TYPE_META))
                            .text_color(to_hsla(p.text_on_brand))
                            .on_click(cx.listener(move |this, _, _win, cx| {
                                let name = this.mcp_name_input.read(cx).text.trim().to_string();
                                let target = this.mcp_target_input.read(cx).text.trim().to_string();
                                let args = this.mcp_args_input.read(cx).text.trim().to_string();
                                if name.is_empty() || target.is_empty() {
                                    return;
                                }
                                this.mcp_name_input.update(cx, |i, cx| i.clear(cx));
                                this.mcp_target_input.update(cx, |i, cx| i.clear(cx));
                                this.mcp_args_input.update(cx, |i, cx| i.clear(cx));
                                let _ = this.cmd_tx.send(AppCommand::AddMcpServer {
                                    profile: prof_add.clone(),
                                    name,
                                    command_or_url: target,
                                    args,
                                });
                                cx.notify();
                            }))
                            .child("+ Add"),
                    ),
            ),
    );

    if servers.is_empty() {
        return root.child(
            div()
                .p(px(14.0))
                .rounded(px(8.0))
                .bg(to_hsla(p.surface_machine))
                .text_size(hermes_theme::ui_px(TYPE_META))
                .text_color(to_hsla(p.text_tertiary))
                .child(if view.state.mcp_data.is_none() {
                    "Loading MCP servers…".to_string()
                } else {
                    "No MCP servers configured on this profile.".to_string()
                }),
        );
    }

    let mut list = div().flex().flex_col().gap(px(8.0));
    for (i, srv) in servers.iter().enumerate() {
        let name_tog = srv.name.clone();
        let name_test = srv.name.clone();
        let name_del = srv.name.clone();
        let prof_tog = profile.clone();
        let prof_test = profile.clone();
        let prof_del = profile.clone();
        let enabled = srv.enabled;
        let probe = view.state.mcp_test_results.get(&srv.name);

        let mut card = div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .p(px(12.0))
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
                    .gap(px(8.0))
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
                                    .child(
                                        div()
                                            .truncate()
                                            .text_size(hermes_theme::ui_px(TYPE_BODY))
                                            .font_weight(FontWeight::MEDIUM)
                                            .child(srv.name.clone()),
                                    )
                                    .child(
                                        div()
                                            .px(px(6.0))
                                            .py(px(1.0))
                                            .rounded(px(99.0))
                                            .bg(to_hsla(p.badge_neutral_fill))
                                            .font_family(FONT_MONO)
                                            .text_size(hermes_theme::ui_px(10.0))
                                            .text_color(to_hsla(p.badge_neutral_ink))
                                            .child(srv.transport.clone()),
                                    )
                                    .child(
                                        div()
                                            .px(px(6.0))
                                            .py(px(1.0))
                                            .rounded(px(99.0))
                                            .bg(to_hsla(if enabled {
                                                p.badge_green_fill
                                            } else {
                                                p.badge_neutral_fill
                                            }))
                                            .text_size(hermes_theme::ui_px(10.0))
                                            .text_color(to_hsla(if enabled {
                                                p.badge_green_ink
                                            } else {
                                                p.badge_neutral_ink
                                            }))
                                            .child(if srv.connected {
                                                "Connected"
                                            } else if enabled {
                                                "Enabled"
                                            } else {
                                                "Disabled"
                                            }),
                                    ),
                            )
                            .when(!srv.target.is_empty(), |d| {
                                d.child(
                                    div()
                                        .truncate()
                                        .font_family(FONT_MONO)
                                        .text_size(hermes_theme::ui_px(10.0))
                                        .text_color(to_hsla(p.text_tertiary))
                                        .child(srv.target.clone()),
                                )
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .flex_shrink_0()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .id(SharedString::from(format!("mcp-test-{i}")))
                                    .cursor_pointer()
                                    .px(px(8.0))
                                    .py(px(4.0))
                                    .rounded(px(5.0))
                                    .bg(to_hsla(p.surface_keycap))
                                    .text_size(hermes_theme::ui_px(11.0))
                                    .hover(move |s| s.bg(hover))
                                    .on_click(cx.listener(move |this, _, _win, _cx| {
                                        let _ = this.cmd_tx.send(AppCommand::TestMcpServer {
                                            profile: prof_test.clone(),
                                            name: name_test.clone(),
                                            refresh: true,
                                        });
                                    }))
                                    .child("Test"),
                            )
                            .child({
                                let prof_oa = profile.clone();
                                let name_oa = srv.name.clone();
                                div()
                                    .id(SharedString::from(format!("mcp-oauth-{i}")))
                                    .cursor_pointer()
                                    .px(px(8.0))
                                    .py(px(4.0))
                                    .rounded(px(5.0))
                                    .bg(to_hsla(p.surface_keycap))
                                    .text_size(hermes_theme::ui_px(11.0))
                                    .text_color(to_hsla(p.text_brand))
                                    .hover(move |s| s.bg(hover))
                                    .on_click(cx.listener(move |this, _, _win, _cx| {
                                        let _ = this.cmd_tx.send(AppCommand::StartMcpOAuth {
                                            profile: prof_oa.clone(),
                                            server_name: name_oa.clone(),
                                        });
                                    }))
                                    .child("OAuth")
                            })
                            .child(
                                div()
                                    .id(SharedString::from(format!("mcp-tog-{i}")))
                                    .cursor_pointer()
                                    .px(px(8.0))
                                    .py(px(4.0))
                                    .rounded(px(5.0))
                                    .bg(to_hsla(if enabled {
                                        p.surface_brand_selected
                                    } else {
                                        p.surface_keycap
                                    }))
                                    .text_size(hermes_theme::ui_px(11.0))
                                    .text_color(to_hsla(if enabled {
                                        p.text_brand
                                    } else {
                                        p.text_secondary
                                    }))
                                    .hover(move |s| s.bg(hover))
                                    .on_click(cx.listener(move |this, _, _win, _cx| {
                                        let _ = this.cmd_tx.send(AppCommand::ToggleMcpServer {
                                            profile: prof_tog.clone(),
                                            name: name_tog.clone(),
                                            enabled: !enabled,
                                        });
                                    }))
                                    .child(if enabled { "Disable" } else { "Enable" }),
                            )
                            .child(
                                div()
                                    .id(SharedString::from(format!("mcp-del-{i}")))
                                    .cursor_pointer()
                                    .px(px(8.0))
                                    .py(px(4.0))
                                    .rounded(px(5.0))
                                    .bg(to_hsla(p.danger_tint))
                                    .text_size(hermes_theme::ui_px(11.0))
                                    .text_color(to_hsla(p.text_danger))
                                    .on_click(cx.listener(move |this, _, _win, _cx| {
                                        let _ = this.cmd_tx.send(AppCommand::DeleteMcpServer {
                                            profile: prof_del.clone(),
                                            name: name_del.clone(),
                                        });
                                    }))
                                    .child("Delete"),
                            ),
                    ),
            );

        if let Some(res) = probe {
            let ok = res.get("ok").and_then(Value::as_bool).unwrap_or(false);
            let err = res.get("error").and_then(Value::as_str);
            let tools: Vec<String> = res
                .get("tools")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(|t| t.get("name").and_then(Value::as_str))
                        .take(12)
                        .map(ToString::to_string)
                        .collect()
                })
                .unwrap_or_default();
            let text = if ok {
                if tools.is_empty() {
                    "Probe OK — 0 tools reported.".to_string()
                } else {
                    format!("Probe OK — tools: {}", tools.join(", "))
                }
            } else {
                format!("Probe failed: {}", err.unwrap_or("unknown error"))
            };
            card = card.child(
                div()
                    .px(px(8.0))
                    .py(px(5.0))
                    .rounded(px(5.0))
                    .bg(to_hsla(p.canvas))
                    .font_family(FONT_MONO)
                    .text_size(hermes_theme::ui_px(10.0))
                    .text_color(to_hsla(if ok {
                        p.status_online
                    } else {
                        p.text_danger
                    }))
                    .child(text),
            );
        }
        list = list.child(card);
    }

    root.child(list)
}

pub fn render_toolsets_or_plugins_tab(
    view: &HermesAppView,
    plugins_only: bool,
    cx: &mut Context<HermesAppView>,
) -> gpui::Div {
    let p = &view.state.palette;
    let hover = to_hsla(p.surface_hover);
    let profile = view.state.active_profile.clone();
    let prof_refresh = profile.clone();
    let (toolsets, plugins) = view
        .state
        .toolsets_data
        .as_ref()
        .map(partition_toolsets_and_plugins)
        .unwrap_or_default();
    let rows = if plugins_only { plugins } else { toolsets };
    let heading = if plugins_only { "Plugins" } else { "Toolsets" };

    let mut root = div().flex().flex_col().gap(px(12.0));
    if let Some(notice) = &view.state.toolsets_notice {
        let is_err = notice.to_ascii_lowercase().contains("error")
            || notice.to_ascii_lowercase().contains("fail");
        root = root.child(
            div()
                .px(px(12.0))
                .py(px(8.0))
                .rounded(px(6.0))
                .bg(to_hsla(if is_err {
                    p.danger_tint
                } else {
                    p.surface_brand_selected
                }))
                .text_size(hermes_theme::ui_px(TYPE_META))
                .text_color(to_hsla(if is_err {
                    p.text_danger
                } else {
                    p.text_primary
                }))
                .child(notice.clone()),
        );
    }

    root = root.child(
        div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .child(
                div()
                    .text_size(hermes_theme::ui_px(TYPE_BODY))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(format!("{heading} ({})", rows.len())),
            )
            .child(
                div()
                    .id(SharedString::from(format!("ts-refresh-{heading}")))
                    .cursor_pointer()
                    .px(px(10.0))
                    .py(px(4.0))
                    .rounded(px(5.0))
                    .bg(to_hsla(p.surface_keycap))
                    .text_size(hermes_theme::ui_px(11.0))
                    .hover(move |s| s.bg(hover))
                    .on_click(cx.listener(move |this, _, _win, _cx| {
                        let _ = this.cmd_tx.send(AppCommand::FetchToolsets {
                            profile: prof_refresh.clone(),
                        });
                    }))
                    .child("Refresh"),
            ),
    );

    if rows.is_empty() {
        return root.child(
            div()
                .p(px(14.0))
                .rounded(px(8.0))
                .bg(to_hsla(p.surface_machine))
                .text_size(hermes_theme::ui_px(TYPE_META))
                .text_color(to_hsla(p.text_tertiary))
                .child(if view.state.toolsets_data.is_none() {
                    format!("Loading {heading}…")
                } else if plugins_only {
                    "No plugin toolsets registered on this profile.".to_string()
                } else {
                    "No toolsets reported.".to_string()
                }),
        );
    }

    let mut list = div().flex().flex_col().gap(px(8.0));
    for (i, row) in rows.iter().enumerate() {
        let enabled = row.enabled;
        let name_tog = row.name.clone();
        let prof_tog = profile.clone();
        list = list.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(10.0))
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
                        .gap(px(3.0))
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(6.0))
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(hermes_theme::ui_px(TYPE_BODY))
                                        .font_weight(FontWeight::MEDIUM)
                                        .child(row.label.clone()),
                                )
                                .when_some(row.version.clone(), |d, ver| {
                                    d.child(
                                        div()
                                            .font_family(FONT_MONO)
                                            .text_size(hermes_theme::ui_px(10.0))
                                            .text_color(to_hsla(p.text_tertiary))
                                            .child(format!("v{ver}")),
                                    )
                                })
                                .child(
                                    div()
                                        .px(px(6.0))
                                        .py(px(1.0))
                                        .rounded(px(99.0))
                                        .bg(to_hsla(p.badge_neutral_fill))
                                        .font_family(FONT_MONO)
                                        .text_size(hermes_theme::ui_px(10.0))
                                        .text_color(to_hsla(p.badge_neutral_ink))
                                        .child(format!("{} tools", row.tool_count)),
                                )
                                .when(!row.configured, |d| {
                                    d.child(
                                        div()
                                            .px(px(6.0))
                                            .py(px(1.0))
                                            .rounded(px(99.0))
                                            .bg(to_hsla(p.badge_amber_fill))
                                            .text_size(hermes_theme::ui_px(10.0))
                                            .text_color(to_hsla(p.badge_amber_ink))
                                            .child("Needs setup"),
                                    )
                                }),
                        )
                        .when(!row.description.is_empty(), |d| {
                            d.child(
                                div()
                                    .truncate()
                                    .text_size(hermes_theme::ui_px(11.0))
                                    .text_color(to_hsla(p.text_tertiary))
                                    .child(row.description.clone()),
                            )
                        }),
                )
                .child(
                    div()
                        .id(SharedString::from(format!("ts-tog-{heading}-{i}")))
                        .cursor_pointer()
                        .flex_shrink_0()
                        .px(px(10.0))
                        .py(px(4.0))
                        .rounded(px(5.0))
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
                        .text_size(hermes_theme::ui_px(11.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(to_hsla(if enabled {
                            p.text_brand
                        } else {
                            p.text_secondary
                        }))
                        .hover(move |s| s.bg(hover))
                        .on_click(cx.listener(move |this, _, _win, _cx| {
                            let _ = this.cmd_tx.send(AppCommand::ToggleToolset {
                                profile: prof_tog.clone(),
                                name: name_tog.clone(),
                                enabled: !enabled,
                            });
                        }))
                        .child(if enabled { "Enabled" } else { "Disabled" }),
                ),
        );
    }
    root.child(list)
}

pub fn render_skills_hub_tab(
    view: &HermesAppView,
    window: &mut Window,
    cx: &mut Context<HermesAppView>,
) -> gpui::Div {
    let p = &view.state.palette;
    let hover = to_hsla(p.surface_hover);
    let profile = view.state.active_profile.clone();
    let q_fh = view.skill_hub_search_input.read(cx).focus_handle.clone();
    let q_foc = q_fh.is_focused(window);
    let prof_search = profile.clone();
    let prof_upd = profile.clone();
    let prof_ref = profile.clone();

    let mut root = div()
        .flex()
        .flex_col()
        .gap(px(12.0))
        .child(render_capabilities_tab_bar(view, cx))
        .when_some(
            view.state
                .skill_hub_notice
                .clone()
                .or_else(|| view.state.mcp_oauth_notice.clone()),
            |d, msg| {
                d.child(
                    div()
                        .text_size(hermes_theme::ui_px(TYPE_META))
                        .text_color(to_hsla(p.text_brand))
                        .child(msg),
                )
            },
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .child(
                    div()
                        .id("hub-search-box")
                        .flex_1()
                        .min_w_0()
                        .px(px(10.0))
                        .py(px(6.0))
                        .rounded(px(6.0))
                        .bg(to_hsla(p.surface_keycap))
                        .border_1()
                        .border_color(to_hsla(if q_foc {
                            p.stroke_brand
                        } else {
                            p.stroke_field
                        }))
                        .track_focus(&q_fh)
                        .on_key_down(cx.listener(|this, ev, win, cx| {
                            this.skill_hub_search_input
                                .update(cx, |i, cx| i.handle_key_down(ev, win, cx));
                        }))
                        .child(crate::primitives::TextInput::interactive_box(
                            &view.skill_hub_search_input,
                            p,
                            q_foc,
                            cx,
                        )),
                )
                .child(
                    div()
                        .id("hub-search-btn")
                        .cursor_pointer()
                        .px(px(12.0))
                        .py(px(6.0))
                        .rounded(px(6.0))
                        .bg(to_hsla(p.surface_brand))
                        .text_size(hermes_theme::ui_px(TYPE_META))
                        .text_color(to_hsla(p.text_on_brand))
                        .on_click(cx.listener(move |this, _, _win, _cx| {
                            let q = this.skill_hub_search_input.read(_cx).text.trim().to_string();
                            let _ = this.cmd_tx.send(AppCommand::SearchSkillsHub {
                                profile: prof_search.clone(),
                                query: q,
                            });
                        }))
                        .child("Search"),
                )
                .child(
                    div()
                        .id("hub-refresh-btn")
                        .cursor_pointer()
                        .px(px(10.0))
                        .py(px(6.0))
                        .rounded(px(6.0))
                        .bg(to_hsla(p.surface_keycap))
                        .text_size(hermes_theme::ui_px(TYPE_META))
                        .hover(move |s| s.bg(hover))
                        .on_click(cx.listener(move |this, _, _win, _cx| {
                            let _ = this.cmd_tx.send(AppCommand::FetchSkillsHub {
                                profile: prof_ref.clone(),
                            });
                        }))
                        .child("Check updates"),
                )
                .when(!view.state.skill_hub_updates.is_empty(), |d| {
                    d.child(
                        div()
                            .id("hub-update-all")
                            .cursor_pointer()
                            .px(px(10.0))
                            .py(px(6.0))
                            .rounded(px(6.0))
                            .bg(to_hsla(p.badge_amber_fill))
                            .text_size(hermes_theme::ui_px(TYPE_META))
                            .text_color(to_hsla(p.badge_amber_ink))
                            .on_click(cx.listener(move |this, _, _win, _cx| {
                                let _ = this.cmd_tx.send(AppCommand::UpdateSkillsHub {
                                    profile: prof_upd.clone(),
                                });
                            }))
                            .child(format!("Update all ({})", view.state.skill_hub_updates.len())),
                    )
                }),
        );

    if let Some((id, verdict)) = &view.state.skill_hub_scan {
        root = root.child(
            div()
                .p(px(10.0))
                .rounded(px(6.0))
                .bg(to_hsla(p.surface_machine))
                .border_1()
                .border_color(to_hsla(p.stroke_hairline))
                .text_size(hermes_theme::ui_px(TYPE_META))
                .child(format!("Security scan ({id}): {verdict}")),
        );
    }
    if let Some((id, content)) = &view.state.skill_hub_preview {
        let preview_txt: String = content.chars().take(1600).collect();
        root = root.child(
            div()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .p(px(12.0))
                .rounded(px(8.0))
                .bg(to_hsla(p.code_bg))
                .border_1()
                .border_color(to_hsla(p.stroke_hairline))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .justify_between()
                        .child(
                            div()
                                .font_family(FONT_MONO)
                                .text_size(hermes_theme::ui_px(TYPE_META))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(id.clone()),
                        )
                        .child(
                            div()
                                .id("hub-prev-close")
                                .cursor_pointer()
                                .text_size(hermes_theme::ui_px(TYPE_META))
                                .text_color(to_hsla(p.text_tertiary))
                                .on_click(cx.listener(|this, _, _win, cx| {
                                    this.state.skill_hub_preview = None;
                                    cx.notify();
                                }))
                                .child("×"),
                        ),
                )
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(hermes_theme::ui_px(11.0))
                        .text_color(to_hsla(p.text_secondary))
                        .child(preview_txt),
                ),
        );
    }

    let items: Vec<&Value> = if !view.state.skill_hub_search_results.is_empty() {
        view.state.skill_hub_search_results.iter().collect()
    } else {
        view.state.skill_hub_official.iter().collect()
    };
    let mut list = div().flex().flex_col().gap(px(6.0));
    if items.is_empty() {
        list = list.child(
            div()
                .p(px(12.0))
                .rounded(px(8.0))
                .bg(to_hsla(p.surface_machine))
                .text_size(hermes_theme::ui_px(TYPE_META))
                .text_color(to_hsla(p.text_tertiary))
                .child("No hub skills loaded yet. Click Check updates or search above."),
        );
    }
    for (i, item) in items.into_iter().take(40).enumerate() {
        let name = item
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("skill")
            .to_string();
        let ident = item
            .get("identifier")
            .and_then(Value::as_str)
            .unwrap_or(&name)
            .to_string();
        let desc = item
            .get("description")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let installed = item
            .get("installed")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let p_prev = profile.clone();
        let i_prev = ident.clone();
        let p_scan = profile.clone();
        let i_scan = ident.clone();
        let p_act = profile.clone();
        let i_act = ident.clone();
        let n_act = name.clone();
        list = list.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(10.0))
                .p(px(10.0))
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
                                .font_weight(FontWeight::MEDIUM)
                                .truncate()
                                .child(name),
                        )
                        .when(!desc.is_empty(), |d| {
                            d.child(
                                div()
                                    .text_size(hermes_theme::ui_px(11.0))
                                    .text_color(to_hsla(p.text_tertiary))
                                    .truncate()
                                    .child(desc),
                            )
                        }),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .flex_shrink_0()
                        .gap(px(6.0))
                        .child(
                            div()
                                .id(SharedString::from(format!("hub-prev-{i}")))
                                .cursor_pointer()
                                .px(px(8.0))
                                .py(px(3.0))
                                .rounded(px(4.0))
                                .bg(to_hsla(p.surface_keycap))
                                .text_size(hermes_theme::ui_px(11.0))
                                .on_click(cx.listener(move |this, _, _win, _cx| {
                                    let _ = this.cmd_tx.send(AppCommand::PreviewSkillHub {
                                        profile: p_prev.clone(),
                                        identifier: i_prev.clone(),
                                    });
                                }))
                                .child("Preview"),
                        )
                        .child(
                            div()
                                .id(SharedString::from(format!("hub-scan-{i}")))
                                .cursor_pointer()
                                .px(px(8.0))
                                .py(px(3.0))
                                .rounded(px(4.0))
                                .bg(to_hsla(p.surface_keycap))
                                .text_size(hermes_theme::ui_px(11.0))
                                .on_click(cx.listener(move |this, _, _win, _cx| {
                                    let _ = this.cmd_tx.send(AppCommand::ScanSkillHub {
                                        profile: p_scan.clone(),
                                        identifier: i_scan.clone(),
                                    });
                                }))
                                .child("Scan"),
                        )
                        .child(
                            div()
                                .id(SharedString::from(format!("hub-inst-{i}")))
                                .cursor_pointer()
                                .px(px(8.0))
                                .py(px(3.0))
                                .rounded(px(4.0))
                                .bg(to_hsla(if installed {
                                    p.danger_tint
                                } else {
                                    p.surface_brand
                                }))
                                .text_size(hermes_theme::ui_px(11.0))
                                .text_color(to_hsla(if installed {
                                    p.text_danger
                                } else {
                                    p.text_on_brand
                                }))
                                .on_click(cx.listener(move |this, _, _win, _cx| {
                                    if installed {
                                        let _ = this.cmd_tx.send(AppCommand::UninstallSkillHub {
                                            profile: p_act.clone(),
                                            name: n_act.clone(),
                                        });
                                    } else {
                                        let _ = this.cmd_tx.send(AppCommand::InstallSkillHub {
                                            profile: p_act.clone(),
                                            identifier: i_act.clone(),
                                        });
                                    }
                                }))
                                .child(if installed { "Uninstall" } else { "Install" }),
                        ),
                ),
        );
    }
    root.child(list)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_mcp_servers_and_infers_transport() {
        let rows = parse_mcp_servers(&json!({
            "servers": [
                { "name": "fs", "command": "npx", "enabled": true },
                { "name": "web", "url": "https://mcp.example.com", "enabled": false, "connected": false }
            ]
        }));
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].transport, "stdio");
        assert!(rows[0].enabled);
        assert_eq!(rows[1].transport, "http");
        assert!(!rows[1].enabled);
    }

    #[test]
    fn partitions_toolsets_and_plugins() {
        let (ts, pl) = partition_toolsets_and_plugins(&json!([
            { "name": "terminal", "enabled": true, "tools": ["run_cmd", "kill"] },
            { "name": "kanban", "source": "plugin", "version": "1.2", "enabled": true, "tool_count": 4 }
        ]));
        assert_eq!(ts.len(), 1);
        assert_eq!(ts[0].tool_count, 2);
        assert_eq!(pl.len(), 1);
        assert_eq!(pl[0].name, "kanban");
        assert_eq!(pl[0].version.as_deref(), Some("1.2"));
    }
}
