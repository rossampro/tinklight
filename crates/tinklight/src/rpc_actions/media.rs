use hermes_gateway::{GatewayWsClient, GatewayWsError};
use hermes_host::log_line;
use hermes_protocol::encode_base64;
use hermes_ui::{AppCommand, GatewayUiUpdate};
use serde_json::{Value, json};
use tokio::sync::mpsc;

use super::RpcCtx;
use crate::supervisor::sniff_image_mime;

pub(super) async fn dispatch(cmd: AppCommand, ctx: &RpcCtx<'_>) {
    let client = ctx.client;
    let http_client = ctx.http_client;
    let img_http = ctx.img_http;
    let active_endpoint = ctx.active_endpoint;
    let ui_tx = ctx.ui_tx;
    let tray_slot = ctx.tray_slot;
    match cmd {
            AppCommand::NotifyDesktop {
                title,
                body,
                profile,
                session_id,
            } => {
                if let Some(tray) = tray_slot.get() {
                    tray.notify_for_session(
                        &title,
                        &body,
                        profile.as_deref(),
                        session_id.as_deref(),
                    );
                }
            }
            AppCommand::PopOutSession {
                profile,
                session_id,
            } => {
                if let Ok(exe) = std::env::current_exe() {
                    let mut cmd = std::process::Command::new(exe);
                    cmd.args([
                        "--popout",
                        "--profile",
                        &profile,
                        "--session",
                        &session_id,
                    ]);
                    if let Err(e) = cmd.spawn() {
                        log_line("WARN", &format!("failed to spawn pop-out window: {e}"));
                    }
                }
            }
            AppCommand::FetchRemoteImage { url } => {
                if let Err(e) = hermes_host::validate_external_url(&url) {
                    log_line("WARN", &format!("blocked remote image URL: {e}"));
                    return;
                }
                let Some(http) = img_http.clone() else {
                    return;
                };
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    const MAX_BYTES: usize = 8 * 1024 * 1024;
                    let Ok(resp) = http.get(&url).send().await else {
                        return;
                    };
                    if !resp.status().is_success() {
                        return;
                    }
                    let header_mime = resp
                        .headers()
                        .get(reqwest::header::CONTENT_TYPE)
                        .and_then(|v| v.to_str().ok())
                        .and_then(|s| s.split(';').next())
                        .map(|s| s.trim().to_ascii_lowercase());
                    if let Some(len) = resp.content_length()
                        && len > MAX_BYTES as u64
                    {
                        return;
                    }
                    let mut resp = resp;
                    let mut body = Vec::new();
                    while let Ok(Some(chunk)) = resp.chunk().await {
                        if body.len().saturating_add(chunk.len()) > MAX_BYTES {
                            return;
                        }
                        body.extend_from_slice(&chunk);
                    }
                    if body.is_empty() {
                        return;
                    }
                    let mime = header_mime
                        .filter(|m| m.starts_with("image/"))
                        .or_else(|| sniff_image_mime(&body).map(ToString::to_string));
                    if let Some(mime) = mime {
                        let _ = tx.send(GatewayUiUpdate::RemoteImageLoaded {
                            url,
                            mime,
                            bytes: body,
                        });
                    }
                });
            }
            AppCommand::FetchVoiceStatus { profile } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let Some(ep) = ep_slot.lock().await.clone() else {
                        return;
                    };
                    let voice_config = http
                        .get_json(&ep, Some(&profile), "/api/audio/voice-config")
                        .await
                        .ok();
                    let live_status = http
                        .get_json(&ep, Some(&profile), "/api/audio/voice-live/status")
                        .await
                        .ok();
                    let elevenlabs_voices = http
                        .get_json(&ep, Some(&profile), "/api/audio/elevenlabs/voices")
                        .await
                        .ok()
                        .and_then(|v| v.get("voices").and_then(Value::as_array).cloned())
                        .unwrap_or_default();
                    let gemini_models = http
                        .get_json(&ep, Some(&profile), "/api/audio/voice-live/gemini/models")
                        .await
                        .ok()
                        .and_then(|v| v.get("models").and_then(Value::as_array).cloned())
                        .unwrap_or_default();
                    let _ = tx.send(GatewayUiUpdate::VoiceStatusData {
                        voice_config,
                        live_status,
                        elevenlabs_voices,
                        gemini_models,
                    });
                });
            }
            AppCommand::SetVoiceChatMode { profile, mode } => {
                let cl = client.clone();
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let msg = match cl
                        .call_raw(
                            "config.set",
                            json!({
                                "key": "voice.voice_chat_mode",
                                "value": mode,
                                "profile": profile,
                            }),
                            10_000,
                        )
                        .await
                    {
                        Ok(_) => format!("Voice mode set to '{mode}'."),
                        Err(e) => format!("Failed setting voice mode: {e}"),
                    };
                    let _ = tx.send(GatewayUiUpdate::VoiceNotice(msg));
                    if let Some(ep) = ep_slot.lock().await.clone() {
                        let live_status = http
                            .get_json(&ep, Some(&profile), "/api/audio/voice-live/status")
                            .await
                            .ok();
                        let _ = tx.send(GatewayUiUpdate::VoiceStatusData {
                            voice_config: None,
                            live_status,
                            elevenlabs_voices: Vec::new(),
                            gemini_models: Vec::new(),
                        });
                    }
                });
            }
            AppCommand::SetVoiceTtsLease { profile, active } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                tokio::spawn(async move {
                    if let Some(ep) = ep_slot.lock().await.clone() {
                        let _ = http
                            .post_json(
                                &ep,
                                Some(&profile),
                                "/api/audio/tts-lease",
                                json!({ "lease": "desktop-rs", "active": active }),
                            )
                            .await;
                    }
                });
            }
            AppCommand::SetVoiceSttLease { profile, active } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                tokio::spawn(async move {
                    if let Some(ep) = ep_slot.lock().await.clone() {
                        let _ = http
                            .post_json(
                                &ep,
                                Some(&profile),
                                "/api/audio/stt-lease",
                                json!({ "lease": "desktop-rs", "active": active }),
                            )
                            .await;
                    }
                });
            }
            AppCommand::TranscribeAudioWav {
                profile,
                wav_bytes,
                auto_send,
            } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let Some(ep) = ep_slot.lock().await.clone() else {
                        return;
                    };
                    let b64 = encode_base64(&wav_bytes);
                    let data_url = format!("data:audio/wav;base64,{b64}");
                    match http
                        .post_json(
                            &ep,
                            Some(&profile),
                            "/api/audio/transcribe",
                            json!({
                                "data_url": data_url,
                                "mime_type": "audio/wav",
                            }),
                        )
                        .await
                    {
                        Ok(val) => {
                            let text = val
                                .get("transcript")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string();
                            let provider = val
                                .get("provider")
                                .and_then(Value::as_str)
                                .map(ToString::to_string);
                            let _ = tx.send(GatewayUiUpdate::VoiceTranscriptReady {
                                text,
                                provider,
                                auto_send,
                            });
                        }
                        Err(e) => {
                            let _ = tx.send(GatewayUiUpdate::VoiceNotice(format!(
                                "Transcription failed: {e}"
                            )));
                        }
                    }
                });
            }
            AppCommand::SpeakText { profile, text } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let Some(ep) = ep_slot.lock().await.clone() else {
                        let _ = tx.send(GatewayUiUpdate::VoiceSpeaking(false));
                        return;
                    };
                    match http
                        .post_json(
                            &ep,
                            Some(&profile),
                            "/api/audio/speak",
                            json!({ "text": text }),
                        )
                        .await
                    {
                        Ok(val) => {
                            let data_url = val
                                .get("data_url")
                                .and_then(Value::as_str)
                                .unwrap_or("");
                            let mime = val
                                .get("mime_type")
                                .and_then(Value::as_str)
                                .unwrap_or("audio/mpeg");
                            let ext = if mime.contains("wav") {
                                "wav"
                            } else if mime.contains("ogg") || mime.contains("opus") {
                                "ogg"
                            } else {
                                "mp3"
                            };
                            if let Some((_, b64)) = data_url.split_once(";base64,")
                                && let Some(bytes) = hermes_protocol::decode_base64(b64)
                            {
                                let tx_done = tx.clone();
                                let on_done = Box::new(move || {
                                    let _ = tx_done.send(GatewayUiUpdate::VoiceSpeaking(false));
                                });
                                if let Err(e) = hermes_host::play_audio_bytes_with_done(
                                    bytes,
                                    ext.to_string(),
                                    Some(on_done),
                                ) {
                                    let _ = tx.send(GatewayUiUpdate::VoiceNotice(format!(
                                        "Playback failed: {e}"
                                    )));
                                    let _ = tx.send(GatewayUiUpdate::VoiceSpeaking(false));
                                }
                            } else {
                                let _ = tx.send(GatewayUiUpdate::VoiceSpeaking(false));
                            }
                        }
                        Err(e) => {
                            let _ = tx.send(GatewayUiUpdate::VoiceNotice(format!(
                                "TTS failed: {e}"
                            )));
                            let _ = tx.send(GatewayUiUpdate::VoiceSpeaking(false));
                        }
                    }
                });
            }
            AppCommand::StopAudioPlayback => {
                hermes_host::stop_audio_playback();
                let _ = ui_tx.send(GatewayUiUpdate::VoiceSpeaking(false));
            }
            AppCommand::FetchScreenStatus { profile } => {
                let cl = client.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    fetch_screen_status(&cl, &profile, &tx).await;
                });
            }
            AppCommand::FetchScreenThumbnail { profile } => {
                let cl = client.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    fetch_screen_thumbnail(&cl, &profile, &tx).await;
                });
            }
            AppCommand::StartBotScreen { profile } => {
                let cl = client.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    match cl
                        .call_raw("display.start", json!({ "profile": profile }), 30_000)
                        .await
                    {
                        Ok(_) => fetch_screen_status(&cl, &profile, &tx).await,
                        Err(e) => {
                            let _ = tx.send(GatewayUiUpdate::ScreenStatusData {
                                profile,
                                status: None,
                                unavailable: false,
                                error: Some(format!("Failed starting screen: {e}")),
                            });
                        }
                    }
                });
            }
            AppCommand::StopBotScreen { profile, force } => {
                let cl = client.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    if let Err(e) = cl
                        .call_raw(
                            "display.stop",
                            json!({ "profile": profile, "force": force }),
                            20_000,
                        )
                        .await
                    {
                        let _ = tx.send(GatewayUiUpdate::ScreenLeaseViewer {
                            profile: profile.clone(),
                            viewer_id: None,
                            notice: Some(format!("Could not stop screen: {e}")),
                        });
                    }
                    fetch_screen_status(&cl, &profile, &tx).await;
                });
            }
            AppCommand::AcquireScreenLease { profile } => {
                let cl = client.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    match cl
                        .call_raw("display.observe", json!({ "profile": profile }), 15_000)
                        .await
                    {
                        Ok(obs) => {
                            let vid = obs
                                .get("viewer_id")
                                .and_then(Value::as_str)
                                .map(ToString::to_string);
                            if let Some(ref v) = vid {
                                let _ = cl
                                    .call_raw(
                                        "display.lease.acquire",
                                        json!({ "profile": profile, "viewer_id": v }),
                                        15_000,
                                    )
                                    .await;
                            }
                            let _ = tx.send(GatewayUiUpdate::ScreenLeaseViewer {
                                profile: profile.clone(),
                                viewer_id: vid,
                                notice: Some("Control lease acquired.".to_string()),
                            });
                            fetch_screen_status(&cl, &profile, &tx).await;
                        }
                        Err(e) => {
                            let _ = tx.send(GatewayUiUpdate::ScreenLeaseViewer {
                                profile,
                                viewer_id: None,
                                notice: Some(format!("Take over failed: {e}")),
                            });
                        }
                    }
                });
            }
            AppCommand::ReleaseScreenLease { profile, viewer_id } => {
                let cl = client.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let _ = cl
                        .call_raw(
                            "display.lease.release",
                            json!({ "profile": profile, "viewer_id": viewer_id }),
                            15_000,
                        )
                        .await;
                    let _ = tx.send(GatewayUiUpdate::ScreenLeaseViewer {
                        profile: profile.clone(),
                        viewer_id: None,
                        notice: Some("Control handed back to bot.".to_string()),
                    });
                    fetch_screen_status(&cl, &profile, &tx).await;
                });
            }
        _ => {}
    }
}

