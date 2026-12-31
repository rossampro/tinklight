use std::sync::Arc;

use hermes_gateway::{GatewayHttpClient, GatewayWsClient, GatewayWsError, encode_uri_component};
use hermes_host::log_line;
use hermes_protocol::{
    GatewayEndpoint, GroupsCapabilitiesResult, GroupsListResult, GroupsLogResult,
    GroupsStateResult, ModelOptionsResult, ProfilesConfigureParams, ProfilesCreateParams,
    ProfilesDescribeResult, ProfilesListResult, encode_base64,
};
use hermes_ui::{AppCommand, GatewayUiUpdate};
use serde_json::{Value, json};
use tokio::sync::mpsc;

use super::{RpcCtx, uuid_like_id};

pub(super) async fn try_dispatch(cmd: AppCommand, ctx: &RpcCtx<'_>) -> Option<AppCommand> {
    let client = ctx.client;
    let http_client = ctx.http_client;
    let active_endpoint = ctx.active_endpoint;
    let ui_tx = ctx.ui_tx;
    match cmd {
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
                    let enc_job = encode_uri_component(&job_id);
                    if is_safe_cron_job_id(&job_id)
                        && let Some(ep) = ep_slot.lock().await.clone()
                    {
                        let prof = profile.as_deref().unwrap_or("default");
                        done = http
                            .request_json(
                                &ep,
                                Some(prof),
                                reqwest::Method::POST,
                                &format!("/api/cron/jobs/{enc_job}/trigger"),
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
                    let enc_job = encode_uri_component(&job_id);
                    if is_safe_cron_job_id(&job_id)
                        && let Some(ep) = ep_slot.lock().await.clone()
                    {
                        let prof = profile.as_deref().unwrap_or("default");
                        done = http
                            .put_json(
                                &ep,
                                Some(prof),
                                &format!("/api/cron/jobs/{enc_job}"),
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
                    let enc_job = encode_uri_component(&job_id);
                    if let Ok(val) = http
                        .get_json(
                            &ep,
                            Some(&profile),
                            &format!("/api/cron/jobs/{enc_job}/runs?limit=20"),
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
                    let enc_job = encode_uri_component(&job_id);
                    if is_safe_cron_job_id(&job_id)
                        && let Some(ep) = ep_slot.lock().await.clone()
                    {
                        let prof = profile.as_deref().unwrap_or("default");
                        done = http
                            .request_json(
                                &ep,
                                Some(prof),
                                reqwest::Method::POST,
                                &format!("/api/cron/jobs/{enc_job}/{action}"),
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
                    let enc_job = encode_uri_component(&job_id);
                    if is_safe_cron_job_id(&job_id)
                        && let Some(ep) = ep_slot.lock().await.clone()
                    {
                        let prof = profile.as_deref().unwrap_or("default");
                        done = http
                            .delete_json(&ep, Some(prof), &format!("/api/cron/jobs/{enc_job}"))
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
            AppCommand::FetchPreviewVault {
                profile,
                origin,
                request_seq,
            } => {
                let cl = client.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let params = if profile.trim().is_empty() {
                        json!({})
                    } else {
                        json!({ "profile": profile })
                    };
                    let (list_res, sources_res) = tokio::join!(
                        cl.call_raw("vault.list", params.clone(), 30_000),
                        cl.call_raw("vault.sources", params, 10_000)
                    );
                    let mut error = None;
                    let logins = match list_res {
                        Ok(v) => v
                            .get("items")
                            .and_then(Value::as_array)
                            .cloned()
                            .unwrap_or_default(),
                        Err(e) => {
                            error = Some(format!("Could not load vault logins: {e}"));
                            Vec::new()
                        }
                    };
                    let sources = match sources_res {
                        Ok(v) => v
                            .get("sources")
                            .and_then(Value::as_array)
                            .cloned()
                            .unwrap_or_default(),
                        Err(e) => {
                            if error.is_none() {
                                error = Some(format!("Could not load vault sources: {e}"));
                            }
                            Vec::new()
                        }
                    };
                    let _ = tx.send(GatewayUiUpdate::PreviewVaultLoaded {
                        origin,
                        request_seq,
                        logins,
                        sources,
                        error,
                    });
                });
            }
            AppCommand::VaultPreviewFill {
                profile,
                handle,
                target,
                label,
            } => {
                let cl = client.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let mut params = json!({
                        "handle": handle,
                        "target": target,
                    });
                    if !profile.trim().is_empty() {
                        params["profile"] = json!(profile);
                    }
                    let (success, filled_fields, error) =
                        match cl.call_raw("vault.preview.fill", params, 35_000).await {
                            Ok(v) => {
                                let ok = v.get("success").and_then(Value::as_bool).unwrap_or(false);
                                let fields = v.get("filled_fields").and_then(Value::as_u64);
                                let err = v
                                    .get("error")
                                    .and_then(Value::as_str)
                                    .map(str::trim)
                                    .filter(|s| !s.is_empty())
                                    .map(str::to_string);
                                (ok, fields, err)
                            }
                            Err(e) => (false, None, Some(e.to_string())),
                        };
                    let _ = tx.send(GatewayUiUpdate::PreviewVaultFillDone {
                        target,
                        label,
                        success,
                        filled_fields,
                        error,
                    });
                });
            }
            AppCommand::UnlockVaultSource {
                profile,
                name,
                password,
                display_name,
                origin,
                request_seq,
            } => {
                let cl = client.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let mut params = json!({
                        "name": name,
                        "password": password,
                    });
                    if !profile.trim().is_empty() {
                        params["profile"] = json!(profile);
                    }
                    let (success, error) =
                        match cl.call_raw("vault.unlock", params, 20_000).await {
                            Ok(_) => (true, None),
                            Err(e) => (false, Some(e.to_string())),
                        };
                    let _ = tx.send(GatewayUiUpdate::VaultSourceUnlocked {
                        name,
                        display_name,
                        origin,
                        request_seq,
                        success,
                        error,
                    });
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
                    let enc = encode_uri_component(&platform_id);
                    let path = format!("/api/messaging/platforms/{enc}");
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
                    let enc = encode_uri_component(&platform_id);
                    let path = format!("/api/messaging/platforms/{enc}/test");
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
                    match cl.call_typed_raw("profiles.create", &params, 30_000).await {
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
                    match cl.call_typed_raw("profiles.configure", &params, 30_000).await {
                        Ok(val) => {
                            if val.get("confirm_required").and_then(Value::as_bool) == Some(true) {
                                let msg = val
                                    .get("confirm_message")
                                    .and_then(Value::as_str)
                                    .unwrap_or("Model selection requires confirmation.");
                                let _ = tx.send(GatewayUiUpdate::BotStatusNotice(msg.to_string()));
                                return;
                            }
                            if let Ok(profs) = cl
                                .call::<_, ProfilesListResult>("profiles.list", &json!({}))
                                .await
                            {
                                let _ = tx.send(GatewayUiUpdate::Profiles(profs.profiles));
                            }
                            if let Ok(detail) = cl
                                .call::<_, ProfilesDescribeResult>(
                                    "profiles.describe",
                                    &json!({ "name": name }),
                                )
                                .await
                            {
                                let _ = tx.send(GatewayUiUpdate::ProfileDescribed(detail));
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
                    let enc = encode_uri_component(&name);
                    match http
                        .delete_json(&ep, Some("default"), &format!("/api/profiles/{enc}"))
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
            AppCommand::FetchKanban {
                board,
                include_archived,
            } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    fetch_kanban(&http, &ep_slot, &tx, &board, include_archived).await;
                });
            }
            AppCommand::CreateKanbanTask {
                board,
                title,
                body: task_body,
                assignee,
                status,
                priority,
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
                        if let Some(b) = task_body.filter(|s| !s.trim().is_empty()) {
                            body.insert("body".to_string(), Value::String(b));
                        }
                        if let Some(a) = assignee.filter(|s| !s.trim().is_empty()) {
                            body.insert("assignee".to_string(), Value::String(a));
                        }
                        if let Some(pr) = priority
                            && pr > 0
                        {
                            body.insert("priority".to_string(), json!(pr));
                        }
                        if let Err(e) = http
                            .post_json(&ep, Some("default"), &path, Value::Object(body))
                            .await
                        {
                            log_line("WARN", &format!("kanban create failed: {e}"));
                        } else {
                            nudge_kanban_dispatcher(&http, &ep, &board).await;
                        }
                    }
                    fetch_kanban(&http, &ep_slot, &tx, &board, false).await;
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
                        let enc_task = encode_uri_component(&task_id);
                        let path =
                            kanban_path(&format!("/api/plugins/kanban/tasks/{enc_task}"), &board);
                        if let Err(e) = http
                            .patch_json(&ep, Some("default"), &path, json!({ "status": status }))
                            .await
                        {
                            log_line("WARN", &format!("kanban move failed: {e}"));
                        } else {
                            nudge_kanban_dispatcher(&http, &ep, &board).await;
                        }
                    }
                    fetch_kanban(&http, &ep_slot, &tx, &board, false).await;
                });
            }
            AppCommand::DeleteKanbanTask { board, task_id } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    if let Some(ep) = ep_slot.lock().await.clone() {
                        let enc_task = encode_uri_component(&task_id);
                        let path =
                            kanban_path(&format!("/api/plugins/kanban/tasks/{enc_task}"), &board);
                        if let Err(e) = http.delete_json(&ep, Some("default"), &path).await {
                            log_line("WARN", &format!("kanban delete failed: {e}"));
                        } else {
                            nudge_kanban_dispatcher(&http, &ep, &board).await;
                        }
                    }
                    fetch_kanban(&http, &ep_slot, &tx, &board, false).await;
                });
            }
            AppCommand::DeleteKanbanBoard { slug } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    if let Some(ep) = ep_slot.lock().await.clone() {
                        let enc_slug = encode_uri_component(&slug);
                        let path = format!("/api/plugins/kanban/boards/{enc_slug}");
                        if let Err(e) = http.delete_json(&ep, Some("default"), &path).await {
                            log_line("WARN", &format!("kanban board delete failed: {e}"));
                        }
                    }
                    fetch_kanban(&http, &ep_slot, &tx, "", false).await;
                });
            }
            AppCommand::DispatchKanban { board } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    if let Some(ep) = ep_slot.lock().await.clone() {
                        nudge_kanban_dispatcher(&http, &ep, &board).await;
                    }
                    fetch_kanban(&http, &ep_slot, &tx, &board, false).await;
                });
            }
            AppCommand::FetchKanbanTaskDetail { board, task_id } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    fetch_kanban_task_detail(&http, &ep_slot, &tx, &board, &task_id).await;
                });
            }
            AppCommand::AddKanbanComment {
                board,
                task_id,
                body,
            } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    if let Some(ep) = ep_slot.lock().await.clone() {
                        let enc_task = encode_uri_component(&task_id);
                        let path = kanban_path(
                            &format!("/api/plugins/kanban/tasks/{enc_task}/comments"),
                            &board,
                        );
                        if let Err(e) = http
                            .post_json(&ep, Some("default"), &path, json!({ "body": body }))
                            .await
                        {
                            log_line("WARN", &format!("kanban comment failed: {e}"));
                        }
                    }
                    fetch_kanban_task_detail(&http, &ep_slot, &tx, &board, &task_id).await;
                    fetch_kanban(&http, &ep_slot, &tx, &board, false).await;
                });
            }
            AppCommand::ReassignKanbanTask {
                board,
                task_id,
                profile,
            } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    if let Some(ep) = ep_slot.lock().await.clone() {
                        let enc_task = encode_uri_component(&task_id);
                        let path = kanban_path(
                            &format!("/api/plugins/kanban/tasks/{enc_task}/reassign"),
                            &board,
                        );
                        if let Err(e) = http
                            .post_json(
                                &ep,
                                Some("default"),
                                &path,
                                json!({ "profile": profile, "reclaim_first": true }),
                            )
                            .await
                        {
                            log_line("WARN", &format!("kanban reassign failed: {e}"));
                        } else {
                            nudge_kanban_dispatcher(&http, &ep, &board).await;
                        }
                    }
                    fetch_kanban_task_detail(&http, &ep_slot, &tx, &board, &task_id).await;
                    fetch_kanban(&http, &ep_slot, &tx, &board, false).await;
                });
            }
            AppCommand::ReclaimKanbanTask { board, task_id } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    if let Some(ep) = ep_slot.lock().await.clone() {
                        let enc_task = encode_uri_component(&task_id);
                        let path = kanban_path(
                            &format!("/api/plugins/kanban/tasks/{enc_task}/reclaim"),
                            &board,
                        );
                        if let Err(e) = http
                            .post_json(&ep, Some("default"), &path, json!({}))
                            .await
                        {
                            log_line("WARN", &format!("kanban reclaim failed: {e}"));
                        } else {
                            nudge_kanban_dispatcher(&http, &ep, &board).await;
                        }
                    }
                    fetch_kanban_task_detail(&http, &ep_slot, &tx, &board, &task_id).await;
                    fetch_kanban(&http, &ep_slot, &tx, &board, false).await;
                });
            }
            AppCommand::FetchCronBlueprints { profile } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let mut list = Vec::new();
                    if let Some(ep) = ep_slot.lock().await.clone()
                        && let Ok(val) = http
                            .get_json(&ep, Some(&profile), "/api/cron/blueprints")
                            .await
                    {
                        list = val
                            .as_array()
                            .or_else(|| val.get("blueprints").and_then(Value::as_array))
                            .cloned()
                            .unwrap_or_default();
                    }
                    if list.is_empty() {
                        list = vec![
                            json!({
                                "name": "Daily Brief",
                                "schedule": "0 9 * * *",
                                "prompt": "Summarize today's priorities, open tasks, and any overnight updates."
                            }),
                            json!({
                                "name": "Weekly Review",
                                "schedule": "0 16 * * 5",
                                "prompt": "Review completed work from this week, highlight blockers, and draft next week's plan."
                            }),
                            json!({
                                "name": "Repo Health Check",
                                "schedule": "0 8 * * 1-5",
                                "prompt": "Check git status, pending reviews, and failing checks; report anything needing attention."
                            }),
                            json!({
                                "name": "Inbox Triage",
                                "schedule": "*/60 * * * *",
                                "prompt": "Scan unread messages/inbox items and flag anything urgent or waiting on a reply."
                            }),
                        ];
                    }
                    let _ = tx.send(GatewayUiUpdate::CronBlueprints(list));
                });
            }
            AppCommand::FetchKanbanBoards => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let Some(ep) = ep_slot.lock().await.clone() else {
                        return;
                    };
                    if let Ok(val) = http
                        .get_json(&ep, Some("default"), "/api/plugins/kanban/boards")
                        .await
                    {
                        let boards = val
                            .as_array()
                            .or_else(|| val.get("boards").and_then(Value::as_array))
                            .cloned()
                            .unwrap_or_default();
                        let _ = tx.send(GatewayUiUpdate::KanbanBoards(boards));
                    }
                });
            }
            AppCommand::CreateKanbanBoard { name } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let Some(ep) = ep_slot.lock().await.clone() else {
                        return;
                    };
                    let slug = name
                        .trim()
                        .to_ascii_lowercase()
                        .chars()
                        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
                        .collect::<String>();
                    if let Err(e) = http
                        .post_json(
                            &ep,
                            Some("default"),
                            "/api/plugins/kanban/boards",
                            json!({ "name": name.trim(), "slug": slug }),
                        )
                        .await
                    {
                        log_line("WARN", &format!("kanban board create failed: {e}"));
                    }
                    if let Ok(val) = http
                        .get_json(&ep, Some("default"), "/api/plugins/kanban/boards")
                        .await
                    {
                        let boards = val
                            .as_array()
                            .or_else(|| val.get("boards").and_then(Value::as_array))
                            .cloned()
                            .unwrap_or_default();
                        let _ = tx.send(GatewayUiUpdate::KanbanBoards(boards));
                    }
                    fetch_kanban(&http, &ep_slot, &tx, &slug, false).await;
                });
            }
            AppCommand::UpdateKanbanTask {
                board,
                task_id,
                title,
                body: task_body,
                assignee,
                status,
                priority,
            } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    if let Some(ep) = ep_slot.lock().await.clone() {
                        let enc_task = encode_uri_component(&task_id);
                        let path =
                            kanban_path(&format!("/api/plugins/kanban/tasks/{enc_task}"), &board);
                        let mut body = serde_json::Map::new();
                        if let Some(t) = title {
                            body.insert("title".to_string(), Value::String(t));
                        }
                        if let Some(b) = task_body {
                            body.insert("body".to_string(), Value::String(b));
                        }
                        if let Some(st) = status {
                            body.insert("status".to_string(), Value::String(st));
                        }
                        if let Some(a) = assignee {
                            if a.trim().is_empty() {
                                body.insert("assignee".to_string(), Value::Null);
                            } else {
                                body.insert("assignee".to_string(), Value::String(a));
                            }
                        }
                        if let Some(pr) = priority {
                            body.insert("priority".to_string(), json!(pr));
                        }
                        if let Err(e) = http
                            .patch_json(&ep, Some("default"), &path, Value::Object(body))
                            .await
                        {
                            log_line("WARN", &format!("kanban update failed: {e}"));
                        } else {
                            nudge_kanban_dispatcher(&http, &ep, &board).await;
                        }
                    }
                    fetch_kanban_task_detail(&http, &ep_slot, &tx, &board, &task_id).await;
                    fetch_kanban(&http, &ep_slot, &tx, &board, false).await;
                });
            }
            AppCommand::FetchSkillsHub { profile } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let Some(ep) = ep_slot.lock().await.clone() else {
                        return;
                    };
                    let (off, upd) = tokio::join!(
                        http.get_json(&ep, Some(&profile), "/api/skills/hub/official"),
                        http.get_json(&ep, Some(&profile), "/api/skills/hub/updates"),
                    );
                    let official = off
                        .ok()
                        .and_then(|v| v.get("skills").and_then(Value::as_array).cloned())
                        .unwrap_or_default();
                    let updates = upd
                        .ok()
                        .and_then(|v| v.get("updates").and_then(Value::as_array).cloned())
                        .unwrap_or_default();
                    let _ = tx.send(GatewayUiUpdate::SkillsHubLoaded { official, updates });
                });
            }
            AppCommand::SearchSkillsHub { profile, query } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let Some(ep) = ep_slot.lock().await.clone() else {
                        return;
                    };
                    let path = format!(
                        "/api/skills/hub/search?q={}&source=all&limit=20",
                        encode_uri_component(&query)
                    );
                    match http.get_json(&ep, Some(&profile), &path).await {
                        Ok(val) => {
                            let items = val
                                .get("results")
                                .or_else(|| val.get("skills"))
                                .and_then(Value::as_array)
                                .cloned()
                                .unwrap_or_default();
                            let _ = tx.send(GatewayUiUpdate::SkillsHubSearchResults { items });
                        }
                        Err(e) => {
                            let _ = tx.send(GatewayUiUpdate::SkillsHubNotice(format!(
                                "Search failed: {e}"
                            )));
                        }
                    }
                });
            }
            AppCommand::PreviewSkillHub {
                profile,
                identifier,
            } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let Some(ep) = ep_slot.lock().await.clone() else {
                        return;
                    };
                    let path = format!(
                        "/api/skills/hub/preview?identifier={}",
                        encode_uri_component(&identifier)
                    );
                    match http.get_json(&ep, Some(&profile), &path).await {
                        Ok(val) => {
                            let content = val
                                .get("content")
                                .or_else(|| val.get("preview"))
                                .or_else(|| val.get("markdown"))
                                .and_then(Value::as_str)
                                .map(ToString::to_string)
                                .unwrap_or_else(|| {
                                    serde_json::to_string_pretty(&val).unwrap_or_default()
                                });
                            let _ = tx.send(GatewayUiUpdate::SkillPreviewLoaded {
                                id: identifier,
                                content,
                            });
                        }
                        Err(e) => {
                            let _ = tx.send(GatewayUiUpdate::SkillsHubNotice(format!(
                                "Preview failed: {e}"
                            )));
                        }
                    }
                });
            }
            AppCommand::ScanSkillHub {
                profile,
                identifier,
            } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let Some(ep) = ep_slot.lock().await.clone() else {
                        return;
                    };
                    let path = format!(
                        "/api/skills/hub/scan?identifier={}",
                        encode_uri_component(&identifier)
                    );
                    match http.get_json(&ep, Some(&profile), &path).await {
                        Ok(val) => {
                            let summary = val
                                .get("summary")
                                .or_else(|| val.get("verdict"))
                                .and_then(Value::as_str)
                                .map(ToString::to_string)
                                .unwrap_or_else(|| val.to_string());
                            let _ = tx.send(GatewayUiUpdate::SkillScanLoaded {
                                id: identifier,
                                summary,
                            });
                        }
                        Err(e) => {
                            let _ = tx.send(GatewayUiUpdate::SkillsHubNotice(format!(
                                "Scan failed: {e}"
                            )));
                        }
                    }
                });
            }
            AppCommand::FetchSkillContent { profile, name } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let Some(ep) = ep_slot.lock().await.clone() else {
                        return;
                    };
                    let path = format!(
                        "/api/skills/content?name={}",
                        encode_uri_component(&name)
                    );
                    match http.get_json(&ep, Some(&profile), &path).await {
                        Ok(val) => {
                            let content = val
                                .get("content")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string();
                            let _ = tx.send(GatewayUiUpdate::SkillPreviewLoaded {
                                id: name,
                                content,
                            });
                        }
                        Err(e) => {
                            let _ = tx.send(GatewayUiUpdate::SkillsHubNotice(format!(
                                "Could not load skill: {e}"
                            )));
                        }
                    }
                });
            }
            AppCommand::SetSkillLocked {
                profile,
                name,
                locked,
            } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let cl = client.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let Some(ep) = ep_slot.lock().await.clone() else {
                        return;
                    };
                    match http
                        .request_json(
                            &ep,
                            Some(&profile),
                            reqwest::Method::PUT,
                            "/api/skills/lock",
                            Some(json!({ "name": name, "locked": locked })),
                        )
                        .await
                    {
                        Ok(_) => {
                            let _ = tx.send(GatewayUiUpdate::SkillsNotice(format!(
                                "{} skill {name}.",
                                if locked { "Locked" } else { "Unlocked" }
                            )));
                            fetch_skills(&cl, &http, &ep_slot, &profile, &tx).await;
                        }
                        Err(e) => {
                            let _ = tx.send(GatewayUiUpdate::SkillsNotice(format!(
                                "Lock toggle failed: {e}"
                            )));
                        }
                    }
                });
            }
            AppCommand::InstallSkillHub {
                profile,
                identifier,
            } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let cl = client.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let Some(ep) = ep_slot.lock().await.clone() else {
                        return;
                    };
                    let msg = match http
                        .post_json(
                            &ep,
                            Some(&profile),
                            "/api/skills/hub/install",
                            json!({ "identifier": identifier }),
                        )
                        .await
                    {
                        Ok(_) => format!("Install started for {identifier}."),
                        Err(e) => format!("Install failed: {e}"),
                    };
                    let _ = tx.send(GatewayUiUpdate::SkillsHubNotice(msg));
                    fetch_skills(&cl, &http, &ep_slot, &profile, &tx).await;
                });
            }
            AppCommand::UninstallSkillHub { profile, name } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let cl = client.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let Some(ep) = ep_slot.lock().await.clone() else {
                        return;
                    };
                    let msg = match http
                        .post_json(
                            &ep,
                            Some(&profile),
                            "/api/skills/hub/uninstall",
                            json!({ "name": name }),
                        )
                        .await
                    {
                        Ok(_) => format!("Uninstalled {name}."),
                        Err(e) => format!("Uninstall failed: {e}"),
                    };
                    let _ = tx.send(GatewayUiUpdate::SkillsHubNotice(msg));
                    fetch_skills(&cl, &http, &ep_slot, &profile, &tx).await;
                });
            }
            AppCommand::UpdateSkillsHub { profile } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let Some(ep) = ep_slot.lock().await.clone() else {
                        return;
                    };
                    let msg = match http
                        .post_json(&ep, Some(&profile), "/api/skills/hub/update", json!({}))
                        .await
                    {
                        Ok(_) => "Skill updates triggered.".to_string(),
                        Err(e) => format!("Update failed: {e}"),
                    };
                    let _ = tx.send(GatewayUiUpdate::SkillsHubNotice(msg));
                });
            }
            AppCommand::FetchOAuthProviders { profile } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let Some(ep) = ep_slot.lock().await.clone() else {
                        return;
                    };
                    if let Ok(val) = http.get_json(&ep, Some(&profile), "/api/providers/oauth").await {
                        let list = val
                            .get("providers")
                            .and_then(Value::as_array)
                            .cloned()
                            .or_else(|| val.as_array().cloned())
                            .unwrap_or_default();
                        let _ = tx.send(GatewayUiUpdate::OAuthProvidersLoaded(list));
                    }
                });
            }
            AppCommand::StartOAuthLogin {
                profile,
                provider_id,
            } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let Some(ep) = ep_slot.lock().await.clone() else {
                        return;
                    };
                    let enc = encode_uri_component(&provider_id);
                    let path = format!("/api/providers/oauth/{enc}/start");
                    match http.post_json(&ep, Some(&profile), &path, json!({})).await {
                        Ok(val) => {
                            let sid = val
                                .get("session_id")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string();
                            let auth_url = val
                                .get("authorization_url")
                                .or_else(|| val.get("verification_uri_complete"))
                                .or_else(|| val.get("verification_uri"))
                                .and_then(Value::as_str)
                                .map(ToString::to_string);
                            let user_code = val
                                .get("user_code")
                                .and_then(Value::as_str)
                                .map(ToString::to_string);
                            if let Some(url) = &auth_url {
                                let _ = hermes_host::open_external_url(url);
                            }
                            let _ = tx.send(GatewayUiUpdate::OAuthFlowStarted {
                                provider_id: provider_id.clone(),
                                session_id: sid.clone(),
                                auth_url,
                                user_code,
                            });
                            if !sid.is_empty() {
                                let poll_path = format!(
                                    "/api/providers/oauth/{enc}/poll/{}?wait=15",
                                    encode_uri_component(&sid)
                                );
                                for _ in 0..6 {
                                    if let Ok(pv) = http.get_json(&ep, Some(&profile), &poll_path).await {
                                        let st = pv.get("status").and_then(Value::as_str).unwrap_or("");
                                        if st == "complete" || st == "completed" || st == "approved" {
                                            let _ = tx.send(GatewayUiUpdate::OAuthNotice(format!(
                                                "Signed in to {provider_id}."
                                            )));
                                            if let Ok(list_val) = http
                                                .get_json(&ep, Some(&profile), "/api/providers/oauth")
                                                .await
                                            {
                                                let list = list_val
                                                    .get("providers")
                                                    .and_then(Value::as_array)
                                                    .cloned()
                                                    .unwrap_or_default();
                                                let _ = tx.send(GatewayUiUpdate::OAuthProvidersLoaded(list));
                                            }
                                            break;
                                        }
                                        if st == "error" || st == "denied" || st == "expired" {
                                            let _ = tx.send(GatewayUiUpdate::OAuthNotice(format!(
                                                "OAuth ended: {st}"
                                            )));
                                            break;
                                        }
                                    } else {
                                        break;
                                    }
                                }
                            }
                        }
                        Err(e) => {
                            let _ = tx.send(GatewayUiUpdate::OAuthNotice(format!(
                                "OAuth start failed: {e}"
                            )));
                        }
                    }
                });
            }
            AppCommand::SubmitOAuthCode {
                profile,
                provider_id,
                session_id,
                code,
            } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let Some(ep) = ep_slot.lock().await.clone() else {
                        return;
                    };
                    let path = format!(
                        "/api/providers/oauth/{}/submit",
                        encode_uri_component(&provider_id)
                    );
                    let msg = match http
                        .post_json(
                            &ep,
                            Some(&profile),
                            &path,
                            json!({ "session_id": session_id, "code": code }),
                        )
                        .await
                    {
                        Ok(_) => format!("Submitted code for {provider_id}."),
                        Err(e) => format!("Code submit failed: {e}"),
                    };
                    let _ = tx.send(GatewayUiUpdate::OAuthNotice(msg));
                });
            }
            AppCommand::DisconnectOAuth {
                profile,
                provider_id,
            } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let Some(ep) = ep_slot.lock().await.clone() else {
                        return;
                    };
                    let path = format!(
                        "/api/providers/oauth/{}",
                        encode_uri_component(&provider_id)
                    );
                    let msg = match http
                        .request_json(&ep, Some(&profile), reqwest::Method::DELETE, &path, None)
                        .await
                    {
                        Ok(_) => format!("Disconnected {provider_id}."),
                        Err(e) => format!("Disconnect failed: {e}"),
                    };
                    let _ = tx.send(GatewayUiUpdate::OAuthNotice(msg));
                    if let Ok(val) = http.get_json(&ep, Some(&profile), "/api/providers/oauth").await {
                        let list = val
                            .get("providers")
                            .and_then(Value::as_array)
                            .cloned()
                            .unwrap_or_default();
                        let _ = tx.send(GatewayUiUpdate::OAuthProvidersLoaded(list));
                    }
                });
            }
            AppCommand::RefreshProviderAuth { profile, provider } => {
                let cl = client.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let params = hermes_protocol::ProviderAuthRefreshParams {
                        provider: provider.clone(),
                        profile: Some(profile),
                    };
                    let msg = match cl
                        .call_typed_raw("provider.auth.refresh", &params, 15_000)
                        .await
                    {
                        Ok(_) => format!("Refreshed auth for {provider}."),
                        Err(e) => format!("Refresh failed: {e}"),
                    };
                    let _ = tx.send(GatewayUiUpdate::OAuthNotice(msg));
                });
            }
            AppCommand::StartMcpOAuth {
                profile,
                server_name,
            } => {
                let cl = client.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let params = json!({ "profile": profile, "server_name": server_name, "name": server_name });
                    match cl
                        .call_typed_raw("mcp.servers.oauth.start", &params, 30_000)
                        .await
                    {
                        Ok(val) => {
                            if let Some(url) = val.get("authorization_url").and_then(Value::as_str) {
                                let _ = hermes_host::open_external_url(url);
                            }
                            let flow_id = val.get("flow_id").and_then(Value::as_str).unwrap_or("");
                            let _ = tx.send(GatewayUiUpdate::McpOAuthNotice(format!(
                                "Started OAuth for {server_name}{}",
                                if flow_id.is_empty() {
                                    ".".to_string()
                                } else {
                                    format!(" (flow {flow_id}).")
                                }
                            )));
                        }
                        Err(e) => {
                            let _ = tx.send(GatewayUiUpdate::McpOAuthNotice(format!(
                                "MCP OAuth failed for {server_name}: {e}"
                            )));
                        }
                    }
                });
            }
        other => return Some(other),
    }
    None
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

