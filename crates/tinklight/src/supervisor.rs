use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use hermes_gateway::{
    ConnectionKind, ConnectionRegistry, ConnectionState, GatewayHttpClient, GatewayWsClient,
    SavedConnection, SshGatewaySession, SshTunnelGuard, TicketBridge, TicketPurpose,
    ensure_local_gateway, find_hermes_binary, remote_api_origin, resolve_remote_ws_url,
};
use hermes_host::{DeviceAuthDecision, DeviceAuthority, Win32TrayHost, hermes_home, log_line};
use hermes_protocol::{
    ActiveSessionsResult, CommandsCatalogResult, GatewayEndpoint, ModelOptionsResult,
    ProfilesListResult, ServerRequestKind, SessionResumeParams, SessionResumeResult,
    decode_base64,
};
use hermes_ui::{AppCommand, GatewayUiUpdate};
use serde_json::{Value, json};
use tokio::sync::mpsc;

use crate::rpc_actions::{
    dispatch_rpc_command, fetch_groups, fetch_projects, fetch_sessions, fetch_subagents,
    refresh_cron,
};

pub(crate) async fn connect_canonical(
    profile: &str,
    ws_url_override: Option<&str>,
    bearer_token: Option<&str>,
    remote_conn: Option<&SavedConnection>,
    preconnected_endpoint: Option<GatewayEndpoint>,
    client: &GatewayWsClient,
    tickets: &Arc<TicketBridge>,
) -> Result<(Option<GatewayEndpoint>, u64), String> {
    let t0 = Instant::now();
    if let Some(ep) = preconnected_endpoint {
        let ticket = tickets
            .mint_for_profile(&ep, None, TicketPurpose::Interactive)
            .await
            .map_err(|e| e.to_string())?;
        let ws_url = format!(
            "{}/api/ws",
            ep.api_origin
                .trim_end_matches('/')
                .replacen("http", "ws", 1)
        );
        client
            .connect_once(&ws_url, Some(&ticket), None)
            .await
            .map_err(|e| e.to_string())?;
        return Ok((Some(ep), t0.elapsed().as_millis() as u64));
    }

    if let Some(conn) = remote_conn
        && conn.kind == ConnectionKind::RemoteUrl
    {
        let (dial_url, dial_bearer) = resolve_remote_ws_url(conn, bearer_token, tickets).await?;
        client
            .connect_once_with_headers(
                &dial_url,
                None,
                dial_bearer.as_deref(),
                Some(&conn.extra_headers),
            )
            .await
            .map_err(|e| e.to_string())?;
        let api_origin = remote_api_origin(conn)?;
        let remote_ep = GatewayEndpoint {
            profile_id: conn.id.clone(),
            instance_id: conn.id.clone(),
            authority_epoch: 0,
            runtime_protocol: 1,
            api_origin,
            capabilities: Vec::new(),
            supervisor: "remote".to_string(),
            control_home: None,
            code_sha: None,
            transport: Some("remote".to_string()),
        };
        return Ok((Some(remote_ep), t0.elapsed().as_millis() as u64));
    }

    if let Some(url) = ws_url_override {
        client
            .connect_once(url, None, bearer_token)
            .await
            .map_err(|e| e.to_string())?;
        return Ok((None, t0.elapsed().as_millis() as u64));
    }

    let hermes_bin = find_hermes_binary().map_err(|e| e.to_string())?;
    let home = hermes_home(Some(profile));
    let (endpoint, stale_warn) = ensure_local_gateway(&hermes_bin, &home, Some(profile))
        .await
        .map_err(|e| e.to_string())?;
    if let Some(w) = stale_warn {
        log_line("WARN", &w);
    }
    let ticket = tickets
        .mint_for_profile(&endpoint, Some(profile), TicketPurpose::Interactive)
        .await
        .map_err(|e| e.to_string())?;
    let ws_url = format!(
        "{}/api/ws",
        endpoint
            .api_origin
            .trim_end_matches('/')
            .replacen("http", "ws", 1)
    );
    client
        .connect_once(&ws_url, Some(&ticket), None)
        .await
        .map_err(|e| e.to_string())?;
    Ok((Some(endpoint), t0.elapsed().as_millis() as u64))
}


