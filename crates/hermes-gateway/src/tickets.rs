use std::collections::{HashMap, HashSet};
use std::fmt;
use std::path::{Path, PathBuf};
#[cfg(not(windows))]
use std::process::Stdio;
use std::sync::Arc;
#[cfg(not(windows))]
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use hermes_protocol::GatewayEndpoint;
use serde::{Deserialize, Serialize};
#[cfg(not(windows))]
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
#[cfg(not(windows))]
use tokio::process::{Child, ChildStdin, Command};
#[cfg(windows)]
use tokio::process::{Child, ChildStdin};
use tokio::sync::{Mutex, oneshot};

const TICKET_TIMEOUT: Duration = Duration::from_secs(10);

/// Resolve the POSIX Unix domain socket path for `gateway/control_socket.py`.
/// Prefers the redirect pointer file `gateway.sock.path` when present and non-empty.
pub fn posix_socket_path(home: &Path) -> PathBuf {
    let pointer = home.join("gateway.sock.path");
    if let Ok(raw) = std::fs::read_to_string(&pointer) {
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }
    home.join("gateway.sock")
}

#[cfg(unix)]
async fn mint_unix_socket(
    endpoint: &GatewayEndpoint,
    purpose: TicketPurpose,
    timeout: Duration,
) -> Result<Ticket, TicketError> {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    use tokio::net::UnixStream;

    let control_home = endpoint
        .control_home
        .as_deref()
        .unwrap_or(&endpoint.profile_id);
    let sock_path = posix_socket_path(Path::new(control_home));
    let mut params = serde_json::json!({
        "profile_id": endpoint.profile_id,
        "instance_id": endpoint.instance_id,
        "purpose": purpose.as_str(),
    });
    if purpose == TicketPurpose::Interactive
        && let Some(obj) = params.as_object_mut()
    {
        obj.insert("scope".to_string(), serde_json::Value::String("host".to_string()));
    }
    let request = serde_json::json!({
        "protocol": 1,
        "id": 1,
        "verb": "session-ticket",
        "params": params,
    });
    let mut line = serde_json::to_vec(&request).map_err(|e| TicketError::Failed(e.to_string()))?;
    line.push(b'\n');

    let reply_line = tokio::time::timeout(timeout, async {
        let mut stream = UnixStream::connect(&sock_path)
            .await
            .map_err(|e| TicketError::Failed(format!("unix socket connect failed: {e}")))?;
        stream
            .write_all(&line)
            .await
            .map_err(|e| TicketError::Failed(format!("unix socket write failed: {e}")))?;
        stream
            .flush()
            .await
            .map_err(|e| TicketError::Failed(format!("unix socket flush failed: {e}")))?;
        let mut reader = BufReader::new(stream);
        let mut buf = String::new();
        reader
            .read_line(&mut buf)
            .await
            .map_err(|e| TicketError::Failed(format!("unix socket read failed: {e}")))?;
        Ok::<String, TicketError>(buf)
    })
    .await
    .map_err(|_| TicketError::Timeout)??;

    let reply: serde_json::Value = serde_json::from_str(&reply_line)
        .map_err(|_| TicketError::Failed("Invalid gateway ticket response".to_string()))?;
    if reply.get("ok").and_then(|v| v.as_bool()) == Some(false) {
        let err = reply
            .get("error")
            .and_then(|v| v.as_str())
            .unwrap_or("ticket_failed");
        if err.contains("bootstrap binding rejected") || err == "ticket_binding_rejected" {
            return Err(TicketError::BindingRejected(endpoint.profile_id.clone()));
        }
        return Err(TicketError::Failed(err.to_string()));
    }
    let ok = reply.get("ok").and_then(|v| v.as_bool()) == Some(true)
        && reply.get("protocol").and_then(|v| v.as_u64()) == Some(1)
        && reply.get("id").and_then(|v| v.as_u64()) == Some(1);
    let result = reply.get("result");
    let inst_ok = result
        .and_then(|r| r.get("instance_id"))
        .and_then(|v| v.as_str())
        == Some(endpoint.instance_id.as_str());
    let prof_ok = result
        .and_then(|r| r.get("profile_id"))
        .and_then(|v| v.as_str())
        == Some(endpoint.profile_id.as_str());
    let ticket = result
        .and_then(|r| r.get("ticket"))
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty());
    if !ok || !inst_ok || !prof_ok {
        return Err(TicketError::Failed(
            "Invalid gateway ticket response".to_string(),
        ));
    }
    let Some(t) = ticket else {
        return Err(TicketError::Failed(
            "Invalid gateway ticket response".to_string(),
        ));
    };
    Ok(Ticket::new(t.to_string()))
}

