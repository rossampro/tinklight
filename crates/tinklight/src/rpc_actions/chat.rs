use hermes_gateway::{GatewayWsClient, GatewayWsError};
use hermes_host::log_line;
use hermes_protocol::{
    ApprovalSaveRuleParams, AttachBytesParams, AttachBytesResult, CommandDispatchParams,
    CommandDispatchResult, MessageReactParams, ProcessListParams, PromptAttachmentRef,
    PromptCancelParams, PromptHistoryAddParams, PromptReplaceQueuedParams,
    PromptResolveUnknownParams, PromptResumeQueueParams, PromptSteerQueuedParams,
    PromptSubmitParams, ProjectMembershipEdit, ProjectsListResult, RollbackSessionDiffParams,
    SessionContextBreakdownParams,
    SessionControlParams, SessionCreateParams,
    SessionCreateResult, SessionEventsSinceParams, SessionInterruptParams, SessionListParams,
    SessionListResult, SessionMutateParams, SessionResumeParams, SessionResumeResult,
    SessionSteerParams, SessionWorkspaceMoveParams, SideAgentParams, SlashExecParams,
    SlashExecResult, SubagentIdParams, SubagentListParams, SubagentListResult, SubagentSteerParams,
    encode_base64, is_gone_session_error,
};
use hermes_ui::{AppCommand, GatewayUiUpdate, PendingAttachment};
use serde_json::{Value, json};
use tokio::sync::mpsc;

use super::{RpcCtx, uuid_like_id};