async fn fetch_screen_status(
    client: &GatewayWsClient,
    profile: &str,
    ui_tx: &mpsc::UnboundedSender<GatewayUiUpdate>,
) {
    match client
        .call_raw("display.status", json!({ "profile": profile }), 15_000)
        .await
    {
        Ok(val) => {
            let running = val.get("running").and_then(Value::as_bool).unwrap_or(false);
            let _ = ui_tx.send(GatewayUiUpdate::ScreenStatusData {
                profile: profile.to_string(),
                status: Some(val),
                unavailable: false,
                error: None,
            });
            if running {
                fetch_screen_thumbnail(client, profile, ui_tx).await;
            }
        }
        Err(GatewayWsError::Rpc(ref err)) if err.code == Some(-32601) => {
            let _ = ui_tx.send(GatewayUiUpdate::ScreenStatusData {
                profile: profile.to_string(),
                status: None,
                unavailable: true,
                error: None,
            });
        }
        Err(e) => {
            let _ = ui_tx.send(GatewayUiUpdate::ScreenStatusData {
                profile: profile.to_string(),
                status: None,
                unavailable: false,
                error: Some(format!("Screen status error: {e}")),
            });
        }
    }
}

async fn fetch_screen_thumbnail(
    client: &GatewayWsClient,
    profile: &str,
    ui_tx: &mpsc::UnboundedSender<GatewayUiUpdate>,
) {
    if let Ok(val) = client
        .call_raw("display.thumbnail", json!({ "profile": profile }), 15_000)
        .await
    {
        let suppressed = val
            .get("suppressed")
            .and_then(Value::as_str)
            .map(ToString::to_string);
        let bytes = val
            .get("data_url")
            .and_then(Value::as_str)
            .and_then(|u| u.split_once(";base64,"))
            .and_then(|(_, b64)| hermes_protocol::decode_base64(b64));
        let _ = ui_tx.send(GatewayUiUpdate::ScreenThumbnailBytes {
            profile: profile.to_string(),
            bytes,
            suppressed,
        });
    }
}

