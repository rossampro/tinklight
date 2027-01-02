use gpui::{Context, FontWeight, SharedString, Window, div, prelude::*, px};
use hermes_theme::{FONT_MONO, TYPE_BODY, TYPE_META, to_hsla};
use serde_json::Value;

use crate::app_view::HermesAppView;
use crate::bridge::AppCommand;

pub const VOICE_CHAT_MODES: &[(&str, &str)] = &[
    ("auto", "Auto"),
    ("chained", "Voice Chat (Chained)"),
    ("gpt-live", "GPT-Live"),
    ("grok-live", "Grok Voice"),
    ("gemini-live", "Gemini Live"),
    ("elevenlabs-live", "ElevenLabs"),
];

pub fn voice_mode_display_label(mode: &str) -> &'static str {
    let norm = mode.trim().to_ascii_lowercase().replace('_', "-");
    match norm.as_str() {
        "auto" => "Auto",
        "chained" | "classic" => "Voice Chat",
        "gpt-live" | "gptlive" | "live" | "openai" => "GPT-Live",
        "grok-live" | "groklive" | "grok-voice" | "grok" | "xai" => "Grok Voice",
        "gemini-live" | "geminilive" | "gemini" => "Gemini Live",
        "elevenlabs-live" | "elevenlabs" | "elevenlabslive" => "ElevenLabs",
        _ => "Voice Chat",
    }
}

pub fn build_gpt_live_history(messages: &[crate::state::ChatMessage]) -> Vec<Value> {
    use crate::state::MessageRole;
    const MAX_MESSAGES: usize = 24;
    const MAX_CHARS: usize = 6_000;

    let mut budget = MAX_CHARS;
    let mut out = Vec::new();
    for msg in messages.iter().rev() {
        if out.len() >= MAX_MESSAGES {
            break;
        }
        let (role, content_type) = match msg.role {
            MessageRole::User => ("user", "input_text"),
            MessageRole::Assistant => ("assistant", "output_text"),
            _ => continue,
        };
        let text = msg.text.trim();
        if text.is_empty() {
            continue;
        }
        let char_len = text.chars().count();
        if char_len > budget {
            continue;
        }
        budget -= char_len;
        out.push(serde_json::json!({
            "type": "message",
            "role": role,
            "content": [{ "type": content_type, "text": text }],
        }));
    }
    out.reverse();
    out
}

