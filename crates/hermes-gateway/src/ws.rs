use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use futures_util::{SinkExt, StreamExt};
use hermes_protocol::{
    CANONICAL_GATEWAY_PROTOCOL, CANONICAL_TICKET_SUBPROTOCOL_PREFIX, CanonicalClientIdentity,
    ClientCapabilitiesParams, DEFAULT_REQUEST_TIMEOUT_MS, GatewayEvent, GatewayEventEnvelope,
    InboundFrame, JSON_RPC_INTERNAL_ERROR, JSON_RPC_METHOD_NOT_FOUND, RpcErrorPayload,
    RpcReplyFrame, RpcRequestFrame, ServerRequestKind, classify_inbound_frame,
};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use tokio::sync::{Mutex, broadcast, mpsc, oneshot};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use url::Url;

use crate::tickets::Ticket;

const HEARTBEAT_INTERVAL: Duration = Duration::from_secs(20);
const LIVENESS_DEADLINE: Duration = Duration::from_secs(45);
const RECONNECT_BACKOFF_MS: &[u64] = &[1_000, 2_000, 4_000, 8_000, 15_000];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnectionState {
    Idle,
    Connecting,
    Open,
    Reconnecting { attempt: u32, next_retry_ms: u64 },
    Closed,
    Exhausted(String),
}

#[derive(Debug, thiserror::Error)]
pub enum GatewayWsError {
    #[error("invalid websocket URL: {0}")]
    InvalidUrl(String),
    #[error("websocket connect failed: {0}")]
    Connect(String),
    #[error("gateway not connected")]
    NotConnected,
    #[error("RPC error: {0}")]
    Rpc(#[from] RpcErrorPayload),
    #[error("request timed out after {0}ms")]
    Timeout(u64),
    #[error("serialization error: {0}")]
    Serde(#[from] serde_json::Error),
}

/// Idempotent reply handle for an inbound server->client request (`srq-*`).
/// If dropped without calling `respond` or `fail`, automatically answers `-32603`
/// so the Python agent thread never blocks for its 3600s deadline.
pub struct ServerRequestHandle {
    id: String,
    out_tx: mpsc::UnboundedSender<String>,
    answered: AtomicBool,
}

impl std::fmt::Debug for ServerRequestHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ServerRequestHandle")
            .field("id", &self.id)
            .field("answered", &self.answered.load(Ordering::Relaxed))
            .finish()
    }
}

impl ServerRequestHandle {
    pub fn respond(&self, result: Value) -> bool {
        if self.answered.swap(true, Ordering::AcqRel) {
            return false;
        }
        let frame = RpcReplyFrame::ok(&self.id, result);
        if let Ok(text) = serde_json::to_string(&frame) {
            return self.out_tx.send(text).is_ok();
        }
        false
    }

    pub fn disarm(&self) {
        self.answered.store(true, Ordering::Release);
    }

    pub fn fail(&self, code: i64, message: impl Into<String>) -> bool {
        if self.answered.swap(true, Ordering::AcqRel) {
            return false;
        }
        let frame = RpcReplyFrame::err(&self.id, code, message);
        if let Ok(text) = serde_json::to_string(&frame) {
            return self.out_tx.send(text).is_ok();
        }
        false
    }
}

impl Drop for ServerRequestHandle {
    fn drop(&mut self) {
        if !*self.answered.get_mut() {
            let frame = RpcReplyFrame::err(
                &self.id,
                JSON_RPC_INTERNAL_ERROR,
                "server request handler dropped without answering",
            );
            if let Ok(text) = serde_json::to_string(&frame) {
                let _ = self.out_tx.send(text);
            }
        }
    }
}

pub struct InboundServerRequest {
    pub id: String,
    pub method: String,
    pub kind: ServerRequestKind,
    pub handle: Arc<ServerRequestHandle>,
    pub replayed: bool,
}

#[derive(Clone)]
pub struct GatewayWsClient {
    inner: Arc<ClientInner>,
}

type PendingRpc = HashMap<String, oneshot::Sender<Result<Value, RpcErrorPayload>>>;

struct ClientInner {
    out_tx: Mutex<Option<mpsc::UnboundedSender<String>>>,
    pending: Mutex<PendingRpc>,
    seq: AtomicU64,
    last_inbound: Mutex<Option<Instant>>,
    state_tx: broadcast::Sender<ConnectionState>,
    event_tx: broadcast::Sender<GatewayEventEnvelope>,
    srq_tx: Mutex<Option<mpsc::UnboundedSender<InboundServerRequest>>>,
    connected: AtomicBool,
    desktop_local: bool,
}

