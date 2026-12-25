use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use hermes_protocol::{GatewayEndpoint, GatewayEnsurePayload};
use tokio::io::AsyncReadExt;
use tokio::process::Command;
use url::Url;

const ENSURE_TIMEOUT: Duration = Duration::from_secs(75);
const MAX_STDOUT_BYTES: usize = 65_536;
const MAX_STDERR_BYTES: usize = 4_096;
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Debug, thiserror::Error)]
pub enum EnsureError {
    #[error("hermes binary not found; set HERMES_BIN or install hermes on PATH")]
    BinaryNotFound,
    #[error("failed to run hermes gateway ensure: {0}")]
    Spawn(String),
    #[error("hermes gateway ensure timed out")]
    Timeout,
    #[error("hermes gateway ensure produced no result (exit {code}){detail}")]
    NoResult { code: i32, detail: String },
    #[error("gateway {state} ({reason_code}){detail} — run `hermes gateway {recovery}`")]
    NotReady {
        state: String,
        reason_code: String,
        detail: String,
        recovery: &'static str,
    },
    #[error("invalid local gateway endpoint: {0}")]
    InvalidEndpoint(String),
}

pub fn find_hermes_binary() -> Result<PathBuf, EnsureError> {
    if let Ok(override_path) = std::env::var("HERMES_BIN") {
        let p = PathBuf::from(override_path);
        if p.is_file() {
            return Ok(p);
        }
    }
    if let Ok(p) = which::which("hermes") {
        return Ok(p);
    }
    #[cfg(windows)]
    if let Ok(local_app_data) = std::env::var("LOCALAPPDATA") {
        let win_apps = PathBuf::from(local_app_data)
            .join("Microsoft")
            .join("WindowsApps")
            .join("hermes.exe");
        if win_apps.is_file() {
            return Ok(win_apps);
        }
    }
    Err(EnsureError::BinaryNotFound)
}

/// Validate that a local gateway endpoint is strictly loopback and session-authority capable.
pub fn assert_local_gateway_endpoint(ep: &GatewayEndpoint) -> Result<(), EnsureError> {
    let origin = Url::parse(&ep.api_origin)
        .map_err(|e| EnsureError::InvalidEndpoint(format!("bad api_origin: {e}")))?;
    let scheme_ok = matches!(origin.scheme(), "http" | "https");
    let host_ok = matches!(origin.host_str(), Some("127.0.0.1") | Some("[::1]") | Some("::1"));
    let clean_origin = origin.username().is_empty()
        && origin.password().is_none()
        && origin.path() == "/"
        && origin.query().is_none()
        && origin.fragment().is_none()
        && origin.port().is_some();
    if !scheme_ok || !host_ok || !clean_origin {
        return Err(EnsureError::InvalidEndpoint(format!(
            "origin must be bare loopback http(s)://127.0.0.1:<port>, got {}",
            ep.api_origin
        )));
    }
    if ep.runtime_protocol != 1 {
        return Err(EnsureError::InvalidEndpoint(format!(
            "unsupported runtime_protocol {}",
            ep.runtime_protocol
        )));
    }
    if ep.instance_id.is_empty() || ep.profile_id.is_empty() {
        return Err(EnsureError::InvalidEndpoint(
            "missing instance_id or profile_id".to_string(),
        ));
    }
    if !ep.capabilities.iter().any(|c| c == "session-authority-v1") {
        return Err(EnsureError::InvalidEndpoint(
            "endpoint lacks session-authority-v1 capability".to_string(),
        ));
    }
    Ok(())
}

