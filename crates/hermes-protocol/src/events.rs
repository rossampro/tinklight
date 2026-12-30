use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GatewayEventEnvelope {
    pub event_type: String,
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub seq: Option<u64>,
    #[serde(default)]
    pub execution_generation: Option<u64>,
    #[serde(default)]
    pub timestamp: Option<Value>,
    pub event: GatewayEvent,
}

impl GatewayEventEnvelope {
    pub fn from_value(value: Value) -> Self {
        let event_type = value
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or("unknown")
            .to_string();
        let session_id = value
            .get("session_id")
            .and_then(Value::as_str)
            .map(ToString::to_string)
            .or_else(|| {
                value
                    .get("payload")
                    .and_then(|p| p.get("session_id"))
                    .and_then(Value::as_str)
                    .map(ToString::to_string)
            });
        let seq = value.get("seq").and_then(Value::as_u64);
        let execution_generation = value.get("execution_generation").and_then(Value::as_u64);
        let timestamp = value.get("ts").or_else(|| value.get("timestamp")).cloned();
        let payload = value
            .get("payload")
            .cloned()
            .unwrap_or_else(|| value.clone());

        let event = parse_event(&event_type, payload);
        Self {
            event_type,
            session_id,
            seq,
            execution_generation,
            timestamp,
            event,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum GatewayEvent {
    GatewayReady {
        replay_epoch: Option<String>,
        skin: Option<Value>,
        raw: Value,
    },
    MessageStart {
        raw: Value,
    },
    MessageDelta {
        text: String,
        turn_id: Option<String>,
    },
    MessageInterim {
        text: String,
        already_streamed: bool,
    },
    MessageComplete {
        text: Option<String>,
        reasoning: Option<String>,
        status: Option<String>,
        error: Option<String>,
        usage: Option<Value>,
        raw: Value,
    },
    ThinkingDelta {
        text: String,
    },
    ReasoningDelta {
        text: String,
    },
    MoaProgress {
        kind: String,
        label: Option<String>,
        index: Option<u64>,
        count: Option<u64>,
        text: Option<String>,
    },
    TodoUpdated {
        todos: Vec<Value>,
        revision: Option<u64>,
    },
    SessionControlUpdate {
        control: Value,
    },
    PromptSuggestion {
        text: Option<String>,
        clear: bool,
    },
    ReviewSummary {
        text: String,
    },
    ToolStart {
        tool_id: String,
        name: String,
        context: Option<String>,
        args: Option<Value>,
    },
    ToolGenerating {
        tool_id: Option<String>,
        name: Option<String>,
        delta: Option<String>,
    },
    ToolProgress {
        tool_id: Option<String>,
        text: Option<String>,
    },
    ToolComplete {
        tool_id: String,
        name: String,
        duration_s: Option<f64>,
        summary: Option<String>,
        result_text: Option<String>,
        result: Option<Value>,
        image_path: Option<String>,
    },
    SessionInfo {
        raw: Value,
    },
    SessionTitle {
        session_id: String,
        title: String,
    },
    SessionUsage {
        input_tokens: Option<u64>,
        output_tokens: Option<u64>,
        raw: Value,
    },
    StatusUpdate {
        kind: Option<String>,
        text: Option<String>,
        raw: Value,
    },
    RequestCancel {
        id: String,
        method: String,
        reason: String,
    },
    ApprovalCancelled {
        session_id: String,
        request_ids: Vec<String>,
        reason: String,
    },
    Subagent {
        kind: String,
        raw: Value,
    },
    PreviewOpen {
        url: String,
        label: Option<String>,
    },
    PreviewClose {
        url: Option<String>,
    },
    ProjectsChanged {
        raw: Value,
    },
    ApprovalRequest {
        raw: Value,
    },
    ApprovalSettled {
        prompt_id: String,
    },
    ClarifyRequest {
        raw: Value,
    },
    ClarifySettled {
        prompt_id: String,
    },
    ConnectionRequest {
        raw: Value,
    },
    ConnectionUpdate {
        raw: Value,
    },
    Unknown {
        event_type: String,
        raw: Value,
    },
}

fn opt_str(v: &Value, key: &str) -> Option<String> {
    v.get(key).and_then(Value::as_str).map(ToString::to_string)
}

fn parse_event(event_type: &str, p: Value) -> GatewayEvent {
    match event_type {
        "gateway.ready" => GatewayEvent::GatewayReady {
            replay_epoch: opt_str(&p, "replay_epoch"),
            skin: p.get("skin").cloned(),
            raw: p,
        },
        "message.start" => GatewayEvent::MessageStart { raw: p },
        "message.delta" => GatewayEvent::MessageDelta {
            text: opt_str(&p, "text")
                .or_else(|| opt_str(&p, "delta"))
                .unwrap_or_default(),
            turn_id: opt_str(&p, "turn_id"),
        },
        "message.interim" => GatewayEvent::MessageInterim {
            text: opt_str(&p, "text").unwrap_or_default(),
            already_streamed: p
                .get("already_streamed")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        },
        "message.complete" => GatewayEvent::MessageComplete {
            text: opt_str(&p, "text"),
            reasoning: opt_str(&p, "reasoning"),
            status: opt_str(&p, "status"),
            error: opt_str(&p, "error"),
            usage: p.get("usage").cloned(),
            raw: p,
        },
        "thinking.delta" => GatewayEvent::ThinkingDelta {
            text: opt_str(&p, "text")
                .or_else(|| opt_str(&p, "delta"))
                .unwrap_or_default(),
        },
        "reasoning.delta" | "reasoning.available" => GatewayEvent::ReasoningDelta {
            text: opt_str(&p, "text")
                .or_else(|| opt_str(&p, "delta"))
                .unwrap_or_default(),
        },
        "moa.reference" | "moa.progress" | "moa.phase" | "moa.aggregating" => {
            GatewayEvent::MoaProgress {
                kind: event_type.to_string(),
                label: opt_str(&p, "label").or_else(|| opt_str(&p, "phase")),
                index: p.get("index").and_then(Value::as_u64),
                count: p.get("count").and_then(Value::as_u64),
                text: opt_str(&p, "text"),
            }
        }
        "todo.updated" => {
            let todos = p
                .get("todos")
                .or_else(|| p.get("items"))
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let revision = p.get("revision").and_then(Value::as_u64);
            GatewayEvent::TodoUpdated { todos, revision }
        }
        "session.control.update" => {
            let control = p.get("control").cloned().unwrap_or(p);
            GatewayEvent::SessionControlUpdate { control }
        }
        "prompt.suggestion" => {
            let clear = p.get("clear").and_then(Value::as_bool).unwrap_or(false);
            let text = opt_str(&p, "text")
                .or_else(|| opt_str(&p, "suggestion"))
                .filter(|s| !s.trim().is_empty());
            let clear = clear || text.is_none();
            GatewayEvent::PromptSuggestion { text, clear }
        }
        "review.summary" => GatewayEvent::ReviewSummary {
            text: opt_str(&p, "text")
                .or_else(|| opt_str(&p, "message"))
                .unwrap_or_default(),
        },
        "tool.start" => GatewayEvent::ToolStart {
            tool_id: opt_str(&p, "tool_id").unwrap_or_default(),
            name: opt_str(&p, "name").unwrap_or_default(),
            context: opt_str(&p, "context"),
            args: p.get("args").cloned(),
        },
        "tool.generating" => GatewayEvent::ToolGenerating {
            tool_id: opt_str(&p, "tool_id"),
            name: opt_str(&p, "name"),
            delta: opt_str(&p, "delta").or_else(|| opt_str(&p, "text")),
        },
        "tool.progress" => GatewayEvent::ToolProgress {
            tool_id: opt_str(&p, "tool_id"),
            text: opt_str(&p, "text").or_else(|| opt_str(&p, "message")),
        },
        "tool.complete" => GatewayEvent::ToolComplete {
            tool_id: opt_str(&p, "tool_id").unwrap_or_default(),
            name: opt_str(&p, "name").unwrap_or_default(),
            duration_s: p.get("duration_s").and_then(Value::as_f64),
            summary: opt_str(&p, "summary"),
            result_text: opt_str(&p, "result_text"),
            result: p.get("result").cloned(),
            image_path: opt_str(&p, "image_path"),
        },
        "session.info" => GatewayEvent::SessionInfo { raw: p },
        "session.title" => GatewayEvent::SessionTitle {
            session_id: opt_str(&p, "session_id").unwrap_or_default(),
            title: opt_str(&p, "title").unwrap_or_default(),
        },
        "session.usage" => GatewayEvent::SessionUsage {
            input_tokens: p.get("input_tokens").and_then(Value::as_u64),
            output_tokens: p.get("output_tokens").and_then(Value::as_u64),
            raw: p,
        },
        "status.update" => GatewayEvent::StatusUpdate {
            kind: opt_str(&p, "kind"),
            text: opt_str(&p, "text").or_else(|| opt_str(&p, "status")),
            raw: p,
        },
        "request.cancel" => GatewayEvent::RequestCancel {
            id: opt_str(&p, "id").unwrap_or_default(),
            method: opt_str(&p, "method").unwrap_or_default(),
            reason: opt_str(&p, "reason").unwrap_or_default(),
        },
        "approval.cancelled" => GatewayEvent::ApprovalCancelled {
            session_id: opt_str(&p, "session_id").unwrap_or_default(),
            request_ids: p
                .get("request_ids")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .map(ToString::to_string)
                        .collect()
                })
                .unwrap_or_default(),
            reason: opt_str(&p, "reason").unwrap_or_default(),
        },
        "preview.open" => GatewayEvent::PreviewOpen {
            url: opt_str(&p, "url").unwrap_or_default(),
            label: opt_str(&p, "label"),
        },
        "preview.close" => GatewayEvent::PreviewClose {
            url: opt_str(&p, "url"),
        },
        "projects.changed" => GatewayEvent::ProjectsChanged { raw: p },
        "approval.request" => GatewayEvent::ApprovalRequest { raw: p },
        "approval.settled" => GatewayEvent::ApprovalSettled {
            prompt_id: opt_str(&p, "prompt_id")
                .or_else(|| opt_str(&p, "request_id"))
                .unwrap_or_default(),
        },
        "clarify.request" => GatewayEvent::ClarifyRequest { raw: p },
        "clarify.settled" => GatewayEvent::ClarifySettled {
            prompt_id: opt_str(&p, "prompt_id")
                .or_else(|| opt_str(&p, "request_id"))
                .unwrap_or_default(),
        },
        "connection.request" => GatewayEvent::ConnectionRequest { raw: p },
        "connection.update" => GatewayEvent::ConnectionUpdate { raw: p },
        t if t.starts_with("subagent.") => GatewayEvent::Subagent {
            kind: t.to_string(),
            raw: p,
        },
        other => GatewayEvent::Unknown {
            event_type: other.to_string(),
            raw: p,
        },
    }
}