pub(crate) async fn run_gateway_supervisor(
    _boot_start: Instant,
    initial_profile: String,
    initial_session: Option<String>,
    initial_ws_override: Option<String>,
    tray_slot: Arc<OnceLock<Arc<Win32TrayHost>>>,
    mut cmd_rx: mpsc::UnboundedReceiver<AppCommand>,
    ui_tx: mpsc::UnboundedSender<GatewayUiUpdate>,
) {
    let (client, mut event_rx, mut state_rx) = GatewayWsClient::new(true);
    let (srq_tx, mut srq_rx) = mpsc::unbounded_channel();
    client.set_server_request_sender(srq_tx).await;
    let tickets = Arc::new(TicketBridge::new());
    let http_client = Arc::new(GatewayHttpClient::new(tickets.clone()));
    let active_endpoint: Arc<tokio::sync::Mutex<Option<GatewayEndpoint>>> =
        Arc::new(tokio::sync::Mutex::new(None));

    let (auto_rc_tx, mut auto_rc_rx) = mpsc::unbounded_channel::<()>();
    let intentional_close = Arc::new(AtomicBool::new(false));

    let ui_ev = ui_tx.clone();
    tokio::spawn(async move {
        while let Ok(env) = event_rx.recv().await {
            let _ = ui_ev.send(GatewayUiUpdate::Event(env));
        }
    });
    let ui_st = ui_tx.clone();
    let ic_st = intentional_close.clone();
    tokio::spawn(async move {
        while let Ok(st) = state_rx.recv().await {
            let should_reconnect =
                matches!(st, ConnectionState::Closed) && !ic_st.load(Ordering::Acquire);
            let _ = ui_st.send(GatewayUiUpdate::State(st));
            if should_reconnect {
                let _ = auto_rc_tx.send(());
            }
        }
    });
    let prefs_init = hermes_ui::UiPreferences::load();
    let device_authority = DeviceAuthority::new(
        prefs_init.device_id.clone(),
        prefs_init.device_bridge_mode,
        prefs_init.device_agent_modes.clone(),
        env!("CARGO_PKG_VERSION"),
    );
    let _ = ui_tx.send(GatewayUiUpdate::DeviceBridgeFacts(device_authority.facts()));
    let active_conn_id = Arc::new(tokio::sync::Mutex::new(
        ConnectionRegistry::load().active().id.clone(),
    ));
    let active_is_local = Arc::new(AtomicBool::new(true));
    let device_bridge_caps = Arc::new(tokio::sync::Mutex::new((false, false, false)));

    let ui_srq = ui_tx.clone();
    let da_srq = device_authority.clone();
    let cid_srq = active_conn_id.clone();
    tokio::spawn(async move {
        while let Some(req) = srq_rx.recv().await {
            match &req.kind {
                ServerRequestKind::DeviceExec(p) => {
                    let params = p.as_ref().clone();
                    let auth = da_srq.clone();
                    let cid = cid_srq.lock().await.clone();
                    let handle = req.handle.clone();
                    tokio::task::spawn_blocking(move || {
                        let res = auth.exec_blocking(
                            &params.device_id,
                            &cid,
                            params.profile.as_deref(),
                            &params.session_id,
                            &params.exec_id,
                            &params.grant,
                            &params.command,
                            params.login,
                            params.timeout_s,
                            params.stdin.as_deref(),
                            params.cwd.as_deref(),
                        );
                        match res {
                            Ok(val) => {
                                handle.respond(val);
                            }
                            Err((code, msg)) => {
                                handle.fail(code, msg);
                            }
                        }
                    });
                }
                ServerRequestKind::DeviceCancel(p) => {
                    match da_srq.cancel_exec(&p.device_id, &p.exec_id) {
                        Ok(cancelled) => {
                            req.handle.respond(json!({ "cancelled": cancelled }));
                        }
                        Err((code, msg)) => {
                            req.handle.fail(code, msg);
                        }
                    }
                }
                ServerRequestKind::DeviceRelease(p) => {
                    match da_srq.release_grant(&p.device_id, &p.grant) {
                        Ok(released) => {
                            req.handle.respond(json!({ "released": released }));
                        }
                        Err((code, msg)) => {
                            req.handle.fail(code, msg);
                        }
                    }
                }
                ServerRequestKind::DeviceAuthorize(p) => {
                    let cid = cid_srq.lock().await.clone();
                    match da_srq.authorize_auto(
                        &p.device_id,
                        &cid,
                        p.profile.as_deref(),
                        &p.session_id,
                    ) {
                        Err((code, msg)) => {
                            req.handle.fail(code, msg);
                        }
                        Ok(DeviceAuthDecision::Denied(reason)) => {
                            req.handle.respond(json!({ "denied": true, "reason": reason }));
                        }
                        Ok(DeviceAuthDecision::Granted(val)) => {
                            req.handle.respond(val);
                        }
                        Ok(DeviceAuthDecision::NeedsConsent) => {
                            let _ = ui_srq.send(GatewayUiUpdate::ServerRequest(req));
                        }
                    }
                }
                _ => {
                    let _ = ui_srq.send(GatewayUiUpdate::ServerRequest(req));
                }
            }
        }
    });

    let mut active_conn = match initial_ws_override.clone() {
        Some(url) => SavedConnection {
            id: "override".to_string(),
            label: url.clone(),
            kind: ConnectionKind::RemoteUrl,
            ws_url: Some(url),
            ..SavedConnection::local_default()
        },
        None => ConnectionRegistry::load().active().clone(),
    };
    let mut active_profile = active_conn
        .profile
        .clone()
        .unwrap_or_else(|| initial_profile.clone());
    let mut active_ws_override = match &initial_ws_override {
        Some(u) => Some(u.clone()),
        None => connection_ws_override(&active_conn),
    };
    let mut active_bearer: Option<String> = if active_conn.kind == ConnectionKind::RemoteUrl {
        hermes_host::load_secret(&hermes_host::credential_target(&active_conn.id))
    } else {
        None
    };
    let mut active_ssh_session: Option<SshGatewaySession> = None;
    let mut active_ssh_tunnel: Option<SshTunnelGuard> = None;
    let img_http = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .ok();

    let da_tc = device_authority.clone();
    let caps_tc = device_bridge_caps.clone();
    let active_is_local_tc = active_is_local.clone();
    #[derive(Clone)]
    struct DeviceBridgeCtx {
        authority: DeviceAuthority,
        caps: Arc<tokio::sync::Mutex<(bool, bool, bool)>>,
        is_local: Arc<AtomicBool>,
    }
    let db_ctx = DeviceBridgeCtx {
        authority: da_tc,
        caps: caps_tc,
        is_local: active_is_local_tc,
    };
    let try_connect = |prof: String,
                       ws_ovr: Option<String>,
                       bearer: Option<String>,
                       remote_conn: Option<SavedConnection>,
                       pre_ep: Option<GatewayEndpoint>,
                       cl: GatewayWsClient,
                       tk: Arc<TicketBridge>,
                       http: Arc<GatewayHttpClient>,
                       ep_slot: Arc<tokio::sync::Mutex<Option<GatewayEndpoint>>>,
                       ic: Arc<AtomicBool>,
                       tx: mpsc::UnboundedSender<GatewayUiUpdate>,
                       db: DeviceBridgeCtx| async move {
        ic.store(false, Ordering::Release);
        let is_local = remote_conn.is_none() && pre_ep.is_none() && ws_ovr.is_none();
        let conn_id_for_dev = remote_conn
            .as_ref()
            .map(|c| c.id.clone())
            .unwrap_or_else(|| "remote".to_string());
        db.is_local.store(is_local, Ordering::Release);
        let mut attempt = 0u32;
        loop {
            let _ = tx.send(GatewayUiUpdate::State(ConnectionState::Connecting));
            match connect_canonical(
                &prof,
                ws_ovr.as_deref(),
                bearer.as_deref(),
                remote_conn.as_ref(),
                pre_ep.clone(),
                &cl,
                &tk,
            )
            .await
            {
                Ok((ep, attach_ms)) => {
                    *ep_slot.lock().await = ep;
                    let _ = tx.send(GatewayUiUpdate::AttachTimingMs(attach_ms));
                    let _ = tx.send(GatewayUiUpdate::State(ConnectionState::Open));
                    declare_device_if_remote(
                        &cl,
                        is_local,
                        &conn_id_for_dev,
                        &db.authority,
                        &db.caps,
                        &tx,
                    )
                    .await;
                    hydrate_initial(&cl, &prof, is_local, &tx).await;
                    refresh_cron(&cl, &http, &ep_slot, &tx).await;
                    return;
                }
                Err(err) => {
                    log_line(
                        "WARN",
                        &format!("gateway connect attempt {attempt} failed: {err}"),
                    );
                    match GatewayWsClient::backoff_delay_ms(attempt) {
                        Some(delay_ms) => {
                            let _ = tx.send(GatewayUiUpdate::State(ConnectionState::Reconnecting {
                                attempt: attempt + 1,
                                next_retry_ms: delay_ms,
                            }));
                            tokio::time::sleep(Duration::from_millis(delay_ms)).await;
                            attempt += 1;
                        }
                        None => {
                            let _ = tx.send(GatewayUiUpdate::State(ConnectionState::Exhausted(err)));
                            return;
                        }
                    }
                }
            }
        }
    };

    let initial_pre_ep = if active_conn.kind == ConnectionKind::Ssh {
        match prepare_ssh_connection(
            &active_conn,
            &mut active_ssh_session,
            &mut active_ssh_tunnel,
            &tickets,
        )
        .await
        {
            Ok((pre_ep, ws_ovr)) => {
                active_ws_override = ws_ovr;
                pre_ep
            }
            Err(err) => {
                log_line("WARN", &format!("initial SSH connect failed: {err}"));
                let _ = ui_tx.send(GatewayUiUpdate::Degraded(format!(
                    "SSH connection failed: {err}"
                )));
                None
            }
        }
    } else {
        None
    };

    if active_conn.kind == ConnectionKind::RemoteUrl {
        http_client
            .set_remote_connection(Some((active_conn.clone(), active_bearer.clone())))
            .await;
    } else {
        http_client.set_remote_connection(None).await;
    }

    if active_conn.kind != ConnectionKind::Ssh
        || initial_pre_ep.is_some()
        || active_ws_override.is_some()
    {
        let remote_conn = (active_conn.kind == ConnectionKind::RemoteUrl)
            .then(|| active_conn.clone());
        try_connect(
            active_profile.clone(),
            active_ws_override.clone(),
            active_bearer.clone(),
            remote_conn,
            initial_pre_ep,
            client.clone(),
            tickets.clone(),
            http_client.clone(),
            active_endpoint.clone(),
            intentional_close.clone(),
            ui_tx.clone(),
            db_ctx.clone(),
        )
        .await;
    }
    let mut connect_task: Option<tokio::task::JoinHandle<()>> = None;

    if let Some(sid) = initial_session
        && client.is_connected()
    {
        let params = SessionResumeParams {
            session_id: sid.clone(),
            profile: Some(initial_profile.clone()),
        };
        if let Ok(result) = client
            .call::<_, SessionResumeResult>("session.resume", &params)
            .await
        {
            let _ = ui_tx.send(GatewayUiUpdate::SessionResumed {
                profile: initial_profile.clone(),
                result,
            });
            fetch_subagents(&client, &initial_profile, &sid, &ui_tx).await;
        } else {
            log_line(
                "WARN",
                &format!("popout session.resume failed profile={initial_profile} session={sid}"),
            );
        }
    }

    // One silent update check 5s after startup.
    let ui_upd = ui_tx.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_secs(5)).await;
        if let Ok(Some(info)) = check_tinklight_github_update(env!("CARGO_PKG_VERSION")).await {
            let _ = ui_upd.send(GatewayUiUpdate::AppUpdateStatus {
                update: Some(info),
                notice: None,
            });
        }
    });

    // Background roster & live session status poll so bots and active spinners stay fresh.
    let cl_poll = client.clone();
    let tx_poll = ui_tx.clone();
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(Duration::from_secs(4));
        ticker.tick().await;
        let mut tick_count: u64 = 0;
        loop {
            ticker.tick().await;
            if !cl_poll.is_connected() {
                continue;
            }
            tick_count = tick_count.wrapping_add(1);
            fetch_active_sessions(&cl_poll, &tx_poll).await;
            if tick_count.is_multiple_of(3)
                && let Ok(profs) = cl_poll
                    .call::<_, ProfilesListResult>("profiles.list", &json!({}))
                    .await
                && !profs.profiles.is_empty()
            {
                let _ = tx_poll.send(GatewayUiUpdate::Profiles(profs.profiles));
            }
        }
    });

    loop {
        let cmd = tokio::select! {
            maybe_cmd = cmd_rx.recv() => {
                let Some(cmd) = maybe_cmd else { break };
                cmd
            }
            maybe_rc = auto_rc_rx.recv() => {
                if maybe_rc.is_none() || client.is_connected() || intentional_close.load(Ordering::Acquire) {
                    continue;
                }
                if connect_task.as_ref().is_some_and(|t| !t.is_finished()) {
                    continue;
                }
                let pre_ep = if active_conn.kind == ConnectionKind::Ssh {
                    match prepare_ssh_connection(
                        &active_conn,
                        &mut active_ssh_session,
                        &mut active_ssh_tunnel,
                        &tickets,
                    )
                    .await
                    {
                        Ok((ep, ws)) => {
                            active_ws_override = ws;
                            ep
                        }
                        Err(err) => {
                            log_line("WARN", &format!("SSH tunnel reconnect failed: {err}"));
                            let _ = ui_tx.send(GatewayUiUpdate::Degraded(format!(
                                "SSH tunnel failed: {err}"
                            )));
                            continue;
                        }
                    }
                } else {
                    None
                };
                let cl = client.clone();
                let tk = tickets.clone();
                let ep_slot = active_endpoint.clone();
                let ic = intentional_close.clone();
                let tx = ui_tx.clone();
                let prof = active_profile.clone();
                let ws_ovr = active_ws_override.clone();
                let tok = active_bearer.clone();
                let remote_conn = (active_conn.kind == ConnectionKind::RemoteUrl)
                    .then(|| active_conn.clone());
                let http_rc = http_client.clone();
                let db = db_ctx.clone();
                connect_task = Some(tokio::spawn(async move {
                    try_connect(prof, ws_ovr, tok, remote_conn, pre_ep, cl, tk, http_rc, ep_slot, ic, tx, db).await;
                }));
                continue;
            }
        };
        match cmd {
            AppCommand::Reconnect => {
                if let Some(prev) = connect_task.take() {
                    prev.abort();
                }
                intentional_close.store(true, Ordering::Release);
                client.close().await;
                let pre_ep = if active_conn.kind == ConnectionKind::Ssh {
                    match prepare_ssh_connection(
                        &active_conn,
                        &mut active_ssh_session,
                        &mut active_ssh_tunnel,
                        &tickets,
                    )
                    .await
                    {
                        Ok((ep, ws)) => {
                            active_ws_override = ws;
                            ep
                        }
                        Err(err) => {
                            intentional_close.store(false, Ordering::Release);
                            log_line("WARN", &format!("SSH tunnel retry failed: {err}"));
                            let _ = ui_tx.send(GatewayUiUpdate::Degraded(format!(
                                "SSH tunnel failed: {err}"
                            )));
                            continue;
                        }
                    }
                } else {
                    None
                };
                intentional_close.store(false, Ordering::Release);
                let cl = client.clone();
                let tk = tickets.clone();
                let ep_slot = active_endpoint.clone();
                let ic = intentional_close.clone();
                let tx = ui_tx.clone();
                let prof = active_profile.clone();
                let ws_ovr = active_ws_override.clone();
                let tok = active_bearer.clone();
                let remote_conn = (active_conn.kind == ConnectionKind::RemoteUrl)
                    .then(|| active_conn.clone());
                let http_rc = http_client.clone();
                let db = db_ctx.clone();
                connect_task = Some(tokio::spawn(async move {
                    try_connect(prof, ws_ovr, tok, remote_conn, pre_ep, cl, tk, http_rc, ep_slot, ic, tx, db).await;
                }));
            }
            AppCommand::CheckAppUpdate => {
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    match check_tinklight_github_update(env!("CARGO_PKG_VERSION")).await {
                        Ok(Some(info)) => {
                            let msg = format!("Update available: v{}", info.version);
                            let _ = tx.send(GatewayUiUpdate::AppUpdateStatus {
                                update: Some(info),
                                notice: Some(msg),
                            });
                        }
                        Ok(None) => {
                            let _ = tx.send(GatewayUiUpdate::AppUpdateStatus {
                                update: None,
                                notice: Some(format!(
                                    "Tinklight is up to date (v{}).",
                                    env!("CARGO_PKG_VERSION")
                                )),
                            });
                        }
                        Err(e) => {
                            let _ = tx.send(GatewayUiUpdate::AppUpdateStatus {
                                update: None,
                                notice: Some(format!("Update check failed: {e}")),
                            });
                        }
                    }
                });
            }
            AppCommand::InstallLinuxUpdate {
                tarball_url,
                sha256sums_url,
                tag,
            } => {
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    let msg = install_linux_update(&tarball_url, sha256sums_url.as_deref(), &tag, &tx)
                        .await;
                    let _ = tx.send(GatewayUiUpdate::AppUpdateStatus {
                        update: None,
                        notice: Some(msg),
                    });
                });
            }
            AppCommand::SetTrayAttention {
                pending_approvals,
                unread_count,
                flash,
            } => {
                if let Some(tray) = tray_slot.get() {
                    tray.set_attention_tip(pending_approvals, unread_count, flash);
                }
            }
            AppCommand::UpdateDeviceBridgeConfig { mode, agent_modes } => {
                device_authority.update_policy(mode, agent_modes);
                let is_local = active_is_local.load(Ordering::Acquire);
                let cid = active_conn_id.lock().await.clone();
                let caps = *device_bridge_caps.lock().await;
                if !is_local && caps.0 && client.is_connected() {
                    let decl = device_authority.build_declaration_json(&cid, caps.1, caps.2);
                    let cl = client.clone();
                    tokio::spawn(async move {
                        let _ = cl
                            .call_raw(
                                "client.capabilities",
                                json!({
                                    "server_requests": true,
                                    "desktop_local": false,
                                    "device": decl,
                                }),
                                10_000,
                            )
                            .await;
                    });
                }
            }
            AppCommand::AnswerDeviceAuthorize {
                handle,
                connection_id,
                profile,
                session_id,
                decision,
                save_agent_mode,
            } => {
                if let Some(m) = save_agent_mode {
                    let prefs_now = hermes_ui::UiPreferences::load();
                    let mut overrides = prefs_now.device_agent_modes;
                    let key = DeviceAuthority::agent_key(&connection_id, profile.as_deref());
                    if m == "reset" {
                        overrides.remove(&key);
                    } else {
                        overrides.insert(key, m);
                    }
                    device_authority.update_policy(prefs_now.device_bridge_mode, overrides);
                    let is_local = active_is_local.load(Ordering::Acquire);
                    let caps = *device_bridge_caps.lock().await;
                    if !is_local && caps.0 && client.is_connected() {
                        let decl =
                            device_authority.build_declaration_json(&connection_id, caps.1, caps.2);
                        let cl = client.clone();
                        tokio::spawn(async move {
                            let _ = cl
                                .call_raw(
                                    "client.capabilities",
                                    json!({
                                        "server_requests": true,
                                        "desktop_local": false,
                                        "device": decl,
                                    }),
                                    10_000,
                                )
                                .await;
                        });
                    }
                }
                if decision == "deny" {
                    handle.respond(json!({ "denied": true, "reason": "denied" }));
                } else {
                    let scope = if decision == "once" { "once" } else { "session" };
                    let grant = device_authority.mint_grant(
                        &connection_id,
                        profile.as_deref(),
                        &session_id,
                        scope,
                    );
                    handle.respond(grant);
                }
            }
            AppCommand::SwitchConnection { connection, token } => {
                *active_conn_id.lock().await = connection.id.clone();
                if let Some(prev) = connect_task.take() {
                    prev.abort();
                }
                intentional_close.store(true, Ordering::Release);
                client.close().await;
                *active_endpoint.lock().await = None;
                tickets.set_ssh_client(None).await;
                drop(active_ssh_session.take());
                drop(active_ssh_tunnel.take());
                active_conn = connection.clone();
                active_profile = connection
                    .profile
                    .clone()
                    .unwrap_or_else(|| initial_profile.clone());
                let pre_ep = if connection.kind == ConnectionKind::Ssh {
                    match prepare_ssh_connection(
                        &active_conn,
                        &mut active_ssh_session,
                        &mut active_ssh_tunnel,
                        &tickets,
                    )
                    .await
                    {
                        Ok((ep, ws)) => {
                            active_ws_override = ws;
                            ep
                        }
                        Err(err) => {
                            intentional_close.store(false, Ordering::Release);
                            log_line("WARN", &format!("SSH tunnel failed: {err}"));
                            let _ = ui_tx.send(GatewayUiUpdate::Degraded(format!(
                                "SSH tunnel failed: {err}"
                            )));
                            continue;
                        }
                    }
                } else {
                    active_ws_override = connection_ws_override(&connection);
                    None
                };
                active_bearer = token;
                if active_conn.kind == ConnectionKind::RemoteUrl {
                    http_client
                        .set_remote_connection(Some((active_conn.clone(), active_bearer.clone())))
                        .await;
                } else {
                    http_client.set_remote_connection(None).await;
                }
                intentional_close.store(false, Ordering::Release);
                let cl = client.clone();
                let tk = tickets.clone();
                let ep_slot = active_endpoint.clone();
                let ic = intentional_close.clone();
                let tx = ui_tx.clone();
                let prof = active_profile.clone();
                let ws_ovr = active_ws_override.clone();
                let tok = active_bearer.clone();
                let remote_conn = (active_conn.kind == ConnectionKind::RemoteUrl)
                    .then(|| active_conn.clone());
                let http_rc = http_client.clone();
                let db = db_ctx.clone();
                connect_task = Some(tokio::spawn(async move {
                    try_connect(prof, ws_ovr, tok, remote_conn, pre_ep, cl, tk, http_rc, ep_slot, ic, tx, db).await;
                }));
            }
            AppCommand::SignInRemoteGateway { connection } => {
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    match hermes_gateway::sign_in_remote_gateway(&connection).await {
                        Ok(message) => {
                            log_line(
                                "INFO",
                                &format!("remote gateway sign-in succeeded for {}", connection.id),
                            );
                            let _ = tx.send(GatewayUiUpdate::RemoteSignInResult {
                                connection_id: connection.id,
                                ok: true,
                                message,
                            });
                        }
                        Err(message) => {
                            log_line(
                                "WARN",
                                &format!("remote gateway sign-in failed for {}: {message}", connection.id),
                            );
                            let _ = tx.send(GatewayUiUpdate::RemoteSignInResult {
                                connection_id: connection.id,
                                ok: false,
                                message,
                            });
                        }
                    }
                });
            }
            AppCommand::SignOutRemoteGateway { connection } => {
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    match hermes_gateway::sign_out_remote_gateway(&connection) {
                        Ok(()) => {
                            let _ = tx.send(GatewayUiUpdate::RemoteSignOutResult {
                                connection_id: connection.id,
                                ok: true,
                                message: format!("Signed out of {}", connection.label),
                            });
                        }
                        Err(e) => {
                            let _ = tx.send(GatewayUiUpdate::RemoteSignOutResult {
                                connection_id: connection.id,
                                ok: false,
                                message: format!("Could not sign out: {e}"),
                            });
                        }
                    }
                });
            }
            AppCommand::TestConnection { connection, token } => {
                let tx = ui_tx.clone();
                let tk = tickets.clone();
                tokio::spawn(async move {
                    let cid = connection.id.clone();
                    match hermes_gateway::test_connection(&connection, token.as_deref(), &tk).await {
                        Ok(message) => {
                            let _ = tx.send(GatewayUiUpdate::ConnectionTestResult {
                                connection_id: cid,
                                ok: true,
                                message,
                            });
                        }
                        Err(message) => {
                            let _ = tx.send(GatewayUiUpdate::ConnectionTestResult {
                                connection_id: cid,
                                ok: false,
                                message,
                            });
                        }
                    }
                });
            }
            AppCommand::FetchCloudMachines => {
                let tx = ui_tx.clone();
                let tk = tickets.clone();
                tokio::spawn(async move {
                    match hermes_gateway::fetch_cloud_machines(&tk, None).await {
                        Ok(data) => {
                            let _ = tx.send(GatewayUiUpdate::CloudMachinesLoaded {
                                data: Some(data),
                                error: None,
                            });
                        }
                        Err(err) => {
                            let _ = tx.send(GatewayUiUpdate::CloudMachinesLoaded {
                                data: None,
                                error: Some(err),
                            });
                        }
                    }
                });
            }
            AppCommand::RefreshCloudMachines { account_id } => {
                let tx = ui_tx.clone();
                let tk = tickets.clone();
                tokio::spawn(async move {
                    match hermes_gateway::fetch_cloud_machines(&tk, Some(&account_id)).await {
                        Ok(data) => {
                            let _ = tx.send(GatewayUiUpdate::CloudMachinesLoaded {
                                data: Some(data),
                                error: None,
                            });
                        }
                        Err(err) => {
                            let _ = tx.send(GatewayUiUpdate::CloudMachinesLoaded {
                                data: None,
                                error: Some(err),
                            });
                        }
                    }
                });
            }
            AppCommand::StartCloudMachine {
                account_id,
                machine_id,
            } => {
                let tx = ui_tx.clone();
                let tk = tickets.clone();
                tokio::spawn(async move {
                    let res =
                        hermes_gateway::start_cloud_machine(&tk, &account_id, &machine_id).await;
                    if let Err(err) = res {
                        let _ = tx.send(GatewayUiUpdate::CloudMachinesLoaded {
                            data: None,
                            error: Some(err),
                        });
                    } else {
                        match hermes_gateway::fetch_cloud_machines(&tk, Some(&account_id)).await {
                            Ok(data) => {
                                let _ = tx.send(GatewayUiUpdate::CloudMachinesLoaded {
                                    data: Some(data),
                                    error: None,
                                });
                            }
                            Err(err) => {
                                let _ = tx.send(GatewayUiUpdate::CloudMachinesLoaded {
                                    data: None,
                                    error: Some(err),
                                });
                            }
                        }
                    }
                });
            }
            other => {
                dispatch_rpc_command(
                    other,
                    &client,
                    &http_client,
                    &img_http,
                    &active_endpoint,
                    &ui_tx,
                    &tray_slot,
                )
                .await;
            }
        }
    }
}

