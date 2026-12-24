use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalChoice {
    Once,
    Session,
    Always,
    Deny,
}

impl ApprovalChoice {
    pub fn as_wire(self) -> &'static str {
        match self {
            Self::Once => "once",
            Self::Session => "session",
            Self::Always => "always",
            Self::Deny => "deny",
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
pub struct ApprovalParams {
    #[serde(default)]
    pub session_id: String,
    #[serde(default)]
    pub kind: Option<String>,
    #[serde(default)]
    pub command: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub access: Option<String>,
    #[serde(default)]
    pub risk: Option<String>,
    #[serde(flatten)]
    pub extra: serde_json::Map<String, Value>,
}

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
pub struct ClarifyQuestion {
    #[serde(default)]
    pub qid: String,
    #[serde(default)]
    pub question: String,
    #[serde(default)]
    pub choices: Option<Vec<String>>,
    #[serde(default)]
    pub multi_select: bool,
}

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
pub struct ClarifyParams {
    #[serde(default)]
    pub session_id: String,
    #[serde(default)]
    pub questions: Vec<ClarifyQuestion>,
}

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
pub struct SudoParams {
    #[serde(default)]
    pub session_id: String,
    #[serde(default)]
    pub command: String,
}

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
pub struct SecretParams {
    #[serde(default)]
    pub session_id: String,
    #[serde(default)]
    pub env_var: String,
    #[serde(default)]
    pub prompt: String,
}

#[derive(Debug, Clone)]
pub enum ServerRequestKind {
    Approval(ApprovalParams),
    Clarify(ClarifyParams),
    Sudo(SudoParams),
    Secret(SecretParams),
    Connection(Value),
    Other { method: String, params: Value },
}

impl ServerRequestKind {
    pub fn from_wire(method: &str, params: Value) -> Self {
        match method {
            "approval" => Self::Approval(serde_json::from_value(params).unwrap_or_default()),
            "clarify" => Self::Clarify(serde_json::from_value(params).unwrap_or_default()),
            "sudo" => Self::Sudo(serde_json::from_value(params).unwrap_or_default()),
            "secret" => Self::Secret(serde_json::from_value(params).unwrap_or_default()),
            "connection" | "connection.request" => Self::Connection(params),
            other => Self::Other {
                method: other.to_string(),
                params,
            },
        }
    }

    pub fn session_id(&self) -> Option<&str> {
        let s = match self {
            Self::Approval(p) => p.session_id.as_str(),
            Self::Clarify(p) => p.session_id.as_str(),
            Self::Sudo(p) => p.session_id.as_str(),
            Self::Secret(p) => p.session_id.as_str(),
            Self::Connection(v) | Self::Other { params: v, .. } => {
                v.get("session_id").and_then(Value::as_str).unwrap_or("")
            }
        };
        if s.is_empty() { None } else { Some(s) }
    }
}
