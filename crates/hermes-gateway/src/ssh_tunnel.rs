use std::collections::HashMap;
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use hermes_protocol::GatewayEndpoint;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;
use tokio::process::{Child, ChildStdin, Command};
use tokio::sync::{Mutex, oneshot};
use url::Url;

use crate::connections::SavedConnection;
use crate::tickets::{Ticket, TicketError, TicketPurpose};

const DEFAULT_REMOTE_GATEWAY_PORT: u16 = 9120;
const SSH_HELLO_TIMEOUT: Duration = Duration::from_secs(15);
const SSH_TICKET_TIMEOUT: Duration = Duration::from_secs(10);

fn validate_ssh_target(conn: &SavedConnection) -> Result<String, String> {
    let host = conn
        .ssh_host
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "SSH connection is missing a host".to_string())?;
    if host.starts_with('-') || host.chars().any(char::is_whitespace) {
        return Err("Invalid SSH host".to_string());
    }
    match conn
        .ssh_user
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(user) => {
            if user.starts_with('-') || user.chars().any(char::is_whitespace) {
                return Err("Invalid SSH user".to_string());
            }
            Ok(format!("{user}@{host}"))
        }
        None => Ok(host.to_string()),
    }
}

fn push_common_ssh_opts(args: &mut Vec<String>, conn: &SavedConnection) {
    args.extend([
        "-o".to_string(),
        "BatchMode=yes".to_string(),
        "-o".to_string(),
        "StrictHostKeyChecking=accept-new".to_string(),
        "-o".to_string(),
        "ServerAliveInterval=30".to_string(),
    ]);
    if let Some(port) = conn.ssh_port {
        args.push("-p".to_string());
        args.push(port.to_string());
    }
    if let Some(key) = conn
        .ssh_key_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        args.push("-i".to_string());
        args.push(key.to_string());
    }
}

/// Build safe `ssh` arguments to run a remote command without shell injection.
pub fn build_ssh_exec_args(
    conn: &SavedConnection,
    remote_args: &[&str],
) -> Result<Vec<String>, String> {
    let target = validate_ssh_target(conn)?;
    let mut args = Vec::new();
    push_common_ssh_opts(&mut args, conn);
    args.push(target);
    for a in remote_args {
        args.push((*a).to_string());
    }
    Ok(args)
}

/// Build safe `ssh` port-forwarding arguments for a loopback tunnel to `remote_port`.
pub fn build_ssh_forward_args(
    conn: &SavedConnection,
    local_port: u16,
    remote_port: u16,
) -> Result<Vec<String>, String> {
    let target = validate_ssh_target(conn)?;
    let mut args = vec!["-N".to_string()];
    push_common_ssh_opts(&mut args, conn);
    args.extend([
        "-o".to_string(),
        "ExitOnForwardFailure=yes".to_string(),
        "-L".to_string(),
        format!("127.0.0.1:{local_port}:127.0.0.1:{remote_port}"),
        target,
    ]);
    Ok(args)
}

/// Build safe `ssh` port-forwarding arguments using `conn.ssh_remote_port` or the default port.
pub fn build_ssh_args(conn: &SavedConnection, local_port: u16) -> Result<Vec<String>, String> {
    let remote_port = conn.ssh_remote_port.unwrap_or(DEFAULT_REMOTE_GATEWAY_PORT);
    build_ssh_forward_args(conn, local_port, remote_port)
}

/// Extract the numeric port from a loopback `http://127.0.0.1:<port>` origin.
pub fn extract_loopback_port(api_origin: &str) -> Result<u16, String> {
    let parsed = Url::parse(api_origin.trim())
        .map_err(|e| format!("Invalid gateway api_origin '{api_origin}': {e}"))?;
    let host_ok = matches!(
        parsed.host_str(),
        Some("127.0.0.1") | Some("[::1]") | Some("::1") | Some("localhost")
    );
    if !host_ok {
        return Err(format!("Gateway api_origin is not loopback: {api_origin}"));
    }
    parsed
        .port()
        .ok_or_else(|| format!("Gateway api_origin missing port: {api_origin}"))
}