fn kanban_path_with_params(base: &str, board: &str, extra: &[(&str, &str)]) -> String {
    let mut params = Vec::new();
    if !board.trim().is_empty() {
        params.push(format!("board={}", encode_uri_component(board.trim())));
    }
    for (k, v) in extra {
        params.push(format!(
            "{}={}",
            encode_uri_component(k),
            encode_uri_component(v)
        ));
    }
    if params.is_empty() {
        base.to_string()
    } else {
        format!("{base}?{}", params.join("&"))
    }
}

fn kanban_path(base: &str, board: &str) -> String {
    kanban_path_with_params(base, board, &[])
}

async fn nudge_kanban_dispatcher(
    http: &GatewayHttpClient,
    ep: &GatewayEndpoint,
    board: &str,
) {
    let path = kanban_path("/api/plugins/kanban/dispatch", board);
    if let Err(e) = http.post_json(ep, Some("default"), &path, json!({})).await {
        log_line("WARN", &format!("kanban dispatch nudge failed: {e}"));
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
    include_archived: bool,
) {
    let Some(ep) = ep_slot.lock().await.clone() else {
        let _ = ui_tx.send(GatewayUiUpdate::KanbanData {
            board: None,
            boards: Vec::new(),
            error: Some("Kanban requires a local gateway connection.".to_string()),
        });
        return;
    };
    let extra: &[(&str, &str)] = if include_archived {
        &[("include_archived", "true")]
    } else {
        &[]
    };
    let board_path = kanban_path_with_params("/api/plugins/kanban/board", board, extra);
    let (boards_res, board_res) = tokio::join!(
        http.get_json(&ep, Some("default"), "/api/plugins/kanban/boards"),
        http.get_json(&ep, Some("default"), &board_path),
    );
    let boards = boards_res
        .ok()
        .and_then(|v| v.get("boards").and_then(Value::as_array).cloned())
        .unwrap_or_default();
    match board_res {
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

async fn fetch_kanban_task_detail(
    http: &GatewayHttpClient,
    ep_slot: &Arc<tokio::sync::Mutex<Option<GatewayEndpoint>>>,
    ui_tx: &mpsc::UnboundedSender<GatewayUiUpdate>,
    board: &str,
    task_id: &str,
) {
    let Some(ep) = ep_slot.lock().await.clone() else {
        let _ = ui_tx.send(GatewayUiUpdate::KanbanTaskDetail {
            task_id: task_id.to_string(),
            detail: None,
            log: None,
            error: Some("Kanban requires a local gateway connection.".to_string()),
        });
        return;
    };
    let enc_task = encode_uri_component(task_id);
    let detail_path = kanban_path(&format!("/api/plugins/kanban/tasks/{enc_task}"), board);
    let log_path = kanban_path_with_params(
        &format!("/api/plugins/kanban/tasks/{enc_task}/log"),
        board,
        &[("tail", "16384")],
    );
    let (detail_res, log_res) = tokio::join!(
        http.get_json(&ep, Some("default"), &detail_path),
        http.get_json(&ep, Some("default"), &log_path),
    );
    match detail_res {
        Ok(detail) => {
            let _ = ui_tx.send(GatewayUiUpdate::KanbanTaskDetail {
                task_id: task_id.to_string(),
                detail: Some(detail),
                log: log_res.ok(),
                error: None,
            });
        }
        Err(e) => {
            let _ = ui_tx.send(GatewayUiUpdate::KanbanTaskDetail {
                task_id: task_id.to_string(),
                detail: None,
                log: None,
                error: Some(format!("Failed to load task: {e}")),
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kanban_path_encodes_query_special_chars() {
        assert_eq!(
            kanban_path("/api/plugins/kanban/board", "  "),
            "/api/plugins/kanban/board"
        );
        assert_eq!(
            kanban_path("/api/plugins/kanban/board", "ops & bugs #1?"),
            "/api/plugins/kanban/board?board=ops%20%26%20bugs%20%231%3F"
        );
        assert_eq!(
            kanban_path_with_params(
                "/api/plugins/kanban/tasks/t1/log",
                "main",
                &[("tail", "16384")]
            ),
            "/api/plugins/kanban/tasks/t1/log?board=main&tail=16384"
        );
    }
}

