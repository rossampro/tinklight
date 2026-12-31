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
    pub host: Option<String>,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub risk: Option<String>,
    #[serde(default)]
    pub runs_on: Option<String>,
    #[serde(default)]
    pub why: Option<String>,
    #[serde(default)]
    pub choices: Option<Vec<String>>,
    #[serde(default)]
    pub jobs: Option<Vec<Value>>,
    #[serde(default)]
    pub effect: Option<Value>,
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

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
pub struct DisplayInstallSudoParams {
    #[serde(default)]
    pub session_id: String,
    #[serde(default)]
    pub description: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
pub struct VaultUnlockParams {
    #[serde(default)]
    pub session_id: String,
    #[serde(default)]
    pub backend: String,
    #[serde(default)]
    pub display_name: String,
}

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
pub struct VaultSaveLoginParams {
    #[serde(default)]
    pub session_id: String,
    #[serde(default)]
    pub origin: String,
    #[serde(default)]
    pub site: String,
}

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
pub struct VaultCodeParams {
    #[serde(default)]
    pub session_id: String,
    #[serde(default)]
    pub site: Option<String>,
    #[serde(default)]
    pub hint: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
pub struct ThemePickParams {
    #[serde(default)]
    pub session_id: String,
    #[serde(default)]
    pub picker: String,
}

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
pub struct SetupBeatParams {
    #[serde(default)]
    pub session_id: String,
    #[serde(default)]
    pub beat: String,
    #[serde(default)]
    pub question: Option<String>,
    #[serde(default)]
    pub tool_call_id: Option<String>,
    #[serde(default)]
    pub card: Value,
}

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
pub struct DeviceAuthorizeParams {
    #[serde(default)]
    pub session_id: String,
    #[serde(default)]
    pub device_id: String,
    #[serde(default)]
    pub profile: Option<String>,
    #[serde(default)]
    pub tool: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub detail: Option<String>,
    #[serde(default)]
    pub tool_call_id: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
pub struct DeviceExecParams {
    #[serde(default)]
    pub session_id: String,
    #[serde(default)]
    pub device_id: String,
    #[serde(default)]
    pub profile: Option<String>,
    #[serde(default)]
    pub exec_id: String,
    #[serde(default)]
    pub grant: String,
    #[serde(default)]
    pub command: String,
    #[serde(default)]
    pub login: bool,
    #[serde(default)]
    pub timeout_s: u64,
    #[serde(default)]
    pub stdin: Option<String>,
    #[serde(default)]
    pub cwd: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
pub struct DeviceCancelParams {
    #[serde(default)]
    pub session_id: String,
    #[serde(default)]
    pub device_id: String,
    #[serde(default)]
    pub profile: Option<String>,
    #[serde(default)]
    pub exec_id: String,
}

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
pub struct DeviceReleaseParams {
    #[serde(default)]
    pub session_id: String,
    #[serde(default)]
    pub device_id: String,
    #[serde(default)]
    pub profile: Option<String>,
    #[serde(default)]
    pub grant: String,
}

#[derive(Debug, Clone)]
pub enum ServerRequestKind {
    Approval(Box<ApprovalParams>),
    Clarify(ClarifyParams),
    Sudo(SudoParams),
    DisplayInstallSudo(DisplayInstallSudoParams),
    Secret(SecretParams),
    VaultUnlock(VaultUnlockParams),
    VaultSaveLogin(VaultSaveLoginParams),
    VaultCode(VaultCodeParams),
    ThemePick(ThemePickParams),
    SetupBeat(Box<SetupBeatParams>),
    DeviceAuthorize(Box<DeviceAuthorizeParams>),
    DeviceExec(Box<DeviceExecParams>),
    DeviceCancel(DeviceCancelParams),
    DeviceRelease(DeviceReleaseParams),
    Connection(Value),
    Other { method: String, params: Value },
}

impl ServerRequestKind {
    pub fn from_wire(method: &str, params: Value) -> Self {
        match method {
            "approval" => Self::Approval(Box::new(serde_json::from_value(params).unwrap_or_default())),
            "clarify" => Self::Clarify(serde_json::from_value(params).unwrap_or_default()),
            "sudo" => Self::Sudo(serde_json::from_value(params).unwrap_or_default()),
            "display.install.sudo" => {
                Self::DisplayInstallSudo(serde_json::from_value(params).unwrap_or_default())
            }
            "secret" => Self::Secret(serde_json::from_value(params).unwrap_or_default()),
            "vault.unlock_prompt" => {
                Self::VaultUnlock(serde_json::from_value(params).unwrap_or_default())
            }
            "vault.save_login" => {
                Self::VaultSaveLogin(serde_json::from_value(params).unwrap_or_default())
            }
            "vault.code" => Self::VaultCode(serde_json::from_value(params).unwrap_or_default()),
            "theme.pick" => Self::ThemePick(serde_json::from_value(params).unwrap_or_default()),
            "setup_beat" => {
                Self::SetupBeat(Box::new(serde_json::from_value(params).unwrap_or_default()))
            }
            "device.authorize" => Self::DeviceAuthorize(Box::new(
                serde_json::from_value(params).unwrap_or_default(),
            )),
            "device.exec" => {
                Self::DeviceExec(Box::new(serde_json::from_value(params).unwrap_or_default()))
            }
            "device.cancel" => {
                Self::DeviceCancel(serde_json::from_value(params).unwrap_or_default())
            }
            "device.release" => {
                Self::DeviceRelease(serde_json::from_value(params).unwrap_or_default())
            }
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
            Self::DisplayInstallSudo(p) => p.session_id.as_str(),
            Self::Secret(p) => p.session_id.as_str(),
            Self::VaultUnlock(p) => p.session_id.as_str(),
            Self::VaultSaveLogin(p) => p.session_id.as_str(),
            Self::VaultCode(p) => p.session_id.as_str(),
            Self::ThemePick(p) => p.session_id.as_str(),
            Self::SetupBeat(p) => p.session_id.as_str(),
            Self::DeviceAuthorize(p) => p.session_id.as_str(),
            Self::DeviceExec(p) => p.session_id.as_str(),
            Self::DeviceCancel(p) => p.session_id.as_str(),
            Self::DeviceRelease(p) => p.session_id.as_str(),
            Self::Connection(v) | Self::Other { params: v, .. } => {
                v.get("session_id").and_then(Value::as_str).unwrap_or("")
            }
        };
        if s.is_empty() { None } else { Some(s) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_vault_display_sudo_and_extended_approval_requests() {
        match ServerRequestKind::from_wire(
            "vault.unlock_prompt",
            json!({ "session_id": "s1", "backend": "bitwarden", "display_name": "Bitwarden" }),
        ) {
            ServerRequestKind::VaultUnlock(p) => {
                assert_eq!(p.session_id, "s1");
                assert_eq!(p.backend, "bitwarden");
                assert_eq!(p.display_name, "Bitwarden");
            }
            other => panic!("expected VaultUnlock, got {other:?}"),
        }

        match ServerRequestKind::from_wire(
            "vault.save_login",
            json!({ "session_id": "s2", "origin": "https://example.com", "site": "Example" }),
        ) {
            ServerRequestKind::VaultSaveLogin(p) => {
                assert_eq!(p.origin, "https://example.com");
                assert_eq!(p.site, "Example");
            }
            other => panic!("expected VaultSaveLogin, got {other:?}"),
        }

        match ServerRequestKind::from_wire(
            "vault.code",
            json!({ "session_id": "s3", "site": "GitHub", "hint": "6 digits" }),
        ) {
            ServerRequestKind::VaultCode(p) => {
                assert_eq!(p.site.as_deref(), Some("GitHub"));
                assert_eq!(p.hint.as_deref(), Some("6 digits"));
            }
            other => panic!("expected VaultCode, got {other:?}"),
        }

        match ServerRequestKind::from_wire(
            "display.install.sudo",
            json!({ "description": "Install X11 deps" }),
        ) {
            ServerRequestKind::DisplayInstallSudo(p) => {
                assert_eq!(p.description.as_deref(), Some("Install X11 deps"));
                assert!(ServerRequestKind::DisplayInstallSudo(p).session_id().is_none());
            }
            other => panic!("expected DisplayInstallSudo, got {other:?}"),
        }

        match ServerRequestKind::from_wire(
            "approval",
            json!({
                "session_id": "s4",
                "kind": "schedule",
                "host": "api.example.com",
                "label": "Example API",
                "runs_on": "local",
                "why": "Policy requires confirmation",
                "choices": ["once", "deny"],
                "jobs": [{ "index": 1, "name": "Daily digest" }],
                "effect": { "action": "send", "recipients": ["a@b.com"] }
            }),
        ) {
            ServerRequestKind::Approval(p) => {
                assert_eq!(p.host.as_deref(), Some("api.example.com"));
                assert_eq!(p.label.as_deref(), Some("Example API"));
                assert_eq!(p.runs_on.as_deref(), Some("local"));
                assert_eq!(p.why.as_deref(), Some("Policy requires confirmation"));
                assert_eq!(p.choices.as_deref(), Some(&["once".to_string(), "deny".to_string()][..]));
                assert_eq!(p.jobs.as_ref().map(Vec::len), Some(1));
                assert_eq!(p.effect.as_ref().and_then(|e| e.get("action")).and_then(Value::as_str), Some("send"));
            }
            other => panic!("expected Approval, got {other:?}"),
        }
    }

    #[test]
    fn parses_device_theme_pick_and_setup_beat_requests() {
        match ServerRequestKind::from_wire(
            "theme.pick",
            json!({ "session_id": "s1", "picker": "accent" }),
        ) {
            ServerRequestKind::ThemePick(p) => {
                assert_eq!(p.session_id, "s1");
                assert_eq!(p.picker, "accent");
            }
            other => panic!("expected ThemePick, got {other:?}"),
        }

        match ServerRequestKind::from_wire(
            "setup_beat",
            json!({
                "session_id": "s1",
                "beat": "layout",
                "question": "Pick a layout",
                "card": { "options": [{ "id": "cards", "label": "Cards" }] }
            }),
        ) {
            ServerRequestKind::SetupBeat(p) => {
                assert_eq!(p.beat, "layout");
                assert_eq!(p.question.as_deref(), Some("Pick a layout"));
            }
            other => panic!("expected SetupBeat, got {other:?}"),
        }

        match ServerRequestKind::from_wire(
            "device.authorize",
            json!({
                "session_id": "s1",
                "device_id": "tink-12345678",
                "profile": "worker",
                "tool": "terminal",
                "summary": "Run cargo test",
                "detail": "cargo test --workspace"
            }),
        ) {
            ServerRequestKind::DeviceAuthorize(p) => {
                assert_eq!(p.device_id, "tink-12345678");
                assert_eq!(p.profile.as_deref(), Some("worker"));
                assert_eq!(p.tool, "terminal");
                assert_eq!(p.summary, "Run cargo test");
            }
            other => panic!("expected DeviceAuthorize, got {other:?}"),
        }

        match ServerRequestKind::from_wire(
            "device.exec",
            json!({
                "session_id": "s1",
                "device_id": "tink-12345678",
                "exec_id": "ex-1",
                "grant": "g-1",
                "command": "echo hi",
                "login": true,
                "timeout_s": 30
            }),
        ) {
            ServerRequestKind::DeviceExec(p) => {
                assert_eq!(p.exec_id, "ex-1");
                assert!(p.login);
                assert_eq!(p.timeout_s, 30);
            }
            other => panic!("expected DeviceExec, got {other:?}"),
        }
    }
}
