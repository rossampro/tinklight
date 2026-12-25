use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};

use hermes_gateway::{GatewayHttpClient, GatewayWsClient, GatewayWsError};
use hermes_host::{Win32TrayHost, log_line};
use hermes_protocol::{
    AttachBytesParams, AttachBytesResult, CommandDispatchParams, CommandDispatchResult,
    GatewayEndpoint, GroupsCapabilitiesResult, GroupsListResult, GroupsLogResult,
    GroupsStateResult, ModelOptionsResult, ProfilesConfigureParams, ProfilesCreateParams,
    ProfilesDescribeResult, ProfilesListResult, PromptAttachmentRef, PromptCancelParams,
    PromptSteerQueuedParams, PromptSubmitParams, SessionCreateParams, SessionCreateResult,
    SessionInterruptParams, SessionListParams, SessionListResult, SessionMutateParams,
    SessionResumeParams, SessionResumeResult, SlashExecParams, SlashExecResult, SubagentIdParams,
    SubagentListParams, SubagentListResult, SubagentSteerParams, encode_base64,
    is_gone_session_error,
};
use hermes_ui::{AppCommand, GatewayUiUpdate, PendingAttachment};
use serde_json::{Value, json};
use tokio::sync::mpsc;

use crate::supervisor::sniff_image_mime;

pub(crate) async fn dispatch_rpc_command(
    cmd: AppCommand,
    client: &GatewayWsClient,
    http_client: &Arc<GatewayHttpClient>,
    img_http: &Option<reqwest::Client>,
    active_endpoint: &Arc<tokio::sync::Mutex<Option<GatewayEndpoint>>>,
    ui_tx: &mpsc::UnboundedSender<GatewayUiUpdate>,
    tray_slot: &Arc<OnceLock<Arc<Win32TrayHost>>>,
) {
    match cmd {
        AppCommand::Reconnect | AppCommand::SwitchConnection { .. } => {}
            AppCommand::RefreshSessions { profile } => {
                let cl = client.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    fetch_sessions(&cl, &profile, &tx).await;
                });
            }
AppCommand::CreateSession {
                profile,
                initial_prompt,
                attachments,
                reply_to,
            } => {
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
                                )
                                .await;
                            }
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
                        Ok(result) => {
                            let _ = tx.send(GatewayUiUpdate::SessionResumed {
                                profile: profile.clone(),
                                result,
                            });
                            fetch_subagents(&cl, &profile, &session_id, &tx).await;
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
            AppCommand::SubmitPrompt {
                profile,
                session_id,
                text,
                attachments,
                queued,
                reply_to,
            } => {
                let cl = client.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    submit_prompt(&cl, &tx, &profile, &session_id, text, attachments, queued, reply_to)
                        .await;
                });
            }
            AppCommand::SteerQueued {
                profile,
                session_id,
                admission_id,
            } => {
                let cl = client.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let params = PromptSteerQueuedParams {
                        session_id: session_id.clone(),
                        profile: Some(profile.clone()),
                        admission_id: admission_id.clone(),
                    };
                    match cl
                        .call_raw(
                            "prompt.steer_queued",
                            serde_json::to_value(params).unwrap(),
                            15_000,
                        )
                        .await
                    {
                        Ok(_) => {
                            let _ = tx.send(GatewayUiUpdate::PromptQueueRemoved {
                                profile,
                                session_id,
                                admission_id,
                                promoted: true,
                            });
                        }
                        Err(e) => {
                            log_line("WARN", &format!("prompt.steer_queued failed: {e}"));
                            let _ = tx.send(GatewayUiUpdate::ErrorNotice {
                                session_id: Some(session_id),
                                message: format!("Could not steer queued message: {e}"),
                            });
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
                    if let Err(e) = cl
                        .call_raw(
                            "prompt.cancel",
                            serde_json::to_value(params).unwrap(),
                            15_000,
                        )
                        .await
                    {
                        log_line("WARN", &format!("prompt.cancel failed: {e}"));
                    } else {
                        let _ = tx.send(GatewayUiUpdate::PromptQueueRemoved {
                            profile,
                            session_id,
                            admission_id,
                            promoted: false,
                        });
                    }
                });
            }