pub(super) async fn try_dispatch(cmd: AppCommand, ctx: &RpcCtx<'_>) -> Option<AppCommand> {
    let client = ctx.client;
    let http_client = ctx.http_client;
    let active_endpoint = ctx.active_endpoint;
    let ui_tx = ctx.ui_tx;
    match cmd {
            AppCommand::RefreshSessions { profile } => {
                let cl = client.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    fetch_sessions(&cl, &profile, &tx).await;
                });
            }
            AppCommand::LoadMoreSessions { profile, limit } => {
                let cl = client.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    fetch_sessions_with_limit(&cl, &profile, limit, &tx).await;
                });
            }
            AppCommand::RefreshProjects { profile } => {
                let cl = client.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    fetch_projects(&cl, &profile, &tx).await;
                });
            }
            AppCommand::CreateProject {
                profile,
                name,
                primary_path,
                assign_session,
            } => {
                let cl = client.clone();
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let mut body = json!({
                        "profile": profile,
                        "name": name,
                        "agents": [profile],
                    });
                    if let Some(p) = primary_path
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        && let Some(obj) = body.as_object_mut()
                    {
                        obj.insert("primary_path".to_string(), json!(p));
                        obj.insert("folders".to_string(), json!([p]));
                    }
                    match cl.call_raw("projects.create", body, 15_000).await {
                        Ok(val) => {
                            let created_id = val
                                .get("project")
                                .and_then(|p| p.get("id"))
                                .and_then(Value::as_str)
                                .map(ToString::to_string);
                            if let (Some(sid), Some(pid)) = (assign_session, created_id) {
                                apply_session_project_membership(
                                    &cl,
                                    &http,
                                    &ep_slot,
                                    profile,
                                    sid,
                                    ProjectMembershipEdit::Assigned(pid),
                                    0,
                                    &tx,
                                )
                                .await;
                            } else {
                                fetch_projects(&cl, &profile, &tx).await;
                            }
                        }
                        Err(e) => {
                            log_line(
                                "WARN",
                                &format!("projects.create failed profile={profile}: {e}"),
                            );
                            let _ = tx.send(GatewayUiUpdate::ErrorNotice {
                                session_id: None,
                                message: format!("Could not create project: {e}"),
                            });
                        }
                    }
                });
            }
            AppCommand::RenameProject {
                profile,
                project_id,
                name,
            } => {
                let cl = client.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    if let Err(e) = cl
                        .call_raw(
                            "projects.update",
                            json!({ "profile": profile, "id": project_id, "name": name }),
                            15_000,
                        )
                        .await
                    {
                        log_line(
                            "WARN",
                            &format!("projects.update failed profile={profile} id={project_id}: {e}"),
                        );
                        let _ = tx.send(GatewayUiUpdate::ErrorNotice {
                            session_id: None,
                            message: format!("Could not rename project: {e}"),
                        });
                    }
                    fetch_projects(&cl, &profile, &tx).await;
                });
            }
            AppCommand::DeleteProject {
                profile,
                project_id,
            } => {
                let cl = client.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    if let Err(e) = cl
                        .call_raw(
                            "projects.delete",
                            json!({ "profile": profile, "id": project_id }),
                            15_000,
                        )
                        .await
                    {
                        log_line(
                            "WARN",
                            &format!("projects.delete failed profile={profile} id={project_id}: {e}"),
                        );
                        let _ = tx.send(GatewayUiUpdate::ErrorNotice {
                            session_id: None,
                            message: format!("Could not delete project: {e}"),
                        });
                    }
                    fetch_projects(&cl, &profile, &tx).await;
                    fetch_sessions(&cl, &profile, &tx).await;
                });
            }
            AppCommand::AddProjectFolder {
                profile,
                project_id,
                path,
            } => {
                let cl = client.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    if let Err(e) = cl
                        .call_raw(
                            "projects.add_folder",
                            json!({
                                "profile": profile,
                                "id": project_id,
                                "path": path,
                                "is_primary": false,
                            }),
                            15_000,
                        )
                        .await
                    {
                        log_line(
                            "WARN",
                            &format!(
                                "projects.add_folder failed profile={profile} id={project_id}: {e}"
                            ),
                        );
                        let _ = tx.send(GatewayUiUpdate::ErrorNotice {
                            session_id: None,
                            message: format!("Could not add project folder: {e}"),
                        });
                    }
                    fetch_projects(&cl, &profile, &tx).await;
                    fetch_sessions(&cl, &profile, &tx).await;
                });
            }
            AppCommand::SetSessionProject {
                profile,
                session_id,
                membership,
                revision,
            } => {
                let cl = client.clone();
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    apply_session_project_membership(
                        &cl,
                        &http,
                        &ep_slot,
                        profile,
                        session_id,
                        membership,
                        revision,
                        &tx,
                    )
                    .await;
                });
            }
            AppCommand::SetSessionUnread {
                profile,
                session_id,
                unread,
                revision,
            } => {
                let cl = client.clone();
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    apply_session_unread(
                        &cl,
                        &http,
                        &ep_slot,
                        profile,
                        session_id,
                        unread,
                        revision,
                        &tx,
                    )
                    .await;
                });
            }
            AppCommand::CreateSession {
                profile,
                initial_prompt,
                attachments,
                reply_to,
                project_id,
                cwd,
            } => {
                let cl = client.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let mut params = SessionCreateParams::desktop(Some(profile.clone()));
                    params.request_id = Some(uuid_like_id());
                    params.project_id = project_id.clone();
                    params.cwd = cwd;
                    match cl
                        .call::<_, SessionCreateResult>("session.create", &params)
                        .await
                    {
                        Ok(result) => {
                            let sid = result.session_id.clone();
                            let _ = tx.send(GatewayUiUpdate::SessionCreated {
                                profile: profile.clone(),
                                result,
                                initial_prompt: initial_prompt.clone(),
                            });
                            if let Some(text) = initial_prompt {
                                submit_prompt(
                                    &cl,
                                    &tx,
                                    &profile,
                                    &sid,
                                    text,
                                    attachments,
                                    false,
                                    reply_to,
                                    None,
                                    None,
                                    None,
                                    None,
                                )
                                .await;
                            }
                            fetch_sessions(&cl, &profile, &tx).await;
                            if project_id.is_some() {
                                fetch_projects(&cl, &profile, &tx).await;
                            }
                        }
                        Err(e) => {
                            log_line(
                                "WARN",
                                &format!("session.create failed profile={profile}: {e}"),
                            );
                            let _ = tx.send(GatewayUiUpdate::ErrorNotice {
                                session_id: None,
                                message: format!("Could not create session: {e}"),
                            });
                        }
                    }
                });
            }
            AppCommand::ResumeSession {
                profile,
                session_id,
            } => {
                let cl = client.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let params = SessionResumeParams {
                        session_id: session_id.clone(),
                        profile: Some(profile.clone()),
                    };
                    match cl
                        .call::<_, SessionResumeResult>("session.resume", &params)
                        .await
                    {
                        Ok(mut result) => {
                            let open_reqs = std::mem::take(&mut result.open_requests);
                            let _ = tx.send(GatewayUiUpdate::SessionResumed {
                                profile: profile.clone(),
                                result,
                            });
                            replay_open_requests(&cl, &tx, open_reqs).await;
                            fetch_subagents(&cl, &profile, &session_id, &tx).await;
                            fetch_session_controls(&cl, &profile, &session_id, &tx).await;
                        }
                        Err(GatewayWsError::Rpc(ref err))
                            if is_gone_session_error(err.code, &err.message) =>
                        {
                            let _ = tx.send(GatewayUiUpdate::SessionGone { session_id });
                        }
                        Err(e) => {
                            log_line(
                                "WARN",
                                &format!(
                                    "session.resume failed profile={profile} session={session_id}: {e}"
                                ),
                            );
                            let _ = tx.send(GatewayUiUpdate::ErrorNotice {
                                session_id: Some(session_id),
                                message: format!("Could not resume session: {e}"),
                            });
                        }
                    }
                });
            }
            AppCommand::ArchiveSession {
                profile,
                session_id,
                revision,
                generation: _,
            } => {
                let cl = client.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let params = SessionMutateParams {
                        session_id: session_id.clone(),
                        profile: Some(profile.clone()),
                        request_id: uuid_like_id(),
                        expected_revision: revision,
                        expected_generation: None,
                        operation: "archive".to_string(),
                        payload: json!({ "archived": true }),
                    };
                    if let Err(e) = call_session_mutate(&cl, params).await {
                        log_line(
                            "WARN",
                            &format!(
                                "session.mutate archive failed profile={profile} session={session_id}: {e}"
                            ),
                        );
                    }
                    fetch_sessions(&cl, &profile, &tx).await;
                });
            }
            AppCommand::DeleteSession {
                profile,
                session_id,
                revision,
                generation,
            } => {
                let cl = client.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let params = SessionMutateParams {
                        session_id: session_id.clone(),
                        profile: Some(profile.clone()),
                        request_id: uuid_like_id(),
                        expected_revision: revision,
                        expected_generation: Some(generation),
                        operation: "delete".to_string(),
                        payload: json!({}),
                    };
                    if let Err(e) = call_session_mutate(&cl, params).await {
                        log_line(
                            "WARN",
                            &format!(
                                "session.mutate delete failed profile={profile} session={session_id}: {e}"
                            ),
                        );
                    }
                    fetch_sessions(&cl, &profile, &tx).await;
                });
            }
            AppCommand::CreateSessionAndSlash { profile, command } => {
                let cl = client.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let mut params = SessionCreateParams::desktop(Some(profile.clone()));
                    params.request_id = Some(uuid_like_id());
                    match cl
                        .call::<_, SessionCreateResult>("session.create", &params)
                        .await
                    {
                        Ok(result) => {
                            let sid = result.session_id.clone();
                            let _ = tx.send(GatewayUiUpdate::SessionCreated {
                                profile: profile.clone(),
                                result,
                                initial_prompt: None,
                            });
                            run_slash_command(&cl, &tx, &profile, &sid, &command).await;
                            fetch_sessions(&cl, &profile, &tx).await;
                        }
                        Err(e) => {
                            log_line(
                                "WARN",
                                &format!("session.create failed profile={profile}: {e}"),
                            );
                            let _ = tx.send(GatewayUiUpdate::ErrorNotice {
                                session_id: None,
                                message: format!("Could not create session: {e}"),
                            });
                        }
                    }
                });
            }
            AppCommand::SubmitPrompt {
                profile,
                session_id,
                text,
                attachments,
                queued,
                reply_to,
                goal_resume,
                api_text,
            } => {
                let cl = client.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    submit_prompt(
                        &cl,
                        &tx,
                        &profile,
                        &session_id,
                        text,
                        attachments,
                        queued,
                        reply_to,
                        goal_resume,
                        api_text,
                        None,
                        None,
                    )
                    .await;
                });
            }
            AppCommand::SubmitVoiceDelegation {
                profile,
                session_id,
                text,
                voice_context,
            } => {
                let cl = client.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    submit_prompt(
                        &cl,
                        &tx,
                        &profile,
                        &session_id,
                        text,
                        Vec::new(),
                        false,
                        None,
                        None,
                        None,
                        Some("voice-live".to_string()),
                        Some(voice_context),
                    )
                    .await;
                });
            }
            AppCommand::RespondConnectionRequest {
                profile,
                session_id,
                op_id,
                result,
            } => {
                let cl = client.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let params = json!({
                        "profile": profile,
                        "owner": { "type": "session", "session_id": session_id },
                        "op_id": op_id,
                        "result": result,
                    });
                    match cl.call_raw("connection.respond", params, 30_000).await {
                        Ok(val) => {
                            if val.get("settled").and_then(Value::as_bool) == Some(true) {
                                let _ = tx.send(GatewayUiUpdate::ConnectionOpSettled {
                                    profile,
                                    session_id,
                                    op_id,
                                });
                            }
                        }
                        Err(e) => {
                            log_line("WARN", &format!("connection.respond failed op={op_id}: {e}"));
                            let _ = tx.send(GatewayUiUpdate::ErrorNotice {
                                session_id: Some(session_id),
                                message: format!("Connection request failed: {e}"),
                            });
                        }
                    }
                });
            }
            AppCommand::ReissueConnectionTarget {
                profile,
                session_id,
                name,
            } => {
                let cl = client.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let params = json!({
                        "profile": profile,
                        "connectors": [name],
                        "owner": { "type": "session", "session_id": session_id },
                        "reconnect": true,
                    });
                    match cl.call_raw("connectors.connect", params, 45_000).await {
                        Ok(val) => {
                            if let Some(url) = val
                                .get("targets")
                                .and_then(Value::as_array)
                                .and_then(|arr| {
                                    arr.iter()
                                        .find(|t| t.get("name").and_then(Value::as_str) == Some(name.as_str()))
                                })
                                .and_then(|t| t.get("connect_url"))
                                .and_then(Value::as_str)
                                .filter(|s| !s.trim().is_empty())
                            {
                                let _ = hermes_host::open_external_url(url);
                            }
                        }
                        Err(e) => {
                            log_line(
                                "WARN",
                                &format!("connectors.connect reissue failed name={name}: {e}"),
                            );
                            let _ = tx.send(GatewayUiUpdate::ErrorNotice {
                                session_id: Some(session_id),
                                message: format!("Retry connection failed: {e}"),
                            });
                        }
                    }
                });
            }
            AppCommand::SteerQueued {
                profile,
                session_id,
                admission_id,
                text,
            } => {
                let cl = client.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let params = PromptSteerQueuedParams {
                        session_id: session_id.clone(),
                        profile: Some(profile.clone()),
                        admission_id: admission_id.clone(),
                    };
                    match cl.call_typed_raw("prompt.steer_queued", &params, 15_000).await {
                        Ok(_) => {
                            let _ = tx.send(GatewayUiUpdate::PromptQueueRemoved {
                                profile,
                                session_id,
                                admission_id,
                                promoted: true,
                                fallback_text: text,
                            });
                        }
                        Err(e) => {
                            let reason = match &e {
                                GatewayWsError::Rpc(err) => {
                                    err.reason().unwrap_or(err.message.as_str())
                                }
                                _ => "",
                            };
                            match reason {
                                "unsupported_control" => {
                                    log_line(
                                        "INFO",
                                        &format!(
                                            "prompt.steer_queued unsupported_control session={session_id} admission={admission_id}"
                                        ),
                                    );
                                    let _ = tx.send(GatewayUiUpdate::PromptSteerDisabled {
                                        profile,
                                        session_id: session_id.clone(),
                                        admission_id,
                                    });
                                    let _ = tx.send(GatewayUiUpdate::ErrorNotice {
                                        session_id: Some(session_id),
                                        message: "This queued message can't be steered (attachments, quotes, and slash commands run as their own turn) — it will run next in queue.".to_string(),
                                    });
                                }
                                "steer_unavailable" => {
                                    let _ = tx.send(GatewayUiUpdate::ErrorNotice {
                                        session_id: Some(session_id),
                                        message: "The running turn isn't ready to take a steer yet — your message is still queued.".to_string(),
                                    });
                                }
                                "session_idle" => {
                                    let _ = tx.send(GatewayUiUpdate::ErrorNotice {
                                        session_id: Some(session_id),
                                        message: "No active turn is running to steer — your queued message will run next.".to_string(),
                                    });
                                }
                                "admission_started" => {
                                    let _ = tx.send(GatewayUiUpdate::PromptQueueRemoved {
                                        profile,
                                        session_id,
                                        admission_id,
                                        promoted: false,
                                        fallback_text: None,
                                    });
                                }
                                _ => {
                                    log_line("WARN", &format!("prompt.steer_queued failed: {e}"));
                                    let _ = tx.send(GatewayUiUpdate::ErrorNotice {
                                        session_id: Some(session_id),
                                        message: format!("Could not steer queued message: {e}"),
                                    });
                                }
                            }
                        }
                    }
                });
            }
            AppCommand::CancelQueued {
                profile,
                session_id,
                admission_id,
            } => {
                let cl = client.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let params = PromptCancelParams {
                        session_id: session_id.clone(),
                        profile: Some(profile.clone()),
                        admission_id: Some(admission_id.clone()),
                        input_id: None,
                    };
                    if let Err(e) = cl.call_typed_raw("prompt.cancel", &params, 15_000).await {
                        log_line("WARN", &format!("prompt.cancel failed: {e}"));
                    } else {
                        let _ = tx.send(GatewayUiUpdate::PromptQueueRemoved {
                            profile,
                            session_id,
                            admission_id,
                            promoted: false,
                            fallback_text: None,
                        });
                    }
                });
            }
            AppCommand::ReplaceQueued {
                profile,
                session_id,
                admission_id,
                text,
            } => {
                let cl = client.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let params = PromptReplaceQueuedParams {
                        session_id: session_id.clone(),
                        profile: Some(profile.clone()),
                        admission_id,
                        submission_id: uuid_like_id(),
                        text,
                    };
                    if let Err(e) = cl
                        .call_typed_raw("prompt.replace_queued", &params, 15_000)
                        .await
                    {
                        log_line("WARN", &format!("prompt.replace_queued failed: {e}"));
                        let _ = tx.send(GatewayUiUpdate::ErrorNotice {
                            session_id: Some(session_id),
                            message: format!("Could not edit queued message: {e}"),
                        });
                    }
                });
            }
            AppCommand::LiveSteerOrRedirect {
                profile,
                session_id,
                execution_generation,
                mut text,
                attachments,
                redirect,
                optimistic_msg_id,
            } => {
                let cl = client.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let staged_refs = if attachments.is_empty() {
                        Vec::new()
                    } else {
                        let (refs, fallback_notes) =
                            stage_attachments(&cl, &profile, &session_id, attachments).await;
                        if !fallback_notes.is_empty() {
                            let joined = fallback_notes.join("\n");
                            text = if text.is_empty() {
                                joined
                            } else {
                                format!("{text}\n\n{joined}")
                            };
                        }
                        refs
                    };
                    let method = if redirect {
                        "session.redirect"
                    } else {
                        "session.steer"
                    };
                    let params = SessionSteerParams {
                        session_id: session_id.clone(),
                        profile: Some(profile.clone()),
                        execution_generation,
                        text: text.clone(),
                        attachments: (!redirect && !staged_refs.is_empty())
                            .then_some(staged_refs.clone()),
                    };
                    match cl.call_typed_raw(method, &params, 20_000).await {
                        Ok(val) => {
                            if val.get("voice_stopped").and_then(Value::as_bool) == Some(true) {
                                if let Some(msg_id) = optimistic_msg_id {
                                    let _ = tx.send(GatewayUiUpdate::LiveCorrectionReverted {
                                        profile,
                                        session_id,
                                        message_id: msg_id,
                                    });
                                }
                            } else {
                                let rejected =
                                    val.get("status").and_then(Value::as_str) == Some("rejected");
                                let undelivered =
                                    val.get("delivered").and_then(Value::as_bool) == Some(false);
                                if rejected && undelivered {
                                    let was_queued = submit_prompt(
                                        &cl,
                                        &tx,
                                        &profile,
                                        &session_id,
                                        text,
                                        Vec::new(),
                                        true,
                                        None,
                                        None,
                                        None,
                                        None,
                                        None,
                                    )
                                    .await;
                                    if was_queued
                                        && let Some(msg_id) = optimistic_msg_id
                                    {
                                        let _ = tx.send(GatewayUiUpdate::LiveCorrectionReverted {
                                            profile,
                                            session_id,
                                            message_id: msg_id,
                                        });
                                    }
                                }
                            }
                        }
                        Err(e) => {
                            log_line("WARN", &format!("{method} failed: {e}"));
                            let was_queued = submit_prompt(
                                &cl,
                                &tx,
                                &profile,
                                &session_id,
                                text,
                                Vec::new(),
                                true,
                                None,
                                None,
                                None,
                                None,
                                None,
                            )
                            .await;
                            if was_queued
                                && let Some(msg_id) = optimistic_msg_id
                            {
                                let _ = tx.send(GatewayUiUpdate::LiveCorrectionReverted {
                                    profile,
                                    session_id,
                                    message_id: msg_id,
                                });
                            }
                        }
                    }
                });
            }
            AppCommand::SetBusyMode {
                profile,
                session_id,
                mode,
            } => {
                let cl = client.clone();
                tokio::spawn(async move {
                    let params = json!({
                        "session_id": session_id,
                        "profile": profile,
                        "key": "busy",
                        "value": mode,
                    });
                    if let Err(e) = cl.call_typed_raw("config.set", &params, 15_000).await {
                        log_line("WARN", &format!("config.set busy failed: {e}"));
                    }
                });
            }
            AppCommand::SetYoloMode {
                profile,
                session_id,
                enabled,
            } => {
                let cl = client.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let params = json!({
                        "session_id": session_id,
                        "profile": profile,
                        "key": "yolo",
                        "value": if enabled { "on" } else { "off" },
                    });
                    match cl.call_typed_raw("config.set", &params, 15_000).await {
                        Ok(val) => {
                            let is_on = val
                                .get("value")
                                .and_then(Value::as_str)
                                .map(|s| s == "1" || s == "on" || s == "true")
                                .unwrap_or(enabled);
                            let _ = tx.send(GatewayUiUpdate::SessionFlagsLoaded {
                                profile,
                                session_id,
                                busy_mode: None,
                                yolo: Some(is_on),
                                processes: None,
                            });
                        }
                        Err(e) => {
                            log_line("WARN", &format!("config.set yolo failed: {e}"));
                        }
                    }
                });
            }
            AppCommand::ResolveUnknown {
                profile,
                session_id,
                admission_id,
                execution_generation,
            } => {
                let cl = client.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let params = PromptResolveUnknownParams {
                        session_id: session_id.clone(),
                        admission_id,
                        execution_generation,
                    };
                    match cl
                        .call_typed_raw("prompt.resolve_unknown", &params, 20_000)
                        .await
                    {
                        Ok(_) => {
                            let rp = SessionResumeParams {
                                session_id: session_id.clone(),
                                profile: Some(profile.clone()),
                            };
                            if let Ok(mut result) = cl
                                .call::<_, SessionResumeResult>("session.resume", &rp)
                                .await
                            {
                                let open_reqs = std::mem::take(&mut result.open_requests);
                                let _ = tx.send(GatewayUiUpdate::SessionResumed {
                                    profile,
                                    result,
                                });
                                replay_open_requests(&cl, &tx, open_reqs).await;
                            }
                        }
                        Err(e) => {
                            log_line("WARN", &format!("prompt.resolve_unknown failed: {e}"));
                            let _ = tx.send(GatewayUiUpdate::ErrorNotice {
                                session_id: Some(session_id),
                                message: format!("Could not clear stuck turn: {e}"),
                            });
                        }
                    }
                });
            }
            AppCommand::ResumeQueue {
                profile,
                session_id,
            } => {
                let cl = client.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let params = PromptResumeQueueParams {
                        session_id: session_id.clone(),
                        profile: Some(profile),
                    };
                    if let Err(e) = cl
                        .call_typed_raw("prompt.resume_queue", &params, 15_000)
                        .await
                    {
                        log_line("WARN", &format!("prompt.resume_queue failed: {e}"));
                        let _ = tx.send(GatewayUiUpdate::ErrorNotice {
                            session_id: Some(session_id),
                            message: format!("Could not resume queue: {e}"),
                        });
                    }
                });
            }
            AppCommand::SessionControlAction {
                profile,
                session_id,
                action,
                args,
            } => {
                let cl = client.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let params = SessionControlParams {
                        session_id: session_id.clone(),
                        profile: Some(profile.clone()),
                        action,
                        args,
                    };
                    match cl
                        .call_typed_raw("session.control", &params, 20_000)
                        .await
                    {
                        Ok(val) => {
                            let control = val.get("control").cloned().unwrap_or(val);
                            let _ = tx.send(GatewayUiUpdate::SessionControlLoaded {
                                profile,
                                session_id,
                                control,
                            });
                        }
                        Err(e) => {
                            log_line("WARN", &format!("session.control failed: {e}"));
                            let _ = tx.send(GatewayUiUpdate::ErrorNotice {
                                session_id: Some(session_id),
                                message: format!("Session control failed: {e}"),
                            });
                        }
                    }
                });
            }
            AppCommand::FetchContextBreakdown {
                profile,
                session_id,
            } => {
                let cl = client.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let params = SessionContextBreakdownParams {
                        session_id: session_id.clone(),
                        profile: Some(profile.clone()),
                    };
                    match cl
                        .call_typed_raw("session.context_breakdown", &params, 20_000)
                        .await
                    {
                        Ok(val) => {
                            let _ = tx.send(GatewayUiUpdate::ContextBreakdownLoaded {
                                profile,
                                session_id,
                                breakdown: val,
                            });
                        }
                        Err(e) => {
                            log_line(
                                "WARN",
                                &format!("session.context_breakdown failed: {e}"),
                            );
                        }
                    }
                });
            }
            AppCommand::MoveWorkspace {
                profile,
                session_id,
                cwd,
            } => {
                let cl = client.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let params = SessionWorkspaceMoveParams {
                        profile: Some(profile.clone()),
                        session_key: session_id.clone(),
                        cwd: cwd.clone(),
                    };
                    match cl
                        .call_typed_raw("session.workspace.move", &params, 15_000)
                        .await
                    {
                        Ok(val) => {
                            let next_cwd = val
                                .get("cwd")
                                .and_then(Value::as_str)
                                .unwrap_or(&cwd)
                                .to_string();
                            let branch = val
                                .get("branch")
                                .and_then(Value::as_str)
                                .map(ToString::to_string);
                            let _ = tx.send(GatewayUiUpdate::WorkspaceMoved {
                                profile,
                                session_id,
                                cwd: next_cwd,
                                branch,
                            });
                        }
                        Err(e) => {
                            log_line("WARN", &format!("session.workspace.move failed: {e}"));
                        }
                    }
                });
            }
            AppCommand::ReactMessage {
                profile,
                session_id,
                row_id,
                emoji,
            } => {
                let cl = client.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let params = MessageReactParams {
                        session_id: session_id.clone(),
                        profile: Some(profile.clone()),
                        row_id: Some(row_id),
                        emoji: Some(emoji),
                    };
                    if let Ok(val) = cl.call_typed_raw("message.react", &params, 15_000).await {
                        let reactions = val
                            .get("reactions")
                            .and_then(Value::as_array)
                            .map(|arr| {
                                arr.iter()
                                    .filter_map(|v| {
                                        v.as_str()
                                            .or_else(|| v.get("emoji").and_then(Value::as_str))
                                            .map(ToString::to_string)
                                    })
                                    .collect()
                            })
                            .unwrap_or_default();
                        let _ = tx.send(GatewayUiUpdate::MessageReactionsUpdated {
                            profile,
                            session_id,
                            row_id,
                            reactions,
                        });
                    }
                });
            }
            AppCommand::SubmitSideAgent {
                profile,
                session_id,
                text,
                attachments,
                background,
            } => {
                let cl = client.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let staged_refs = if attachments.is_empty() {
                        Vec::new()
                    } else {
                        stage_attachments(&cl, &profile, &session_id, attachments)
                            .await
                            .0
                    };
                    let method = if background {
                        "prompt.background"
                    } else {
                        "prompt.btw"
                    };
                    let params = SideAgentParams {
                        session_id: session_id.clone(),
                        profile: Some(profile),
                        text,
                        attachments: (!staged_refs.is_empty()).then_some(staged_refs),
                    };
                    match cl.call_typed_raw(method, &params, 30_000).await {
                        Ok(val) => {
                            let tid = val
                                .get("task_id")
                                .and_then(Value::as_str)
                                .unwrap_or("started");
                            let kind = if background {
                                "Background task"
                            } else {
                                "Side question (/btw)"
                            };
                            let _ = tx.send(GatewayUiUpdate::SlashOutput {
                                session_id,
                                output: format!("{kind} started ({tid})."),
                            });
                        }
                        Err(e) => {
                            log_line("WARN", &format!("{method} failed: {e}"));
                            let _ = tx.send(GatewayUiUpdate::ErrorNotice {
                                session_id: Some(session_id),
                                message: format!("Could not run {method}: {e}"),
                            });
                        }
                    }
                });
            }
            AppCommand::SaveApprovalRule {
                profile,
                session_id,
                request_id,
            } => {
                let cl = client.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let params = ApprovalSaveRuleParams {
                        session_id: session_id.clone(),
                        profile: Some(profile),
                        request_id,
                    };
                    match cl
                        .call_typed_raw("approval.save_rule", &params, 15_000)
                        .await
                    {
                        Ok(_) => {
                            let _ = tx.send(GatewayUiUpdate::SlashOutput {
                                session_id,
                                output: "Saved persistent approval rule.".to_string(),
                            });
                        }
                        Err(e) => {
                            log_line("WARN", &format!("approval.save_rule failed: {e}"));
                            let _ = tx.send(GatewayUiUpdate::ErrorNotice {
                                session_id: Some(session_id),
                                message: format!("Could not save approval rule: {e}"),
                            });
                        }
                    }
                });
            }
            AppCommand::ReplayEventsSince {
                profile,
                session_id,
                last_sequence,
                replay_epoch,
            } => {
                let cl = client.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let params = SessionEventsSinceParams {
                        session_id: session_id.clone(),
                        profile: Some(profile.clone()),
                        last_sequence,
                        replay_epoch,
                    };
                    match cl
                        .call_typed_raw("session.events.since", &params, 20_000)
                        .await
                    {
                        Ok(val) => {
                            let events = val
                                .get("events")
                                .and_then(Value::as_array)
                                .cloned()
                                .unwrap_or_default();
                            let latest_seq = val
                                .get("latest_seq")
                                .or_else(|| val.get("last_sequence"))
                                .and_then(Value::as_u64)
                                .unwrap_or(last_sequence);
                            let snapshot_required = val
                                .get("snapshot_required")
                                .or_else(|| val.get("truncated"))
                                .and_then(Value::as_bool)
                                .unwrap_or(false);
                            let _ = tx.send(GatewayUiUpdate::EventsReplayed {
                                profile,
                                session_id,
                                events,
                                latest_seq,
                                snapshot_required,
                            });
                        }
                        Err(e) => {
                            log_line("WARN", &format!("session.events.since failed: {e}"));
                            let _ = tx.send(GatewayUiUpdate::EventsReplayed {
                                profile,
                                session_id,
                                events: Vec::new(),
                                latest_seq: last_sequence,
                                snapshot_required: true,
                            });
                        }
                    }
                });
            }
            AppCommand::FetchSessionControls {
                profile,
                session_id,
            } => {
                let cl = client.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    fetch_session_controls(&cl, &profile, &session_id, &tx).await;
                });
            }
            AppCommand::MutateReasoning {
                profile,
                session_id,
                effort,
                revision,
                generation,
            } => {
                let cl = client.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let params = SessionMutateParams {
                        session_id: session_id.clone(),
                        profile: Some(profile.clone()),
                        request_id: uuid_like_id(),
                        expected_revision: revision,
                        expected_generation: Some(generation),
                        operation: "reasoning".to_string(),
                        payload: json!({ "effort": normalize_reasoning_effort_wire(&effort) }),
                    };
                    match call_session_mutate(&cl, params).await {
                        Ok(val) => {
                            let _ = tx.send(GatewayUiUpdate::SessionSyncMeta {
                                profile,
                                session_id,
                                revision: val.get("revision").and_then(Value::as_u64),
                                execution_generation: val
                                    .get("execution_generation")
                                    .and_then(Value::as_u64),
                            });
                        }
                        Err(e) => {
                            log_line("WARN", &format!("session.mutate reasoning failed: {e}"));
                        }
                    }
                });
            }
            AppCommand::SetShowThinking {
                profile,
                session_id,
                show,
            } => {
                let cl = client.clone();
                tokio::spawn(async move {
                    let mut params = json!({
                        "key": "reasoning",
                        "value": if show { "show" } else { "hide" },
                        "profile": profile,
                    });
                    if let Some(sid) = session_id {
                        params["session_id"] = Value::String(sid);
                    }
                    if let Err(e) = cl.call_raw("config.set", params, 10_000).await {
                        log_line("WARN", &format!("config.set reasoning show/hide failed: {e}"));
                    }
                });
            }
            AppCommand::MutateBranch {
                profile,
                session_id,
                through_message_id,
                title,
                revision,
                generation,
            } => {
                let cl = client.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let mut payload = serde_json::Map::new();
                    if let Some(mid) = through_message_id {
                        payload.insert("through_message_id".to_string(), json!(mid));
                    }
                    if let Some(t) = title.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                        payload.insert("title".to_string(), json!(t));
                    }
                    let params = SessionMutateParams {
                        session_id: session_id.clone(),
                        profile: Some(profile.clone()),
                        request_id: uuid_like_id(),
                        expected_revision: revision,
                        expected_generation: Some(generation),
                        operation: "branch".to_string(),
                        payload: Value::Object(payload),
                    };
                    match call_session_mutate(&cl, params).await {
                        Ok(val) => {
                            if let Some(child_id) = val
                                .get("branched_session_id")
                                .and_then(Value::as_str)
                                .map(ToString::to_string)
                            {
                                let rparams = SessionResumeParams {
                                    session_id: child_id,
                                    profile: Some(profile.clone()),
                                };
                                if let Ok(mut res) = cl
                                    .call::<_, SessionResumeResult>("session.resume", &rparams)
                                    .await
                                {
                                    let open_reqs = std::mem::take(&mut res.open_requests);
                                    let _ = tx.send(GatewayUiUpdate::SessionResumed {
                                        profile: profile.clone(),
                                        result: res,
                                    });
                                    replay_open_requests(&cl, &tx, open_reqs).await;
                                }
                                fetch_sessions(&cl, &profile, &tx).await;
                            }
                        }
                        Err(e) => {
                            log_line("WARN", &format!("session.mutate branch failed: {e}"));
                            let _ = tx.send(GatewayUiUpdate::ErrorNotice {
                                session_id: Some(session_id),
                                message: format!("Branch failed: {e}"),
                            });
                        }
                    }
                });
            }
            AppCommand::MutateRewind {
                profile,
                session_id,
                target_message_id,
                restore_text,
                revision,
                generation,
            } => {
                let cl = client.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let params = SessionMutateParams {
                        session_id: session_id.clone(),
                        profile: Some(profile.clone()),
                        request_id: uuid_like_id(),
                        expected_revision: revision,
                        expected_generation: Some(generation),
                        operation: "rewind".to_string(),
                        payload: json!({ "target_message_id": target_message_id }),
                    };
                    match call_session_mutate(&cl, params).await {
                        Ok(_) => {
                            let _ = tx.send(GatewayUiUpdate::SessionRewound {
                                profile,
                                session_id,
                                restore_text,
                            });
                        }
                        Err(e) => {
                            log_line("WARN", &format!("session.mutate rewind failed: {e}"));
                            let _ = tx.send(GatewayUiUpdate::ErrorNotice {
                                session_id: Some(session_id),
                                message: format!("Rewind failed: {e}"),
                            });
                        }
                    }
                });
            }
            AppCommand::MutateCompress {
                profile,
                session_id,
                focus,
                revision,
                generation,
            } => {
                let cl = client.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let payload = match focus.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                        Some(f) => json!({ "focus": f }),
                        None => json!({}),
                    };
                    let params = SessionMutateParams {
                        session_id: session_id.clone(),
                        profile: Some(profile.clone()),
                        request_id: uuid_like_id(),
                        expected_revision: revision,
                        expected_generation: Some(generation),
                        operation: "compress".to_string(),
                        payload,
                    };
                    match call_session_mutate(&cl, params).await {
                        Ok(val) => {
                            let (deferred, output) = format_compress_result(&val);
                            let _ = tx.send(GatewayUiUpdate::CompressSettled {
                                profile: profile.clone(),
                                session_id: session_id.clone(),
                                deferred,
                                output: (!deferred).then_some(output),
                                error: None,
                                revision: val.get("revision").and_then(Value::as_u64),
                                execution_generation: val
                                    .get("execution_generation")
                                    .and_then(Value::as_u64),
                            });
                        }
                        Err(e) => {
                            log_line("WARN", &format!("session.mutate compress failed: {e}"));
                            let msg = match e {
                                GatewayWsError::Timeout(ms) => format!(
                                    "Compact timed out after {}s waiting for the gateway — compaction may still be finishing in the background.",
                                    ms / 1000
                                ),
                                other => format!("Compact failed: {other}"),
                            };
                            let _ = tx.send(GatewayUiUpdate::CompressSettled {
                                profile: profile.clone(),
                                session_id: session_id.clone(),
                                deferred: false,
                                output: None,
                                error: Some(msg),
                                revision: None,
                                execution_generation: None,
                            });
                        }
                    }
                });
            }
            AppCommand::MutateRename {
                profile,
                session_id,
                title,
                revision,
            } => {
                let cl = client.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let params = SessionMutateParams {
                        session_id: session_id.clone(),
                        profile: Some(profile.clone()),
                        request_id: uuid_like_id(),
                        expected_revision: revision,
                        expected_generation: None,
                        operation: "rename".to_string(),
                        payload: json!({ "title": title }),
                    };
                    if let Err(e) = call_session_mutate(&cl, params).await {
                        log_line("WARN", &format!("session.mutate rename failed: {e}"));
                    }
                    fetch_sessions(&cl, &profile, &tx).await;
                });
            }
            AppCommand::InterruptSession {
                profile,
                session_id,
                execution_generation,
            } => {
                let cl = client.clone();
                tokio::spawn(async move {
                    let params = SessionInterruptParams {
                        session_id: session_id.clone(),
                        profile: Some(profile.clone()),
                        execution_generation,
                    };
                    if let Err(e) = cl.call_typed_raw("session.interrupt", &params, 15_000).await {
                        log_line(
                            "WARN",
                            &format!(
                                "session.interrupt failed profile={profile} session={session_id}: {e}"
                            ),
                        );
                    }
                });
            }
            AppCommand::RespondApproval {
                profile,
                session_id,
                execution_generation,
                prompt_id,
                choice,
                include,
            } => {
                let cl = client.clone();
                tokio::spawn(async move {
                    let mut payload = json!({
                        "profile": profile,
                        "session_id": session_id,
                        "execution_generation": execution_generation,
                        "prompt_id": prompt_id,
                        "choice": choice,
                    });
                    if let Some(inc) = include
                        && choice != "deny"
                    {
                        payload["include"] = json!(inc);
                    }
                    if let Err(e) = cl.call_raw("approval.respond", payload, 15_000).await {
                        log_line("WARN", &format!("approval.respond failed: {e}"));
                    }
                });
            }
            AppCommand::RespondClarify {
                profile,
                session_id,
                execution_generation,
                prompt_id,
                answer,
            } => {
                let cl = client.clone();
                tokio::spawn(async move {
                    let payload = json!({
                        "profile": profile,
                        "session_id": session_id,
                        "execution_generation": execution_generation,
                        "prompt_id": prompt_id,
                        "answer": answer,
                    });
                    if let Err(e) = cl.call_raw("clarify.respond", payload, 15_000).await {
                        log_line("WARN", &format!("clarify.respond failed: {e}"));
                    }
                });
            }
            AppCommand::MutateModel {
                profile,
                session_id,
                provider,
                model,
                revision,
                generation,
            } => {
                let cl = client.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let mut payload = serde_json::Map::new();
                    payload.insert("model".to_string(), Value::String(model));
                    if !provider.trim().is_empty() {
                        payload.insert("provider".to_string(), Value::String(provider));
                    }
                    let params = SessionMutateParams {
                        session_id: session_id.clone(),
                        profile: Some(profile.clone()),
                        request_id: uuid_like_id(),
                        expected_revision: revision,
                        expected_generation: Some(generation),
                        operation: "model".to_string(),
                        payload: Value::Object(payload),
                    };
                    match call_session_mutate(&cl, params).await {
                        Ok(val) => {
                            let new_rev = val.get("revision").and_then(Value::as_u64);
                            let new_gen = val.get("execution_generation").and_then(Value::as_u64);
                            let _ = tx.send(GatewayUiUpdate::SessionSyncMeta {
                                profile,
                                session_id,
                                revision: new_rev,
                                execution_generation: new_gen,
                            });
                        }
                        Err(e) => {
                            log_line(
                                "WARN",
                                &format!(
                                    "session.mutate model failed profile={profile} session={session_id}: {e}"
                                ),
                            );
                            let _ = tx.send(GatewayUiUpdate::ErrorNotice {
                                session_id: Some(session_id),
                                message: format!("Model switch failed: {e}"),
                            });
                        }
                    }
                });
            }
            AppCommand::SlashExec {
                profile,
                session_id,
                command,
            } => {
                let cl = client.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    run_slash_command(&cl, &tx, &profile, &session_id, &command).await;
                });
            }
            AppCommand::FetchArchivedSessions { profile } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let Some(ep) = ep_slot.lock().await.clone() else {
                        return;
                    };
                    if let Ok(val) = http
                        .get_json(
                            &ep,
                            Some(&profile),
                            "/api/sessions?archived=true&limit=50",
                        )
                        .await
                    {
                        let arr = val
                            .as_array()
                            .or_else(|| val.get("sessions").and_then(Value::as_array))
                            .cloned()
                            .unwrap_or_default();
                        let sessions: Vec<hermes_protocol::SessionListRow> = arr
                            .into_iter()
                            .filter_map(|v| serde_json::from_value(v).ok())
                            .collect();
                        let _ = tx.send(GatewayUiUpdate::ArchivedSessions { profile, sessions });
                    }
                });
            }
            AppCommand::UnarchiveSession {
                profile,
                session_id,
            } => {
                let cl = client.clone();
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    if let Some(ep) = ep_slot.lock().await.clone() {
                        let enc = hermes_gateway::encode_uri_component(&session_id);
                        let _ = http
                            .patch_json(
                                &ep,
                                Some(&profile),
                                &format!("/api/sessions/{enc}"),
                                json!({ "archived": false }),
                            )
                            .await;
                        if let Ok(val) = http
                            .get_json(
                                &ep,
                                Some(&profile),
                                "/api/sessions?archived=true&limit=50",
                            )
                            .await
                        {
                            let arr = val
                                .as_array()
                                .or_else(|| val.get("sessions").and_then(Value::as_array))
                                .cloned()
                                .unwrap_or_default();
                            let sessions: Vec<hermes_protocol::SessionListRow> = arr
                                .into_iter()
                                .filter_map(|v| serde_json::from_value(v).ok())
                                .collect();
                            let _ = tx.send(GatewayUiUpdate::ArchivedSessions {
                                profile: profile.clone(),
                                sessions,
                            });
                        }
                    }
                    fetch_sessions(&cl, &profile, &tx).await;
                });
            }
            AppCommand::OpenCanonicalBotChat { profile } => {
                let cl = client.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    open_canonical_bot_chat(&cl, &tx, &profile).await;
                });
            }
            AppCommand::FetchSubagents {
                profile,
                session_id,
            } => {
                let cl = client.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    fetch_subagents(&cl, &profile, &session_id, &tx).await;
                });
            }
            AppCommand::FetchBgProcesses {
                profile,
                session_id,
            } => {
                let cl = client.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    fetch_bg_processes(&cl, &profile, &session_id, &tx).await;
                });
            }
            AppCommand::KillBgProcess {
                profile,
                session_id,
                process_id,
            } => {
                let cl = client.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let params = json!({
                        "session_id": session_id,
                        "process_id": process_id,
                        "profile": profile,
                    });
                    if let Err(e) = cl.call_raw("process.kill", params, 10_000).await {
                        log_line("WARN", &format!("process.kill failed: {e}"));
                    }
                    fetch_bg_processes(&cl, &profile, &session_id, &tx).await;
                });
            }
            AppCommand::InterruptSubagent {
                profile,
                session_id,
                subagent_id,
            } => {
                let cl = client.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let params = SubagentIdParams {
                        session_id: session_id.clone(),
                        subagent_id: subagent_id.clone(),
                        profile: Some(profile.clone()),
                    };
                    if let Err(e) = cl.call_typed_raw("subagent.interrupt", &params, 15_000).await {
                        log_line(
                            "WARN",
                            &format!("subagent.interrupt failed sub={subagent_id}: {e}"),
                        );
                    }
                    fetch_subagents(&cl, &profile, &session_id, &tx).await;
                });
            }
            AppCommand::SteerSubagent {
                profile,
                session_id,
                subagent_id,
                text,
            } => {
                let cl = client.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let params = SubagentSteerParams {
                        session_id: session_id.clone(),
                        subagent_id: subagent_id.clone(),
                        text,
                        profile: Some(profile.clone()),
                    };
                    if let Err(e) = cl.call_typed_raw("subagent.steer", &params, 15_000).await {
                        log_line(
                            "WARN",
                            &format!("subagent.steer failed sub={subagent_id}: {e}"),
                        );
                        let _ = tx.send(GatewayUiUpdate::ErrorNotice {
                            session_id: Some(session_id.clone()),
                            message: format!("Could not steer sub-agent: {e}"),
                        });
                    }
                    fetch_subagents(&cl, &profile, &session_id, &tx).await;
                });
            }
            AppCommand::SearchSessionsRemote { profile, query } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let Some(ep) = ep_slot.lock().await.clone() else {
                        return;
                    };
                    let path = format!(
                        "/api/sessions/search?q={}",
                        hermes_gateway::encode_uri_component(&query)
                    );
                    match http.get_json(&ep, Some(&profile), &path).await {
                        Ok(val) => {
                            let arr = val
                                .get("sessions")
                                .or_else(|| val.get("results"))
                                .and_then(Value::as_array)
                                .cloned()
                                .or_else(|| val.as_array().cloned())
                                .unwrap_or_default();
                            let rows: Vec<hermes_protocol::SessionListRow> = arr
                                .into_iter()
                                .filter_map(|v| serde_json::from_value(v).ok())
                                .collect();
                            let _ = tx.send(GatewayUiUpdate::SessionSearchResults(rows));
                        }
                        Err(e) => {
                            log_line("WARN", &format!("GET /api/sessions/search failed: {e}"));
                            let _ = tx.send(GatewayUiUpdate::SessionSearchResults(Vec::new()));
                        }
                    }
                });
            }
            AppCommand::FetchRollbackDiff {
                profile,
                session_id,
            } => {
                let cl = client.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let params = RollbackSessionDiffParams {
                        session_id,
                        profile: Some(profile),
                    };
                    match cl
                        .call_typed_raw("rollback.session_diff", &params, 20_000)
                        .await
                    {
                        Ok(val) => {
                            let stat = val
                                .get("stat")
                                .and_then(Value::as_str)
                                .map(ToString::to_string);
                            let diff = val
                                .get("diff")
                                .and_then(Value::as_str)
                                .map(ToString::to_string)
                                .or_else(|| {
                                    val.get("diff_lines")
                                        .and_then(Value::as_array)
                                        .map(|arr| {
                                            arr.iter()
                                                .filter_map(Value::as_str)
                                                .collect::<Vec<_>>()
                                                .join("\n")
                                        })
                                });
                            let error = val
                                .get("error")
                                .and_then(Value::as_str)
                                .filter(|s| !s.is_empty())
                                .map(ToString::to_string);
                            let _ = tx.send(GatewayUiUpdate::RollbackDiffLoaded {
                                stat,
                                diff,
                                error,
                            });
                        }
                        Err(e) => {
                            let _ = tx.send(GatewayUiUpdate::RollbackDiffLoaded {
                                stat: None,
                                diff: None,
                                error: Some(format!("{e}")),
                            });
                        }
                    }
                });
            }
        other => return Some(other),
    }
    None
}