/// Parse the opening line emitted by `hermes gateway tickets --serve --json`.
pub fn parse_tickets_hello(line: &str) -> Result<GatewayEndpoint, String> {
    let val: Value = serde_json::from_str(line.trim())
        .map_err(|e| format!("Invalid tickets --serve hello JSON: {e}"))?;
    match val.get("type").and_then(Value::as_str) {
        Some("hello") => {
            let proto = val.get("protocol").and_then(Value::as_u64).unwrap_or(0);
            if proto != 1 {
                return Err(format!("Unsupported gateway tickets protocol {proto}"));
            }
            let ep_val = val
                .get("endpoint")
                .cloned()
                .ok_or_else(|| "tickets --serve hello missing endpoint".to_string())?;
            serde_json::from_value::<GatewayEndpoint>(ep_val)
                .map_err(|e| format!("Invalid endpoint in tickets --serve hello: {e}"))
        }
        Some("error") => {
            let msg = val
                .pointer("/error/message")
                .and_then(Value::as_str)
                .unwrap_or("remote gateway not attachable");
            Err(msg.to_string())
        }
        other => Err(format!("Unexpected tickets --serve greeting: {other:?}")),
    }
}

/// Parse one reply line from `hermes gateway tickets --serve --json`.
pub fn parse_ticket_reply(line: &str) -> Result<(u64, Result<Ticket, TicketError>), String> {
    let val: Value = serde_json::from_str(line.trim())
        .map_err(|e| format!("Invalid ticket reply JSON: {e}"))?;
    let id = val
        .get("id")
        .and_then(Value::as_u64)
        .ok_or_else(|| "Ticket reply missing numeric id".to_string())?;
    let ok = val.get("ok").and_then(Value::as_bool).unwrap_or(false);
    if ok {
        let raw = val
            .get("ticket")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| "Ticket reply ok=true missing ticket".to_string())?;
        return Ok((id, Ok(Ticket::new(raw.to_string()))));
    }
    let code = val
        .pointer("/error/code")
        .and_then(Value::as_str)
        .unwrap_or("ticket_unavailable");
    let msg = val
        .pointer("/error/message")
        .and_then(Value::as_str)
        .unwrap_or(code);
    let err = if code == "profile_not_served" {
        TicketError::BindingRejected(msg.to_string())
    } else {
        TicketError::Failed(msg.to_string())
    };
    Ok((id, Err(err)))
}

type SshPendingMap = HashMap<u64, oneshot::Sender<Result<Ticket, TicketError>>>;

/// Persistent `ssh <host> hermes gateway tickets --serve --json` ticket channel.
pub struct SshTicketClient {
    stdin: Mutex<ChildStdin>,
    pending: Arc<Mutex<SshPendingMap>>,
    seq: AtomicU64,
    _child: Mutex<Child>,
}

impl SshTicketClient {
    pub async fn start(conn: &SavedConnection) -> Result<(Self, GatewayEndpoint), String> {
        let args = build_ssh_exec_args(conn, &["hermes", "gateway", "tickets", "--serve", "--json"])?;
        let mut cmd = Command::new("ssh");
        cmd.args(&args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        #[cfg(windows)]
        {
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        let mut child = cmd
            .spawn()
            .map_err(|e| format!("Could not spawn ssh for ticket bridge: {e}"))?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| "SSH ticket bridge missing stdin".to_string())?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| "SSH ticket bridge missing stdout".to_string())?;
        let mut lines = BufReader::new(stdout).lines();

        let hello_line = tokio::time::timeout(SSH_HELLO_TIMEOUT, lines.next_line())
            .await
            .map_err(|_| "Timed out waiting for remote `hermes gateway tickets --serve`".to_string())?
            .map_err(|e| format!("Failed reading SSH ticket hello: {e}"))?
            .ok_or_else(|| "Remote `hermes gateway tickets --serve` closed before greeting".to_string())?;
        let endpoint = parse_tickets_hello(&hello_line)?;

        let pending: Arc<Mutex<SshPendingMap>> = Arc::new(Mutex::new(HashMap::new()));
        let pending_reader = pending.clone();
        tokio::spawn(async move {
            while let Ok(Some(line)) = lines.next_line().await {
                let Ok((id, res)) = parse_ticket_reply(&line) else {
                    break;
                };
                if let Some(tx) = pending_reader.lock().await.remove(&id) {
                    let _ = tx.send(res);
                }
            }
            let mut map = pending_reader.lock().await;
            for (_, tx) in map.drain() {
                let _ = tx.send(Err(TicketError::Failed(
                    "SSH ticket channel closed".to_string(),
                )));
            }
        });

        Ok((
            Self {
                stdin: Mutex::new(stdin),
                pending,
                seq: AtomicU64::new(1),
                _child: Mutex::new(child),
            },
            endpoint,
        ))
    }