AppCommand::MutateReasoning {
                profile,
                session_id,
                effort,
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
                        operation: "reasoning".to_string(),
                        payload: json!({ "effort": effort }),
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
                                if let Ok(res) = cl
                                    .call::<_, SessionResumeResult>("session.resume", &rparams)
                                    .await
                                {
                                    let _ = tx.send(GatewayUiUpdate::SessionResumed {
                                        profile: profile.clone(),
                                        result: res,
                                    });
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
                        operation: "compress".to_string(),
                        payload: json!({}),
                    };
                    match call_session_mutate(&cl, params).await {
                        Ok(val) => {
                            let _ = tx.send(GatewayUiUpdate::SessionSyncMeta {
                                profile: profile.clone(),
                                session_id: session_id.clone(),
                                revision: val.get("revision").and_then(Value::as_u64),
                                execution_generation: val
                                    .get("execution_generation")
                                    .and_then(Value::as_u64),
                            });
                            let _ = tx.send(GatewayUiUpdate::SlashOutput {
                                session_id,
                                output: "Context compacted.".to_string(),
                            });
                        }
                        Err(e) => {
                            log_line("WARN", &format!("session.mutate compress failed: {e}"));
                            let _ = tx.send(GatewayUiUpdate::ErrorNotice {
                                session_id: Some(session_id),
                                message: format!("Compact failed: {e}"),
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
                    if let Err(e) = cl
                        .call_raw(
                            "session.interrupt",
                            serde_json::to_value(params).unwrap(),
                            15_000,
                        )
                        .await
                    {
                        log_line(
                            "WARN",
                            &format!(
                                "session.interrupt failed profile={profile} session={session_id}: {e}"
                            ),
                        );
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
                    let params = SlashExecParams {
                        session_id: session_id.clone(),
                        command: command.clone(),
                        profile: Some(profile.clone()),
                    };
                    match cl.call::<_, SlashExecResult>("slash.exec", &params).await {
                        Ok(res) => {
                            if res.kind.as_deref() == Some("skill")
                                && let Some(msg) = res.message
                            {
                                let _ = tx.send(GatewayUiUpdate::SkillPrompt {
                                    profile,
                                    session_id,
                                    message: msg,
                                });
                            } else if let Some(out) = res.output.or(res.warning) {
                                let _ = tx.send(GatewayUiUpdate::SlashOutput {
                                    session_id,
                                    output: out,
                                });
                            }
                        }
                        Err(_) => {
                            let mut parts = command.trim_start_matches('/').splitn(2, ' ');
                            let name = parts.next().unwrap_or("").to_string();
                            let arg = parts.next().unwrap_or("").to_string();
                            let dparams = CommandDispatchParams {
                                session_id: session_id.clone(),
                                name,
                                arg,
                                profile: Some(profile.clone()),
                            };
                            match cl
                                .call::<_, CommandDispatchResult>("command.dispatch", &dparams)
                                .await
                            {
                                Ok(res) if res.kind.as_deref() == Some("skill") => {
                                    if let Some(msg) = res.message {
                                        let _ = tx.send(GatewayUiUpdate::SkillPrompt {
                                            profile,
                                            session_id,
                                            message: msg,
                                        });
                                    }
                                }
                                Ok(res) => {
                                    if let Some(out) = res.output {
                                        let _ = tx.send(GatewayUiUpdate::SlashOutput {
                                            session_id,
                                            output: out,
                                        });
                                    }
                                }
                                Err(e) => {
                                    let _ = tx.send(GatewayUiUpdate::ErrorNotice {
                                        session_id: Some(session_id),
                                        message: format!("Slash command failed: {e}"),
                                    });
                                }
                            }
                        }
                    }
                });
            }
            AppCommand::FetchCron => {
                let cl = client.clone();
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    refresh_cron(&cl, &http, &ep_slot, &tx).await;
                });
            }
            AppCommand::TriggerCron { job_id, profile } => {
                let cl = client.clone();
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let mut done = false;
                    if is_safe_cron_job_id(&job_id)
                        && let Some(ep) = ep_slot.lock().await.clone()
                    {
                        let prof = profile.as_deref().unwrap_or("default");
                        done = http
                            .request_json(
                                &ep,
                                Some(prof),
                                reqwest::Method::POST,
                                &format!("/api/cron/jobs/{job_id}/trigger"),
                                None,
                            )
                            .await
                            .is_ok();
                    }
                    if !done {
                        let _ = cl
                            .call_raw("cron.submit", json!({ "job_id": job_id }), 15_000)
                            .await;
                    }
                    refresh_cron(&cl, &http, &ep_slot, &tx).await;
                });
            }
            AppCommand::CreateCron {
                name,
                schedule,
                prompt,
                profile,
                deliver,
            } => {
                let cl = client.clone();
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let mut done = false;
                    let mut body = json!({
                        "name": name,
                        "schedule": schedule,
                        "prompt": prompt,
                    });
                    if let Some(d) = deliver.as_deref().filter(|s| !s.is_empty() && *s != "local") {
                        body["deliver"] = json!(d);
                    }
                    if let Some(ep) = ep_slot.lock().await.clone() {
                        let prof = profile.as_deref().unwrap_or("default");
                        done = http
                            .post_json(&ep, Some(prof), "/api/cron/jobs", body.clone())
                            .await
                            .is_ok();
                    }
                    if !done {
                        let mut rpc_body = body;
                        rpc_body["action"] = json!("create");
                        if let Err(e) = cl.call_raw("cron.manage", rpc_body, 15_000).await {
                            log_line("WARN", &format!("cron.manage create failed: {e}"));
                        }
                    }
                    refresh_cron(&cl, &http, &ep_slot, &tx).await;
                });
            }
            AppCommand::UpdateCron {
                job_id,
                profile,
                name,
                schedule,
                prompt,
                deliver,
            } => {
                let cl = client.clone();
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let mut updates = json!({
                        "name": name,
                        "schedule": schedule,
                        "prompt": prompt,
                    });
                    if let Some(d) = deliver.as_deref().filter(|s| !s.is_empty()) {
                        updates["deliver"] = json!(d);
                    }
                    let mut done = false;
                    if is_safe_cron_job_id(&job_id)
                        && let Some(ep) = ep_slot.lock().await.clone()
                    {
                        let prof = profile.as_deref().unwrap_or("default");
                        done = http
                            .put_json(
                                &ep,
                                Some(prof),
                                &format!("/api/cron/jobs/{job_id}"),
                                json!({ "updates": updates }),
                            )
                            .await
                            .is_ok();
                    }
                    if !done {
                        let _ = cl
                            .call_raw(
                                "cron.manage",
                                json!({
                                    "action": "update",
                                    "job_id": job_id,
                                    "name": name,
                                    "schedule": schedule,
                                    "prompt": prompt,
                                }),
                                15_000,
                            )
                            .await;
                    }
                    refresh_cron(&cl, &http, &ep_slot, &tx).await;
                });
            }
            AppCommand::FetchCronDeliveryTargets { profile } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let Some(ep) = ep_slot.lock().await.clone() else {
                        return;
                    };
                    if let Ok(val) = http
                        .get_json(&ep, Some(&profile), "/api/cron/delivery-targets")
                        .await
                    {
                        let targets = val
                            .get("targets")
                            .and_then(Value::as_array)
                            .cloned()
                            .unwrap_or_default();
                        let _ = tx.send(GatewayUiUpdate::CronDeliveryTargets(targets));
                    }
                });
            }
            AppCommand::FetchCronRuns { job_id, profile } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    if !is_safe_cron_job_id(&job_id) {
                        return;
                    }
                    let Some(ep) = ep_slot.lock().await.clone() else {
                        return;
                    };
                    if let Ok(val) = http
                        .get_json(
                            &ep,
                            Some(&profile),
                            &format!("/api/cron/jobs/{job_id}/runs?limit=20"),
                        )
                        .await
                    {
                        let runs = val
                            .get("runs")
                            .and_then(Value::as_array)
                            .cloned()
                            .unwrap_or_default();
                        let _ = tx.send(GatewayUiUpdate::CronRuns { job_id, runs });
                    }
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
            AppCommand::ToggleCron {
                job_id,
                paused,
                profile,
            } => {
                let cl = client.clone();
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let action = if paused { "resume" } else { "pause" };
                    let mut done = false;
                    if is_safe_cron_job_id(&job_id)
                        && let Some(ep) = ep_slot.lock().await.clone()
                    {
                        let prof = profile.as_deref().unwrap_or("default");
                        done = http
                            .request_json(
                                &ep,
                                Some(prof),
                                reqwest::Method::POST,
                                &format!("/api/cron/jobs/{job_id}/{action}"),
                                None,
                            )
                            .await
                            .is_ok();
                    }
                    if !done
                        && let Err(e) = cl
                            .call_raw(
                                "cron.manage",
                                json!({ "action": action, "job_id": job_id }),
                                15_000,
                            )
                            .await
                    {
                        log_line("WARN", &format!("cron.manage {action} failed: {e}"));
                    }
                    refresh_cron(&cl, &http, &ep_slot, &tx).await;
                });
            }
            AppCommand::DeleteCron { job_id, profile } => {
                let cl = client.clone();
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let mut done = false;
                    if is_safe_cron_job_id(&job_id)
                        && let Some(ep) = ep_slot.lock().await.clone()
                    {
                        let prof = profile.as_deref().unwrap_or("default");
                        done = http
                            .delete_json(&ep, Some(prof), &format!("/api/cron/jobs/{job_id}"))
                            .await
                            .is_ok();
                    }
                    if !done
                        && let Err(e) = cl
                            .call_raw(
                                "cron.manage",
                                json!({ "action": "delete", "job_id": job_id }),
                                15_000,
                            )
                            .await
                    {
                        log_line("WARN", &format!("cron.manage delete failed: {e}"));
                    }
                    refresh_cron(&cl, &http, &ep_slot, &tx).await;
                });
            }
            AppCommand::SaveProviderKey { slug, api_key } => {
                let cl = client.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    match cl
                        .call_raw(
                            "model.save_key",
                            json!({ "slug": slug, "api_key": api_key }),
                            20_000,
                        )
                        .await
                    {
                        Ok(_) => {
                            let _ = tx.send(GatewayUiUpdate::SettingsNotice(format!(
                                "Saved key for {slug}."
                            )));
                            if let Ok(models) = cl
                                .call::<_, ModelOptionsResult>("model.options", &json!({}))
                                .await
                            {
                                let _ = tx.send(GatewayUiUpdate::Models(models));
                            }
                        }
                        Err(e) => {
                            // Never log api_key.
                            log_line("WARN", &format!("model.save_key failed for {slug}: {e}"));
                            let _ = tx.send(GatewayUiUpdate::SettingsNotice(format!(
                                "Failed saving key for {slug}: {e}"
                            )));
                        }
                    }
                });
            }
            AppCommand::DisconnectProvider { slug } => {
                let cl = client.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    match cl
                        .call_raw("model.disconnect", json!({ "slug": slug }), 20_000)
                        .await
                    {
                        Ok(_) => {
                            let _ = tx.send(GatewayUiUpdate::SettingsNotice(format!(
                                "Disconnected {slug}."
                            )));
                            if let Ok(models) = cl
                                .call::<_, ModelOptionsResult>("model.options", &json!({}))
                                .await
                            {
                                let _ = tx.send(GatewayUiUpdate::Models(models));
                            }
                        }
                        Err(e) => {
                            log_line("WARN", &format!("model.disconnect failed for {slug}: {e}"));
                            let _ = tx.send(GatewayUiUpdate::SettingsNotice(format!(
                                "Failed disconnecting {slug}: {e}"
                            )));
                        }
                    }
                });
            }
            AppCommand::FetchSkills { profile } => {
                let cl = client.clone();
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    fetch_skills(&cl, &http, &ep_slot, &profile, &tx).await;
                });
            }
            AppCommand::FetchMcpServers { profile } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let Some(ep) = ep_slot.lock().await.clone() else {
                        let _ = tx.send(GatewayUiUpdate::McpNotice(
                            "Error: MCP management requires a local gateway connection.".to_string(),
                        ));
                        return;
                    };
                    match http.get_json(&ep, Some(&profile), "/api/mcp/servers").await {
                        Ok(val) => {
                            let _ = tx.send(GatewayUiUpdate::McpServersData(val));
                        }
                        Err(e) => {
                            let _ = tx.send(GatewayUiUpdate::McpNotice(format!(
                                "Error loading MCP servers: {e}"
                            )));
                        }
                    }
                });
            }
            AppCommand::ToggleMcpServer {
                profile,
                name,
                enabled,
            } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let Some(ep) = ep_slot.lock().await.clone() else {
                        return;
                    };
                    let enc = hermes_gateway::encode_uri_component(&name);
                    match http
                        .put_json(
                            &ep,
                            Some(&profile),
                            &format!("/api/mcp/servers/{enc}/enabled"),
                            json!({ "enabled": enabled }),
                        )
                        .await
                    {
                        Ok(_) => {
                            let _ = tx.send(GatewayUiUpdate::McpNotice(format!(
                                "{name} {}",
                                if enabled { "enabled" } else { "disabled" }
                            )));
                        }
                        Err(e) => {
                            let _ = tx.send(GatewayUiUpdate::McpNotice(format!(
                                "Error toggling {name}: {e}"
                            )));
                        }
                    }
                    if let Ok(val) = http.get_json(&ep, Some(&profile), "/api/mcp/servers").await {
                        let _ = tx.send(GatewayUiUpdate::McpServersData(val));
                    }
                });
            }
            AppCommand::TestMcpServer {
                profile,
                name,
                refresh,
            } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let Some(ep) = ep_slot.lock().await.clone() else {
                        return;
                    };
                    let enc = hermes_gateway::encode_uri_component(&name);
                    let suffix = if refresh { "?refresh=true" } else { "" };
                    let res = http
                        .request_json(
                            &ep,
                            Some(&profile),
                            reqwest::Method::POST,
                            &format!("/api/mcp/servers/{enc}/test{suffix}"),
                            None,
                        )
                        .await
                        .unwrap_or_else(|e| json!({ "ok": false, "error": e.to_string() }));
                    let _ = tx.send(GatewayUiUpdate::McpTestResult { name, result: res });
                });
            }
            AppCommand::AddMcpServer {
                profile,
                name,
                command_or_url,
                args,
            } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let Some(ep) = ep_slot.lock().await.clone() else {
                        let _ = tx.send(GatewayUiUpdate::McpNotice(
                            "Error: MCP management requires a local gateway connection.".to_string(),
                        ));
                        return;
                    };
                    let body = if command_or_url.starts_with("http://")
                        || command_or_url.starts_with("https://")
                    {
                        json!({ "name": name, "url": command_or_url })
                    } else {
                        let arg_list: Vec<&str> = args.split_whitespace().collect();
                        json!({ "name": name, "command": command_or_url, "args": arg_list })
                    };
                    match http
                        .post_json(&ep, Some(&profile), "/api/mcp/servers", body)
                        .await
                    {
                        Ok(_) => {
                            let _ = tx.send(GatewayUiUpdate::McpNotice(format!("Added {name}.")));
                        }
                        Err(e) => {
                            let _ = tx.send(GatewayUiUpdate::McpNotice(format!(
                                "Error adding {name}: {e}"
                            )));
                        }
                    }
                    if let Ok(val) = http.get_json(&ep, Some(&profile), "/api/mcp/servers").await {
                        let _ = tx.send(GatewayUiUpdate::McpServersData(val));
                    }
                });
            }
            AppCommand::DeleteMcpServer { profile, name } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let Some(ep) = ep_slot.lock().await.clone() else {
                        return;
                    };
                    let enc = hermes_gateway::encode_uri_component(&name);
                    match http
                        .delete_json(&ep, Some(&profile), &format!("/api/mcp/servers/{enc}"))
                        .await
                    {
                        Ok(_) => {
                            let _ = tx.send(GatewayUiUpdate::McpNotice(format!("Deleted {name}.")));
                        }
                        Err(e) => {
                            let _ = tx.send(GatewayUiUpdate::McpNotice(format!(
                                "Error deleting {name}: {e}"
                            )));
                        }
                    }
                    if let Ok(val) = http.get_json(&ep, Some(&profile), "/api/mcp/servers").await {
                        let _ = tx.send(GatewayUiUpdate::McpServersData(val));
                    }
                });
            }
            AppCommand::FetchToolsets { profile } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let Some(ep) = ep_slot.lock().await.clone() else {
                        let _ = tx.send(GatewayUiUpdate::ToolsetsNotice(
                            "Error: toolsets require a local gateway connection.".to_string(),
                        ));
                        return;
                    };
                    match http
                        .get_json(&ep, Some(&profile), "/api/tools/toolsets")
                        .await
                    {
                        Ok(val) => {
                            let _ = tx.send(GatewayUiUpdate::ToolsetsData(val));
                        }
                        Err(e) => {
                            let _ = tx.send(GatewayUiUpdate::ToolsetsNotice(format!(
                                "Error loading toolsets: {e}"
                            )));
                        }
                    }
                });
            }
            AppCommand::ToggleToolset {
                profile,
                name,
                enabled,
            } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let Some(ep) = ep_slot.lock().await.clone() else {
                        return;
                    };
                    let enc = hermes_gateway::encode_uri_component(&name);
                    match http
                        .put_json(
                            &ep,
                            Some(&profile),
                            &format!("/api/tools/toolsets/{enc}"),
                            json!({ "enabled": enabled }),
                        )
                        .await
                    {
                        Ok(_) => {
                            let _ = tx.send(GatewayUiUpdate::ToolsetsNotice(format!(
                                "{name} {}",
                                if enabled { "enabled" } else { "disabled" }
                            )));
                        }
                        Err(e) => {
                            let _ = tx.send(GatewayUiUpdate::ToolsetsNotice(format!(
                                "Error toggling {name}: {e}"
                            )));
                        }
                    }
                    if let Ok(val) = http
                        .get_json(&ep, Some(&profile), "/api/tools/toolsets")
                        .await
                    {
                        let _ = tx.send(GatewayUiUpdate::ToolsetsData(val));
                    }
                });
            }
            AppCommand::FetchLocalModels { profile } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    fetch_local_models_snapshot(&http, &ep_slot, &profile, &tx, None).await;
                });
            }
            AppCommand::LocalServerAction { profile, action } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let Some(ep) = ep_slot.lock().await.clone() else {
                        let _ = tx.send(GatewayUiUpdate::LocalModelsNotice(
                            "Local Models requires a local gateway connection.".to_string(),
                        ));
                        return;
                    };
                    let notice = match http
                        .post_json(
                            &ep,
                            Some(&profile),
                            "/api/local-models/server",
                            json!({ "action": action }),
                        )
                        .await
                    {
                        Ok(_) => format!(
                            "llama.cpp server {}.",
                            if action == "stop" { "stopped" } else { "started" }
                        ),
                        Err(e) => format!("Failed to {action} llama.cpp server: {e}"),
                    };
                    fetch_local_models_snapshot(&http, &ep_slot, &profile, &tx, Some(notice)).await;
                });
            }
            AppCommand::InstallLocalRuntime { profile, backend } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let Some(ep) = ep_slot.lock().await.clone() else {
                        return;
                    };
                    let notice = match http
                        .post_json(
                            &ep,
                            Some(&profile),
                            "/api/local-models/runtime/install",
                            json!({ "backend": backend }),
                        )
                        .await
                    {
                        Ok(_) => "Runtime install started.".to_string(),
                        Err(e) => format!("Runtime install failed: {e}"),
                    };
                    fetch_local_models_snapshot(&http, &ep_slot, &profile, &tx, Some(notice)).await;
                });
            }
            AppCommand::QuickstartLocalModels { profile, model_id } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let Some(ep) = ep_slot.lock().await.clone() else {
                        return;
                    };
                    let notice = match http
                        .post_json(
                            &ep,
                            Some(&profile),
                            "/api/local-models/quickstart",
                            json!({ "model_id": model_id }),
                        )
                        .await
                    {
                        Ok(_) => "Quickstart job started.".to_string(),
                        Err(e) => format!("Quickstart failed: {e}"),
                    };
                    fetch_local_models_snapshot(&http, &ep_slot, &profile, &tx, Some(notice)).await;
                });
            }
            AppCommand::DownloadLocalModel { profile, model_id } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let Some(ep) = ep_slot.lock().await.clone() else {
                        return;
                    };
                    let notice = match http
                        .post_json(
                            &ep,
                            Some(&profile),
                            "/api/local-models/download",
                            json!({ "model_id": model_id }),
                        )
                        .await
                    {
                        Ok(_) => format!("Download started for {model_id}."),
                        Err(e) => format!("Download failed for {model_id}: {e}"),
                    };
                    fetch_local_models_snapshot(&http, &ep_slot, &profile, &tx, Some(notice)).await;
                });
            }
            AppCommand::ControlLocalDownload {
                profile,
                job_id,
                action,
            } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let Some(ep) = ep_slot.lock().await.clone() else {
                        return;
                    };
                    let verb = if action == "resume" { "resume" } else { "pause" };
                    let _ = http
                        .post_json(
                            &ep,
                            Some(&profile),
                            &format!("/api/local-models/download/{verb}"),
                            json!({ "job_id": job_id }),
                        )
                        .await;
                    if let Ok(jobs) = http
                        .get_json(&ep, Some(&profile), "/api/local-models/jobs")
                        .await
                    {
                        let _ = tx.send(GatewayUiUpdate::LocalModelsJobs(jobs));
                    }
                });
            }
            AppCommand::ActivateLocalModel { profile, model_id } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let Some(ep) = ep_slot.lock().await.clone() else {
                        return;
                    };
                    let notice = match http
                        .post_json(
                            &ep,
                            Some(&profile),
                            "/api/local-models/activate",
                            json!({ "model_id": model_id }),
                        )
                        .await
                    {
                        Ok(_) => format!("Activating {model_id}…"),
                        Err(e) => format!("Failed to activate {model_id}: {e}"),
                    };
                    fetch_local_models_snapshot(&http, &ep_slot, &profile, &tx, Some(notice)).await;
                });
            }
            AppCommand::EjectLocalModel { profile, model_id } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let Some(ep) = ep_slot.lock().await.clone() else {
                        return;
                    };
                    let notice = match http
                        .post_json(
                            &ep,
                            Some(&profile),
                            "/api/local-models/eject",
                            json!({ "model_id": model_id }),
                        )
                        .await
                    {
                        Ok(_) => format!("Ejected {model_id}."),
                        Err(e) => format!("Failed to eject {model_id}: {e}"),
                    };
                    fetch_local_models_snapshot(&http, &ep_slot, &profile, &tx, Some(notice)).await;
                });
            }
            AppCommand::DeleteLocalModel { profile, model_id } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let Some(ep) = ep_slot.lock().await.clone() else {
                        return;
                    };
                    let enc = hermes_gateway::encode_uri_component(&model_id);
                    let notice = match http
                        .delete_json(
                            &ep,
                            Some(&profile),
                            &format!("/api/local-models/models/{enc}"),
                        )
                        .await
                    {
                        Ok(_) => format!("Deleted {model_id}."),
                        Err(e) => format!("Failed to delete {model_id}: {e}"),
                    };
                    fetch_local_models_snapshot(&http, &ep_slot, &profile, &tx, Some(notice)).await;
                });
            }
            AppCommand::SearchHfModels { profile, query } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let Some(ep) = ep_slot.lock().await.clone() else {
                        return;
                    };
                    let q = hermes_gateway::encode_uri_component(&query);
                    match http
                        .get_json(
                            &ep,
                            Some(&profile),
                            &format!("/api/local-models/search?q={q}&limit=20"),
                        )
                        .await
                    {
                        Ok(val) => {
                            let hits = val
                                .get("hits")
                                .and_then(Value::as_array)
                                .cloned()
                                .unwrap_or_default();
                            let _ = tx.send(GatewayUiUpdate::HfSearchResults { query, hits });
                        }
                        Err(e) => {
                            let _ = tx.send(GatewayUiUpdate::LocalModelsNotice(format!(
                                "HF search failed: {e}"
                            )));
                        }
                    }
                });
            }
            AppCommand::ListHfRepoFiles { profile, repo } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let Some(ep) = ep_slot.lock().await.clone() else {
                        return;
                    };
                    let r = hermes_gateway::encode_uri_component(&repo);
                    match http
                        .get_json(
                            &ep,
                            Some(&profile),
                            &format!("/api/local-models/search/files?repo={r}"),
                        )
                        .await
                    {
                        Ok(val) => {
                            let files = val
                                .get("files")
                                .and_then(Value::as_array)
                                .cloned()
                                .unwrap_or_default();
                            let _ = tx.send(GatewayUiUpdate::HfRepoFiles { repo, files });
                        }
                        Err(e) => {
                            let _ = tx.send(GatewayUiUpdate::LocalModelsNotice(format!(
                                "Failed listing files for {repo}: {e}"
                            )));
                        }
                    }
                });
            }
            AppCommand::DownloadBrowsedModel {
                profile,
                repo,
                paths,
            } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let Some(ep) = ep_slot.lock().await.clone() else {
                        return;
                    };
                    let notice = match http
                        .post_json(
                            &ep,
                            Some(&profile),
                            "/api/local-models/download-browsed",
                            json!({ "repo": repo, "paths": paths }),
                        )
                        .await
                    {
                        Ok(_) => format!("Download started from {repo}."),
                        Err(e) => format!("Download failed: {e}"),
                    };
                    fetch_local_models_snapshot(&http, &ep_slot, &profile, &tx, Some(notice)).await;
                });
            }
            AppCommand::SideloadLocalModel { profile, path } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let Some(ep) = ep_slot.lock().await.clone() else {
                        return;
                    };
                    let notice = match http
                        .post_json(
                            &ep,
                            Some(&profile),
                            "/api/local-models/sideload",
                            json!({ "path": path }),
                        )
                        .await
                    {
                        Ok(_) => "Model sideloaded.".to_string(),
                        Err(e) => format!("Sideload failed: {e}"),
                    };
                    fetch_local_models_snapshot(&http, &ep_slot, &profile, &tx, Some(notice)).await;
                });
            }
            AppCommand::PollLocalModelsJobs { profile } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let Some(ep) = ep_slot.lock().await.clone() else {
                        return;
                    };
                    if let Ok(jobs) = http
                        .get_json(&ep, Some(&profile), "/api/local-models/jobs")
                        .await
                    {
                        let _ = tx.send(GatewayUiUpdate::LocalModelsJobs(jobs));
                    }
                });
            }
            AppCommand::ReloadSkills { profile } => {
                let cl = client.clone();
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    match cl
                        .call_raw(
                            "skills.reload",
                            json!({ "profile": profile }),
                            20_000,
                        )
                        .await
                    {
                        Ok(v) => {
                            let note = v
                                .get("output")
                                .and_then(Value::as_str)
                                .map(|s| s.lines().last().unwrap_or(s).to_string())
                                .unwrap_or_else(|| "Skills reloaded.".to_string());
                            let _ = tx.send(GatewayUiUpdate::SkillsNotice(note));
                        }
                        Err(e) => {
                            let _ = tx.send(GatewayUiUpdate::SkillsNotice(format!(
                                "Error reloading skills: {e}"
                            )));
                        }
                    }
                    fetch_skills(&cl, &http, &ep_slot, &profile, &tx).await;
                });
            }
            AppCommand::ToggleSkill {
                profile,
                name,
                path,
                enabled,
            } => {
                let cl = client.clone();
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let Some(ep) = ep_slot.lock().await.clone() else {
                        let _ = tx.send(GatewayUiUpdate::SkillsNotice(
                            "Error: toggling skills requires a local gateway connection."
                                .to_string(),
                        ));
                        return;
                    };
                    let mut body = serde_json::Map::new();
                    body.insert("name".to_string(), Value::String(name.clone()));
                    body.insert("enabled".to_string(), Value::Bool(enabled));
                    body.insert("profile".to_string(), Value::String(profile.clone()));
                    if let Some(p) = path {
                        body.insert("path".to_string(), Value::String(p));
                    }
                    match http
                        .put_json(
                            &ep,
                            Some(&profile),
                            "/api/skills/toggle",
                            Value::Object(body),
                        )
                        .await
                    {
                        Ok(_) => {
                            let verb = if enabled { "Enabled" } else { "Disabled" };
                            let _ = tx.send(GatewayUiUpdate::SkillsNotice(format!(
                                "{verb} skill {name}."
                            )));
                        }
                        Err(e) => {
                            let _ = tx.send(GatewayUiUpdate::SkillsNotice(format!(
                                "Error updating skill {name}: {e}"
                            )));
                        }
                    }
                    fetch_skills(&cl, &http, &ep_slot, &profile, &tx).await;
                });
            }
            AppCommand::FetchMessaging { profile } => {
                let cl = client.clone();
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    if let Some(ep) = ep_slot.lock().await.clone() {
                        match http.get_json(&ep, Some(&profile), "/api/messaging/platforms").await {
                            Ok(v) => {
                                let _ = tx.send(GatewayUiUpdate::MessagingData(v));
                            }
                            Err(e) => {
                                log_line("WARN", &format!("GET /api/messaging/platforms failed: {e}"));
                                let _ = tx.send(GatewayUiUpdate::MessagingData(json!({
                                    "error": format!("Could not load messaging channels: {e}")
                                })));
                            }
                        }
                        if let Ok(pairing) = http.get_json(&ep, Some(&profile), "/api/pairing").await {
                            let _ = tx.send(GatewayUiUpdate::PairingData(pairing));
                        }
                    } else {
                        let _ = tx.send(GatewayUiUpdate::MessagingData(json!({
                            "error": "Messaging management requires a local gateway connection."
                        })));
                    }
                    let connectors = cl.call_raw("connectors.list", json!({}), 10_000).await.ok();
                    let vault = cl.call_raw("vault.list", json!({}), 10_000).await.ok();
                    let _ = tx.send(GatewayUiUpdate::ConnectorsAndVault { connectors, vault });
                });
            }
            AppCommand::ToggleMessagingPlatform {
                profile,
                platform_id,
                enabled,
            } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let Some(ep) = ep_slot.lock().await.clone() else {
                        let _ = tx.send(GatewayUiUpdate::MessagingNotice(
                            "Error: toggling channels requires a local gateway connection."
                                .to_string(),
                        ));
                        return;
                    };
                    let path = format!("/api/messaging/platforms/{platform_id}");
                    match http
                        .put_json(
                            &ep,
                            Some(&profile),
                            &path,
                            json!({ "enabled": enabled, "profile": profile }),
                        )
                        .await
                    {
                        Ok(res) => {
                            let verb = if enabled { "Enabled" } else { "Disabled" };
                            let restart = res
                                .get("restart_required")
                                .and_then(Value::as_bool)
                                .unwrap_or(false);
                            let note = if restart {
                                format!("{verb} {platform_id} (restart gateway to apply).")
                            } else {
                                format!("{verb} {platform_id}.")
                            };
                            let _ = tx.send(GatewayUiUpdate::MessagingNotice(note));
                        }
                        Err(e) => {
                            let _ = tx.send(GatewayUiUpdate::MessagingNotice(format!(
                                "Error updating {platform_id}: {e}"
                            )));
                        }
                    }
                    if let Ok(v) = http
                        .get_json(&ep, Some(&profile), "/api/messaging/platforms")
                        .await
                    {
                        let _ = tx.send(GatewayUiUpdate::MessagingData(v));
                    }
                });
            }
            AppCommand::TestMessagingPlatform {
                profile,
                platform_id,
            } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let Some(ep) = ep_slot.lock().await.clone() else {
                        let _ = tx.send(GatewayUiUpdate::MessagingNotice(
                            "Error: testing channels requires a local gateway connection."
                                .to_string(),
                        ));
                        return;
                    };
                    let path = format!("/api/messaging/platforms/{platform_id}/test");
                    match http.post_json(&ep, Some(&profile), &path, json!({})).await {
                        Ok(res) => {
                            let ok = res.get("ok").and_then(Value::as_bool).unwrap_or(true);
                            let detail = res
                                .get("message")
                                .or_else(|| res.get("error"))
                                .and_then(Value::as_str)
                                .unwrap_or(if ok { "Check passed." } else { "Check failed." });
                            let prefix = if ok {
                                format!("{platform_id}: ")
                            } else {
                                format!("Error testing {platform_id}: ")
                            };
                            let _ = tx.send(GatewayUiUpdate::MessagingNotice(format!(
                                "{prefix}{detail}"
                            )));
                        }
                        Err(e) => {
                            let _ = tx.send(GatewayUiUpdate::MessagingNotice(format!(
                                "Error testing {platform_id}: {e}"
                            )));
                        }
                    }
                });
            }
            AppCommand::ApprovePairing {
                profile,
                platform,
                request_id,
            } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let Some(ep) = ep_slot.lock().await.clone() else {
                        return;
                    };
                    match http
                        .post_json(
                            &ep,
                            Some(&profile),
                            "/api/pairing/approve",
                            json!({
                                "platform": platform,
                                "request_id": request_id,
                                "profile": profile
                            }),
                        )
                        .await
                    {
                        Ok(_) => {
                            let _ = tx.send(GatewayUiUpdate::MessagingNotice(format!(
                                "Approved {platform} pairing request."
                            )));
                        }
                        Err(e) => {
                            let _ = tx.send(GatewayUiUpdate::MessagingNotice(format!(
                                "Error approving pairing: {e}"
                            )));
                        }
                    }
                    if let Ok(pairing) = http.get_json(&ep, Some(&profile), "/api/pairing").await {
                        let _ = tx.send(GatewayUiUpdate::PairingData(pairing));
                    }
                });
            }
            AppCommand::RevokePairing {
                profile,
                platform,
                user_id,
            } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let Some(ep) = ep_slot.lock().await.clone() else {
                        return;
                    };
                    match http
                        .post_json(
                            &ep,
                            Some(&profile),
                            "/api/pairing/revoke",
                            json!({
                                "platform": platform,
                                "user_id": user_id,
                                "profile": profile
                            }),
                        )
                        .await
                    {
                        Ok(_) => {
                            let _ = tx.send(GatewayUiUpdate::MessagingNotice(format!(
                                "Revoked {platform} user {user_id}."
                            )));
                        }
                        Err(e) => {
                            let _ = tx.send(GatewayUiUpdate::MessagingNotice(format!(
                                "Error revoking user: {e}"
                            )));
                        }
                    }
                    if let Ok(pairing) = http.get_json(&ep, Some(&profile), "/api/pairing").await {
                        let _ = tx.send(GatewayUiUpdate::PairingData(pairing));
                    }
                });
            }
            AppCommand::FetchAccountStatus => {
                let cl = client.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let free_tier = cl.call_raw("free_tier.status", json!({}), 10_000).await.ok();
                    let billing = cl.call_raw("billing.state", json!({}), 10_000).await.ok();
                    let _ = tx.send(GatewayUiUpdate::AccountData { free_tier, billing });
                    if let Ok(val) = cl.call_raw("prompt.history.list", json!({}), 10_000).await
                        && let Some(entries) = val.get("entries").and_then(Value::as_array)
                    {
                        let list = entries
                            .iter()
                            .filter_map(Value::as_str)
                            .map(ToString::to_string)
                            .collect();
                        let _ = tx.send(GatewayUiUpdate::PromptHistory(list));
                    }
                });
            }
            AppCommand::OpenCanonicalBotChat { profile } => {
                let cl = client.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    open_canonical_bot_chat(&cl, &tx, &profile).await;
                });
            }
            AppCommand::DescribeProfile { name } => {
                let cl = client.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    match cl
                        .call::<_, ProfilesDescribeResult>(
                            "profiles.describe",
                            &json!({ "name": name }),
                        )
                        .await
                    {
                        Ok(detail) => {
                            let _ = tx.send(GatewayUiUpdate::ProfileDescribed(detail));
                        }
                        Err(e) => {
                            log_line("WARN", &format!("profiles.describe failed for {name}: {e}"));
                            let _ = tx.send(GatewayUiUpdate::BotStatusNotice(format!(
                                "Could not load {name}: {e}"
                            )));
                        }
                    }
                });
            }
            AppCommand::CreateProfile {
                name,
                description,
                soul,
                model,
                provider,
            } => {
                let cl = client.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let params = ProfilesCreateParams {
                        name: name.clone(),
                        description: (!description.is_empty()).then_some(description),
                        soul: (!soul.is_empty()).then_some(soul),
                        model,
                        provider,
                        share_auth: Some(true),
                        mirror_credentials: Some(true),
                    };
                    match cl.call_raw("profiles.create", serde_json::to_value(params).unwrap(), 30_000).await {
                        Ok(_) => {
                            if let Ok(profs) = cl
                                .call::<_, ProfilesListResult>("profiles.list", &json!({}))
                                .await
                            {
                                let _ = tx.send(GatewayUiUpdate::Profiles(profs.profiles));
                            }
                            let _ = tx.send(GatewayUiUpdate::BotStatusNotice(format!(
                                "Created bot '{name}'."
                            )));
                            if let Ok(detail) = cl
                                .call::<_, ProfilesDescribeResult>(
                                    "profiles.describe",
                                    &json!({ "name": name }),
                                )
                                .await
                            {
                                let _ = tx.send(GatewayUiUpdate::ProfileDescribed(detail));
                            }
                        }
                        Err(e) => {
                            log_line("WARN", &format!("profiles.create failed for {name}: {e}"));
                            let _ = tx.send(GatewayUiUpdate::BotStatusNotice(format!(
                                "Create failed: {e}"
                            )));
                        }
                    }
                });
            }
            AppCommand::ConfigureProfile {
                name,
                title,
                color,
                description,
                soul,
                model,
                provider,
                expected_revision,
            } => {
                let cl = client.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let mut bots_meta = serde_json::Map::new();
                    if let Some(t) = title {
                        bots_meta.insert("title".to_string(), Value::String(t));
                    }
                    if let Some(c) = color {
                        bots_meta.insert("color".to_string(), Value::String(c));
                    }
                    let ui_meta = (!bots_meta.is_empty())
                        .then(|| json!({ "hermes-bots": Value::Object(bots_meta) }));
                    let ui_meta_expected_revisions = ui_meta
                        .as_ref()
                        .and(expected_revision)
                        .map(|rev| json!({ "hermes-bots": rev }));
                    let params = ProfilesConfigureParams {
                        name: Some(name.clone()),
                        ui_meta,
                        ui_meta_expected_revisions,
                        soul,
                        description,
                        model,
                        provider,
                    };
                    match cl
                        .call_raw(
                            "profiles.configure",
                            serde_json::to_value(params).unwrap(),
                            30_000,
                        )
                        .await
                    {
                        Ok(_) => {
                            if let Ok(profs) = cl
                                .call::<_, ProfilesListResult>("profiles.list", &json!({}))
                                .await
                            {
                                let _ = tx.send(GatewayUiUpdate::Profiles(profs.profiles));
                            }
                            let _ = tx.send(GatewayUiUpdate::BotStatusNotice(format!(
                                "Saved '{name}'."
                            )));
                        }
                        Err(e) => {
                            log_line("WARN", &format!("profiles.configure failed for {name}: {e}"));
                            let _ = tx.send(GatewayUiUpdate::BotStatusNotice(format!(
                                "Save failed: {e}"
                            )));
                        }
                    }
                });
            }
            AppCommand::DeleteProfile { name } => {
                let cl = client.clone();
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let Some(ep) = ep_slot.lock().await.clone() else {
                        let _ = tx.send(GatewayUiUpdate::BotStatusNotice(
                            "Delete requires a local gateway connection.".to_string(),
                        ));
                        return;
                    };
                    match http
                        .delete_json(&ep, Some("default"), &format!("/api/profiles/{name}"))
                        .await
                    {
                        Ok(_) => {
                            if let Ok(profs) = cl
                                .call::<_, ProfilesListResult>("profiles.list", &json!({}))
                                .await
                            {
                                let _ = tx.send(GatewayUiUpdate::Profiles(profs.profiles));
                            }
                            let _ = tx.send(GatewayUiUpdate::BotStatusNotice(format!(
                                "Deleted bot '{name}'."
                            )));
                        }
                        Err(e) => {
                            log_line("WARN", &format!("DELETE /api/profiles/{name} failed: {e}"));
                            let _ = tx.send(GatewayUiUpdate::BotStatusNotice(format!(
                                "Delete failed: {e}"
                            )));
                        }
                    }
                });
            }
            AppCommand::SetProfileAvatar { name, path } => {
                let cl = client.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    if let Some(file_path) = path {
                        let read_path = std::path::PathBuf::from(&file_path);
                        let ext = read_path
                            .extension()
                            .and_then(|s| s.to_str())
                            .unwrap_or("")
                            .to_ascii_lowercase();
                        let mime = match ext.as_str() {
                            "png" => "image/png",
                            "jpg" | "jpeg" => "image/jpeg",
                            "webp" => "image/webp",
                            _ => {
                                let _ = tx.send(GatewayUiUpdate::BotStatusNotice(
                                    "Avatar must be PNG, JPEG, or WebP.".to_string(),
                                ));
                                return;
                            }
                        };
                        let bytes = match tokio::task::spawn_blocking(move || {
                            let meta = std::fs::metadata(&read_path)?;
                            if meta.len() > 2_000_000 {
                                return Err(std::io::Error::new(
                                    std::io::ErrorKind::InvalidData,
                                    "Avatar exceeds 2 MB limit.",
                                ));
                            }
                            std::fs::read(&read_path)
                        })
                        .await
                        {
                            Ok(Ok(b)) => b,
                            Ok(Err(e)) => {
                                let _ = tx.send(GatewayUiUpdate::BotStatusNotice(format!(
                                    "Could not read avatar: {e}"
                                )));
                                return;
                            }
                            Err(e) => {
                                log_line("WARN", &format!("avatar read task failed: {e}"));
                                return;
                            }
                        };
                        let data_url = format!("data:{mime};base64,{}", encode_base64(&bytes));
                        match cl
                            .call_raw(
                                "profiles.set_asset",
                                json!({ "name": name, "asset": "avatar", "data": data_url }),
                                20_000,
                            )
                            .await
                        {
                            Ok(_) => {
                                let _ = tx.send(GatewayUiUpdate::ProfileAvatarBytes {
                                    name: name.clone(),
                                    mime: mime.to_string(),
                                    bytes,
                                });
                                if let Ok(profs) = cl
                                    .call::<_, ProfilesListResult>("profiles.list", &json!({}))
                                    .await
                                {
                                    let _ = tx.send(GatewayUiUpdate::Profiles(profs.profiles));
                                }
                                let _ = tx.send(GatewayUiUpdate::BotStatusNotice(format!(
                                    "Updated avatar for '{name}'."
                                )));
                            }
                            Err(e) => {
                                log_line("WARN", &format!("profiles.set_asset failed: {e}"));
                                let _ = tx.send(GatewayUiUpdate::BotStatusNotice(format!(
                                    "Avatar update failed: {e}"
                                )));
                            }
                        }
                    } else {
                        match cl
                            .call_raw(
                                "profiles.set_asset",
                                json!({ "name": name, "asset": "avatar", "clear": true }),
                                15_000,
                            )
                            .await
                        {
                            Ok(_) => {
                                if let Ok(profs) = cl
                                    .call::<_, ProfilesListResult>("profiles.list", &json!({}))
                                    .await
                                {
                                    let _ = tx.send(GatewayUiUpdate::Profiles(profs.profiles));
                                }
                                let _ = tx.send(GatewayUiUpdate::BotStatusNotice(format!(
                                    "Removed avatar for '{name}'."
                                )));
                            }
                            Err(e) => {
                                log_line("WARN", &format!("profiles.set_asset clear failed: {e}"));
                                let _ = tx.send(GatewayUiUpdate::BotStatusNotice(format!(
                                    "Could not remove avatar: {e}"
                                )));
                            }
                        }
                    }
                });
            }
            AppCommand::FetchGroups => {
                let cl = client.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    fetch_groups(&cl, &tx).await;
                });
            }
            AppCommand::CreateGroup { name, members } => {
                let cl = client.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let room_id = format!("room-{}", uuid_like_id());
                    let member_rows: Vec<Value> = members
                        .into_iter()
                        .map(|p| json!({ "member_id": p, "profile": p }))
                        .collect();
                    match cl
                        .call_raw(
                            "groups.create",
                            json!({
                                "room_id": room_id,
                                "name": name,
                                "members": member_rows,
                            }),
                            20_000,
                        )
                        .await
                    {
                        Ok(_) => {
                            fetch_groups(&cl, &tx).await;
                            open_group(&cl, &tx, &room_id).await;
                        }
                        Err(e) => {
                            log_line("WARN", &format!("groups.create failed: {e}"));
                            let _ = tx.send(GatewayUiUpdate::GroupStatusNotice(format!(
                                "Could not create room: {e}"
                            )));
                        }
                    }
                });
            }
            AppCommand::OpenGroup { room_id } => {
                let cl = client.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    open_group(&cl, &tx, &room_id).await;
                });
            }
            AppCommand::SendGroupMessage { room_id, text } => {
                let cl = client.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let event_id = uuid_like_id();
                    match cl
                        .call_raw(
                            "groups.send",
                            json!({
                                "room_id": room_id,
                                "event_id": event_id,
                                "payload": { "text": text },
                            }),
                            30_000,
                        )
                        .await
                    {
                        Ok(_) => open_group(&cl, &tx, &room_id).await,
                        Err(GatewayWsError::Rpc(err)) => {
                            let not_admitted = err
                                .data
                                .as_ref()
                                .and_then(|d| d.get("admitted"))
                                .and_then(Value::as_bool)
                                == Some(false);
                            log_line("WARN", &format!("groups.send failed: {err}"));
                            if not_admitted {
                                // Only restore words on gateway's `admitted: false` proof (canonical-groups.md).
                                let _ = tx.send(GatewayUiUpdate::GroupSendRestored {
                                    room_id,
                                    text,
                                    error: err.message,
                                });
                            } else {
                                let _ = tx.send(GatewayUiUpdate::GroupStatusNotice(format!(
                                    "Group send error (delivery uncertain): {}",
                                    err.message
                                )));
                            }
                        }
                        Err(e) => {
                            log_line("WARN", &format!("groups.send failed: {e}"));
                            let _ = tx.send(GatewayUiUpdate::GroupStatusNotice(format!(
                                "Group send error: {e}"
                            )));
                        }
                    }
                });
            }
            AppCommand::StopGroup { room_id } => {
                let cl = client.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    if let Err(e) = cl
                        .call_raw("groups.stop", json!({ "room_id": room_id }), 15_000)
                        .await
                    {
                        log_line("WARN", &format!("groups.stop failed: {e}"));
                    }
                    open_group(&cl, &tx, &room_id).await;
                });
            }
            AppCommand::DisbandGroup { room_id } => {
                let cl = client.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    if let Err(e) = cl
                        .call_raw("groups.disband", json!({ "room_id": room_id }), 15_000)
                        .await
                    {
                        log_line("WARN", &format!("groups.disband failed: {e}"));
                    }
                    fetch_groups(&cl, &tx).await;
                });
            }
            AppCommand::FetchKanban { board } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    fetch_kanban(&http, &ep_slot, &tx, &board).await;
                });
            }
            AppCommand::CreateKanbanTask {
                board,
                title,
                assignee,
                status,
            } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    if let Some(ep) = ep_slot.lock().await.clone() {
                        let path = kanban_path("/api/plugins/kanban/tasks", &board);
                        let mut body = serde_json::Map::new();
                        body.insert("title".to_string(), Value::String(title));
                        body.insert("status".to_string(), Value::String(status));
                        if let Some(a) = assignee {
                            body.insert("assignee".to_string(), Value::String(a));
                        }
                        if let Err(e) = http
                            .post_json(&ep, Some("default"), &path, Value::Object(body))
                            .await
                        {
                            log_line("WARN", &format!("kanban create failed: {e}"));
                        }
                    }
                    fetch_kanban(&http, &ep_slot, &tx, &board).await;
                });
            }
            AppCommand::MoveKanbanTask {
                board,
                task_id,
                status,
            } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    if let Some(ep) = ep_slot.lock().await.clone() {
                        let path = kanban_path(&format!("/api/plugins/kanban/tasks/{task_id}"), &board);
                        if let Err(e) = http
                            .patch_json(&ep, Some("default"), &path, json!({ "status": status }))
                            .await
                        {
                            log_line("WARN", &format!("kanban move failed: {e}"));
                        }
                    }
                    fetch_kanban(&http, &ep_slot, &tx, &board).await;
                });
            }
            AppCommand::DeleteKanbanTask { board, task_id } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    if let Some(ep) = ep_slot.lock().await.clone() {
                        let path = kanban_path(&format!("/api/plugins/kanban/tasks/{task_id}"), &board);
                        if let Err(e) = http.delete_json(&ep, Some("default"), &path).await {
                            log_line("WARN", &format!("kanban delete failed: {e}"));
                        }
                    }
                    fetch_kanban(&http, &ep_slot, &tx, &board).await;
                });
            }
            AppCommand::NotifyDesktop { title, body } => {
                if let Some(tray) = tray_slot.get() {
                    tray.notify(&title, &body);
                }
            }
            AppCommand::PopOutSession {
                profile,
                session_id,
            } => {
                if let Ok(exe) = std::env::current_exe() {
                    let mut cmd = std::process::Command::new(exe);
                    cmd.args([
                        "--popout",
                        "--profile",
                        &profile,
                        "--session",
                        &session_id,
                    ]);
                    if let Err(e) = cmd.spawn() {
                        log_line("WARN", &format!("failed to spawn pop-out window: {e}"));
                    }
                }
            }
            AppCommand::FetchRemoteImage { url } => {
                if let Err(e) = hermes_host::validate_external_url(&url) {
                    log_line("WARN", &format!("blocked remote image URL: {e}"));
                    return;
                }
                let Some(http) = img_http.clone() else {
                    return;
                };
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    const MAX_BYTES: usize = 8 * 1024 * 1024;
                    let Ok(resp) = http.get(&url).send().await else {
                        return;
                    };
                    if !resp.status().is_success() {
                        return;
                    }
                    let header_mime = resp
                        .headers()
                        .get(reqwest::header::CONTENT_TYPE)
                        .and_then(|v| v.to_str().ok())
                        .and_then(|s| s.split(';').next())
                        .map(|s| s.trim().to_ascii_lowercase());
                    if resp.content_length().is_some_and(|len| len > MAX_BYTES as u64) {
                        return;
                    }
                    let Ok(body) = resp.bytes().await else {
                        return;
                    };
                    if body.is_empty() || body.len() > MAX_BYTES {
                        return;
                    }
                    let mime = header_mime
                        .filter(|m| m.starts_with("image/"))
                        .or_else(|| sniff_image_mime(&body).map(ToString::to_string));
                    if let Some(mime) = mime {
                        let _ = tx.send(GatewayUiUpdate::RemoteImageLoaded {
                            url,
                            mime,
                            bytes: body.to_vec(),
                        });
                    }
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
                    if let Err(e) = cl
                        .call_raw(
                            "subagent.interrupt",
                            serde_json::to_value(params).unwrap(),
                            15_000,
                        )
                        .await
                    {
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
                    if let Err(e) = cl
                        .call_raw(
                            "subagent.steer",
                            serde_json::to_value(params).unwrap(),
                            15_000,
                        )
                        .await
                    {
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
            AppCommand::FetchConfigAndRouting { profile } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    fetch_config_and_routing(&http, &ep_slot, &profile, &tx, None).await;
                });
            }
            AppCommand::UpdateConfigPatch { profile, patch } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let Some(ep) = ep_slot.lock().await.clone() else {
                        return;
                    };
                    let notice = match http
                        .put_json(
                            &ep,
                            Some(&profile),
                            "/api/config",
                            json!({ "config": patch, "profile": profile }),
                        )
                        .await
                    {
                        Ok(_) => "Config saved.".to_string(),
                        Err(e) => format!("Failed saving config: {e}"),
                    };
                    fetch_config_and_routing(&http, &ep_slot, &profile, &tx, Some(notice)).await;
                });
            }
            AppCommand::SelectDelegationBackend { profile, backend } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let Some(ep) = ep_slot.lock().await.clone() else {
                        return;
                    };
                    let notice = match http
                        .put_json(
                            &ep,
                            Some(&profile),
                            "/api/delegation/backend",
                            json!({ "backend": backend, "profile": profile }),
                        )
                        .await
                    {
                        Ok(_) => format!("Delegation backend set to '{backend}'."),
                        Err(e) => format!("Failed setting delegation backend: {e}"),
                    };
                    fetch_config_and_routing(&http, &ep_slot, &profile, &tx, Some(notice)).await;
                });
            }
            AppCommand::FetchEnvAndEndpoints { profile } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    fetch_env_and_endpoints(&http, &ep_slot, &profile, &tx, None).await;
                });
            }
            AppCommand::SaveEnvVar {
                profile,
                key,
                value,
            } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let Some(ep) = ep_slot.lock().await.clone() else {
                        return;
                    };
                    let notice = match http
                        .put_json(
                            &ep,
                            Some(&profile),
                            "/api/env",
                            json!({ "key": key, "value": value, "profile": profile }),
                        )
                        .await
                    {
                        Ok(_) => format!("Saved {key}."),
                        Err(e) => format!("Failed saving {key}: {e}"),
                    };
                    fetch_env_and_endpoints(&http, &ep_slot, &profile, &tx, Some(notice)).await;
                });
            }
            AppCommand::DeleteEnvVar { profile, key } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let Some(ep) = ep_slot.lock().await.clone() else {
                        return;
                    };
                    let notice = match http
                        .delete_json_body(
                            &ep,
                            Some(&profile),
                            "/api/env",
                            json!({ "key": key, "profile": profile }),
                        )
                        .await
                    {
                        Ok(_) => format!("Removed {key}."),
                        Err(e) => format!("Failed removing {key}: {e}"),
                    };
                    fetch_env_and_endpoints(&http, &ep_slot, &profile, &tx, Some(notice)).await;
                });
            }
            AppCommand::UpsertCustomEndpoint {
                profile,
                name,
                base_url,
                model,
                api_key,
                make_default,
            } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let Some(ep) = ep_slot.lock().await.clone() else {
                        return;
                    };
                    let mut body = json!({
                        "name": name,
                        "base_url": base_url,
                        "model": model,
                        "make_default": make_default,
                    });
                    if let Some(k) = api_key.filter(|s| !s.trim().is_empty()) {
                        body["api_key"] = Value::String(k);
                    }
                    let notice = match http
                        .post_json(&ep, Some(&profile), "/api/providers/custom-endpoints", body)
                        .await
                    {
                        Ok(_) => {
                            if make_default {
                                format!("Saved and activated '{name}'.")
                            } else {
                                format!("Saved endpoint '{name}'.")
                            }
                        }
                        Err(e) => format!("Failed saving endpoint '{name}': {e}"),
                    };
                    fetch_env_and_endpoints(&http, &ep_slot, &profile, &tx, Some(notice)).await;
                });
            }
            AppCommand::ValidateCustomEndpoint {
                profile,
                name,
                base_url,
                model,
                api_key,
            } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let Some(ep) = ep_slot.lock().await.clone() else {
                        return;
                    };
                    let mut body = json!({
                        "name": name,
                        "base_url": base_url,
                        "model": model,
                    });
                    if let Some(k) = api_key.filter(|s| !s.trim().is_empty()) {
                        body["api_key"] = Value::String(k);
                    }
                    let msg = match http
                        .post_json(
                            &ep,
                            Some(&profile),
                            "/api/providers/custom-endpoints/validate",
                            body,
                        )
                        .await
                    {
                        Ok(val) => {
                            let ok = val.get("ok").and_then(Value::as_bool).unwrap_or(false);
                            let note = val.get("message").and_then(Value::as_str).unwrap_or("");
                            let models: Vec<&str> = val
                                .get("models")
                                .and_then(Value::as_array)
                                .map(|a| a.iter().filter_map(Value::as_str).take(5).collect())
                                .unwrap_or_default();
                            if ok {
                                format!(
                                    "Reachable — {} model(s){}",
                                    models.len(),
                                    if models.is_empty() {
                                        String::new()
                                    } else {
                                        format!(": {}", models.join(", "))
                                    }
                                )
                            } else if !note.is_empty() {
                                note.to_string()
                            } else {
                                "Endpoint validation failed.".to_string()
                            }
                        }
                        Err(e) => format!("Validation error: {e}"),
                    };
                    let _ = tx.send(GatewayUiUpdate::CustomEndpointValidation(msg));
                });
            }
            AppCommand::ActivateCustomEndpoint {
                profile,
                endpoint_id,
            } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let Some(ep) = ep_slot.lock().await.clone() else {
                        return;
                    };
                    let enc = hermes_gateway::encode_uri_component(&endpoint_id);
                    let notice = match http
                        .post_json(
                            &ep,
                            Some(&profile),
                            &format!("/api/providers/custom-endpoints/{enc}/activate"),
                            json!({}),
                        )
                        .await
                    {
                        Ok(_) => format!("Activated '{endpoint_id}'."),
                        Err(e) => format!("Failed activating '{endpoint_id}': {e}"),
                    };
                    fetch_env_and_endpoints(&http, &ep_slot, &profile, &tx, Some(notice)).await;
                });
            }
            AppCommand::DeleteCustomEndpoint {
                profile,
                endpoint_id,
            } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let Some(ep) = ep_slot.lock().await.clone() else {
                        return;
                    };
                    let enc = hermes_gateway::encode_uri_component(&endpoint_id);
                    let notice = match http
                        .delete_json(
                            &ep,
                            Some(&profile),
                            &format!("/api/providers/custom-endpoints/{enc}"),
                        )
                        .await
                    {
                        Ok(_) => format!("Deleted endpoint '{endpoint_id}'."),
                        Err(e) => format!("Failed deleting endpoint '{endpoint_id}': {e}"),
                    };
                    fetch_env_and_endpoints(&http, &ep_slot, &profile, &tx, Some(notice)).await;
                });
            }
            AppCommand::ExportActiveSession {
                profile,
                session_id,
                dest_path,
            } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let Some(ep) = ep_slot.lock().await.clone() else {
                        return;
                    };
                    let enc = hermes_gateway::encode_uri_component(&session_id);
                    let msg = match http
                        .get_json(
                            &ep,
                            Some(&profile),
                            &format!("/api/sessions/{enc}/export"),
                        )
                        .await
                    {
                        Ok(val) => match serde_json::to_string_pretty(&val) {
                            Ok(text) => match std::fs::write(&dest_path, text) {
                                Ok(_) => format!("Exported session to {dest_path}."),
                                Err(e) => format!("Failed writing export file: {e}"),
                            },
                            Err(e) => format!("Failed formatting export JSON: {e}"),
                        },
                        Err(e) => format!("Export failed: {e}"),
                    };
                    let _ = tx.send(GatewayUiUpdate::BackupTransferNotice(msg));
                });
            }
            AppCommand::ImportSessionFile {
                profile,
                source_path,
            } => {
                let cl = client.clone();
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let Some(ep) = ep_slot.lock().await.clone() else {
                        return;
                    };
                    let raw = match std::fs::read_to_string(&source_path) {
                        Ok(s) => s,
                        Err(e) => {
                            let _ = tx.send(GatewayUiUpdate::BackupTransferNotice(format!(
                                "Failed reading import file: {e}"
                            )));
                            return;
                        }
                    };
                    let parsed: Value = match serde_json::from_str(&raw) {
                        Ok(v) => v,
                        Err(e) => {
                            let _ = tx.send(GatewayUiUpdate::BackupTransferNotice(format!(
                                "Invalid JSON file: {e}"
                            )));
                            return;
                        }
                    };
                    let sessions = parsed
                        .get("sessions")
                        .and_then(Value::as_array)
                        .cloned()
                        .unwrap_or_else(|| vec![parsed]);
                    let count = sessions.len();
                    let msg = match http
                        .post_json(
                            &ep,
                            Some(&profile),
                            "/api/sessions/import",
                            json!({ "sessions": sessions, "profile": profile }),
                        )
                        .await
                    {
                        Ok(_) => {
                            fetch_sessions(&cl, &profile, &tx).await;
                            format!("Imported {count} session(s) from {source_path}.")
                        }
                        Err(e) => format!("Session import failed: {e}"),
                    };
                    let _ = tx.send(GatewayUiUpdate::BackupTransferNotice(msg));
                });
            }
            AppCommand::PackProfileBackup { profile } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let Some(ep) = ep_slot.lock().await.clone() else {
                        return;
                    };
                    let msg = match http
                        .post_json(
                            &ep,
                            Some(&profile),
                            "/api/ops/transfer/pack",
                            json!({ "profiles": [profile] }),
                        )
                        .await
                    {
                        Ok(val) => {
                            let archive = val
                                .get("archive")
                                .and_then(Value::as_str)
                                .unwrap_or("backup archive");
                            let size = val
                                .get("size")
                                .and_then(Value::as_u64)
                                .map(|b| format!(" ({} KB)", b / 1024))
                                .unwrap_or_default();
                            format!("Packed backup: {archive}{size}")
                        }
                        Err(e) => format!("Backup pack failed: {e}"),
                    };
                    let _ = tx.send(GatewayUiUpdate::BackupTransferNotice(msg));
                });
            }
            AppCommand::FetchInbox { profile } => {
                let cl = client.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    fetch_inbox(&cl, &profile, &tx).await;
                });
            }
            AppCommand::MarkInboxRead {
                profile,
                session_id,
                unread,
            } => {
                let cl = client.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    if let Err(e) = cl
                        .call_raw(
                            "inbox.read",
                            json!({
                                "session_id": session_id,
                                "unread": unread,
                                "profile": profile,
                            }),
                            10_000,
                        )
                        .await
                    {
                        let _ = tx.send(GatewayUiUpdate::OpsNotice(format!(
                            "Could not update inbox item: {e}"
                        )));
                    }
                    fetch_inbox(&cl, &profile, &tx).await;
                });
            }
            AppCommand::FetchWebhooks { profile } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    fetch_webhooks(&http, &ep_slot, &profile, &tx).await;
                });
            }
            AppCommand::EnableWebhooks { profile } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let Some(ep) = ep_slot.lock().await.clone() else {
                        return;
                    };
                    let msg = match http
                        .post_json(&ep, Some(&profile), "/api/webhooks/enable", json!({}))
                        .await
                    {
                        Ok(_) => "Webhooks enabled.".to_string(),
                        Err(e) => format!("Failed enabling webhooks: {e}"),
                    };
                    let _ = tx.send(GatewayUiUpdate::OpsNotice(msg));
                    fetch_webhooks(&http, &ep_slot, &profile, &tx).await;
                });
            }
            AppCommand::CreateWebhook {
                profile,
                name,
                events,
                prompt,
                deliver,
            } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let Some(ep) = ep_slot.lock().await.clone() else {
                        return;
                    };
                    match http
                        .post_json(
                            &ep,
                            Some(&profile),
                            "/api/webhooks",
                            json!({
                                "name": name,
                                "events": events,
                                "prompt": prompt,
                                "deliver": deliver,
                            }),
                        )
                        .await
                    {
                        Ok(val) => {
                            if let Some(secret) = val
                                .get("secret")
                                .and_then(Value::as_str)
                                .filter(|s| !s.is_empty())
                            {
                                let _ = tx.send(GatewayUiUpdate::WebhookCreatedSecret {
                                    name: name.clone(),
                                    secret: secret.to_string(),
                                });
                            }
                            let _ = tx.send(GatewayUiUpdate::OpsNotice(format!(
                                "Created webhook '{name}'."
                            )));
                        }
                        Err(e) => {
                            let _ = tx.send(GatewayUiUpdate::OpsNotice(format!(
                                "Failed creating webhook: {e}"
                            )));
                        }
                    }
                    fetch_webhooks(&http, &ep_slot, &profile, &tx).await;
                });
            }
            AppCommand::ToggleWebhook {
                profile,
                name,
                enabled,
            } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let Some(ep) = ep_slot.lock().await.clone() else {
                        return;
                    };
                    let enc = hermes_gateway::encode_uri_component(&name);
                    if let Err(e) = http
                        .put_json(
                            &ep,
                            Some(&profile),
                            &format!("/api/webhooks/{enc}/enabled"),
                            json!({ "enabled": enabled }),
                        )
                        .await
                    {
                        let _ = tx.send(GatewayUiUpdate::OpsNotice(format!(
                            "Failed toggling webhook '{name}': {e}"
                        )));
                    }
                    fetch_webhooks(&http, &ep_slot, &profile, &tx).await;
                });
            }
            AppCommand::DeleteWebhook { profile, name } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let Some(ep) = ep_slot.lock().await.clone() else {
                        return;
                    };
                    let enc = hermes_gateway::encode_uri_component(&name);
                    let msg = match http
                        .delete_json(&ep, Some(&profile), &format!("/api/webhooks/{enc}"))
                        .await
                    {
                        Ok(_) => format!("Deleted webhook '{name}'."),
                        Err(e) => format!("Failed deleting webhook '{name}': {e}"),
                    };
                    let _ = tx.send(GatewayUiUpdate::OpsNotice(msg));
                    fetch_webhooks(&http, &ep_slot, &profile, &tx).await;
                });
            }
            AppCommand::FetchCommandCenter {
                profile,
                days,
                log_file,
            } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    fetch_command_center(&http, &ep_slot, &profile, days, &log_file, &tx).await;
                });
            }
            AppCommand::RestartGateway { profile } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let Some(ep) = ep_slot.lock().await.clone() else {
                        return;
                    };
                    let msg = match http
                        .post_json(&ep, Some(&profile), "/api/gateway/restart", json!({}))
                        .await
                    {
                        Ok(_) => "Gateway restart requested.".to_string(),
                        Err(e) => format!("Gateway restart failed: {e}"),
                    };
                    let _ = tx.send(GatewayUiUpdate::OpsNotice(msg));
                });
            }
            AppCommand::DeleteEmptySessions { profile } => {
                let cl = client.clone();
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let Some(ep) = ep_slot.lock().await.clone() else {
                        return;
                    };
                    let msg = match http
                        .delete_json(&ep, Some(&profile), "/api/sessions/empty")
                        .await
                    {
                        Ok(val) => {
                            let n = val.get("deleted").and_then(Value::as_u64).unwrap_or(0);
                            fetch_sessions(&cl, &profile, &tx).await;
                            format!("Deleted {n} empty session(s).")
                        }
                        Err(e) => format!("Delete empty failed: {e}"),
                    };
                    let _ = tx.send(GatewayUiUpdate::OpsNotice(msg));
                    fetch_command_center(&http, &ep_slot, &profile, 30, "desktop", &tx).await;
                });
            }
            AppCommand::PruneOldSessions {
                profile,
                older_than_days,
                dry_run,
            } => {
                let cl = client.clone();
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let Some(ep) = ep_slot.lock().await.clone() else {
                        return;
                    };
                    let msg = match http
                        .post_json(
                            &ep,
                            Some(&profile),
                            "/api/sessions/prune",
                            json!({
                                "older_than_days": older_than_days,
                                "dry_run": dry_run,
                                "profile": profile,
                            }),
                        )
                        .await
                    {
                        Ok(val) => {
                            if dry_run {
                                let n = val.get("matched").and_then(Value::as_u64).unwrap_or(0);
                                format!("Dry run: {n} ended session(s) older than {older_than_days}d would be pruned.")
                            } else {
                                let n = val.get("removed").and_then(Value::as_u64).unwrap_or(0);
                                fetch_sessions(&cl, &profile, &tx).await;
                                format!("Pruned {n} session(s) older than {older_than_days}d.")
                            }
                        }
                        Err(e) => format!("Prune failed: {e}"),
                    };
                    let _ = tx.send(GatewayUiUpdate::OpsNotice(msg));
                });
            }
            AppCommand::FetchVoiceStatus { profile } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let Some(ep) = ep_slot.lock().await.clone() else {
                        return;
                    };
                    let voice_config = http
                        .get_json(&ep, Some(&profile), "/api/audio/voice-config")
                        .await
                        .ok();
                    let live_status = http
                        .get_json(&ep, Some(&profile), "/api/audio/voice-live/status")
                        .await
                        .ok();
                    let elevenlabs_voices = http
                        .get_json(&ep, Some(&profile), "/api/audio/elevenlabs/voices")
                        .await
                        .ok()
                        .and_then(|v| v.get("voices").and_then(Value::as_array).cloned())
                        .unwrap_or_default();
                    let gemini_models = http
                        .get_json(&ep, Some(&profile), "/api/audio/voice-live/gemini/models")
                        .await
                        .ok()
                        .and_then(|v| v.get("models").and_then(Value::as_array).cloned())
                        .unwrap_or_default();
                    let _ = tx.send(GatewayUiUpdate::VoiceStatusData {
                        voice_config,
                        live_status,
                        elevenlabs_voices,
                        gemini_models,
                    });
                });
            }
            AppCommand::SetVoiceChatMode { profile, mode } => {
                let cl = client.clone();
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let msg = match cl
                        .call_raw(
                            "config.set",
                            json!({
                                "key": "voice.voice_chat_mode",
                                "value": mode,
                                "profile": profile,
                            }),
                            10_000,
                        )
                        .await
                    {
                        Ok(_) => format!("Voice mode set to '{mode}'."),
                        Err(e) => format!("Failed setting voice mode: {e}"),
                    };
                    let _ = tx.send(GatewayUiUpdate::VoiceNotice(msg));
                    if let Some(ep) = ep_slot.lock().await.clone() {
                        let live_status = http
                            .get_json(&ep, Some(&profile), "/api/audio/voice-live/status")
                            .await
                            .ok();
                        let _ = tx.send(GatewayUiUpdate::VoiceStatusData {
                            voice_config: None,
                            live_status,
                            elevenlabs_voices: Vec::new(),
                            gemini_models: Vec::new(),
                        });
                    }
                });
            }
            AppCommand::SetVoiceTtsLease { profile, active } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                tokio::spawn(async move {
                    if let Some(ep) = ep_slot.lock().await.clone() {
                        let _ = http
                            .post_json(
                                &ep,
                                Some(&profile),
                                "/api/audio/tts-lease",
                                json!({ "lease": "desktop-rs", "active": active }),
                            )
                            .await;
                    }
                });
            }
            AppCommand::SetVoiceSttLease { profile, active } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                tokio::spawn(async move {
                    if let Some(ep) = ep_slot.lock().await.clone() {
                        let _ = http
                            .post_json(
                                &ep,
                                Some(&profile),
                                "/api/audio/stt-lease",
                                json!({ "lease": "desktop-rs", "active": active }),
                            )
                            .await;
                    }
                });
            }
            AppCommand::TranscribeAudioWav {
                profile,
                wav_bytes,
                auto_send,
            } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let Some(ep) = ep_slot.lock().await.clone() else {
                        return;
                    };
                    let b64 = encode_base64(&wav_bytes);
                    let data_url = format!("data:audio/wav;base64,{b64}");
                    match http
                        .post_json(
                            &ep,
                            Some(&profile),
                            "/api/audio/transcribe",
                            json!({
                                "data_url": data_url,
                                "mime_type": "audio/wav",
                            }),
                        )
                        .await
                    {
                        Ok(val) => {
                            let text = val
                                .get("transcript")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string();
                            let provider = val
                                .get("provider")
                                .and_then(Value::as_str)
                                .map(ToString::to_string);
                            let _ = tx.send(GatewayUiUpdate::VoiceTranscriptReady {
                                text,
                                provider,
                                auto_send,
                            });
                        }
                        Err(e) => {
                            let _ = tx.send(GatewayUiUpdate::VoiceNotice(format!(
                                "Transcription failed: {e}"
                            )));
                        }
                    }
                });
            }
            AppCommand::SpeakText { profile, text } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let Some(ep) = ep_slot.lock().await.clone() else {
                        let _ = tx.send(GatewayUiUpdate::VoiceSpeaking(false));
                        return;
                    };
                    match http
                        .post_json(
                            &ep,
                            Some(&profile),
                            "/api/audio/speak",
                            json!({ "text": text }),
                        )
                        .await
                    {
                        Ok(val) => {
                            let data_url = val
                                .get("data_url")
                                .and_then(Value::as_str)
                                .unwrap_or("");
                            let mime = val
                                .get("mime_type")
                                .and_then(Value::as_str)
                                .unwrap_or("audio/mpeg");
                            let ext = if mime.contains("wav") {
                                "wav"
                            } else if mime.contains("ogg") || mime.contains("opus") {
                                "ogg"
                            } else {
                                "mp3"
                            };
                            if let Some((_, b64)) = data_url.split_once(";base64,")
                                && let Some(bytes) = hermes_protocol::decode_base64(b64)
                            {
                                if let Err(e) = hermes_host::play_audio_bytes(&bytes, ext) {
                                    let _ = tx.send(GatewayUiUpdate::VoiceNotice(format!(
                                        "Playback failed: {e}"
                                    )));
                                    let _ = tx.send(GatewayUiUpdate::VoiceSpeaking(false));
                                }
                            } else {
                                let _ = tx.send(GatewayUiUpdate::VoiceSpeaking(false));
                            }
                        }
                        Err(e) => {
                            let _ = tx.send(GatewayUiUpdate::VoiceNotice(format!(
                                "TTS failed: {e}"
                            )));
                            let _ = tx.send(GatewayUiUpdate::VoiceSpeaking(false));
                        }
                    }
                });
            }
            AppCommand::StopAudioPlayback => {
                hermes_host::stop_audio_playback();
                let _ = ui_tx.send(GatewayUiUpdate::VoiceSpeaking(false));
            }
            AppCommand::FetchScreenStatus { profile } => {
                let cl = client.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    fetch_screen_status(&cl, &profile, &tx).await;
                });
            }
            AppCommand::FetchScreenThumbnail { profile } => {
                let cl = client.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    fetch_screen_thumbnail(&cl, &profile, &tx).await;
                });
            }
            AppCommand::StartBotScreen { profile } => {
                let cl = client.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    match cl
                        .call_raw("display.start", json!({ "profile": profile }), 30_000)
                        .await
                    {
                        Ok(_) => fetch_screen_status(&cl, &profile, &tx).await,
                        Err(e) => {
                            let _ = tx.send(GatewayUiUpdate::ScreenStatusData {
                                profile,
                                status: None,
                                unavailable: false,
                                error: Some(format!("Failed starting screen: {e}")),
                            });
                        }
                    }
                });
            }
            AppCommand::StopBotScreen { profile, force } => {
                let cl = client.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    if let Err(e) = cl
                        .call_raw(
                            "display.stop",
                            json!({ "profile": profile, "force": force }),
                            20_000,
                        )
                        .await
                    {
                        let _ = tx.send(GatewayUiUpdate::ScreenLeaseViewer {
                            profile: profile.clone(),
                            viewer_id: None,
                            notice: Some(format!("Could not stop screen: {e}")),
                        });
                    }
                    fetch_screen_status(&cl, &profile, &tx).await;
                });
            }
            AppCommand::AcquireScreenLease { profile } => {
                let cl = client.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    match cl
                        .call_raw("display.observe", json!({ "profile": profile }), 15_000)
                        .await
                    {
                        Ok(obs) => {
                            let vid = obs
                                .get("viewer_id")
                                .and_then(Value::as_str)
                                .map(ToString::to_string);
                            if let Some(ref v) = vid {
                                let _ = cl
                                    .call_raw(
                                        "display.lease.acquire",
                                        json!({ "profile": profile, "viewer_id": v }),
                                        15_000,
                                    )
                                    .await;
                            }
                            let _ = tx.send(GatewayUiUpdate::ScreenLeaseViewer {
                                profile: profile.clone(),
                                viewer_id: vid,
                                notice: Some("Control lease acquired.".to_string()),
                            });
                            fetch_screen_status(&cl, &profile, &tx).await;
                        }
                        Err(e) => {
                            let _ = tx.send(GatewayUiUpdate::ScreenLeaseViewer {
                                profile,
                                viewer_id: None,
                                notice: Some(format!("Take over failed: {e}")),
                            });
                        }
                    }
                });
            }
            AppCommand::ReleaseScreenLease { profile, viewer_id } => {
                let cl = client.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let _ = cl
                        .call_raw(
                            "display.lease.release",
                            json!({ "profile": profile, "viewer_id": viewer_id }),
                            15_000,
                        )
                        .await;
                    let _ = tx.send(GatewayUiUpdate::ScreenLeaseViewer {
                        profile: profile.clone(),
                        viewer_id: None,
                        notice: Some("Control handed back to bot.".to_string()),
                    });
                    fetch_screen_status(&cl, &profile, &tx).await;
                });
            }
        }
    }