/// Parse the JSON line printed by `hermes gateway ensure --json`.
pub fn parse_gateway_ensure_output(
    exit_code: i32,
    stdout: &str,
    stderr: &str,
) -> Result<(GatewayEndpoint, Option<String>), EnsureError> {
    let payload: GatewayEnsurePayload = serde_json::from_str(stdout.trim()).map_err(|_| {
        let tail = stderr
            .lines()
            .rev()
            .find(|l| !l.trim().is_empty())
            .map(|l| format!(": {}", l.trim()))
            .unwrap_or_default();
        EnsureError::NoResult {
            code: exit_code,
            detail: tail,
        }
    })?;

    let is_restart_wait = payload.state == "draining"
        && payload.reason_code.as_deref() == Some("restart_wait")
        && payload.endpoint.is_some();

    if !is_restart_wait && (exit_code != 0 || payload.state != "ready") {
        let reason = payload
            .reason_code
            .unwrap_or_else(|| "ensure_failed".to_string());
        let detail = payload
            .detail
            .as_deref()
            .and_then(|d| d.lines().find(|l| !l.trim().is_empty()))
            .map(|l| format!(" — {}", l.trim()))
            .unwrap_or_default();
        let recovery = if reason == "update_paused" {
            "restart"
        } else {
            "status"
        };
        return Err(EnsureError::NotReady {
            state: if payload.state.is_empty() {
                "inaccessible".to_string()
            } else {
                payload.state
            },
            reason_code: reason,
            detail,
            recovery,
        });
    }

    let endpoint = payload
        .endpoint
        .ok_or_else(|| EnsureError::InvalidEndpoint("missing endpoint field".to_string()))?;
    assert_local_gateway_endpoint(&endpoint)?;

    let stale_warning = match (&endpoint.code_sha, &payload.client_code_sha) {
        (Some(gw), Some(cl)) if !gw.is_empty() && !cl.is_empty() && !gw.eq_ignore_ascii_case(cl) => {
            Some(format!("gateway code_sha {gw} differs from client {cl}"))
        }
        _ => None,
    };

    Ok((endpoint, stale_warning))
}

/// Invoke `hermes [--profile P] gateway ensure --json` without owning the daemon child.
pub async fn ensure_local_gateway(
    hermes_bin: &Path,
    home: &Path,
    profile: Option<&str>,
) -> Result<(GatewayEndpoint, Option<String>), EnsureError> {
    let mut cmd = Command::new(hermes_bin);
    if let Some(p) = profile.map(str::trim).filter(|s| !s.is_empty() && *s != "default") {
        cmd.arg("--profile").arg(p);
    }
    cmd.args(["gateway", "ensure", "--json"])
        .env("HERMES_HOME", home)
        .env_remove("HERMES_DESKTOP_DEV_SERVER")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);

    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);

    let mut child = cmd.spawn().map_err(|e| EnsureError::Spawn(e.to_string()))?;
    let stdout_handle = child.stdout.take();
    let stderr_handle = child.stderr.take();

    let wait_fut = async move {
        let read_stdout = async {
            let mut buf = Vec::new();
            if let Some(s) = stdout_handle {
                let _ = s.take(MAX_STDOUT_BYTES as u64).read_to_end(&mut buf).await;
            }
            buf
        };
        let read_stderr = async {
            let mut buf = Vec::new();
            if let Some(s) = stderr_handle {
                let _ = s
                    .take((MAX_STDERR_BYTES * 8) as u64)
                    .read_to_end(&mut buf)
                    .await;
                if buf.len() > MAX_STDERR_BYTES {
                    let start = buf.len() - MAX_STDERR_BYTES;
                    buf = buf.split_off(start);
                }
            }
            buf
        };
        let (stdout_buf, stderr_buf, status_res) =
            tokio::join!(read_stdout, read_stderr, child.wait());
        let status = status_res.map_err(|e| EnsureError::Spawn(e.to_string()))?;
        Ok::<_, EnsureError>((
            status.code().unwrap_or(7),
            String::from_utf8_lossy(&stdout_buf).into_owned(),
            String::from_utf8_lossy(&stderr_buf).into_owned(),
        ))
    };

    let (code, stdout, stderr) = tokio::time::timeout(ENSURE_TIMEOUT, wait_fut)
        .await
        .map_err(|_| EnsureError::Timeout)??;

    parse_gateway_ensure_output(code, &stdout, &stderr)
}
