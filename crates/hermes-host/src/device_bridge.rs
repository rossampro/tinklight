//! Native Rust Remote Device Bridge authority & executor.
//!
//! Mirrors Hermes Desktop's `electron/user-device/` authority model so remote
//! Hermes gateways (e.g., Linux servers or Hermes Cloud) can request
//! `device.authorize` / `device.exec` / `device.cancel` / `device.release`
//! against this computer under explicit user policy and per-session grants.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

pub const DEVICE_REFUSED: i64 = 4403;
pub const DEVICE_NOT_THIS: i64 = 4404;
pub const DEVICE_CANNOT_RUN: i64 = 4500;

pub const DEVICE_GRANT_TTL_SECS: u64 = 12 * 60 * 60;
pub const DEVICE_EXEC_OUTPUT_CAP: usize = 1024 * 1024;
pub const DEVICE_EXEC_DRAIN_MS: u64 = 250;
pub const DEVICE_EXEC_TIMEOUT_EXIT: i32 = 124;
pub const DEVICE_EXEC_CANCEL_EXIT: i32 = 130;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeviceBridgeDefaultMode {
    Off,
    #[default]
    Ask,
    Always,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceEffectiveMode {
    Off,
    Ask,
    Always,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeviceFacts {
    pub device_id: String,
    pub os: String,
    pub os_version: String,
    pub arch: String,
    pub hostname: String,
    pub username: String,
    pub home: String,
    pub shell: String,
    pub shell_executable: Option<String>,
    pub shell_available: bool,
    pub cwd: String,
    pub temp_dir: String,
    pub computer_use: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cua_driver: Option<String>,
    pub app_version: String,
}

pub enum DeviceAuthDecision {
    NeedsConsent,
    Granted(Value),
    Denied(&'static str),
}

pub fn generate_device_id() -> String {
    let hex = Uuid::new_v4().simple().to_string();
    format!("tink-{}", &hex[..24])
}

/// Convert a native Windows path (`C:\Users\me`) into Git Bash form (`/c/Users/me`).
pub fn shell_path(native: &str, is_windows: bool) -> String {
    if !is_windows {
        return native.to_string();
    }
    let bytes = native.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        let drive = (bytes[0] as char).to_ascii_lowercase();
        let rest = native[2..].replace('\\', "/");
        let rest = rest.trim_start_matches('/').trim_end_matches('/');
        if rest.is_empty() {
            format!("/{drive}")
        } else {
            format!("/{drive}/{rest}")
        }
    } else {
        native.replace('\\', "/")
    }
}

/// Find a POSIX-compatible `bash` executable.
/// On Windows, strictly locates Git Bash (`<root>\bin\bash.exe`) and never picks WSL's `System32\bash.exe`.
pub fn find_posix_shell() -> Option<String> {
    #[cfg(windows)]
    {
        let mut roots: Vec<PathBuf> = Vec::new();
        for env_key in ["ProgramFiles", "ProgramFiles(x86)"] {
            if let Ok(base) = std::env::var(env_key) {
                roots.push(PathBuf::from(base).join("Git"));
            }
        }
        if let Ok(local) = std::env::var("LOCALAPPDATA") {
            roots.push(PathBuf::from(local).join("Programs").join("Git"));
        }
        for root in roots {
            let bash = root.join("bin").join("bash.exe");
            if bash.is_file() {
                return Some(bash.to_string_lossy().to_string());
            }
        }
        if let Ok(git_path) = which::which("git")
            && let Some(git_dir) = git_path.parent()
            && let Some(git_root) = git_dir.parent()
        {
            let bash = git_root.join("bin").join("bash.exe");
            if bash.is_file() {
                return Some(bash.to_string_lossy().to_string());
            }
        }
        None
    }
    #[cfg(not(windows))]
    {
        for candidate in ["/bin/bash", "/usr/bin/bash"] {
            if std::path::Path::new(candidate).is_file() {
                return Some(candidate.to_string());
            }
        }
        which::which("bash")
            .ok()
            .map(|p| p.to_string_lossy().to_string())
    }
}

fn detect_hostname() -> String {
    std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "localhost".to_string())
}

fn detect_username() -> String {
    std::env::var("USERNAME")
        .or_else(|_| std::env::var("USER"))
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "user".to_string())
}

fn detect_os_and_version() -> (&'static str, String) {
    #[cfg(windows)]
    {
        ("windows", "Windows".to_string())
    }
    #[cfg(target_os = "macos")]
    {
        ("macos", "macOS".to_string())
    }
    #[cfg(all(not(windows), not(target_os = "macos")))]
    {
        let pretty = std::fs::read_to_string("/etc/os-release")
            .ok()
            .and_then(|txt| {
                txt.lines().find_map(|l| {
                    l.strip_prefix("PRETTY_NAME=")
                        .map(|v| v.trim_matches('"').trim_matches('\'').to_string())
                })
            })
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "Linux".to_string());
        ("linux", pretty)
    }
}