async fn prepare_ssh_connection(
    conn: &SavedConnection,
    session_slot: &mut Option<SshGatewaySession>,
    tunnel_slot: &mut Option<SshTunnelGuard>,
    tickets: &TicketBridge,
) -> Result<(Option<GatewayEndpoint>, Option<String>), String> {
    if let Some(sess) = session_slot.as_mut()
        && sess.is_alive()
    {
        tickets.set_ssh_client(Some(sess.tickets.clone())).await;
        return Ok((Some(sess.endpoint.clone()), None));
    }
    tickets.set_ssh_client(None).await;
    drop(session_slot.take());

    match SshGatewaySession::connect(conn).await {
        Ok(sess) => {
            let ep = sess.endpoint.clone();
            tickets.set_ssh_client(Some(sess.tickets.clone())).await;
            *session_slot = Some(sess);
            Ok((Some(ep), None))
        }
        Err(attach_err) => {
            if conn.ssh_remote_port.is_none() {
                return Err(attach_err);
            }
            log_line(
                "WARN",
                &format!("SSH tickets --serve attach failed ({attach_err}); trying direct port forward"),
            );
            if let Some(guard) = tunnel_slot.as_mut()
                && guard.is_alive()
            {
                return Ok((None, Some(guard.ws_url())));
            }
            drop(tunnel_slot.take());
            let guard = SshTunnelGuard::start(conn).await?;
            let ws = guard.ws_url();
            *tunnel_slot = Some(guard);
            Ok((None, Some(ws)))
        }
    }
}

