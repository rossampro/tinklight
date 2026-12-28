use gpui::{Context, FontWeight, SharedString, Window, div, prelude::*, px};
use hermes_theme::{FONT_MONO, TYPE_BODY, TYPE_META, to_hsla};
use serde_json::{Value, json};

use crate::app_view::HermesAppView;
use crate::bridge::AppCommand;

/// Parsed env var row for display in Settings → Env & Endpoints.
/// Never carries raw unredacted secrets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnvVarRow {
    pub key: String,
    pub is_set: bool,
    pub redacted_value: String,
    pub category: String,
    pub description: String,
    pub is_password: bool,
}

/// Parsed custom endpoint row for display.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CustomEndpointRow {
    pub id: String,
    pub name: String,
    pub base_url: String,
    pub model: String,
    pub api_key_preview: Option<String>,
    pub is_current: bool,
}

/// Extract fallback model entries from `config.fallback_model` or `config.model.fallbacks`.
/// Supports both plain string lists (`"provider/model"`) and `{provider, model}` objects.
pub fn parse_fallback_models(config: Option<&Value>) -> Vec<String> {
    let Some(cfg) = config else {
        return Vec::new();
    };
    let arr = cfg
        .get("fallback_model")
        .and_then(Value::as_array)
        .or_else(|| {
            cfg.get("model")
                .and_then(|m| m.get("fallbacks"))
                .and_then(Value::as_array)
        });
    let Some(items) = arr else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|item| {
            if let Some(s) = item.as_str() {
                let t = s.trim();
                return (!t.is_empty()).then(|| t.to_string());
            }
            let obj = item.as_object()?;
            let model = obj.get("model").and_then(Value::as_str)?.trim();
            if model.is_empty() {
                return None;
            }
            let provider = obj
                .get("provider")
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or("");
            if provider.is_empty() {
                Some(model.to_string())
            } else {
                Some(format!("{provider}/{model}"))
            }
        })
        .collect()
}

/// Parse, filter, and sort env var rows from `GET /api/env` response (set vars first, then A–Z).
pub fn parse_env_rows(data: Option<&Value>, filter: &str) -> Vec<EnvVarRow> {
    let Some(map) = data.and_then(Value::as_object) else {
        return Vec::new();
    };
    let needle = filter.trim().to_ascii_lowercase();
    let mut rows: Vec<EnvVarRow> = map
        .iter()
        .filter_map(|(key, val)| {
            let obj = val.as_object()?;
            let category = obj
                .get("category")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let description = obj
                .get("description")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            if !needle.is_empty()
                && !key.to_ascii_lowercase().contains(&needle)
                && !category.to_ascii_lowercase().contains(&needle)
                && !description.to_ascii_lowercase().contains(&needle)
            {
                return None;
            }
            let is_set = obj.get("is_set").and_then(Value::as_bool).unwrap_or(false);
            let redacted_value = obj
                .get("redacted_value")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let is_password = obj
                .get("is_password")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            Some(EnvVarRow {
                key: key.clone(),
                is_set,
                redacted_value,
                category,
                description,
                is_password,
            })
        })
        .collect();
    rows.sort_by(|a, b| b.is_set.cmp(&a.is_set).then_with(|| a.key.cmp(&b.key)));
    rows
}

/// Parse custom endpoints from `GET /api/providers/custom-endpoints`.
pub fn parse_custom_endpoints(data: Option<&Value>) -> Vec<CustomEndpointRow> {
    let Some(arr) = data.and_then(|v| v.get("endpoints")).and_then(Value::as_array) else {
        return Vec::new();
    };
    arr.iter()
        .filter_map(|item| {
            let obj = item.as_object()?;
            let id = obj.get("id").and_then(Value::as_str)?.to_string();
            let name = obj
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or(&id)
                .to_string();
            let base_url = obj
                .get("base_url")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let model = obj
                .get("model")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let api_key_preview = obj
                .get("api_key_preview")
                .and_then(Value::as_str)
                .map(ToString::to_string);
            let is_current = obj
                .get("is_current")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            Some(CustomEndpointRow {
                id,
                name,
                base_url,
                model,
                api_key_preview,
                is_current,
            })
        })
        .collect()
}

