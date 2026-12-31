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
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

pub const DEVICE_REFUSED: i64 = 4403;
pub const DEVICE_NOT_THIS: i64 = 4404;
pub const DEVICE_CANNOT_RUN: i64 = 4500;

pub const DEVICE_GRANT_TTL_SECS: u64 = 12 * 60 * 60;
pub const DEVICE_EXEC_OUTPUT_CAP: usize = 1024 * 1024;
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

pub fn find_cua_driver() -> Option<String> {
    let names = if cfg!(windows) {
        ["cua-driver.exe", "cua-driver"]
    } else {
        ["cua-driver", "cua-driver.exe"]
    };
    let tools_dir = crate::paths::hermes_root().join("tools");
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
        dirs.sort();
        dirs.reverse();
        for dir in dirs {
            for name in names {
                let candidate = dir.join(name);
                if candidate.is_file() {
                    return Some(candidate.to_string_lossy().to_string());
                }
            }
        }
    }
    for name in names {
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
        computer_use: find_cua_driver().is_some(),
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

fn script_for(command: &str, cwd: Option<&str>) -> String {
    match cwd.map(str::trim).filter(|s| !s.is_empty()) {
        Some(dir) => format!("cd -- {} || exit 126\n{command}", quote_posix(dir)),
        None => command.to_string(),
    }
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
        let shell = {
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
            shell
        };
        let _guard = RunningGuard {
            inner: self.inner.clone(),
            exec_id: exec_id.to_string(),
        };

        let script = script_for(command, cwd);
        let flag = if login { "-lc" } else { "-c" };
        let mut cmd = Command::new(&shell);
        cmd.args([flag, &script])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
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
        let out_pipe = child.stdout.take();
        let err_pipe = child.stderr.take();

        let out_handle = out_pipe.map(|mut pipe| {
            let b = buf.clone();
            std::thread::spawn(move || {
                let mut chunk = [0u8; 8192];
                while let Ok(n) = pipe.read(&mut chunk) {
                    if n == 0 {
                        break;
                    }
                    if let Ok(mut guard) = b.lock() {
                        guard.push(&chunk[..n]);
                    }
                }
            })
        });
        let err_handle = err_pipe.map(|mut pipe| {
            let b = buf.clone();
            std::thread::spawn(move || {
                let mut chunk = [0u8; 8192];
                while let Ok(n) = pipe.read(&mut chunk) {
                    if n == 0 {
                        break;
                    }
                    if let Ok(mut guard) = b.lock() {
                        guard.push(&chunk[..n]);
                    }
                }
            })
        });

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

        if let Some(h) = out_handle {
            let _ = h.join();
        }
        if let Some(h) = err_handle {
            let _ = h.join();
        }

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