    pub async fn mint(
        &self,
        purpose: TicketPurpose,
        profile: Option<&str>,
    ) -> Result<Ticket, TicketError> {
        let id = self.seq.fetch_add(1, Ordering::Relaxed);
        let mut payload = json!({
            "id": id,
            "purpose": purpose.as_str(),
        });
        if purpose != TicketPurpose::Interactive
            && let Some(p) = profile.map(str::trim).filter(|s| !s.is_empty() && *s != "default" && *s != "current")
        {
            payload["profile"] = json!(p);
        }
        let mut line =
            serde_json::to_string(&payload).map_err(|e| TicketError::Failed(e.to_string()))?;
        line.push('\n');

        let (tx, rx) = oneshot::channel();
        self.pending.lock().await.insert(id, tx);
        let write_res = {
            let mut stdin = self.stdin.lock().await;
            stdin
                .write_all(line.as_bytes())
                .await
                .and(stdin.flush().await)
        };
        if let Err(e) = write_res {
            self.pending.lock().await.remove(&id);
            return Err(TicketError::Failed(format!("SSH ticket write failed: {e}")));
        }

        match tokio::time::timeout(SSH_TICKET_TIMEOUT, rx).await {
            Ok(Ok(res)) => res,
            Ok(Err(_)) => Err(TicketError::Failed("SSH ticket waiter dropped".to_string())),
            Err(_) => {
                self.pending.lock().await.remove(&id);
                Err(TicketError::Timeout)
            }
        }
    }
}

/// Active native `ssh` loopback tunnel killed automatically on drop.
pub struct SshTunnelGuard {
    pub local_port: u16,
    child: Child,
}

impl SshTunnelGuard {
    pub async fn start(conn: &SavedConnection) -> Result<Self, String> {
        let remote_port = conn.ssh_remote_port.unwrap_or(DEFAULT_REMOTE_GATEWAY_PORT);
        Self::start_with_port(conn, remote_port).await
    }