async fn open_canonical_bot_chat(
    client: &GatewayWsClient,
    ui_tx: &mpsc::UnboundedSender<GatewayUiUpdate>,
    profile: &str,
) {
    let lookup = SessionListParams {
        profile: Some(profile.to_string()),
        scope: None,
        title: Some("Bot Chat".to_string()),
        limit: Some(1),
        include_hidden: Some(true),
        picker: None,
    };
    if let Ok(found) = client.call::<_, SessionListResult>("session.list", &lookup).await
        && let Some(row) = found.sessions.first()
    {
        let sid = row.effective_id().to_string();
        let rparams = SessionResumeParams {
            session_id: sid.clone(),
            profile: Some(profile.to_string()),
        };
        match client
            .call::<_, SessionResumeResult>("session.resume", &rparams)
            .await
        {
            Ok(mut res) => {
                let open_reqs = std::mem::take(&mut res.open_requests);
                let _ = ui_tx.send(GatewayUiUpdate::SessionResumed {
                    profile: profile.to_string(),
                    result: res,
                });
                replay_open_requests(client, ui_tx, open_reqs).await;
                fetch_subagents(client, profile, &sid, ui_tx).await;
                return;
            }
            Err(e) => {
                log_line(
                    "WARN",
                    &format!("Bot Chat resume failed profile={profile} session={sid}: {e}"),
                );
            }
        }
    }

    let mut create = SessionCreateParams::desktop(Some(profile.to_string()));
    create.request_id = Some(uuid_like_id());
    create.title = Some("Bot Chat".to_string());
    create.hidden = Some(true);
    create.follow_profile_config = Some(true);
    match client
        .call::<_, SessionCreateResult>("session.create", &create)
        .await
    {
        Ok(result) => {
            let _ = ui_tx.send(GatewayUiUpdate::SessionCreated {
                profile: profile.to_string(),
                result,
                initial_prompt: None,
            });
        }
        Err(e) => {
            log_line(
                "WARN",
                &format!("Bot Chat create failed profile={profile}: {e}"),
            );
            let _ = ui_tx.send(GatewayUiUpdate::ErrorNotice {
                session_id: None,
                message: format!("Could not open Bot Chat for {profile}: {e}"),
            });
        }
    }
}