async fn fetch_screen_status(
    client: &GatewayWsClient,
    profile: &str,
    ui_tx: &mpsc::UnboundedSender<GatewayUiUpdate>,
) {
    match client
        .call_raw("display.status", json!({ "profile": profile }), 15_000)
        .await
    {
        Ok(val) => {
            let running = val.get("running").and_then(Value::as_bool).unwrap_or(false);
            let _ = ui_tx.send(GatewayUiUpdate::ScreenStatusData {
                profile: profile.to_string(),
                status: Some(val),
                unavailable: false,
                error: None,
            });
            if running {
                fetch_screen_thumbnail(client, profile, ui_tx).await;
            }
        }
        Err(GatewayWsError::Rpc(ref err)) if err.code == Some(-32601) => {
            let _ = ui_tx.send(GatewayUiUpdate::ScreenStatusData {
                profile: profile.to_string(),
                status: None,
                unavailable: true,
                error: None,
            });
        }
        Err(e) => {
            let _ = ui_tx.send(GatewayUiUpdate::ScreenStatusData {
                profile: profile.to_string(),
                status: None,
                unavailable: false,
                error: Some(format!("Screen status error: {e}")),
            });
        }
    }
}

async fn fetch_screen_thumbnail(
    client: &GatewayWsClient,
    profile: &str,
    ui_tx: &mpsc::UnboundedSender<GatewayUiUpdate>,
) {
    if let Ok(val) = client
        .call_raw("display.thumbnail", json!({ "profile": profile }), 15_000)
        .await
    {
        let suppressed = val
            .get("suppressed")
            .and_then(Value::as_str)
            .map(ToString::to_string);
        let bytes = val
            .get("data_url")
            .and_then(Value::as_str)
            .and_then(|u| u.split_once(";base64,"))
            .and_then(|(_, b64)| hermes_protocol::decode_base64(b64));
        let _ = ui_tx.send(GatewayUiUpdate::ScreenThumbnailBytes {
            profile: profile.to_string(),
            bytes,
            suppressed,
        });
    }
}

