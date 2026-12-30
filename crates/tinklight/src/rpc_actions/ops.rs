use std::sync::Arc;

use hermes_gateway::{GatewayHttpClient, GatewayWsClient, GatewayWsError};
use hermes_protocol::GatewayEndpoint;
use hermes_ui::{AppCommand, GatewayUiUpdate};
use serde_json::{Value, json};
use tokio::sync::mpsc;

use super::RpcCtx;
use super::chat::fetch_sessions;

pub(super) async fn try_dispatch(cmd: AppCommand, ctx: &RpcCtx<'_>) -> Option<AppCommand> {
    let client = ctx.client;
    let http_client = ctx.http_client;
    let active_endpoint = ctx.active_endpoint;
    let ui_tx = ctx.ui_tx;
    match cmd {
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
                            Ok(text) => {
                                let write_path = dest_path.clone();
                                match tokio::task::spawn_blocking(move || {
                                    std::fs::write(&write_path, text)
                                })
                                .await
                                {
                                    Ok(Ok(_)) => format!("Exported session to {dest_path}."),
                                    Ok(Err(e)) => format!("Failed writing export file: {e}"),
                                    Err(e) => format!("Export write task failed: {e}"),
                                }
                            }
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
                    let read_path = source_path.clone();
                    let raw = match tokio::task::spawn_blocking(move || {
                        std::fs::read_to_string(&read_path)
                    })
                    .await
                    {
                        Ok(Ok(s)) => s,
                        Ok(Err(e)) => {
                            let _ = tx.send(GatewayUiUpdate::BackupTransferNotice(format!(
                                "Failed reading import file: {e}"
                            )));
                            return;
                        }
                        Err(e) => {
                            let _ = tx.send(GatewayUiUpdate::BackupTransferNotice(format!(
                                "Import read task failed: {e}"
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
                    match cl
                        .call_raw(
                            "inbox.read",
                            build_inbox_read_params(&profile, &session_id, unread),
                            10_000,
                        )
                        .await
                    {
                        Ok(_) => {
                            let _ = tx.send(GatewayUiUpdate::ClearOpsNotice);
                        }
                        Err(e) => {
                            let _ = tx.send(GatewayUiUpdate::OpsNotice(format!(
                                "Could not update inbox item: {e}"
                            )));
                        }
                    }
                    fetch_inbox(&cl, &profile, &tx).await;
                    fetch_sessions(&cl, &profile, &tx).await;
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
            AppCommand::FetchMemoryLearning { profile } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let Some(ep) = ep_slot.lock().await.clone() else {
                        return;
                    };
                    let (mem, cur, graph) = tokio::join!(
                        http.get_json(&ep, Some(&profile), "/api/memory"),
                        http.get_json(&ep, Some(&profile), "/api/curator"),
                        http.get_json(&ep, Some(&profile), "/api/learning/graph"),
                    );
                    let _ = tx.send(GatewayUiUpdate::MemoryLearningLoaded {
                        memory: mem.ok(),
                        curator: cur.ok(),
                        graph: graph.ok(),
                    });
                });
            }
            AppCommand::ResetMemory { profile, target } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let Some(ep) = ep_slot.lock().await.clone() else {
                        return;
                    };
                    let msg = match http
                        .post_json(&ep, Some(&profile), "/api/memory/reset", json!({ "target": target }))
                        .await
                    {
                        Ok(_) => format!("Reset memory ({target})."),
                        Err(e) => format!("Memory reset failed: {e}"),
                    };
                    let _ = tx.send(GatewayUiUpdate::MemoryNotice(msg));
                    let mem = http.get_json(&ep, Some(&profile), "/api/memory").await.ok();
                    let cur = http.get_json(&ep, Some(&profile), "/api/curator").await.ok();
                    let graph = http
                        .get_json(&ep, Some(&profile), "/api/learning/graph")
                        .await
                        .ok();
                    let _ = tx.send(GatewayUiUpdate::MemoryLearningLoaded {
                        memory: mem,
                        curator: cur,
                        graph,
                    });
                });
            }
            AppCommand::SetCuratorPaused { profile, paused } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let Some(ep) = ep_slot.lock().await.clone() else {
                        return;
                    };
                    let _ = http
                        .request_json(
                            &ep,
                            Some(&profile),
                            reqwest::Method::PUT,
                            "/api/curator/paused",
                            Some(json!({ "paused": paused })),
                        )
                        .await;
                    let cur = http.get_json(&ep, Some(&profile), "/api/curator").await.ok();
                    let mem = http.get_json(&ep, Some(&profile), "/api/memory").await.ok();
                    let graph = http
                        .get_json(&ep, Some(&profile), "/api/learning/graph")
                        .await
                        .ok();
                    let _ = tx.send(GatewayUiUpdate::MemoryLearningLoaded {
                        memory: mem,
                        curator: cur,
                        graph,
                    });
                });
            }
            AppCommand::RunCuratorNow { profile } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let Some(ep) = ep_slot.lock().await.clone() else {
                        return;
                    };
                    let msg = match http
                        .post_json(&ep, Some(&profile), "/api/curator/run", json!({}))
                        .await
                    {
                        Ok(_) => "Curator run triggered.".to_string(),
                        Err(e) => format!("Curator run failed: {e}"),
                    };
                    let _ = tx.send(GatewayUiUpdate::MemoryNotice(msg));
                });
            }
            AppCommand::FetchLearningNode { profile, id } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let Some(ep) = ep_slot.lock().await.clone() else {
                        return;
                    };
                    let path = format!(
                        "/api/learning/node?id={}",
                        hermes_gateway::encode_uri_component(&id)
                    );
                    if let Ok(val) = http.get_json(&ep, Some(&profile), &path).await {
                        let label = val
                            .get("label")
                            .and_then(Value::as_str)
                            .unwrap_or(&id)
                            .to_string();
                        let content = val
                            .get("content")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string();
                        let _ = tx.send(GatewayUiUpdate::LearningNodeLoaded { id, label, content });
                    }
                });
            }
            AppCommand::SaveLearningNode {
                profile,
                id,
                content,
            } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let Some(ep) = ep_slot.lock().await.clone() else {
                        return;
                    };
                    let msg = match http
                        .request_json(
                            &ep,
                            Some(&profile),
                            reqwest::Method::PUT,
                            "/api/learning/node",
                            Some(json!({ "id": id, "content": content })),
                        )
                        .await
                    {
                        Ok(_) => format!("Saved node {id}."),
                        Err(e) => format!("Failed to save node: {e}"),
                    };
                    let _ = tx.send(GatewayUiUpdate::MemoryNotice(msg));
                });
            }
            AppCommand::DeleteLearningNode { profile, id } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let Some(ep) = ep_slot.lock().await.clone() else {
                        return;
                    };
                    let msg = match http
                        .request_json(
                            &ep,
                            Some(&profile),
                            reqwest::Method::DELETE,
                            "/api/learning/node",
                            Some(json!({ "id": id })),
                        )
                        .await
                    {
                        Ok(_) => format!("Deleted node {id}."),
                        Err(e) => format!("Failed to delete node: {e}"),
                    };
                    let _ = tx.send(GatewayUiUpdate::MemoryNotice(msg));
                    let graph = http
                        .get_json(&ep, Some(&profile), "/api/learning/graph")
                        .await
                        .ok();
                    let mem = http.get_json(&ep, Some(&profile), "/api/memory").await.ok();
                    let cur = http.get_json(&ep, Some(&profile), "/api/curator").await.ok();
                    let _ = tx.send(GatewayUiUpdate::MemoryLearningLoaded {
                        memory: mem,
                        curator: cur,
                        graph,
                    });
                });
            }
            AppCommand::ListRemoteFs { profile, path } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let Some(ep) = ep_slot.lock().await.clone() else {
                        let _ = tx.send(GatewayUiUpdate::RemoteFsList {
                            path,
                            entries: Vec::new(),
                            error: Some("Not connected to gateway.".to_string()),
                        });
                        return;
                    };
                    let enc = hermes_gateway::encode_uri_component(&path);
                    let res = match http
                        .get_json(&ep, Some(&profile), &format!("/api/fs/list?path={enc}"))
                        .await
                    {
                        Ok(v) => Ok(v),
                        Err(_) => {
                            http.get_json(&ep, Some(&profile), &format!("/api/files?path={enc}"))
                                .await
                        }
                    };
                    match res {
                        Ok(val) => {
                            let entries = val
                                .as_array()
                                .or_else(|| val.get("entries").and_then(Value::as_array))
                                .or_else(|| val.get("files").and_then(Value::as_array))
                                .cloned()
                                .unwrap_or_default();
                            let _ = tx.send(GatewayUiUpdate::RemoteFsList {
                                path,
                                entries,
                                error: None,
                            });
                        }
                        Err(e) => {
                            let _ = tx.send(GatewayUiUpdate::RemoteFsList {
                                path,
                                entries: Vec::new(),
                                error: Some(format!("Remote fs unavailable: {e}")),
                            });
                        }
                    }
                });
            }
            AppCommand::ReadRemoteFile { profile, path } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let Some(ep) = ep_slot.lock().await.clone() else {
                        return;
                    };
                    let enc = hermes_gateway::encode_uri_component(&path);
                    match http
                        .get_json(&ep, Some(&profile), &format!("/api/fs/read?path={enc}"))
                        .await
                    {
                        Ok(val) => {
                            let content = val
                                .get("content")
                                .or_else(|| val.get("text"))
                                .and_then(Value::as_str)
                                .map(ToString::to_string)
                                .or_else(|| serde_json::to_string_pretty(&val).ok());
                            let _ = tx.send(GatewayUiUpdate::RemoteFileContent {
                                path,
                                content,
                                error: None,
                            });
                        }
                        Err(e) => {
                            let _ = tx.send(GatewayUiUpdate::RemoteFileContent {
                                path,
                                content: None,
                                error: Some(format!("Remote read failed: {e}")),
                            });
                        }
                    }
                });
            }
            AppCommand::WriteRemoteFile {
                profile,
                path,
                content,
            } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let Some(ep) = ep_slot.lock().await.clone() else {
                        return;
                    };
                    let msg = match http
                        .put_json(
                            &ep,
                            Some(&profile),
                            "/api/fs/write",
                            json!({ "path": path, "content": content }),
                        )
                        .await
                    {
                        Ok(_) => format!("Saved remote file {path}"),
                        Err(e) => format!("Remote save failed: {e}"),
                    };
                    let _ = tx.send(GatewayUiUpdate::RemoteFsNotice(msg));
                });
            }
            AppCommand::CreateRemoteFsEntry {
                profile,
                path,
                is_dir,
            } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let Some(ep) = ep_slot.lock().await.clone() else {
                        return;
                    };
                    let res = if is_dir {
                        http.post_json(
                            &ep,
                            Some(&profile),
                            "/api/fs/mkdir",
                            json!({ "path": path }),
                        )
                        .await
                    } else {
                        http.put_json(
                            &ep,
                            Some(&profile),
                            "/api/fs/write",
                            json!({ "path": path, "content": "" }),
                        )
                        .await
                    };
                    let msg = match res {
                        Ok(_) => format!("Created {path}"),
                        Err(e) => format!("Create failed: {e}"),
                    };
                    let _ = tx.send(GatewayUiUpdate::RemoteFsNotice(msg));
                });
            }
            AppCommand::DeleteRemoteFsEntry { profile, path } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let Some(ep) = ep_slot.lock().await.clone() else {
                        return;
                    };
                    let enc = hermes_gateway::encode_uri_component(&path);
                    let msg = match http
                        .delete_json(&ep, Some(&profile), &format!("/api/fs/entry?path={enc}"))
                        .await
                    {
                        Ok(_) => format!("Deleted {path}"),
                        Err(e) => format!("Delete failed: {e}"),
                    };
                    let _ = tx.send(GatewayUiUpdate::RemoteFsNotice(msg));
                });
            }
            AppCommand::RunOpsDoctor { profile } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let Some(ep) = ep_slot.lock().await.clone() else {
                        let _ = tx.send(GatewayUiUpdate::OpsDiagnosticResult {
                            kind: "Doctor".to_string(),
                            output: "Not connected to gateway.".to_string(),
                            ok: false,
                        });
                        return;
                    };
                    let res = match http
                        .post_json(&ep, Some(&profile), "/api/ops/doctor", json!({}))
                        .await
                    {
                        Ok(v) => Ok(v),
                        Err(_) => http.get_json(&ep, Some(&profile), "/api/ops/doctor").await,
                    };
                    let (output, ok) = format_diag_result(res);
                    let _ = tx.send(GatewayUiUpdate::OpsDiagnosticResult {
                        kind: "Doctor".to_string(),
                        output,
                        ok,
                    });
                });
            }
            AppCommand::RunSecurityAudit { profile } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let Some(ep) = ep_slot.lock().await.clone() else {
                        let _ = tx.send(GatewayUiUpdate::OpsDiagnosticResult {
                            kind: "Security Audit".to_string(),
                            output: "Not connected to gateway.".to_string(),
                            ok: false,
                        });
                        return;
                    };
                    let res = match http
                        .post_json(&ep, Some(&profile), "/api/ops/security-audit", json!({}))
                        .await
                    {
                        Ok(v) => Ok(v),
                        Err(_) => {
                            http.get_json(&ep, Some(&profile), "/api/ops/security-audit")
                                .await
                        }
                    };
                    let (output, ok) = format_diag_result(res);
                    let _ = tx.send(GatewayUiUpdate::OpsDiagnosticResult {
                        kind: "Security Audit".to_string(),
                        output,
                        ok,
                    });
                });
            }
            AppCommand::GenerateDebugShare { profile } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let Some(ep) = ep_slot.lock().await.clone() else {
                        let _ = tx.send(GatewayUiUpdate::OpsDiagnosticResult {
                            kind: "Debug Bundle".to_string(),
                            output: "Not connected to gateway.".to_string(),
                            ok: false,
                        });
                        return;
                    };
                    let res = http
                        .post_json(&ep, Some(&profile), "/api/ops/debug-share", json!({}))
                        .await;
                    let (output, ok) = format_diag_result(res);
                    let _ = tx.send(GatewayUiUpdate::OpsDiagnosticResult {
                        kind: "Debug Bundle".to_string(),
                        output,
                        ok,
                    });
                });
            }
            AppCommand::FetchBackupArchives { profile } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let Some(ep) = ep_slot.lock().await.clone() else {
                        return;
                    };
                    let res = match http
                        .get_json(&ep, Some(&profile), "/api/ops/transfer/backups")
                        .await
                    {
                        Ok(v) => Ok(v),
                        Err(_) => {
                            http.get_json(&ep, Some(&profile), "/api/ops/transfer/list")
                                .await
                        }
                    };
                    let archives = res
                        .ok()
                        .and_then(|v| {
                            v.as_array()
                                .or_else(|| v.get("archives").and_then(Value::as_array))
                                .or_else(|| v.get("backups").and_then(Value::as_array))
                                .cloned()
                        })
                        .unwrap_or_default();
                    let _ = tx.send(GatewayUiUpdate::BackupArchives(archives));
                });
            }
            AppCommand::RestoreProfileBackup { profile, archive } => {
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
                            "/api/ops/transfer/restore",
                            json!({ "archive": archive, "profile": profile }),
                        )
                        .await
                    {
                        Ok(_) => format!("Restored backup: {archive}"),
                        Err(e) => format!("Restore failed: {e}"),
                    };
                    let _ = tx.send(GatewayUiUpdate::BackupTransferNotice(msg));
                });
            }
            AppCommand::FetchOnboardingState { profile } => {
                let cl = client.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let data = cl
                        .call_raw("onboarding.state", json!({ "profile": profile }), 10_000)
                        .await
                        .ok();
                    let _ = tx.send(GatewayUiUpdate::OnboardingStateData(data));
                });
            }
            AppCommand::StartOnboarding { profile } => {
                let cl = client.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let _ = cl
                        .call_raw("onboarding.start", json!({ "profile": profile }), 10_000)
                        .await;
                    let data = cl
                        .call_raw("onboarding.state", json!({ "profile": profile }), 10_000)
                        .await
                        .ok();
                    let _ = tx.send(GatewayUiUpdate::OnboardingStateData(data));
                });
            }
            AppCommand::SkipOnboarding { profile } => {
                let cl = client.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let _ = cl
                        .call_raw("onboarding.skip", json!({ "profile": profile }), 10_000)
                        .await;
                    let data = cl
                        .call_raw("onboarding.state", json!({ "profile": profile }), 10_000)
                        .await
                        .ok();
                    let _ = tx.send(GatewayUiUpdate::OnboardingStateData(data));
                });
            }
            AppCommand::FetchUpdateStatus { profile } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let Some(ep) = ep_slot.lock().await.clone() else {
                        return;
                    };
                    let data = match http
                        .get_json(&ep, Some(&profile), "/api/hermes/update/status")
                        .await
                    {
                        Ok(v) => Some(v),
                        Err(_) => http
                            .get_json(&ep, Some(&profile), "/api/update/status")
                            .await
                            .ok(),
                    };
                    let _ = tx.send(GatewayUiUpdate::UpdateStatusData { data, notice: None });
                });
            }
            AppCommand::CheckForUpdates { profile } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let Some(ep) = ep_slot.lock().await.clone() else {
                        return;
                    };
                    let res = match http
                        .post_json(&ep, Some(&profile), "/api/hermes/update/check", json!({}))
                        .await
                    {
                        Ok(v) => Ok(v),
                        Err(_) => http
                            .get_json(&ep, Some(&profile), "/api/hermes/update/status")
                            .await,
                    };
                    match res {
                        Ok(v) => {
                            let avail = v
                                .get("update_available")
                                .and_then(Value::as_bool)
                                .unwrap_or(false);
                            let notice = if avail {
                                "Update available.".to_string()
                            } else {
                                "Up to date.".to_string()
                            };
                            let _ = tx.send(GatewayUiUpdate::UpdateStatusData {
                                data: Some(v),
                                notice: Some(notice),
                            });
                        }
                        Err(e) => {
                            let _ = tx.send(GatewayUiUpdate::UpdateStatusData {
                                data: None,
                                notice: Some(format!("Update check failed: {e}")),
                            });
                        }
                    }
                });
            }
            AppCommand::ApplyUpdate { profile } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let Some(ep) = ep_slot.lock().await.clone() else {
                        return;
                    };
                    let notice = match http
                        .post_json(&ep, Some(&profile), "/api/hermes/update/apply", json!({}))
                        .await
                    {
                        Ok(_) => "Update triggered. Restart Hermes once finished.".to_string(),
                        Err(e) => format!("Update apply failed: {e}"),
                    };
                    let _ = tx.send(GatewayUiUpdate::UpdateStatusData {
                        data: None,
                        notice: Some(notice),
                    });
                });
            }
            AppCommand::FetchWebappAccess { profile } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let Some(ep) = ep_slot.lock().await.clone() else {
                        return;
                    };
                    let data = http
                        .get_json(&ep, Some(&profile), "/api/webapp-access/status")
                        .await
                        .ok();
                    let _ = tx.send(GatewayUiUpdate::WebappAccessData { data, notice: None });
                });
            }
            AppCommand::SetWebappAccessEnabled { profile, enabled } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let Some(ep) = ep_slot.lock().await.clone() else {
                        return;
                    };
                    let path = if enabled {
                        "/api/webapp-access/enable"
                    } else {
                        "/api/webapp-access/disable"
                    };
                    let notice = match http.post_json(&ep, Some(&profile), path, json!({})).await {
                        Ok(_) => {
                            if enabled {
                                "Web access enabled.".to_string()
                            } else {
                                "Web access disabled.".to_string()
                            }
                        }
                        Err(e) => format!("Web access toggle failed: {e}"),
                    };
                    let data = http
                        .get_json(&ep, Some(&profile), "/api/webapp-access/status")
                        .await
                        .ok();
                    let _ = tx.send(GatewayUiUpdate::WebappAccessData {
                        data,
                        notice: Some(notice),
                    });
                });
            }
            AppCommand::RotateWebappToken { profile } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let Some(ep) = ep_slot.lock().await.clone() else {
                        return;
                    };
                    let res = match http
                        .post_json(&ep, Some(&profile), "/api/webapp-access/rotate-token", json!({}))
                        .await
                    {
                        Ok(v) => Ok(v),
                        Err(_) => {
                            http.post_json(&ep, Some(&profile), "/api/webapp-access/token", json!({}))
                                .await
                        }
                    };
                    let notice = match res {
                        Ok(_) => "Web access token rotated.".to_string(),
                        Err(e) => format!("Token rotation failed: {e}"),
                    };
                    let data = http
                        .get_json(&ep, Some(&profile), "/api/webapp-access/status")
                        .await
                        .ok();
                    let _ = tx.send(GatewayUiUpdate::WebappAccessData {
                        data,
                        notice: Some(notice),
                    });
                });
            }
            AppCommand::StartLiveVoice { profile } => {
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let Some(ep) = ep_slot.lock().await.clone() else {
                        let _ = tx.send(GatewayUiUpdate::LiveVoiceSessionState {
                            active: false,
                            notice: Some("Not connected to gateway.".to_string()),
                        });
                        return;
                    };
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
                });
            }
            AppCommand::StopLiveVoice { profile: _ } => {
                hermes_host::stop_audio_playback();
                let _ = ui_tx.send(GatewayUiUpdate::LiveVoiceSessionState {
                    active: false,
                    notice: None,
                });
            }
            AppCommand::StartGptLive { profile, history } => {
                if let Ok(mut guard) = active_gpt_live().lock()
                    && let Some(mut old) = guard.take()
                {
                    old.close();
                }
                let http = http_client.clone();
                let ep_slot = active_endpoint.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let Some(ep) = ep_slot.lock().await.clone() else {
                        hermes_host::log_line("WARN", "gpt-live: cannot start — not connected to gateway");
                        let _ = tx.send(GatewayUiUpdate::GptLiveClosed {
                            reason: "Not connected to gateway.".to_string(),
                            fallback_to_chained: true,
                        });
                        return;
                    };
                    hermes_host::log_line(
                        "INFO",
                        &format!(
                            "gpt-live: dispatching start profile={profile} history_items={}",
                            history.len()
                        ),
                    );
                    let tx_ev = tx.clone();
                    match hermes_gateway::GptLiveHandle::start(
                        http,
                        ep,
                        profile,
                        history,
                        move |ev| match ev {
                            hermes_gateway::GptLiveEvent::Connected {
                                protocol,
                                session_id: _,
                                auth_fallback,
                            } => {
                                let _ = tx_ev.send(GatewayUiUpdate::GptLiveConnected {
                                    protocol: protocol.as_str().to_string(),
                                    notice: auth_fallback,
                                });
                            }
                            hermes_gateway::GptLiveEvent::Level {
                                mic,
                                speaker,
                                speaking,
                            } => {
                                let _ = tx_ev.send(GatewayUiUpdate::GptLiveLevel {
                                    mic,
                                    speaker,
                                    speaking,
                                });
                            }
                            hermes_gateway::GptLiveEvent::Transcript { speaker, delta } => {
                                let _ =
                                    tx_ev.send(GatewayUiUpdate::GptLiveTranscript { speaker, delta });
                            }
                            hermes_gateway::GptLiveEvent::Delegation {
                                delegation_id,
                                prompt,
                                voice_context,
                            } => {
                                let _ = tx_ev.send(GatewayUiUpdate::GptLiveDelegation {
                                    delegation_id,
                                    prompt,
                                    voice_context,
                                });
                            }
                            hermes_gateway::GptLiveEvent::Error(msg) => {
                                hermes_host::log_line("WARN", &format!("gpt-live: server error: {msg}"));
                                let _ = tx_ev.send(GatewayUiUpdate::VoiceNotice(format!(
                                    "GPT-Live: {msg}"
                                )));
                            }
                            hermes_gateway::GptLiveEvent::Closed(reason) => {
                                hermes_host::log_line("INFO", &format!("gpt-live: closed ({reason})"));
                                let _ = tx_ev.send(GatewayUiUpdate::GptLiveClosed {
                                    reason,
                                    fallback_to_chained: false,
                                });
                            }
                        },
                    )
                    .await
                    {
                        Ok(handle) => {
                            if let Ok(mut guard) = active_gpt_live().lock() {
                                *guard = Some(handle);
                            }
                        }
                        Err(e) => {
                            hermes_host::log_line("WARN", &format!("gpt-live: start failed: {e}"));
                            let _ = tx.send(GatewayUiUpdate::GptLiveClosed {
                                reason: e,
                                fallback_to_chained: true,
                            });
                        }
                    }
                });
            }
            AppCommand::GptLiveSpeak {
                delegation_id,
                text,
            } => {
                if let Ok(guard) = active_gpt_live().lock()
                    && let Some(handle) = guard.as_ref()
                {
                    handle.send(hermes_gateway::GptLiveCommand::Speak {
                        delegation_id,
                        text,
                    });
                }
            }
            AppCommand::GptLiveSetMuted { muted } => {
                if let Ok(guard) = active_gpt_live().lock()
                    && let Some(handle) = guard.as_ref()
                {
                    handle.send(hermes_gateway::GptLiveCommand::SetMuted(muted));
                }
            }
            AppCommand::GptLiveSkipSpeech => {
                if let Ok(guard) = active_gpt_live().lock()
                    && let Some(handle) = guard.as_ref()
                {
                    handle.send(hermes_gateway::GptLiveCommand::FlushAudio);
                }
            }
            AppCommand::StopGptLive => {
                let handle = active_gpt_live().lock().ok().and_then(|mut g| g.take());
                if let Some(mut h) = handle {
                    tokio::task::spawn_blocking(move || h.close());
                }
            }
        other => return Some(other),
    }
    None
}