async fn stage_attachments(
    client: &GatewayWsClient,
    profile: &str,
    session_id: &str,
    attachments: Vec<PendingAttachment>,
) -> (Vec<PromptAttachmentRef>, Vec<String>) {
    const MAX_IMAGE_BYTES: usize = 16 * 1024 * 1024;
    const MAX_MEDIA_BYTES: usize = 25 * 1024 * 1024;

    let mut refs = Vec::new();
    let mut fallback_notes = Vec::new();

    for att in attachments {
        match att {
            PendingAttachment::PastedImage { name, ext, bytes, .. } => {
                if bytes.len() > MAX_IMAGE_BYTES {
                    log_line("WARN", &format!("pasted image {name} exceeds 16 MB limit"));
                    continue;
                }
                let params = AttachBytesParams {
                    session_id: session_id.to_string(),
                    profile: Some(profile.to_string()),
                    content_base64: encode_base64(&bytes),
                    filename: Some(name.clone()),
                    ext: Some(ext),
                };
                match client
                    .call::<_, AttachBytesResult>("image.attach_bytes", &params)
                    .await
                {
                    Ok(res) if res.attached => {
                        refs.push(PromptAttachmentRef {
                            path: res.path,
                            mime: res.mime,
                        });
                    }
                    Ok(_) => log_line("WARN", &format!("image.attach_bytes rejected {name}")),
                    Err(e) => log_line("WARN", &format!("image.attach_bytes failed for {name}: {e}")),
                }
            }
            PendingAttachment::FilePath(path_str) => {
                let path = std::path::Path::new(&path_str);
                let ext = path
                    .extension()
                    .and_then(|s| s.to_str())
                    .unwrap_or("")
                    .to_ascii_lowercase();
                let filename = path
                    .file_name()
                    .and_then(|s| s.to_str())
                    .map(ToString::to_string);
                let is_image = matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "gif" | "webp");
                let is_media = matches!(
                    ext.as_str(),
                    "mp3"
                        | "wav"
                        | "m4a"
                        | "aac"
                        | "ogg"
                        | "opus"
                        | "flac"
                        | "mp4"
                        | "mov"
                        | "mkv"
                        | "webm"
                );
                if is_image || is_media {
                    let cap = if is_image {
                        MAX_IMAGE_BYTES
                    } else {
                        MAX_MEDIA_BYTES
                    };
                    let read_path = path.to_path_buf();
                    match tokio::task::spawn_blocking(move || {
                        let meta = std::fs::metadata(&read_path)?;
                        if meta.len() > cap as u64 {
                            return Err(std::io::Error::new(
                                std::io::ErrorKind::InvalidData,
                                "attachment too large",
                            ));
                        }
                        std::fs::read(&read_path)
                    })
                    .await
                    {
                        Ok(Ok(bytes)) => {
                            let method = if is_image {
                                "image.attach_bytes"
                            } else {
                                "media.attach_bytes"
                            };
                            let params = AttachBytesParams {
                                session_id: session_id.to_string(),
                                profile: Some(profile.to_string()),
                                content_base64: encode_base64(&bytes),
                                filename,
                                ext: (!ext.is_empty()).then_some(ext),
                            };
                            match client.call::<_, AttachBytesResult>(method, &params).await {
                                Ok(res) if res.attached => {
                                    refs.push(PromptAttachmentRef {
                                        path: res.path,
                                        mime: res.mime,
                                    });
                                    continue;
                                }
                                Err(e) => {
                                    log_line("WARN", &format!("{method} failed for {path_str}: {e}"));
                                }
                                Ok(_) => {}
                            }
                        }
                        Ok(Err(e)) => log_line("WARN", &format!("could not read {path_str}: {e}")),
                        Err(e) => log_line("WARN", &format!("read task failed for {path_str}: {e}")),
                    }
                }
                fallback_notes.push(format!("[Attachment: {path_str}]"));
            }
        }
    }
    (refs, fallback_notes)
}