async fn fetch_inbox(
    client: &GatewayWsClient,
    profile: &str,
    ui_tx: &mpsc::UnboundedSender<GatewayUiUpdate>,
) {
    match client
        .call_raw("inbox.list", json!({ "limit": 200, "profile": profile }), 15_000)
        .await
    {
        Ok(val) => {
            let items = val
                .get("items")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let unread_count = val.get("unread_count").and_then(Value::as_u64).unwrap_or(0);
            let _ = ui_tx.send(GatewayUiUpdate::InboxData {
                items,
                unread_count,
                available: true,
                error: None,
            });
        }
        Err(GatewayWsError::Rpc(ref err)) if err.code == Some(-32601) => {
            let _ = ui_tx.send(GatewayUiUpdate::InboxData {
                items: Vec::new(),
                unread_count: 0,
                available: false,
                error: Some("This gateway version does not support inbox.list.".to_string()),
            });
        }
        Err(e) => {
            let _ = ui_tx.send(GatewayUiUpdate::InboxData {
                items: Vec::new(),
                unread_count: 0,
                available: true,
                error: Some(format!("Failed loading inbox: {e}")),
            });
        }
    }
}

async fn fetch_webhooks(
    http: &GatewayHttpClient,
    ep_slot: &Arc<tokio::sync::Mutex<Option<GatewayEndpoint>>>,
    profile: &str,
    ui_tx: &mpsc::UnboundedSender<GatewayUiUpdate>,
) {
    let Some(ep) = ep_slot.lock().await.clone() else {
        return;
    };
    match http.get_json(&ep, Some(profile), "/api/webhooks").await {
        Ok(val) => {
            let _ = ui_tx.send(GatewayUiUpdate::WebhooksData(val));
        }
        Err(e) => {
            let _ = ui_tx.send(GatewayUiUpdate::OpsNotice(format!(
                "Failed loading webhooks: {e}"
            )));
        }
    }
}