impl GatewayWsClient {
    pub fn new(desktop_local: bool) -> (Self, broadcast::Receiver<GatewayEventEnvelope>, broadcast::Receiver<ConnectionState>) {
        let (state_tx, state_rx) = broadcast::channel(64);
        let (event_tx, event_rx) = broadcast::channel(512);
        let inner = Arc::new(ClientInner {
            out_tx: Mutex::new(None),
            pending: Mutex::new(HashMap::new()),
            seq: AtomicU64::new(1),
            last_inbound: Mutex::new(None),
            state_tx,
            event_tx,
            srq_tx: Mutex::new(None),
            connected: AtomicBool::new(false),
            desktop_local,
        });
        (Self { inner }, event_rx, state_rx)
    }

    pub fn subscribe_events(&self) -> broadcast::Receiver<GatewayEventEnvelope> {
        self.inner.event_tx.subscribe()
    }

    pub fn subscribe_state(&self) -> broadcast::Receiver<ConnectionState> {
        self.inner.state_tx.subscribe()
    }

    /// Install the channel that receives inbound server->client requests (`approval`, `clarify`, ...).
    /// Without a receiver, requests immediately reply `-32601`.
    pub async fn set_server_request_sender(&self, tx: mpsc::UnboundedSender<InboundServerRequest>) {
        *self.inner.srq_tx.lock().await = Some(tx);
    }

    /// Construct a replayed `InboundServerRequest` from a `session.resume` `open_requests` entry
    /// so unanswered server→client requests (`sudo`, `secret`, `vault.*`, `clarify`, `approval`)
    /// reappear after reconnect or tab switch.
    pub async fn make_replayed_server_request(
        &self,
        id: String,
        method: String,
        params: Value,
    ) -> Option<InboundServerRequest> {
        let out_tx = self.inner.out_tx.lock().await.clone()?;
        let kind = ServerRequestKind::from_wire(&method, params);
        let handle = Arc::new(ServerRequestHandle {
            id: id.clone(),
            out_tx,
            answered: AtomicBool::new(false),
        });
        Some(InboundServerRequest {
            id,
            method,
            kind,
            handle,
            replayed: true,
        })
    }

    pub fn is_connected(&self) -> bool {
        self.inner.connected.load(Ordering::Acquire)
    }

    pub fn backoff_delay_ms(attempt: u32) -> Option<u64> {
        RECONNECT_BACKOFF_MS.get(attempt as usize).copied()
    }

    /// Dial a WebSocket URL once. For local canonical dials, `ticket` is offered strictly via
    /// `Sec-WebSocket-Protocol: hermes-gateway-v1, hermes-gateway-ticket.<ticket>`, NEVER in URL,
    /// and `Origin` is explicitly stripped.
    pub async fn connect_once(
        &self,
        ws_url: &str,
        ticket: Option<&Ticket>,
        bearer_token: Option<&str>,
    ) -> Result<(), GatewayWsError> {
        self.connect_once_with_headers(ws_url, ticket, bearer_token, None)
            .await
    }

