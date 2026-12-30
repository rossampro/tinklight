use std::collections::HashMap;
use std::fs;

use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConnectionKind {
    Local,
    RemoteUrl,
    Ssh,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedConnection {
    pub id: String,
    pub label: String,
    pub kind: ConnectionKind,
    #[serde(default)]
    pub ws_url: Option<String>,
    #[serde(default)]
    pub api_origin: Option<String>,
    #[serde(default)]
    pub profile: Option<String>,
    #[serde(default)]
    pub ssh_host: Option<String>,
    #[serde(default)]
    pub ssh_user: Option<String>,
    #[serde(default)]
    pub ssh_port: Option<u16>,
    #[serde(default)]
    pub ssh_key_path: Option<String>,
    #[serde(default)]
    pub ssh_remote_port: Option<u16>,
    #[serde(default)]
    pub shared_id: Option<String>,
    #[serde(default)]
    pub auth_mode: Option<String>,
    #[serde(default)]
    pub cloud_account_id: Option<String>,
    #[serde(default)]
    pub cloud_machine_id: Option<String>,
    #[serde(default)]
    pub extra_headers: HashMap<String, String>,
}

impl SavedConnection {
    pub fn local_default() -> Self {
        Self {
            id: "local".to_string(),
            label: "This PC".to_string(),
            kind: ConnectionKind::Local,
            ws_url: None,
            api_origin: None,
            profile: None,
            ssh_host: None,
            ssh_user: None,
            ssh_port: None,
            ssh_key_path: None,
            ssh_remote_port: None,
            shared_id: None,
            auth_mode: None,
            cloud_account_id: None,
            cloud_machine_id: None,
            extra_headers: HashMap::new(),
        }
    }

    pub fn ssh_summary(&self) -> String {
        let host = self.ssh_host.as_deref().unwrap_or("unknown");
        let port = self.ssh_port.unwrap_or(22);
        match self.ssh_user.as_deref().filter(|s| !s.trim().is_empty()) {
            Some(user) => format!("SSH · {user}@{host}:{port}"),
            None => format!("SSH · {host}:{port}"),
        }
    }
}

/// Convert a gateway HTTP(S) or WS(S) origin URL into a canonical `/api/ws` WebSocket URL.
pub fn normalize_ws_from_origin(raw: &str) -> Option<String> {
    let trimmed = raw.trim().trim_end_matches('/');
    let (scheme, rest) = trimmed.split_once("://")?;
    let ws_scheme = match scheme.to_ascii_lowercase().as_str() {
        "http" | "ws" => "ws",
        "https" | "wss" => "wss",
        _ => return None,
    };
    if rest.is_empty() {
        return None;
    }
    if rest.contains('/') {
        Some(format!("{ws_scheme}://{rest}"))
    } else {
        Some(format!("{ws_scheme}://{rest}/api/ws"))
    }
}

#[derive(Debug, Deserialize)]
struct ElectronConnectionsDoc {
    #[serde(default)]
    connections: Vec<ElectronConnectionEntry>,
}

#[derive(Debug, Deserialize)]
struct ElectronConnectionEntry {
    id: String,
    kind: String,
    label: String,
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    host: Option<String>,
    #[serde(default)]
    user: Option<String>,
    #[serde(default)]
    port: Option<u16>,
    #[serde(default, alias = "keyPath")]
    key_path: Option<String>,
    #[serde(default, alias = "remotePort")]
    remote_port: Option<u16>,
    #[serde(default, alias = "authMode")]
    auth_mode: Option<String>,
    #[serde(default, alias = "cloudAccountId")]
    cloud_account_id: Option<String>,
    #[serde(default, alias = "cloudMachineId")]
    cloud_machine_id: Option<String>,
    #[serde(default)]
    headers: Option<Value>,
}

fn extract_extra_headers(raw: Option<Value>) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let Some(Value::Object(map)) = raw else {
        return out;
    };
    for (k, v) in map {
        let val_opt = match v {
            Value::String(s) => Some(s),
            Value::Object(obj) => {
                if obj.get("encoding").and_then(Value::as_str) == Some("safeStorage") {
                    None
                } else {
                    obj.get("value").and_then(Value::as_str).map(ToString::to_string)
                }
            }
            _ => None,
        };
        if let Some(val) = val_opt.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) {
            out.insert(k, val);
        }
    }
    out
}