async fn fetch_command_center(
    http: &GatewayHttpClient,
    ep_slot: &Arc<tokio::sync::Mutex<Option<GatewayEndpoint>>>,
    profile: &str,
    days: u32,
    log_file: &str,
    ui_tx: &mpsc::UnboundedSender<GatewayUiUpdate>,
) {
    let mut logs = if log_file == "desktop" {
        hermes_host::recent_logs()
    } else {
        Vec::new()
    };
    let (mut status, mut analytics, mut empty_count) = (None, None, None);
    if let Some(ep) = ep_slot.lock().await.clone() {
        status = http.get_json(&ep, Some(profile), "/api/status").await.ok();
        analytics = http
            .get_json(
                &ep,
                Some(profile),
                &format!("/api/analytics/usage?days={days}"),
            )
            .await
            .ok();
        empty_count = http
            .get_json(&ep, Some(profile), "/api/sessions/empty/count")
            .await
            .ok()
            .and_then(|v| v.get("count").and_then(Value::as_u64));
        if log_file != "desktop" {
            let lf = hermes_gateway::encode_uri_component(log_file);
            logs = http
                .get_json(&ep, Some(profile), &format!("/api/logs?file={lf}&lines=120"))
                .await
                .ok()
                .and_then(|v| {
                    v.get("lines").and_then(Value::as_array).map(|arr| {
                        arr.iter()
                            .filter_map(Value::as_str)
                            .map(ToString::to_string)
                            .collect()
                    })
                })
                .unwrap_or_default();
        }
    }
    let _ = ui_tx.send(GatewayUiUpdate::CommandCenterData {
        status,
        analytics,
        empty_count,
        logs,
    });
}