pub fn resolve_voice_chat_summary(status: Option<&Value>) -> (String, String, Vec<LiveEngineRow>) {
    let (selected, rows) = parse_live_voice_engines(status);
    let resolved = status
        .and_then(|v| v.get("mode"))
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .map(ToString::to_string)
        .unwrap_or_else(|| selected.clone());
    (selected, resolved, rows)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveEngineRow {
    pub id: String,
    pub label: String,
    pub ready: bool,
    pub reason: String,
}

pub fn parse_live_voice_engines(status: Option<&Value>) -> (String, Vec<LiveEngineRow>) {
    let Some(v) = status else {
        return ("auto".to_string(), Vec::new());
    };
    let selected = v
        .get("selected")
        .or_else(|| v.get("mode"))
        .and_then(Value::as_str)
        .unwrap_or("auto")
        .to_string();
    let mut rows = Vec::new();
    if let Some(arr) = v.get("engines").and_then(Value::as_array) {
        for eng in arr {
            let Some(id) = eng.get("id").or_else(|| eng.get("engine")).and_then(Value::as_str)
            else {
                continue;
            };
            rows.push(LiveEngineRow {
                id: id.to_string(),
                label: eng
                    .get("label")
                    .or_else(|| eng.get("name"))
                    .and_then(Value::as_str)
                    .unwrap_or(id)
                    .to_string(),
                ready: eng
                    .get("ready")
                    .or_else(|| eng.get("available"))
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                reason: eng
                    .get("reason")
                    .or_else(|| eng.get("detail"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
            });
        }
    } else if let Some(map) = v.get("engines").and_then(Value::as_object) {
        for (id, eng) in map {
            rows.push(LiveEngineRow {
                id: id.clone(),
                label: eng
                    .get("label")
                    .and_then(Value::as_str)
                    .unwrap_or(id)
                    .to_string(),
                ready: eng
                    .get("ready")
                    .or_else(|| eng.get("available"))
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                reason: eng
                    .get("reason")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
            });
        }
    }
    (selected, rows)
}

pub fn render_voice_tab(
    view: &HermesAppView,
    _window: &mut Window,
    cx: &mut Context<HermesAppView>,
) -> gpui::Div {
    let p = &view.state.palette;
    let hover = to_hsla(p.surface_hover);
    let profile = view.state.active_profile.clone();

    let stt_mode = view
        .state
        .voice_config
        .as_ref()
        .and_then(|v| v.get("stt"))
        .and_then(|s| s.get("mode"))
        .and_then(Value::as_str)
        .unwrap_or("relay");
    let stt_prov = view
        .state
        .voice_config
        .as_ref()
        .and_then(|v| v.get("stt"))
        .and_then(|s| s.get("provider"))
        .and_then(Value::as_str)
        .unwrap_or("gateway default");
    let tts_mode = view
        .state
        .voice_config
        .as_ref()
        .and_then(|v| v.get("tts"))
        .and_then(|s| s.get("mode"))
        .and_then(Value::as_str)
        .unwrap_or("relay");
    let tts_prov = view
        .state
        .voice_config
        .as_ref()
        .and_then(|v| v.get("tts"))
        .and_then(|s| s.get("provider"))
        .and_then(Value::as_str)
        .unwrap_or("gateway default");

    let (selected_mode, engines) = parse_live_voice_engines(view.state.voice_live_status.as_ref());
    let auto_speak = view.state.voice_auto_speak;
    let hands_free = view.state.voice_hands_free;
    let prof_test = profile.clone();

    div()
        .flex()
        .flex_col()
        .gap(px(14.0))
        .when_some(view.state.voice_notice.clone(), |d, note| {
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
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_size(hermes_theme::ui_px(TYPE_BODY))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child("STT & TTS (native Win32 audio)"),
                        )
                        .child(
                            div()
                                .id("voice-refresh")
                                .cursor_pointer()
                                .px(px(8.0))
                                .py(px(3.0))
                                .rounded(px(4.0))
                                .bg(to_hsla(p.surface_keycap))
                                .text_size(hermes_theme::ui_px(TYPE_META))
                                .hover(move |s| s.bg(hover))
                                .on_click(cx.listener(|this, _, _win, _cx| {
                                    let _ = this.cmd_tx.send(AppCommand::FetchVoiceStatus {
                                        profile: this.state.active_profile.clone(),
                                    });
                                }))
                                .child("Refresh"),
                        ),
                )
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(hermes_theme::ui_px(11.0))
                        .text_color(to_hsla(p.text_tertiary))
                        .child(format!(
                            "STT: {stt_prov} ({stt_mode}) · TTS: {tts_prov} ({tts_mode})"
                        )),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .flex_wrap()
                        .items_center()
                        .gap(px(5.0))
                        .child(
                            div()
                                .text_size(hermes_theme::ui_px(11.0))
                                .text_color(to_hsla(p.text_tertiary))
                                .child("STT provider:"),
                        )
                        .children(["openai", "local", "groq", "deepgram"].into_iter().map(|sp| {
                            let active = stt_prov.eq_ignore_ascii_case(sp);
                            let prof_sp = profile.clone();
                            div()
                                .id(SharedString::from(format!("voice-stt-{sp}")))
                                .cursor_pointer()
                                .px(px(8.0))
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
                                .on_click(cx.listener(move |this, _, _win, _cx| {
                                    let _ = this.cmd_tx.send(AppCommand::UpdateConfigPatch {
                                        profile: prof_sp.clone(),
                                        patch: serde_json::json!({ "stt": { "provider": sp } }),
                                    });
                                    let _ = this.cmd_tx.send(AppCommand::FetchVoiceStatus {
                                        profile: prof_sp.clone(),
                                    });
                                }))
                                .child(sp)
                        })),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .flex_wrap()
                        .items_center()
                        .gap(px(5.0))
                        .child(
                            div()
                                .text_size(hermes_theme::ui_px(11.0))
                                .text_color(to_hsla(p.text_tertiary))
                                .child("TTS provider:"),
                        )
                        .children(["openai", "elevenlabs", "edge"].into_iter().map(|tp| {
                            let active = tts_prov.eq_ignore_ascii_case(tp);
                            let prof_tp = profile.clone();
                            div()
                                .id(SharedString::from(format!("voice-tts-{tp}")))
                                .cursor_pointer()
                                .px(px(8.0))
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
                                .on_click(cx.listener(move |this, _, _win, _cx| {
                                    let _ = this.cmd_tx.send(AppCommand::UpdateConfigPatch {
                                        profile: prof_tp.clone(),
                                        patch: serde_json::json!({ "tts": { "provider": tp } }),
                                    });
                                    let _ = this.cmd_tx.send(AppCommand::FetchVoiceStatus {
                                        profile: prof_tp.clone(),
                                    });
                                }))
                                .child(tp)
                        })),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .flex_wrap()
                        .items_center()
                        .gap(px(5.0))
                        .child(
                            div()
                                .text_size(hermes_theme::ui_px(11.0))
                                .text_color(to_hsla(p.text_tertiary))
                                .child("TTS voice:"),
                        )
                        .children(
                            ["alloy", "ash", "coral", "nova", "onyx", "sage", "shimmer"]
                                .into_iter()
                                .map(|vc| {
                                    let cur_voice = view
                                        .state
                                        .voice_config
                                        .as_ref()
                                        .and_then(|v| v.get("tts"))
                                        .and_then(|t| t.get("voice"))
                                        .and_then(Value::as_str)
                                        .unwrap_or("");
                                    let active = cur_voice.eq_ignore_ascii_case(vc);
                                    let prof_vc = profile.clone();
                                    div()
                                        .id(SharedString::from(format!("voice-vc-{vc}")))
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
                                            p.text_secondary
                                        }))
                                        .on_click(cx.listener(move |this, _, _win, _cx| {
                                            let _ =
                                                this.cmd_tx.send(AppCommand::UpdateConfigPatch {
                                                    profile: prof_vc.clone(),
                                                    patch: serde_json::json!({ "tts": { "voice": vc } }),
                                                });
                                            let _ = this.cmd_tx.send(AppCommand::FetchVoiceStatus {
                                                profile: prof_vc.clone(),
                                            });
                                        }))
                                        .child(vc)
                                }),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .flex_wrap()
                        .gap(px(8.0))
                        .child(
                            div()
                                .id("voice-autospeak")
                                .cursor_pointer()
                                .px(px(10.0))
                                .py(px(5.0))
                                .rounded(px(5.0))
                                .bg(to_hsla(if auto_speak {
                                    p.surface_brand
                                } else {
                                    p.surface_keycap
                                }))
                                .text_size(hermes_theme::ui_px(TYPE_META))
                                .text_color(to_hsla(if auto_speak {
                                    p.text_on_brand
                                } else {
                                    p.text_secondary
                                }))
                                .on_click(cx.listener(|this, _, _win, cx| {
                                    this.toggle_auto_speak(cx);
                                }))
                                .child(if auto_speak {
                                    "Auto-speak: On"
                                } else {
                                    "Auto-speak: Off"
                                }),
                        )
                        .child(
                            div()
                                .id("voice-handsfree")
                                .cursor_pointer()
                                .px(px(10.0))
                                .py(px(5.0))
                                .rounded(px(5.0))
                                .bg(to_hsla(if hands_free {
                                    p.surface_brand
                                } else {
                                    p.surface_keycap
                                }))
                                .text_size(hermes_theme::ui_px(TYPE_META))
                                .text_color(to_hsla(if hands_free {
                                    p.text_on_brand
                                } else {
                                    p.text_secondary
                                }))
                                .on_click(cx.listener(|this, _, _win, cx| {
                                    this.state.voice_hands_free = !this.state.voice_hands_free;
                                    cx.notify();
                                }))
                                .child(if hands_free {
                                    "Hands-free loop: On"
                                } else {
                                    "Hands-free loop: Off"
                                }),
                        )
                        .child(
                            div()
                                .id("voice-test-tts")
                                .cursor_pointer()
                                .px(px(10.0))
                                .py(px(5.0))
                                .rounded(px(5.0))
                                .bg(to_hsla(p.surface_selected))
                                .text_size(hermes_theme::ui_px(TYPE_META))
                                .text_color(to_hsla(p.text_primary))
                                .on_click(cx.listener(move |this, _, _win, cx| {
                                    this.speak_message(
                                        format!("Hermes voice is ready on profile {prof_test}."),
                                        cx,
                                    );
                                }))
                                .child("Test TTS"),
                        )
                        .child(
                            div()
                                .id("voice-stop-tts")
                                .cursor_pointer()
                                .px(px(10.0))
                                .py(px(5.0))
                                .rounded(px(5.0))
                                .bg(to_hsla(p.danger_tint))
                                .text_size(hermes_theme::ui_px(TYPE_META))
                                .text_color(to_hsla(p.text_danger))
                                .on_click(cx.listener(|this, _, _win, cx| {
                                    this.stop_speaking(cx);
                                }))
                                .child("Stop playback"),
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
                                .text_size(hermes_theme::ui_px(TYPE_BODY))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child("Live Voice engine mode"),
                        )
                        .child({
                            let prof_wk = profile.clone();
                            let lv_active =
                                view.state.voice_call_active || view.state.live_voice_active;
                            let wake_on = view
                                .state
                                .config_data
                                .as_ref()
                                .and_then(|c| c.get("voice"))
                                .and_then(|v| v.get("wake_word"))
                                .and_then(|w| w.get("enabled"))
                                .and_then(Value::as_bool)
                                .unwrap_or(false);
                            div()
                                .flex()
                                .flex_row()
                                .gap(px(6.0))
                                .child(
                                    div()
                                        .id("voice-wake-toggle")
                                        .cursor_pointer()
                                        .px(px(8.0))
                                        .py(px(3.0))
                                        .rounded(px(4.0))
                                        .bg(to_hsla(if wake_on {
                                            p.surface_brand_selected
                                        } else {
                                            p.surface_keycap
                                        }))
                                        .text_size(hermes_theme::ui_px(10.0))
                                        .text_color(to_hsla(if wake_on {
                                            p.text_brand
                                        } else {
                                            p.text_secondary
                                        }))
                                        .on_click(cx.listener(move |this, _, _win, _cx| {
                                            let _ = this.cmd_tx.send(
                                                AppCommand::UpdateConfigPatch {
                                                    profile: prof_wk.clone(),
                                                    patch: serde_json::json!({
                                                        "voice": { "wake_word": { "enabled": !wake_on } }
                                                    }),
                                                },
                                            );
                                        }))
                                        .child(if wake_on {
                                            "Wake word: On"
                                        } else {
                                            "Wake word: Off"
                                        }),
                                )
                                .child(
                                    div()
                                        .id("voice-live-toggle")
                                        .cursor_pointer()
                                        .px(px(9.0))
                                        .py(px(3.0))
                                        .rounded(px(4.0))
                                        .bg(to_hsla(if lv_active {
                                            p.danger_tint
                                        } else {
                                            p.surface_brand
                                        }))
                                        .text_size(hermes_theme::ui_px(10.0))
                                        .text_color(to_hsla(if lv_active {
                                            p.text_danger
                                        } else {
                                            p.text_on_brand
                                        }))
                                        .on_click(cx.listener(move |this, _, _win, cx| {
                                            if lv_active {
                                                this.stop_voice_call(cx);
                                            } else {
                                                this.start_voice_call(cx);
                                            }
                                        }))
                                        .child(if lv_active {
                                            "Stop Voice Chat"
                                        } else {
                                            "Start Voice Chat"
                                        }),
                                )
                        }),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .flex_wrap()
                        .gap(px(6.0))
                        .children(
                            VOICE_CHAT_MODES
                            .iter()
                            .copied()
                            .map(|(mode, _label)| {
                                let active = selected_mode == mode;
                                let prof = profile.clone();
                                div()
                                    .id(SharedString::from(format!("voice-mode-{mode}")))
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
                                        let _ = this.cmd_tx.send(AppCommand::SetVoiceChatMode {
                                            profile: prof.clone(),
                                            mode: mode.to_string(),
                                        });
                                    }))
                                    .child(mode)
                            }),
                        ),
                )
                .children(engines.into_iter().map(|eng| {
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
                                .text_size(hermes_theme::ui_px(TYPE_META))
                                .text_color(to_hsla(p.text_primary))
                                .child(eng.label),
                        )
                        .child(
                            div()
                                .font_family(FONT_MONO)
                                .text_size(hermes_theme::ui_px(11.0))
                                .text_color(to_hsla(if eng.ready {
                                    p.status_online
                                } else {
                                    p.text_quaternary
                                }))
                                .child(if eng.ready {
                                    "ready".to_string()
                                } else if eng.reason.is_empty() {
                                    "unavailable".to_string()
                                } else {
                                    eng.reason
                                }),
                        )
                })),
        )
        .when(
            !view.state.voice_elevenlabs.is_empty() || !view.state.voice_gemini_models.is_empty(),
            |d| {
                d.child(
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
                                .child("Available voices & live models"),
                        )
                        .when(!view.state.voice_elevenlabs.is_empty(), |d| {
                            let names: Vec<String> = view
                                .state
                                .voice_elevenlabs
                                .iter()
                                .take(8)
                                .filter_map(|v| {
                                    v.get("label")
                                        .or_else(|| v.get("name"))
                                        .and_then(Value::as_str)
                                        .map(ToString::to_string)
                                })
                                .collect();
                            d.child(
                                div()
                                    .text_size(hermes_theme::ui_px(11.0))
                                    .text_color(to_hsla(p.text_tertiary))
                                    .child(format!("ElevenLabs: {}", names.join(", "))),
                            )
                        })
                        .when(!view.state.voice_gemini_models.is_empty(), |d| {
                            let names: Vec<String> = view
                                .state
                                .voice_gemini_models
                                .iter()
                                .take(8)
                                .filter_map(|v| {
                                    v.as_str()
                                        .or_else(|| v.get("id").and_then(Value::as_str))
                                        .or_else(|| v.get("name").and_then(Value::as_str))
                                        .map(ToString::to_string)
                                })
                                .collect();
                            d.child(
                                div()
                                    .text_size(hermes_theme::ui_px(11.0))
                                    .text_color(to_hsla(p.text_tertiary))
                                    .child(format!("Gemini Live: {}", names.join(", "))),
                            )
                        }),
                )
            },
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parse_live_voice_engines_supports_array_and_map() {
        let arr_val = json!({
            "selected": "gemini_live",
            "engines": [
                { "id": "gemini_live", "label": "Gemini Live", "ready": true },
                { "id": "gpt_live", "label": "GPT Live", "ready": false, "reason": "no key" }
            ]
        });
        let (sel, rows) = parse_live_voice_engines(Some(&arr_val));
        assert_eq!(sel, "gemini_live");
        assert_eq!(rows.len(), 2);
        assert!(rows[0].ready);
        assert_eq!(rows[1].reason, "no key");

        let map_val = json!({
            "mode": "classic",
            "engines": { "classic": { "label": "Classic", "available": true } }
        });
        let (sel2, rows2) = parse_live_voice_engines(Some(&map_val));
        assert_eq!(sel2, "classic");
        assert_eq!(rows2.len(), 1);
        assert!(rows2[0].ready);
    }

    #[test]
    fn resolve_voice_chat_summary_handles_hermes_auto_payload() {
        let val = json!({
            "selected": "auto",
            "mode": "gpt-live",
            "engines": {
                "gpt-live": { "available": true, "reason": null },
                "gemini-live": { "available": false, "reason": "no key" }
            }
        });
        let (selected, resolved, rows) = resolve_voice_chat_summary(Some(&val));
        assert_eq!(selected, "auto");
        assert_eq!(resolved, "gpt-live");
        assert_eq!(rows.len(), 2);
        assert!(rows.iter().any(|r| r.id == "gpt-live" && r.ready));
        assert!(rows.iter().any(|r| r.id == "gemini-live" && !r.ready));
        assert_eq!(voice_mode_display_label("gpt-live"), "GPT-Live");
        assert_eq!(voice_mode_display_label("chained"), "Voice Chat");
    }

    #[test]
    fn build_gpt_live_history_formats_items_and_skips_oversized() {
        use crate::state::{ChatMessage, MessageRole};
        let make = |id: &str, role: MessageRole, text: &str| ChatMessage {
            id: id.to_string(),
            row_id: None,
            role,
            text: text.to_string(),
            notice_title: None,
            notice_expanded: false,
            media_paths: Vec::new(),
            inline_images: Vec::new(),
            thinking: String::new(),
            thinking_expanded: false,
            tools: Vec::new(),
            tools_group_expanded: false,
            streaming: false,
            error: None,
            timestamp: None,
            usage_summary: None,
            reactions: Vec::new(),
            created_at: None,
        };
        let big = "x".repeat(6_001);
        let msgs = vec![
            make("1", MessageRole::User, "Hello"),
            make("2", MessageRole::System, "ignore me"),
            make("3", MessageRole::Assistant, "Hi there!"),
            make("4", MessageRole::User, &big),
            make("5", MessageRole::Assistant, "   "),
            make("6", MessageRole::User, "How are you?"),
        ];
        let history = build_gpt_live_history(&msgs);
        assert_eq!(history.len(), 3);
        assert_eq!(
            history[0],
            json!({
                "type": "message",
                "role": "user",
                "content": [{ "type": "input_text", "text": "Hello" }],
            })
        );
        assert_eq!(
            history[1],
            json!({
                "type": "message",
                "role": "assistant",
                "content": [{ "type": "output_text", "text": "Hi there!" }],
            })
        );
        assert_eq!(
            history[2],
            json!({
                "type": "message",
                "role": "user",
                "content": [{ "type": "input_text", "text": "How are you?" }],
            })
        );
    }
}