pub fn render_config_routing_tab(
    view: &HermesAppView,
    window: &mut Window,
    cx: &mut Context<HermesAppView>,
) -> gpui::Div {
    let p = &view.state.palette;
    let hover = to_hsla(p.surface_hover);
    let profile = view.state.active_profile.clone();
    let cfg = view.state.config_data.as_ref();

    let approvals_mode = cfg
        .and_then(|v| v.get("approvals"))
        .and_then(|a| a.get("mode"))
        .and_then(Value::as_str)
        .unwrap_or("manual")
        .to_ascii_lowercase();
    let term_timeout = cfg
        .and_then(|v| v.get("terminal"))
        .and_then(|t| t.get("timeout"))
        .and_then(Value::as_u64)
        .unwrap_or(120);
    let term_backend = cfg
        .and_then(|v| v.get("terminal"))
        .and_then(|t| t.get("backend"))
        .and_then(Value::as_str)
        .unwrap_or("local")
        .to_ascii_lowercase();
    let moa_enabled = cfg
        .and_then(|v| v.get("moa"))
        .and_then(|m| m.get("enabled"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let aux_vision_cur = cfg
        .and_then(|v| v.get("auxiliary"))
        .and_then(|a| a.get("vision"))
        .and_then(|x| x.get("model").or(Some(x)))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let aux_comp_cur = cfg
        .and_then(|v| v.get("auxiliary"))
        .and_then(|a| a.get("compression"))
        .and_then(|x| x.get("model").or(Some(x)))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let moa_agg_cur = cfg
        .and_then(|v| v.get("moa"))
        .and_then(|m| m.get("aggregator_model"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let auto_archive_days = cfg
        .and_then(|v| v.get("sessions"))
        .and_then(|s| s.get("auto_archive_days"))
        .and_then(Value::as_u64);

    let fallbacks = parse_fallback_models(cfg);
    let fb_focused = view
        .cfg_fallback_input
        .read(cx)
        .focus_handle
        .is_focused(window);
    let fb_fh = view.cfg_fallback_input.read(cx).focus_handle.clone();

    let policy_card = div()
        .flex()
        .flex_col()
        .gap(px(12.0))
        .p(px(14.0))
        .rounded(px(8.0))
        .bg(to_hsla(p.surface_machine))
        .border_1()
        .border_color(to_hsla(p.stroke_hairline))
        .child(
            div()
                .flex()
                .flex_row()
                .justify_between()
                .items_center()
                .child(
                    div()
                        .text_size(hermes_theme::ui_px(TYPE_BODY))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("Approval & safety policy"),
                )
                .child(
                    div()
                        .id("cfg-refresh")
                        .cursor_pointer()
                        .px(px(8.0))
                        .py(px(3.0))
                        .rounded(px(4.0))
                        .bg(to_hsla(p.surface_keycap))
                        .text_size(hermes_theme::ui_px(TYPE_META))
                        .text_color(to_hsla(p.text_secondary))
                        .hover(move |s| s.bg(hover))
                        .on_click(cx.listener(|this, _, _win, _cx| {
                            let _ = this.cmd_tx.send(AppCommand::FetchConfigAndRouting {
                                profile: this.state.active_profile.clone(),
                            });
                        }))
                        .child("Refresh"),
                ),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(12.0))
                .child(
                    div()
                        .text_size(hermes_theme::ui_px(TYPE_META))
                        .text_color(to_hsla(p.text_secondary))
                        .child("Command approval mode"),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .gap(px(6.0))
                        .children(["manual", "smart", "off"].into_iter().map(|mode| {
                            let active = approvals_mode == mode;
                            let prof = profile.clone();
                            div()
                                .id(SharedString::from(format!("cfg-appr-{mode}")))
                                .cursor_pointer()
                                .px(px(10.0))
                                .py(px(4.0))
                                .rounded(px(5.0))
                                .bg(to_hsla(if active {
                                    p.surface_brand
                                } else {
                                    p.surface_keycap
                                }))
                                .text_size(hermes_theme::ui_px(TYPE_META))
                                .text_color(to_hsla(if active {
                                    p.text_on_brand
                                } else {
                                    p.text_secondary
                                }))
                                .hover(move |s| s.bg(hover))
                                .on_click(cx.listener(move |this, _, _win, _cx| {
                                    let _ = this.cmd_tx.send(AppCommand::UpdateConfigPatch {
                                        profile: prof.clone(),
                                        patch: json!({ "approvals": { "mode": mode } }),
                                    });
                                }))
                                .child(mode)
                        })),
                ),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(12.0))
                .child(
                    div()
                        .text_size(hermes_theme::ui_px(TYPE_META))
                        .text_color(to_hsla(p.text_secondary))
                        .child("Terminal backend"),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .flex_wrap()
                        .gap(px(5.0))
                        .children(
                            ["local", "docker", "ssh", "modal", "singularity"]
                                .into_iter()
                                .map(|backend| {
                                    let active = term_backend == backend;
                                    let prof = profile.clone();
                                    div()
                                        .id(SharedString::from(format!("cfg-tb-{backend}")))
                                        .cursor_pointer()
                                        .px(px(8.0))
                                        .py(px(3.0))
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
                                        .on_click(cx.listener(move |this, _, _win, _cx| {
                                            let _ = this.cmd_tx.send(AppCommand::UpdateConfigPatch {
                                                profile: prof.clone(),
                                                patch: json!({ "terminal": { "backend": backend } }),
                                            });
                                        }))
                                        .child(backend)
                                }),
                        ),
                ),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(12.0))
                .child(
                    div()
                        .text_size(hermes_theme::ui_px(TYPE_META))
                        .text_color(to_hsla(p.text_secondary))
                        .child("Terminal timeout"),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .gap(px(6.0))
                        .children([60u64, 120, 300, 600].into_iter().map(|secs| {
                            let active = term_timeout == secs;
                            let prof = profile.clone();
                            div()
                                .id(SharedString::from(format!("cfg-tt-{secs}")))
                                .cursor_pointer()
                                .px(px(10.0))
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
                                .text_size(hermes_theme::ui_px(TYPE_META))
                                .text_color(to_hsla(if active {
                                    p.text_brand
                                } else {
                                    p.text_secondary
                                }))
                                .on_click(cx.listener(move |this, _, _win, _cx| {
                                    let _ = this.cmd_tx.send(AppCommand::UpdateConfigPatch {
                                        profile: prof.clone(),
                                        patch: json!({ "terminal": { "timeout": secs } }),
                                    });
                                }))
                                .child(format!("{secs}s"))
                        })),
                ),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(12.0))
                .child(
                    div()
                        .text_size(hermes_theme::ui_px(TYPE_META))
                        .text_color(to_hsla(p.text_secondary))
                        .child("Auto-archive chats"),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .gap(px(6.0))
                        .children(
                            [(None, "Off"), (Some(14u64), "14d"), (Some(30), "30d"), (Some(90), "90d")]
                                .into_iter()
                                .map(|(days, label)| {
                                    let active = auto_archive_days == days;
                                    let prof = profile.clone();
                                    div()
                                        .id(SharedString::from(format!("cfg-arch-{label}")))
                                        .cursor_pointer()
                                        .px(px(10.0))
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
                                        .text_size(hermes_theme::ui_px(TYPE_META))
                                        .text_color(to_hsla(if active {
                                            p.text_brand
                                        } else {
                                            p.text_secondary
                                        }))
                                        .on_click(cx.listener(move |this, _, _win, _cx| {
                                            let val = days.map(Value::from).unwrap_or(Value::Null);
                                            let _ = this.cmd_tx.send(AppCommand::UpdateConfigPatch {
                                                profile: prof.clone(),
                                                patch: json!({ "sessions": { "auto_archive_days": val } }),
                                            });
                                        }))
                                        .child(label)
                                }),
                        ),
                ),
        );

    let fallbacks_for_add = fallbacks.clone();
    let prof_add = profile.clone();
    let fallback_card = div()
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
                .text_size(hermes_theme::ui_px(TYPE_BODY))
                .font_weight(FontWeight::SEMIBOLD)
                .child("Fallback models"),
        )
        .when(fallbacks.is_empty(), |d| {
            d.child(
                div()
                    .text_size(hermes_theme::ui_px(TYPE_META))
                    .text_color(to_hsla(p.text_tertiary))
                    .child("No fallback models configured."),
            )
        })
        .children(fallbacks.iter().enumerate().map(|(idx, entry)| {
            let mut next_list = fallbacks.clone();
            next_list.remove(idx);
            let prof = profile.clone();
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .px(px(10.0))
                .py(px(6.0))
                .rounded(px(6.0))
                .bg(to_hsla(p.canvas))
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(hermes_theme::ui_px(11.0))
                        .text_color(to_hsla(p.text_primary))
                        .child(entry.clone()),
                )
                .child(
                    div()
                        .id(SharedString::from(format!("cfg-fb-rm-{idx}")))
                        .cursor_pointer()
                        .px(px(7.0))
                        .py(px(2.0))
                        .rounded(px(4.0))
                        .bg(to_hsla(p.danger_tint))
                        .text_size(hermes_theme::ui_px(11.0))
                        .text_color(to_hsla(p.text_danger))
                        .on_click(cx.listener(move |this, _, _win, _cx| {
                            let _ = this.cmd_tx.send(AppCommand::UpdateConfigPatch {
                                profile: prof.clone(),
                                patch: json!({ "fallback_model": next_list }),
                            });
                        }))
                        .child("Remove"),
                )
        }))
        .child(
            div()
                .flex()
                .flex_row()
                .gap(px(8.0))
                .child(
                    div()
                        .id("cfg-fb-box")
                        .cursor_text()
                        .flex_1()
                        .min_w_0()
                        .px(px(10.0))
                        .py(px(6.0))
                        .rounded(px(5.0))
                        .bg(to_hsla(p.surface_keycap))
                        .border_1()
                        .border_color(to_hsla(if fb_focused {
                            p.stroke_brand
                        } else {
                            p.stroke_field
                        }))
                        .track_focus(&fb_fh)
                        .on_click(cx.listener(|this, _, win, cx| {
                            let h = this.cfg_fallback_input.read(cx).focus_handle.clone();
                            win.focus(&h, cx);
                        }))
                        .on_key_down(cx.listener(|this, ev, win, cx| {
                            this.cfg_fallback_input
                                .update(cx, |i, cx| i.handle_key_down(ev, win, cx));
                        }))
                        .child(crate::primitives::TextInput::interactive_box(&view.cfg_fallback_input, p, fb_focused, cx)),
                )
                .child(
                    div()
                        .id("cfg-fb-add")
                        .cursor_pointer()
                        .px(px(12.0))
                        .py(px(6.0))
                        .rounded(px(5.0))
                        .bg(to_hsla(p.surface_brand))
                        .text_size(hermes_theme::ui_px(TYPE_META))
                        .text_color(to_hsla(p.text_on_brand))
                        .on_click(cx.listener(move |this, _, _win, cx| {
                            let raw = this.cfg_fallback_input.read(cx).text.trim().to_string();
                            if raw.is_empty() {
                                return;
                            }
                            let mut next = fallbacks_for_add.clone();
                            if !next.contains(&raw) {
                                next.push(raw);
                            }
                            this.cfg_fallback_input.update(cx, |i, cx| i.clear(cx));
                            let _ = this.cmd_tx.send(AppCommand::UpdateConfigPatch {
                                profile: prof_add.clone(),
                                patch: json!({ "fallback_model": next }),
                            });
                            cx.notify();
                        }))
                        .child("Add"),
                ),
        );

    let deleg = view.state.delegation_routing.as_ref();
    let configured_backend = deleg
        .and_then(|d| d.get("configured"))
        .and_then(Value::as_str)
        .unwrap_or("default");
    let blocked_reason = deleg
        .and_then(|d| d.get("blocked_reason"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty());
    let backends: Vec<(String, String)> = deleg
        .and_then(|d| d.get("backends"))
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|b| {
                    let name = b.get("name")?.as_str()?.to_string();
                    let desc = b
                        .get("description")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    Some((name, desc))
                })
                .collect()
        })
        .unwrap_or_default();
    let model_routes: Vec<String> = deleg
        .and_then(|d| d.get("model_map"))
        .and_then(|m| m.get("options"))
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|r| {
                    let name = r.get("name")?.as_str()?;
                    let model = r.get("model").and_then(Value::as_str).unwrap_or("");
                    Some(format!("{name} → {model}"))
                })
                .collect()
        })
        .unwrap_or_default();
    let profile_routes: Vec<String> = deleg
        .and_then(|d| d.get("profile_routes"))
        .and_then(|m| m.get("profiles"))
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|r| r.get("name").and_then(Value::as_str).map(ToString::to_string))
                .collect()
        })
        .unwrap_or_default();

    let deleg_card = div()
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
                        .text_size(hermes_theme::ui_px(TYPE_BODY))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("Delegation routing"),
                )
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(hermes_theme::ui_px(11.0))
                        .text_color(to_hsla(p.text_brand))
                        .child(format!("active: {configured_backend}")),
                ),
        )
        .when_some(blocked_reason, |d, reason| {
            d.child(
                div()
                    .px(px(10.0))
                    .py(px(6.0))
                    .rounded(px(6.0))
                    .bg(to_hsla(p.danger_tint))
                    .text_size(hermes_theme::ui_px(TYPE_META))
                    .text_color(to_hsla(p.text_danger))
                    .child(reason.to_string()),
            )
        })
        .when(!backends.is_empty(), |d| {
            d.child(
                div()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .gap(px(6.0))
                    .children(backends.into_iter().map(|(name, desc)| {
                        let active = configured_backend == name;
                        let prof = profile.clone();
                        let label = if desc.is_empty() {
                            name.clone()
                        } else {
                            format!("{name} ({desc})")
                        };
                        div()
                            .id(SharedString::from(format!("cfg-del-{name}")))
                            .cursor_pointer()
                            .px(px(10.0))
                            .py(px(4.0))
                            .rounded(px(5.0))
                            .bg(to_hsla(if active {
                                p.surface_brand
                            } else {
                                p.surface_keycap
                            }))
                            .text_size(hermes_theme::ui_px(TYPE_META))
                            .text_color(to_hsla(if active {
                                p.text_on_brand
                            } else {
                                p.text_secondary
                            }))
                            .on_click(cx.listener(move |this, _, _win, _cx| {
                                let _ = this.cmd_tx.send(AppCommand::SelectDelegationBackend {
                                    profile: prof.clone(),
                                    backend: name.clone(),
                                });
                            }))
                            .child(label)
                    })),
            )
        })
        .when(!model_routes.is_empty(), |d| {
            d.child(
                div()
                    .text_size(hermes_theme::ui_px(11.0))
                    .text_color(to_hsla(p.text_tertiary))
                    .child(format!("Model routes: {}", model_routes.join(", "))),
            )
        })
        .when(!profile_routes.is_empty(), |d| {
            d.child(
                div()
                    .text_size(hermes_theme::ui_px(11.0))
                    .text_color(to_hsla(p.text_tertiary))
                    .child(format!("Profile routes: {}", profile_routes.join(", "))),
            )
        })
        .child({
            let rn_focused = view
                .cfg_route_name_input
                .read(cx)
                .focus_handle
                .is_focused(window);
            let rn_fh = view.cfg_route_name_input.read(cx).focus_handle.clone();
            let rm_focused = view
                .cfg_route_model_input
                .read(cx)
                .focus_handle
                .is_focused(window);
            let rm_fh = view.cfg_route_model_input.read(cx).focus_handle.clone();
            let prof_rt = profile.clone();
            div()
                .flex()
                .flex_row()
                .gap(px(6.0))
                .child(
                    div()
                        .id("cfg-rt-name")
                        .cursor_text()
                        .w(px(130.0))
                        .px(px(8.0))
                        .py(px(5.0))
                        .rounded(px(5.0))
                        .bg(to_hsla(p.surface_keycap))
                        .border_1()
                        .border_color(to_hsla(if rn_focused {
                            p.stroke_brand
                        } else {
                            p.stroke_field
                        }))
                        .track_focus(&rn_fh)
                        .on_click(cx.listener(|this, _, win, cx| {
                            let h = this.cfg_route_name_input.read(cx).focus_handle.clone();
                            win.focus(&h, cx);
                        }))
                        .on_key_down(cx.listener(|this, ev, win, cx| {
                            this.cfg_route_name_input
                                .update(cx, |i, cx| i.handle_key_down(ev, win, cx));
                        }))
                        .child(crate::primitives::TextInput::interactive_box(
                            &view.cfg_route_name_input,
                            p,
                            rn_focused,
                            cx,
                        )),
                )
                .child(
                    div()
                        .id("cfg-rt-model")
                        .cursor_text()
                        .flex_1()
                        .min_w_0()
                        .px(px(8.0))
                        .py(px(5.0))
                        .rounded(px(5.0))
                        .bg(to_hsla(p.surface_keycap))
                        .border_1()
                        .border_color(to_hsla(if rm_focused {
                            p.stroke_brand
                        } else {
                            p.stroke_field
                        }))
                        .track_focus(&rm_fh)
                        .on_click(cx.listener(|this, _, win, cx| {
                            let h = this.cfg_route_model_input.read(cx).focus_handle.clone();
                            win.focus(&h, cx);
                        }))
                        .on_key_down(cx.listener(|this, ev, win, cx| {
                            this.cfg_route_model_input
                                .update(cx, |i, cx| i.handle_key_down(ev, win, cx));
                        }))
                        .child(crate::primitives::TextInput::interactive_box(
                            &view.cfg_route_model_input,
                            p,
                            rm_focused,
                            cx,
                        )),
                )
                .child(
                    div()
                        .id("cfg-rt-add")
                        .cursor_pointer()
                        .px(px(10.0))
                        .py(px(5.0))
                        .rounded(px(5.0))
                        .bg(to_hsla(p.surface_brand))
                        .text_size(hermes_theme::ui_px(TYPE_META))
                        .text_color(to_hsla(p.text_on_brand))
                        .on_click(cx.listener(move |this, _, _win, cx| {
                            let alias = this
                                .cfg_route_name_input
                                .read(cx)
                                .text
                                .trim()
                                .to_string();
                            let model = this
                                .cfg_route_model_input
                                .read(cx)
                                .text
                                .trim()
                                .to_string();
                            if alias.is_empty() || model.is_empty() {
                                return;
                            }
                            this.cfg_route_name_input.update(cx, |i, cx| i.clear(cx));
                            this.cfg_route_model_input.update(cx, |i, cx| i.clear(cx));
                            let _ = this.cmd_tx.send(AppCommand::UpdateConfigPatch {
                                profile: prof_rt.clone(),
                                patch: json!({ "delegation": { "model_map": { alias: model } } }),
                            });
                            cx.notify();
                        }))
                        .child("Add route"),
                )
        });

    let av_focused = view
        .cfg_aux_vision_input
        .read(cx)
        .focus_handle
        .is_focused(window);
    let av_fh = view.cfg_aux_vision_input.read(cx).focus_handle.clone();
    let ac_focused = view
        .cfg_aux_compression_input
        .read(cx)
        .focus_handle
        .is_focused(window);
    let ac_fh = view
        .cfg_aux_compression_input
        .read(cx)
        .focus_handle
        .clone();
    let ma_focused = view
        .cfg_moa_aggregator_input
        .read(cx)
        .focus_handle
        .is_focused(window);
    let ma_fh = view
        .cfg_moa_aggregator_input
        .read(cx)
        .focus_handle
        .clone();
    let prof_moa = profile.clone();
    let prof_aux = profile.clone();

    let aux_moa_card = div()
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
                        .child("Auxiliary & Mixture-of-Agents (MoA)"),
                )
                .child(
                    div()
                        .id("cfg-moa-toggle")
                        .cursor_pointer()
                        .px(px(10.0))
                        .py(px(3.0))
                        .rounded(px(5.0))
                        .bg(to_hsla(if moa_enabled {
                            p.surface_brand
                        } else {
                            p.surface_keycap
                        }))
                        .text_size(hermes_theme::ui_px(11.0))
                        .text_color(to_hsla(if moa_enabled {
                            p.text_on_brand
                        } else {
                            p.text_secondary
                        }))
                        .on_click(cx.listener(move |this, _, _win, _cx| {
                            let _ = this.cmd_tx.send(AppCommand::UpdateConfigPatch {
                                profile: prof_moa.clone(),
                                patch: json!({ "moa": { "enabled": !moa_enabled } }),
                            });
                        }))
                        .child(if moa_enabled { "MoA: On" } else { "MoA: Off" }),
                ),
        )
        .when(
            !aux_vision_cur.is_empty() || !aux_comp_cur.is_empty() || !moa_agg_cur.is_empty(),
            |d| {
                d.child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(hermes_theme::ui_px(10.0))
                        .text_color(to_hsla(p.text_tertiary))
                        .child(format!(
                            "vision: {} · compression: {} · aggregator: {}",
                            if aux_vision_cur.is_empty() { "default" } else { &aux_vision_cur },
                            if aux_comp_cur.is_empty() { "default" } else { &aux_comp_cur },
                            if moa_agg_cur.is_empty() { "default" } else { &moa_agg_cur },
                        )),
                )
            },
        )
        .child(
            div()
                .id("cfg-aux-vision")
                .cursor_text()
                .px(px(8.0))
                .py(px(5.0))
                .rounded(px(5.0))
                .bg(to_hsla(p.surface_keycap))
                .border_1()
                .border_color(to_hsla(if av_focused {
                    p.stroke_brand
                } else {
                    p.stroke_field
                }))
                .track_focus(&av_fh)
                .on_click(cx.listener(|this, _, win, cx| {
                    let h = this.cfg_aux_vision_input.read(cx).focus_handle.clone();
                    win.focus(&h, cx);
                }))
                .on_key_down(cx.listener(|this, ev, win, cx| {
                    this.cfg_aux_vision_input
                        .update(cx, |i, cx| i.handle_key_down(ev, win, cx));
                }))
                .child(crate::primitives::TextInput::interactive_box(
                    &view.cfg_aux_vision_input,
                    p,
                    av_focused,
                    cx,
                )),
        )
        .child(
            div()
                .id("cfg-aux-comp")
                .cursor_text()
                .px(px(8.0))
                .py(px(5.0))
                .rounded(px(5.0))
                .bg(to_hsla(p.surface_keycap))
                .border_1()
                .border_color(to_hsla(if ac_focused {
                    p.stroke_brand
                } else {
                    p.stroke_field
                }))
                .track_focus(&ac_fh)
                .on_click(cx.listener(|this, _, win, cx| {
                    let h = this.cfg_aux_compression_input.read(cx).focus_handle.clone();
                    win.focus(&h, cx);
                }))
                .on_key_down(cx.listener(|this, ev, win, cx| {
                    this.cfg_aux_compression_input
                        .update(cx, |i, cx| i.handle_key_down(ev, win, cx));
                }))
                .child(crate::primitives::TextInput::interactive_box(
                    &view.cfg_aux_compression_input,
                    p,
                    ac_focused,
                    cx,
                )),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .gap(px(6.0))
                .child(
                    div()
                        .id("cfg-moa-agg")
                        .cursor_text()
                        .flex_1()
                        .min_w_0()
                        .px(px(8.0))
                        .py(px(5.0))
                        .rounded(px(5.0))
                        .bg(to_hsla(p.surface_keycap))
                        .border_1()
                        .border_color(to_hsla(if ma_focused {
                            p.stroke_brand
                        } else {
                            p.stroke_field
                        }))
                        .track_focus(&ma_fh)
                        .on_click(cx.listener(|this, _, win, cx| {
                            let h = this.cfg_moa_aggregator_input.read(cx).focus_handle.clone();
                            win.focus(&h, cx);
                        }))
                        .on_key_down(cx.listener(|this, ev, win, cx| {
                            this.cfg_moa_aggregator_input
                                .update(cx, |i, cx| i.handle_key_down(ev, win, cx));
                        }))
                        .child(crate::primitives::TextInput::interactive_box(
                            &view.cfg_moa_aggregator_input,
                            p,
                            ma_focused,
                            cx,
                        )),
                )
                .child(
                    div()
                        .id("cfg-aux-save")
                        .cursor_pointer()
                        .px(px(12.0))
                        .py(px(5.0))
                        .rounded(px(5.0))
                        .bg(to_hsla(p.surface_brand))
                        .text_size(hermes_theme::ui_px(TYPE_META))
                        .text_color(to_hsla(p.text_on_brand))
                        .on_click(cx.listener(move |this, _, _win, cx| {
                            let vision = this
                                .cfg_aux_vision_input
                                .read(cx)
                                .text
                                .trim()
                                .to_string();
                            let comp = this
                                .cfg_aux_compression_input
                                .read(cx)
                                .text
                                .trim()
                                .to_string();
                            let agg = this
                                .cfg_moa_aggregator_input
                                .read(cx)
                                .text
                                .trim()
                                .to_string();
                            let mut patch = serde_json::Map::new();
                            let mut aux = serde_json::Map::new();
                            if !vision.is_empty() {
                                aux.insert("vision".to_string(), json!({ "model": vision }));
                            }
                            if !comp.is_empty() {
                                aux.insert("compression".to_string(), json!({ "model": comp }));
                            }
                            if !aux.is_empty() {
                                patch.insert("auxiliary".to_string(), Value::Object(aux));
                            }
                            if !agg.is_empty() {
                                patch.insert("moa".to_string(), json!({ "aggregator_model": agg }));
                            }
                            if !patch.is_empty() {
                                let _ = this.cmd_tx.send(AppCommand::UpdateConfigPatch {
                                    profile: prof_aux.clone(),
                                    patch: Value::Object(patch),
                                });
                            }
                            cx.notify();
                        }))
                        .child("Save models"),
                ),
        );

    div()
        .flex()
        .flex_col()
        .gap(px(14.0))
        .when_some(view.state.settings_notice.clone(), |d, note| {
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
        })
        .child(policy_card)
        .child(fallback_card)
        .child(deleg_card)
        .child(aux_moa_card)
}

