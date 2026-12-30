use std::path::{Path, PathBuf};

/// Pure Hermes root resolver matching `hermes_constants.py::_platform_default_hermes_home`.
pub fn hermes_root_from_env(
    hermes_home_env: Option<&str>,
    data_dir_suffix: Option<&str>,
    local_appdata: Option<&str>,
    home_dir: Option<&Path>,
    is_windows: bool,
) -> PathBuf {
    if let Some(env_home) = hermes_home_env.map(str::trim).filter(|s| !s.is_empty()) {
        return PathBuf::from(env_home);
    }
    let suffix = data_dir_suffix.unwrap_or("");
    if is_windows {
        let base = local_appdata
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                home_dir
                    .unwrap_or_else(|| Path::new("."))
                    .join("AppData")
                    .join("Local")
            });
        return base.join(format!("hermes{suffix}"));
    }
    home_dir
        .unwrap_or_else(|| Path::new("."))
        .join(format!(".hermes{suffix}"))
}

/// Resolve the active Hermes root matching `hermes_constants.py` without hardcoding `~/.hermes`.
pub fn hermes_root() -> PathBuf {
    let hermes_home_env = std::env::var("HERMES_HOME").ok();
    let data_dir_suffix = std::env::var("HERMES_DATA_DIR_SUFFIX").ok();
    let local_appdata = std::env::var("LOCALAPPDATA").ok();
    let home = dirs::home_dir();
    hermes_root_from_env(
        hermes_home_env.as_deref(),
        data_dir_suffix.as_deref(),
        local_appdata.as_deref(),
        home.as_deref(),
        cfg!(windows),
    )
}

pub fn hermes_home(profile: Option<&str>) -> PathBuf {
    let root = hermes_root();
    match profile.map(str::trim) {
        None | Some("") | Some("default") => root,
        Some(name) => root.join("profiles").join(name),
    }
}

pub fn display_hermes_home(profile: Option<&str>) -> String {
    hermes_home(profile).display().to_string()
}

/// Isolated state directory for Tinklight (`%LOCALAPPDATA%\Tinklight`).
pub fn desktop_state_dir() -> PathBuf {
    let base = dirs::data_local_dir().unwrap_or_else(hermes_root);
    base.join("Tinklight")
}

/// Copy settings saved under the pre-Tinklight name, without overwriting newer ones.
pub fn migrate_legacy_state() {
    let new = desktop_state_dir();
    let old = new.with_file_name("HermesDesktopRs");
    for name in ["ui-preferences.json", "connections.json"] {
        let (from, to) = (old.join(name), new.join(name));
        if from.is_file() && !to.exists() && std::fs::create_dir_all(&new).is_ok() {
            let _ = std::fs::copy(from, to);
        }
    }
}

pub fn log_file_path() -> PathBuf {
    desktop_state_dir().join("desktop.log")
}

pub fn preferences_path() -> PathBuf {
    desktop_state_dir().join("ui-preferences.json")
}

pub fn connections_path() -> PathBuf {
    desktop_state_dir().join("connections.json")
}

/// Directory holding user-uploaded custom chat/window background images.
pub fn wallpapers_dir() -> PathBuf {
    desktop_state_dir().join("wallpapers")
}

