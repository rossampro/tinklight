//! Pure-Rust GPT-Live full-duplex WebRTC engine powered by `str0m` (Sans-I/O WebRTC,
//! `rust-crypto` DTLS/SRTP) and `rusty-opus` (pure-Rust SIMD Opus encoder/decoder).

use std::io::ErrorKind;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use hermes_host::{LiveDuplexAudio, log_line};
use hermes_protocol::GatewayEndpoint;
use rusty_opus::{Application, OpusDecoder, OpusEncoder};
use serde_json::{Value, json};
use str0m::change::SdpAnswer;
use str0m::media::{Direction, Frequency, MediaKind, MediaTime};
use str0m::net::{Protocol, Receive};
use str0m::{Candidate, Event, Input, Output, Rtc};

use crate::http::GatewayHttpClient;

const SAMPLE_RATE: i32 = 48_000;
const FRAME_SAMPLES: usize = 960; // 20ms at 48 kHz mono
const FRAMELESS_APPEND_MAX_BYTES: usize = 500;
const MAX_TRANSCRIPT_CHARS: usize = 4_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LiveWireProtocol {
    Live,
    FramelessBidi,
}

impl LiveWireProtocol {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Live => "live",
            Self::FramelessBidi => "frameless_bidi",
        }
    }
}

pub fn parse_wire_protocol(val: Option<&str>) -> LiveWireProtocol {
    match val {
        Some("frameless_bidi") => LiveWireProtocol::FramelessBidi,
        _ => LiveWireProtocol::Live,
    }
}

/// Split UTF-8 text into char-boundary-safe chunks of at most `max_bytes`.
pub fn chunk_utf8(text: &str, max_bytes: usize) -> Vec<String> {
    if text.is_empty() {
        return Vec::new();
    }
    let limit = max_bytes.max(1);
    let mut chunks = Vec::new();
    let mut current = String::new();
    for ch in text.chars() {
        let len = ch.len_utf8();
        if !current.is_empty() && current.len() + len > limit {
            chunks.push(std::mem::take(&mut current));
        }
        current.push(ch);
    }
    if !current.is_empty() {
        chunks.push(current);
    }
    chunks
}

/// Translate a Live-API client event into the active wire dialect (`live` or `frameless_bidi`).
pub fn encode_client_event(protocol: LiveWireProtocol, event: Value) -> Vec<Value> {
    if protocol == LiveWireProtocol::Live {
        return vec![event];
    }
    let Some(obj) = event.as_object() else {
        return vec![event];
    };
    let ev_type = obj.get("type").and_then(Value::as_str).unwrap_or("");
    let channel = match ev_type {
        "session.commentary.append" => Some("speakable"),
        "session.instructions.append" | "session.thinking.append" => Some("commentary"),
        _ => None,
    };
    if let Some(ch) = channel {
        let content = obj.get("content").and_then(Value::as_str).unwrap_or("");
        let delegation_id = obj
            .get("delegation_id")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty());
        let event_id = obj.get("event_id").and_then(Value::as_str);
        return chunk_utf8(content, FRAMELESS_APPEND_MAX_BYTES)
            .into_iter()
            .enumerate()
            .map(|(idx, piece)| {
                let mut out = serde_json::Map::new();
                if let Some(eid) = event_id {
                    let id = if idx == 0 {
                        eid.to_string()
                    } else {
                        format!("{eid}_{idx}")
                    };
                    out.insert("event_id".to_string(), Value::String(id));
                }
                if let Some(did) = delegation_id {
                    out.insert(
                        "delegation_item_id".to_string(),
                        Value::String(did.to_string()),
                    );
                    out.insert(
                        "type".to_string(),
                        Value::String("delegation.context.append".to_string()),
                    );
                } else {
                    out.insert(
                        "type".to_string(),
                        Value::String("session.context.append".to_string()),
                    );
                }
                out.insert("channel".to_string(), Value::String(ch.to_string()));
                out.insert(
                    "content".to_string(),
                    json!([{ "type": "input_text", "text": piece }]),
                );
                Value::Object(out)
            })
            .collect();
    }

    let renamed = match ev_type {
        "session.input_audio.mute" => Some("input_audio.pause"),
        "session.input_audio.unmute" => Some("input_audio.resume"),
        _ => None,
    };
    if let Some(next_type) = renamed {
        let mut copy = obj.clone();
        copy.insert("type".to_string(), Value::String(next_type.to_string()));
        return vec![Value::Object(copy)];
    }

    vec![event]
}