async fn fetch_config_and_routing(
    http: &GatewayHttpClient,
    ep_slot: &Arc<tokio::sync::Mutex<Option<GatewayEndpoint>>>,
    profile: &str,
    ui_tx: &mpsc::UnboundedSender<GatewayUiUpdate>,
    notice: Option<String>,
) {
    let Some(ep) = ep_slot.lock().await.clone() else {
        return;
    };
    let config = http.get_json(&ep, Some(profile), "/api/config").await.ok();
    let delegation = http
        .get_json(&ep, Some(profile), "/api/delegation/routing")
        .await
        .ok();
    let _ = ui_tx.send(GatewayUiUpdate::ConfigAndRoutingData {
        config,
        delegation,
        notice,
    });
}

async fn fetch_env_and_endpoints(
    http: &GatewayHttpClient,
    ep_slot: &Arc<tokio::sync::Mutex<Option<GatewayEndpoint>>>,
    profile: &str,
    ui_tx: &mpsc::UnboundedSender<GatewayUiUpdate>,
    notice: Option<String>,
) {
    let Some(ep) = ep_slot.lock().await.clone() else {
        return;
    };
    let env_vars = http.get_json(&ep, Some(profile), "/api/env").await.ok();
    let endpoints = http
        .get_json(&ep, Some(profile), "/api/providers/custom-endpoints")
        .await
        .ok();
    let _ = ui_tx.send(GatewayUiUpdate::EnvAndEndpointsData {
        env_vars,
        endpoints,
        notice,
    });
}