fn natural_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    let (ab, bb) = (a.as_bytes(), b.as_bytes());
    let (mut i, mut j) = (0usize, 0usize);
    while i < ab.len() && j < bb.len() {
        if ab[i].is_ascii_digit() && bb[j].is_ascii_digit() {
            let a_start = i;
            while i < ab.len() && ab[i].is_ascii_digit() {
                i += 1;
            }
            let b_start = j;
            while j < bb.len() && bb[j].is_ascii_digit() {
                j += 1;
            }
            let a_num = &ab[a_start..i];
            let b_num = &bb[b_start..j];
            let a_trim = &a_num[a_num.iter().position(|&c| c != b'0').unwrap_or(a_num.len())..];
            let b_trim = &b_num[b_num.iter().position(|&c| c != b'0').unwrap_or(b_num.len())..];
            let ord = a_trim
                .len()
                .cmp(&b_trim.len())
                .then_with(|| a_trim.cmp(b_trim))
                .then_with(|| a_num.len().cmp(&b_num.len()));
            if ord != std::cmp::Ordering::Equal {
                return ord;
            }
        } else {
            let ord = ab[i].cmp(&bb[j]);
            if ord != std::cmp::Ordering::Equal {
                return ord;
            }
            i += 1;
            j += 1;
        }
    }
    ab.len().cmp(&bb.len())
}

fn parent_dir_for_platform(path: &str, is_windows: bool) -> Option<&str> {
    let sep_pos = if is_windows {
        path.rfind(['\\', '/'])
    } else {
        path.rfind('/')
    };
    let pos = sep_pos?;
    let parent = &path[..pos];
    if parent.is_empty() {
        None
    } else {
        Some(parent)
    }
}

fn is_stripped_device_env_key(key: &str) -> bool {
    let upper = key.to_ascii_uppercase();
    upper.contains("TOKEN")
        || upper.contains("SECRET")
        || upper.contains("PASSWORD")
        || upper.contains("PASSWD")
        || upper.contains("CREDENTIAL")
        || upper.ends_with("_KEY")
        || upper.starts_with("HERMES_")
        || upper.starts_with("NPM_CONFIG_")
        || upper.starts_with("NPM_PACKAGE_")
        || upper.starts_with("PNPM_CONFIG_")
        || upper.starts_with("ELECTRON_")
}

/// Sanitize environment variables for `device.exec`, prepend the chosen `cua-driver`
/// directory to `PATH`, and add MSYS path-conversion opt-outs on Windows.
pub fn build_device_exec_env(
    base: impl IntoIterator<Item = (String, String)>,
    is_windows: bool,
    cua_driver: Option<&str>,
) -> Vec<(String, String)> {
    let mut env: Vec<(String, String)> = base
        .into_iter()
        .filter(|(k, _)| !is_stripped_device_env_key(k))
        .collect();

    if let Some(driver) = cua_driver
        && let Some(dir) = parent_dir_for_platform(driver, is_windows)
    {
        let sep = if is_windows { ';' } else { ':' };
        let prefix = format!("{dir}{sep}");
        if let Some((_, val)) = env.iter_mut().find(|(k, _)| {
            if is_windows {
                k.eq_ignore_ascii_case("PATH")
            } else {
                k == "PATH"
            }
        }) {
            if val.is_empty() {
                *val = dir.to_string();
            } else if val != dir && !val.starts_with(&prefix) {
                *val = format!("{dir}{sep}{val}");
            }
        } else {
            env.push(("PATH".to_string(), dir.to_string()));
        }
    }

    if is_windows {
        if !env
            .iter()
            .any(|(k, _)| k.eq_ignore_ascii_case("MSYS_NO_PATHCONV"))
        {
            env.push(("MSYS_NO_PATHCONV".to_string(), "1".to_string()));
        }
        if !env
            .iter()
            .any(|(k, _)| k.eq_ignore_ascii_case("MSYS2_ARG_CONV_EXCL"))
        {
            env.push(("MSYS2_ARG_CONV_EXCL".to_string(), "*".to_string()));
        }
    }

    env
}