async fn fetch_active_sessions(
    client: &GatewayWsClient,
    ui_tx: &mpsc::UnboundedSender<GatewayUiUpdate>,
) {
    if let Ok(res) = client
        .call::<_, ActiveSessionsResult>("session.active_list", &json!({}))
        .await
    {
        let mut map = std::collections::HashMap::new();
        for item in res.sessions {
            let status = item
                .status
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("idle")
                .to_string();
            if !item.id.trim().is_empty() {
                map.insert(item.id, status.clone());
            }
            if let Some(key) = item.session_key
                && !key.trim().is_empty()
            {
                map.insert(key, status);
            }
        }
        let _ = ui_tx.send(GatewayUiUpdate::ActiveSessions(map));
    }
}

pub(crate) fn sniff_image_mime(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("image/jpeg")
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some("image/gif")
    } else if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("image/webp")
    } else {
        None
    }
}

fn connection_ws_override(conn: &SavedConnection) -> Option<String> {
    match conn.kind {
        ConnectionKind::Local | ConnectionKind::Ssh => None,
        ConnectionKind::RemoteUrl => conn.ws_url.clone(),
    }
}

async fn hydrate_initial(
    client: &GatewayWsClient,
    profile: &str,
    is_local: bool,
    ui_tx: &mpsc::UnboundedSender<GatewayUiUpdate>,
) {
    let mut profile_names = Vec::new();
    match client
        .call::<_, ProfilesListResult>("profiles.list", &json!({}))
        .await
    {
        Ok(profs) => {
            log_line(
                "INFO",
                &format!("profiles.list loaded {} profiles", profs.profiles.len()),
            );
            for p in &profs.profiles {
                if !p.name.trim().is_empty() && !profile_names.contains(&p.name) {
                    profile_names.push(p.name.clone());
                }
            }
            let avatar_names: Vec<String> = profs
                .profiles
                .iter()
                .filter(|p| p.has_avatar)
                .map(|p| p.name.clone())
                .collect();
            let _ = ui_tx.send(GatewayUiUpdate::Profiles(profs.profiles));
            // For remote profiles (or any profile missing locally), fetch avatar bytes via profiles.get_asset.
            for aname in avatar_names {
                if is_local && hermes_host::profile_avatar_path(&aname).is_some() {
                    continue;
                }
                let cl = client.clone();
                let tx = ui_tx.clone();
                tokio::spawn(async move {
                    match cl
                        .call_raw(
                            "profiles.get_asset",
                            json!({ "name": aname, "asset": "avatar" }),
                            15_000,
                        )
                        .await
                    {
                        Ok(val) => {
                            if val.get("found").and_then(Value::as_bool) == Some(true)
                                && let Some(data_url) = val.get("data").and_then(Value::as_str)
                                && let Some((header, b64)) = data_url.split_once(";base64,")
                                && let Some(mime) = header.strip_prefix("data:")
                                && let Some(bytes) = decode_base64(b64)
                            {
                                let _ = tx.send(GatewayUiUpdate::ProfileAvatarBytes {
                                    name: aname,
                                    mime: mime.to_string(),
                                    bytes,
                                });
                            }
                        }
                        Err(e) => {
                            log_line(
                                "WARN",
                                &format!("profiles.get_asset failed for {aname}: {e}"),
                            );
                        }
                    }
                });
            }
        }
        Err(e) => {
            log_line("WARN", &format!("profiles.list failed: {e}"));
        }
    }
    if !profile_names.iter().any(|n| n == profile) {
        profile_names.push(profile.to_string());
    }
    let mut joins = tokio::task::JoinSet::new();
    for pname in profile_names {
        let cl = client.clone();
        let tx = ui_tx.clone();
        joins.spawn(async move {
            fetch_sessions(&cl, &pname, &tx).await;
            fetch_projects(&cl, &pname, &tx).await;
        });
    }
    while joins.join_next().await.is_some() {}

    fetch_active_sessions(client, ui_tx).await;

    match client
        .call::<_, ModelOptionsResult>("model.options", &json!({ "profile": profile }))
        .await
    {
        Ok(models) => {
            let _ = ui_tx.send(GatewayUiUpdate::Models(models));
        }
        Err(e) => {
            log_line("WARN", &format!("model.options failed: {e}"));
        }
    }
    match client
        .call::<_, CommandsCatalogResult>("commands.catalog", &json!({ "profile": profile }))
        .await
    {
        Ok(cat) => {
            let _ = ui_tx.send(GatewayUiUpdate::Catalog(cat));
        }
        Err(e) => {
            log_line("WARN", &format!("commands.catalog failed: {e}"));
        }
    }
    fetch_groups(client, ui_tx).await;
}

