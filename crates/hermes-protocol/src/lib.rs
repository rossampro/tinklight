pub mod catalog;
pub mod events;
pub mod fuzzy;
pub mod rpc;
pub mod server_requests;
pub mod slash;
pub mod types;

pub use events::{GatewayEvent, GatewayEventEnvelope};
pub use fuzzy::{FuzzyMatch, fuzzy_rank, fuzzy_score};
pub use rpc::{
    APPROVAL_RESPOND_TIMEOUT_MS, CANONICAL_GATEWAY_PROTOCOL, CANONICAL_TICKET_SUBPROTOCOL_PREFIX,
    DEFAULT_REQUEST_TIMEOUT_MS, InboundFrame, JSON_RPC_INTERNAL_ERROR, JSON_RPC_METHOD_NOT_FOUND,
    JSON_RPC_SESSION_NOT_SHOWN, RpcErrorPayload, RpcReplyFrame, RpcRequestFrame,
    WS_CLOSE_GATEWAY_LOST, WS_CLOSE_GATEWAY_UNAVAILABLE, classify_inbound_frame,
    is_undelivered_correction_refusal,
};
pub use server_requests::{
    ApprovalChoice, ApprovalParams, ClarifyParams, ClarifyQuestion, DeviceAuthorizeParams,
    DeviceCancelParams, DeviceExecParams, DeviceReleaseParams, DisplayInstallSudoParams,
    SecretParams, ServerRequestKind, SetupBeatParams, SudoParams, ThemePickParams,
    VaultCodeParams, VaultSaveLoginParams, VaultUnlockParams,
};
pub use slash::{
    CommandCatalogMeta, CommandsCatalogResult, DesktopActionId, DesktopCommandSurface,
    DesktopPickerId, DesktopSlashSuggestion, DesktopUnavailableReason, canonical_slash_name,
    filter_desktop_catalog_suggestions, is_desktop_slash_command,
    is_desktop_slash_extension_command, is_desktop_slash_suggestion, lookup_command_surface,
    offline_slash_suggestions,
};
pub use types::*;

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::path::PathBuf;

    fn workspace_root() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
    }

    #[test]
    fn openrpc_catalog_matches_source() {
        let path = workspace_root().join("schemas/gateway-contract.openrpc.json");
        let raw = std::fs::read_to_string(&path).expect("openrpc json readable");
        let doc: serde_json::Value = serde_json::from_str(&raw).expect("openrpc valid json");

        let methods = doc["methods"].as_array().unwrap().len();
        let canonical = doc["x-canonical-methods"].as_array().unwrap().len();
        let srq = doc["x-server-requests"].as_array().unwrap().len();
        let notifs = doc["x-notifications"].as_array().unwrap().len();
        let schemas = doc["components"]["schemas"].as_object().unwrap().len();

        assert_eq!(catalog::RPC_METHODS.len(), methods);
        assert_eq!(catalog::CANONICAL_METHODS.len(), canonical);
        assert_eq!(catalog::SERVER_REQUEST_METHODS.len(), srq);
        assert_eq!(catalog::NOTIFICATION_TYPES.len(), notifs);
        assert_eq!(catalog::SCHEMA_COUNT, schemas);
        assert!(catalog::CANONICAL_METHODS.contains(&"prompt.submit"));
        assert!(catalog::SERVER_REQUEST_METHODS.contains(&"approval"));
    }

    #[test]
    fn slash_registry_matches_source_and_keeps_extensions() {
        let path = workspace_root().join("schemas/desktop-slash-registry.json");
        let raw = std::fs::read_to_string(&path).expect("slash registry readable");
        let doc: serde_json::Map<String, serde_json::Value> =
            serde_json::from_str(&raw).expect("slash registry valid json");
        assert_eq!(catalog::DESKTOP_SLASH_REGISTRY.len(), doc.len());

        // Built-in terminal/messaging noise is hidden from suggestions.
        assert!(!is_desktop_slash_suggestion("/clear"));
        assert!(!is_desktop_slash_suggestion("/mute"));
        assert!(!is_desktop_slash_command("/exit"));

        // Non-built-ins (user skills, quick commands) always pass through both paths.
        assert!(is_desktop_slash_extension_command("/my-custom-skill"));
        assert!(is_desktop_slash_suggestion("/my-custom-skill"));
        assert!(is_desktop_slash_command("/my-custom-skill"));

        // Live catalog filtering preserves extensions even without metadata.
        let cat = CommandsCatalogResult {
            pairs: vec![
                vec!["/clear".into(), "terminal clear".into()],
                vec!["/my-custom-skill".into(), "User skill".into()],
                vec!["/help".into(), "Show help".into()],
            ],
            ..Default::default()
        };
        let filtered = filter_desktop_catalog_suggestions(&cat);
        let names: Vec<&str> = filtered.iter().map(|s| s.name.as_str()).collect();
        assert!(!names.contains(&"/clear"));
        assert!(names.contains(&"/my-custom-skill"));
        assert!(names.contains(&"/help"));
    }

    #[test]
    fn classifies_inbound_json_rpc_frames() {
        let resp = r#"{"jsonrpc":"2.0","id":"r1","result":{"ok":true}}"#;
        match classify_inbound_frame(resp).unwrap() {
            InboundFrame::Response { id, result, error } => {
                assert_eq!(id, "r1");
                assert_eq!(result.unwrap()["ok"], true);
                assert!(error.is_none());
            }
            other => panic!("expected Response, got {other:?}"),
        }

        let evt = r#"{"jsonrpc":"2.0","method":"event","params":{"type":"message.delta","session_id":"s1","payload":{"text":"hi"}}}"#;
        match classify_inbound_frame(evt).unwrap() {
            InboundFrame::Event(env) => {
                assert_eq!(env.event_type, "message.delta");
                assert_eq!(env.session_id.as_deref(), Some("s1"));
                match env.event {
                    GatewayEvent::MessageDelta { text, .. } => assert_eq!(text, "hi"),
                    other => panic!("expected MessageDelta, got {other:?}"),
                }
            }
            other => panic!("expected Event, got {other:?}"),
        }

        let srq = r#"{"jsonrpc":"2.0","id":"srq-7","method":"approval","params":{"session_id":"s1","command":"rm -rf x"}}"#;
        match classify_inbound_frame(srq).unwrap() {
            InboundFrame::ServerRequest { id, method, params } => {
                assert_eq!(id, "srq-7");
                assert_eq!(method, "approval");
                assert_eq!(params["command"], "rm -rf x");
            }
            other => panic!("expected ServerRequest, got {other:?}"),
        }

        let err = r#"{"jsonrpc":"2.0","error":{"code":-32700,"message":"parse error"}}"#;
        match classify_inbound_frame(err).unwrap() {
            InboundFrame::UncorrelatedError(e) => assert_eq!(e.code, Some(-32700)),
            other => panic!("expected UncorrelatedError, got {other:?}"),
        }
    }

    #[test]
    fn correction_refusal_and_gone_session_helpers() {
        let refusal = RpcErrorPayload {
            code: Some(4001),
            message: "stale".into(),
            data: Some(json!({"reason": "stale_generation"})),
        };
        assert!(is_undelivered_correction_refusal(&refusal));
        assert!(is_gone_session_error(Some(4404), "any"));
        assert!(is_gone_session_error(None, "Session not found"));
        assert!(!is_gone_session_error(Some(5000), "network timeout"));
    }

    #[test]
    fn canonical_request_params_match_openrpc_schemas() {
        let path = workspace_root().join("schemas/gateway-contract.openrpc.json");
        let raw = std::fs::read_to_string(&path).expect("openrpc json readable");
        let doc: serde_json::Value = serde_json::from_str(&raw).expect("openrpc valid json");
        let schemas = doc["components"]["schemas"].as_object().unwrap();

        let assert_schema = |schema_name: &str, value: serde_json::Value| {
            let schema = schemas
                .get(schema_name)
                .unwrap_or_else(|| panic!("missing schema {schema_name}"));
            let props = schema["properties"].as_object().unwrap();
            let obj = value.as_object().expect("serialized params object");
            for key in obj.keys() {
                assert!(
                    props.contains_key(key),
                    "{schema_name}: unexpected key '{key}'"
                );
            }
            if let Some(req) = schema.get("required").and_then(|v| v.as_array()) {
                for r in req {
                    let rkey = r.as_str().unwrap();
                    assert!(
                        obj.contains_key(rkey),
                        "{schema_name}: missing required key '{rkey}'"
                    );
                }
            }
        };

        let mut create = SessionCreateParams::desktop(None);
        create.request_id = Some("req-1".into());
        create.title = Some("Bot Chat".into());
        create.hidden = Some(true);
        create.follow_profile_config = Some(true);
        assert_schema(
            "CanonicalCreateParams",
            serde_json::to_value(create).unwrap(),
        );

        assert_schema(
            "ProfilesCreateParams",
            serde_json::to_value(ProfilesCreateParams {
                name: "helper".into(),
                description: Some("A helper".into()),
                soul: Some("Be concise.".into()),
                model: None,
                provider: None,
                share_auth: Some(true),
                mirror_credentials: Some(true),
            })
            .unwrap(),
        );

        assert_schema(
            "ProfilesConfigureParams",
            serde_json::to_value(ProfilesConfigureParams {
                name: Some("helper".into()),
                ui_meta: Some(json!({ "hermes-bots": { "title": "Helper" } })),
                ui_meta_expected_revisions: Some(json!({ "hermes-bots": 0 })),
                soul: Some("Updated soul".into()),
                description: Some("Updated".into()),
                model: None,
                provider: None,
            })
            .unwrap(),
        );

        let submit_json = serde_json::to_value(PromptSubmitParams {
            session_id: "s1".into(),
            text: "hi".into(),
            profile: None,
            submission_id: "sub-1".into(),
            queued: Some(true),
            attachments: Some(vec![PromptAttachmentRef {
                path: "/tmp/a.png".into(),
                mime: "image/png".into(),
            }]),
            reply_to: Some(json!({ "message_id": "m1", "preview": "hello" })),
            goal_resume: Some("goal-1".into()),
            api_text: None,
            surface: Some("voice-live".into()),
            voice_context: Some("user said hi".into()),
        })
        .unwrap();
        assert_eq!(submit_json["surface"], "voice-live");
        assert!(submit_json.get("client_surface").is_none());
        assert_schema("CanonicalSubmitParams", submit_json);

        assert_schema(
            "CanonicalSteerQueuedParams",
            serde_json::to_value(PromptSteerQueuedParams {
                session_id: "s1".into(),
                profile: None,
                admission_id: "adm-1".into(),
            })
            .unwrap(),
        );

        assert_schema(
            "PromptCancelParams",
            serde_json::to_value(PromptCancelParams {
                session_id: "s1".into(),
                profile: None,
                admission_id: Some("adm-1".into()),
                input_id: None,
            })
            .unwrap(),
        );

        assert_schema(
            "SessionParams",
            serde_json::to_value(SubagentListParams {
                session_id: "s1".into(),
                profile: Some("default".into()),
            })
            .unwrap(),
        );

        assert_schema(
            "SubagentIdParams",
            serde_json::to_value(SubagentIdParams {
                session_id: "s1".into(),
                subagent_id: "sub-1".into(),
                profile: None,
            })
            .unwrap(),
        );

        assert_schema(
            "CanonicalListParams",
            serde_json::to_value(SessionListParams {
                profile: Some("default".into()),
                scope: Some("stored".into()),
                title: None,
                limit: Some(100),
                include_hidden: None,
                picker: Some(true),
            })
            .unwrap(),
        );

        assert_schema(
            "SubagentSteerParams",
            serde_json::to_value(SubagentSteerParams {
                session_id: "s1".into(),
                subagent_id: "sub-1".into(),
                text: "focus on tests".into(),
                profile: None,
            })
            .unwrap(),
        );

        assert_schema(
            "CanonicalCorrectionParams",
            serde_json::to_value(SessionSteerParams {
                session_id: "s1".into(),
                profile: None,
                execution_generation: 2,
                text: "steer here".into(),
                attachments: None,
            })
            .unwrap(),
        );

        assert_schema(
            "CanonicalReplaceQueuedParams",
            serde_json::to_value(PromptReplaceQueuedParams {
                session_id: "s1".into(),
                profile: None,
                admission_id: "adm-1".into(),
                submission_id: "sub-2".into(),
                text: "edited".into(),
            })
            .unwrap(),
        );

        assert_schema(
            "PromptResolveUnknownParams",
            serde_json::to_value(PromptResolveUnknownParams {
                session_id: "s1".into(),
                admission_id: "adm-1".into(),
                execution_generation: 2,
            })
            .unwrap(),
        );

        assert_schema(
            "PromptHistoryAddParams",
            serde_json::to_value(PromptHistoryAddParams {
                profile: None,
                text: "hello".into(),
            })
            .unwrap(),
        );

        assert_schema(
            "SessionWorkspaceMoveParams",
            serde_json::to_value(SessionWorkspaceMoveParams {
                profile: None,
                session_key: "s1".into(),
                cwd: "/tmp".into(),
            })
            .unwrap(),
        );

        assert_schema(
            "SessionContextBreakdownParams",
            serde_json::to_value(SessionContextBreakdownParams {
                session_id: "s1".into(),
                profile: None,
            })
            .unwrap(),
        );

        assert_schema(
            "ApprovalSaveRuleParams",
            serde_json::to_value(ApprovalSaveRuleParams {
                session_id: "s1".into(),
                profile: None,
                request_id: "req-1".into(),
            })
            .unwrap(),
        );

        assert_schema(
            "RollbackSessionDiffParams",
            serde_json::to_value(RollbackSessionDiffParams {
                session_id: "s1".into(),
                profile: None,
            })
            .unwrap(),
        );

        assert_schema(
            "ProviderAuthRefreshParams",
            serde_json::to_value(ProviderAuthRefreshParams {
                provider: "nous".into(),
                profile: None,
            })
            .unwrap(),
        );

        assert_schema(
            "CanonicalListParams",
            serde_json::to_value(SessionListParams {
                profile: None,
                scope: Some("stored".into()),
                limit: Some(50),
                ..Default::default()
            })
            .unwrap(),
        );

        assert_schema(
            "CanonicalInterruptParams",
            serde_json::to_value(SessionInterruptParams {
                session_id: "s1".into(),
                profile: None,
                execution_generation: 0,
            })
            .unwrap(),
        );

        assert_schema(
            "SessionMutateParams",
            serde_json::to_value(SessionMutateParams {
                session_id: "s1".into(),
                profile: None,
                request_id: "mut-1".into(),
                expected_revision: 0,
                expected_generation: Some(0),
                operation: "model".into(),
                payload: json!({ "model": "gpt-5" }),
            })
            .unwrap(),
        );

        assert_schema(
            "CanonicalEventsParams",
            serde_json::to_value(SessionEventsSinceParams {
                session_id: "s1".into(),
                profile: None,
                last_sequence: 0,
                replay_epoch: Some("ep-1".into()),
            })
            .unwrap(),
        );
    }

    #[test]
    fn slash_exec_result_deserializes_send_and_prefill_directives() {
        let send: SlashExecResult = serde_json::from_value(json!({
            "type": "send",
            "message": "Start working on the goal now.",
            "display": "/goal Ship parity",
            "notice": "Goal set (max 15 turns).",
            "goal_resume": "g-123"
        }))
        .unwrap();
        assert_eq!(send.kind.as_deref(), Some("send"));
        assert_eq!(send.message.as_deref(), Some("Start working on the goal now."));
        assert_eq!(send.display.as_deref(), Some("/goal Ship parity"));
        assert_eq!(send.notice.as_deref(), Some("Goal set (max 15 turns)."));
        assert_eq!(send.goal_resume.as_deref(), Some("g-123"));

        let prefill: SlashExecResult = serde_json::from_value(json!({
            "type": "prefill",
            "message": "draft text",
            "notice": "Ready to edit"
        }))
        .unwrap();
        assert_eq!(prefill.kind.as_deref(), Some("prefill"));
        assert_eq!(prefill.message.as_deref(), Some("draft text"));
        assert_eq!(prefill.notice.as_deref(), Some("Ready to edit"));
    }

    #[test]
    fn connection_request_and_update_events_parse() {
        let req = GatewayEventEnvelope::from_value(json!({
            "type": "connection.request",
            "session_id": "s-1",
            "payload": {
                "op_id": "op-1",
                "seq": 1,
                "deadline_at": 1700000000.0,
                "targets": [{
                    "name": "github-mcp",
                    "kind": "mcp",
                    "action": "install",
                    "state": "pending"
                }]
            }
        }));
        match req.event {
            GatewayEvent::ConnectionRequest { raw } => {
                assert_eq!(raw["op_id"], "op-1");
                assert_eq!(raw["targets"][0]["name"], "github-mcp");
            }
            other => panic!("expected ConnectionRequest, got {other:?}"),
        }

        let upd = GatewayEventEnvelope::from_value(json!({
            "type": "connection.update",
            "session_id": "s-1",
            "payload": {
                "op_id": "op-1",
                "seq": 2,
                "settled": true,
                "owner": { "type": "session", "session_id": "s-1" },
                "targets": []
            }
        }));
        match upd.event {
            GatewayEvent::ConnectionUpdate { raw } => {
                assert_eq!(raw["op_id"], "op-1");
                assert_eq!(raw["settled"], true);
            }
            other => panic!("expected ConnectionUpdate, got {other:?}"),
        }
    }
}