fn active_gpt_live() -> &'static std::sync::Mutex<Option<hermes_gateway::GptLiveHandle>> {
    static SLOT: std::sync::OnceLock<std::sync::Mutex<Option<hermes_gateway::GptLiveHandle>>> =
        std::sync::OnceLock::new();
    SLOT.get_or_init(|| std::sync::Mutex::new(None))
}

fn format_diag_result(
    res: Result<Value, hermes_gateway::GatewayHttpError>,
) -> (String, bool) {
    match res {
        Ok(val) => {
            if let Some(s) = val.get("output").or_else(|| val.get("report")).and_then(Value::as_str) {
                let ok = val.get("ok").and_then(Value::as_bool).unwrap_or(true);
                (s.to_string(), ok)
            } else {
                let ok = val.get("ok").and_then(Value::as_bool).unwrap_or(true);
                let text = serde_json::to_string_pretty(&val).unwrap_or_else(|_| val.to_string());
                (text, ok)
            }
        }
        Err(e) => (format!("Request failed: {e}"), false),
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
                profile: profile.to_string(),
                items,
                unread_count,
                available: true,
                error: None,
            });
        }
        Err(GatewayWsError::Rpc(ref err)) if err.code == Some(-32601) => {
            let _ = ui_tx.send(GatewayUiUpdate::InboxData {
                profile: profile.to_string(),
                items: Vec::new(),
                unread_count: 0,
                available: false,
                error: Some("This gateway version does not support inbox.list.".to_string()),
            });
        }
        Err(e) => {
            let _ = ui_tx.send(GatewayUiUpdate::InboxData {
                profile: profile.to_string(),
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

fn build_inbox_read_params(profile: &str, session_id: &str, unread: bool) -> Value {
    json!({
        "session_id": session_id,
        "read": !unread,
        "profile": profile,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_inbox_read_params_uses_read_field_matching_canonical_contract() {
        let mark_read = build_inbox_read_params("default", "s-1", false);
        assert_eq!(mark_read["session_id"], "s-1");
        assert_eq!(mark_read["profile"], "default");
        assert_eq!(mark_read["read"], true);
        assert!(mark_read.get("unread").is_none());

        let mark_unread = build_inbox_read_params("default", "s-1", true);
        assert_eq!(mark_unread["read"], false);
        assert!(mark_unread.get("unread").is_none());
    }
}