/// Normalize a server event from either `live` or `frameless_bidi` into the Live-API shape.
pub fn decode_server_event(event: Value) -> Value {
    let ev_type = event.get("type").and_then(Value::as_str).unwrap_or("");
    match ev_type {
        "delegation.created" => {
            let item = event.get("item").unwrap_or(&Value::Null);
            let is_client = item.get("type").and_then(Value::as_str) == Some("delegation")
                && item.get("target").and_then(Value::as_str) == Some("client");
            let id = item.get("id").and_then(Value::as_str);
            if is_client && let Some(id) = id {
                json!({
                    "type": "session.delegation.created",
                    "delegation": { "id": id, "target": "client", "type": "delegation" }
                })
            } else {
                json!({ "type": "delegation.ignored" })
            }
        }
        "input_transcript.added" => {
            let text = event
                .get("item")
                .and_then(|i| i.get("text"))
                .and_then(Value::as_str)
                .unwrap_or("");
            json!({
                "type": "session.input_transcript.delta",
                "delta": text,
                "start_ms": event.get("start_ms").cloned().unwrap_or(Value::Null),
                "end_ms": event.get("end_ms").cloned().unwrap_or(Value::Null),
            })
        }
        "output_transcript.added" => {
            let text = event
                .get("item")
                .and_then(|i| i.get("text"))
                .and_then(Value::as_str)
                .unwrap_or("");
            json!({
                "type": "session.output_transcript.delta",
                "delta": text,
                "start_ms": event.get("start_ms").cloned().unwrap_or(Value::Null),
                "end_ms": event.get("end_ms").cloned().unwrap_or(Value::Null),
            })
        }
        _ => event,
    }
}

pub enum GptLiveCommand {
    Speak {
        delegation_id: Option<String>,
        text: String,
    },
    Think {
        delegation_id: Option<String>,
        text: String,
    },
    SetMuted(bool),
    FlushAudio,
    Close,
}

#[derive(Debug, Clone)]
pub enum GptLiveEvent {
    Connected {
        protocol: LiveWireProtocol,
        session_id: Option<String>,
        auth_fallback: Option<String>,
    },
    Level {
        mic: f32,
        speaker: f32,
        speaking: bool,
    },
    Transcript {
        speaker: String,
        delta: String,
    },
    Delegation {
        delegation_id: String,
        prompt: String,
        voice_context: String,
    },
    Error(String),
    Closed(String),
}

pub struct GptLiveHandle {
    cmd_tx: mpsc::SyncSender<GptLiveCommand>,
    stop_flag: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

impl GptLiveHandle {
    pub fn send(&self, cmd: GptLiveCommand) {
        let _ = self.cmd_tx.try_send(cmd);
    }

    pub fn close(&mut self) {
        let _ = self.cmd_tx.try_send(GptLiveCommand::Close);
        self.stop_flag.store(true, Ordering::Release);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }

    /// Perform WebRTC SDP offer/answer exchange via Hermes Gateway, open 48kHz full-duplex
    /// audio, and spawn the Sans-I/O `str0m` + `rusty-opus` engine thread.
    pub async fn start(
        http: Arc<GatewayHttpClient>,
        endpoint: GatewayEndpoint,
        profile: String,
        history: Vec<Value>,
        on_event: impl Fn(GptLiveEvent) + Send + 'static,
    ) -> Result<Self, String> {
        let local_ip = discover_local_ip();
        let socket = UdpSocket::bind("0.0.0.0:0")
            .map_err(|e| format!("Could not bind UDP socket for WebRTC: {e}"))?;
        let local_port = socket
            .local_addr()
            .map_err(|e| format!("Could not read UDP local address: {e}"))?
            .port();
        let local_candidate_addr = SocketAddr::new(local_ip, local_port);

        let mut rtc = Rtc::builder()
            .clear_codecs()
            .enable_opus(true, false)
            .build(Instant::now());
        let cand = Candidate::host(local_candidate_addr, "udp")
            .map_err(|e| format!("Invalid local ICE candidate: {e}"))?;
        rtc.add_local_candidate(cand);

        let mut change = rtc.sdp_api();
        let audio_mid = change.add_media(MediaKind::Audio, Direction::SendRecv, None, None, None);
        let dc_id = change.add_channel("oai-events".to_string());
        let (offer, pending) = change
            .apply()
            .ok_or_else(|| "Failed to create WebRTC SDP offer".to_string())?;
        let offer_sdp = normalize_sdp_crlf(&offer.to_sdp_string());

        log_line(
            "INFO",
            &format!(
                "gpt-live: starting session profile={profile} history_items={} local_cand={local_candidate_addr}",
                history.len()
            ),
        );

        let resp = http
            .post_json(
                &endpoint,
                Some(&profile),
                "/api/audio/voice-live/session",
                json!({
                    "engine": "gpt-live",
                    "sdp": offer_sdp,
                    "history": history,
                }),
            )
            .await
            .map_err(|e| {
                let msg = e.to_string();
                log_line("WARN", &format!("gpt-live: session request failed: {msg}"));
                msg
            })?;

        let release_id = resp
            .get("release_id")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let answer_sdp = resp
            .get("transport")
            .and_then(|t| t.get("sdp"))
            .and_then(Value::as_str)
            .ok_or_else(|| {
                if let Some(rid) = release_id.clone() {
                    spawn_release(http.clone(), endpoint.clone(), profile.clone(), rid);
                }
                "GPT-Live session reply missing transport.sdp".to_string()
            })?;
        let protocol = parse_wire_protocol(resp.get("protocol").and_then(Value::as_str));
        let greeting = resp
            .get("greeting")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let session_id = resp
            .get("session")
            .and_then(|s| s.get("id"))
            .and_then(Value::as_str)
            .map(ToString::to_string);
        let auth_fallback = resp
            .get("auth_fallback")
            .and_then(|f| f.get("detail"))
            .and_then(Value::as_str)
            .map(ToString::to_string);

        log_line(
            "INFO",
            &format!(
                "gpt-live: session negotiated protocol={} session_id={:?} has_release={}",
                protocol.as_str(),
                session_id,
                release_id.is_some()
            ),
        );

        let answer = SdpAnswer::from_sdp_string(answer_sdp).map_err(|e| {
            if let Some(rid) = release_id.clone() {
                spawn_release(http.clone(), endpoint.clone(), profile.clone(), rid);
            }
            let msg = format!("Invalid SDP answer from GPT-Live: {e}");
            log_line("WARN", &format!("gpt-live: {msg}"));
            msg
        })?;
        rtc.sdp_api().accept_answer(pending, answer).map_err(|e| {
            if let Some(rid) = release_id.clone() {
                spawn_release(http.clone(), endpoint.clone(), profile.clone(), rid);
            }
            let msg = format!("Failed applying GPT-Live SDP answer: {e}");
            log_line("WARN", &format!("gpt-live: {msg}"));
            msg
        })?;

        let (audio, mic_rx) = match LiveDuplexAudio::start() {
            Ok(pair) => pair,
            Err(e) => {
                log_line("WARN", &format!("gpt-live: audio init failed: {e}"));
                if let Some(rid) = release_id {
                    spawn_release(http, endpoint, profile, rid);
                }
                return Err(e);
            }
        };

        let mut encoder = OpusEncoder::new(SAMPLE_RATE, 1, Application::Voip)
            .map_err(|e| format!("Failed initializing Opus encoder: {e}"))?;
        encoder.bitrate_bps = 32_000;
        let mut decoder = OpusDecoder::new(SAMPLE_RATE, 1)
            .map_err(|e| format!("Failed initializing Opus decoder: {e}"))?;

        let (cmd_tx, cmd_rx) = mpsc::sync_channel::<GptLiveCommand>(64);
        let stop_flag = Arc::new(AtomicBool::new(false));
        let stop_bg = stop_flag.clone();
        let rt_handle = tokio::runtime::Handle::try_current().ok();

        let worker = thread::Builder::new()
            .name("tinklight-gpt-live".to_string())
            .spawn(move || {
                let mut audio = audio;
                let mut buf = vec![0u8; 2048];
                let mut enc_out = [0u8; 1500];
                let mut enc_in = [0.0f32; FRAME_SAMPLES];
                let mut dec_out = [0.0f32; 5760];
                let mut rtp_ts: u64 = 0;
                let mut muted = false;
                let mut channel_open = false;
                let mut greeting_sent = false;
                let mut seq: u64 = 0;
                let mut rolling_transcript = String::new();
                let mut last_user_utterance = String::new();
                let started_at = Instant::now();
                let mut connected_emitted = false;
                let mut last_level_at = Instant::now();
                let close_reason: String;

                let mut next_id = |prefix: &str| {
                    seq += 1;
                    format!("{prefix}_{seq}")
                };

                let emit_connected = |flag: &mut bool| {
                    if !*flag {
                        *flag = true;
                        on_event(GptLiveEvent::Connected {
                            protocol,
                            session_id: session_id.clone(),
                            auth_fallback: auth_fallback.clone(),
                        });
                    }
                };

                'outer: loop {
                    if stop_bg.load(Ordering::Acquire) {
                        close_reason = "closed".to_string();
                        break;
                    }
                    if !connected_emitted && started_at.elapsed() >= Duration::from_secs(20) {
                        log_line("WARN", "gpt-live: WebRTC connect timed out after 20s");
                        close_reason = "webrtc_connect_timeout".to_string();
                        break;
                    }

                    // Drain str0m outputs until Timeout.
                    let timeout = loop {
                        match rtc.poll_output() {
                            Ok(Output::Timeout(t)) => break t,
                            Ok(Output::Transmit(tx)) => {
                                let _ = socket.send_to(&tx.contents, tx.destination);
                            }
                            Ok(Output::Event(ev)) => match ev {
                                Event::ChannelOpen(id, label) => {
                                    if id == dc_id || label == "oai-events" {
                                        log_line(
                                            "INFO",
                                            &format!("gpt-live: data channel open ({label})"),
                                        );
                                        channel_open = true;
                                        emit_connected(&mut connected_emitted);
                                        if !greeting_sent
                                            && let Some(ref greet) = greeting
                                        {
                                            greeting_sent = true;
                                            let msg = json!({
                                                "type": "session.commentary.append",
                                                "delegation_id": Value::Null,
                                                "event_id": next_id("greet"),
                                                "content": greet,
                                            });
                                            if let Some(mut ch) = rtc.channel(dc_id) {
                                                for frame in encode_client_event(protocol, msg) {
                                                    let _ = ch.write(false, frame.to_string().as_bytes());
                                                }
                                            }
                                        }
                                    }
                                }
                                Event::ChannelClose(id) if id == dc_id => {
                                    close_reason = "channel_closed".to_string();
                                    break 'outer;
                                }
                                Event::ChannelData(data) => {
                                    let Ok(raw_str) = std::str::from_utf8(&data.data) else {
                                        continue;
                                    };
                                    let Ok(parsed) = serde_json::from_str::<Value>(raw_str) else {
                                        continue;
                                    };
                                    let norm = decode_server_event(parsed);
                                    let ev_type = norm
                                        .get("type")
                                        .and_then(Value::as_str)
                                        .unwrap_or("");
                                    match ev_type {
                                        "session.started" => {
                                            if !greeting_sent
                                                && let Some(ref greet) = greeting
                                                && channel_open
                                            {
                                                greeting_sent = true;
                                                let msg = json!({
                                                    "type": "session.commentary.append",
                                                    "delegation_id": Value::Null,
                                                    "event_id": next_id("greet"),
                                                    "content": greet,
                                                });
                                                if let Some(mut ch) = rtc.channel(dc_id) {
                                                    for frame in encode_client_event(protocol, msg) {
                                                        let _ = ch.write(false, frame.to_string().as_bytes());
                                                    }
                                                }
                                            }
                                        }
                                        "session.input_transcript.delta" => {
                                            let delta = norm
                                                .get("delta")
                                                .and_then(Value::as_str)
                                                .unwrap_or("");
                                            if !delta.is_empty() {
                                                last_user_utterance.push_str(delta);
                                                append_capped(
                                                    &mut rolling_transcript,
                                                    &format!("User: {delta}"),
                                                );
                                                on_event(GptLiveEvent::Transcript {
                                                    speaker: "user".to_string(),
                                                    delta: delta.to_string(),
                                                });
                                            }
                                        }
                                        "session.output_transcript.delta" => {
                                            let delta = norm
                                                .get("delta")
                                                .and_then(Value::as_str)
                                                .unwrap_or("");
                                            if !delta.is_empty() {
                                                append_capped(
                                                    &mut rolling_transcript,
                                                    &format!("Assistant: {delta}"),
                                                );
                                                on_event(GptLiveEvent::Transcript {
                                                    speaker: "assistant".to_string(),
                                                    delta: delta.to_string(),
                                                });
                                            }
                                        }
                                        "session.delegation.created" => {
                                            if let Some(did) = norm
                                                .get("delegation")
                                                .and_then(|d| d.get("id"))
                                                .and_then(Value::as_str)
                                            {
                                                let prompt = {
                                                    let p = last_user_utterance.trim().to_string();
                                                    last_user_utterance.clear();
                                                    if p.is_empty() {
                                                        rolling_transcript.trim().to_string()
                                                    } else {
                                                        p
                                                    }
                                                };
                                                if !prompt.is_empty() {
                                                    on_event(GptLiveEvent::Delegation {
                                                        delegation_id: did.to_string(),
                                                        prompt,
                                                        voice_context: rolling_transcript.clone(),
                                                    });
                                                }
                                            }
                                        }
                                        "error" => {
                                            let code = norm
                                                .get("error")
                                                .and_then(|e| e.get("code"))
                                                .and_then(Value::as_str)
                                                .unwrap_or("");
                                            if code != "context_injection_incomplete" {
                                                let msg = norm
                                                    .get("error")
                                                    .and_then(|e| e.get("message"))
                                                    .and_then(Value::as_str)
                                                    .unwrap_or("GPT-Live error");
                                                log_line(
                                                    "WARN",
                                                    &format!(
                                                        "gpt-live: channel error code={code}: {msg}"
                                                    ),
                                                );
                                                on_event(GptLiveEvent::Error(msg.to_string()));
                                            }
                                        }
                                        "session.closed" => {
                                            close_reason = norm
                                                .get("reason")
                                                .and_then(Value::as_str)
                                                .unwrap_or("closed")
                                                .to_string();
                                            break 'outer;
                                        }
                                        _ => {}
                                    }
                                }
                                Event::MediaData(md) => {
                                    if let Ok(n) =
                                        decoder.decode(&md.data, dec_out.len(), &mut dec_out)
                                        && n > 0
                                    {
                                        let pcm: Vec<i16> = dec_out[..n]
                                            .iter()
                                            .map(|&s| (s.clamp(-1.0, 1.0) * 32_767.0) as i16)
                                            .collect();
                                        audio.play_samples(pcm);
                                    }
                                }
                                Event::IceConnectionStateChange(state) => {
                                    log_line("INFO", &format!("gpt-live: ICE state -> {state:?}"));
                                    match state {
                                        str0m::IceConnectionState::Connected
                                        | str0m::IceConnectionState::Completed => {
                                            emit_connected(&mut connected_emitted);
                                        }
                                        str0m::IceConnectionState::Disconnected => {
                                            close_reason = "connection_lost".to_string();
                                            break 'outer;
                                        }
                                        _ => {}
                                    }
                                }
                                _ => {}
                            },
                            Err(e) => {
                                log_line("WARN", &format!("gpt-live: webrtc_error: {e}"));
                                close_reason = format!("webrtc_error: {e}");
                                break 'outer;
                            }
                        }
                    };

                    // Process one application command if queued.
                    if let Ok(cmd) = cmd_rx.try_recv() {
                        match cmd {
                            GptLiveCommand::Speak {
                                delegation_id,
                                text,
                            } => {
                                if channel_open && !text.trim().is_empty() {
                                    let msg = json!({
                                        "type": "session.commentary.append",
                                        "delegation_id": delegation_id,
                                        "event_id": next_id("say"),
                                        "content": text,
                                    });
                                    if let Some(mut ch) = rtc.channel(dc_id) {
                                        for frame in encode_client_event(protocol, msg) {
                                            let _ = ch.write(false, frame.to_string().as_bytes());
                                        }
                                    }
                                }
                            }
                            GptLiveCommand::Think {
                                delegation_id,
                                text,
                            } => {
                                if channel_open && !text.trim().is_empty() {
                                    let msg = json!({
                                        "type": "session.thinking.append",
                                        "delegation_id": delegation_id,
                                        "event_id": next_id("think"),
                                        "content": text,
                                    });
                                    if let Some(mut ch) = rtc.channel(dc_id) {
                                        for frame in encode_client_event(protocol, msg) {
                                            let _ = ch.write(false, frame.to_string().as_bytes());
                                        }
                                    }
                                }
                            }
                            GptLiveCommand::SetMuted(m) => {
                                muted = m;
                                if channel_open {
                                    let msg = json!({
                                        "type": if m {
                                            "session.input_audio.mute"
                                        } else {
                                            "session.input_audio.unmute"
                                        },
                                        "event_id": next_id(if m { "mute" } else { "unmute" }),
                                    });
                                    if let Some(mut ch) = rtc.channel(dc_id) {
                                        for frame in encode_client_event(protocol, msg) {
                                            let _ = ch.write(false, frame.to_string().as_bytes());
                                        }
                                    }
                                }
                            }
                            GptLiveCommand::FlushAudio => {
                                audio.flush_playback();
                            }
                            GptLiveCommand::Close => {
                                if channel_open && let Some(mut ch) = rtc.channel(dc_id) {
                                    let _ = ch.write(
                                        false,
                                        json!({ "type": "session.close" }).to_string().as_bytes(),
                                    );
                                }
                                close_reason = "closed".to_string();
                                break 'outer;
                            }
                        }
                        continue;
                    }

                    // Send one captured 20ms mic frame as Opus if available and connected.
                    if rtc.is_connected()
                        && let Ok(pcm) = mic_rx.try_recv()
                    {
                        for (i, slot) in enc_in.iter_mut().enumerate() {
                            *slot = if muted {
                                0.0
                            } else {
                                pcm.get(i).copied().unwrap_or(0) as f32 / 32_768.0
                            };
                        }
                        if let Ok(len) = encoder.encode(&enc_in, FRAME_SAMPLES, &mut enc_out)
                            && len > 0
                            && let Some(writer) = rtc.writer(audio_mid)
                        {
                            let pt = writer.payload_params().next().map(|p| p.pt());
                            if let Some(pt) = pt {
                                let _ = writer.write(
                                    pt,
                                    Instant::now(),
                                    MediaTime::new(rtp_ts, Frequency::FORTY_EIGHT_KHZ),
                                    &enc_out[..len],
                                );
                                rtp_ts = rtp_ts.saturating_add(FRAME_SAMPLES as u64);
                                continue;
                            }
                        }
                    }

                    // Emit level telemetry ~10x/sec.
                    if last_level_at.elapsed() >= Duration::from_millis(100) {
                        last_level_at = Instant::now();
                        let mic = if muted { 0.0 } else { audio.mic_level() };
                        let speaker = audio.speaker_level();
                        on_event(GptLiveEvent::Level {
                            mic,
                            speaker,
                            speaking: speaker > 0.015,
                        });
                    }

                    // Wait for incoming UDP packet or timeout (clamped 1..=15ms for 20ms audio pacing).
                    let wait = timeout
                        .saturating_duration_since(Instant::now())
                        .clamp(Duration::from_millis(1), Duration::from_millis(15));
                    let _ = socket.set_read_timeout(Some(wait));
                    let input = match socket.recv_from(&mut buf) {
                        Ok((n, source)) => {
                            let Ok(contents) = buf[..n].try_into() else {
                                continue;
                            };
                            Input::Receive(
                                Instant::now(),
                                Receive {
                                    proto: Protocol::Udp,
                                    source,
                                    destination: local_candidate_addr,
                                    contents,
                                },
                            )
                        }
                        Err(e) if is_transient_udp_recv_err(e.kind()) => {
                            Input::Timeout(Instant::now())
                        }
                        Err(e) => {
                            log_line("WARN", &format!("gpt-live: udp_error: {e}"));
                            close_reason = format!("udp_error: {e}");
                            break 'outer;
                        }
                    };
                    if let Err(e) = rtc.handle_input(input) {
                        log_line("WARN", &format!("gpt-live: rtc_input_error: {e}"));
                        close_reason = format!("rtc_input_error: {e}");
                        break 'outer;
                    }
                }

                audio.stop();
                log_line("INFO", &format!("gpt-live: worker exiting reason={close_reason}"));
                if let Some(rid) = release_id
                    && let Some(rt) = rt_handle
                {
                    rt.spawn(async move {
                        let _ = http
                            .post_json(
                                &endpoint,
                                Some(&profile),
                                "/api/audio/voice-live/release",
                                json!({ "engine": "gpt-live", "release_id": rid }),
                            )
                            .await;
                    });
                }
                on_event(GptLiveEvent::Closed(close_reason));
            })
            .map_err(|e| format!("Could not spawn GPT-Live engine thread: {e}"))?;