async fn declare_device_if_remote(
    client: &GatewayWsClient,
    is_local: bool,
    connection_id: &str,
    authority: &DeviceAuthority,
    caps_slot: &tokio::sync::Mutex<(bool, bool, bool)>,
    ui_tx: &mpsc::UnboundedSender<GatewayUiUpdate>,
) {
    if is_local {
        *caps_slot.lock().await = (false, false, false);
        let _ = ui_tx.send(GatewayUiUpdate::DeviceBridgeStatus {
            remote: false,
            supported: false,
        });
        return;
    }
    let probe = client
        .call_raw(
            "client.capabilities",
            json!({
                "server_requests": true,
                "desktop_local": false,
                "client": {
                    "name": "tinklight",
                    "version": env!("CARGO_PKG_VERSION"),
                    "kind": "desktop",
                },
            }),
            10_000,
        )
        .await;
    let Ok(res) = probe else {
        *caps_slot.lock().await = (false, false, false);
        let _ = ui_tx.send(GatewayUiUpdate::DeviceBridgeStatus {
            remote: true,
            supported: false,
        });
        return;
    };
    let has_bridge = res
        .get("device_bridge")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let has_profiles = res
        .get("device_bridge_profiles")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let has_conns = res
        .get("device_bridge_connections")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    *caps_slot.lock().await = (has_bridge, has_profiles, has_conns);
    let _ = ui_tx.send(GatewayUiUpdate::DeviceBridgeStatus {
        remote: true,
        supported: has_bridge,
    });
    if !has_bridge {
        return;
    }
    let decl = authority.build_declaration_json(connection_id, has_profiles, has_conns);
    if let Err(e) = client
        .call_raw(
            "client.capabilities",
            json!({
                "server_requests": true,
                "desktop_local": false,
                "device": decl,
            }),
            10_000,
        )
        .await
    {
        log_line("WARN", &format!("device capability declaration failed: {e}"));
    }
}