pub fn find_cua_driver() -> Option<String> {
    #[cfg(target_os = "macos")]
    let rel_candidates = [
        "CuaDriver.app/Contents/MacOS/cua-driver",
        "cua-driver",
        "cua-driver.exe",
    ];
    #[cfg(windows)]
    let rel_candidates = ["cua-driver.exe", "cua-driver"];
    #[cfg(all(not(windows), not(target_os = "macos")))]
    let rel_candidates = ["cua-driver", "cua-driver.exe"];

    #[cfg(windows)]
    let tool_roots = {
        let mut roots = vec![crate::paths::hermes_root().join("tools")];
        if let Ok(local_appdata) = std::env::var("LOCALAPPDATA") {
            let fallback = PathBuf::from(local_appdata).join("hermes").join("tools");
            if !roots.iter().any(|r| r == &fallback) {
                roots.push(fallback);
            }
        }
        roots
    };
    #[cfg(not(windows))]
    let tool_roots = [crate::paths::hermes_root().join("tools")];

    for tools_dir in tool_roots {
        if let Ok(entries) = std::fs::read_dir(&tools_dir) {
            let mut dirs: Vec<PathBuf> = entries
                .filter_map(Result::ok)
                .map(|e| e.path())
                .filter(|p| {
                    p.is_dir()
                        && p.file_name()
                            .and_then(|s| s.to_str())
                            .is_some_and(|n| n.starts_with("cua-driver-"))
                })
                .collect();
            dirs.sort_by(|a, b| {
                let an = a.file_name().and_then(|s| s.to_str()).unwrap_or("");
                let bn = b.file_name().and_then(|s| s.to_str()).unwrap_or("");
                natural_cmp(bn, an)
            });
            for dir in dirs {
                for rel in rel_candidates {
                    let candidate = dir.join(rel);
                    if candidate.is_file() {
                        return Some(candidate.to_string_lossy().to_string());
                    }
                }
            }
        }
    }

    let path_names = if cfg!(windows) {
        ["cua-driver.exe", "cua-driver"]
    } else {
        ["cua-driver", "cua-driver.exe"]
    };
    for name in path_names {
        if let Ok(found) = which::which(name) {
            return Some(found.to_string_lossy().to_string());
        }
    }
    None
}

pub fn detect_device_facts(device_id: &str, app_version: &str) -> DeviceFacts {
    let is_windows = cfg!(windows);
    let (os, os_version) = detect_os_and_version();
    let home_path = dirs::home_dir().unwrap_or_else(|| PathBuf::from("."));
    let home = home_path.to_string_lossy().to_string();
    let temp = std::env::temp_dir().to_string_lossy().to_string();
    let shell_executable = find_posix_shell();
    let shell_available = shell_executable.is_some();
    let shell = match &shell_executable {
        Some(path) if is_windows => format!("Git Bash ({path})"),
        Some(path) => format!("bash ({path})"),
        None if is_windows => "Git Bash not found".to_string(),
        None => "bash not found".to_string(),
    };
    let cwd = shell_path(&home, is_windows);
    let temp_dir = shell_path(&temp, is_windows);
    let arch = std::env::consts::ARCH.to_string();
    let cua_driver = find_cua_driver();

    DeviceFacts {
        device_id: device_id.to_string(),
        os: os.to_string(),
        os_version,
        arch,
        hostname: detect_hostname(),
        username: detect_username(),
        home,
        shell,
        shell_executable,
        shell_available,
        cwd,
        temp_dir,
        computer_use: cua_driver.is_some(),
        cua_driver,
        app_version: app_version.to_string(),
    }
}

/// Fixed-capacity tail buffer preserving the most recent `cap` bytes on UTF-8 boundaries.
pub struct TailBuffer {
    cap: usize,
    buf: Vec<u8>,
    pub truncated: bool,
}

impl TailBuffer {
    pub fn new(cap: usize) -> Self {
        Self {
            cap: cap.max(1),
            buf: Vec::new(),
            truncated: false,
        }
    }

    pub fn push(&mut self, chunk: &[u8]) {
        self.buf.extend_from_slice(chunk);
        if self.buf.len() > self.cap {
            let excess = self.buf.len() - self.cap;
            self.buf.drain(0..excess);
            self.truncated = true;
        }
    }

    pub fn text(&self) -> String {
        let mut start = 0;
        if self.truncated {
            while start < self.buf.len() && start < 4 && (self.buf[start] & 0xC0) == 0x80 {
                start += 1;
            }
        }
        String::from_utf8_lossy(&self.buf[start..]).into_owned()
    }
}

fn quote_posix(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

fn script_for(command: &str, cwd: Option<&str>, cua_driver_dir_posix: Option<&str>) -> String {
    let mut lines: Vec<String> = Vec::new();
    if let Some(dir) = cua_driver_dir_posix
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let qdir = quote_posix(dir);
        lines.push(format!(
            "case \"${{PATH-}}\" in {qdir}|{qdir}:*) ;; *) export PATH={qdir}\"${{PATH:+:$PATH}}\" ;; esac"
        ));
    }
    if let Some(dir) = cwd.map(str::trim).filter(|s| !s.is_empty()) {
        lines.push(format!("cd -- {} || exit 126", quote_posix(dir)));
    }
    lines.push(command.to_string());
    lines.join("\n")
}