#[cfg(not(windows))]
const TICKET_SCRIPT: &str = r#"
import json, os, sys
from contextlib import redirect_stdout
from pathlib import Path
from types import SimpleNamespace
with redirect_stdout(sys.stderr):
    from hermes_cli.gateway_client import _session_ticket
    from hermes_cli.gateway_runtime_discovery import DiscoveryError, _private_node
while True:
    line = sys.stdin.buffer.readline(65537)
    if not line:
        break
    if len(line) > 65536 or not line.endswith(b'\n'):
        break
    request = json.loads(line)
    try:
        with redirect_stdout(sys.stderr):
            endpoint = SimpleNamespace(**{'control_home': None, **request['endpoint']})
            home = Path(endpoint.profile_id)
            if str(home.resolve()) != endpoint.profile_id or endpoint.runtime_protocol != 1:
                raise ValueError('invalid ticket endpoint')
            if os.name != 'nt':
                _private_node(home, kind='directory', home=True)
            ticket = _session_ticket(home, endpoint, purpose=request['purpose'],
                                     scope='host' if request['purpose'] == 'interactive' else None)
        reply = {'id': request['id'], 'ticket': ticket}
    except DiscoveryError as exc:
        reply = {'id': request['id'], 'error': exc.reason}
    except Exception:
        reply = {'id': request['id'], 'error': 'ticket_failed'}
    print(json.dumps(reply), flush=True)
"#;

/// Single-use gateway ticket. `Debug` is always redacted so secrets never leak to logs.
#[derive(Clone)]
pub struct Ticket(String);

impl Ticket {
    pub fn new(raw: String) -> Self {
        Self(raw)
    }

    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Ticket {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Ticket([REDACTED])")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TicketPurpose {
    #[serde(rename = "interactive")]
    Interactive,
    #[serde(rename = "native-http")]
    NativeHttp,
    #[serde(rename = "native-profile-create")]
    NativeProfileCreate,
    #[serde(rename = "native-profile-registry")]
    NativeProfileRegistry,
}

impl TicketPurpose {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Interactive => "interactive",
            Self::NativeHttp => "native-http",
            Self::NativeProfileCreate => "native-profile-create",
            Self::NativeProfileRegistry => "native-profile-registry",
        }
    }
}

/// Match `apps/desktop/electron/local-gateway.ts::nativeGrantPurpose`.
pub fn native_grant_purpose(path: &str, method: &str) -> TicketPurpose {
    let verb = method.to_ascii_uppercase();
    let trimmed = path.split('?').next().unwrap_or(path).trim_end_matches('/');
    if verb == "POST" && trimmed == "/api/profiles" {
        return TicketPurpose::NativeProfileCreate;
    }
    if (verb == "PATCH" || verb == "DELETE")
        && let Some(suffix) = trimmed.strip_prefix("/api/profiles/")
        && !suffix.is_empty()
        && !suffix.contains('/')
        && !matches!(suffix, "active" | "import" | "sessions")
    {
        return TicketPurpose::NativeProfileRegistry;
    }
    TicketPurpose::NativeHttp
}