    /// Dial a WebSocket URL once with optional extra HTTP headers (e.g. Cloudflare Access proxy headers).
    pub async fn connect_once_with_headers(
        &self,
        ws_url: &str,
        ticket: Option<&Ticket>,
        bearer_token: Option<&str>,
        extra_headers: Option<&HashMap<String, String>>,
    ) -> Result<(), GatewayWsError> {
        let mut parsed = Url::parse(ws_url).map_err(|e| GatewayWsError::InvalidUrl(e.to_string()))?;
        if !matches!(parsed.scheme(), "ws" | "wss") {
            return Err(GatewayWsError::InvalidUrl(format!(
                "expected ws:// or wss://, got {}",
                parsed.scheme()
            )));
        }
        // Strip any stray ticket query param before dialing.
        if ticket.is_some() {
            let kept: Vec<(String, String)> = parsed
                .query_pairs()
                .filter(|(k, _)| k != "ticket")
                .map(|(k, v)| (k.into_owned(), v.into_owned()))
                .collect();
            parsed.set_query(None);
            if !kept.is_empty() {
                let mut q = parsed.query_pairs_mut();
                for (k, v) in kept {
                    q.append_pair(&k, &v);
                }
            }
        }

        let mut req = parsed
            .as_str()
            .into_client_request()
            .map_err(|e| GatewayWsError::InvalidUrl(e.to_string()))?;
        // Never send Origin on native desktop dials.
        req.headers_mut().remove("Origin");
        req.headers_mut().remove("origin");

        if let Some(extras) = extra_headers {
            for (k, v) in extras {
                if let (Ok(name), Ok(val)) = (
                    tokio_tungstenite::tungstenite::http::HeaderName::from_bytes(k.as_bytes()),
                    HeaderValue::from_str(v),
                ) {
                    req.headers_mut().insert(name, val);
                }
            }
        }

        if let Some(t) = ticket {
            let proto = format!(
                "{CANONICAL_GATEWAY_PROTOCOL}, {CANONICAL_TICKET_SUBPROTOCOL_PREFIX}{}",
                t.expose()
            );
            let val = HeaderValue::from_str(&proto)
                .map_err(|e| GatewayWsError::InvalidUrl(format!("bad ticket header: {e}")))?;
            req.headers_mut().insert("Sec-WebSocket-Protocol", val);
        } else if let Some(tok) = bearer_token.filter(|s| !s.is_empty()) {
            let val = HeaderValue::from_str(&format!("Bearer {tok}"))
                .map_err(|e| GatewayWsError::InvalidUrl(format!("bad bearer header: {e}")))?;
            req.headers_mut().insert("Authorization", val);
            let sess_val = HeaderValue::from_str(tok)
                .map_err(|e| GatewayWsError::InvalidUrl(format!("bad session token header: {e}")))?;
            req.headers_mut().insert("X-Hermes-Session-Token", sess_val);
            let proto_val = HeaderValue::from_static(CANONICAL_GATEWAY_PROTOCOL);
            req.headers_mut().insert("Sec-WebSocket-Protocol", proto_val);
        }

        let _ = self.inner.state_tx.send(ConnectionState::Connecting);

        let (ws_stream, _) = tokio_tungstenite::connect_async(req)
            .await
            .map_err(|e| GatewayWsError::Connect(e.to_string()))?;

        let (mut sink, mut stream) = ws_stream.split();
        let (out_tx, mut out_rx) = mpsc::unbounded_channel::<String>();

        *self.inner.out_tx.lock().await = Some(out_tx.clone());
        *self.inner.last_inbound.lock().await = Some(Instant::now());
        self.inner.connected.store(true, Ordering::Release);
        let _ = self.inner.state_tx.send(ConnectionState::Open);

        let inner_writer = self.inner.clone();
        let writer_done = Arc::new(tokio::sync::Notify::new());
        let writer_done_tx = writer_done.clone();
        let writer_handle = tokio::spawn(async move {
            let mut ticker = tokio::time::interval(HEARTBEAT_INTERVAL);
            ticker.tick().await;
            loop {
                tokio::select! {
                    msg = out_rx.recv() => {
                        match msg {
                            Some(text) => {
                                if sink.send(Message::Text(text.into())).await.is_err() {
                                    break;
                                }
                            }
                            None => break,
                        }
                    }
                    _ = ticker.tick() => {
                        let stale = inner_writer.last_inbound.lock().await
                            .is_some_and(|t| t.elapsed() > LIVENESS_DEADLINE);
                        if stale {
                            break;
                        }
                        if sink.send(Message::Ping(Vec::new().into())).await.is_err() {
                            break;
                        }
                    }
                }
            }
            writer_done_tx.notify_one();
        });

        let inner = self.inner.clone();
        let reader_out_tx = out_tx.clone();
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    item = stream.next() => {
                        let Some(item) = item else { break };
                        match item {
                            Ok(Message::Text(text)) => {
                                *inner.last_inbound.lock().await = Some(Instant::now());
                                handle_inbound_text(&inner, &reader_out_tx, &text).await;
                            }
                            Ok(Message::Pong(_)) | Ok(Message::Ping(_)) | Ok(Message::Binary(_)) => {
                                *inner.last_inbound.lock().await = Some(Instant::now());
                            }
                            Ok(Message::Close(_)) | Err(_) => break,
                            Ok(Message::Frame(_)) => {}
                        }
                    }
                    _ = writer_done.notified() => break,
                }
            }

            writer_handle.abort();
            inner.connected.store(false, Ordering::Release);
            *inner.out_tx.lock().await = None;
            let mut pending = inner.pending.lock().await;
            for (_, tx) in pending.drain() {
                let _ = tx.send(Err(RpcErrorPayload {
                    code: None,
                    message: "WebSocket closed".to_string(),
                    data: None,
                }));
            }
            let _ = inner.state_tx.send(ConnectionState::Closed);
        });

        Ok(())
    }

    pub async fn call_typed_raw<P: serde::Serialize>(
        &self,
        method: &str,
        params: &P,
        timeout_ms: u64,
    ) -> Result<Value, GatewayWsError> {
        let payload = serde_json::to_value(params)?;
        self.call_raw(method, payload, timeout_ms).await
    }

    pub async fn call_raw(
        &self,
        method: &str,
        params: Value,
        timeout_ms: u64,
    ) -> Result<Value, GatewayWsError> {
        let out_tx = self
            .inner
            .out_tx
            .lock()
            .await
            .clone()
            .ok_or(GatewayWsError::NotConnected)?;
        let id = format!("r{}", self.inner.seq.fetch_add(1, Ordering::Relaxed));
        let frame = RpcRequestFrame::new(&id, method, params);
        let text = serde_json::to_string(&frame)?;

        let (tx, rx) = oneshot::channel();
        self.inner.pending.lock().await.insert(id.clone(), tx);

        if out_tx.send(text).is_err() {
            self.inner.pending.lock().await.remove(&id);
            return Err(GatewayWsError::NotConnected);
        }

        let res = tokio::time::timeout(Duration::from_millis(timeout_ms), rx).await;
        match res {
            Ok(Ok(Ok(val))) => Ok(val),
            Ok(Ok(Err(err))) => Err(GatewayWsError::Rpc(err)),
            Ok(Err(_)) => Err(GatewayWsError::NotConnected),
            Err(_) => {
                self.inner.pending.lock().await.remove(&id);
                Err(GatewayWsError::Timeout(timeout_ms))
            }
        }
    }

    pub async fn call<P: Serialize, R: DeserializeOwned>(
        &self,
        method: &str,
        params: &P,
    ) -> Result<R, GatewayWsError> {
        self.call_with_timeout(method, params, DEFAULT_REQUEST_TIMEOUT_MS)
            .await
    }

    pub async fn call_with_timeout<P: Serialize, R: DeserializeOwned>(
        &self,
        method: &str,
        params: &P,
        timeout_ms: u64,
    ) -> Result<R, GatewayWsError> {
        let raw_params = serde_json::to_value(params)?;
        let raw_result = self.call_raw(method, raw_params, timeout_ms).await?;
        Ok(serde_json::from_value(raw_result)?)
    }

    pub async fn close(&self) {
        self.inner.connected.store(false, Ordering::Release);
        *self.inner.out_tx.lock().await = None;
    }
}