    pub async fn start_with_port(conn: &SavedConnection, remote_port: u16) -> Result<Self, String> {
        let local_port = {
            let listener = std::net::TcpListener::bind("127.0.0.1:0")
                .map_err(|e| format!("Could not reserve loopback port: {e}"))?;
            listener
                .local_addr()
                .map_err(|e| format!("Could not read loopback port: {e}"))?
                .port()
        };

        let args = build_ssh_forward_args(conn, local_port, remote_port)?;
        let mut cmd = Command::new("ssh");
        cmd.args(&args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        #[cfg(windows)]
        {
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }

        let mut child = cmd
            .spawn()
            .map_err(|e| format!("Could not spawn ssh: {e}"))?;

        let deadline = Instant::now() + Duration::from_secs(5);
        let addr = format!("127.0.0.1:{local_port}");
        loop {
            if let Ok(Some(status)) = child.try_wait() {
                return Err(format!("SSH tunnel exited early ({status})"));
            }
            if TcpStream::connect(&addr).await.is_ok() {
                return Ok(Self { local_port, child });
            }
            if Instant::now() >= deadline {
                let _ = child.kill().await;
                return Err("Timed out waiting for SSH loopback tunnel".to_string());
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    pub fn ws_url(&self) -> String {
        format!("ws://127.0.0.1:{}/api/ws", self.local_port)
    }

    pub fn is_alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }
}

/// Combined SSH gateway session: `tickets --serve` channel + dynamic loopback tunnel.
pub struct SshGatewaySession {
    pub tunnel: SshTunnelGuard,
    pub tickets: Arc<SshTicketClient>,
    pub endpoint: GatewayEndpoint,
}

impl SshGatewaySession {
    pub async fn connect(conn: &SavedConnection) -> Result<Self, String> {
        let (ticket_client, mut endpoint) = SshTicketClient::start(conn).await?;
        let remote_port = match conn.ssh_remote_port {
            Some(p) => p,
            None => extract_loopback_port(&endpoint.api_origin)?,
        };
        let tunnel = SshTunnelGuard::start_with_port(conn, remote_port).await?;
        endpoint.api_origin = format!("http://127.0.0.1:{}", tunnel.local_port);
        endpoint.transport = Some("ssh".to_string());
        Ok(Self {
            tunnel,
            tickets: Arc::new(ticket_client),
            endpoint,
        })
    }

    pub fn ws_url(&self) -> String {
        self.tunnel.ws_url()
    }

    pub fn is_alive(&mut self) -> bool {
        self.tunnel.is_alive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::connections::ConnectionKind;

    #[test]
    fn build_ssh_args_formats_forward_and_rejects_option_injection() {
        let conn = SavedConnection {
            id: "s1".into(),
            label: "Dev".into(),
            kind: ConnectionKind::Ssh,
            ws_url: None,
            api_origin: None,
            profile: None,
            ssh_host: Some("dev.internal".into()),
            ssh_user: Some("alice".into()),
            ssh_port: Some(2222),
            ssh_key_path: Some("C:/keys/id_ed25519".into()),
            ssh_remote_port: Some(9200),
            ..SavedConnection::local_default()
        };
        let args = build_ssh_args(&conn, 41234).unwrap();
        assert!(args.contains(&"127.0.0.1:41234:127.0.0.1:9200".to_string()));
        assert!(args.contains(&"2222".to_string()));
        assert!(args.contains(&"C:/keys/id_ed25519".to_string()));
        assert_eq!(args.last().map(String::as_str), Some("alice@dev.internal"));

        let mut bad = conn;
        bad.ssh_host = Some("-oProxyCommand=calc".into());
        assert!(build_ssh_args(&bad, 41234).is_err());
    }

    #[test]
    fn build_ssh_exec_args_and_parsers_work() {
        let conn = SavedConnection {
            id: "s2".into(),
            label: "Win11".into(),
            kind: ConnectionKind::Ssh,
            ws_url: None,
            api_origin: None,
            profile: None,
            ssh_host: Some("192.168.1.50".into()),
            ssh_user: Some("Ross".into()),
            ssh_port: Some(22),
            ssh_key_path: None,
            ssh_remote_port: None,
            ..SavedConnection::local_default()
        };
        let args =
            build_ssh_exec_args(&conn, &["hermes", "gateway", "tickets", "--serve", "--json"])
                .unwrap();
        assert!(args.contains(&"Ross@192.168.1.50".to_string()));
        assert_eq!(
            &args[args.len() - 5..],
            &["hermes", "gateway", "tickets", "--serve", "--json"]
        );

        assert_eq!(extract_loopback_port("http://127.0.0.1:41234").unwrap(), 41234);
        assert!(extract_loopback_port("http://example.com:41234").is_err());

        let hello = r#"{"type":"hello","protocol":1,"endpoint":{"profile_id":"/h","instance_id":"i1","authority_epoch":1,"runtime_protocol":1,"api_origin":"http://127.0.0.1:49111","capabilities":["session-authority-v1"],"supervisor":"manual"}}"#;
        let ep = parse_tickets_hello(hello).unwrap();
        assert_eq!(ep.instance_id, "i1");
        assert_eq!(extract_loopback_port(&ep.api_origin).unwrap(), 49111);

        let err_hello = r#"{"type":"error","error":{"code":"missing","message":"no gateway"}}"#;
        assert_eq!(parse_tickets_hello(err_hello).unwrap_err(), "no gateway");

        let (id, res) = parse_ticket_reply(r#"{"id":7,"ok":true,"ticket":"abc123"}"#).unwrap();
        assert_eq!(id, 7);
        assert_eq!(res.unwrap().expose(), "abc123");

        let (id, res) = parse_ticket_reply(
            r#"{"id":8,"ok":false,"error":{"code":"profile_not_served","message":"nope"}}"#,
        )
        .unwrap();
        assert_eq!(id, 8);
        assert!(matches!(res, Err(TicketError::BindingRejected(_))));
    }
}