fn parse_semver(s: &str) -> Option<(u64, u64, u64)> {
    let trimmed = s.trim();
    let stripped = trimmed.strip_prefix('v').unwrap_or(trimmed);
    if stripped.contains('-') || stripped.eq_ignore_ascii_case("latest") {
        return None;
    }
    let mut parts = stripped.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next()?.parse::<u64>().ok()?;
    let patch = parts.next()?.parse::<u64>().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some((major, minor, patch))
}

pub(crate) fn is_newer_semver(current: &str, candidate_tag: &str) -> bool {
    match (parse_semver(current), parse_semver(candidate_tag)) {
        (Some(cur), Some(cand)) => cand > cur,
        _ => false,
    }
}

async fn check_tinklight_github_update(
    current_version: &str,
) -> Result<Option<hermes_ui::bridge::AppUpdateInfo>, String> {
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(8))
        .user_agent(format!("Tinklight/{current_version}"))
        .build()
        .map_err(|e| e.to_string())?;
    let resp = http
        .get("https://api.github.com/repos/rossampro/tinklight/releases?per_page=5")
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if !resp.status().is_success() {
        return Err(format!("GitHub HTTP {}", resp.status()));
    }
    let val: Value = resp.json().await.map_err(|e| e.to_string())?;
    let Some(arr) = val.as_array() else {
        return Ok(None);
    };
    let mut best: Option<((u64, u64, u64), hermes_ui::bridge::AppUpdateInfo)> = None;
    for rel in arr {
        if rel.get("draft").and_then(Value::as_bool) == Some(true) {
            continue;
        }
        let Some(tag) = rel.get("tag_name").and_then(Value::as_str) else {
            continue;
        };
        let Some(ver) = parse_semver(tag) else {
            continue;
        };
        if !is_newer_semver(current_version, tag) {
            continue;
        }
        let Some(url) = rel.get("html_url").and_then(Value::as_str) else {
            continue;
        };
        if hermes_host::validate_external_url(url).is_err() {
            continue;
        }
        let (mut linux_tarball_url, mut sha256sums_url) = (None, None);
        if let Some(assets) = rel.get("assets").and_then(Value::as_array) {
            for asset in assets {
                let name = asset.get("name").and_then(Value::as_str).unwrap_or("");
                let dl = asset
                    .get("browser_download_url")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                if hermes_host::validate_external_url(dl).is_err() {
                    continue;
                }
                if name == "tinklight-linux-x86_64.tar.gz" {
                    linux_tarball_url = Some(dl.to_string());
                } else if name == "SHA256SUMS.txt" {
                    sha256sums_url = Some(dl.to_string());
                }
            }
        }
        let clean_ver = format!("{}.{}.{}", ver.0, ver.1, ver.2);
        let candidate = hermes_ui::bridge::AppUpdateInfo {
            version: clean_ver,
            tag: tag.to_string(),
            html_url: url.to_string(),
            linux_tarball_url,
            sha256sums_url,
        };
        if best.as_ref().is_none_or(|(bver, _)| ver > *bver) {
            best = Some((ver, candidate));
        }
    }
    Ok(best.map(|(_, info)| info))
}

