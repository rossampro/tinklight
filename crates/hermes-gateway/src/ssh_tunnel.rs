use std::process::Stdio;
use std::time::{Duration, Instant};

use tokio::net::TcpStream;
use tokio::process::{Child, Command};

use crate::connections::SavedConnection;

const DEFAULT_REMOTE_GATEWAY_PORT: u16 = 9120;

/// Build safe `ssh.exe` port-forwarding arguments for a loopback tunnel.
pub fn build_ssh_args(conn: &SavedConnection, local_port: u16) -> Result<Vec<String>, String> {
    let host = conn
        .ssh_host
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "SSH connection is missing a host".to_string())?;
    if host.starts_with('-') || host.chars().any(char::is_whitespace) {
        return Err("Invalid SSH host".to_string());
    }

    let remote_port = conn.ssh_remote_port.unwrap_or(DEFAULT_REMOTE_GATEWAY_PORT);
    let mut args = vec![
        "-N".to_string(),
        "-o".to_string(),
        "BatchMode=yes".to_string(),
        "-o".to_string(),
        "ExitOnForwardFailure=yes".to_string(),
        "-o".to_string(),
        "StrictHostKeyChecking=accept-new".to_string(),
        "-o".to_string(),
        "ServerAliveInterval=30".to_string(),
        "-L".to_string(),
        format!("127.0.0.1:{local_port}:127.0.0.1:{remote_port}"),
    ];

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

    let target = match conn
        .ssh_user
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(user) => {
            if user.starts_with('-') || user.chars().any(char::is_whitespace) {
                return Err("Invalid SSH user".to_string());
            }
            format!("{user}@{host}")
        }
        None => host.to_string(),
    };
    args.push(target);
    Ok(args)
}

/// Active native `ssh.exe` loopback tunnel killed automatically on drop.
pub struct SshTunnelGuard {
    pub local_port: u16,
    child: Child,
}

impl SshTunnelGuard {
    pub async fn start(conn: &SavedConnection) -> Result<Self, String> {
        let local_port = {
            let listener = std::net::TcpListener::bind("127.0.0.1:0")
                .map_err(|e| format!("Could not reserve loopback port: {e}"))?;
            listener
                .local_addr()
                .map_err(|e| format!("Could not read loopback port: {e}"))?
                .port()
        };

        let args = build_ssh_args(conn, local_port)?;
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
            .map_err(|e| format!("Could not spawn ssh.exe: {e}"))?;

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
}
