pub mod audio_win;
pub mod credentials;
pub mod device_bridge;
pub mod external;
pub mod files;
pub mod fs_tree;
pub mod git;
pub mod media_server;
pub mod paths;
pub mod pty;
pub mod single_instance;
pub mod webview_win;
pub mod win32_os;
pub mod window_win32;

pub use audio_win::{
    LiveDuplexAudio, NativeAudioRecorder, UiSoundCue, compute_pcm16_rms, encode_wav_pcm16_mono,
    play_audio_bytes, play_audio_bytes_with_done, play_ui_chime, stop_audio_playback,
    synthesize_ui_chime,
};
pub use credentials::{
    credential_backend_name, credential_target, delete_secret, load_secret, store_secret,
};
pub use device_bridge::{
    DEVICE_CANNOT_RUN, DEVICE_EXEC_CANCEL_EXIT, DEVICE_EXEC_OUTPUT_CAP, DEVICE_EXEC_TIMEOUT_EXIT,
    DEVICE_GRANT_TTL_SECS, DEVICE_NOT_THIS, DEVICE_REFUSED, DeviceAuthDecision, DeviceAuthority,
    DeviceBridgeDefaultMode, DeviceEffectiveMode, DeviceFacts, TailBuffer, detect_device_facts,
    find_posix_shell, generate_device_id, shell_path,
};
pub use external::{ExternalUrlError, open_external_url, validate_external_url};
pub use files::{
    is_safe_open_local_path, log_line, open_local_file, open_logs_dir,
    read_wayland_clipboard_image, recent_logs,
};
pub use fs_tree::{
    FsEntry, create_dir, create_file, delete_entry, list_dir_children, read_text_preview,
    rename_entry, write_text_file,
};
pub use git::{
    GitChangedFile, GitPullRequest, GitReviewSnapshot, GitWorktree, git_checkout_branch,
    git_commit, git_create_pr, git_file_diff, git_list_prs, git_push, git_revert, git_root,
    git_stage, git_status, git_unstage, git_worktree_add, git_worktree_remove, parse_gh_prs_json,
    parse_porcelain_status, parse_worktrees,
};
pub use media_server::{
    LocalMediaServer, ResolvedPreviewTarget, audio_mime_for_ext, is_audio_ext, is_pdf_ext,
    is_video_ext, parse_byte_range, preview_mime_for_ext, resolve_preview_target,
    video_mime_for_ext,
};
pub use paths::{
    connections_path, desktop_state_dir, display_hermes_home, hermes_home, hermes_root,
    import_custom_wallpaper, log_file_path, migrate_legacy_state, preferences_path,
    profile_avatar_in_dir, profile_avatar_path, wallpapers_dir,
};
pub use pty::{NativePtyManager, TerminalLine, TerminalSpan, ansi_256_to_rgb};
pub use single_instance::SingleInstanceGuard;
pub use webview_win::{
    DEFAULT_ARTIFACT_HTML, EmbeddedWebView, build_preview_act_script, build_preview_read_script,
    is_allowed_preview_url, parse_webview_eval_json, parse_webview_vault_eval_json,
    preview_page_origin, slice_preview_read_result,
};
pub use win32_os::{
    TraySignal, Win32TrayHost, app_user_model_reg_subkey, apply_window_icon_from_ico,
    is_window_foreground, pick_ico_entry, raise_window, register_windows_app_identity,
    set_launch_at_login,
};
pub use window_win32::apply_dwm_appearance;

pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const APP_GIT_SHA: &str = env!("TINKLIGHT_GIT_SHA");

pub fn format_display_version(version: &str, git_sha: &str) -> String {
    let sha = git_sha.trim();
    if sha.is_empty() || sha == "unknown" {
        version.to_string()
    } else {
        format!("{version} ({sha})")
    }
}

pub fn app_display_version() -> String {
    format_display_version(APP_VERSION, APP_GIT_SHA)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_display_version_appends_known_sha_only() {
        assert_eq!(format_display_version("0.2.0", "abc1234"), "0.2.0 (abc1234)");
        assert_eq!(format_display_version("0.2.0", "unknown"), "0.2.0");
        assert_eq!(format_display_version("0.2.0", ""), "0.2.0");
        assert_eq!(format_display_version("0.2.0", "   "), "0.2.0");
    }

    #[test]
    fn external_url_blocks_dangerous_schemes() {
        assert!(validate_external_url("https://nousresearch.com").is_ok());
        assert!(validate_external_url("http://127.0.0.1:8080/health").is_ok());
        assert!(validate_external_url("file:///C:/Windows/System32/cmd.exe").is_err());
        assert!(validate_external_url("javascript:alert(1)").is_err());
        assert!(validate_external_url("cmd://run").is_err());
    }

    #[test]
    fn preview_url_allowlist_blocks_dangerous_schemes() {
        assert!(is_allowed_preview_url("https://example.com"));
        assert!(is_allowed_preview_url("http://127.0.0.1:5173"));
        assert!(is_allowed_preview_url("about:blank"));
        assert!(is_allowed_preview_url("data:text/html,<h1>hi</h1>"));
        assert!(!is_allowed_preview_url("file:///C:/secret.txt"));
        assert!(!is_allowed_preview_url("javascript:alert(1)"));
        assert!(!is_allowed_preview_url("cmd://calc"));
    }

    #[test]
    fn profile_home_resolves_default_and_named() {
        let root = hermes_root();
        assert_eq!(hermes_home(None), root);
        assert_eq!(hermes_home(Some("default")), root);
        assert_eq!(hermes_home(Some("work")), root.join("profiles").join("work"));
    }

    #[test]
    fn git_porcelain_and_worktree_parsers() {
        let raw = "## main...origin/main\nM  src/a.rs\n M src/b.rs\n?? src/new.rs\nR  old.rs -> new.rs\n";
        let (branch, files) = parse_porcelain_status(raw);
        assert_eq!(branch, "main");
        assert_eq!(files.len(), 4);
        assert!(files[0].is_staged() && !files[0].is_unstaged());
        assert!(!files[1].is_staged() && files[1].is_unstaged());
        assert_eq!(files[2].badge(), '?');
        assert_eq!(files[3].path, "new.rs");

        let wt = "worktree C:/repo\nHEAD abc\nbranch refs/heads/main\n\nworktree C:/repo-wt\nHEAD def\nbranch refs/heads/feat\n";
        let trees = parse_worktrees(wt);
        assert_eq!(trees.len(), 2);
        assert_eq!(trees[0].branch.as_deref(), Some("main"));
        assert_eq!(trees[1].branch.as_deref(), Some("feat"));
    }
}