#[cfg(any(target_os = "linux", test))]
pub(crate) fn verify_sha256_manifest(
    manifest: &str,
    asset_name: &str,
    bytes: &[u8],
) -> Result<(), String> {
    use sha2::{Digest, Sha256};
    let expected = manifest
        .lines()
        .find_map(|line| {
            let mut parts = line.split_whitespace();
            let hash = parts.next()?;
            let file = parts.next()?.trim_start_matches('*');
            (file == asset_name || file.ends_with(&format!("/{asset_name}")))
                .then(|| hash.to_ascii_lowercase())
        })
        .ok_or_else(|| format!("SHA256SUMS.txt missing entry for {asset_name}"))?;
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let actual: String = hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    if actual != expected {
        return Err(format!(
            "SHA-256 mismatch for {asset_name}: expected {expected}, got {actual}"
        ));
    }
    Ok(())
}

#[cfg(target_os = "linux")]
async fn install_linux_update(
    tarball_url: &str,
    sha256sums_url: Option<&str>,
    tag: &str,
    ui_tx: &mpsc::UnboundedSender<GatewayUiUpdate>,
) -> String {
    if let Err(e) = hermes_host::validate_external_url(tarball_url) {
        return format!("Refused update URL: {e}");
    }
    if let Some(sum_url) = sha256sums_url
        && let Err(e) = hermes_host::validate_external_url(sum_url)
    {
        return format!("Refused checksum URL: {e}");
    }
    let _ = ui_tx.send(GatewayUiUpdate::AppUpdateStatus {
        update: None,
        notice: Some(format!("Downloading Tinklight {tag}…")),
    });
    let http = match reqwest::Client::builder()
        .timeout(Duration::from_secs(120))
        .user_agent(format!("Tinklight/{}", env!("CARGO_PKG_VERSION")))
        .build()
    {
        Ok(c) => c,
        Err(e) => return format!("Update HTTP client error: {e}"),
    };
    let bytes = match http.get(tarball_url).send().await {
        Ok(r) if r.status().is_success() => match r.bytes().await {
            Ok(b) => b.to_vec(),
            Err(e) => return format!("Failed to read update tarball: {e}"),
        },
        Ok(r) => return format!("Update download failed: HTTP {}", r.status()),
        Err(e) => return format!("Update download failed: {e}"),
    };
    if let Some(sum_url) = sha256sums_url {
        let manifest = match http.get(sum_url).send().await {
            Ok(r) if r.status().is_success() => match r.text().await {
                Ok(t) => t,
                Err(e) => return format!("Failed to read SHA256SUMS.txt: {e}"),
            },
            Ok(r) => return format!("SHA256SUMS.txt download failed: HTTP {}", r.status()),
            Err(e) => return format!("SHA256SUMS.txt download failed: {e}"),
        };
        if let Err(e) = verify_sha256_manifest(&manifest, "tinklight-linux-x86_64.tar.gz", &bytes) {
            return format!("Update verification failed: {e}");
        }
    }
    let updates_dir = hermes_host::desktop_state_dir().join("updates");
    if let Err(e) = std::fs::create_dir_all(&updates_dir) {
        return format!("Failed to create updates dir: {e}");
    }
    let tarball_path = updates_dir.join("tinklight-linux-x86_64.tar.gz");
    if let Err(e) = std::fs::write(&tarball_path, &bytes) {
        return format!("Failed to write tarball: {e}");
    }
    let extract_dir = updates_dir.join("extracted");
    let _ = std::fs::remove_dir_all(&extract_dir);
    if let Err(e) = std::fs::create_dir_all(&extract_dir) {
        return format!("Failed to create extract dir: {e}");
    }
    let status = std::process::Command::new("tar")
        .args([
            "-xzf",
            tarball_path.to_string_lossy().as_ref(),
            "-C",
            extract_dir.to_string_lossy().as_ref(),
        ])
        .status();
    if !matches!(status, Ok(s) if s.success()) {
        return format!(
            "Downloaded {tag} to {}, but tar extraction failed.",
            tarball_path.display()
        );
    }
    let new_bin = extract_dir.join("tinklight");
    if !new_bin.is_file() {
        return format!(
            "Verified {tag} in {} — run ./scripts/install-arch.sh -f to install.",
            updates_dir.display()
        );
    }
    if let Ok(cur_exe) = std::env::current_exe()
        && let Some(parent) = cur_exe.parent()
    {
        let staged = parent.join(".tinklight.update.new");
        if std::fs::copy(&new_bin, &staged).is_ok() {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(&staged, std::fs::Permissions::from_mode(0o755));
            }
            if std::fs::rename(&staged, &cur_exe).is_ok() {
                return format!("Installed {tag} — restart Tinklight to apply.");
            }
            let _ = std::fs::remove_file(&staged);
        }
    }
    format!(
        "Verified {tag} in {} — run ./scripts/install-arch.sh -f to install.",
        updates_dir.display()
    )
}