pub fn render_env_endpoints_tab(
    view: &HermesAppView,
    window: &mut Window,
    cx: &mut Context<HermesAppView>,
) -> gpui::Div {
    let p = &view.state.palette;
    let hover = to_hsla(p.surface_hover);
    let profile = view.state.active_profile.clone();

    let endpoints = parse_custom_endpoints(view.state.custom_endpoints_data.as_ref());
    let env_rows = parse_env_rows(view.state.env_vars_data.as_ref(), &view.state.env_filter);

    let ep_name_f = view.ep_name_input.read(cx).focus_handle.is_focused(window);
    let ep_name_fh = view.ep_name_input.read(cx).focus_handle.clone();
    let ep_url_f = view.ep_url_input.read(cx).focus_handle.is_focused(window);
    let ep_url_fh = view.ep_url_input.read(cx).focus_handle.clone();
    let ep_model_f = view.ep_model_input.read(cx).focus_handle.is_focused(window);
    let ep_model_fh = view.ep_model_input.read(cx).focus_handle.clone();
    let ep_key_f = view.ep_key_input.read(cx).focus_handle.is_focused(window);
    let ep_key_fh = view.ep_key_input.read(cx).focus_handle.clone();

    let env_filter_f = view
        .env_filter_input
        .read(cx)
        .focus_handle
        .is_focused(window);
    let env_filter_fh = view.env_filter_input.read(cx).focus_handle.clone();
    let env_key_f = view.env_key_input.read(cx).focus_handle.is_focused(window);
    let env_key_fh = view.env_key_input.read(cx).focus_handle.clone();
    let env_val_f = view.env_val_input.read(cx).focus_handle.is_focused(window);
    let env_val_fh = view.env_val_input.read(cx).focus_handle.clone();

    let prof_test = profile.clone();
    let prof_save = profile.clone();
    let prof_save_act = profile.clone();

    let endpoints_card = div()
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
                .justify_between()
                .items_center()
                .child(
                    div()
                        .text_size(hermes_theme::ui_px(TYPE_BODY))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("Custom endpoints (OpenAI-compatible)"),
                )
                .child(
                    div()
                        .id("env-ep-refresh")
                        .cursor_pointer()
                        .px(px(8.0))
                        .py(px(3.0))
                        .rounded(px(4.0))
                        .bg(to_hsla(p.surface_keycap))
                        .text_size(hermes_theme::ui_px(TYPE_META))
                        .text_color(to_hsla(p.text_secondary))
                        .hover(move |s| s.bg(hover))
                        .on_click(cx.listener(|this, _, _win, _cx| {
                            let _ = this.cmd_tx.send(AppCommand::FetchEnvAndEndpoints {
                                profile: this.state.active_profile.clone(),
                            });
                        }))
                        .child("Refresh"),
                ),
        )
        .children(endpoints.into_iter().enumerate().map(|(idx, ep)| {
            let prof_act = profile.clone();
            let prof_del = profile.clone();
            let id_act = ep.id.clone();
            let id_del = ep.id.clone();
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .p(px(10.0))
                .rounded(px(6.0))
                .bg(to_hsla(p.canvas))
                .border_1()
                .border_color(to_hsla(if ep.is_current {
                    p.stroke_brand
                } else {
                    p.stroke_hairline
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
                                .child(
                                    div()
                                        .text_size(hermes_theme::ui_px(TYPE_META))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(to_hsla(p.text_primary))
                                        .child(ep.name),
                                )
                                .when(ep.is_current, |d| {
                                    d.child(
                                        div()
                                            .px(px(6.0))
                                            .py(px(1.0))
                                            .rounded(px(999.0))
                                            .bg(to_hsla(p.surface_brand_selected))
                                            .text_size(hermes_theme::ui_px(10.0))
                                            .text_color(to_hsla(p.text_brand))
                                            .child("Active"),
                                    )
                                }),
                        )
                        .child(
                            div()
                                .font_family(FONT_MONO)
                                .text_size(hermes_theme::ui_px(11.0))
                                .text_color(to_hsla(p.text_tertiary))
                                .truncate()
                                .child(format!(
                                    "{} · {}{}",
                                    ep.base_url,
                                    ep.model,
                                    ep.api_key_preview
                                        .as_deref()
                                        .map(|k| format!(" · key {k}"))
                                        .unwrap_or_default()
                                )),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .gap(px(6.0))
                        .when(!ep.is_current, |d| {
                            d.child(
                                div()
                                    .id(SharedString::from(format!("ep-act-{idx}")))
                                    .cursor_pointer()
                                    .px(px(8.0))
                                    .py(px(3.0))
                                    .rounded(px(4.0))
                                    .bg(to_hsla(p.surface_brand))
                                    .text_size(hermes_theme::ui_px(11.0))
                                    .text_color(to_hsla(p.text_on_brand))
                                    .on_click(cx.listener(move |this, _, _win, _cx| {
                                        let _ = this.cmd_tx.send(
                                            AppCommand::ActivateCustomEndpoint {
                                                profile: prof_act.clone(),
                                                endpoint_id: id_act.clone(),
                                            },
                                        );
                                    }))
                                    .child("Activate"),
                            )
                        })
                        .child(
                            div()
                                .id(SharedString::from(format!("ep-del-{idx}")))
                                .cursor_pointer()
                                .px(px(8.0))
                                .py(px(3.0))
                                .rounded(px(4.0))
                                .bg(to_hsla(p.danger_tint))
                                .text_size(hermes_theme::ui_px(11.0))
                                .text_color(to_hsla(p.text_danger))
                                .on_click(cx.listener(move |this, _, _win, _cx| {
                                    let _ = this.cmd_tx.send(AppCommand::DeleteCustomEndpoint {
                                        profile: prof_del.clone(),
                                        endpoint_id: id_del.clone(),
                                    });
                                }))
                                .child("Delete"),
                        ),
                )
        }))
        .when_some(view.state.custom_endpoint_probe.clone(), |d, msg| {
            d.child(
                div()
                    .px(px(10.0))
                    .py(px(5.0))
                    .rounded(px(5.0))
                    .bg(to_hsla(p.canvas))
                    .font_family(FONT_MONO)
                    .text_size(hermes_theme::ui_px(11.0))
                    .text_color(to_hsla(p.text_secondary))
                    .child(msg),
            )
        })
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .pt(px(4.0))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .gap(px(6.0))
                        .child(
                            div()
                                .id("ep-name-box")
                                .cursor_text()
                                .flex_1()
                                .min_w_0()
                                .px(px(8.0))
                                .py(px(5.0))
                                .rounded(px(5.0))
                                .bg(to_hsla(p.surface_keycap))
                                .border_1()
                                .border_color(to_hsla(if ep_name_f {
                                    p.stroke_brand
                                } else {
                                    p.stroke_field
                                }))
                                .track_focus(&ep_name_fh)
                                .on_click(cx.listener(|this, _, win, cx| {
                                    let h = this.ep_name_input.read(cx).focus_handle.clone();
                                    win.focus(&h, cx);
                                }))
                                .on_key_down(cx.listener(|this, ev, win, cx| {
                                    this.ep_name_input
                                        .update(cx, |i, cx| i.handle_key_down(ev, win, cx));
                                }))
                                .child(crate::primitives::TextInput::interactive_box(&view.ep_name_input, p, ep_name_f, cx)),
                        )
                        .child(
                            div()
                                .id("ep-url-box")
                                .cursor_text()
                                .flex_1()
                                .min_w_0()
                                .px(px(8.0))
                                .py(px(5.0))
                                .rounded(px(5.0))
                                .bg(to_hsla(p.surface_keycap))
                                .border_1()
                                .border_color(to_hsla(if ep_url_f {
                                    p.stroke_brand
                                } else {
                                    p.stroke_field
                                }))
                                .track_focus(&ep_url_fh)
                                .on_click(cx.listener(|this, _, win, cx| {
                                    let h = this.ep_url_input.read(cx).focus_handle.clone();
                                    win.focus(&h, cx);
                                }))
                                .on_key_down(cx.listener(|this, ev, win, cx| {
                                    this.ep_url_input
                                        .update(cx, |i, cx| i.handle_key_down(ev, win, cx));
                                }))
                                .child(crate::primitives::TextInput::interactive_box(&view.ep_url_input, p, ep_url_f, cx)),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .gap(px(6.0))
                        .child(
                            div()
                                .id("ep-model-box")
                                .cursor_text()
                                .flex_1()
                                .min_w_0()
                                .px(px(8.0))
                                .py(px(5.0))
                                .rounded(px(5.0))
                                .bg(to_hsla(p.surface_keycap))
                                .border_1()
                                .border_color(to_hsla(if ep_model_f {
                                    p.stroke_brand
                                } else {
                                    p.stroke_field
                                }))
                                .track_focus(&ep_model_fh)
                                .on_click(cx.listener(|this, _, win, cx| {
                                    let h = this.ep_model_input.read(cx).focus_handle.clone();
                                    win.focus(&h, cx);
                                }))
                                .on_key_down(cx.listener(|this, ev, win, cx| {
                                    this.ep_model_input
                                        .update(cx, |i, cx| i.handle_key_down(ev, win, cx));
                                }))
                                .child(crate::primitives::TextInput::interactive_box(&view.ep_model_input, p, ep_model_f, cx)),
                        )
                        .child(
                            div()
                                .id("ep-key-box")
                                .cursor_text()
                                .flex_1()
                                .min_w_0()
                                .px(px(8.0))
                                .py(px(5.0))
                                .rounded(px(5.0))
                                .bg(to_hsla(p.surface_keycap))
                                .border_1()
                                .border_color(to_hsla(if ep_key_f {
                                    p.stroke_brand
                                } else {
                                    p.stroke_field
                                }))
                                .track_focus(&ep_key_fh)
                                .on_click(cx.listener(|this, _, win, cx| {
                                    let h = this.ep_key_input.read(cx).focus_handle.clone();
                                    win.focus(&h, cx);
                                }))
                                .on_key_down(cx.listener(|this, ev, win, cx| {
                                    this.ep_key_input
                                        .update(cx, |i, cx| i.handle_key_down(ev, win, cx));
                                }))
                                .child(crate::primitives::TextInput::interactive_box(&view.ep_key_input, p, ep_key_f, cx)),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .gap(px(6.0))
                        .child(
                            div()
                                .id("ep-test-btn")
                                .cursor_pointer()
                                .px(px(10.0))
                                .py(px(5.0))
                                .rounded(px(5.0))
                                .bg(to_hsla(p.surface_keycap))
                                .text_size(hermes_theme::ui_px(TYPE_META))
                                .text_color(to_hsla(p.text_primary))
                                .hover(move |s| s.bg(hover))
                                .on_click(cx.listener(move |this, _, _win, cx| {
                                    let name = this.ep_name_input.read(cx).text.trim().to_string();
                                    let base_url =
                                        this.ep_url_input.read(cx).text.trim().to_string();
                                    let model =
                                        this.ep_model_input.read(cx).text.trim().to_string();
                                    let key = this.ep_key_input.read(cx).text.trim().to_string();
                                    let _ = this.cmd_tx.send(AppCommand::ValidateCustomEndpoint {
                                        profile: prof_test.clone(),
                                        name,
                                        base_url,
                                        model,
                                        api_key: (!key.is_empty()).then_some(key),
                                    });
                                    cx.notify();
                                }))
                                .child("Test"),
                        )
                        .child(
                            div()
                                .id("ep-save-btn")
                                .cursor_pointer()
                                .px(px(10.0))
                                .py(px(5.0))
                                .rounded(px(5.0))
                                .bg(to_hsla(p.surface_selected))
                                .text_size(hermes_theme::ui_px(TYPE_META))
                                .text_color(to_hsla(p.text_primary))
                                .on_click(cx.listener(move |this, _, _win, cx| {
                                    let name = this.ep_name_input.read(cx).text.trim().to_string();
                                    let base_url =
                                        this.ep_url_input.read(cx).text.trim().to_string();
                                    let model =
                                        this.ep_model_input.read(cx).text.trim().to_string();
                                    let key = this.ep_key_input.read(cx).text.trim().to_string();
                                    if name.is_empty() || base_url.is_empty() || model.is_empty() {
                                        this.state.custom_endpoint_probe =
                                            Some("Enter name, URL, and model.".to_string());
                                        cx.notify();
                                        return;
                                    }
                                    this.ep_key_input.update(cx, |i, cx| i.clear(cx));
                                    let _ = this.cmd_tx.send(AppCommand::UpsertCustomEndpoint {
                                        profile: prof_save.clone(),
                                        name,
                                        base_url,
                                        model,
                                        api_key: (!key.is_empty()).then_some(key),
                                        make_default: false,
                                    });
                                    cx.notify();
                                }))
                                .child("Save"),
                        )
                        .child(
                            div()
                                .id("ep-save-act-btn")
                                .cursor_pointer()
                                .px(px(10.0))
                                .py(px(5.0))
                                .rounded(px(5.0))
                                .bg(to_hsla(p.surface_brand))
                                .text_size(hermes_theme::ui_px(TYPE_META))
                                .text_color(to_hsla(p.text_on_brand))
                                .on_click(cx.listener(move |this, _, _win, cx| {
                                    let name = this.ep_name_input.read(cx).text.trim().to_string();
                                    let base_url =
                                        this.ep_url_input.read(cx).text.trim().to_string();
                                    let model =
                                        this.ep_model_input.read(cx).text.trim().to_string();
                                    let key = this.ep_key_input.read(cx).text.trim().to_string();
                                    if name.is_empty() || base_url.is_empty() || model.is_empty() {
                                        this.state.custom_endpoint_probe =
                                            Some("Enter name, URL, and model.".to_string());
                                        cx.notify();
                                        return;
                                    }
                                    this.ep_key_input.update(cx, |i, cx| i.clear(cx));
                                    let _ = this.cmd_tx.send(AppCommand::UpsertCustomEndpoint {
                                        profile: prof_save_act.clone(),
                                        name,
                                        base_url,
                                        model,
                                        api_key: (!key.is_empty()).then_some(key),
                                        make_default: true,
                                    });
                                    cx.notify();
                                }))
                                .child("Save & Activate"),
                        ),
                ),
        );

    let prof_env_save = profile.clone();
    let env_card = div()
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
                .gap(px(8.0))
                .child(
                    div()
                        .text_size(hermes_theme::ui_px(TYPE_BODY))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("Environment variables (.env)"),
                )
                .child(
                    div()
                        .id("env-filter-box")
                        .cursor_text()
                        .w(px(210.0))
                        .px(px(8.0))
                        .py(px(4.0))
                        .rounded(px(5.0))
                        .bg(to_hsla(p.surface_keycap))
                        .border_1()
                        .border_color(to_hsla(if env_filter_f {
                            p.stroke_brand
                        } else {
                            p.stroke_field
                        }))
                        .track_focus(&env_filter_fh)
                        .on_click(cx.listener(|this, _, win, cx| {
                            let h = this.env_filter_input.read(cx).focus_handle.clone();
                            win.focus(&h, cx);
                        }))
                        .on_key_down(cx.listener(|this, ev, win, cx| {
                            this.env_filter_input
                                .update(cx, |i, cx| i.handle_key_down(ev, win, cx));
                        }))
                        .child(crate::primitives::TextInput::interactive_box(&view.env_filter_input, p, env_filter_f, cx)),
                ),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .gap(px(6.0))
                .child(
                    div()
                        .id("env-key-box")
                        .cursor_text()
                        .w(px(200.0))
                        .px(px(8.0))
                        .py(px(5.0))
                        .rounded(px(5.0))
                        .bg(to_hsla(p.surface_keycap))
                        .border_1()
                        .border_color(to_hsla(if env_key_f {
                            p.stroke_brand
                        } else {
                            p.stroke_field
                        }))
                        .track_focus(&env_key_fh)
                        .on_click(cx.listener(|this, _, win, cx| {
                            let h = this.env_key_input.read(cx).focus_handle.clone();
                            win.focus(&h, cx);
                        }))
                        .on_key_down(cx.listener(|this, ev, win, cx| {
                            this.env_key_input
                                .update(cx, |i, cx| i.handle_key_down(ev, win, cx));
                        }))
                        .child(crate::primitives::TextInput::interactive_box(&view.env_key_input, p, env_key_f, cx)),
                )
                .child(
                    div()
                        .id("env-val-box")
                        .cursor_text()
                        .flex_1()
                        .min_w_0()
                        .px(px(8.0))
                        .py(px(5.0))
                        .rounded(px(5.0))
                        .bg(to_hsla(p.surface_keycap))
                        .border_1()
                        .border_color(to_hsla(if env_val_f {
                            p.stroke_brand
                        } else {
                            p.stroke_field
                        }))
                        .track_focus(&env_val_fh)
                        .on_click(cx.listener(|this, _, win, cx| {
                            let h = this.env_val_input.read(cx).focus_handle.clone();
                            win.focus(&h, cx);
                        }))
                        .on_key_down(cx.listener(|this, ev, win, cx| {
                            this.env_val_input
                                .update(cx, |i, cx| i.handle_key_down(ev, win, cx));
                        }))
                        .child(crate::primitives::TextInput::interactive_box(&view.env_val_input, p, env_val_f, cx)),
                )
                .child(
                    div()
                        .id("env-save-btn")
                        .cursor_pointer()
                        .px(px(12.0))
                        .py(px(5.0))
                        .rounded(px(5.0))
                        .bg(to_hsla(p.surface_brand))
                        .text_size(hermes_theme::ui_px(TYPE_META))
                        .text_color(to_hsla(p.text_on_brand))
                        .on_click(cx.listener(move |this, _, _win, cx| {
                            let key = this.env_key_input.read(cx).text.trim().to_string();
                            let value = this.env_val_input.read(cx).text.clone();
                            if key.is_empty() || value.trim().is_empty() {
                                return;
                            }
                            this.env_val_input.update(cx, |i, cx| i.clear(cx));
                            let _ = this.cmd_tx.send(AppCommand::SaveEnvVar {
                                profile: prof_env_save.clone(),
                                key,
                                value,
                            });
                            cx.notify();
                        }))
                        .child("Save"),
                ),
        )
        .children(env_rows.into_iter().take(60).enumerate().map(|(idx, row)| {
            let prof_del = profile.clone();
            let key_del = row.key.clone();
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .px(px(10.0))
                .py(px(6.0))
                .rounded(px(6.0))
                .bg(to_hsla(p.canvas))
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
                                        .font_family(FONT_MONO)
                                        .text_size(hermes_theme::ui_px(11.0))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(to_hsla(p.text_primary))
                                        .child(row.key),
                                )
                                .when(!row.category.is_empty(), |d| {
                                    d.child(
                                        div()
                                            .px(px(5.0))
                                            .py(px(1.0))
                                            .rounded(px(4.0))
                                            .bg(to_hsla(p.surface_keycap))
                                            .text_size(hermes_theme::ui_px(10.0))
                                            .text_color(to_hsla(p.text_tertiary))
                                            .child(row.category),
                                    )
                                }),
                        )
                        .when(!row.description.is_empty(), |d| {
                            d.child(
                                div()
                                    .text_size(hermes_theme::ui_px(11.0))
                                    .text_color(to_hsla(p.text_tertiary))
                                    .truncate()
                                    .child(row.description),
                            )
                        }),
                )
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
                                .text_color(to_hsla(if row.is_set {
                                    p.status_online
                                } else {
                                    p.text_quaternary
                                }))
                                .child(if row.is_set {
                                    if row.redacted_value.is_empty() {
                                        "set".to_string()
                                    } else {
                                        row.redacted_value
                                    }
                                } else {
                                    "unset".to_string()
                                }),
                        )
                        .when(row.is_set, |d| {
                            d.child(
                                div()
                                    .id(SharedString::from(format!("env-del-{idx}")))
                                    .cursor_pointer()
                                    .px(px(7.0))
                                    .py(px(2.0))
                                    .rounded(px(4.0))
                                    .bg(to_hsla(p.danger_tint))
                                    .text_size(hermes_theme::ui_px(10.0))
                                    .text_color(to_hsla(p.text_danger))
                                    .on_click(cx.listener(move |this, _, _win, _cx| {
                                        let _ = this.cmd_tx.send(AppCommand::DeleteEnvVar {
                                            profile: prof_del.clone(),
                                            key: key_del.clone(),
                                        });
                                    }))
                                    .child("Remove"),
                            )
                        }),
                )
        }));

    div()
        .flex()
        .flex_col()
        .gap(px(14.0))
        .when_some(view.state.settings_notice.clone(), |d, note| {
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
        })
        .child(endpoints_card)
        .child(env_card)
}