async fn handle_inbound_text(
    inner: &Arc<ClientInner>,
    out_tx: &mpsc::UnboundedSender<String>,
    text: &str,
) {
    let Ok(frame) = classify_inbound_frame(text) else {
        return;
    };
    match frame {
        InboundFrame::Response { id, result, error } => {
            if let Some(tx) = inner.pending.lock().await.remove(&id) {
                if let Some(err) = error {
                    let _ = tx.send(Err(err));
                } else {
                    let _ = tx.send(Ok(result.unwrap_or(Value::Null)));
                }
            }
        }
        InboundFrame::Event(env) => {
            if matches!(env.event, GatewayEvent::GatewayReady { .. }) {
                // Announce server_requests capability on every gateway.ready.
                let id = format!("r{}", inner.seq.fetch_add(1, Ordering::Relaxed));
                let caps = ClientCapabilitiesParams {
                    server_requests: true,
                    desktop_local: inner.desktop_local,
                    client: Some(CanonicalClientIdentity {
                        name: "tinklight".to_string(),
                        version: Some(env!("CARGO_PKG_VERSION").to_string()),
                        kind: Some("desktop".to_string()),
                    }),
                    device: None,
                };
                if let Ok(params) = serde_json::to_value(caps) {
                    let frame = RpcRequestFrame::new(id, "client.capabilities", params);
                    if let Ok(msg) = serde_json::to_string(&frame) {
                        let _ = out_tx.send(msg);
                    }
                }
            }
            let _ = inner.event_tx.send(env);
        }
        InboundFrame::ServerRequest { id, method, params } => {
            let srq_tx = inner.srq_tx.lock().await.clone();
            let Some(tx) = srq_tx else {
                let reply = RpcReplyFrame::err(
                    id,
                    JSON_RPC_METHOD_NOT_FOUND,
                    format!("no handler for server request {method}"),
                );
                if let Ok(msg) = serde_json::to_string(&reply) {
                    let _ = out_tx.send(msg);
                }
                return;
            };
            let handle = Arc::new(ServerRequestHandle {
                id: id.clone(),
                out_tx: out_tx.clone(),
                answered: AtomicBool::new(false),
            });
            let req = InboundServerRequest {
                id: id.clone(),
                method: method.clone(),
                kind: ServerRequestKind::from_wire(&method, params),
                handle,
                replayed: false,
            };
            if tx.send(req).is_err() {
                let reply = RpcReplyFrame::err(
                    id,
                    JSON_RPC_METHOD_NOT_FOUND,
                    format!("server request receiver closed for {method}"),
                );
                if let Ok(msg) = serde_json::to_string(&reply) {
                    let _ = out_tx.send(msg);
                }
            }
        }
        InboundFrame::UncorrelatedError(err) => {
            hermes_host::log_line("WARN", &format!("uncorrelated gateway error: {err}"));
        }
        InboundFrame::Ignored => {}
    }
}
