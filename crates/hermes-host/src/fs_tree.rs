use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc;

use notify::{Event, RecommendedWatcher, RecursiveMode, Watcher};

const IGNORED_DIRS: &[&str] = &[
    ".git",
    "node_modules",
    "target",
    "__pycache__",
    ".venv",
    "dist",
    "build",
    ".next",
];

#[derive(Debug, Clone)]
pub struct FsEntry {
    pub path: PathBuf,
    pub name: String,
    pub is_dir: bool,
    pub depth: usize,
}

/// List direct children of `dir` sorted dirs-first, skipping noisy build directories.
pub fn list_dir_children(dir: &Path, depth: usize) -> Vec<FsEntry> {
    let Ok(rd) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut entries = Vec::new();
    for item in rd.flatten() {
        let path = item.path();
        let name = item.file_name().to_string_lossy().into_owned();
        let is_dir = item.file_type().is_ok_and(|ft| ft.is_dir());
        if is_dir && IGNORED_DIRS.contains(&name.as_str()) {
            continue;
        }
        entries.push(FsEntry {
            path,
            name,
            is_dir,
            depth,
        });
    }
    entries.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()))
    });
    entries
}

/// Read a bounded UTF-8 text preview (at most `max_bytes` bytes). Rejects binary files cleanly.
pub fn read_text_preview(path: &Path, max_bytes: usize) -> Result<String, String> {
    use std::io::Read;

    let meta = fs::metadata(path).map_err(|e| e.to_string())?;
    if meta.is_dir() {
        return Err("Cannot preview a directory".to_string());
    }
    let file = fs::File::open(path).map_err(|e| e.to_string())?;
    let limit = (max_bytes as u64).saturating_add(1);
    let mut bytes = Vec::with_capacity(max_bytes.min(64 * 1024));
    file.take(limit)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    let truncated = bytes.len() > max_bytes;
    if truncated {
        bytes.truncate(max_bytes);
    }
    if bytes.contains(&0) {
        return Err("Binary file preview not supported".to_string());
    }
    let mut text = String::from_utf8_lossy(&bytes).into_owned();
    if truncated {
        text.push_str("\n\n… (truncated)");
    }
    Ok(text)
}

pub fn pick_workspace_folder() -> Option<PathBuf> {
    rfd::FileDialog::new()
        .set_title("Open workspace folder")
        .pick_folder()
}

pub struct WorkspaceWatcher {
    _watcher: RecommendedWatcher,
    pub rx: mpsc::Receiver<()>,
}

impl WorkspaceWatcher {
    pub fn watch(root: &Path) -> Option<Self> {
        let (tx, rx) = mpsc::channel();
        let mut watcher = notify::recommended_watcher(move |res: notify::Result<Event>| {
            if res.is_ok() {
                let _ = tx.send(());
            }
        })
        .ok()?;
        watcher.watch(root, RecursiveMode::Recursive).ok()?;
        Some(Self {
            _watcher: watcher,
            rx,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_text_preview_caps_oversized_and_rejects_binary() {
        let dir = std::env::temp_dir();
        let big = dir.join("hermes_preview_big_test.txt");
        let bin = dir.join("hermes_preview_bin_test.bin");

        fs::write(&big, "a".repeat(200)).unwrap();
        let preview = read_text_preview(&big, 50).unwrap();
        assert!(preview.starts_with(&"a".repeat(50)));
        assert!(preview.ends_with("… (truncated)"));
        let _ = fs::remove_file(&big);

        fs::write(&bin, [b'h', b'i', 0, b'x']).unwrap();
        let err = read_text_preview(&bin, 50).unwrap_err();
        assert!(err.contains("Binary"));
        let _ = fs::remove_file(&bin);
    }
}