struct DeviceGrant {
    agent_key: String,
    session_id: String,
    expires_at: Instant,
}

struct RunningExec {
    agent_key: String,
    cancel: Arc<AtomicBool>,
}

struct DeviceAuthorityInner {
    facts: DeviceFacts,
    default_mode: DeviceBridgeDefaultMode,
    agent_modes: HashMap<String, String>,
    grants: HashMap<String, DeviceGrant>,
    running: HashMap<String, RunningExec>,
}

#[derive(Clone)]
pub struct DeviceAuthority {
    inner: Arc<Mutex<DeviceAuthorityInner>>,
}

struct RunningGuard {
    inner: Arc<Mutex<DeviceAuthorityInner>>,
    exec_id: String,
}

impl Drop for RunningGuard {
    fn drop(&mut self) {
        if let Ok(mut g) = self.inner.lock() {
            g.running.remove(&self.exec_id);
        }
    }
}

impl DeviceAuthority {
    pub fn new(
        device_id: String,
        default_mode: DeviceBridgeDefaultMode,
        agent_modes: HashMap<String, String>,
        app_version: &str,
    ) -> Self {
        let facts = detect_device_facts(&device_id, app_version);
        Self {
            inner: Arc::new(Mutex::new(DeviceAuthorityInner {
                facts,
                default_mode,
                agent_modes,
                grants: HashMap::new(),
                running: HashMap::new(),
            })),
        }
    }

    pub fn device_id(&self) -> String {
        self.inner
            .lock()
            .map(|g| g.facts.device_id.clone())
            .unwrap_or_default()
    }

    pub fn facts(&self) -> DeviceFacts {
        self.inner
            .lock()
            .map(|g| g.facts.clone())
            .unwrap_or_else(|_| detect_device_facts("tink-unknown", ""))
    }

    pub fn agent_key(connection_id: &str, profile: Option<&str>) -> String {
        let prof = profile
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("default");
        format!("{connection_id}:{prof}")
    }

    fn effective_mode_locked(
        inner: &DeviceAuthorityInner,
        connection_id: &str,
        profile: Option<&str>,
    ) -> DeviceEffectiveMode {
        if inner.default_mode == DeviceBridgeDefaultMode::Off {
            return DeviceEffectiveMode::Off;
        }
        let key = Self::agent_key(connection_id, profile);
        match inner.agent_modes.get(&key).map(String::as_str) {
            Some("off") => DeviceEffectiveMode::Off,
            Some("on") => DeviceEffectiveMode::Always,
            _ => match inner.default_mode {
                DeviceBridgeDefaultMode::Off => DeviceEffectiveMode::Off,
                DeviceBridgeDefaultMode::Ask => DeviceEffectiveMode::Ask,
                DeviceBridgeDefaultMode::Always => DeviceEffectiveMode::Always,
            },
        }
    }

    pub fn update_policy(
        &self,
        default_mode: DeviceBridgeDefaultMode,
        agent_modes: HashMap<String, String>,
    ) {
        let Ok(mut g) = self.inner.lock() else {
            return;
        };
        g.default_mode = default_mode;
        g.agent_modes = agent_modes;
        if default_mode == DeviceBridgeDefaultMode::Off {
            g.grants.clear();
            for run in g.running.values() {
                run.cancel.store(true, Ordering::Release);
            }
            return;
        }
        let off_keys: Vec<String> = g
            .agent_modes
            .iter()
            .filter(|(_, v)| v.as_str() == "off")
            .map(|(k, _)| k.clone())
            .collect();
        g.grants.retain(|_, entry| !off_keys.contains(&entry.agent_key));
        for run in g.running.values() {
            if off_keys.contains(&run.agent_key) {
                run.cancel.store(true, Ordering::Release);
            }
        }
    }

    pub fn build_declaration_json(
        &self,
        connection_id: &str,
        supports_profiles: bool,
        supports_connections: bool,
    ) -> Value {
        let Ok(g) = self.inner.lock() else {
            return json!({ "device_id": "tink-unknown", "mode": "off" });
        };
        if g.default_mode == DeviceBridgeDefaultMode::Off {
            let mut obj = json!({
                "device_id": g.facts.device_id,
                "mode": "off",
            });
            if supports_connections && !connection_id.is_empty() {
                obj["connection_id"] = json!(connection_id);
            }
            return obj;
        }
        let mode_str = match g.default_mode {
            DeviceBridgeDefaultMode::Always => "always",
            _ => "ask",
        };
        let mut obj = json!({
            "device_id": g.facts.device_id,
            "mode": mode_str,
            "os": g.facts.os,
            "os_version": g.facts.os_version,
            "arch": g.facts.arch,
            "hostname": g.facts.hostname,
            "username": g.facts.username,
            "home": g.facts.home,
            "shell": g.facts.shell,
            "shell_available": g.facts.shell_available,
            "cwd": g.facts.cwd,
            "temp_dir": g.facts.temp_dir,
            "computer_use": g.facts.computer_use,
            "app_version": g.facts.app_version,
        });
        if supports_profiles {
            let prefix = format!("{connection_id}:");
            let off_profiles: Vec<String> = g
                .agent_modes
                .iter()
                .filter(|(k, v)| v.as_str() == "off" && k.starts_with(&prefix))
                .map(|(k, _)| k[prefix.len()..].to_string())
                .collect();
            if !off_profiles.is_empty() {
                obj["off_profiles"] = json!(off_profiles);
            }
        }
        if supports_connections && !connection_id.is_empty() {
            obj["connection_id"] = json!(connection_id);
        }
        obj
    }