/// Read-only parser for Electron's shared `<hermes_root>/gateway-connections.json` (v2).
/// Ignores `local`; maps `remote`/`cloud` URLs and `ssh` tunnel definitions.
pub fn parse_shared_gateway_connections(raw: &str) -> Vec<SavedConnection> {
    let Ok(doc) = serde_json::from_str::<ElectronConnectionsDoc>(raw) else {
        return Vec::new();
    };
    doc.connections
        .into_iter()
        .filter_map(|e| match e.kind.as_str() {
            "remote" | "cloud" => {
                let url = e.url?.trim().to_string();
                let ws_url = normalize_ws_from_origin(&url)?;
                Some(SavedConnection {
                    id: format!("shared-{}", e.id),
                    label: format!("{} (shared)", e.label),
                    kind: ConnectionKind::RemoteUrl,
                    ws_url: Some(ws_url),
                    api_origin: Some(url),
                    profile: None,
                    ssh_host: None,
                    ssh_user: None,
                    ssh_port: None,
                    ssh_key_path: None,
                    ssh_remote_port: None,
                    shared_id: Some(e.id),
                    auth_mode: e.auth_mode.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()),
                    cloud_account_id: e
                        .cloud_account_id
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty()),
                    cloud_machine_id: e
                        .cloud_machine_id
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty()),
                    extra_headers: extract_extra_headers(e.headers),
                })
            }
            "ssh" => {
                let host = e.host?.trim().to_string();
                if host.is_empty() || host.starts_with('-') {
                    return None;
                }
                Some(SavedConnection {
                    id: format!("shared-{}", e.id),
                    label: format!("{} (shared)", e.label),
                    kind: ConnectionKind::Ssh,
                    ws_url: None,
                    api_origin: None,
                    profile: None,
                    ssh_host: Some(host),
                    ssh_user: e.user.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()),
                    ssh_port: e.port,
                    ssh_key_path: e
                        .key_path
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty()),
                    ssh_remote_port: e.remote_port,
                    shared_id: Some(e.id),
                    auth_mode: None,
                    cloud_account_id: None,
                    cloud_machine_id: None,
                    extra_headers: HashMap::new(),
                })
            }
            _ => None,
        })
        .collect()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConnectionRegistry {
    pub active_id: String,
    pub connections: Vec<SavedConnection>,
}

impl Default for ConnectionRegistry {
    fn default() -> Self {
        Self {
            active_id: "local".to_string(),
            connections: vec![SavedConnection::local_default()],
        }
    }
}

impl ConnectionRegistry {
    pub fn load() -> Self {
        let path = hermes_host::connections_path();
        let mut reg = fs::read_to_string(&path)
            .ok()
            .and_then(|raw| serde_json::from_str::<Self>(&raw).ok())
            .filter(|r| !r.connections.is_empty())
            .unwrap_or_default();
        reg.reload_shared();
        reg
    }

    /// Re-read Electron's shared `<hermes_root>/gateway-connections.json` (read-only)
    /// and merge any updated remote/cloud/SSH definitions without dropping local entries.
    pub fn reload_shared(&mut self) {
        let shared_path = hermes_host::hermes_root().join("gateway-connections.json");
        if let Ok(raw) = fs::read_to_string(shared_path) {
            for entry in parse_shared_gateway_connections(&raw) {
                if let Some(existing) = self.connections.iter_mut().find(|c| c.id == entry.id) {
                    existing.shared_id = entry.shared_id;
                    existing.auth_mode = entry.auth_mode;
                    existing.cloud_account_id = entry.cloud_account_id;
                    existing.cloud_machine_id = entry.cloud_machine_id;
                    existing.extra_headers = entry.extra_headers;
                    existing.api_origin = entry.api_origin;
                    existing.ws_url = entry.ws_url;
                    continue;
                }
                let exists_by_url = entry.ws_url.is_some()
                    && self.connections.iter().any(|c| c.ws_url == entry.ws_url);
                if !exists_by_url {
                    self.connections.push(entry);
                }
            }
        }
    }