/// Route a local shared-primary endpoint to a sibling profile home.
pub fn routed_endpoint(endpoint: &GatewayEndpoint, profile: &str) -> Result<GatewayEndpoint, TicketError> {
    let p = profile.trim();
    if p.is_empty() || p == "current" {
        return Ok(endpoint.clone());
    }
    let own_path = Path::new(&endpoint.profile_id);
    let own_name = if own_path.parent().and_then(Path::file_name).and_then(|s| s.to_str()) == Some("profiles") {
        own_path.file_name().and_then(|s| s.to_str()).unwrap_or("default")
    } else {
        "default"
    };
    if p == own_name {
        return Ok(endpoint.clone());
    }
    let valid_chars = p
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphanumeric())
        && p.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'));
    if !valid_chars {
        return Err(TicketError::InvalidProfileRoute(p.to_string()));
    }
    let root = if own_path.parent().and_then(Path::file_name).and_then(|s| s.to_str()) == Some("profiles") {
        own_path
            .parent()
            .and_then(Path::parent)
            .unwrap_or(own_path)
    } else {
        own_path
    };
    let target = if p == "default" {
        root.to_path_buf()
    } else {
        root.join("profiles").join(p)
    };
    let mut routed = endpoint.clone();
    routed.control_home = endpoint
        .control_home
        .clone()
        .or_else(|| Some(endpoint.profile_id.clone()));
    routed.profile_id = target.display().to_string();
    Ok(routed)
}

#[derive(Debug, thiserror::Error)]
pub enum TicketError {
    #[error("python runtime for ticket bridge not found")]
    PythonNotFound,
    #[error("invalid profile route: {0}")]
    InvalidProfileRoute(String),
    #[error("gateway does not serve profile '{0}'")]
    BindingRejected(String),
    #[error("gateway ticket bootstrap failed: {0}")]
    Failed(String),
    #[error("gateway ticket request timed out")]
    Timeout,
}

impl TicketError {
    pub fn is_stale_owner(&self) -> bool {
        matches!(self, Self::Failed(_) | Self::Timeout)
    }
}

#[cfg_attr(windows, allow(dead_code))]
fn find_hermes_pythonpath() -> Option<PathBuf> {
    let has_cli = |dir: &Path| dir.join("hermes_cli").join("gateway_client.py").is_file();
    if let Ok(env_root) = std::env::var("HERMES_REPO_ROOT") {
        let p = PathBuf::from(env_root);
        if has_cli(&p) {
            return Some(p);
        }
    }
    for start in [
        std::env::current_dir().ok(),
        std::env::current_exe()
            .ok()
            .and_then(|e| e.parent().map(Path::to_path_buf)),
    ]
    .into_iter()
    .flatten()
    {
        for anc in start.ancestors() {
            if has_cli(anc) {
                return Some(anc.to_path_buf());
            }
        }
    }
    None
}

#[cfg_attr(windows, allow(dead_code))]
fn find_python_for_hermes() -> Result<PathBuf, TicketError> {
    if let Ok(p) = std::env::var("HERMES_PYTHON") {
        let pb = PathBuf::from(p);
        if pb.is_file() {
            return Ok(pb);
        }
    }
    if let Ok(hermes_bin) = crate::ensure::find_hermes_binary()
        && let Some(dir) = hermes_bin.parent()
    {
        for name in ["python.exe", "python3.exe", "python"] {
            let cand = dir.join(name);
            if cand.is_file() {
                return Ok(cand);
            }
        }
    }
    for name in ["python3", "python"] {
        if let Ok(p) = which::which(name) {
            return Ok(p);
        }
    }
    Err(TicketError::PythonNotFound)
}

type PendingMap = HashMap<u64, oneshot::Sender<Result<Ticket, TicketError>>>;

#[cfg_attr(windows, allow(dead_code))]
struct BridgeInner {
    stdin: ChildStdin,
    _child: Child,
}