        Ok(Self {
            cmd_tx,
            stop_flag,
            worker: Some(worker),
        })
    }
}

impl Drop for GptLiveHandle {
    fn drop(&mut self) {
        self.close();
    }
}

fn spawn_release(
    http: Arc<GatewayHttpClient>,
    endpoint: GatewayEndpoint,
    profile: String,
    release_id: String,
) {
    if let Ok(rt) = tokio::runtime::Handle::try_current() {
        rt.spawn(async move {
            let _ = http
                .post_json(
                    &endpoint,
                    Some(&profile),
                    "/api/audio/voice-live/release",
                    json!({ "engine": "gpt-live", "release_id": release_id }),
                )
                .await;
        });
    }
}

fn normalize_sdp_crlf(raw: &str) -> String {
    let mut out = raw.replace("\r\n", "\n").replace('\r', "\n");
    if !out.ends_with('\n') {
        out.push('\n');
    }
    out.replace('\n', "\r\n")
}

fn is_transient_udp_recv_err(kind: ErrorKind) -> bool {
    matches!(
        kind,
        ErrorKind::WouldBlock
            | ErrorKind::TimedOut
            | ErrorKind::ConnectionReset
            | ErrorKind::ConnectionRefused
            | ErrorKind::Interrupted
    )
}