    pub fn authorize_auto(
        &self,
        device_id: &str,
        connection_id: &str,
        profile: Option<&str>,
        session_id: &str,
    ) -> Result<DeviceAuthDecision, (i64, String)> {
        let mut g = self
            .inner
            .lock()
            .map_err(|_| (DEVICE_CANNOT_RUN, "device authority lock poisoned".to_string()))?;
        if g.facts.device_id != device_id {
            return Err((DEVICE_NOT_THIS, "This window is a different device.".to_string()));
        }
        match Self::effective_mode_locked(&g, connection_id, profile) {
            DeviceEffectiveMode::Off => Ok(DeviceAuthDecision::Denied("off")),
            DeviceEffectiveMode::Ask => Ok(DeviceAuthDecision::NeedsConsent),
            DeviceEffectiveMode::Always => {
                let val = Self::mint_grant_locked(&mut g, connection_id, profile, session_id, "session");
                Ok(DeviceAuthDecision::Granted(val))
            }
        }
    }

    fn mint_grant_locked(
        inner: &mut DeviceAuthorityInner,
        connection_id: &str,
        profile: Option<&str>,
        session_id: &str,
        scope: &str,
    ) -> Value {
        let grant = format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple());
        let ttl = DEVICE_GRANT_TTL_SECS;
        inner.grants.insert(
            grant.clone(),
            DeviceGrant {
                agent_key: Self::agent_key(connection_id, profile),
                session_id: session_id.to_string(),
                expires_at: Instant::now() + Duration::from_secs(ttl),
            },
        );
        json!({
            "grant": grant,
            "scope": scope,
            "expires_in_s": ttl,
        })
    }

    pub fn mint_grant(
        &self,
        connection_id: &str,
        profile: Option<&str>,
        session_id: &str,
        scope: &str,
    ) -> Value {
        if let Ok(mut g) = self.inner.lock() {
            Self::mint_grant_locked(&mut g, connection_id, profile, session_id, scope)
        } else {
            json!({ "denied": true, "reason": "internal error" })
        }
    }

    pub fn release_grant(&self, device_id: &str, grant: &str) -> Result<bool, (i64, String)> {
        let mut g = self
            .inner
            .lock()
            .map_err(|_| (DEVICE_CANNOT_RUN, "device authority lock poisoned".to_string()))?;
        if g.facts.device_id != device_id {
            return Err((DEVICE_NOT_THIS, "This window is a different device.".to_string()));
        }
        Ok(g.grants.remove(grant).is_some())
    }

    pub fn cancel_exec(&self, device_id: &str, exec_id: &str) -> Result<bool, (i64, String)> {
        let g = self
            .inner
            .lock()
            .map_err(|_| (DEVICE_CANNOT_RUN, "device authority lock poisoned".to_string()))?;
        if g.facts.device_id != device_id {
            return Err((DEVICE_NOT_THIS, "This window is a different device.".to_string()));
        }
        if let Some(run) = g.running.get(exec_id) {
            run.cancel.store(true, Ordering::Release);
            Ok(true)
        } else {
            Ok(false)
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn exec_blocking(
        &self,
        device_id: &str,
        connection_id: &str,
        profile: Option<&str>,
        session_id: &str,
        exec_id: &str,
        grant: &str,
        command: &str,
        login: bool,
        timeout_s: u64,
        stdin: Option<&str>,
        cwd: Option<&str>,
    ) -> Result<Value, (i64, String)> {
        let agent_key = Self::agent_key(connection_id, profile);
        let cancel = Arc::new(AtomicBool::new(false));
        let (shell, home, mut cua_driver) = {
            let mut g = self
                .inner
                .lock()
                .map_err(|_| (DEVICE_CANNOT_RUN, "device authority lock poisoned".to_string()))?;
            if g.facts.device_id != device_id {
                return Err((DEVICE_NOT_THIS, "This window is a different device.".to_string()));
            }
            if Self::effective_mode_locked(&g, connection_id, profile) == DeviceEffectiveMode::Off {
                return Err((
                    DEVICE_REFUSED,
                    "Execution on this computer is turned off for this agent.".to_string(),
                ));
            }
            let now = Instant::now();
            match g.grants.get(grant) {
                None => {
                    return Err((
                        DEVICE_REFUSED,
                        "Unknown grant: the user has not allowed this action.".to_string(),
                    ));
                }
                Some(entry) if entry.expires_at <= now => {
                    g.grants.remove(grant);
                    return Err((DEVICE_REFUSED, "The grant has expired.".to_string()));
                }
                Some(entry) if entry.session_id != session_id || entry.agent_key != agent_key => {
                    return Err((
                        DEVICE_REFUSED,
                        "The grant belongs to another chat.".to_string(),
                    ));
                }
                Some(_) => {}
            }
            if g.running.contains_key(exec_id) {
                return Err((
                    DEVICE_REFUSED,
                    "A command with this exec id is already running.".to_string(),
                ));
            }
            let Some(shell) = g.facts.shell_executable.clone() else {
                let msg = if cfg!(windows) {
                    "Git for Windows is needed to run commands on this computer."
                } else {
                    "Bash is needed to run commands on this computer."
                };
                return Err((DEVICE_CANNOT_RUN, msg.to_string()));
            };
            g.running.insert(
                exec_id.to_string(),
                RunningExec {
                    agent_key,
                    cancel: cancel.clone(),
                },
            );
            (shell, g.facts.home.clone(), g.facts.cua_driver.clone())
        };
        let _guard = RunningGuard {
            inner: self.inner.clone(),
            exec_id: exec_id.to_string(),
        };

        if cua_driver
            .as_deref()
            .is_none_or(|p| !std::path::Path::new(p).is_file())
        {
            cua_driver = find_cua_driver();
        }
        let env_pairs = build_device_exec_env(
            std::env::vars(),
            cfg!(windows),
            cua_driver.as_deref(),
        );
        let cua_dir_posix = cua_driver
            .as_deref()
            .and_then(|p| parent_dir_for_platform(p, cfg!(windows)))
            .map(|d| shell_path(d, cfg!(windows)))
            .filter(|s| !s.is_empty());

        let script = script_for(command, cwd, cua_dir_posix.as_deref());
        let flag = if login { "-lc" } else { "-c" };
        let mut cmd = Command::new(&shell);
        cmd.args([flag, &script])
            .env_clear()
            .envs(env_pairs)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if !home.is_empty() && std::path::Path::new(&home).is_dir() {
            cmd.current_dir(&home);
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            cmd.process_group(0);
        }

        let mut child = cmd
            .spawn()
            .map_err(|e| (DEVICE_CANNOT_RUN, format!("Failed to spawn shell: {e}")))?;

        if let Some(mut stdin_pipe) = child.stdin.take() {
            if let Some(data) = stdin {
                let _ = stdin_pipe.write_all(data.as_bytes());
            }
            drop(stdin_pipe);
        }

        let buf = Arc::new(Mutex::new(TailBuffer::new(DEVICE_EXEC_OUTPUT_CAP)));
        let collecting = Arc::new(AtomicBool::new(true));
        let out_pipe = child.stdout.take();
        let err_pipe = child.stderr.take();
        let initial_pipes = usize::from(out_pipe.is_some()) + usize::from(err_pipe.is_some());
        let active_pipes = Arc::new((Mutex::new(initial_pipes), Condvar::new()));

        let spawn_reader = |pipe: Option<Box<dyn Read + Send>>| {
            if let Some(mut p) = pipe {
                let b = buf.clone();
                let col = collecting.clone();
                let ap = active_pipes.clone();
                std::thread::spawn(move || {
                    let mut chunk = [0u8; 8192];
                    while let Ok(n) = p.read(&mut chunk) {
                        if n == 0 {
                            break;
                        }
                        if col.load(Ordering::Acquire)
                            && let Ok(mut guard) = b.lock()
                        {
                            guard.push(&chunk[..n]);
                        }
                    }
                    let (lock, cvar) = &*ap;
                    if let Ok(mut count) = lock.lock() {
                        *count = count.saturating_sub(1);
                        cvar.notify_all();
                    }
                });
            }
        };
        spawn_reader(out_pipe.map(|p| Box::new(p) as Box<dyn Read + Send>));
        spawn_reader(err_pipe.map(|p| Box::new(p) as Box<dyn Read + Send>));

        let clamped_s = timeout_s.clamp(1, 86_400);
        let deadline = Instant::now() + Duration::from_secs(clamped_s);
        let (exit_code, note): (i32, Option<String>) = loop {
            match child.try_wait() {
                Ok(Some(status)) => break (status.code().unwrap_or(1), None),
                Ok(None) => {
                    if cancel.load(Ordering::Acquire) {
                        kill_process_tree(&mut child);
                        break (DEVICE_EXEC_CANCEL_EXIT, Some("\n[Command cancelled]".to_string()));
                    }
                    if Instant::now() >= deadline {
                        kill_process_tree(&mut child);
                        break (
                            DEVICE_EXEC_TIMEOUT_EXIT,
                            Some(format!("\n[Command timed out after {clamped_s}s]")),
                        );
                    }
                    std::thread::sleep(Duration::from_millis(25));
                }
                Err(_) => break (1, None),
            }
        };

        // Drain stdout/stderr briefly after shell exit without hanging on background daemons
        // (such as `cua-driver serve` or `nohup ... &`) that inherit the pipes.
        {
            let (lock, cvar) = &*active_pipes;
            if let Ok(count) = lock.lock() {
                let _ = cvar.wait_timeout_while(
                    count,
                    Duration::from_millis(DEVICE_EXEC_DRAIN_MS),
                    |c| *c > 0,
                );
            }
        }
        collecting.store(false, Ordering::Release);

        let (mut text, truncated) = buf
            .lock()
            .map(|g| (g.text(), g.truncated))
            .unwrap_or_default();
        if let Some(suffix) = note {
            text.push_str(&suffix);
        }
        Ok(json!({
            "output": text,
            "exit_code": exit_code,
            "truncated": truncated,
        }))
    }
}

fn kill_process_tree(child: &mut std::process::Child) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let pid = child.id().to_string();
        let _ = Command::new("taskkill")
            .args(["/T", "/F", "/PID", &pid])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(0x0800_0000)
            .status();
        let _ = child.kill();
        let _ = child.wait();
    }
    #[cfg(not(windows))]
    {
        let pgid = format!("-{}", child.id());
        let _ = Command::new("kill")
            .args(["-9", &pgid])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        let _ = child.kill();
        let _ = child.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shell_path_converts_windows_drives_and_leaves_posix() {
        assert_eq!(shell_path(r"C:\Users\Ross\notes", true), "/c/Users/Ross/notes");
        assert_eq!(shell_path(r"D:\", true), "/d");
        assert_eq!(shell_path("/home/ross/work", false), "/home/ross/work");
    }

    #[test]
    fn tail_buffer_truncates_on_utf8_boundary() {
        let mut tb = TailBuffer::new(5);
        tb.push("hello".as_bytes());
        assert!(!tb.truncated);
        assert_eq!(tb.text(), "hello");

        tb.push("é!".as_bytes()); // 3 bytes; keeps last 5 bytes cleanly
        assert!(tb.truncated);
        assert_eq!(tb.text(), "loé!");
    }

    #[test]
    fn natural_cmp_orders_cua_driver_versions() {
        assert_eq!(
            natural_cmp("cua-driver-0.82.1", "cua-driver-0.9.0"),
            std::cmp::Ordering::Greater
        );
        assert_eq!(
            natural_cmp("cua-driver-0.100.0", "cua-driver-0.82.1"),
            std::cmp::Ordering::Greater
        );
        assert_eq!(
            natural_cmp("cua-driver-0.82.1", "cua-driver-0.82.1"),
            std::cmp::Ordering::Equal
        );
    }

    #[test]
    fn build_device_exec_env_prepends_cua_driver_strips_secrets_and_sets_msys_defaults() {
        let win_env = build_device_exec_env(
            vec![
                ("Path".to_string(), r"C:\Windows\System32".to_string()),
                ("HOME".to_string(), r"C:\Users\Ross".to_string()),
                ("HERMES_TOKEN".to_string(), "secret".to_string()),
                ("OPENAI_API_KEY".to_string(), "sk-123".to_string()),
                ("APP_SECRET".to_string(), "shh".to_string()),
                ("DB_PASSWORD".to_string(), "pw".to_string()),
                ("npm_config_foo".to_string(), "bar".to_string()),
            ],
            true,
            Some(r"C:\Users\Ross\AppData\Local\hermes\tools\cua-driver-0.82.1-win32-x64\cua-driver.exe"),
        );
        let win_map: HashMap<String, String> = win_env.into_iter().collect();
        assert_eq!(
            win_map.get("Path").map(String::as_str),
            Some(r"C:\Users\Ross\AppData\Local\hermes\tools\cua-driver-0.82.1-win32-x64;C:\Windows\System32")
        );
        assert_eq!(win_map.get("MSYS_NO_PATHCONV").map(String::as_str), Some("1"));
        assert_eq!(win_map.get("MSYS2_ARG_CONV_EXCL").map(String::as_str), Some("*"));
        assert!(!win_map.contains_key("HERMES_TOKEN"));
        assert!(!win_map.contains_key("OPENAI_API_KEY"));
        assert!(!win_map.contains_key("APP_SECRET"));
        assert!(!win_map.contains_key("DB_PASSWORD"));
        assert!(!win_map.contains_key("npm_config_foo"));
        assert_eq!(win_map.get("HOME").map(String::as_str), Some(r"C:\Users\Ross"));

        let win_existing = build_device_exec_env(
            vec![
                ("MSYS_NO_PATHCONV".to_string(), "0".to_string()),
                ("MSYS2_ARG_CONV_EXCL".to_string(), "/foo".to_string()),
            ],
            true,
            None,
        );
        let win_existing_map: HashMap<String, String> = win_existing.into_iter().collect();
        assert_eq!(
            win_existing_map.get("MSYS_NO_PATHCONV").map(String::as_str),
            Some("0")
        );
        assert_eq!(
            win_existing_map.get("MSYS2_ARG_CONV_EXCL").map(String::as_str),
            Some("/foo")
        );

        let linux_env = build_device_exec_env(
            vec![
                ("PATH".to_string(), "/usr/bin:/bin".to_string()),
                ("HOME".to_string(), "/home/rossam".to_string()),
            ],
            false,
            Some("/home/rossam/.hermes/tools/cua-driver-0.82.1-linux-x64/cua-driver"),
        );
        let linux_map: HashMap<String, String> = linux_env.into_iter().collect();
        assert_eq!(
            linux_map.get("PATH").map(String::as_str),
            Some("/home/rossam/.hermes/tools/cua-driver-0.82.1-linux-x64:/usr/bin:/bin")
        );
        assert!(!linux_map.contains_key("MSYS_NO_PATHCONV"));
        assert!(!linux_map.contains_key("MSYS2_ARG_CONV_EXCL"));
    }

    #[test]
    fn script_for_prepends_cua_driver_path_and_cwd() {
        let script = script_for(
            "cua-driver status",
            Some("/c/Users/Ross/my work"),
            Some("/c/Users/Ross/AppData/Local/hermes/tools/cua driver"),
        );
        let lines: Vec<&str> = script.lines().collect();
        assert_eq!(lines.len(), 3);
        assert_eq!(
            lines[0],
            "case \"${PATH-}\" in '/c/Users/Ross/AppData/Local/hermes/tools/cua driver'|'/c/Users/Ross/AppData/Local/hermes/tools/cua driver':*) ;; *) export PATH='/c/Users/Ross/AppData/Local/hermes/tools/cua driver'\"${PATH:+:$PATH}\" ;; esac"
        );
        assert_eq!(lines[1], "cd -- '/c/Users/Ross/my work' || exit 126");
        assert_eq!(lines[2], "cua-driver status");
    }

    #[test]
    fn authority_enforces_device_id_modes_and_grants() {
        let mut overrides = HashMap::new();
        overrides.insert("conn1:blocked".to_string(), "off".to_string());
        overrides.insert("conn1:trusted".to_string(), "on".to_string());
        let auth = DeviceAuthority::new(
            "tink-testdevice1234".to_string(),
            DeviceBridgeDefaultMode::Ask,
            overrides,
            "0.1.0",
        );

        let wrong = auth.authorize_auto("other-device", "conn1", Some("default"), "s1");
        assert!(matches!(wrong, Err((DEVICE_NOT_THIS, _))));

        assert!(matches!(
            auth.authorize_auto("tink-testdevice1234", "conn1", Some("default"), "s1"),
            Ok(DeviceAuthDecision::NeedsConsent)
        ));
        assert!(matches!(
            auth.authorize_auto("tink-testdevice1234", "conn1", Some("blocked"), "s1"),
            Ok(DeviceAuthDecision::Denied("off"))
        ));
        let granted = auth
            .authorize_auto("tink-testdevice1234", "conn1", Some("trusted"), "s1")
            .unwrap();
        let grant_id = match granted {
            DeviceAuthDecision::Granted(v) => v["grant"].as_str().unwrap().to_string(),
            _ => panic!("expected Granted"),
        };
        assert!(auth.release_grant("tink-testdevice1234", &grant_id).unwrap());
        assert!(!auth.release_grant("tink-testdevice1234", &grant_id).unwrap());

        let decl = auth.build_declaration_json("conn1", true, true);
        assert_eq!(decl["mode"], "ask");
        assert_eq!(decl["connection_id"], "conn1");
        assert_eq!(decl["off_profiles"], json!(["blocked"]));

        auth.update_policy(DeviceBridgeDefaultMode::Off, HashMap::new());
        let off = auth.build_declaration_json("conn1", true, true);
        assert_eq!(off["mode"], "off");
        assert!(off.get("hostname").is_none());
    }
}
