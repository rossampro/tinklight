use std::collections::VecDeque;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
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

pub fn open_logs_dir() -> std::io::Result<()> {
    let dir = desktop_state_dir();
    fs::create_dir_all(&dir)?;
    open::that_detached(&dir)
}

/// Open a native multi-file picker for composer attachments.
pub fn pick_attachment_files() -> Vec<PathBuf> {
    rfd::FileDialog::new()
        .set_title("Attach files")
        .pick_files()
        .unwrap_or_default()
}

/// Open a native single-image picker for bot avatars (PNG/JPEG/WebP).
pub fn pick_avatar_image() -> Option<PathBuf> {
    rfd::FileDialog::new()
        .set_title("Choose bot avatar")
        .add_filter("Images", &["png", "jpg", "jpeg", "webp"])
        .pick_file()
}

/// Open a native single-file picker for importing a session JSON export.
pub fn pick_import_session_file() -> Option<PathBuf> {
    rfd::FileDialog::new()
        .set_title("Import session JSON")
        .add_filter("JSON", &["json"])
        .pick_file()
}

/// Open a native save dialog for exporting a session as JSON.
pub fn pick_export_session_path(suggested_name: &str) -> Option<PathBuf> {
    rfd::FileDialog::new()
        .set_title("Export session JSON")
        .set_file_name(suggested_name)
        .add_filter("JSON", &["json"])
        .save_file()
}

const SAFE_OPEN_EXTENSIONS: &[&str] = &[
    "png", "jpg", "jpeg", "gif", "webp", "bmp", "svg", "ico", "mp3", "wav", "ogg", "flac", "m4a",
    "aac", "opus", "mp4", "webm", "mkv", "mov", "pdf", "txt", "md", "json", "csv", "log", "yaml",
    "yml", "toml", "xml",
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
    open::that_detached(path)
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
        for safe in ["shot.png", "clip.MP4", "report.pdf", "notes.md", "track.mp3"] {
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
}
