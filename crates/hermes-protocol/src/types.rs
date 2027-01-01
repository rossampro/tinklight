use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
pub struct GatewayEndpoint {
    pub profile_id: String,
    pub instance_id: String,
    #[serde(default)]
    pub authority_epoch: u64,
    pub runtime_protocol: u32,
    pub api_origin: String,
    #[serde(default)]
    pub capabilities: Vec<String>,
    #[serde(default)]
    pub supervisor: String,
    #[serde(default)]
    pub control_home: Option<String>,
    #[serde(default)]
    pub code_sha: Option<String>,
    #[serde(default)]
    pub transport: Option<String>,
}

impl GatewayEndpoint {
    pub fn is_local(&self) -> bool {
        self.transport.is_none()
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct GatewayEnsurePayload {
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub reason_code: Option<String>,
    #[serde(default)]
    pub detail: Option<String>,
    #[serde(default)]
    pub endpoint: Option<GatewayEndpoint>,
    #[serde(default)]
    pub client_code_sha: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct CanonicalClientIdentity {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct UserDeviceDescriptor {
    pub device_id: String,
    pub mode: String,
    pub os: String,
    pub os_version: String,
    pub arch: String,
    pub hostname: String,
    pub username: String,
    pub home: String,
    pub shell: String,
    pub shell_available: bool,
    pub cwd: String,
    pub temp_dir: String,
    #[serde(default)]
    pub computer_use: bool,
    #[serde(default)]
    pub app_version: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub off_profiles: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_profiles: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub connection_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct UserDeviceOff {
    pub device_id: String,
    pub mode: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub connection_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(untagged)]
pub enum UserDeviceCapability {
    Descriptor(Box<UserDeviceDescriptor>),
    Off(UserDeviceOff),
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ClientCapabilitiesParams {
    pub server_requests: bool,
    #[serde(default)]
    pub desktop_local: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client: Option<CanonicalClientIdentity>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device: Option<UserDeviceCapability>,
}

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
pub struct ClientCapabilitiesResult {
    #[serde(default)]
    pub server_requests: bool,
    #[serde(default)]
    pub client_activity: bool,
    #[serde(default)]
    pub client_activity_connection: bool,
    #[serde(default)]
    pub clarify_batch: bool,
    #[serde(default)]
    pub project_sessions_paging: bool,
    #[serde(flatten)]
    pub extra: serde_json::Map<String, Value>,
}

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
pub struct SessionListParams {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub include_hidden: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub picker: Option<bool>,
}

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
pub struct SessionListRow {
    pub id: String,
    #[serde(default)]
    pub resolved_id: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub preview: Option<String>,
    #[serde(default)]
    pub started_at: Option<Value>,
    #[serde(default)]
    pub last_active_at: Option<Value>,
    #[serde(default)]
    pub updated_at: Option<Value>,
    #[serde(default)]
    pub message_count: Option<u64>,
    #[serde(default)]
    pub live_message_count: Option<u64>,
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default, rename = "_lineage_root_id")]
    pub lineage_root_id: Option<String>,
    #[serde(default)]
    pub is_internal_child: Option<bool>,
    #[serde(default)]
    pub parent_session_id: Option<String>,
    #[serde(default)]
    pub hidden: Option<bool>,
    #[serde(default)]
    pub profile: Option<String>,
    #[serde(default)]
    pub cwd: Option<String>,
    #[serde(default)]
    pub git_repo_root: Option<String>,
    #[serde(default)]
    pub project_id: Option<String>,
    #[serde(default)]
    pub unread: Option<bool>,
}

fn parse_timestamp_secs(v: Option<&Value>) -> f64 {
    let raw = match v {
        Some(Value::Number(n)) => n.as_f64().unwrap_or(0.0),
        Some(Value::String(s)) => s.trim().parse::<f64>().unwrap_or(0.0),
        _ => 0.0,
    };
    if !raw.is_finite() || raw <= 0.0 {
        return 0.0;
    }
    if raw > 1e12 { raw / 1000.0 } else { raw }
}

impl SessionListRow {
    pub fn display_title(&self) -> &str {
        self.title
            .as_deref()
            .filter(|t| !t.trim().is_empty())
            .or_else(|| self.preview.as_deref().filter(|p| !p.trim().is_empty()))
            .unwrap_or("New chat")
    }

    pub fn effective_id(&self) -> &str {
        self.resolved_id.as_deref().unwrap_or(&self.id)
    }

    pub fn started_at_secs(&self) -> f64 {
        parse_timestamp_secs(self.started_at.as_ref())
    }

    pub fn updated_at_secs(&self) -> f64 {
        let active = parse_timestamp_secs(self.last_active_at.as_ref());
        if active > 0.0 {
            return active;
        }
        let updated = parse_timestamp_secs(self.updated_at.as_ref());
        if updated > 0.0 {
            return updated;
        }
        self.started_at_secs()
    }

    pub fn recency_secs(&self) -> f64 {
        self.updated_at_secs().max(self.started_at_secs())
    }

    /// Exclude delegated sub-agents, hidden rows, and internal worker threads from the sidebar.
    pub fn is_hidden_from_sidebar(&self) -> bool {
        if self.is_internal_child == Some(true) || self.hidden == Some(true) {
            return true;
        }
        if let Some(src) = self.source.as_deref() {
            let s = src.trim().to_ascii_lowercase();
            if matches!(
                s.as_str(),
                "subagent" | "tool" | "kanban" | "oneshot" | "cron" | "internal"
            ) {
                return true;
            }
        }
        let id_low = self.id.trim().to_ascii_lowercase();
        id_low.starts_with("subagent_") || id_low.starts_with("delegate_")
    }
}

/// Sort sessions newest-first: most recent activity or creation first, then
/// creation date (`started_at`) desc, then `id` desc as tie-breaker.
pub fn sort_session_rows(rows: &mut [SessionListRow]) {
    rows.sort_by(|a, b| {
        b.recency_secs()
            .total_cmp(&a.recency_secs())
            .then_with(|| b.started_at_secs().total_cmp(&a.started_at_secs()))
            .then_with(|| b.id.cmp(&a.id))
    });
}

/// Merge `scope: "live"` and `scope: "stored"` session rows deduplicated by id,
/// filling missing metadata from whichever side provides it, then sort newest-first.
pub fn merge_session_rows(
    live: Vec<SessionListRow>,
    stored: Vec<SessionListRow>,
) -> Vec<SessionListRow> {
    let mut out: Vec<SessionListRow> = Vec::with_capacity(live.len() + stored.len());
    for row in live.into_iter().chain(stored) {
        if row.is_hidden_from_sidebar() {
            continue;
        }
        let key = row.effective_id().to_string();
        if let Some(existing) = out
            .iter_mut()
            .find(|e| e.id == row.id || e.effective_id() == key)
        {
            let row_started = row.started_at_secs();
            if existing.title.as_deref().unwrap_or("").trim().is_empty()
                && !row.title.as_deref().unwrap_or("").trim().is_empty()
            {
                existing.title = row.title;
            }
            if existing.preview.as_deref().unwrap_or("").trim().is_empty()
                && !row.preview.as_deref().unwrap_or("").trim().is_empty()
            {
                existing.preview = row.preview;
            }
            if existing.started_at_secs() <= 0.0 && row_started > 0.0 {
                existing.started_at = row.started_at;
            }
            if parse_timestamp_secs(row.last_active_at.as_ref())
                > parse_timestamp_secs(existing.last_active_at.as_ref())
            {
                existing.last_active_at = row.last_active_at;
            }
            if parse_timestamp_secs(row.updated_at.as_ref())
                > parse_timestamp_secs(existing.updated_at.as_ref())
            {
                existing.updated_at = row.updated_at;
            }
            if existing.cwd.as_deref().unwrap_or("").trim().is_empty()
                && !row.cwd.as_deref().unwrap_or("").trim().is_empty()
            {
                existing.cwd = row.cwd;
            }
            if existing
                .git_repo_root
                .as_deref()
                .unwrap_or("")
                .trim()
                .is_empty()
                && !row.git_repo_root.as_deref().unwrap_or("").trim().is_empty()
            {
                existing.git_repo_root = row.git_repo_root;
            }
            if existing.project_id.is_none() && row.project_id.is_some() {
                existing.project_id = row.project_id;
            }
        } else {
            out.push(row);
        }
    }
    sort_session_rows(&mut out);
    out
}

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
pub struct SessionListResult {
    #[serde(default)]
    pub sessions: Vec<SessionListRow>,
}

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
pub struct ActiveSessionItem {
    pub id: String,
    #[serde(default)]
    pub session_key: Option<String>,
    #[serde(default)]
    pub status: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
pub struct ActiveSessionsResult {
    #[serde(default)]
    pub sessions: Vec<ActiveSessionItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionCreateParams {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub request_id: Option<String>,
    /// Canonical GUI surface (`"desktop"` aliases to `"gui"` on the gateway).
    pub source: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hidden: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub follow_profile_config: Option<bool>,
}

impl SessionCreateParams {
    pub fn desktop(profile: Option<String>) -> Self {
        Self {
            profile,
            request_id: None,
            source: "gui".to_string(),
            model: None,
            provider: None,
            cwd: None,
            project_id: None,
            title: None,
            hidden: None,
            follow_profile_config: None,
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize, Default, PartialEq, Eq)]
pub struct ProjectFolderRow {
    pub path: String,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub is_primary: bool,
}

#[derive(Debug, Clone, Deserialize, Serialize, Default, PartialEq, Eq)]
pub struct ProjectRow {
    pub id: String,
    #[serde(default)]
    pub slug: String,
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    pub color: Option<String>,
    #[serde(default)]
    pub primary_path: Option<String>,
    #[serde(default)]
    pub archived: bool,
    #[serde(default)]
    pub created_at: i64,
    #[serde(default)]
    pub folders: Vec<ProjectFolderRow>,
    #[serde(default)]
    pub agents: Vec<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize, Default, PartialEq, Eq)]
pub struct ProjectsListResult {
    #[serde(default)]
    pub projects: Vec<ProjectRow>,
    #[serde(default)]
    pub active_id: Option<String>,
}

/// Tri-state session-to-project assignment edit (`project_membership`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProjectMembershipEdit {
    Assigned(String),
    Detached,
    Auto,
}

impl ProjectMembershipEdit {
    pub fn to_wire_json(&self) -> Value {
        match self {
            Self::Assigned(pid) => serde_json::json!({ "state": "assigned", "project_id": pid }),
            Self::Detached => serde_json::json!({ "state": "detached" }),
            Self::Auto => serde_json::json!({ "state": "auto" }),
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
pub struct TranscriptMessage {
    #[serde(default)]
    pub role: String,
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub content: Option<Value>,
    #[serde(default)]
    pub tool_call_id: Option<String>,
    #[serde(default)]
    pub timestamp: Option<Value>,
    #[serde(default)]
    pub row_id: Option<Value>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub context: Option<String>,
    #[serde(default)]
    pub args: Option<Value>,
    #[serde(default)]
    pub reasoning: Option<String>,
    #[serde(default)]
    pub reasoning_content: Option<String>,
    #[serde(default)]
    pub display_content: Option<Value>,
    #[serde(default)]
    pub display_reasoning: Option<Value>,
    #[serde(default)]
    pub display_commentary: Option<Vec<String>>,
    #[serde(default)]
    pub codex_message_items: Option<Value>,
    #[serde(default)]
    pub tool_calls: Option<Vec<Value>>,
    #[serde(default)]
    pub display_kind: Option<String>,
    #[serde(default)]
    pub display_text: Option<String>,
    #[serde(default)]
    pub display_metadata: Option<Value>,
}

impl TranscriptMessage {
    pub fn value_to_text(val: &Value) -> String {
        match val {
            Value::String(s) => s.clone(),
            Value::Array(parts) => parts
                .iter()
                .filter_map(|p| {
                    p.get("text")
                        .and_then(Value::as_str)
                        .or_else(|| p.as_str())
                })
                .collect::<Vec<_>>()
                .join("\n"),
            Value::Null => String::new(),
            other => other.to_string(),
        }
    }

    pub fn body_text(&self) -> String {
        if let Some(t) = &self.text {
            return t.clone();
        }
        self.content
            .as_ref()
            .map(Self::value_to_text)
            .unwrap_or_default()
    }

    /// Resolve reasoning text, preferring backend-cleaned `display_reasoning`
    /// (authoritative even when empty `""`) over raw `reasoning` / `reasoning_content`.
    pub fn resolved_reasoning(&self) -> String {
        if let Some(dr) = self.display_reasoning.as_ref().filter(|v| !v.is_null()) {
            return Self::value_to_text(dr);
        }
        self.reasoning
            .as_deref()
            .filter(|s| !s.is_empty())
            .or_else(|| self.reasoning_content.as_deref().filter(|s| !s.is_empty()))
            .unwrap_or("")
            .to_string()
    }

    /// Return backend-authorized public commentary parts only.
    /// Never promotes raw `codex_message_items` `phase=commentary` or `phase=analysis`.
    pub fn resolved_commentary(&self) -> Vec<String> {
        self.display_commentary
            .as_deref()
            .map(|parts| {
                parts
                    .iter()
                    .filter(|s| !s.trim().is_empty())
                    .cloned()
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Fallback final-answer extraction from `codex_message_items` when neither
    /// `display_content` nor canonical `content`/`text` is populated.
    /// Skips `phase=analysis` and `phase=commentary` items.
    pub fn codex_final_fallback(&self) -> String {
        let parsed: Option<Value> = match &self.codex_message_items {
            Some(Value::Array(arr)) => Some(Value::Array(arr.clone())),
            Some(Value::String(s)) => serde_json::from_str::<Value>(s).ok(),
            _ => None,
        };
        let Some(Value::Array(items)) = parsed else {
            return String::new();
        };
        let mut replies = Vec::new();
        for item in items {
            let Some(obj) = item.as_object() else {
                continue;
            };
            if obj.get("type").and_then(Value::as_str) != Some("message")
                || obj.get("role").and_then(Value::as_str) != Some("assistant")
            {
                continue;
            }
            let phase = obj
                .get("phase")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_ascii_lowercase();
            if phase == "analysis" || phase == "commentary" {
                continue;
            }
            let Some(content) = obj.get("content").and_then(Value::as_array) else {
                continue;
            };
            let chunks: Vec<&str> = content
                .iter()
                .filter_map(|part| {
                    let pt = part.get("type").and_then(Value::as_str)?;
                    if pt == "output_text" || pt == "text" {
                        part.get("text").and_then(Value::as_str)
                    } else {
                        None
                    }
                })
                .filter(|s| !s.trim().is_empty())
                .collect();
            if !chunks.is_empty() {
                replies.push(chunks.join("\n"));
            }
        }
        replies.join("\n\n")
    }

    /// Extract image/media URLs or local paths from multimodal transcript content arrays.
    pub fn media_urls(&self) -> Vec<String> {
        let mut out = Vec::new();
        if let Some(Value::Array(parts)) = &self.content {
            for part in parts {
                let ptype = part.get("type").and_then(Value::as_str).unwrap_or("");
                let candidate = if ptype == "image_url" {
                    part.get("image_url")
                        .and_then(|u| u.get("url"))
                        .and_then(Value::as_str)
                } else if ptype == "image" {
                    part.get("url")
                        .or_else(|| part.get("path"))
                        .and_then(Value::as_str)
                } else {
                    part.get("image_path").and_then(Value::as_str)
                };
                if let Some(c) = candidate.filter(|s| !s.trim().is_empty()) {
                    out.push(c.to_string());
                }
            }
        }
        out
    }
}

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
pub struct SessionLiveInfo {
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub provider: Option<String>,
    #[serde(default)]
    pub profile_name: Option<String>,
    #[serde(default)]
    pub reasoning_effort: Option<String>,
    #[serde(default)]
    pub reasoning_effort_wire: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub desktop_protocol: Option<String>,
    #[serde(flatten)]
    pub extra: serde_json::Map<String, Value>,
}

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
pub struct SessionCreateResult {
    #[serde(default)]
    pub session_id: String,
    #[serde(default)]
    pub stored_session_id: String,
    #[serde(default)]
    pub message_count: u64,
    #[serde(default)]
    pub messages: Vec<TranscriptMessage>,
    #[serde(default)]
    pub info: Option<SessionLiveInfo>,
    #[serde(default)]
    pub running: bool,
    #[serde(default)]
    pub revision: u64,
    #[serde(default)]
    pub execution_generation: u64,
    #[serde(default)]
    pub replay_epoch: Option<String>,
    #[serde(default)]
    pub last_sequence: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionResumeParams {
    pub session_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
pub struct InflightTurnSnapshot {
    #[serde(default)]
    pub user: String,
    #[serde(default)]
    pub assistant: String,
    #[serde(default)]
    pub streaming: bool,
    #[serde(default)]
    pub display_kind: Option<String>,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub corrections: Vec<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
pub struct OpenRequestEntry {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub method: String,
    #[serde(default)]
    pub params: Value,
}

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
pub struct SessionResumeResult {
    #[serde(default)]
    pub session_id: String,
    #[serde(default)]
    pub stored_session_id: Option<String>,
    #[serde(default)]
    pub message_count: u64,
    #[serde(default)]
    pub messages: Vec<TranscriptMessage>,
    #[serde(default)]
    pub info: Option<SessionLiveInfo>,
    #[serde(default)]
    pub running: bool,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub turn_started_at: Option<f64>,
    #[serde(default)]
    pub inflight: Option<Box<InflightTurnSnapshot>>,
    #[serde(default)]
    pub revision: u64,
    #[serde(default)]
    pub execution_generation: u64,
    #[serde(default)]
    pub replay_epoch: Option<String>,
    #[serde(default)]
    pub last_sequence: u64,
    #[serde(default)]
    pub prompts: Vec<Value>,
    #[serde(default)]
    pub pending: Vec<Value>,
    #[serde(default)]
    pub todo_state: Option<Value>,
    #[serde(default)]
    pub pending_connection: Option<Box<Value>>,
    #[serde(default)]
    pub open_requests: Vec<OpenRequestEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PromptAttachmentRef {
    pub path: String,
    pub mime: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PromptSubmitParams {
    pub session_id: String,
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    pub submission_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub queued: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub attachments: Option<Vec<PromptAttachmentRef>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reply_to: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub goal_resume: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub surface: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voice_context: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PromptSteerQueuedParams {
    pub session_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    pub admission_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PromptCancelParams {
    pub session_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub admission_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionSteerParams {
    pub session_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    pub execution_generation: u64,
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub attachments: Option<Vec<PromptAttachmentRef>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PromptReplaceQueuedParams {
    pub session_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    pub admission_id: String,
    pub submission_id: String,
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PromptResolveUnknownParams {
    pub session_id: String,
    pub admission_id: String,
    pub execution_generation: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PromptResumeQueueParams {
    pub session_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionControlParams {
    pub session_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    pub action: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub args: Option<Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionContextBreakdownParams {
    pub session_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionWorkspaceMoveParams {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    pub session_key: String,
    pub cwd: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PromptHistoryAddParams {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProcessListParams {
    pub session_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MessageReactParams {
    pub session_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub row_id: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub emoji: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SideAgentParams {
    pub session_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub attachments: Option<Vec<PromptAttachmentRef>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApprovalSaveRuleParams {
    pub session_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    pub request_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RollbackSessionDiffParams {
    pub session_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProviderAuthRefreshParams {
    pub provider: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AttachBytesParams {
    pub session_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    pub content_base64: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub filename: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ext: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
pub struct AttachBytesResult {
    #[serde(default)]
    pub attached: bool,
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub mime: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub bytes: Option<u64>,
}

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
pub struct PromptSubmitResult {
    #[serde(default)]
    pub turn_id: Option<String>,
    #[serde(default)]
    pub admitted: Option<bool>,
    #[serde(flatten)]
    pub extra: serde_json::Map<String, Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionInterruptParams {
    pub session_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    pub execution_generation: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionMutateParams {
    pub session_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    pub request_id: String,
    pub expected_revision: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expected_generation: Option<u64>,
    pub operation: String,
    pub payload: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionEventsSinceParams {
    pub session_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    pub last_sequence: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub replay_epoch: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
pub struct ProfileSessionSummary {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub resolved_id: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub preview: Option<String>,
    #[serde(default)]
    pub last_active: Option<Value>,
    #[serde(default)]
    pub message_count: Option<u64>,
    #[serde(default)]
    pub live_message_count: Option<u64>,
}

impl ProfileSessionSummary {
    pub fn target_id(&self) -> Option<&str> {
        self.resolved_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| {
                let id = self.id.trim();
                (!id.is_empty()).then_some(id)
            })
    }
}

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
pub struct ProfileRow {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub handle: Option<String>,
    #[serde(default)]
    pub previous_names: Vec<String>,
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub is_default: bool,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub provider: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub display_name: Option<String>,
    #[serde(default)]
    pub display_name_from_machine: bool,
    #[serde(default)]
    pub has_avatar: bool,
    #[serde(default)]
    pub skill_count: Option<u64>,
    #[serde(default)]
    pub ui_meta: Option<Value>,
    #[serde(default)]
    pub ui_meta_revisions: Option<Value>,
    #[serde(default)]
    pub last_session: Option<ProfileSessionSummary>,
    #[serde(default)]
    pub canonical_session: Option<ProfileSessionSummary>,
}

impl ProfileRow {
    pub fn bot_meta_title(&self) -> Option<&str> {
        self.ui_meta
            .as_ref()
            .and_then(|m| m.get("hermes-bots"))
            .and_then(|b| b.get("title"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
    }

    pub fn bot_meta_color(&self) -> Option<&str> {
        self.ui_meta
            .as_ref()
            .and_then(|m| m.get("hermes-bots"))
            .and_then(|b| b.get("color"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
    }

    /// Display label matching `apps/desktop/src/plugins/hermes-bots/labels.ts`.
    pub fn display_label(&self) -> String {
        if let Some(title) = self.bot_meta_title() {
            return title.to_string();
        }
        if let Some(name) = self
            .display_name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return name.to_string();
        }
        if self.name.trim().eq_ignore_ascii_case("default") {
            return "Hermes".to_string();
        }
        title_case_profile_slug(&self.name)
    }

    /// Server-resolved preferred session ID (never stored as a client-side pin).
    pub fn preferred_session_id(&self) -> Option<&str> {
        self.canonical_session
            .as_ref()
            .and_then(ProfileSessionSummary::target_id)
            .or_else(|| {
                self.last_session
                    .as_ref()
                    .and_then(ProfileSessionSummary::target_id)
            })
    }
}

fn title_case_profile_slug(slug: &str) -> String {
    slug.replace(['-', '_'], " ")
        .split_whitespace()
        .map(|word| {
            let mut chars = word.chars();
            match chars.next() {
                Some(first) => first.to_uppercase().chain(chars).collect::<String>(),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
pub struct ProfilesListResult {
    #[serde(default)]
    pub profiles: Vec<ProfileRow>,
}

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
pub struct ProfilesDescribeResult {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub soul: String,
    #[serde(default)]
    pub model: Value,
    #[serde(default)]
    pub skills: Vec<Value>,
    #[serde(default)]
    pub toolsets: Vec<Value>,
    #[serde(default)]
    pub mcp_servers: Vec<Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProfilesCreateParams {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub soul: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub share_auth: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mirror_credentials: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ProfilesConfigureParams {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ui_meta: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ui_meta_expected_revisions: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub soul: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
pub struct GroupsCapabilitiesResult {
    #[serde(default)]
    pub protocol_version: u32,
    #[serde(default)]
    pub driver: bool,
    #[serde(default)]
    pub methods: Vec<String>,
    #[serde(default)]
    pub seatable_profiles: Option<Vec<String>>,
}

impl GroupsCapabilitiesResult {
    pub fn supports(&self, method: &str) -> bool {
        self.methods.iter().any(|m| m == method)
    }
}

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
pub struct GroupRoomMember {
    #[serde(default)]
    pub member_id: Option<String>,
    #[serde(default)]
    pub profile: Option<String>,
    #[serde(default)]
    pub handle: Option<String>,
    #[serde(default)]
    pub display_name: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
pub struct GroupRoom {
    #[serde(default)]
    pub room_id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub members: Vec<GroupRoomMember>,
    #[serde(default)]
    pub revision: u64,
    #[serde(default)]
    pub latest_seq: Option<u64>,
    #[serde(default)]
    pub disbanded_at: Option<f64>,
}

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
pub struct GroupsListResult {
    #[serde(default)]
    pub rooms: Vec<GroupRoom>,
}

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
pub struct GroupRoomActor {
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub profile: Option<String>,
    #[serde(default)]
    pub display_name: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
pub struct GroupRoomEvent {
    #[serde(default)]
    pub room_id: String,
    #[serde(default)]
    pub seq: u64,
    #[serde(default)]
    pub event_id: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub actor: GroupRoomActor,
    #[serde(default)]
    pub payload: Value,
    #[serde(default)]
    pub created_at: f64,
}

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
pub struct GroupsLogResult {
    #[serde(default)]
    pub events: Vec<GroupRoomEvent>,
    #[serde(default)]
    pub cursor: u64,
    #[serde(default)]
    pub latest_seq: u64,
    #[serde(default)]
    pub has_more: bool,
}

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
pub struct GroupsStateResult {
    pub room: GroupRoom,
    #[serde(default)]
    pub driver_status: Option<Value>,
    #[serde(default)]
    pub context: Option<Value>,
}

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
pub struct ModelOptionProvider {
    #[serde(default)]
    pub slug: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub models: Vec<Value>,
    #[serde(default)]
    pub is_current: bool,
    #[serde(default)]
    pub authenticated: Option<bool>,
    #[serde(default)]
    pub capabilities: std::collections::HashMap<String, Value>,
}

impl ModelOptionProvider {
    pub fn model_ids(&self) -> Vec<String> {
        self.models
            .iter()
            .filter_map(|v| {
                v.as_str()
                    .map(ToString::to_string)
                    .or_else(|| v.get("id").and_then(Value::as_str).map(ToString::to_string))
                    .or_else(|| v.get("name").and_then(Value::as_str).map(ToString::to_string))
            })
            .collect()
    }
}

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
pub struct ModelOptionsResult {
    #[serde(default)]
    pub providers: Vec<ModelOptionProvider>,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub provider: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SlashExecParams {
    pub session_id: String,
    pub command: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
pub struct SlashExecResult {
    #[serde(default, rename = "type")]
    pub kind: Option<String>,
    #[serde(default)]
    pub output: Option<String>,
    #[serde(default)]
    pub warning: Option<String>,
    #[serde(default)]
    pub message: Option<String>,
    #[serde(default)]
    pub target: Option<String>,
    #[serde(default)]
    pub notice: Option<String>,
    #[serde(default)]
    pub goal_resume: Option<String>,
    #[serde(default)]
    pub display: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub status: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CommandDispatchParams {
    pub session_id: String,
    pub name: String,
    #[serde(default)]
    pub arg: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
pub struct CommandDispatchResult {
    #[serde(default, rename = "type")]
    pub kind: Option<String>,
    #[serde(default)]
    pub output: Option<String>,
    #[serde(default)]
    pub message: Option<String>,
    #[serde(default)]
    pub target: Option<String>,
    #[serde(default)]
    pub notice: Option<String>,
    #[serde(default)]
    pub goal_resume: Option<String>,
    #[serde(default)]
    pub display: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub status: Option<String>,
}

/// Standard RFC 4648 base64 encoder with `=` padding (zero extra dependencies).
pub fn encode_base64(input: &[u8]) -> String {
    const TABLE: &[u8; 64] =
        b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as usize;
        let b1 = chunk.get(1).copied().unwrap_or(0) as usize;
        let b2 = chunk.get(2).copied().unwrap_or(0) as usize;
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[(n >> 18) & 0x3f] as char);
        out.push(TABLE[(n >> 12) & 0x3f] as char);
        if chunk.len() > 1 {
            out.push(TABLE[(n >> 6) & 0x3f] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[n & 0x3f] as char);
        } else {
            out.push('=');
        }
    }
    out
}

/// Standard RFC 4648 base64 decoder skipping ASCII whitespace.
pub fn decode_base64(input: &str) -> Option<Vec<u8>> {
    fn val(b: u8) -> Option<u8> {
        match b {
            b'A'..=b'Z' => Some(b - b'A'),
            b'a'..=b'z' => Some(b - b'a' + 26),
            b'0'..=b'9' => Some(b - b'0' + 52),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    }
    let clean: Vec<u8> = input
        .bytes()
        .filter(|b| !b.is_ascii_whitespace())
        .collect();
    if clean.is_empty() {
        return Some(Vec::new());
    }
    if !clean.len().is_multiple_of(4) {
        return None;
    }
    let mut out = Vec::with_capacity(clean.len() / 4 * 3);
    for chunk in clean.as_chunks::<4>().0 {
        let a = val(chunk[0])?;
        let b = val(chunk[1])?;
        out.push((a << 2) | (b >> 4));
        if chunk[2] != b'=' {
            let c = val(chunk[2])?;
            out.push((b << 4) | (c >> 2));
            if chunk[3] != b'=' {
                let d = val(chunk[3])?;
                out.push((c << 6) | d);
            }
        } else if chunk[3] != b'=' {
            return None;
        }
    }
    Some(out)
}

/// Pure verdict matching desktop `goneSessionVerdict`: true when error proves a stored session no longer exists.
pub fn is_gone_session_error(code: Option<i64>, message: &str) -> bool {
    let lower = message.to_lowercase();
    code == Some(4404)
        || lower.contains("session not found")
        || lower.contains("no such session")
        || lower.contains("unknown session")
        || lower.contains("session does not exist")
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SubagentListParams {
    pub session_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SubagentIdParams {
    pub session_id: String,
    pub subagent_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SubagentSteerParams {
    pub session_id: String,
    pub subagent_id: String,
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
pub struct SubagentSnapshotRow {
    #[serde(default)]
    pub subagent_id: Option<String>,
    #[serde(default)]
    pub goal: Option<String>,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub child_session_id: Option<String>,
    #[serde(default)]
    pub tool_count: Option<u64>,
    #[serde(default)]
    pub duration_seconds: Option<f64>,
    #[serde(default)]
    pub summary: Option<String>,
    #[serde(default)]
    pub current_tool: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
pub struct SubagentListResult {
    #[serde(default)]
    pub subagents: Vec<SubagentSnapshotRow>,
    #[serde(default)]
    pub outcomes: Vec<Value>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn profiles_list_deserializes_bot_meta_and_sessions() {
        let payload = json!({
            "profiles": [
                {
                    "name": "default",
                    "path": "C:\\Users\\Ross\\AppData\\Local\\hermes",
                    "is_default": true,
                    "model": null,
                    "provider": null,
                    "description": "",
                    "display_name": "",
                    "skill_count": 12,
                    "display_name_from_machine": true,
                    "has_avatar": true,
                    "ui_meta": {
                        "hermes-bots": {
                            "title": "Helper",
                            "color": "#6d28d9"
                        }
                    },
                    "canonical_session": {
                        "id": "owner-1",
                        "resolved_id": "tip-2",
                        "title": "Bot Chat",
                        "message_count": 9
                    },
                    "last_session": {
                        "id": "last-1"
                    }
                },
                {
                    "name": "code-helper",
                    "is_default": false,
                    "display_name": "   ",
                    "canonical_session": null,
                    "last_session": {
                        "id": "last-only"
                    }
                },
                {
                    "name": "default",
                    "display_name": ""
                },
                {
                    "name": "lyra",
                    "display_name": "Coder Prime"
                }
            ]
        });

        let parsed: ProfilesListResult = serde_json::from_value(payload).expect("parse profiles");
        assert_eq!(parsed.profiles.len(), 4);

        assert_eq!(parsed.profiles[0].display_label(), "Helper");
        assert_eq!(parsed.profiles[0].bot_meta_color(), Some("#6d28d9"));
        assert_eq!(parsed.profiles[0].preferred_session_id(), Some("tip-2"));
        assert_eq!(parsed.profiles[0].skill_count, Some(12));
        assert!(parsed.profiles[0].has_avatar);
        assert!(parsed.profiles[0].display_name_from_machine);

        assert_eq!(parsed.profiles[1].display_label(), "Code Helper");
        assert_eq!(parsed.profiles[1].preferred_session_id(), Some("last-only"));

        assert_eq!(parsed.profiles[2].display_label(), "Hermes");
        assert_eq!(parsed.profiles[2].preferred_session_id(), None);

        assert_eq!(parsed.profiles[3].display_label(), "Coder Prime");
    }

    #[test]
    fn encode_base64_matches_rfc4648_vectors() {
        assert_eq!(encode_base64(b""), "");
        assert_eq!(encode_base64(b"f"), "Zg==");
        assert_eq!(encode_base64(b"fo"), "Zm8=");
        assert_eq!(encode_base64(b"foo"), "Zm9v");
        assert_eq!(encode_base64(b"foobar"), "Zm9vYmFy");
        assert_eq!(encode_base64(&[0x00, 0xff, 0x80]), "AP+A");
        for sample in [&b""[..], b"f", b"fo", b"foo", b"foobar", &[0x00, 0xff, 0x80]] {
            assert_eq!(decode_base64(&encode_base64(sample)).as_deref(), Some(sample));
        }
        assert!(decode_base64("abc").is_none());
    }

    #[test]
    fn transcript_message_extracts_multimodal_media_urls() {
        let msg: TranscriptMessage = serde_json::from_value(json!({
            "role": "user",
            "content": [
                { "type": "text", "text": "check this" },
                { "type": "image_url", "image_url": { "url": "data:image/png;base64,iVBORw==" } },
                { "type": "image", "path": "C:/tmp/out.png" }
            ]
        }))
        .unwrap();
        assert_eq!(
            msg.media_urls(),
            vec![
                "data:image/png;base64,iVBORw==".to_string(),
                "C:/tmp/out.png".to_string()
            ]
        );
    }

    #[test]
    fn sort_session_rows_orders_recency_desc_then_created_desc() {
        let mut rows = vec![
            SessionListRow {
                id: "s-old-active".into(),
                started_at: Some(json!(100.0)),
                last_active_at: Some(json!(999.0)),
                ..Default::default()
            },
            SessionListRow {
                id: "s-mid-a".into(),
                started_at: Some(json!(200.0)),
                last_active_at: Some(json!(250.0)),
                ..Default::default()
            },
            SessionListRow {
                id: "s-mid-b".into(),
                started_at: Some(json!(250.0)),
                last_active_at: Some(json!(250.0)),
                ..Default::default()
            },
            SessionListRow {
                id: "s-new".into(),
                started_at: Some(json!(300.0)),
                ..Default::default()
            },
            SessionListRow {
                id: "s-none-2".into(),
                ..Default::default()
            },
            SessionListRow {
                id: "s-none-1".into(),
                ..Default::default()
            },
        ];
        sort_session_rows(&mut rows);
        let ids: Vec<&str> = rows.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(
            ids,
            vec![
                "s-old-active",
                "s-new",
                "s-mid-b",
                "s-mid-a",
                "s-none-2",
                "s-none-1"
            ]
        );
    }

    #[test]
    fn merge_session_rows_keeps_live_and_deduplicates_stored() {
        let live = vec![
            SessionListRow {
                id: "live-new".into(),
                title: Some("New live chat".into()),
                started_at: Some(json!(500.0)),
                ..Default::default()
            },
            SessionListRow {
                id: "shared".into(),
                started_at: Some(json!(200.0)),
                ..Default::default()
            },
        ];
        let stored = vec![
            SessionListRow {
                id: "shared".into(),
                title: Some("Stored Title".into()),
                started_at: Some(json!(200.0)),
                last_active_at: Some(json!(600.0)),
                ..Default::default()
            },
            SessionListRow {
                id: "old".into(),
                title: Some("Older".into()),
                started_at: Some(json!(100.0)),
                ..Default::default()
            },
        ];
        let merged = merge_session_rows(live, stored);
        let ids: Vec<&str> = merged.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(ids, vec!["shared", "live-new", "old"]);
        assert_eq!(merged[0].title.as_deref(), Some("Stored Title"));
    }

    #[test]
    fn merge_session_rows_filters_subagents_and_internal_children() {
        let rows = vec![
            SessionListRow {
                id: "human-1".into(),
                source: Some("gui".into()),
                ..Default::default()
            },
            SessionListRow {
                id: "child-1".into(),
                source: Some("subagent".into()),
                parent_session_id: Some("human-1".into()),
                ..Default::default()
            },
            SessionListRow {
                id: "child-2".into(),
                source: Some("gui".into()),
                is_internal_child: Some(true),
                ..Default::default()
            },
            SessionListRow {
                id: "subagent_abc123".into(),
                ..Default::default()
            },
            SessionListRow {
                id: "hidden-1".into(),
                hidden: Some(true),
                ..Default::default()
            },
        ];
        let merged = merge_session_rows(rows, Vec::new());
        let ids: Vec<&str> = merged.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(ids, vec!["human-1"]);
    }

    #[test]
    fn projects_types_and_merge_preserve_membership_and_paths() {
        let raw = serde_json::json!({
            "projects": [{
                "id": "p_1",
                "slug": "alpha",
                "name": "Alpha",
                "primary_path": "/repo/alpha",
                "archived": false,
                "created_at": 1700000000,
                "folders": [{ "path": "/repo/alpha", "label": "main", "is_primary": true }],
                "agents": ["default"]
            }],
            "active_id": "p_1"
        });
        let parsed: ProjectsListResult = serde_json::from_value(raw).unwrap();
        assert_eq!(parsed.active_id.as_deref(), Some("p_1"));
        assert_eq!(parsed.projects.len(), 1);
        assert_eq!(parsed.projects[0].folders[0].path, "/repo/alpha");
        assert!(parsed.projects[0].folders[0].is_primary);

        assert_eq!(
            ProjectMembershipEdit::Assigned("p_1".into()).to_wire_json(),
            serde_json::json!({ "state": "assigned", "project_id": "p_1" })
        );
        assert_eq!(
            ProjectMembershipEdit::Detached.to_wire_json(),
            serde_json::json!({ "state": "detached" })
        );
        assert_eq!(
            ProjectMembershipEdit::Auto.to_wire_json(),
            serde_json::json!({ "state": "auto" })
        );

        let live = vec![SessionListRow {
            id: "s-det".into(),
            project_id: Some(String::new()),
            ..Default::default()
        }];
        let stored = vec![SessionListRow {
            id: "s-det".into(),
            cwd: Some("/repo/alpha".into()),
            git_repo_root: Some("/repo/alpha".into()),
            project_id: Some("p_1".into()),
            ..Default::default()
        }];
        let merged = merge_session_rows(live, stored);
        assert_eq!(merged[0].project_id.as_deref(), Some(""));
        assert_eq!(merged[0].cwd.as_deref(), Some("/repo/alpha"));
        assert_eq!(merged[0].git_repo_root.as_deref(), Some("/repo/alpha"));
    }

    #[test]
    fn transcript_message_display_projections_and_codex_fallback() {
        let msg = TranscriptMessage {
            role: "assistant".into(),
            content: Some(serde_json::json!("")),
            reasoning: Some("**Locating design context**\n\nDev and prod only.".into()),
            display_reasoning: Some(serde_json::json!("**Locating design context**")),
            display_commentary: Some(vec!["Dev and prod only.".into()]),
            codex_message_items: Some(serde_json::json!([
                {
                    "type": "message",
                    "role": "assistant",
                    "phase": "analysis",
                    "content": [{ "type": "output_text", "text": "private analysis" }]
                },
                {
                    "type": "message",
                    "role": "assistant",
                    "phase": "commentary",
                    "content": [{ "type": "output_text", "text": "raw commentary" }]
                },
                {
                    "type": "message",
                    "role": "assistant",
                    "phase": "final",
                    "content": [{ "type": "output_text", "text": "final answer" }]
                }
            ])),
            ..Default::default()
        };
        assert_eq!(msg.resolved_reasoning(), "**Locating design context**");
        assert_eq!(msg.resolved_commentary(), vec!["Dev and prod only."]);
        assert_eq!(msg.codex_final_fallback(), "final answer");

        // Explicit empty display_reasoning overrides raw reasoning.
        let empty_dr = TranscriptMessage {
            role: "assistant".into(),
            reasoning: Some("raw".into()),
            display_reasoning: Some(serde_json::json!("")),
            ..Default::default()
        };
        assert_eq!(empty_dr.resolved_reasoning(), "");

        // No display_commentary -> never promote raw codex commentary sidecars.
        let no_dc = TranscriptMessage {
            role: "assistant".into(),
            codex_message_items: Some(serde_json::json!([
                {
                    "type": "message",
                    "role": "assistant",
                    "phase": "commentary",
                    "content": [{ "type": "output_text", "text": "raw commentary" }]
                }
            ])),
            ..Default::default()
        };
        assert!(no_dc.resolved_commentary().is_empty());
        assert_eq!(no_dc.codex_final_fallback(), "");
    }
}