    pub fn save_to_path(&self, path: &std::path::Path) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let json = serde_json::to_string_pretty(self)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        let tmp = path.with_extension("json.tmp");
        if fs::write(&tmp, &json).is_ok() {
            if fs::rename(&tmp, path).is_err() {
                fs::copy(&tmp, path)?;
                let _ = fs::remove_file(&tmp);
            }
            Ok(())
        } else {
            fs::write(path, json)
        }
    }

    pub fn save(&self) -> std::io::Result<()> {
        #[cfg(test)]
        {
            Ok(())
        }
        #[cfg(not(test))]
        {
            self.save_to_path(&hermes_host::connections_path())
        }
    }

    pub fn active(&self) -> &SavedConnection {
        self.connections
            .iter()
            .find(|c| c.id == self.active_id)
            .unwrap_or(&self.connections[0])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_ws_from_origin_handles_http_https_ws() {
        assert_eq!(
            normalize_ws_from_origin("https://example.com/"),
            Some("wss://example.com/api/ws".to_string())
        );
        assert_eq!(
            normalize_ws_from_origin("http://127.0.0.1:9120"),
            Some("ws://127.0.0.1:9120/api/ws".to_string())
        );
        assert_eq!(
            normalize_ws_from_origin("wss://gw.test:8443/custom/ws"),
            Some("wss://gw.test:8443/custom/ws".to_string())
        );
        assert_eq!(normalize_ws_from_origin("file:///tmp/x"), None);
    }

    #[test]
    fn parses_electron_shared_gateway_connections_read_only() {
        let sample = r#"{
            "version": 2,
            "connections": [
                { "id": "local", "kind": "local", "label": "This device" },
                { "id": "home-srv", "kind": "remote", "label": "Homelab", "url": "https://home.example.com", "authMode": "oauth", "headers": { "X-Plain": "abc", "X-Env": { "encoding": "plain", "value": "def" }, "X-Enc": { "encoding": "safeStorage", "value": "secret" } } },
                { "id": "cloud-1", "kind": "cloud", "label": "Nous Cloud", "url": "https://agent.nous.example", "authMode": "oauth", "cloudAccountId": "acct-1", "cloudMachineId": "mach-1" },
                { "id": "ssh-box", "kind": "ssh", "label": "Devbox", "host": "dev.local", "user": "ross", "port": 2222, "remotePort": 9125 },
                { "id": "ssh-bad", "kind": "ssh", "label": "Inject", "host": "-oProxyCommand=bad" },
                { "id": "bad", "kind": "remote", "label": "Broken", "url": "ftp://bad" }
            ]
        }"#;
        let parsed = parse_shared_gateway_connections(sample);
        assert_eq!(parsed.len(), 3);
        assert_eq!(parsed[0].id, "shared-home-srv");
        assert_eq!(parsed[0].shared_id.as_deref(), Some("home-srv"));
        assert_eq!(parsed[0].auth_mode.as_deref(), Some("oauth"));
        assert_eq!(parsed[0].extra_headers.get("X-Plain").map(String::as_str), Some("abc"));
        assert_eq!(parsed[0].extra_headers.get("X-Env").map(String::as_str), Some("def"));
        assert!(!parsed[0].extra_headers.contains_key("X-Enc"));
        assert_eq!(parsed[0].label, "Homelab (shared)");
        assert_eq!(
            parsed[0].ws_url.as_deref(),
            Some("wss://home.example.com/api/ws")
        );
        assert_eq!(parsed[1].id, "shared-cloud-1");
        assert_eq!(parsed[1].shared_id.as_deref(), Some("cloud-1"));
        assert_eq!(parsed[1].auth_mode.as_deref(), Some("oauth"));
        assert_eq!(parsed[1].cloud_account_id.as_deref(), Some("acct-1"));
        assert_eq!(parsed[1].cloud_machine_id.as_deref(), Some("mach-1"));
        assert_eq!(
            parsed[1].ws_url.as_deref(),
            Some("wss://agent.nous.example/api/ws")
        );
        assert_eq!(parsed[2].id, "shared-ssh-box");
        assert_eq!(parsed[2].kind, ConnectionKind::Ssh);
        assert_eq!(parsed[2].ssh_host.as_deref(), Some("dev.local"));
        assert_eq!(parsed[2].ssh_user.as_deref(), Some("ross"));
        assert_eq!(parsed[2].ssh_port, Some(2222));
        assert_eq!(parsed[2].ssh_remote_port, Some(9125));
        assert_eq!(parsed[2].ssh_summary(), "SSH · ross@dev.local:2222");
    }
}