async fn run_slash_command(
    cl: &GatewayWsClient,
    tx: &mpsc::UnboundedSender<GatewayUiUpdate>,
    profile: &str,
    session_id: &str,
    initial_command: &str,
) {
    let mut current = initial_command.to_string();
    for _ in 0..3 {
        let params = SlashExecParams {
            session_id: session_id.to_string(),
            command: current.clone(),
            profile: Some(profile.to_string()),
        };
        let normalized = match cl.call::<_, SlashExecResult>("slash.exec", &params).await {
            Ok(res) => Ok(res),
            Err(_) => {
                let mut parts = current.trim_start_matches('/').splitn(2, ' ');
                let name = parts.next().unwrap_or("").to_string();
                let arg = parts.next().unwrap_or("").to_string();
                let dparams = CommandDispatchParams {
                    session_id: session_id.to_string(),
                    name,
                    arg,
                    profile: Some(profile.to_string()),
                };
                cl.call::<_, CommandDispatchResult>("command.dispatch", &dparams)
                    .await
                    .map(|d| SlashExecResult {
                        kind: d.kind,
                        output: d.output,
                        warning: None,
                        message: d.message,
                        target: d.target,
                        notice: d.notice,
                        goal_resume: d.goal_resume,
                        display: d.display,
                        name: d.name,
                        status: d.status,
                    })
            }
        };
        let res = match normalized {
            Ok(r) => r,
            Err(e) => {
                let _ = tx.send(GatewayUiUpdate::ErrorNotice {
                    session_id: Some(session_id.to_string()),
                    message: format!("Slash command failed: {e}"),
                });
                return;
            }
        };

        match res.kind.as_deref() {
            Some("send") | Some("skill") => {
                if let Some(msg) = res.message.filter(|s| !s.trim().is_empty()) {
                    let _ = tx.send(GatewayUiUpdate::SlashSendPrompt {
                        profile: profile.to_string(),
                        session_id: session_id.to_string(),
                        message: msg,
                        display: res.display,
                        notice: res.notice.or(res.output).or(res.warning),
                        goal_resume: res.goal_resume,
                    });
                    return;
                }
                if let Some(out) = res.notice.or(res.output).or(res.warning)
                    && !out.trim().is_empty()
                {
                    let _ = tx.send(GatewayUiUpdate::SlashOutput {
                        session_id: session_id.to_string(),
                        output: out,
                    });
                }
                return;
            }
            Some("prefill") => {
                if let Some(msg) = res.message {
                    let _ = tx.send(GatewayUiUpdate::SlashPrefill {
                        session_id: session_id.to_string(),
                        message: msg,
                        notice: res.notice.or(res.output).or(res.warning),
                    });
                }
                return;
            }
            Some("alias") => {
                if let Some(target) = res.target.filter(|s| !s.trim().is_empty()) {
                    let trailing = current
                        .split_once(char::is_whitespace)
                        .map(|(_, rest)| rest.trim())
                        .unwrap_or("");
                    current = if !target.contains(char::is_whitespace) && !trailing.is_empty() {
                        format!("{target} {trailing}")
                    } else {
                        target
                    };
                    continue;
                }
                return;
            }
            _ => {
                if let Some(out) = res.output.or(res.notice).or(res.warning)
                    && !out.trim().is_empty()
                {
                    let _ = tx.send(GatewayUiUpdate::SlashOutput {
                        session_id: session_id.to_string(),
                        output: out,
                    });
                }
                return;
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn submit_prompt(
    client: &GatewayWsClient,
    ui_tx: &mpsc::UnboundedSender<GatewayUiUpdate>,
    profile: &str,
    session_id: &str,
    mut text: String,
    attachments: Vec<PendingAttachment>,
    queued: bool,
    reply_to: Option<Value>,
    goal_resume: Option<String>,
    mut api_text: Option<String>,
    surface: Option<String>,
    voice_context: Option<String>,
) -> bool {
    let staged_refs = if attachments.is_empty() {
        Vec::new()
    } else {
        let (refs, fallback_notes) = stage_attachments(client, profile, session_id, attachments).await;
        if !fallback_notes.is_empty() {
            let joined = fallback_notes.join("\n");
            text = if text.is_empty() {
                joined.clone()
            } else {
                format!("{text}\n\n{joined}")
            };
            if let Some(ref mut api) = api_text {
                api.push_str(&format!("\n\n{joined}"));
            }
        }
        refs
    };

    let queued_text = text.clone();
    let attachment_count = staged_refs.len();
    let has_attachments = attachment_count > 0;
    let has_reply_to = reply_to.is_some();
    let queued_display = if queued_text.trim().is_empty() && has_attachments {
        if attachment_count == 1 {
            "[Attachment]".to_string()
        } else {
            format!("[{attachment_count} attachments]")
        }
    } else {
        queued_text.clone()
    };
    let trimmed_queued = queued_text.trim();
    let can_steer =
        !has_attachments && !has_reply_to && !trimmed_queued.is_empty() && !trimmed_queued.starts_with('/');
    let can_replace = !has_attachments && !trimmed_queued.is_empty();
    let history_text = trimmed_queued.to_string();
    let mut params = PromptSubmitParams {
        session_id: session_id.to_string(),
        text,
        profile: Some(profile.to_string()),
        submission_id: uuid_like_id(),
        queued: queued.then_some(true),
        attachments: has_attachments.then_some(staged_refs),
        reply_to,
        goal_resume,
        api_text,
        surface,
        voice_context,
    };
    let mut resp = client.call_typed_raw("prompt.submit", &params, 120_000).await;
    if let Err(ref e) = resp
        && params.api_text.is_some()
        && e.to_string()
            .contains("invalid params for prompt.submit: api_text:")
        && let Some(inlined) = params.api_text.take()
    {
        params.text = inlined;
        resp = client.call_typed_raw("prompt.submit", &params, 120_000).await;
    }
    match resp {
        Ok(val) => {
            if !history_text.is_empty() {
                let cl_hist = client.clone();
                let prof_hist = profile.to_string();
                tokio::spawn(async move {
                    let hp = PromptHistoryAddParams {
                        profile: Some(prof_hist),
                        text: history_text,
                    };
                    let _ = cl_hist
                        .call_typed_raw("prompt.history.add", &hp, 5_000)
                        .await;
                });
            }
            if let Some(exec_gen) = val.get("execution_generation").and_then(Value::as_u64) {
                let _ = ui_tx.send(GatewayUiUpdate::SessionSyncMeta {
                    profile: profile.to_string(),
                    session_id: session_id.to_string(),
                    revision: None,
                    execution_generation: Some(exec_gen),
                });
            }
            // Only surface in the queued follow-ups strip when we actually submitted
            // with `queued: true` while a turn was already running. Canonical
            // session-authority-v1 returns `{ status: "queued", admission_id }` as
            // the durable receipt even for ordinary idle-session sends.
            if queued
                && val.get("status").and_then(Value::as_str) == Some("queued")
                && let Some(adm_id) = val.get("admission_id").and_then(Value::as_str)
            {
                let _ = ui_tx.send(GatewayUiUpdate::PromptQueued {
                    profile: profile.to_string(),
                    session_id: session_id.to_string(),
                    admission_id: adm_id.to_string(),
                    text: queued_display,
                    can_steer,
                    can_replace,
                });
                true
            } else {
                false
            }
        }
        Err(e) => {
            log_line(
                "WARN",
                &format!("prompt.submit failed profile={profile} session={session_id}: {e}"),
            );
            let _ = ui_tx.send(GatewayUiUpdate::ErrorNotice {
                session_id: Some(session_id.to_string()),
                message: format!("Prompt failed: {e}"),
            });
            false
        }
    }
}

async fn fetch_bg_processes(
    client: &GatewayWsClient,
    profile: &str,
    session_id: &str,
    ui_tx: &mpsc::UnboundedSender<GatewayUiUpdate>,
) {
    let proc_params = ProcessListParams {
        session_id: session_id.to_string(),
        profile: Some(profile.to_string()),
    };
    if let Ok(v) = client
        .call_typed_raw("process.list", &proc_params, 8_000)
        .await
    {
        let procs = v
            .get("processes")
            .or_else(|| v.as_array().map(|_| &v))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let _ = ui_tx.send(GatewayUiUpdate::SessionFlagsLoaded {
            profile: profile.to_string(),
            session_id: session_id.to_string(),
            busy_mode: None,
            yolo: None,
            processes: Some(procs),
        });
    }
}

async fn fetch_session_controls(
    client: &GatewayWsClient,
    profile: &str,
    session_id: &str,
    ui_tx: &mpsc::UnboundedSender<GatewayUiUpdate>,
) {
    let ctrl_params = json!({ "session_id": session_id, "profile": profile });
    let busy_params = json!({ "session_id": session_id, "profile": profile, "key": "busy" });
    let yolo_params = json!({ "session_id": session_id, "profile": profile, "key": "yolo" });
    let proc_params = ProcessListParams {
        session_id: session_id.to_string(),
        profile: Some(profile.to_string()),
    };
    let (ctrl_res, busy_res, yolo_res, proc_res) = tokio::join!(
        client.call_typed_raw("session.control.read", &ctrl_params, 8_000),
        client.call_typed_raw("config.get", &busy_params, 8_000),
        client.call_typed_raw("config.get", &yolo_params, 8_000),
        client.call_typed_raw("process.list", &proc_params, 8_000),
    );
    if let Ok(val) = ctrl_res {
        let control = val.get("control").cloned().unwrap_or(val);
        let _ = ui_tx.send(GatewayUiUpdate::SessionControlLoaded {
            profile: profile.to_string(),
            session_id: session_id.to_string(),
            control,
        });
    }
    let busy_mode = busy_res
        .ok()
        .and_then(|v| v.get("value").and_then(Value::as_str).map(ToString::to_string));
    let yolo = yolo_res.ok().and_then(|v| {
        v.get("value")
            .and_then(Value::as_str)
            .map(|s| s == "1" || s == "on" || s == "true")
    });
    let processes = proc_res.ok().and_then(|v| {
        v.get("processes")
            .or_else(|| v.as_array().map(|_| &v))
            .and_then(Value::as_array)
            .cloned()
    });
    if busy_mode.is_some() || yolo.is_some() || processes.is_some() {
        let _ = ui_tx.send(GatewayUiUpdate::SessionFlagsLoaded {
            profile: profile.to_string(),
            session_id: session_id.to_string(),
            busy_mode,
            yolo,
            processes,
        });
    }
}

pub(crate) fn normalize_reasoning_effort_wire(effort: &str) -> Value {
    let norm = effort.trim().to_ascii_lowercase();
    match norm.as_str() {
        "" | "auto" | "default" => Value::Null,
        "off" | "false" | "disabled" | "none" => Value::String("none".to_string()),
        _ => Value::String(norm),
    }
}

fn session_mutate_timeout_ms(operation: &str) -> u64 {
    if operation == "compress" {
        600_000
    } else {
        30_000
    }
}

async fn call_session_mutate(
    client: &GatewayWsClient,
    mut params: SessionMutateParams,
) -> Result<Value, GatewayWsError> {
    let timeout_ms = session_mutate_timeout_ms(&params.operation);
    let first = client
        .call_typed_raw("session.mutate", &params, timeout_ms)
        .await;
    match first {
        Err(GatewayWsError::Rpc(ref err)) => {
            let reason = err
                .data
                .as_ref()
                .and_then(|d| d.get("reason"))
                .and_then(Value::as_str);
            if matches!(reason, Some("revision_conflict") | Some("stale_generation")) {
                let fresh_rev = err
                    .data
                    .as_ref()
                    .and_then(|d| d.get("revision"))
                    .and_then(Value::as_u64);
                let fresh_gen = err
                    .data
                    .as_ref()
                    .and_then(|d| d.get("execution_generation"))
                    .and_then(Value::as_u64);
                if fresh_rev.is_some() || fresh_gen.is_some() {
                    if let Some(r) = fresh_rev {
                        params.expected_revision = r;
                    }
                    if let Some(g) = fresh_gen
                        && params.expected_generation.is_some()
                    {
                        params.expected_generation = Some(g);
                    }
                    params.request_id = uuid_like_id();
                    return client
                        .call_typed_raw("session.mutate", &params, timeout_ms)
                        .await;
                }
            }
            first
        }
        other => other,
    }
}

pub(crate) async fn fetch_subagents(
    client: &GatewayWsClient,
    profile: &str,
    session_id: &str,
    ui_tx: &mpsc::UnboundedSender<GatewayUiUpdate>,
) {
    let params = SubagentListParams {
        session_id: session_id.to_string(),
        profile: Some(profile.to_string()),
    };
    if let Ok(result) = client
        .call::<_, SubagentListResult>("subagent.list", &params)
        .await
    {
        let _ = ui_tx.send(GatewayUiUpdate::SubagentsList {
            profile: profile.to_string(),
            session_id: session_id.to_string(),
            result,
        });
    }
}

pub(crate) async fn fetch_projects(
    client: &GatewayWsClient,
    profile: &str,
    ui_tx: &mpsc::UnboundedSender<GatewayUiUpdate>,
) {
    match client
        .call::<_, ProjectsListResult>("projects.list", &json!({ "profile": profile }))
        .await
    {
        Ok(res) => {
            let _ = ui_tx.send(GatewayUiUpdate::Projects {
                profile: profile.to_string(),
                projects: res.projects,
                active_id: res.active_id,
            });
        }
        Err(e) => {
            log_line(
                "WARN",
                &format!("projects.list failed for profile={profile}: {e}"),
            );
        }
    }
}

fn build_session_unread_mutate_payload(unread: bool) -> Value {
    json!({ "unread": unread })
}

fn build_session_unread_http_patch_body(
    unread: bool,
    request_id: &str,
    expected_revision: u64,
    profile: &str,
) -> Value {
    json!({
        "unread": unread,
        "request_id": request_id,
        "expected_revision": expected_revision,
        "profile": profile,
    })
}

#[allow(clippy::too_many_arguments)]
async fn apply_session_unread(
    client: &GatewayWsClient,
    http_client: &std::sync::Arc<hermes_gateway::GatewayHttpClient>,
    active_endpoint: &std::sync::Arc<
        tokio::sync::Mutex<Option<hermes_protocol::GatewayEndpoint>>,
    >,
    profile: String,
    session_id: String,
    unread: bool,
    revision: u64,
    ui_tx: &mpsc::UnboundedSender<GatewayUiUpdate>,
) {
    let ws_params = SessionMutateParams {
        session_id: session_id.clone(),
        profile: Some(profile.clone()),
        request_id: uuid_like_id(),
        expected_revision: revision,
        expected_generation: None,
        operation: "sidebar".to_string(),
        payload: build_session_unread_mutate_payload(unread),
    };
    let mut final_err: Option<String> = match call_session_mutate(client, ws_params).await {
        Ok(_) => None,
        Err(ws_err) => Some(ws_err.to_string()),
    };

    if let Some(ws_err_msg) = final_err.clone()
        && let Some(ep) = active_endpoint.lock().await.clone()
    {
        let enc = hermes_gateway::encode_uri_component(&session_id);
        let snap_rev = http_client
            .get_json(
                &ep,
                Some(&profile),
                &format!("/api/sessions/{enc}/mutation-snapshot"),
            )
            .await
            .ok()
            .and_then(|v| v.get("runtime_revision").and_then(Value::as_u64))
            .unwrap_or(revision);
        match http_client
            .patch_json(
                &ep,
                Some(&profile),
                &format!("/api/sessions/{enc}"),
                build_session_unread_http_patch_body(unread, &uuid_like_id(), snap_rev, &profile),
            )
            .await
        {
            Ok(_) => final_err = None,
            Err(http_err) => {
                final_err = Some(format!("{ws_err_msg}; HTTP fallback: {http_err}"));
            }
        }
    }

    if let Some(err) = final_err {
        log_line(
            "WARN",
            &format!("set session unread failed profile={profile} session={session_id}: {err}"),
        );
    }

    fetch_sessions(client, &profile, ui_tx).await;
}

#[allow(clippy::too_many_arguments)]
async fn apply_session_project_membership(
    client: &GatewayWsClient,
    http_client: &std::sync::Arc<hermes_gateway::GatewayHttpClient>,
    active_endpoint: &std::sync::Arc<
        tokio::sync::Mutex<Option<hermes_protocol::GatewayEndpoint>>,
    >,
    profile: String,
    session_id: String,
    membership: ProjectMembershipEdit,
    revision: u64,
    ui_tx: &mpsc::UnboundedSender<GatewayUiUpdate>,
) {
    let wire = membership.to_wire_json();
    let ws_params = SessionMutateParams {
        session_id: session_id.clone(),
        profile: Some(profile.clone()),
        request_id: uuid_like_id(),
        expected_revision: revision,
        expected_generation: None,
        operation: "sidebar".to_string(),
        payload: json!({ "project_membership": wire.clone() }),
    };
    let mut final_err: Option<String> = match call_session_mutate(client, ws_params).await {
        Ok(_) => None,
        Err(ws_err) => Some(ws_err.to_string()),
    };

    if let Some(ws_err_msg) = final_err.clone()
        && let Some(ep) = active_endpoint.lock().await.clone()
    {
        let enc = hermes_gateway::encode_uri_component(&session_id);
        let snap_rev = http_client
            .get_json(
                &ep,
                Some(&profile),
                &format!("/api/sessions/{enc}/mutation-snapshot"),
            )
            .await
            .ok()
            .and_then(|v| v.get("runtime_revision").and_then(Value::as_u64))
            .unwrap_or(revision);
        match http_client
            .patch_json(
                &ep,
                Some(&profile),
                &format!("/api/sessions/{enc}"),
                json!({
                    "project_membership": wire,
                    "request_id": uuid_like_id(),
                    "expected_revision": snap_rev,
                    "profile": profile,
                }),
            )
            .await
        {
            Ok(_) => final_err = None,
            Err(http_err) => {
                final_err = Some(format!("{ws_err_msg}; HTTP fallback: {http_err}"));
            }
        }
    }

    if let Some(err) = final_err {
        log_line(
            "WARN",
            &format!(
                "set session project failed profile={profile} session={session_id}: {err}"
            ),
        );
        let _ = ui_tx.send(GatewayUiUpdate::ErrorNotice {
            session_id: Some(session_id),
            message: format!("Could not update session project: {err}"),
        });
    }

    fetch_sessions(client, &profile, ui_tx).await;
    fetch_projects(client, &profile, ui_tx).await;
}

pub(crate) async fn fetch_sessions(
    client: &GatewayWsClient,
    profile: &str,
    ui_tx: &mpsc::UnboundedSender<GatewayUiUpdate>,
) {
    fetch_sessions_with_limit(client, profile, 100, ui_tx).await;
}

pub(crate) async fn fetch_sessions_with_limit(
    client: &GatewayWsClient,
    profile: &str,
    limit: u32,
    ui_tx: &mpsc::UnboundedSender<GatewayUiUpdate>,
) {
    let live_params = SessionListParams {
        profile: Some(profile.to_string()),
        scope: Some("live".to_string()),
        limit: Some(limit),
        include_hidden: Some(false),
        picker: Some(true),
        ..Default::default()
    };
    let stored_params = SessionListParams {
        profile: Some(profile.to_string()),
        scope: Some("stored".to_string()),
        limit: Some(limit),
        include_hidden: Some(false),
        picker: Some(true),
        ..Default::default()
    };
    let (live_res, stored_res) = tokio::join!(
        client.call::<_, SessionListResult>("session.list", &live_params),
        client.call::<_, SessionListResult>("session.list", &stored_params),
    );
    if let Err(ref e) = live_res {
        log_line(
            "WARN",
            &format!("session.list (live) failed for profile={profile}: {e}"),
        );
    }
    if let Err(ref e) = stored_res {
        log_line(
            "WARN",
            &format!("session.list (stored) failed for profile={profile}: {e}"),
        );
    }
    if live_res.is_ok() || stored_res.is_ok() {
        let has_more = stored_res
            .as_ref()
            .is_ok_and(|r| r.sessions.len() >= limit as usize);
        let merged = hermes_protocol::merge_session_rows(
            live_res.map(|r| r.sessions).unwrap_or_default(),
            stored_res.map(|r| r.sessions).unwrap_or_default(),
        )
        .into_iter()
        .filter(|row| {
            !row.profile
                .as_deref()
                .is_some_and(|rp| !rp.trim().is_empty() && rp.trim() != profile)
        })
        .collect();
        let _ = ui_tx.send(GatewayUiUpdate::Sessions {
            profile: profile.to_string(),
            sessions: merged,
            has_more,
        });
    }
}

fn format_compact_tokens(n: u64) -> String {
    if n >= 1_000 {
        format!("{:.1}k", n as f64 / 1_000.0)
    } else {
        n.to_string()
    }
}

pub(crate) fn format_compress_result(val: &Value) -> (bool, String) {
    let status = val.get("status").and_then(Value::as_str);
    if status == Some("pending") {
        return (true, String::new());
    }
    if val.get("lock_held").and_then(Value::as_bool) == Some(true) {
        let msg = val
            .get("message")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("Context compression is already running for this session.")
            .to_string();
        return (false, msg);
    }
    if status == Some("preview")
        && let Some(lines) = val.get("lines").and_then(Value::as_array)
    {
        let joined = lines
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join("\n");
        return (false, joined);
    }
    if status == Some("aborted") {
        let msg = val
            .get("summary")
            .and_then(|s| s.get("message").or(Some(s)))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("Context compression aborted (nothing changed).")
            .to_string();
        return (false, msg);
    }
    let before_m = val.get("before_messages").and_then(Value::as_u64);
    let after_m = val.get("after_messages").and_then(Value::as_u64);
    let before_t = val.get("before_tokens").and_then(Value::as_u64);
    let after_t = val.get("after_tokens").and_then(Value::as_u64);
    let mut parts = Vec::new();
    if let (Some(bm), Some(am)) = (before_m, after_m) {
        parts.push(format!("{bm} → {am} messages"));
    }
    if let (Some(bt), Some(at)) = (before_t, after_t) {
        if bt > 0 && at <= bt {
            let pct = (((bt - at) as f64 / bt as f64) * 100.0).round() as u64;
            parts.push(format!(
                "~{} → ~{} tok (-{pct}%)",
                format_compact_tokens(bt),
                format_compact_tokens(at)
            ));
        } else {
            parts.push(format!(
                "~{} → ~{} tok",
                format_compact_tokens(bt),
                format_compact_tokens(at)
            ));
        }
    }
    if !parts.is_empty() {
        return (false, format!("Context compacted: {}", parts.join(" · ")));
    }
    let fallback = val
        .get("summary")
        .and_then(|s| s.get("message").or(Some(s)))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Context compacted.")
        .to_string();
    (false, fallback)
}

async fn replay_open_requests(
    client: &GatewayWsClient,
    ui_tx: &mpsc::UnboundedSender<GatewayUiUpdate>,
    open_requests: Vec<hermes_protocol::OpenRequestEntry>,
) {
    for entry in open_requests {
        if entry.id.trim().is_empty() || entry.method.trim().is_empty() {
            continue;
        }
        if let Some(srq) = client
            .make_replayed_server_request(entry.id, entry.method, entry.params)
            .await
        {
            let _ = ui_tx.send(GatewayUiUpdate::ServerRequest(srq));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_compress_result_formats_savings_pending_and_aborted() {
        let (def, msg) = format_compress_result(&json!({
            "status": "compressed",
            "before_messages": 84,
            "after_messages": 12,
            "before_tokens": 142_300,
            "after_tokens": 18_400,
        }));
        assert!(!def);
        assert_eq!(msg, "Context compacted: 84 → 12 messages · ~142.3k → ~18.4k tok (-87%)");

        let (def_p, msg_p) = format_compress_result(&json!({ "status": "pending" }));
        assert!(def_p);
        assert!(msg_p.is_empty());

        let (def_a, msg_a) = format_compress_result(&json!({ "status": "aborted" }));
        assert!(!def_a);
        assert_eq!(msg_a, "Context compression aborted (nothing changed).");

        let (def_l, msg_l) = format_compress_result(&json!({
            "lock_held": true,
            "message": "Already compacting.",
        }));
        assert!(!def_l);
        assert_eq!(msg_l, "Already compacting.");

        let (def_pv, msg_pv) = format_compress_result(&json!({
            "status": "preview",
            "lines": ["Line 1", "Line 2"],
        }));
        assert!(!def_pv);
        assert_eq!(msg_pv, "Line 1\nLine 2");
    }

    #[test]
    fn session_mutate_timeout_gives_compress_ten_minutes() {
        assert_eq!(session_mutate_timeout_ms("compress"), 600_000);
        assert_eq!(session_mutate_timeout_ms("title"), 30_000);
    }

    #[test]
    fn normalize_reasoning_effort_maps_auto_off_and_levels() {
        assert_eq!(normalize_reasoning_effort_wire(""), Value::Null);
        assert_eq!(normalize_reasoning_effort_wire(" Auto "), Value::Null);
        assert_eq!(normalize_reasoning_effort_wire("default"), Value::Null);
        assert_eq!(normalize_reasoning_effort_wire("off"), json!("none"));
        assert_eq!(normalize_reasoning_effort_wire("DISABLED"), json!("none"));
        assert_eq!(normalize_reasoning_effort_wire("High"), json!("high"));
    }

    #[test]
    fn build_session_unread_payload_and_patch_body() {
        assert_eq!(build_session_unread_mutate_payload(true), json!({ "unread": true }));
        assert_eq!(build_session_unread_mutate_payload(false), json!({ "unread": false }));

        let body = build_session_unread_http_patch_body(true, "req-42", 7, "work");
        assert_eq!(body["unread"], true);
        assert_eq!(body["request_id"], "req-42");
        assert_eq!(body["expected_revision"], 7);
        assert_eq!(body["profile"], "work");
    }
}