fn discover_local_ip() -> IpAddr {
    UdpSocket::bind("0.0.0.0:0")
        .and_then(|s| {
            s.connect("1.1.1.1:80")?;
            s.local_addr()
        })
        .map(|a| a.ip())
        .unwrap_or(IpAddr::V4(Ipv4Addr::LOCALHOST))
}

fn append_capped(buf: &mut String, piece: &str) {
    buf.push_str(piece);
    if buf.len() > MAX_TRANSCRIPT_CHARS {
        let mut cut = buf.len() - MAX_TRANSCRIPT_CHARS;
        while cut < buf.len() && !buf.is_char_boundary(cut) {
            cut += 1;
        }
        buf.drain(..cut);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wire_protocol_encodes_frameless_bidi_chunked_and_renames_mute() {
        let long = "héllo ".repeat(110); // > 500 UTF-8 bytes
        let ev = json!({
            "type": "session.commentary.append",
            "delegation_id": "del_1",
            "event_id": "say_1",
            "content": long,
        });
        let frames = encode_client_event(LiveWireProtocol::FramelessBidi, ev);
        assert!(frames.len() >= 2);
        for f in &frames {
            assert_eq!(f["type"], "delegation.context.append");
            assert_eq!(f["delegation_item_id"], "del_1");
            assert_eq!(f["channel"], "speakable");
            let piece = f["content"][0]["text"].as_str().unwrap();
            assert!(piece.len() <= FRAMELESS_APPEND_MAX_BYTES);
        }
        assert_eq!(frames[0]["event_id"], "say_1");
        assert_eq!(frames[1]["event_id"], "say_1_1");

        let mute = encode_client_event(
            LiveWireProtocol::FramelessBidi,
            json!({ "type": "session.input_audio.mute", "event_id": "m1" }),
        );
        assert_eq!(mute.len(), 1);
        assert_eq!(mute[0]["type"], "input_audio.pause");

        let unmute = encode_client_event(
            LiveWireProtocol::FramelessBidi,
            json!({ "type": "session.input_audio.unmute", "event_id": "m2" }),
        );
        assert_eq!(unmute[0]["type"], "input_audio.resume");
    }

    #[test]
    fn wire_protocol_decodes_delegation_and_transcripts() {
        let d = decode_server_event(json!({
            "type": "delegation.created",
            "item": { "type": "delegation", "target": "client", "id": "d_42" }
        }));
        assert_eq!(d["type"], "session.delegation.created");
        assert_eq!(d["delegation"]["id"], "d_42");

        let ignored = decode_server_event(json!({
            "type": "delegation.created",
            "item": { "type": "delegation", "target": "server", "id": "d_99" }
        }));
        assert_eq!(ignored["type"], "delegation.ignored");

        let tr = decode_server_event(json!({
            "type": "input_transcript.added",
            "item": { "text": "check status" },
            "start_ms": 100,
            "end_ms": 500
        }));
        assert_eq!(tr["type"], "session.input_transcript.delta");
        assert_eq!(tr["delta"], "check status");
    }

    #[test]
    fn str0m_offer_contains_opus_and_oai_events_channel_with_crlf() {
        let mut rtc = Rtc::builder()
            .clear_codecs()
            .enable_opus(true, false)
            .build(Instant::now());
        let addr: SocketAddr = "127.0.0.1:45000".parse().unwrap();
        rtc.add_local_candidate(Candidate::host(addr, "udp").unwrap());
        let mut change = rtc.sdp_api();
        change.add_media(MediaKind::Audio, Direction::SendRecv, None, None, None);
        change.add_channel("oai-events".to_string());
        let (offer, _) = change.apply().expect("offer");
        let sdp = normalize_sdp_crlf(&offer.to_sdp_string());
        assert!(sdp.ends_with("\r\n"));
        assert!(sdp.contains("opus/48000"));
        assert!(sdp.contains("webrtc-datachannel"));
    }

    #[test]
    fn transient_udp_recv_errors_include_windows_conn_reset() {
        assert!(is_transient_udp_recv_err(ErrorKind::WouldBlock));
        assert!(is_transient_udp_recv_err(ErrorKind::TimedOut));
        assert!(is_transient_udp_recv_err(ErrorKind::ConnectionReset));
        assert!(is_transient_udp_recv_err(ErrorKind::ConnectionRefused));
        assert!(is_transient_udp_recv_err(ErrorKind::Interrupted));
        assert!(!is_transient_udp_recv_err(ErrorKind::PermissionDenied));
        assert!(!is_transient_udp_recv_err(ErrorKind::InvalidInput));
    }

    #[test]
    fn rusty_opus_roundtrips_20ms_mono_48k_frame() {
        let mut enc = OpusEncoder::new(SAMPLE_RATE, 1, Application::Voip).unwrap();
        enc.bitrate_bps = 32_000;
        let mut dec = OpusDecoder::new(SAMPLE_RATE, 1).unwrap();
        let input: Vec<f32> = (0..FRAME_SAMPLES)
            .map(|i| (i as f32 * 0.05).sin() * 0.25)
            .collect();
        let mut pkt = [0u8; 1500];
        let n = enc.encode(&input, FRAME_SAMPLES, &mut pkt).unwrap();
        assert!(n > 0);
        let mut out = vec![0.0f32; FRAME_SAMPLES];
        let decoded = dec.decode(&pkt[..n], FRAME_SAMPLES, &mut out).unwrap();
        assert_eq!(decoded, FRAME_SAMPLES);
    }
}
