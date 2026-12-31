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
    Error {
        message: String,
        code: Option<String>,
        raw: Value,
    },
    Notice {
        message: String,
    },
    NotificationShow {
        key: Option<String>,
        text: String,
        detail: Option<String>,
        level: String,
        kind: String,
        ttl_ms: Option<u64>,
    },
    NotificationClear {
        key: String,
        scope: Option<String>,
    },
    SideAgentComplete {
        kind: String,
        task_id: Option<String>,
        question: Option<String>,
        text: String,
    },
    PluginCard {
        plugin_id: String,
        card_id: String,
        text: String,
    },
    SessionReclaimed {
        session_id: String,
        stored_session_id: Option<String>,
        reason: Option<String>,
    },
    SessionReplayGap {
        session_id: Option<String>,
    },
    SessionUpdated {
        raw: Value,
    },
    SessionsChanged {
        raw: Value,
    },
    LiveSyncChanged {
        kind: String,
        raw: Value,
    },
    ToolOutputRisk {
        tool_id: String,
        name: String,
        risk: String,
        findings: Vec<String>,
        redacted: bool,
    },
    MessageReaction {
        row_id: i64,
        reactions: Vec<String>,
        role: Option<String>,
    },
    PaneReveal {
        pane: String,
    },
    BrowserProgress {
        message: String,
        level: Option<String>,
    },
    BillingStepUp {
        verification_url: String,
        user_code: String,
    },
    AgentTerminalOutput {
        process_id: String,
        chunk: String,
    },
    TerminalClose {
        process_id: String,
    },
    SkinChanged {
        skin: Value,
    },
    DisplayInstallLog {
        profile_key: String,
        line: String,
    },
    DisplayInstallDone {
        profile_key: String,
        code: i32,
        status: Value,
    },
    PreviewRestartProgress {
        task_id: String,
        text: String,
        level: Option<String>,
    },
    PreviewRestartComplete {
        task_id: String,
        text: String,
    },
    OnboardingEnded {
        run_id: String,
        stored_session_id: String,
        outcome: String,
    },
    SetupReady {
        provider_configured: bool,
        inference_provider: String,
        error: String,
        raw: Value,
    },
    FreeTierChallenge {
        url: Option<String>,
        raw: Value,
    },
    TipShow {
        selector: String,
        text: String,
        title: Option<String>,
        side: Option<String>,
    },
    Reaction {
        kind: String,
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
        "error" => GatewayEvent::Error {
            message: opt_str(&p, "message")
                .or_else(|| opt_str(&p, "error"))
                .unwrap_or_else(|| "Hermes reported an error".to_string()),
            code: opt_str(&p, "code"),
            raw: p,
        },
        "notice" => GatewayEvent::Notice {
            message: opt_str(&p, "message")
                .or_else(|| opt_str(&p, "text"))
                .unwrap_or_default(),
        },
        "notification.show" => GatewayEvent::NotificationShow {
            key: opt_str(&p, "key"),
            text: opt_str(&p, "text").unwrap_or_default(),
            detail: opt_str(&p, "detail"),
            level: opt_str(&p, "level").unwrap_or_else(|| "info".to_string()),
            kind: opt_str(&p, "kind").unwrap_or_else(|| "ttl".to_string()),
            ttl_ms: p.get("ttl_ms").and_then(Value::as_u64),
        },
        "notification.clear" => GatewayEvent::NotificationClear {
            key: opt_str(&p, "key").unwrap_or_default(),
            scope: opt_str(&p, "scope"),
        },
        "btw.complete" | "background.complete" => GatewayEvent::SideAgentComplete {
            kind: event_type.to_string(),
            task_id: opt_str(&p, "task_id"),
            question: opt_str(&p, "question"),
            text: opt_str(&p, "text").unwrap_or_default(),
        },
        "plugin.card" => GatewayEvent::PluginCard {
            plugin_id: opt_str(&p, "plugin_id").unwrap_or_default(),
            card_id: opt_str(&p, "card_id").unwrap_or_default(),
            text: opt_str(&p, "text").unwrap_or_default(),
        },
        "session.reclaimed" => GatewayEvent::SessionReclaimed {
            session_id: opt_str(&p, "session_id").unwrap_or_default(),
            stored_session_id: opt_str(&p, "stored_session_id"),
            reason: opt_str(&p, "reason"),
        },
        "session.replay_gap" => GatewayEvent::SessionReplayGap {
            session_id: opt_str(&p, "session_id"),
        },
        "session.updated" => GatewayEvent::SessionUpdated { raw: p },
        "sessions.changed" => GatewayEvent::SessionsChanged { raw: p },
        "cron.changed"
        | "groups.changed"
        | "skills.changed"
        | "platforms.changed"
        | "pairing.changed"
        | "model_catalog.changed"
        | "provider.auth.changed" => GatewayEvent::LiveSyncChanged {
            kind: event_type.to_string(),
            raw: p,
        },
        "tool.output_risk" => GatewayEvent::ToolOutputRisk {
            tool_id: opt_str(&p, "tool_id").unwrap_or_default(),
            name: opt_str(&p, "name").unwrap_or_default(),
            risk: opt_str(&p, "risk").unwrap_or_else(|| "high".to_string()),
            findings: p
                .get("findings")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .map(ToString::to_string)
                        .collect()
                })
                .unwrap_or_default(),
            redacted: p.get("redacted").and_then(Value::as_bool).unwrap_or(false),
        },
        "message.reaction" => {
            let reactions = p
                .get("reactions")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(|el| {
                            el.as_str()
                                .or_else(|| el.get("emoji").and_then(Value::as_str))
                                .map(ToString::to_string)
                        })
                        .collect()
                })
                .unwrap_or_default();
            GatewayEvent::MessageReaction {
                row_id: p.get("row_id").and_then(Value::as_i64).unwrap_or(0),
                reactions,
                role: opt_str(&p, "role"),
            }
        }
        "pane.reveal" => GatewayEvent::PaneReveal {
            pane: opt_str(&p, "pane").unwrap_or_default(),
        },
        "browser.progress" => GatewayEvent::BrowserProgress {
            message: opt_str(&p, "message").unwrap_or_default(),
            level: opt_str(&p, "level"),
        },
        "billing.step_up.verification" => GatewayEvent::BillingStepUp {
            verification_url: opt_str(&p, "verification_url").unwrap_or_default(),
            user_code: opt_str(&p, "user_code").unwrap_or_default(),
        },
        "agent.terminal.output" => GatewayEvent::AgentTerminalOutput {
            process_id: opt_str(&p, "process_id").unwrap_or_default(),
            chunk: opt_str(&p, "chunk").unwrap_or_default(),
        },
        "terminal.close" => GatewayEvent::TerminalClose {
            process_id: opt_str(&p, "process_id").unwrap_or_default(),
        },
        "skin.changed" => GatewayEvent::SkinChanged { skin: p },
        "display.install.log" => GatewayEvent::DisplayInstallLog {
            profile_key: opt_str(&p, "profile_key").unwrap_or_default(),
            line: opt_str(&p, "line").unwrap_or_default(),
        },
        "display.install.done" => GatewayEvent::DisplayInstallDone {
            profile_key: opt_str(&p, "profile_key").unwrap_or_default(),
            code: p.get("code").and_then(Value::as_i64).unwrap_or(-1) as i32,
            status: p.get("status").cloned().unwrap_or(Value::Null),
        },
        "preview.restart.progress" => GatewayEvent::PreviewRestartProgress {
            task_id: opt_str(&p, "task_id").unwrap_or_default(),
            text: opt_str(&p, "text").unwrap_or_default(),
            level: opt_str(&p, "level"),
        },
        "preview.restart.complete" => GatewayEvent::PreviewRestartComplete {
            task_id: opt_str(&p, "task_id").unwrap_or_default(),
            text: opt_str(&p, "text").unwrap_or_default(),
        },
        "onboarding.ended" => GatewayEvent::OnboardingEnded {
            run_id: opt_str(&p, "run_id").unwrap_or_default(),
            stored_session_id: opt_str(&p, "stored_session_id").unwrap_or_default(),
            outcome: opt_str(&p, "outcome").unwrap_or_default(),
        },
        "setup.ready" => GatewayEvent::SetupReady {
            provider_configured: p
                .get("provider_configured")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            inference_provider: opt_str(&p, "inference_provider").unwrap_or_default(),
            error: opt_str(&p, "error").unwrap_or_default(),
            raw: p,
        },
        "free_tier.challenge" => GatewayEvent::FreeTierChallenge {
            url: opt_str(&p, "url"),
            raw: p,
        },
        "tip.show" => GatewayEvent::TipShow {
            selector: opt_str(&p, "selector").unwrap_or_default(),
            text: opt_str(&p, "text").unwrap_or_default(),
            title: opt_str(&p, "title"),
            side: opt_str(&p, "side"),
        },
        "reaction" => GatewayEvent::Reaction {
            kind: opt_str(&p, "kind").unwrap_or_else(|| "vibe".to_string()),
        },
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_tier1_and_tier2_gateway_events() {
        let err = GatewayEventEnvelope::from_value(json!({
            "type": "error",
            "session_id": "s1",
            "payload": { "message": "disk full", "code": "disk_full" }
        }));
        assert!(matches!(err.event, GatewayEvent::Error { ref message, ref code, .. }
            if message == "disk full" && code.as_deref() == Some("disk_full")));

        let notif = GatewayEventEnvelope::from_value(json!({
            "type": "notification.show",
            "payload": { "key": "credits.low", "text": "Low credits", "level": "warn", "kind": "sticky" }
        }));
        assert!(matches!(notif.event, GatewayEvent::NotificationShow { ref key, ref level, .. }
            if key.as_deref() == Some("credits.low") && level == "warn"));

        let clr = GatewayEventEnvelope::from_value(json!({
            "type": "notification.clear",
            "payload": { "key": "credits.low", "scope": "account" }
        }));
        assert!(matches!(clr.event, GatewayEvent::NotificationClear { ref key, ref scope }
            if key == "credits.low" && scope.as_deref() == Some("account")));

        let btw = GatewayEventEnvelope::from_value(json!({
            "type": "btw.complete",
            "session_id": "s1",
            "payload": { "task_id": "t1", "question": "why?", "text": "because" }
        }));
        assert!(matches!(btw.event, GatewayEvent::SideAgentComplete { ref kind, ref text, .. }
            if kind == "btw.complete" && text == "because"));

        let card = GatewayEventEnvelope::from_value(json!({
            "type": "plugin.card",
            "session_id": "s1",
            "payload": { "plugin_id": "my-plug", "card_id": "c1", "text": "hello" }
        }));
        assert!(matches!(card.event, GatewayEvent::PluginCard { ref plugin_id, ref card_id, ref text }
            if plugin_id == "my-plug" && card_id == "c1" && text == "hello"));

        let react = GatewayEventEnvelope::from_value(json!({
            "type": "message.reaction",
            "session_id": "s1",
            "payload": { "row_id": 42, "role": "assistant", "reactions": ["👍", { "emoji": "❤️" }] }
        }));
        match react.event {
            GatewayEvent::MessageReaction { row_id, reactions, role } => {
                assert_eq!(row_id, 42);
                assert_eq!(reactions, vec!["👍", "❤️"]);
                assert_eq!(role.as_deref(), Some("assistant"));
            }
            other => panic!("expected MessageReaction, got {other:?}"),
        }

        let risk = GatewayEventEnvelope::from_value(json!({
            "type": "tool.output_risk",
            "session_id": "s1",
            "payload": { "tool_id": "tc1", "name": "terminal", "risk": "high", "findings": ["secret"], "redacted": true }
        }));
        assert!(matches!(risk.event, GatewayEvent::ToolOutputRisk { redacted: true, ref findings, .. }
            if findings == &vec!["secret".to_string()]));

        let sync = GatewayEventEnvelope::from_value(json!({
            "type": "cron.changed",
            "payload": {}
        }));
        assert!(matches!(sync.event, GatewayEvent::LiveSyncChanged { ref kind, .. } if kind == "cron.changed"));

        let pane = GatewayEventEnvelope::from_value(json!({
            "type": "pane.reveal",
            "session_id": "s1",
            "payload": { "pane": "review" }
        }));
        assert!(matches!(pane.event, GatewayEvent::PaneReveal { ref pane } if pane == "review"));

        let stepup = GatewayEventEnvelope::from_value(json!({
            "type": "billing.step_up.verification",
            "payload": { "verification_url": "https://example.com", "user_code": "ABCD-1234" }
        }));
        assert!(matches!(stepup.event, GatewayEvent::BillingStepUp { ref user_code, .. } if user_code == "ABCD-1234"));

        let term = GatewayEventEnvelope::from_value(json!({
            "type": "agent.terminal.output",
            "session_id": "s1",
            "payload": { "process_id": "proc-1", "chunk": "hello\n" }
        }));
        assert!(matches!(term.event, GatewayEvent::AgentTerminalOutput { ref process_id, ref chunk }
            if process_id == "proc-1" && chunk == "hello\n"));

        let skin = GatewayEventEnvelope::from_value(json!({
            "type": "skin.changed",
            "payload": { "name": "neon", "colors": {} }
        }));
        assert!(matches!(skin.event, GatewayEvent::SkinChanged { .. }));

        let dlog = GatewayEventEnvelope::from_value(json!({
            "type": "display.install.log",
            "payload": { "profile_key": "default", "line": "installing..." }
        }));
        assert!(matches!(dlog.event, GatewayEvent::DisplayInstallLog { ref line, .. } if line == "installing..."));

        let ddone = GatewayEventEnvelope::from_value(json!({
            "type": "display.install.done",
            "payload": { "profile_key": "default", "code": 0, "status": { "installed": true } }
        }));
        assert!(matches!(ddone.event, GatewayEvent::DisplayInstallDone { code: 0, .. }));

        let tip = GatewayEventEnvelope::from_value(json!({
            "type": "tip.show",
            "session_id": "s1",
            "payload": { "selector": "#composer", "title": "Tip", "text": "Type / for commands" }
        }));
        assert!(matches!(tip.event, GatewayEvent::TipShow { ref title, ref text, .. }
            if title.as_deref() == Some("Tip") && text == "Type / for commands"));

        let react = GatewayEventEnvelope::from_value(json!({
            "type": "reaction",
            "session_id": "s1",
            "payload": { "kind": "vibe" }
        }));
        assert!(matches!(react.event, GatewayEvent::Reaction { ref kind } if kind == "vibe"));
    }
}