#[cfg(not(target_os = "linux"))]
async fn install_linux_update(
    _tarball_url: &str,
    _sha256sums_url: Option<&str>,
    _tag: &str,
    _ui_tx: &mpsc::UnboundedSender<GatewayUiUpdate>,
) -> String {
    "In-app tarball install is Linux-only; use the Releases link.".to_string()
}

#[cfg(test)]
mod tests {
    use super::{is_newer_semver, verify_sha256_manifest};

    #[test]
    fn semver_comparison_ignores_latest_and_handles_v_prefix() {
        assert!(is_newer_semver("0.1.0", "v0.1.1"));
        assert!(is_newer_semver("0.1.0", "0.2.0"));
        assert!(!is_newer_semver("0.1.0", "v0.1.0"));
        assert!(!is_newer_semver("0.2.0", "v0.1.9"));
        assert!(!is_newer_semver("0.1.0", "latest"));
        assert!(!is_newer_semver("0.1.0", "v0.2.0-rc1"));
    }

    #[test]
    fn verify_sha256_manifest_accepts_match_and_rejects_mismatch_or_missing() {
        let data = b"hello tinklight";
        let hash = "40fa4ad931b6d5b61b5f9d49f3b8650e685a74bcd74f1dbd224e20dc9ca44f04";
        let manifest = format!("{hash}  tinklight-linux-x86_64.tar.gz\n");
        assert!(verify_sha256_manifest(&manifest, "tinklight-linux-x86_64.tar.gz", data).is_ok());
        assert!(
            verify_sha256_manifest(
                "0000000000000000000000000000000000000000000000000000000000000000  tinklight-linux-x86_64.tar.gz\n",
                "tinklight-linux-x86_64.tar.gz",
                data
            )
            .unwrap_err()
            .contains("SHA-256 mismatch")
        );
        assert!(
            verify_sha256_manifest(&manifest, "other.tar.gz", data)
                .unwrap_err()
                .contains("missing entry")
        );
    }
}