pub fn render_backup_import_tab(
    view: &HermesAppView,
    _window: &mut Window,
    cx: &mut Context<HermesAppView>,
) -> gpui::Div {
    let p = &view.state.palette;
    let hover = to_hsla(p.surface_hover);
    let profile = view.state.active_profile.clone();
    let active_sid = view.state.active_session_id().map(ToString::to_string);

    let prof_exp = profile.clone();
    let prof_imp = profile.clone();
    let prof_pack = profile.clone();

    div()
        .flex()
        .flex_col()
        .gap(px(14.0))
        .when_some(view.state.backup_notice.clone(), |d, note| {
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
        })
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
                        .text_size(hermes_theme::ui_px(TYPE_BODY))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("Session export & import"),
                )
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(hermes_theme::ui_px(11.0))
                        .text_color(to_hsla(p.text_tertiary))
                        .child(match &active_sid {
                            Some(sid) => format!("Active session: {sid} (profile: {profile})"),
                            None => format!("No active session selected (profile: {profile})"),
                        }),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .gap(px(8.0))
                        .child(
                            div()
                                .id("bk-export-btn")
                                .cursor_pointer()
                                .px(px(12.0))
                                .py(px(6.0))
                                .rounded(px(5.0))
                                .bg(to_hsla(p.surface_brand))
                                .text_size(hermes_theme::ui_px(TYPE_META))
                                .text_color(to_hsla(p.text_on_brand))
                                .on_click(cx.listener(move |this, _, _win, cx| {
                                    let Some(sid) = active_sid.clone() else {
                                        this.state.backup_notice =
                                            Some("Open a chat session to export it.".to_string());
                                        cx.notify();
                                        return;
                                    };
                                    this.prompt_export_session(prof_exp.clone(), sid, cx);
                                }))
                                .child("Export active chat…"),
                        )
                        .child(
                            div()
                                .id("bk-import-btn")
                                .cursor_pointer()
                                .px(px(12.0))
                                .py(px(6.0))
                                .rounded(px(5.0))
                                .bg(to_hsla(p.surface_keycap))
                                .text_size(hermes_theme::ui_px(TYPE_META))
                                .text_color(to_hsla(p.text_primary))
                                .hover(move |s| s.bg(hover))
                                .on_click(cx.listener(move |this, _, _win, cx| {
                                    this.prompt_import_session(prof_imp.clone(), cx);
                                }))
                                .child("Import session JSON…"),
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
                        .text_size(hermes_theme::ui_px(TYPE_BODY))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("Profile backup pack"),
                )
                .child(
                    div()
                        .text_size(hermes_theme::ui_px(TYPE_META))
                        .text_color(to_hsla(p.text_secondary))
                        .child(
                            "Packs this profile's config and state into the gateway's backup folder without modifying live data.",
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .child(
                            div()
                                .id("bk-pack-btn")
                                .cursor_pointer()
                                .px(px(12.0))
                                .py(px(6.0))
                                .rounded(px(5.0))
                                .bg(to_hsla(p.surface_selected))
                                .text_size(hermes_theme::ui_px(TYPE_META))
                                .text_color(to_hsla(p.text_primary))
                                .hover(move |s| s.bg(hover))
                                .on_click(cx.listener(move |this, _, _win, _cx| {
                                    let _ = this.cmd_tx.send(AppCommand::PackProfileBackup {
                                        profile: prof_pack.clone(),
                                    });
                                }))
                                .child("Pack profile backup"),
                        ),
                ),
        )
        .child({
            let prof_list = profile.clone();
            let prof_res = profile.clone();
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
                                .child("Restore from backup archive"),
                        )
                        .child(
                            div()
                                .id("bk-list-btn")
                                .cursor_pointer()
                                .px(px(8.0))
                                .py(px(3.0))
                                .rounded(px(4.0))
                                .bg(to_hsla(p.surface_keycap))
                                .text_size(hermes_theme::ui_px(11.0))
                                .text_color(to_hsla(p.text_secondary))
                                .on_click(cx.listener(move |this, _, _win, _cx| {
                                    let _ = this.cmd_tx.send(AppCommand::FetchBackupArchives {
                                        profile: prof_list.clone(),
                                    });
                                }))
                                .child("Refresh"),
                        ),
                )
                .when(view.state.backup_archives.is_empty(), |d| {
                    d.child(
                        div()
                            .text_size(hermes_theme::ui_px(TYPE_META))
                            .text_color(to_hsla(p.text_tertiary))
                            .child("No backup archives listed. Click Refresh to check."),
                    )
                })
                .children(
                    view.state
                        .backup_archives
                        .iter()
                        .enumerate()
                        .map(|(ai, item)| {
                            let archive = item
                                .as_str()
                                .or_else(|| {
                                    item.get("archive")
                                        .or_else(|| item.get("name"))
                                        .or_else(|| item.get("path"))
                                        .and_then(Value::as_str)
                                })
                                .unwrap_or("")
                                .to_string();
                            let confirming = view.state.backup_confirm_restore.as_deref()
                                == Some(archive.as_str());
                            let arc_c = archive.clone();
                            let prof_c = prof_res.clone();
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .justify_between()
                                .gap(px(8.0))
                                .px(px(8.0))
                                .py(px(5.0))
                                .rounded(px(5.0))
                                .bg(to_hsla(p.canvas))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .font_family(FONT_MONO)
                                        .text_size(hermes_theme::ui_px(11.0))
                                        .text_color(to_hsla(p.text_primary))
                                        .child(archive),
                                )
                                .child(
                                    div()
                                        .id(SharedString::from(format!("bk-rest-{ai}")))
                                        .cursor_pointer()
                                        .px(px(8.0))
                                        .py(px(3.0))
                                        .rounded(px(4.0))
                                        .bg(to_hsla(if confirming {
                                            p.danger_tint
                                        } else {
                                            p.surface_keycap
                                        }))
                                        .text_size(hermes_theme::ui_px(10.0))
                                        .text_color(to_hsla(if confirming {
                                            p.text_danger
                                        } else {
                                            p.text_secondary
                                        }))
                                        .on_click(cx.listener(move |this, _, _win, cx| {
                                            if !confirming {
                                                this.state.backup_confirm_restore =
                                                    Some(arc_c.clone());
                                                cx.notify();
                                                return;
                                            }
                                            this.state.backup_confirm_restore = None;
                                            let _ = this.cmd_tx.send(
                                                AppCommand::RestoreProfileBackup {
                                                    profile: prof_c.clone(),
                                                    archive: arc_c.clone(),
                                                },
                                            );
                                            cx.notify();
                                        }))
                                        .child(if confirming { "Confirm?" } else { "Restore" }),
                                )
                        }),
                )
        })
}

