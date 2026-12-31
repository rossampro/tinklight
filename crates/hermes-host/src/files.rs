use std::collections::VecDeque;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::sync::{Mutex, OnceLock};

use chrono::Utc;

use crate::paths::{desktop_state_dir, log_file_path};

const MAX_RING_LINES: usize = 500;
const MAX_LOG_BYTES: u64 = 5 * 1024 * 1024;

fn rotate_log_if_needed(path: &std::path::Path, max_bytes: u64) {
    if let Ok(meta) = fs::metadata(path)
        && meta.len() >= max_bytes
    {
        let backup = path.with_file_name(format!(
            "{}.1",
            path.file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("desktop.log")
        ));
        let _ = fs::remove_file(&backup);
        let _ = fs::rename(path, backup);
    }
}

fn log_ring() -> &'static Mutex<VecDeque<String>> {
    static RING: OnceLock<Mutex<VecDeque<String>>> = OnceLock::new();
    RING.get_or_init(|| Mutex::new(VecDeque::with_capacity(MAX_RING_LINES)))
}

/// Append one timestamped diagnostic line to the in-memory ring and `desktop.log`.
pub fn log_line(level: &str, msg: &str) {
    let line = format!("{} [{}] {}", Utc::now().format("%Y-%m-%dT%H:%M:%S%.3fZ"), level, msg);
    if let Ok(mut ring) = log_ring().lock() {
        if ring.len() >= MAX_RING_LINES {
            ring.pop_front();
        }
        ring.push_back(line.clone());
    }
    let path = log_file_path();
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    rotate_log_if_needed(&path, MAX_LOG_BYTES);
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(&path) {
        let _ = writeln!(file, "{line}");
    }
}

pub fn recent_logs() -> Vec<String> {
    log_ring()
        .lock()
        .map(|r| r.iter().cloned().collect())
        .unwrap_or_default()
}

/// Dispatch `open::that_detached` on a dedicated OS thread so Win32 `ShellExecuteExW`
/// never pumps a nested message loop on GPUI's UI thread (which re-enters `WndProc`
/// and panics with `RefCell already borrowed`).
fn spawn_open_detached(target: std::ffi::OsString) -> std::io::Result<()> {
    let label = target.to_string_lossy().into_owned();
    std::thread::Builder::new()
        .name("tinklight-open".into())
        .spawn(move || {
            #[cfg(target_os = "linux")]
            {
                let gio_err = match std::process::Command::new("gio")
                    .arg("open")
                    .arg(&target)
                    .output()
                {
                    Ok(out) if out.status.success() => return,
                    Ok(out) => {
                        let stderr = String::from_utf8_lossy(&out.stderr);
                        let stderr = stderr.trim();
                        Some(format!("gio exited {}: {stderr}", out.status))
                    }
                    Err(e) => Some(format!("gio failed: {e}")),
                };
                if let Err(e) = open::that_detached(&target) {
                    if let Some(ge) = gio_err {
                        log_line("WARN", &format!("failed to open {label} ({ge}; fallback: {e})"));
                    } else {
                        log_line("WARN", &format!("failed to open {label}: {e}"));
                    }
                }
            }
            #[cfg(not(target_os = "linux"))]
            {
                if let Err(e) = open::that_detached(&target) {
                    log_line("WARN", &format!("failed to open {label}: {e}"));
                }
            }
        })
        .map(|_| ())
}

pub fn open_logs_dir() -> std::io::Result<()> {
    let dir = desktop_state_dir();
    fs::create_dir_all(&dir)?;
    spawn_open_detached(dir.into_os_string())
}

const SAFE_OPEN_EXTENSIONS: &[&str] = &[
    "png", "jpg", "jpeg", "gif", "webp", "bmp", "svg", "ico", "tiff", "tif", "avif", "heic", "mp3",
    "wav", "ogg", "flac", "m4a", "aac", "opus", "mp4", "m4v", "webm", "mkv", "mov", "pdf", "epub",
    "rtf", "docx", "xlsx", "pptx", "odt", "ods", "odp", "txt", "md", "json", "csv", "log", "yaml",
    "yml", "toml", "xml", "zip", "tar", "gz", "7z",
];

