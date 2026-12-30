use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use hermes_gateway::{
    ConnectionKind, ConnectionRegistry, ConnectionState, GatewayHttpClient, GatewayWsClient,
    SavedConnection, SshGatewaySession, SshTunnelGuard, TicketBridge, TicketPurpose,
    ensure_local_gateway, find_hermes_binary, remote_api_origin, resolve_remote_ws_url,
};
use hermes_host::{Win32TrayHost, hermes_home, log_line};
use hermes_protocol::{
    ActiveSessionsResult, CommandsCatalogResult, GatewayEndpoint, ModelOptionsResult,
    ProfilesListResult, SessionResumeParams, SessionResumeResult, decode_base64,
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
    let ui_srq = ui_tx.clone();
    tokio::spawn(async move {
        while let Some(req) = srq_rx.recv().await {
            let _ = ui_srq.send(GatewayUiUpdate::ServerRequest(req));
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
                       tx: mpsc::UnboundedSender<GatewayUiUpdate>| async move {
        ic.store(false, Ordering::Release);
        let is_local = remote_conn.is_none() && pre_ep.is_none() && ws_ovr.is_none();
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
                connect_task = Some(tokio::spawn(async move {
                    try_connect(prof, ws_ovr, tok, remote_conn, pre_ep, cl, tk, http_rc, ep_slot, ic, tx).await;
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
                connect_task = Some(tokio::spawn(async move {
                    try_connect(prof, ws_ovr, tok, remote_conn, pre_ep, cl, tk, http_rc, ep_slot, ic, tx).await;
                }));
            }
            AppCommand::SwitchConnection { connection, token } => {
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
                connect_task = Some(tokio::spawn(async move {
                    try_connect(prof, ws_ovr, tok, remote_conn, pre_ep, cl, tk, http_rc, ep_slot, ic, tx).await;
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