/// Validate and copy a user-selected image into `%LOCALAPPDATA%\Tinklight\wallpapers\`.
pub fn import_custom_wallpaper(src: &Path) -> Result<PathBuf, String> {
    use sha2::{Digest, Sha256};

    if !src.is_file() {
        return Err("Selected image file does not exist.".to_string());
    }
    let ext = src
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default();
    if !matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp") {
        return Err("Unsupported image format. Choose a PNG, JPEG, or WebP file.".to_string());
    }
    let meta = std::fs::metadata(src).map_err(|e| format!("Could not read image metadata: {e}"))?;
    const MAX_BYTES: u64 = 25 * 1024 * 1024;
    if meta.len() > MAX_BYTES {
        return Err("Image is larger than 25 MB.".to_string());
    }
    let bytes = std::fs::read(src).map_err(|e| format!("Could not read image: {e}"))?;
    let hash = Sha256::digest(&bytes);
    let short_hash = format!(
        "{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        hash[0], hash[1], hash[2], hash[3], hash[4], hash[5]
    );
    let raw_stem = src
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("wallpaper");
    let stem: String = raw_stem
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .take(36)
        .collect();
    let stem = if stem.trim_matches('_').is_empty() {
        "wallpaper".to_string()
    } else {
        stem
    };
    let dir = wallpapers_dir();
    std::fs::create_dir_all(&dir)
        .map_err(|e| format!("Could not create wallpapers directory: {e}"))?;
    let dst = dir.join(format!("{short_hash}_{stem}.{ext}"));
    if !dst.exists() {
        std::fs::write(&dst, &bytes).map_err(|e| format!("Could not save wallpaper: {e}"))?;
    }
    Ok(dst)
}

/// Find a profile's avatar image inside `<profile_dir>/assets/avatar.<ext>`.
pub fn profile_avatar_in_dir(profile_dir: &Path) -> Option<PathBuf> {
    let assets = profile_dir.join("assets");
    ["png", "jpg", "jpeg", "webp"]
        .into_iter()
        .map(|ext| assets.join(format!("avatar.{ext}")))
        .find(|p| p.is_file())
}

/// Find the local avatar image for `profile` under its profile-aware Hermes home.
pub fn profile_avatar_path(profile: &str) -> Option<PathBuf> {
    profile_avatar_in_dir(&hermes_home(Some(profile)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_uses_local_appdata_hermes() {
        let resolved = hermes_root_from_env(
            None,
            None,
            Some(r"C:\Users\Alice\AppData\Local"),
            Some(Path::new(r"C:\Users\Alice")),
            true,
        );
        assert_eq!(resolved, PathBuf::from(r"C:\Users\Alice\AppData\Local").join("hermes"));
    }

    #[test]
    fn windows_falls_back_to_home_appdata_local() {
        let resolved = hermes_root_from_env(
            None,
            None,
            Some("   "),
            Some(Path::new(r"C:\Users\Alice")),
            true,
        );
        assert_eq!(
            resolved,
            PathBuf::from(r"C:\Users\Alice").join("AppData").join("Local").join("hermes")
        );
    }

    #[test]
    fn data_dir_suffix_and_env_override() {
        let suffixed_win = hermes_root_from_env(
            None,
            Some("-dev"),
            Some(r"C:\Local"),
            Some(Path::new(r"C:\Users\Alice")),
            true,
        );
        assert_eq!(suffixed_win, PathBuf::from(r"C:\Local").join("hermes-dev"));

        let override_home = hermes_root_from_env(
            Some(r"D:\CustomHermes"),
            Some("-dev"),
            Some(r"C:\Local"),
            Some(Path::new(r"C:\Users\Alice")),
            true,
        );
        assert_eq!(override_home, PathBuf::from(r"D:\CustomHermes"));
    }

    #[test]
    fn posix_uses_dot_hermes() {
        let resolved = hermes_root_from_env(
            None,
            Some("-canary"),
            None,
            Some(Path::new("/home/alice")),
            false,
        );
        assert_eq!(resolved, PathBuf::from("/home/alice").join(".hermes-canary"));
    }

    #[test]
    fn profile_avatar_in_dir_finds_supported_extensions() {
        let tmp = std::env::temp_dir().join(format!("hermes-avatar-test-{}", std::process::id()));
        let assets = tmp.join("assets");
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&assets).unwrap();
        assert!(profile_avatar_in_dir(&tmp).is_none());

        let webp = assets.join("avatar.webp");
        std::fs::write(&webp, b"RIFF").unwrap();
        assert_eq!(profile_avatar_in_dir(&tmp), Some(webp.clone()));

        let png = assets.join("avatar.png");
        std::fs::write(&png, b"\x89PNG").unwrap();
        assert_eq!(profile_avatar_in_dir(&tmp), Some(png));

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