/// Return `true` only for known non-executable media and document extensions.
pub fn is_safe_open_local_path(path: &std::path::Path) -> bool {
    let Some(ext) = path.extension().and_then(|s| s.to_str()) else {
        return false;
    };
    let lower = ext.to_ascii_lowercase();
    SAFE_OPEN_EXTENSIONS.contains(&lower.as_str())
}

/// Safely open an existing local media/document file with the OS default handler.
/// Refuses executable, script, shortcut, or extensionless files.
pub fn open_local_file(path: &std::path::Path) -> std::io::Result<()> {
    if !path.is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "file does not exist",
        ));
    }
    if !is_safe_open_local_path(path) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "blocked opening potentially executable file type",
        ));
    }
    spawn_open_detached(path.as_os_str().to_os_string())
}

/// Read image bytes from the Wayland clipboard via `wl-paste` when GPUI's
/// native clipboard does not expose image entries.
#[cfg(target_os = "linux")]
pub fn read_wayland_clipboard_image() -> Option<(Vec<u8>, &'static str)> {
    const MAX_CLIPBOARD_IMAGE_BYTES: usize = 16 * 1024 * 1024;
    std::env::var_os("WAYLAND_DISPLAY")?;
    let types_out = std::process::Command::new("wl-paste")
        .arg("--list-types")
        .output()
        .ok()?;
    if !types_out.status.success() {
        return None;
    }
    let types_text = String::from_utf8_lossy(&types_out.stdout);
    let (mime, ext) = [
        ("image/png", "png"),
        ("image/jpeg", "jpg"),
        ("image/webp", "webp"),
    ]
    .into_iter()
    .find(|(m, _)| types_text.lines().any(|line| line.trim() == *m))?;
    let out = std::process::Command::new("wl-paste")
        .args(["--no-newline", "--type", mime])
        .output()
        .ok()?;
    if !out.status.success()
        || out.stdout.is_empty()
        || out.stdout.len() > MAX_CLIPBOARD_IMAGE_BYTES
    {
        return None;
    }
    Some((out.stdout, ext))
}

#[cfg(not(target_os = "linux"))]
pub fn read_wayland_clipboard_image() -> Option<(Vec<u8>, &'static str)> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn rotate_log_moves_oversized_file_to_dot_1() {
        let dir = std::env::temp_dir().join(format!("hermes_log_rot_{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let log_path = dir.join("desktop.log");
        let backup = dir.join("desktop.log.1");
        let _ = fs::remove_file(&backup);
        fs::write(&log_path, "x".repeat(64)).unwrap();
        rotate_log_if_needed(&log_path, 32);
        assert!(!log_path.exists());
        assert!(backup.exists());
        let _ = fs::remove_file(&backup);
        let _ = fs::remove_dir(&dir);
    }

    #[test]
    fn safe_open_local_path_allows_media_docs_and_blocks_executables() {
        for safe in ["shot.png", "clip.MP4", "report.pdf", "notes.md", "track.mp3", "data.csv"] {
            assert!(is_safe_open_local_path(Path::new(safe)), "expected safe: {safe}");
        }
        for unsafe_path in [
            "calc.exe",
            "run.bat",
            "run.CMD",
            "script.ps1",
            "drop.vbs",
            "shortcut.lnk",
            "setup.msi",
            "evil.js",
            "noext",
        ] {
            assert!(
                !is_safe_open_local_path(Path::new(unsafe_path)),
                "expected blocked: {unsafe_path}"
            );
        }
    }

    #[test]
    fn open_local_file_validates_synchronously_before_spawning() {
        let missing = std::env::temp_dir().join("tinklight_nonexistent_open_test.csv");
        let _ = fs::remove_file(&missing);
        assert_eq!(
            open_local_file(&missing).unwrap_err().kind(),
            std::io::ErrorKind::NotFound
        );

        let unsafe_file = std::env::temp_dir().join(format!("tinklight_unsafe_{}.exe", std::process::id()));
        fs::write(&unsafe_file, b"nope").unwrap();
        let err = open_local_file(&unsafe_file).unwrap_err();
        let _ = fs::remove_file(&unsafe_file);
        assert_eq!(err.kind(), std::io::ErrorKind::PermissionDenied);
    }
}