async fn fetch_skills(
    client: &GatewayWsClient,
    http: &GatewayHttpClient,
    ep_slot: &Arc<tokio::sync::Mutex<Option<GatewayEndpoint>>>,
    profile: &str,
    ui_tx: &mpsc::UnboundedSender<GatewayUiUpdate>,
) {
    // Local gateways expose the full row metadata (enabled/provenance/usage) over HTTP.
    if let Some(ep) = ep_slot.lock().await.clone() {
        match http.get_json(&ep, Some(profile), "/api/skills").await {
            Ok(v) if v.is_array() => {
                let _ = ui_tx.send(GatewayUiUpdate::SkillsData(v));
                return;
            }
            Ok(_) => {}
            Err(e) => log_line("WARN", &format!("GET /api/skills failed: {e}")),
        }
    }
    match client
        .call_raw(
            "skills.manage",
            json!({ "action": "list", "profile": profile }),
            15_000,
        )
        .await
    {
        Ok(v) => {
            let _ = ui_tx.send(GatewayUiUpdate::SkillsData(v));
        }
        Err(e) => {
            log_line("WARN", &format!("skills.manage list failed: {e}"));
            let _ = ui_tx.send(GatewayUiUpdate::SkillsNotice(format!(
                "Error loading skills: {e}"
            )));
        }
    }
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
            Ok(res) => {
                let _ = ui_tx.send(GatewayUiUpdate::SessionResumed {
                    profile: profile.to_string(),
                    result: res,
                });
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

pub(crate) async fn fetch_groups(
    client: &GatewayWsClient,
    ui_tx: &mpsc::UnboundedSender<GatewayUiUpdate>,
) {
    if let Ok(caps) = client
        .call::<_, GroupsCapabilitiesResult>("groups.capabilities", &json!({}))
        .await
    {
        let _ = ui_tx.send(GatewayUiUpdate::GroupsCaps(caps));
    }
    if let Ok(list) = client
        .call::<_, GroupsListResult>("groups.list", &json!({}))
        .await
    {
        let _ = ui_tx.send(GatewayUiUpdate::GroupsList(list.rooms));
    }
}

async fn open_group(
    client: &GatewayWsClient,
    ui_tx: &mpsc::UnboundedSender<GatewayUiUpdate>,
    room_id: &str,
) {
    match client
        .call::<_, GroupsStateResult>("groups.state", &json!({ "room_id": room_id }))
        .await
    {
        Ok(state) => {
            let events = client
                .call::<_, GroupsLogResult>(
                    "groups.log",
                    &json!({ "room_id": room_id, "since_seq": 0, "limit": 100 }),
                )
                .await
                .map(|l| l.events)
                .unwrap_or_default();
            let _ = ui_tx.send(GatewayUiUpdate::GroupOpened { state, events });
        }
        Err(e) => {
            log_line("WARN", &format!("groups.state failed for {room_id}: {e}"));
        }
    }
}

fn kanban_path(base: &str, board: &str) -> String {
    if board.trim().is_empty() {
        base.to_string()
    } else {
        format!("{base}?board={}", board.trim())
    }
}

fn is_safe_cron_job_id(id: &str) -> bool {
    !id.is_empty() && !id.contains('/') && !id.contains('\\') && !id.contains("..")
}

async fn fetch_local_models_snapshot(
    http: &GatewayHttpClient,
    ep_slot: &Arc<tokio::sync::Mutex<Option<GatewayEndpoint>>>,
    profile: &str,
    ui_tx: &mpsc::UnboundedSender<GatewayUiUpdate>,
    notice: Option<String>,
) {
    let Some(ep) = ep_slot.lock().await.clone() else {
        let _ = ui_tx.send(GatewayUiUpdate::LocalModelsSnapshot {
            status: None,
            hardware: None,
            catalog: None,
            jobs: None,
            notice: Some("Local Models requires a local gateway connection.".to_string()),
        });
        return;
    };
    let (status, hardware, catalog, jobs) = tokio::join!(
        http.get_json(&ep, Some(profile), "/api/local-models/status"),
        http.get_json(&ep, Some(profile), "/api/local-models/hardware"),
        http.get_json(&ep, Some(profile), "/api/local-models/catalog"),
        http.get_json(&ep, Some(profile), "/api/local-models/jobs"),
    );
    let err_notice = status
        .as_ref()
        .err()
        .map(|e| format!("Error loading local models status: {e}"));
    let _ = ui_tx.send(GatewayUiUpdate::LocalModelsSnapshot {
        status: status.ok(),
        hardware: hardware.ok(),
        catalog: catalog.ok(),
        jobs: jobs.ok(),
        notice: notice.or(err_notice),
    });
}

pub(crate) async fn refresh_cron(
    client: &GatewayWsClient,
    http: &GatewayHttpClient,
    ep_slot: &Arc<tokio::sync::Mutex<Option<GatewayEndpoint>>>,
    ui_tx: &mpsc::UnboundedSender<GatewayUiUpdate>,
) {
    if let Some(ep) = ep_slot.lock().await.clone()
        && let Ok(val) = http
            .get_json(&ep, Some("default"), "/api/cron/jobs?profile=all")
            .await
    {
        let _ = ui_tx.send(GatewayUiUpdate::CronData(val));
        return;
    }
    let data = match client
        .call_raw("cron.manage", json!({ "action": "list" }), 15_000)
        .await
    {
        Ok(v) => v,
        Err(_) => client
            .call_raw("cron.status", json!({}), 15_000)
            .await
            .unwrap_or_else(|e| json!({ "error": e.to_string() })),
    };
    let _ = ui_tx.send(GatewayUiUpdate::CronData(data));
}

async fn fetch_kanban(
    http: &GatewayHttpClient,
    ep_slot: &Arc<tokio::sync::Mutex<Option<GatewayEndpoint>>>,
    ui_tx: &mpsc::UnboundedSender<GatewayUiUpdate>,
    board: &str,
) {
    let Some(ep) = ep_slot.lock().await.clone() else {
        let _ = ui_tx.send(GatewayUiUpdate::KanbanData {
            board: None,
            boards: Vec::new(),
            error: Some("Kanban requires a local gateway connection.".to_string()),
        });
        return;
    };
    let boards = http
        .get_json(&ep, Some("default"), "/api/plugins/kanban/boards")
        .await
        .ok()
        .and_then(|v| v.get("boards").and_then(Value::as_array).cloned())
        .unwrap_or_default();
    let board_path = kanban_path("/api/plugins/kanban/board", board);
    match http.get_json(&ep, Some("default"), &board_path).await {
        Ok(val) => {
            let _ = ui_tx.send(GatewayUiUpdate::KanbanData {
                board: Some(val),
                boards,
                error: None,
            });
        }
        Err(e) => {
            log_line("WARN", &format!("kanban fetch failed: {e}"));
            let _ = ui_tx.send(GatewayUiUpdate::KanbanData {
                board: None,
                boards,
                error: Some(format!("Kanban unavailable: {e}")),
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
            PendingAttachment::PastedImage { name, ext, bytes } => {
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
) {
    let staged_refs = if attachments.is_empty() {
        Vec::new()
    } else {
        let (refs, fallback_notes) = stage_attachments(client, profile, session_id, attachments).await;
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

    let queued_text = text.clone();
    let params = PromptSubmitParams {
        session_id: session_id.to_string(),
        text,
        profile: Some(profile.to_string()),
        submission_id: uuid_like_id(),
        queued: queued.then_some(true),
        attachments: (!staged_refs.is_empty()).then_some(staged_refs),
        reply_to,
    };
    match client
        .call_raw(
            "prompt.submit",
            serde_json::to_value(params).unwrap(),
            120_000,
        )
        .await
    {
        Ok(val) => {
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
                    text: queued_text,
                });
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
        }
    }
}

async fn call_session_mutate(
    client: &GatewayWsClient,
    mut params: SessionMutateParams,
) -> Result<Value, GatewayWsError> {
    let first = client
        .call_raw(
            "session.mutate",
            serde_json::to_value(&params).unwrap(),
            30_000,
        )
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
                        .call_raw(
                            "session.mutate",
                            serde_json::to_value(&params).unwrap(),
                            30_000,
                        )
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

pub(crate) async fn fetch_sessions(
    client: &GatewayWsClient,
    profile: &str,
    ui_tx: &mpsc::UnboundedSender<GatewayUiUpdate>,
) {
    let live_params = SessionListParams {
        profile: Some(profile.to_string()),
        scope: Some("live".to_string()),
        limit: Some(100),
        include_hidden: Some(false),
        picker: Some(true),
        ..Default::default()
    };
    let stored_params = SessionListParams {
        profile: Some(profile.to_string()),
        scope: Some("stored".to_string()),
        limit: Some(100),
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
        });
    }
}

fn uuid_like_id() -> String {
    static SEQ: AtomicU64 = AtomicU64::new(1);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    format!("rs-{nanos}-{seq}")
}