pub fn render_memory_learning_tab(
    view: &HermesAppView,
    window: &mut Window,
    cx: &mut Context<HermesAppView>,
) -> gpui::Div {
    let p = &view.state.palette;
    let hover = to_hsla(p.surface_hover);
    let profile = view.state.active_profile.clone();
    let prof_ref = profile.clone();
    let prof_cur = profile.clone();
    let cur_paused = view
        .state
        .curator_data
        .as_ref()
        .and_then(|v| v.get("paused").and_then(Value::as_bool))
        .unwrap_or(false);
    let mem_summary = view
        .state
        .memory_data
        .as_ref()
        .map(|v| serde_json::to_string_pretty(v).unwrap_or_default())
        .map(|s| s.chars().take(600).collect::<String>())
        .unwrap_or_else(|| "Click Refresh to load memory status.".to_string());

    let mut root = div()
        .flex()
        .flex_col()
        .gap(px(14.0))
        .when_some(view.state.memory_notice.clone(), |d, msg| {
            d.child(
                div()
                    .text_size(hermes_theme::ui_px(TYPE_META))
                    .text_color(to_hsla(p.text_brand))
                    .child(msg),
            )
        })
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
                        .justify_between()
                        .items_center()
                        .child(
                            div()
                                .text_size(hermes_theme::ui_px(TYPE_BODY))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child("Memory"),
                        )
                        .child(
                            div()
                                .id("mem-refresh")
                                .cursor_pointer()
                                .px(px(8.0))
                                .py(px(4.0))
                                .rounded(px(5.0))
                                .bg(to_hsla(p.surface_keycap))
                                .text_size(hermes_theme::ui_px(TYPE_META))
                                .hover(move |s| s.bg(hover))
                                .on_click(cx.listener(move |this, _, _win, _cx| {
                                    let _ = this.cmd_tx.send(AppCommand::FetchMemoryLearning {
                                        profile: prof_ref.clone(),
                                    });
                                }))
                                .child("Refresh"),
                        ),
                )
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(hermes_theme::ui_px(11.0))
                        .text_color(to_hsla(p.text_secondary))
                        .child(mem_summary),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .flex_wrap()
                        .gap(px(6.0))
                        .children(
                            [
                                ("Reset MEMORY.md", "memory"),
                                ("Reset USER.md", "user"),
                                ("Reset All", "all"),
                            ]
                            .into_iter()
                            .map(|(lbl, target)| {
                                let pr = profile.clone();
                                div()
                                    .id(SharedString::from(format!("mem-rst-{target}")))
                                    .cursor_pointer()
                                    .px(px(8.0))
                                    .py(px(4.0))
                                    .rounded(px(5.0))
                                    .bg(to_hsla(p.danger_tint))
                                    .text_size(hermes_theme::ui_px(11.0))
                                    .text_color(to_hsla(p.text_danger))
                                    .on_click(cx.listener(move |this, _, _win, _cx| {
                                        let _ = this.cmd_tx.send(AppCommand::ResetMemory {
                                            profile: pr.clone(),
                                            target: target.to_string(),
                                        });
                                    }))
                                    .child(lbl)
                            }),
                        ),
                ),
        )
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
                        .text_size(hermes_theme::ui_px(TYPE_BODY))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(format!(
                            "Curator ({})",
                            if cur_paused { "Paused" } else { "Active" }
                        )),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .gap(px(6.0))
                        .child({
                            let pr = profile.clone();
                            div()
                                .id("cur-toggle")
                                .cursor_pointer()
                                .px(px(10.0))
                                .py(px(4.0))
                                .rounded(px(5.0))
                                .bg(to_hsla(p.surface_keycap))
                                .text_size(hermes_theme::ui_px(TYPE_META))
                                .on_click(cx.listener(move |this, _, _win, _cx| {
                                    let _ = this.cmd_tx.send(AppCommand::SetCuratorPaused {
                                        profile: pr.clone(),
                                        paused: !cur_paused,
                                    });
                                }))
                                .child(if cur_paused { "Resume" } else { "Pause" })
                        })
                        .child(
                            div()
                                .id("cur-run")
                                .cursor_pointer()
                                .px(px(10.0))
                                .py(px(4.0))
                                .rounded(px(5.0))
                                .bg(to_hsla(p.surface_brand))
                                .text_size(hermes_theme::ui_px(TYPE_META))
                                .text_color(to_hsla(p.text_on_brand))
                                .on_click(cx.listener(move |this, _, _win, _cx| {
                                    let _ = this.cmd_tx.send(AppCommand::RunCuratorNow {
                                        profile: prof_cur.clone(),
                                    });
                                }))
                                .child("Run now"),
                        ),
                ),
        );

    if let Some((nid, label, _)) = view.state.selected_learning_node.clone() {
        let fh = view.learning_node_input.read(cx).focus_handle.clone();
        let foc = fh.is_focused(window);
        let p_save = profile.clone();
        let id_save = nid.clone();
        let p_del = profile.clone();
        let id_del = nid;
        root = root.child(
            div()
                .flex()
                .flex_col()
                .gap(px(8.0))
                .p(px(14.0))
                .rounded(px(8.0))
                .bg(to_hsla(p.surface_machine))
                .border_1()
                .border_color(to_hsla(p.stroke_brand))
                .child(
                    div()
                        .text_size(hermes_theme::ui_px(TYPE_META))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(format!("Edit node: {label}")),
                )
                .child(
                    div()
                        .id("ln-editor")
                        .p(px(8.0))
                        .rounded(px(6.0))
                        .bg(to_hsla(p.surface_keycap))
                        .track_focus(&fh)
                        .on_key_down(cx.listener(|this, ev, win, cx| {
                            this.learning_node_input
                                .update(cx, |i, cx| i.handle_key_down(ev, win, cx));
                        }))
                        .child(crate::primitives::TextInput::interactive_box(
                            &view.learning_node_input,
                            p,
                            foc,
                            cx,
                        )),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .gap(px(6.0))
                        .child(
                            div()
                                .id("ln-save")
                                .cursor_pointer()
                                .px(px(10.0))
                                .py(px(4.0))
                                .rounded(px(5.0))
                                .bg(to_hsla(p.surface_brand))
                                .text_size(hermes_theme::ui_px(TYPE_META))
                                .text_color(to_hsla(p.text_on_brand))
                                .on_click(cx.listener(move |this, _, _win, cx| {
                                    let txt = this.learning_node_input.read(cx).text.clone();
                                    let _ = this.cmd_tx.send(AppCommand::SaveLearningNode {
                                        profile: p_save.clone(),
                                        id: id_save.clone(),
                                        content: txt,
                                    });
                                }))
                                .child("Save"),
                        )
                        .child(
                            div()
                                .id("ln-del")
                                .cursor_pointer()
                                .px(px(10.0))
                                .py(px(4.0))
                                .rounded(px(5.0))
                                .bg(to_hsla(p.danger_tint))
                                .text_size(hermes_theme::ui_px(TYPE_META))
                                .text_color(to_hsla(p.text_danger))
                                .on_click(cx.listener(move |this, _, _win, cx| {
                                    this.state.selected_learning_node = None;
                                    let _ = this.cmd_tx.send(AppCommand::DeleteLearningNode {
                                        profile: p_del.clone(),
                                        id: id_del.clone(),
                                    });
                                    cx.notify();
                                }))
                                .child("Delete"),
                        ),
                ),
        );
    }

    if let Some(nodes) = view
        .state
        .learning_graph
        .as_ref()
        .and_then(|g| g.get("nodes").and_then(Value::as_array))
        && !nodes.is_empty()
    {
        let mut nlist = div()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .p(px(12.0))
            .rounded(px(8.0))
            .bg(to_hsla(p.surface_machine))
            .child(
                div()
                    .text_size(hermes_theme::ui_px(TYPE_META))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(format!("Learning graph ({} nodes)", nodes.len())),
            );
        for (i, n) in nodes.iter().take(40).enumerate() {
            let id = n
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let label = n
                .get("label")
                .or_else(|| n.get("name"))
                .and_then(Value::as_str)
                .unwrap_or(&id)
                .to_string();
            let kind = n
                .get("kind")
                .and_then(Value::as_str)
                .unwrap_or("node")
                .to_string();
            let pr = profile.clone();
            let id_click = id.clone();
            nlist = nlist.child(
                div()
                    .id(SharedString::from(format!("ln-row-{i}")))
                    .cursor_pointer()
                    .flex()
                    .flex_row()
                    .justify_between()
                    .px(px(8.0))
                    .py(px(4.0))
                    .rounded(px(4.0))
                    .hover(move |s| s.bg(hover))
                    .on_click(cx.listener(move |this, _, _win, _cx| {
                        let _ = this.cmd_tx.send(AppCommand::FetchLearningNode {
                            profile: pr.clone(),
                            id: id_click.clone(),
                        });
                    }))
                    .text_size(hermes_theme::ui_px(TYPE_META))
                    .child(label)
                    .child(
                        div()
                            .font_family(FONT_MONO)
                            .text_size(hermes_theme::ui_px(10.0))
                            .text_color(to_hsla(p.text_tertiary))
                            .child(kind),
                    ),
            );
        }
        root = root.child(nlist);
    }

    root
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_fallback_models_supports_strings_and_objects() {
        let cfg = json!({
            "fallback_model": [
                "openrouter/deepseek-v3",
                { "provider": "anthropic", "model": "claude-sonnet-4" },
                { "model": "gpt-4o" },
                "  "
            ]
        });
        assert_eq!(
            parse_fallback_models(Some(&cfg)),
            vec![
                "openrouter/deepseek-v3".to_string(),
                "anthropic/claude-sonnet-4".to_string(),
                "gpt-4o".to_string()
            ]
        );
        let nested = json!({ "model": { "fallbacks": ["openai/gpt-5"] } });
        assert_eq!(
            parse_fallback_models(Some(&nested)),
            vec!["openai/gpt-5".to_string()]
        );
    }

    #[test]
    fn parse_env_rows_sorts_set_first_and_filters_safely() {
        let data = json!({
            "ZEBRA_KEY": { "is_set": false, "redacted_value": "", "category": "custom", "description": "Unset var", "is_password": true },
            "BETA_KEY": { "is_set": true, "redacted_value": "sk-•••1234", "category": "provider", "description": "Beta API key", "is_password": true },
            "ALPHA_KEY": { "is_set": true, "redacted_value": "•••", "category": "provider", "description": "Alpha token", "is_password": true }
        });
        let all = parse_env_rows(Some(&data), "");
        assert_eq!(
            all.iter().map(|r| r.key.as_str()).collect::<Vec<_>>(),
            vec!["ALPHA_KEY", "BETA_KEY", "ZEBRA_KEY"]
        );
        assert_eq!(all[1].redacted_value, "sk-•••1234");
        let filtered = parse_env_rows(Some(&data), "beta");
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].key, "BETA_KEY");

        let eps = json!({
            "endpoints": [
                { "id": "vllm", "name": "Local vLLM", "base_url": "http://127.0.0.1:8000/v1", "model": "qwen2.5", "api_key_preview": "${VLLM_KEY}", "is_current": true }
            ]
        });
        let parsed = parse_custom_endpoints(Some(&eps));
        assert_eq!(parsed.len(), 1);
        assert!(parsed[0].is_current);
        assert_eq!(parsed[0].api_key_preview.as_deref(), Some("${VLLM_KEY}"));
    }
}