/// Persistent single Python ticket helper shared across all local profiles.
pub struct TicketBridge {
    #[cfg_attr(windows, allow(dead_code))]
    inner: Mutex<Option<BridgeInner>>,
    #[cfg_attr(windows, allow(dead_code))]
    pending: Arc<Mutex<PendingMap>>,
    #[cfg_attr(windows, allow(dead_code))]
    withdrawn: Arc<Mutex<HashSet<u64>>>,
    #[cfg(not(windows))]
    seq: AtomicU64,
    #[cfg_attr(windows, allow(dead_code))]
    python_path: Option<PathBuf>,
    ssh_client: Mutex<Option<Arc<crate::ssh_tunnel::SshTicketClient>>>,
}

impl Default for TicketBridge {
    fn default() -> Self {
        Self::new()
    }
}

impl TicketBridge {
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(None),
            pending: Arc::new(Mutex::new(HashMap::new())),
            withdrawn: Arc::new(Mutex::new(HashSet::new())),
            #[cfg(not(windows))]
            seq: AtomicU64::new(1),
            python_path: None,
            ssh_client: Mutex::new(None),
        }
    }

    pub async fn set_ssh_client(&self, client: Option<Arc<crate::ssh_tunnel::SshTicketClient>>) {
        *self.ssh_client.lock().await = client;
    }

    /// Mint a ticket for either a local gateway endpoint or an active SSH `tickets --serve` session.
    pub async fn mint_for_profile(
        &self,
        endpoint: &GatewayEndpoint,
        profile: Option<&str>,
        purpose: TicketPurpose,
    ) -> Result<Ticket, TicketError> {
        if endpoint.transport.as_deref() == Some("ssh") {
            let client = self
                .ssh_client
                .lock()
                .await
                .clone()
                .ok_or_else(|| TicketError::Failed("SSH ticket channel disconnected".to_string()))?;
            return client.mint(purpose, profile).await;
        }
        let routed = routed_endpoint(endpoint, profile.unwrap_or("default"))?;
        self.mint(&routed, purpose).await
    }

    #[cfg(not(windows))]
    async fn ensure_started(&self) -> Result<(), TicketError> {
        let mut guard = self.inner.lock().await;
        if guard.is_some() {
            return Ok(());
        }
        let python = match &self.python_path {
            Some(p) => p.clone(),
            None => find_python_for_hermes()?,
        };
        let mut cmd = Command::new(&python);
        cmd.args(["-P", "-u", "-c", TICKET_SCRIPT])
            .env("PYTHONIOENCODING", "utf-8")
            .env("PYTHONUTF8", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        if let Some(pp) = find_hermes_pythonpath() {
            cmd.env("PYTHONPATH", pp);
        }

        let mut child = cmd
            .spawn()
            .map_err(|e| TicketError::Failed(format!("spawn python: {e}")))?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| TicketError::Failed("missing stdin".to_string()))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| TicketError::Failed("missing stdout".to_string()))?;

        let pending = self.pending.clone();
        let withdrawn = self.withdrawn.clone();
        tokio::spawn(async move {
            let mut lines = BufReader::new(stdout).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                let Ok(val) = serde_json::from_str::<serde_json::Value>(&line) else {
                    break;
                };
                let Some(id) = val.get("id").and_then(|v| v.as_u64()) else {
                    break;
                };
                let waiter = pending.lock().await.remove(&id);
                let Some(tx) = waiter else {
                    if withdrawn.lock().await.remove(&id) {
                        continue;
                    }
                    break;
                };
                let res = if let Some(t) = val.get("ticket").and_then(|v| v.as_str()).filter(|s| !s.is_empty()) {
                    Ok(Ticket::new(t.to_string()))
                } else {
                    match val.get("error").and_then(|v| v.as_str()) {
                        Some("ticket_binding_rejected") => {
                            Err(TicketError::BindingRejected("profile".to_string()))
                        }
                        Some(other) => Err(TicketError::Failed(other.to_string())),
                        None => Err(TicketError::Failed("empty ticket reply".to_string())),
                    }
                };
                let _ = tx.send(res);
            }
            // Drain any remaining waiters on EOF/error.
            let mut map = pending.lock().await;
            for (_, tx) in map.drain() {
                let _ = tx.send(Err(TicketError::Failed("ticket bridge exited".to_string())));
            }
        });

        *guard = Some(BridgeInner {
            stdin,
            _child: child,
        });
        Ok(())
    }

    pub async fn mint(
        &self,
        endpoint: &GatewayEndpoint,
        purpose: TicketPurpose,
    ) -> Result<Ticket, TicketError> {
        #[cfg(windows)]
        {
            let ep = endpoint.clone();
            tokio::task::spawn_blocking(move || {
                crate::win32_pipe::mint_win32_pipe(&ep, purpose, TICKET_TIMEOUT)
            })
            .await
            .map_err(|e| TicketError::Failed(format!("pipe task join: {e}")))?
        }
        #[cfg(not(windows))]
        {
            #[cfg(unix)]
            if let Ok(ticket) = mint_unix_socket(endpoint, purpose, TICKET_TIMEOUT).await {
                return Ok(ticket);
            }
            self.mint_via_python(endpoint, purpose).await
        }
    }

    #[cfg(not(windows))]
    async fn mint_via_python(
        &self,
        endpoint: &GatewayEndpoint,
        purpose: TicketPurpose,
    ) -> Result<Ticket, TicketError> {
        self.ensure_started().await?;
        let id = self.seq.fetch_add(1, Ordering::Relaxed);
        let payload = serde_json::json!({
            "id": id,
            "endpoint": {
                "profile_id": endpoint.profile_id,
                "instance_id": endpoint.instance_id,
                "runtime_protocol": endpoint.runtime_protocol,
                "control_home": endpoint.control_home,
            },
            "purpose": purpose.as_str(),
        });
        let mut line = serde_json::to_string(&payload)
            .map_err(|e| TicketError::Failed(e.to_string()))?;
        line.push('\n');

        let (tx, rx) = oneshot::channel();
        self.pending.lock().await.insert(id, tx);

        let write_res = {
            let mut guard = self.inner.lock().await;
            if let Some(inner) = guard.as_mut() {
                inner
                    .stdin
                    .write_all(line.as_bytes())
                    .await
                    .and(inner.stdin.flush().await)
            } else {
                Err(std::io::Error::new(
                    std::io::ErrorKind::BrokenPipe,
                    "ticket bridge closed",
                ))
            }
        };
        if let Err(e) = write_res {
            self.pending.lock().await.remove(&id);
            *self.inner.lock().await = None;
            return Err(TicketError::Failed(e.to_string()));
        }

        match tokio::time::timeout(TICKET_TIMEOUT, rx).await {
            Ok(Ok(res)) => res,
            Ok(Err(_)) => Err(TicketError::Failed("waiter dropped".to_string())),
            Err(_) => {
                if self.pending.lock().await.remove(&id).is_some() {
                    self.withdrawn.lock().await.insert(id);
                }
                Err(TicketError::Timeout)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn posix_socket_path_prefers_pointer_file_and_falls_back() {
        let dir = std::env::temp_dir().join(format!("tinklight_sock_test_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        assert_eq!(posix_socket_path(&dir), dir.join("gateway.sock"));

        let pointer = dir.join("gateway.sock.path");
        std::fs::write(&pointer, "/tmp/custom-hermes.sock\n").unwrap();
        assert_eq!(
            posix_socket_path(&dir),
            PathBuf::from("/tmp/custom-hermes.sock")
        );

        let _ = std::fs::remove_file(&pointer);
        let _ = std::fs::remove_dir(&dir);
    }
}
