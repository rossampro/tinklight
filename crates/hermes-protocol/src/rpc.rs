use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::events::GatewayEventEnvelope;

pub const CANONICAL_GATEWAY_PROTOCOL: &str = "hermes-gateway-v1";
pub const CANONICAL_TICKET_SUBPROTOCOL_PREFIX: &str = "hermes-gateway-ticket.";

pub const WS_CLOSE_GATEWAY_UNAVAILABLE: u16 = 4513;
pub const WS_CLOSE_GATEWAY_LOST: u16 = 4514;

pub const JSON_RPC_METHOD_NOT_FOUND: i64 = -32601;
pub const JSON_RPC_INTERNAL_ERROR: i64 = -32603;
pub const JSON_RPC_SESSION_NOT_SHOWN: i64 = 4404;

pub const DEFAULT_REQUEST_TIMEOUT_MS: u64 = 120_000;
/// Matches backend `approvals.timeout` default (300s) so answering at t=130s never races client timeout.
pub const APPROVAL_RESPOND_TIMEOUT_MS: u64 = 300_000;

const UNDELIVERED_CORRECTION_REASONS: &[&str] = &[
    "execution_not_ready",
    "stale_generation",
    "unsupported_control",
];

#[derive(Debug, Clone, Serialize)]
pub struct RpcRequestFrame {
    pub jsonrpc: &'static str,
    pub id: String,
    pub method: String,
    pub params: Value,
}

impl RpcRequestFrame {
    pub fn new(id: impl Into<String>, method: impl Into<String>, params: Value) -> Self {
        Self {
            jsonrpc: "2.0",
            id: id.into(),
            method: method.into(),
            params,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct RpcReplyFrame {
    pub jsonrpc: &'static str,
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<RpcErrorPayload>,
}

impl RpcReplyFrame {
    pub fn ok(id: impl Into<String>, result: Value) -> Self {
        Self {
            jsonrpc: "2.0",
            id: id.into(),
            result: Some(result),
            error: None,
        }
    }

    pub fn err(id: impl Into<String>, code: i64, message: impl Into<String>) -> Self {
        Self {
            jsonrpc: "2.0",
            id: id.into(),
            result: None,
            error: Some(RpcErrorPayload {
                code: Some(code),
                message: message.into(),
                data: None,
            }),
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq, thiserror::Error)]
#[error("{message}")]
pub struct RpcErrorPayload {
    #[serde(default)]
    pub code: Option<i64>,
    #[serde(default = "default_error_message")]
    pub message: String,
    #[serde(default)]
    pub data: Option<Value>,
}

fn default_error_message() -> String {
    "Hermes RPC failed".to_string()
}

impl RpcErrorPayload {
    pub fn reason(&self) -> Option<&str> {
        self.data
            .as_ref()
            .and_then(|d| d.get("reason"))
            .and_then(Value::as_str)
    }
}

/// True when `session.steer` / `session.redirect` refused before touching any agent turn.
pub fn is_undelivered_correction_refusal(err: &RpcErrorPayload) -> bool {
    err.reason()
        .is_some_and(|r| UNDELIVERED_CORRECTION_REASONS.contains(&r))
}

#[derive(Debug, Clone)]
pub enum InboundFrame {
    Response {
        id: String,
        result: Option<Value>,
        error: Option<RpcErrorPayload>,
    },
    Event(GatewayEventEnvelope),
    ServerRequest {
        id: String,
        method: String,
        params: Value,
    },
    UncorrelatedError(RpcErrorPayload),
    Ignored,
}

fn id_to_string(v: &Value) -> Option<String> {
    match v {
        Value::String(s) if !s.is_empty() => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

/// Classify a raw JSON-RPC wire frame matching `apps/shared/src/json-rpc-channel.ts`.
pub fn classify_inbound_frame(text: &str) -> Result<InboundFrame, serde_json::Error> {
    let value: Value = serde_json::from_str(text)?;
    let Some(obj) = value.as_object() else {
        return Ok(InboundFrame::Ignored);
    };

    let method = obj.get("method").and_then(Value::as_str);
    let raw_id = obj.get("id");

    // Server -> client request: string id + method != "event".
    if let (Some(Value::String(id)), Some(m)) = (raw_id, method)
        && m != "event"
    {
        return Ok(InboundFrame::ServerRequest {
            id: id.clone(),
            method: m.to_string(),
            params: obj.get("params").cloned().unwrap_or(Value::Null),
        });
    }

    // Event notification.
    if method == Some("event") {
        let params = obj.get("params").cloned().unwrap_or(Value::Null);
        let env = GatewayEventEnvelope::from_value(params);
        return Ok(InboundFrame::Event(env));
    }

    // Response frame correlated by id.
    if let Some(id) = raw_id.and_then(id_to_string) {
        let error = obj
            .get("error")
            .and_then(|e| serde_json::from_value::<RpcErrorPayload>(e.clone()).ok());
        let result = obj.get("result").cloned();
        return Ok(InboundFrame::Response { id, result, error });
    }

    // Uncorrelated error frame (e.g. -32700 parse error).
    if let Some(raw_err) = obj.get("error") {
        let err = serde_json::from_value::<RpcErrorPayload>(raw_err.clone())
            .unwrap_or_else(|_| RpcErrorPayload {
                code: None,
                message: raw_err.to_string(),
                data: None,
            });
        return Ok(InboundFrame::UncorrelatedError(err));
    }

    Ok(InboundFrame::Ignored)
}
