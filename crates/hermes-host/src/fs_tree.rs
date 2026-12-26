use std::fs;
use std::path::{Path, PathBuf};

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

/// Create an empty file (fails if parent is missing or file already exists).
pub fn create_file(path: &Path) -> Result<(), String> {
    if path.exists() {
        return Err(format!("Already exists: {}", path.display()));
    }
    fs::File::create(path)
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// Create a directory (and missing parents).
pub fn create_dir(path: &Path) -> Result<(), String> {
    fs::create_dir_all(path).map_err(|e| e.to_string())
}

/// Rename a file or directory.
pub fn rename_entry(from: &Path, to: &Path) -> Result<(), String> {
    if to.exists() {
        return Err(format!("Target already exists: {}", to.display()));
    }
    fs::rename(from, to).map_err(|e| e.to_string())
}

/// Delete a file or directory recursively.
pub fn delete_entry(path: &Path) -> Result<(), String> {
    let meta = fs::metadata(path).map_err(|e| e.to_string())?;
    if meta.is_dir() {
        fs::remove_dir_all(path).map_err(|e| e.to_string())
    } else {
        fs::remove_file(path).map_err(|e| e.to_string())
    }
}

/// Overwrite a text file with UTF-8 content.
pub fn write_text_file(path: &Path, content: &str) -> Result<(), String> {
    fs::write(path, content).map_err(|e| e.to_string())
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

    #[test]
    fn fs_crud_create_rename_write_delete_roundtrip() {
        let root = std::env::temp_dir().join(format!("hermes_fs_crud_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        create_dir(&root).unwrap();
        let f1 = root.join("alpha.txt");
        create_file(&f1).unwrap();
        write_text_file(&f1, "hello world").unwrap();
        assert_eq!(read_text_preview(&f1, 1024).unwrap(), "hello world");
        let f2 = root.join("beta.txt");
        rename_entry(&f1, &f2).unwrap();
        assert!(!f1.exists());
        assert!(f2.exists());
        let sub = root.join("sub");
        create_dir(&sub).unwrap();
        assert!(sub.is_dir());
        delete_entry(&sub).unwrap();
        delete_entry(&f2).unwrap();
        delete_entry(&root).unwrap();
        assert!(!root.exists());
    }
}
