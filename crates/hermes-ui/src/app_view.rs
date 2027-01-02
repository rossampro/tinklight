use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{
    Context, Entity, FocusHandle, FollowMode, KeyDownEvent, ListAlignment, ListState, ScrollHandle,
    Window, div, prelude::*, px,
};
use hermes_gateway::{ConnectionKind, SavedConnection};
use hermes_host::{EmbeddedWebView, NativePtyManager};
use hermes_protocol::{
    DesktopActionId, DesktopCommandSurface, DesktopPickerId, GatewayEvent, canonical_slash_name,
    fuzzy_rank, lookup_command_surface,
};
use hermes_theme::{FONT_BODY, TITLEBAR_HEIGHT, to_hsla};
use tokio::sync::mpsc::UnboundedSender;

use crate::bridge::{AppCommand, GatewayUiUpdate};
use crate::chat_views::{render_composer, render_server_requests, render_transcript};
use crate::overlays::{PaletteCmd, palette_items, render_overlay, render_status_banner};
use crate::pages::render_page;
use crate::primitives::{
    SmoothScrollState, StreamRevealState, TextInput, TextInputAction, extract_remote_image_refs,
};
use crate::right_sidebar::render_right_sidebar;
use crate::shell_nav::render_global_nav;
use crate::shell_sidebar::render_sidebar;
use crate::shell_statusbar::{render_status_bar, statusbar_height};
use crate::shell_titlebar::render_titlebar;
use crate::state::{
    ActiveOverlay, ActivePage, AppState, ChatMessage, ConnectionBanner, RightPaneTab, SessionKey,
};

fn preview_file_watch_sig(target: &std::path::Path) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut max_mtime: u64 = 0;
    let mut count: usize = 0;
    let check = |p: &std::path::Path, acc: &mut u64| {
        if let Ok(meta) = std::fs::metadata(p)
            && let Ok(mod_t) = meta.modified()
            && let Ok(dur) = mod_t.duration_since(std::time::UNIX_EPOCH)
        {
            let mut h = std::collections::hash_map::DefaultHasher::new();
            p.hash(&mut h);
            dur.as_nanos().hash(&mut h);
            meta.len().hash(&mut h);
            *acc ^= h.finish();
        }
    };
    check(target, &mut max_mtime);
    if let Some(dir) = target.parent()
        && let Ok(entries) = std::fs::read_dir(dir)
    {
        for entry in entries.flatten() {
            if count >= 32 {
                break;
            }
            let p = entry.path();
            if p.is_file()
                && p.extension().and_then(|e| e.to_str()).is_some_and(|ext| {
                    matches!(
                        ext.to_ascii_lowercase().as_str(),
                        "html" | "htm" | "css" | "js" | "mjs" | "svg" | "json"
                    )
                })
            {
                check(&p, &mut max_mtime);
                count += 1;
            }
        }
    }
    max_mtime
}

pub fn format_notification_preview(
    thread_name: &str,
    response_text: Option<&str>,
) -> (String, String) {
    let clean_name = {
        let t = thread_name.trim();
        if t.is_empty() { "Chat" } else { t }
    };
    let raw_title = format!("Response in {clean_name}");
    let title = if raw_title.chars().count() > 60 {
        let mut s: String = raw_title.chars().take(59).collect();
        s.push('…');
        s
    } else {
        raw_title
    };

    let mut in_fence = false;
    let mut parts = Vec::new();
    for raw_line in response_text.unwrap_or("").lines() {
        let trimmed = raw_line.trim();
        if trimmed.starts_with("```") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence || trimmed.is_empty() {
            continue;
        }
        parts.push(
            trimmed
                .trim_start_matches(['#', '>', '-', '*', ' '])
                .replace("**", "")
                .replace('`', ""),
        );
    }
    let cleaned_body = parts.join(" ");
    let collapsed = cleaned_body
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let body = if collapsed.is_empty() {
        "Response ready.".to_string()
    } else if collapsed.chars().count() > 180 {
        let mut s: String = collapsed.chars().take(179).collect();
        s.push('…');
        s
    } else {
        collapsed
    };
    (title, body)
}

fn preview_label_for_url(url: &str) -> String {
    let trimmed = url.trim();
    let without_scheme = trimmed
        .split_once("://")
        .map(|(_, rest)| rest)
        .unwrap_or(trimmed);
    let host_part = without_scheme
        .split('/')
        .next()
        .unwrap_or(without_scheme)
        .trim();
    if !host_part.is_empty() && !host_part.starts_with("data:") {
        return host_part.to_string();
    }
    let short: String = trimmed.chars().take(24).collect();
    if short.is_empty() {
        "Preview".to_string()
    } else {
        short
    }
}

pub struct HermesAppView {
    pub state: AppState,
    pub transcript_list: ListState,
    pub split_transcript_list: ListState,
    pub transcript_scroll_anim: Rc<RefCell<SmoothScrollState>>,
    pub split_transcript_scroll_anim: Rc<RefCell<SmoothScrollState>>,
    pub stream_reveals: HashMap<String, StreamRevealState>,
    pub transcript_transition_seq: u64,
    pub last_auto_resume_probe: HashMap<String, Instant>,
    pub palette_scroll: ScrollHandle,
    pub model_scroll: ScrollHandle,
    pub slash_scroll: ScrollHandle,
    pub at_ref_scroll: ScrollHandle,
    pub sidebar_scroll: ScrollHandle,
    pub files_scroll: ScrollHandle,
    pub review_scroll: ScrollHandle,
    pub page_scroll: ScrollHandle,
    pub composer_input: Entity<TextInput>,
    pub search_input: Entity<TextInput>,
    pub palette_input: Entity<TextInput>,
    pub model_input: Entity<TextInput>,
    pub find_input: Entity<TextInput>,
    pub secret_input: Entity<TextInput>,
    pub vault_identifier_input: Entity<TextInput>,
    pub preview_vault_pw_input: Entity<TextInput>,
    pub clarify_input: Entity<TextInput>,
    pub last_sessions_changed_refresh: Option<std::time::Instant>,
    pub connection_env_inputs: std::collections::HashMap<String, Entity<TextInput>>,
    pub commit_input: Entity<TextInput>,
    pub preview_url_input: Entity<TextInput>,
    pub conn_label_input: Entity<TextInput>,
    pub conn_url_input: Entity<TextInput>,
    pub conn_token_input: Entity<TextInput>,
    pub ssh_label_input: Entity<TextInput>,
    pub ssh_host_input: Entity<TextInput>,
    pub ssh_user_input: Entity<TextInput>,
    pub ssh_port_input: Entity<TextInput>,
    pub ssh_key_input: Entity<TextInput>,
    pub bot_name_input: Entity<TextInput>,
    pub bot_title_input: Entity<TextInput>,
    pub bot_desc_input: Entity<TextInput>,
    pub bot_soul_input: Entity<TextInput>,
    pub group_name_input: Entity<TextInput>,
    pub group_msg_input: Entity<TextInput>,
    pub kanban_title_input: Entity<TextInput>,
    pub skills_filter_input: Entity<TextInput>,
    pub cron_name_input: Entity<TextInput>,
    pub cron_sched_input: Entity<TextInput>,
    pub cron_prompt_input: Entity<TextInput>,
    pub provider_key_input: Entity<TextInput>,
    pub subagent_steer_input: Entity<TextInput>,
    pub steering_subagent_id: Option<String>,
    pub rename_input: Entity<TextInput>,
    pub project_name_input: Entity<TextInput>,
    pub select_msg_input: Entity<TextInput>,
    pub hf_search_input: Entity<TextInput>,
    pub sideload_path_input: Entity<TextInput>,
    pub mcp_name_input: Entity<TextInput>,
    pub mcp_target_input: Entity<TextInput>,
    pub mcp_args_input: Entity<TextInput>,
    pub cfg_fallback_input: Entity<TextInput>,
    pub env_key_input: Entity<TextInput>,
    pub env_val_input: Entity<TextInput>,
    pub env_filter_input: Entity<TextInput>,
    pub ep_name_input: Entity<TextInput>,
    pub ep_url_input: Entity<TextInput>,
    pub ep_model_input: Entity<TextInput>,
    pub ep_key_input: Entity<TextInput>,
    pub split_composer_input: Entity<TextInput>,
    pub library_search_input: Entity<TextInput>,
    pub wh_name_input: Entity<TextInput>,
    pub wh_events_input: Entity<TextInput>,
    pub wh_prompt_input: Entity<TextInput>,
    pub wh_deliver_input: Entity<TextInput>,
    pub queued_edit_input: Entity<TextInput>,
    pub compact_focus_input: Entity<TextInput>,
    pub skill_hub_search_input: Entity<TextInput>,
    pub oauth_code_input: Entity<TextInput>,
    pub session_picker_input: Entity<TextInput>,
    pub learning_node_input: Entity<TextInput>,
    // Wave 3 inputs
    pub git_branch_input: Entity<TextInput>,
    pub git_pr_title_input: Entity<TextInput>,
    pub fs_new_name_input: Entity<TextInput>,
    pub fs_edit_input: Entity<TextInput>,
    pub kanban_board_input: Entity<TextInput>,
    pub kanban_search_input: Entity<TextInput>,
    pub kanban_comment_input: Entity<TextInput>,
    pub kanban_edit_title_input: Entity<TextInput>,
    pub kanban_edit_desc_input: Entity<TextInput>,
    pub cfg_aux_vision_input: Entity<TextInput>,
    pub cfg_aux_compression_input: Entity<TextInput>,
    pub cfg_moa_aggregator_input: Entity<TextInput>,
    pub cfg_route_name_input: Entity<TextInput>,
    pub cfg_route_model_input: Entity<TextInput>,
    pub terminal_focus: FocusHandle,
    pub pty: NativePtyManager,
    pub audio_recorder: Option<hermes_host::NativeAudioRecorder>,
    pub webview: Option<EmbeddedWebView>,
    pub video_webview: Option<EmbeddedWebView>,
    pub chat_selection: crate::primitives::SharedChatSelection,
    pub chat_selection_focus: FocusHandle,
    pub cmd_tx: UnboundedSender<AppCommand>,
    pub main_hwnd: isize,
    pub window_active: bool,
    pub resizing_right_sidebar: bool,
    pub resizing_split_pane: bool,
    pub spinner_frame: usize,
    spinner_running: bool,
    compress_ticker_running: bool,
    bg_process_poller_running: bool,
    last_tray_attention: (usize, usize),
    pending_preview_load: Option<String>,
    pending_preview_html: Option<String>,
    pending_preview_requests: Vec<hermes_gateway::InboundServerRequest>,
    preview_vault: crate::preview_vault::PreviewVaultRegistry,
    pub(crate) webview_creating: bool,
    pub(crate) video_webview_creating: bool,
    pub(crate) video_webview_error: Option<String>,
    last_preview_bounds: Option<(f64, f64, f64, f64)>,
    last_video_bounds: Option<(f64, f64, f64, f64)>,
    last_auto_usage_refresh: Option<std::time::Instant>,
    preview_watch_running: bool,
    preview_watched_sig: Option<(std::path::PathBuf, u64)>,
    local_jobs_polling: bool,
    pty_polling: bool,
    screen_polling: bool,
    composer_dragging: bool,
    last_viewport: Option<(i32, i32, u32, u32, bool)>,
    last_synced_key: Option<SessionKey>,
    last_synced_split_key: Option<SessionKey>,
}

impl HermesAppView {
    pub fn new(
        cx: &mut Context<Self>,
        state: AppState,
        cmd_tx: UnboundedSender<AppCommand>,
    ) -> Self {
        let init_chat_fs = crate::state::clamp_chat_font_size(state.prefs.chat_font_size);
        let composer_input = cx.new(|cx| {
            TextInput::new(cx, "Message Hermes, or type / for commands…", true, false)
                .with_font_size(init_chat_fs + 1.0)
                .with_fixed_font_size()
                .with_intercept_arrows(true)
                .with_markdown_highlight()
        });
        let search_input = cx.new(|cx| TextInput::new(cx, "Filter chats…", false, false));
        let palette_input = cx.new(|cx| {
            TextInput::new(cx, "Type a command…", false, false).with_intercept_arrows(true)
        });
        let model_input = cx.new(|cx| {
            TextInput::new(cx, "Filter models…", false, false).with_intercept_arrows(true)
        });
        let find_input = cx.new(|cx| TextInput::new(cx, "Find in transcript…", false, false));
        let secret_input = cx.new(|cx| TextInput::new(cx, "Enter value…", false, true));
        let vault_identifier_input =
            cx.new(|cx| TextInput::new(cx, "Username or email…", false, false));
        let preview_vault_pw_input =
            cx.new(|cx| TextInput::new(cx, "Master password…", false, true));
        let clarify_input = cx.new(|cx| TextInput::new(cx, "Type your answer…", false, false));
        let commit_input = cx.new(|cx| TextInput::new(cx, "Commit message…", false, false));
        let preview_url_input =
            cx.new(|cx| TextInput::new(cx, "https:// or http://127.0.0.1:…", false, false));
        let conn_label_input =
            cx.new(|cx| TextInput::new(cx, "Connection name (e.g. Homelab)", false, false));
        let conn_url_input =
            cx.new(|cx| TextInput::new(cx, "https://homelab.lan:9119 or wss://…", false, false));
        let conn_token_input =
            cx.new(|cx| TextInput::new(cx, "Session token (stored in OS keyring)", false, true));
        let ssh_label_input =
            cx.new(|cx| TextInput::new(cx, "Label (e.g. Main Windows PC)", false, false));
        let ssh_host_input =
            cx.new(|cx| TextInput::new(cx, "Host or IP (e.g. 192.168.1.50)", false, false));
        let ssh_user_input =
            cx.new(|cx| TextInput::new(cx, "SSH user (optional)", false, false));
        let ssh_port_input =
            cx.new(|cx| TextInput::new(cx, "Port (default 22)", false, false));
        let ssh_key_input = cx.new(|cx| {
            TextInput::new(cx, "Key path (optional, e.g. ~/.ssh/id_ed25519)", false, false)
        });
        let bot_name_input = cx.new(|cx| TextInput::new(cx, "Bot slug (e.g. research-bot)", false, false));
        let bot_title_input = cx.new(|cx| TextInput::new(cx, "Display title…", false, false));
        let bot_desc_input = cx.new(|cx| TextInput::new(cx, "Short description…", false, false));
        let bot_soul_input = cx.new(|cx| TextInput::new(cx, "SOUL.md instructions…", true, false));
        let group_name_input = cx.new(|cx| TextInput::new(cx, "New room name…", false, false));
        let group_msg_input = cx.new(|cx| TextInput::new(cx, "Message the room…", true, false));
        let kanban_title_input = cx.new(|cx| TextInput::new(cx, "New task title…", false, false));
        let skills_filter_input = cx.new(|cx| TextInput::new(cx, "Filter skills…", false, false));
        let cron_name_input = cx.new(|cx| TextInput::new(cx, "Routine name…", false, false));
        let cron_sched_input = cx.new(|cx| TextInput::new(cx, "Schedule (e.g. 0 9 * * *)", false, false));
        let cron_prompt_input = cx.new(|cx| TextInput::new(cx, "Prompt to run…", false, false));
        let provider_key_input = cx.new(|cx| TextInput::new(cx, "Paste API key (sk-…)", false, true));
        let subagent_steer_input = cx.new(|cx| TextInput::new(cx, "Steer sub-agent…", false, false));
        let rename_input = cx.new(|cx| TextInput::new(cx, "Session name…", false, false));
        let project_name_input = cx.new(|cx| TextInput::new(cx, "Project name…", false, false));
        let hf_search_input =
            cx.new(|cx| TextInput::new(cx, "Search Hugging Face GGUF models…", false, false));
        let sideload_path_input =
            cx.new(|cx| TextInput::new(cx, "Local .gguf path to sideload…", false, false));
        let mcp_name_input = cx.new(|cx| TextInput::new(cx, "Server name…", false, false));
        let mcp_target_input =
            cx.new(|cx| TextInput::new(cx, "Command or https:// URL…", false, false));
        let mcp_args_input =
            cx.new(|cx| TextInput::new(cx, "Optional args (space-separated)…", false, false));
        let cfg_fallback_input =
            cx.new(|cx| TextInput::new(cx, "Add fallback model (provider/model)…", false, false));
        let env_key_input = cx.new(|cx| TextInput::new(cx, "ENV_VAR_NAME", false, false));
        let env_val_input = cx.new(|cx| TextInput::new(cx, "Secret or value…", false, true));
        let env_filter_input = cx.new(|cx| TextInput::new(cx, "Filter env vars…", false, false));
        let ep_name_input =
            cx.new(|cx| TextInput::new(cx, "Endpoint name (e.g. vllm-local)", false, false));
        let ep_url_input =
            cx.new(|cx| TextInput::new(cx, "http://127.0.0.1:8000/v1", false, false));
        let ep_model_input = cx.new(|cx| TextInput::new(cx, "Model ID", false, false));
        let ep_key_input = cx.new(|cx| TextInput::new(cx, "API key (optional)", false, true));
        let split_composer_input = cx.new(|cx| {
            TextInput::new(cx, "Message split chat…", true, false)
                .with_font_size(init_chat_fs)
                .with_fixed_font_size()
                .with_markdown_highlight()
        });
        let library_search_input =
            cx.new(|cx| TextInput::new(cx, "Filter library…", false, false));
        let wh_name_input = cx.new(|cx| TextInput::new(cx, "Hook slug (e.g. gh-pr)", false, false));
        let wh_events_input =
            cx.new(|cx| TextInput::new(cx, "Events (comma-sep, optional)", false, false));
        let wh_prompt_input =
            cx.new(|cx| TextInput::new(cx, "Prompt template…", false, false));
        let wh_deliver_input = cx.new(|cx| TextInput::new(cx, "log / discord / …", false, false));
        let queued_edit_input =
            cx.new(|cx| TextInput::new(cx, "Edit queued message…", false, false));
        let compact_focus_input =
            cx.new(|cx| TextInput::new(cx, "Optional compaction focus…", false, false));
        let skill_hub_search_input =
            cx.new(|cx| TextInput::new(cx, "Search Skills Hub…", false, false));
        let oauth_code_input =
            cx.new(|cx| TextInput::new(cx, "Paste verification code…", false, false));
        let session_picker_input =
            cx.new(|cx| TextInput::new(cx, "Search all chats…", false, false));
        let learning_node_input =
            cx.new(|cx| TextInput::new(cx, "Edit learning node content…", true, false));
        let git_branch_input =
            cx.new(|cx| TextInput::new(cx, "Branch name…", false, false));
        let git_pr_title_input =
            cx.new(|cx| TextInput::new(cx, "Pull request title…", false, false));
        let fs_new_name_input =
            cx.new(|cx| TextInput::new(cx, "New file or folder name…", false, false));
        let fs_edit_input =
            cx.new(|cx| TextInput::new(cx, "Edit file content…", true, false));
        let kanban_board_input =
            cx.new(|cx| TextInput::new(cx, "New board name…", false, false));
        let kanban_search_input =
            cx.new(|cx| TextInput::new(cx, "Filter tasks…", false, false));
        let kanban_comment_input =
            cx.new(|cx| TextInput::new(cx, "Add a comment…", false, false));
        let kanban_edit_title_input =
            cx.new(|cx| TextInput::new(cx, "Task title…", false, false));
        let kanban_edit_desc_input =
            cx.new(|cx| TextInput::new(cx, "Task body (markdown)…", true, false));
        let cfg_aux_vision_input =
            cx.new(|cx| TextInput::new(cx, "Vision model (e.g. gpt-4o-mini)", false, false));
        let cfg_aux_compression_input =
            cx.new(|cx| TextInput::new(cx, "Compression model…", false, false));
        let cfg_moa_aggregator_input =
            cx.new(|cx| TextInput::new(cx, "MoA aggregator model…", false, false));
        let cfg_route_name_input =
            cx.new(|cx| TextInput::new(cx, "Route alias (e.g. fast)", false, false));
        let cfg_route_model_input =
            cx.new(|cx| TextInput::new(cx, "Target model id…", false, false));
        cx.subscribe(&session_picker_input, |this, _, action: &TextInputAction, cx| {
            match action {
                TextInputAction::Escape => {
                    this.state.overlay = ActiveOverlay::None;
                    cx.notify();
                }
                TextInputAction::Changed(q) | TextInputAction::Submit(q) => {
                    let trimmed = q.trim().to_string();
                    if trimmed.len() >= 2 {
                        this.state.session_search_loading = true;
                        let _ = this.cmd_tx.send(AppCommand::SearchSessionsRemote {
                            profile: this.state.active_profile.clone(),
                            query: trimmed,
                        });
                    } else if trimmed.is_empty() {
                        this.state.session_search_results.clear();
                    }
                    cx.notify();
                }
                _ => {}
            }
        })
        .detach();
        cx.subscribe(&library_search_input, |this, _, action: &TextInputAction, cx| {
            if let TextInputAction::Changed(q) = action {
                this.state.library_search = q.clone();
                cx.notify();
            }
        })
        .detach();
        let split_transcript_list = ListState::new(0, ListAlignment::Bottom, px(300.0));
        split_transcript_list.set_follow_mode(FollowMode::Tail);
        cx.subscribe(&split_composer_input, |this, _, action: &TextInputAction, cx| {
            if let TextInputAction::Submit(text) = action {
                this.submit_split_text(text.clone(), cx);
            }
        })
        .detach();
        let select_msg_input = cx.new(|cx| {
            let mut inp = TextInput::new(cx, "", true, false)
                .with_font_size(init_chat_fs)
                .with_fixed_font_size()
                .with_max_height(None);
            inp.read_only = true;
            inp
        });
        let terminal_focus = cx.focus_handle();

        cx.subscribe(&skills_filter_input, |this, _, action: &TextInputAction, cx| {
            if let TextInputAction::Changed(q) = action {
                this.state.skills_filter = q.clone();
                cx.notify();
            }
        })
        .detach();

        cx.subscribe(&env_filter_input, |this, _, action: &TextInputAction, cx| {
            if let TextInputAction::Changed(q) = action {
                this.state.env_filter = q.clone();
                cx.notify();
            }
        })
        .detach();

        cx.subscribe(&group_msg_input, |this, _, action: &TextInputAction, cx| {
            if let TextInputAction::Submit(text) = action
                && let Some(rid) = this.state.active_group_id.clone()
                && !text.trim().is_empty()
            {
                let trimmed = text.trim().to_string();
                this.group_msg_input.update(cx, |i, cx| i.clear(cx));
                let _ = this.cmd_tx.send(AppCommand::SendGroupMessage {
                    room_id: rid,
                    text: trimmed,
                });
                cx.notify();
            }
        })
        .detach();

        cx.subscribe(&kanban_title_input, |this, _, action: &TextInputAction, cx| {
            if let TextInputAction::Submit(text) = action
                && !text.trim().is_empty()
            {
                let title = text.trim().to_string();
                let assignee = (!this.state.kanban_assignee.is_empty())
                    .then(|| this.state.kanban_assignee.clone());
                let board = this.state.kanban_slug.clone();
                let status = this.state.kanban_create_lane.clone();
                let priority = (this.state.kanban_create_priority > 0)
                    .then_some(this.state.kanban_create_priority);
                this.kanban_title_input.update(cx, |i, cx| i.clear(cx));
                let _ = this.cmd_tx.send(AppCommand::CreateKanbanTask {
                    board,
                    title,
                    body: None,
                    assignee,
                    status,
                    priority,
                });
                cx.notify();
            }
        })
        .detach();

        cx.subscribe(&kanban_search_input, |this, _, action: &TextInputAction, cx| {
            if let TextInputAction::Changed(q) = action {
                this.state.kanban_filter_query = q.clone();
                cx.notify();
            }
        })
        .detach();

        cx.subscribe(&kanban_board_input, |this, _, action: &TextInputAction, cx| {
            if let TextInputAction::Submit(name) = action
                && !name.trim().is_empty()
            {
                let trimmed = name.trim().to_string();
                this.kanban_board_input.update(cx, |i, cx| i.clear(cx));
                let _ = this
                    .cmd_tx
                    .send(AppCommand::CreateKanbanBoard { name: trimmed });
                cx.notify();
            }
        })
        .detach();

        cx.subscribe(&kanban_comment_input, |this, _, action: &TextInputAction, cx| {
            if let TextInputAction::Submit(body) = action
                && !body.trim().is_empty()
                && let Some(task_id) = this.state.kanban_selected_task_id.clone()
            {
                let board = this.state.kanban_slug.clone();
                let trimmed = body.trim().to_string();
                this.kanban_comment_input.update(cx, |i, cx| i.clear(cx));
                let _ = this.cmd_tx.send(AppCommand::AddKanbanComment {
                    board,
                    task_id,
                    body: trimmed,
                });
                cx.notify();
            }
        })
        .detach();

        let transcript_list = ListState::new(0, ListAlignment::Bottom, px(300.0));
        transcript_list.set_follow_mode(FollowMode::Tail);

        cx.subscribe(&composer_input, |this, _, action: &TextInputAction, cx| {
            match action {
                TextInputAction::Submit(text) => this.submit_text(text.clone(), cx),
                TextInputAction::Escape => {
                    if this.state.overlay != ActiveOverlay::None {
                        this.state.overlay = ActiveOverlay::None;
                        this.state.model_picker_for_bot = false;
                        this.state.find_matches.clear();
                        cx.notify();
                    } else if this.state.reasoning_menu_open {
                        this.state.reasoning_menu_open = false;
                        cx.notify();
                    } else if this.state.voice_engine_menu_open {
                        this.state.voice_engine_menu_open = false;
                        cx.notify();
                    } else if this.state.kanban_selected_task_id.is_some() {
                        this.state.kanban_selected_task_id = None;
                        this.state.kanban_confirm_delete_task = None;
                        cx.notify();
                    } else if this.state.create_project_modal.is_some() {
                        this.cancel_create_project(cx);
                    } else if this.state.move_to_project_session.is_some() {
                        this.state.move_to_project_session = None;
                        cx.notify();
                    } else if this.state.project_context_menu.is_some() {
                        this.state.project_context_menu = None;
                        cx.notify();
                    } else if this.state.confirm_delete_project.is_some() {
                        this.state.confirm_delete_project = None;
                        cx.notify();
                    } else if this.state.renaming_project.is_some() {
                        this.cancel_rename_project(cx);
                    } else if this.state.tab_context_menu.is_some() {
                        this.state.tab_context_menu = None;
                        cx.notify();
                    } else if this.state.context_menu_session.is_some() {
                        this.state.context_menu_session = None;
                        cx.notify();
                    } else if this.state.confirm_delete_session.is_some() {
                        this.state.confirm_delete_session = None;
                        cx.notify();
                    } else if this.state.renaming_session.is_some() {
                        this.cancel_rename_session(cx);
                    } else if this.state.sidebar_search_open {
                        this.state.sidebar_search_open = false;
                        this.state.sidebar_filter.clear();
                        this.search_input.update(cx, |i, cx| i.clear(cx));
                        cx.notify();
                    } else if this.state.selecting_message_id.is_some() {
                        this.state.selecting_message_id = None;
                        cx.notify();
                    } else if this.state.active_page == ActivePage::Chat
                        && this.state.active_transcript().is_some_and(|t| t.running)
                    {
                        this.interrupt_active(cx);
                    }
                }
                TextInputAction::Changed(text) => {
                    if let Some(sid) = this.state.active_session_id().map(ToString::to_string) {
                        if text.is_empty() {
                            this.state.drafts.remove(&sid);
                        } else {
                            this.state.drafts.insert(sid, text.clone());
                        }
                    }
                    this.state.slash_selected = 0;
                    this.state.at_ref_selected = 0;
                    this.slash_scroll.scroll_to_item(0);
                    this.at_ref_scroll.scroll_to_item(0);
                    this.state.history_cursor = None;
                    cx.notify();
                }
                TextInputAction::Up => {
                    let (cur, cur_pos) = {
                        let inp = this.composer_input.read(cx);
                        (inp.text.clone(), inp.cursor)
                    };
                    if crate::chat_views::active_slash_token(&cur, cur_pos).is_some() {
                        this.state.slash_selected = this.state.slash_selected.saturating_sub(1);
                        this.slash_scroll.scroll_to_item(this.state.slash_selected);
                        cx.notify();
                    } else if crate::chat_views::active_at_token(&cur).is_some() {
                        this.state.at_ref_selected = this.state.at_ref_selected.saturating_sub(1);
                        this.at_ref_scroll
                            .scroll_to_item(this.state.at_ref_selected);
                        cx.notify();
                    } else if this.state.history_cursor.is_some()
                        || (cur.is_empty() && !this.state.prompt_history.is_empty())
                    {
                        if this.state.history_cursor.is_none() {
                            this.state.history_draft_backup = Some(cur);
                        }
                        let idx = match this.state.history_cursor {
                            Some(i) => i.saturating_sub(1),
                            None => this.state.prompt_history.len() - 1,
                        };
                        this.state.history_cursor = Some(idx);
                        let recalled = this.state.prompt_history[idx].clone();
                        this.composer_input
                            .update(cx, |inp, cx| inp.set_text(recalled, cx));
                    } else {
                        this.composer_input.update(cx, |inp, cx| {
                            inp.move_vertical(-1, false);
                            cx.notify();
                        });
                    }
                }
                TextInputAction::Down => {
                    let (cur, cur_pos) = {
                        let inp = this.composer_input.read(cx);
                        (inp.text.clone(), inp.cursor)
                    };
                    if let Some((_, _, q)) = crate::chat_views::active_slash_token(&cur, cur_pos) {
                        let count = fuzzy_rank(q, &this.state.slash_suggestions, |s| &s.name).len();
                        if count > 0 {
                            this.state.slash_selected =
                                this.state.slash_selected.saturating_add(1).min(count - 1);
                            this.slash_scroll.scroll_to_item(this.state.slash_selected);
                        }
                        cx.notify();
                    } else if let Some((_, q)) = crate::chat_views::active_at_token(&cur) {
                        let count = crate::bot_mentions::build_at_completion_candidates(
                            q,
                            &this.state.profiles,
                            &this.state.active_profile,
                            &this.state.fs_entries,
                            &this.state.workspace_root,
                        )
                        .len();
                        if count > 0 {
                            this.state.at_ref_selected =
                                this.state.at_ref_selected.saturating_add(1).min(count - 1);
                            this.at_ref_scroll
                                .scroll_to_item(this.state.at_ref_selected);
                        }
                        cx.notify();
                    } else if let Some(idx) = this.state.history_cursor {
                        if idx + 1 < this.state.prompt_history.len() {
                            let next = idx + 1;
                            this.state.history_cursor = Some(next);
                            let recalled = this.state.prompt_history[next].clone();
                            this.composer_input
                                .update(cx, |inp, cx| inp.set_text(recalled, cx));
                        } else {
                            this.state.history_cursor = None;
                            let draft = this
                                .state
                                .history_draft_backup
                                .take()
                                .unwrap_or_default();
                            this.composer_input
                                .update(cx, |inp, cx| inp.set_text(draft, cx));
                        }
                    } else {
                        this.composer_input.update(cx, |inp, cx| {
                            inp.move_vertical(1, false);
                            cx.notify();
                        });
                    }
                }
                TextInputAction::Tab => {
                    let (cur, cur_pos) = {
                        let inp = this.composer_input.read(cx);
                        (inp.text.clone(), inp.cursor)
                    };
                    if let Some((tok_start, tok_end, q)) =
                        crate::chat_views::active_slash_token(&cur, cur_pos)
                    {
                        let ranked = fuzzy_rank(q, &this.state.slash_suggestions, |s| &s.name);
                        if !ranked.is_empty() {
                            let idx = this.state.slash_selected.min(ranked.len() - 1);
                            let insert_text =
                                format!("{} ", this.state.slash_suggestions[ranked[idx].0].name);
                            let picked = format!(
                                "{}{}{}",
                                &cur[..tok_start],
                                insert_text,
                                &cur[tok_end..]
                            );
                            let new_cursor = tok_start + insert_text.len();
                            this.composer_input.update(cx, |inp, cx| {
                                inp.set_text(picked, cx);
                                inp.cursor = new_cursor.min(inp.text.len());
                                inp.selection_anchor = None;
                                cx.notify();
                            });
                        }
                    } else if let Some((at_pos, q)) = crate::chat_views::active_at_token(&cur) {
                        let cands = crate::bot_mentions::build_at_completion_candidates(
                            q,
                            &this.state.profiles,
                            &this.state.active_profile,
                            &this.state.fs_entries,
                            &this.state.workspace_root,
                        );
                        if !cands.is_empty() {
                            let idx = this.state.at_ref_selected.min(cands.len() - 1);
                            let replaced = format!("{}{} ", &cur[..at_pos], cands[idx].insert_token);
                            this.composer_input
                                .update(cx, |inp, cx| inp.set_text(replaced, cx));
                        }
                    } else if cur.trim().is_empty()
                        && let Some(sug) = this
                            .state
                            .active_transcript_mut()
                            .and_then(|t| t.prompt_suggestion.take())
                    {
                        this.composer_input
                            .update(cx, |inp, cx| inp.set_text(sug, cx));
                        cx.notify();
                    }
                }
                TextInputAction::PasteImage { bytes, ext } => {
                    let count = this.state.attached_files.len() + 1;
                    this.state
                        .attached_files
                        .push(crate::bridge::PendingAttachment::pasted_image(
                            format!("pasted-{count}.{ext}"),
                            ext.clone(),
                            bytes.clone(),
                        ));
                    cx.notify();
                }
                TextInputAction::PasteFiles(paths) => {
                    for p in paths {
                        this.state
                            .attached_files
                            .push(crate::bridge::PendingAttachment::FilePath(p.clone()));
                    }
                    cx.notify();
                }
            }
        })
        .detach();

        cx.subscribe(&rename_input, |this, _, action: &TextInputAction, cx| {
            match action {
                TextInputAction::Submit(_) => this.commit_rename_session(cx),
                TextInputAction::Escape => this.cancel_rename_session(cx),
                _ => {}
            }
        })
        .detach();
        cx.subscribe(
            &project_name_input,
            |this, _, action: &TextInputAction, cx| match action {
                TextInputAction::Submit(_) => {
                    if this.state.create_project_modal.is_some() {
                        this.commit_create_project(cx);
                    } else if this.state.renaming_project.is_some() {
                        this.commit_rename_project(cx);
                    }
                }
                TextInputAction::Escape => {
                    if this.state.create_project_modal.is_some() {
                        this.cancel_create_project(cx);
                    } else if this.state.renaming_project.is_some() {
                        this.cancel_rename_project(cx);
                    }
                }
                _ => {}
            },
        )
        .detach();
        cx.subscribe(&search_input, |this, _, action: &TextInputAction, cx| {
            if let TextInputAction::Changed(q) = action {
                this.state.sidebar_filter = q.clone();
                cx.notify();
            }
        })
        .detach();

        cx.subscribe(&palette_input, |this, _, action: &TextInputAction, cx| {
            match action {
                TextInputAction::Escape => {
                    this.state.overlay = ActiveOverlay::None;
                    cx.notify();
                }
                TextInputAction::Changed(_) => {
                    this.state.overlay_selected = 0;
                    this.palette_scroll.scroll_to_item(0);
                    cx.notify();
                }
                TextInputAction::Up => {
                    this.state.overlay_selected = this.state.overlay_selected.saturating_sub(1);
                    this.palette_scroll
                        .scroll_to_item(this.state.overlay_selected);
                    cx.notify();
                }
                TextInputAction::Down => {
                    let q = this.palette_input.read(cx).text.clone();
                    let all = palette_items();
                    let count = fuzzy_rank(&q, &all, |(l, _)| l).len();
                    if count > 0 {
                        this.state.overlay_selected =
                            this.state.overlay_selected.saturating_add(1).min(count - 1);
                        this.palette_scroll
                            .scroll_to_item(this.state.overlay_selected);
                    }
                    cx.notify();
                }
                TextInputAction::Submit(q) => {
                    let all = palette_items();
                    let ranked = fuzzy_rank(q, &all, |(l, _)| l);
                    if let Some((idx, _)) = ranked
                        .get(this.state.overlay_selected)
                        .or_else(|| ranked.first())
                    {
                        let cmd = all[*idx].1.clone();
                        this.apply_palette_cmd_no_win(cmd, cx);
                    }
                }
                _ => {}
            }
        })
        .detach();

        cx.subscribe(&model_input, |this, _, action: &TextInputAction, cx| {
            match action {
                TextInputAction::Escape => {
                    this.state.overlay = ActiveOverlay::None;
                    cx.notify();
                }
                TextInputAction::Changed(_) => {
                    this.state.overlay_selected = 0;
                    this.model_scroll.scroll_to_item(0);
                    cx.notify();
                }
                TextInputAction::Up => {
                    let q = this.model_input.read(cx).text.clone();
                    let flat = this.state.flattened_models();
                    let ranked_ix: Vec<usize> = fuzzy_rank(&q, &flat, |(_, _, _, s)| s)
                        .into_iter()
                        .map(|(i, _)| i)
                        .collect();
                    this.state.overlay_selected = this.state.overlay_selected.saturating_sub(1);
                    let scroll_ix = crate::overlays::model_picker_scroll_index(
                        &flat,
                        &ranked_ix,
                        &q,
                        this.state.overlay_selected,
                    );
                    this.model_scroll.scroll_to_item(scroll_ix);
                    cx.notify();
                }
                TextInputAction::Down => {
                    let q = this.model_input.read(cx).text.clone();
                    let flat = this.state.flattened_models();
                    let ranked_ix: Vec<usize> = fuzzy_rank(&q, &flat, |(_, _, _, s)| s)
                        .into_iter()
                        .map(|(i, _)| i)
                        .collect();
                    let count = ranked_ix.len();
                    if count > 0 {
                        this.state.overlay_selected =
                            this.state.overlay_selected.saturating_add(1).min(count - 1);
                        let scroll_ix = crate::overlays::model_picker_scroll_index(
                            &flat,
                            &ranked_ix,
                            &q,
                            this.state.overlay_selected,
                        );
                        this.model_scroll.scroll_to_item(scroll_ix);
                    }
                    cx.notify();
                }
                TextInputAction::Submit(q) => {
                    let flat = this.state.flattened_models();
                    let ranked = fuzzy_rank(q, &flat, |(_, _, _, s)| s);
                    if let Some((idx, _)) = ranked
                        .get(this.state.overlay_selected)
                        .or_else(|| ranked.first())
                    {
                        let (prov, _, model, _) = flat[*idx].clone();
                        this.apply_model_selection(&prov, &model, cx);
                    }
                }
                _ => {}
            }
        })
        .detach();

        cx.subscribe(&find_input, |this, _, action: &TextInputAction, cx| {
            match action {
                TextInputAction::Escape => {
                    this.state.overlay = ActiveOverlay::None;
                    this.state.find_matches.clear();
                    cx.notify();
                }
                TextInputAction::Changed(q) => {
                    this.state.find_query = q.clone();
                    this.state.recompute_find_matches();
                    if let Some(&first) = this.state.find_matches.first() {
                        this.transcript_scroll_anim.borrow_mut().cancel();
                        this.transcript_list.scroll_to_reveal_item(first);
                    }
                    cx.notify();
                }
                TextInputAction::Submit(_) => {
                    this.step_find_match(1, cx);
                }
                _ => {}
            }
        })
        .detach();

        cx.subscribe(&preview_url_input, |this, _, action: &TextInputAction, cx| {
            if let TextInputAction::Submit(url) = action {
                this.state.preview_url = url.trim().to_string();
                if let Some(wv) = &this.webview {
                    match wv.load_url(&this.state.preview_url) {
                        Ok(()) => this.state.preview_error = None,
                        Err(e) => this.state.preview_error = Some(e),
                    }
                }
                cx.notify();
            }
        })
        .detach();

        cx.subscribe(
            &preview_vault_pw_input,
            |this, _, action: &TextInputAction, cx| match action {
                TextInputAction::Submit(_) => this.submit_preview_vault_unlock(cx),
                TextInputAction::Escape => {
                    this.preview_vault_pw_input.update(cx, |i, cx| i.clear(cx));
                    if this.state.preview_vault_ui.unlock_target.is_some() {
                        this.state.preview_vault_ui.unlock_target = None;
                        this.state.preview_vault_ui.unlock_error = None;
                        this.state.preview_vault_ui.unlock_busy = false;
                    } else {
                        this.state.overlay = ActiveOverlay::None;
                    }
                    cx.notify();
                }
                _ => {}
            },
        )
        .detach();

        Self {
            state,
            transcript_list,
            split_transcript_list,
            transcript_scroll_anim: Rc::new(RefCell::new(SmoothScrollState::new())),
            split_transcript_scroll_anim: Rc::new(RefCell::new(SmoothScrollState::new())),
            stream_reveals: HashMap::new(),
            transcript_transition_seq: 0,
            last_auto_resume_probe: HashMap::new(),
            palette_scroll: ScrollHandle::new(),
            model_scroll: ScrollHandle::new(),
            slash_scroll: ScrollHandle::new(),
            at_ref_scroll: ScrollHandle::new(),
            sidebar_scroll: ScrollHandle::new(),
            files_scroll: ScrollHandle::new(),
            review_scroll: ScrollHandle::new(),
            page_scroll: ScrollHandle::new(),
            composer_input,
            search_input,
            palette_input,
            model_input,
            find_input,
            secret_input,
            vault_identifier_input,
            preview_vault_pw_input,
            clarify_input,
            last_sessions_changed_refresh: None,
            connection_env_inputs: std::collections::HashMap::new(),
            commit_input,
            preview_url_input,
            conn_label_input,
            conn_url_input,
            conn_token_input,
            ssh_label_input,
            ssh_host_input,
            ssh_user_input,
            ssh_port_input,
            ssh_key_input,
            bot_name_input,
            bot_title_input,
            bot_desc_input,
            bot_soul_input,
            group_name_input,
            group_msg_input,
            kanban_title_input,
            skills_filter_input,
            cron_name_input,
            cron_sched_input,
            cron_prompt_input,
            provider_key_input,
            subagent_steer_input,
            steering_subagent_id: None,
            rename_input,
            project_name_input,
            select_msg_input,
            hf_search_input,
            sideload_path_input,
            mcp_name_input,
            mcp_target_input,
            mcp_args_input,
            cfg_fallback_input,
            env_key_input,
            env_val_input,
            env_filter_input,
            ep_name_input,
            ep_url_input,
            ep_model_input,
            ep_key_input,
            split_composer_input,
            library_search_input,
            wh_name_input,
            wh_events_input,
            wh_prompt_input,
            wh_deliver_input,
            queued_edit_input,
            compact_focus_input,
            skill_hub_search_input,
            oauth_code_input,
            session_picker_input,
            learning_node_input,
            git_branch_input,
            git_pr_title_input,
            fs_new_name_input,
            fs_edit_input,
            kanban_board_input,
            kanban_search_input,
            kanban_comment_input,
            kanban_edit_title_input,
            kanban_edit_desc_input,
            cfg_aux_vision_input,
            cfg_aux_compression_input,
            cfg_moa_aggregator_input,
            cfg_route_name_input,
            cfg_route_model_input,
            terminal_focus,
            pty: NativePtyManager::new(),
            audio_recorder: None,
            webview: None,
            video_webview: None,
            chat_selection: crate::primitives::ChatSelection::new(),
            chat_selection_focus: cx.focus_handle(),
            cmd_tx,
            main_hwnd: 0,
            window_active: true,
            resizing_right_sidebar: false,
            resizing_split_pane: false,
            spinner_frame: 0,
            spinner_running: false,
            compress_ticker_running: false,
            bg_process_poller_running: false,
            last_tray_attention: (0, 0),
            pending_preview_load: None,
            pending_preview_html: None,
            pending_preview_requests: Vec::new(),
            preview_vault: crate::preview_vault::PreviewVaultRegistry::default(),
            webview_creating: false,
            video_webview_creating: false,
            video_webview_error: None,
            last_preview_bounds: None,
            last_video_bounds: None,
            last_auto_usage_refresh: None,
            preview_watch_running: false,
            preview_watched_sig: None,
            local_jobs_polling: false,
            pty_polling: false,
            screen_polling: false,
            composer_dragging: false,
            last_viewport: None,
            last_synced_key: None,
            last_synced_split_key: None,
        }
    }

    pub fn set_main_hwnd(&mut self, hwnd: isize) {
        self.main_hwnd = hwnd;
    }

    pub fn attach_window_observers(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.observe_window_bounds(window, |this, win, cx| {
            let is_max = win.is_maximized();
            let mut dirty = false;
            if !is_max {
                let b = win.bounds();
                let w = f32::from(b.size.width);
                let h = f32::from(b.size.height);
                if w >= 640.0 && h >= 480.0 {
                    let (cw, ch) = crate::state::clamp_window_size(w, h);
                    let w_diff = this
                        .state
                        .prefs
                        .window_width
                        .is_none_or(|prev| (prev - cw).abs() >= 8.0);
                    let h_diff = this
                        .state
                        .prefs
                        .window_height
                        .is_none_or(|prev| (prev - ch).abs() >= 8.0);
                    if w_diff || h_diff || this.state.prefs.window_maximized {
                        this.state.prefs.window_width = Some(cw);
                        this.state.prefs.window_height = Some(ch);
                        this.state.prefs.window_maximized = false;
                        dirty = true;
                    }
                }
            } else if !this.state.prefs.window_maximized {
                this.state.prefs.window_maximized = true;
                dirty = true;
            }
            if dirty {
                this.state.prefs.save();
            }
            this.sync_preview_webview(win, cx);
        })
        .detach();
        cx.observe_window_activation(window, |this, win, cx| {
            this.window_active = win.is_window_active();
            this.sync_preview_webview(win, cx);
        })
        .detach();
    }

    pub fn sync_tray_attention(&mut self) {
        let pending_approvals: usize = self
            .state
            .transcripts
            .values()
            .map(|t| {
                t.pending_requests
                    .iter()
                    .filter(|r| matches!(r.kind, hermes_protocol::ServerRequestKind::Approval(_)))
                    .count()
            })
            .sum();
        let unread_count: usize = self
            .state
            .sessions_by_profile
            .values()
            .flat_map(|rows| rows.iter())
            .filter(|r| r.unread == Some(true))
            .count();
        let cur = (pending_approvals, unread_count);
        if cur != self.last_tray_attention {
            let flash = pending_approvals > self.last_tray_attention.0;
            self.last_tray_attention = cur;
            let _ = self.cmd_tx.send(AppCommand::SetTrayAttention {
                pending_approvals,
                unread_count,
                flash,
            });
        }
    }

    pub fn resolve_session_display_name(&self, session_id: Option<&str>) -> String {
        let Some(sid) = session_id.filter(|s| !s.trim().is_empty()) else {
            return self.state.active_profile.clone();
        };
        if let Some(tab) = self.state.tabs.iter().find(|t| t.key.session_id == sid) {
            let t = tab.title.trim();
            if !t.is_empty() && t != "New chat" {
                return t.to_string();
            }
        }
        if let Some((_, tr)) = self
            .state
            .transcripts
            .iter()
            .find(|(k, _)| k.session_id == sid)
            && let Some(title) = tr.title.as_deref().map(str::trim).filter(|s| !s.is_empty())
        {
            return title.to_string();
        }
        if let Some(row) = self
            .state
            .sessions_by_profile
            .values()
            .flatten()
            .find(|r| r.id == sid)
            && let Some(title) = row.title.as_deref().map(str::trim).filter(|s| !s.is_empty())
        {
            return title.to_string();
        }
        "Chat".to_string()
    }

    fn check_quota_threshold_alerts(&mut self, cards: &[crate::state::ProviderUsageCard]) {
        for card in cards {
            for win in &card.windows {
                if win.model_scoped {
                    continue;
                }
                let Some(pct) = win.used_percent else {
                    continue;
                };
                for threshold in [85u32, 95u32] {
                    let key = format!("{}:{}:{}", card.provider_id, win.label, threshold);
                    if pct >= threshold as f32 {
                        if self.state.notified_quota_thresholds.insert(key) {
                            let _ = self.cmd_tx.send(AppCommand::NotifyDesktop {
                                title: format!("{} quota at {pct:.0}%", card.display_name),
                                body: format!("{} window reached {threshold}% usage.", win.label),
                                profile: None,
                                session_id: None,
                            });
                        }
                    } else if pct < (threshold as f32 - 5.0) {
                        self.state.notified_quota_thresholds.remove(&key);
                    }
                }
            }
        }
    }

    pub fn ensure_preview_watcher(&mut self, cx: &mut Context<Self>) {
        let Some(local_path) = self.state.preview_local_path.clone() else {
            self.preview_watched_sig = None;
            return;
        };
        let is_showing = self.state.right_open
            && self.state.right_tab == RightPaneTab::Preview
            && self.state.active_page == ActivePage::Chat;
        if !is_showing {
            return;
        }
        if self.preview_watched_sig.as_ref().map(|(p, _)| p) != Some(&local_path) {
            self.preview_watched_sig = None;
        }
        if self.preview_watch_running {
            return;
        }
        self.preview_watch_running = true;
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(900))
                    .await;
                let watch_target = this
                    .update(cx, |view, _cx| {
                        let active = view.state.right_open
                            && view.state.right_tab == RightPaneTab::Preview
                            && view.state.active_page == ActivePage::Chat;
                        if active {
                            view.state.preview_local_path.clone()
                        } else {
                            view.preview_watch_running = false;
                            None
                        }
                    })
                    .unwrap_or(None);
                let Some(path) = watch_target else {
                    break;
                };
                let bg_path = path.clone();
                let sig = cx
                    .background_executor()
                    .spawn(async move { preview_file_watch_sig(&bg_path) })
                    .await;
                let keep = this
                    .update(cx, |view, _cx| {
                        if view.state.preview_local_path.as_ref() != Some(&path) {
                            return true;
                        }
                        match view.preview_watched_sig.clone() {
                            Some((ref prev_p, prev_sig)) if prev_p == &path => {
                                if sig != prev_sig && sig != 0 {
                                    view.preview_watched_sig = Some((path.clone(), sig));
                                    if let Some(wv) = &view.webview {
                                        wv.reload();
                                    }
                                }
                            }
                            _ => {
                                view.preview_watched_sig = Some((path.clone(), sig));
                            }
                        }
                        true
                    })
                    .unwrap_or(false);
                if !keep {
                    break;
                }
            }
        })
        .detach();
    }

    pub fn pop_out_active_session(&mut self, cx: &mut Context<Self>) {
        if let Some(key) = self.state.active_key().cloned() {
            let _ = self.cmd_tx.send(AppCommand::PopOutSession {
                profile: key.profile,
                session_id: key.session_id,
            });
            cx.notify();
        }
    }

    pub fn interrupt_subagent(&mut self, subagent_id: String, cx: &mut Context<Self>) {
        if let Some(key) = self.state.active_key().cloned() {
            let _ = self.cmd_tx.send(AppCommand::InterruptSubagent {
                profile: key.profile,
                session_id: key.session_id,
                subagent_id,
            });
            cx.notify();
        }
    }

    pub fn steer_subagent(&mut self, subagent_id: String, text: String, cx: &mut Context<Self>) {
        let trimmed = text.trim().to_string();
        if trimmed.is_empty() {
            return;
        }
        if let Some(key) = self.state.active_key().cloned() {
            self.subagent_steer_input.update(cx, |i, cx| i.clear(cx));
            self.steering_subagent_id = None;
            let _ = self.cmd_tx.send(AppCommand::SteerSubagent {
                profile: key.profile,
                session_id: key.session_id,
                subagent_id,
                text: trimmed,
            });
            cx.notify();
        }
    }

    pub fn open_subagent_session(&mut self, child_session_id: String, cx: &mut Context<Self>) {
        let prof = self.state.active_profile.clone();
        self.resume_session(&prof, &child_session_id, cx);
    }

    pub fn begin_rename_session_from_tab(
        &mut self,
        profile: String,
        session_id: String,
        current_title: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.state.tab_context_menu = None;
        self.state.renaming_from_tab = true;
        self.begin_rename_session(profile, session_id, current_title, window, cx);
    }

    pub fn begin_rename_session(
        &mut self,
        profile: String,
        session_id: String,
        current_title: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.state.context_menu_session = None;
        self.state.renaming_session = Some((profile, session_id));
        self.rename_input
            .update(cx, |i, cx| i.set_text(current_title, cx));
        let fh = self.rename_input.read(cx).focus_handle.clone();
        window.focus(&fh, cx);
        cx.notify();
    }

    pub fn commit_rename_session(&mut self, cx: &mut Context<Self>) {
        self.state.renaming_from_tab = false;
        let Some((profile, session_id)) = self.state.renaming_session.take() else {
            return;
        };
        let title = self.rename_input.read(cx).text.trim().to_string();
        if title.is_empty() {
            cx.notify();
            return;
        }
        let key = SessionKey::new(self.state.connection_id.clone(), &profile, &session_id);
        let revision = self
            .state
            .transcripts
            .get(&key)
            .map(|t| t.revision)
            .unwrap_or(0);
        self.state.apply_session_title(&session_id, &title);
        let _ = self.cmd_tx.send(AppCommand::MutateRename {
            profile,
            session_id,
            title,
            revision,
        });
        cx.notify();
    }

    pub fn cancel_rename_session(&mut self, cx: &mut Context<Self>) {
        self.state.renaming_from_tab = false;
        self.state.renaming_session = None;
        cx.notify();
    }

    pub fn apply_update(&mut self, update: GatewayUiUpdate, cx: &mut Context<Self>) {
        match update {
            GatewayUiUpdate::State(s) => {
                let was_connected = self.state.connection == ConnectionBanner::Connected;
                self.state.connection = ConnectionBanner::from(s);
                if self.state.connection != ConnectionBanner::Connected {
                    self.preview_vault.clear();
                }
                if !was_connected && self.state.connection == ConnectionBanner::Connected {
                    if self.state.provider_usage_cards.is_empty()
                        && !self.state.provider_usage_loading
                    {
                        self.state.provider_usage_loading = true;
                        self.last_auto_usage_refresh = Some(std::time::Instant::now());
                        let _ = self.cmd_tx.send(AppCommand::FetchProviderUsage {
                            profile: self.state.active_profile.clone(),
                            days: self.state.provider_usage_days,
                        });
                    }
                    if self.state.voice_live_status.is_none() {
                        let _ = self.cmd_tx.send(AppCommand::FetchVoiceStatus {
                            profile: self.state.active_profile.clone(),
                        });
                    }
                    if let Some(key) = self.state.active_key().cloned() {
                        let (last_seq, replay_epoch) = self
                            .state
                            .transcripts
                            .get(&key)
                            .map(|t| (t.last_seq, t.replay_epoch.clone()))
                            .unwrap_or((0, None));
                        if replay_epoch.is_some() && last_seq > 0 {
                            let _ = self.cmd_tx.send(AppCommand::ReplayEventsSince {
                                profile: key.profile,
                                session_id: key.session_id,
                                last_sequence: last_seq,
                                replay_epoch,
                            });
                        } else {
                            let _ = self.cmd_tx.send(AppCommand::ResumeSession {
                                profile: key.profile,
                                session_id: key.session_id,
                            });
                        }
                    }
                }
            }
            GatewayUiUpdate::AttachTimingMs(ms) => {
                self.state.gateway_attach_ms = Some(ms);
            }
            GatewayUiUpdate::Degraded(msg) => {
                self.state.connection = ConnectionBanner::Degraded(msg);
            }
            GatewayUiUpdate::Profiles(profs) => {
                if !profs.is_empty() {
                    self.state.profiles = profs;
                    self.state.refresh_local_profile_avatars();
                }
            }
            GatewayUiUpdate::ProfileAvatarBytes { name, mime, bytes } => {
                self.state.set_profile_avatar_bytes(&name, &mime, bytes);
            }
            GatewayUiUpdate::RemoteImageLoaded { url, mime, bytes } => {
                self.state.set_remote_image_bytes(&url, &mime, bytes);
            }
            GatewayUiUpdate::Sessions {
                profile,
                mut sessions,
                has_more,
            } => {
                self.state
                    .session_has_more_remote
                    .insert(profile.clone(), has_more);
                // Keep any currently open tab (e.g. a fresh 0-message chat) visible under its bot.
                for tab in &self.state.tabs {
                    if tab.key.profile == profile
                        && !sessions
                            .iter()
                            .any(|r| r.id == tab.key.session_id || r.effective_id() == tab.key.session_id)
                    {
                        let now_secs = chrono::Utc::now().timestamp_millis() as f64 / 1000.0;
                        sessions.push(hermes_protocol::SessionListRow {
                            id: tab.key.session_id.clone(),
                            title: Some(tab.title.clone()),
                            started_at: Some(serde_json::json!(now_secs)),
                            last_active_at: Some(serde_json::json!(now_secs)),
                            ..Default::default()
                        });
                    }
                }
                hermes_protocol::sort_session_rows(&mut sessions);
                self.state.sessions_by_profile.insert(profile, sessions);
            }
            GatewayUiUpdate::SessionCreated {
                profile,
                result,
                initial_prompt,
            } => {
                let had_initial = initial_prompt.is_some();
                if !had_initial {
                    self.save_active_draft(cx);
                }
                self.state.apply_session_created(&profile, result);
                if let Some(text) = initial_prompt
                    && let Some(tr) = self.state.active_transcript_mut()
                {
                    tr.messages.push(ChatMessage::user(text));
                    tr.running = true;
                    tr.failed = false;
                    tr.ensure_streaming_assistant();
                }
                if !had_initial {
                    self.load_active_draft(cx);
                }
                self.state.restore_right_open_for_active();
                self.sync_transcript_list_len();
            }
            GatewayUiUpdate::SessionSyncMeta {
                profile,
                session_id,
                revision,
                execution_generation,
            } => {
                let key = SessionKey::new(
                    self.state.connection_id.clone(),
                    profile,
                    session_id,
                );
                let tr = self.state.transcripts.entry(key).or_default();
                if let Some(r) = revision {
                    tr.revision = r;
                }
                if let Some(g) = execution_generation {
                    tr.execution_generation = g;
                }
            }
            GatewayUiUpdate::CompressSettled {
                profile,
                session_id,
                deferred,
                output,
                error,
                revision,
                execution_generation,
            } => {
                let key = SessionKey::new(
                    self.state.connection_id.clone(),
                    profile.clone(),
                    session_id.clone(),
                );
                let is_active = self.state.active_key() == Some(&key);
                let tr = self.state.transcripts.entry(key).or_default();
                if let Some(r) = revision {
                    tr.revision = r;
                }
                if let Some(g) = execution_generation {
                    tr.execution_generation = g;
                }
                if deferred {
                    if let Some(c) = tr.compressing.as_mut() {
                        c.deferred = true;
                        c.phase = crate::state::CompressingPhase::Summarizing;
                        c.detail = Some("Waiting for background compression to finish…".to_string());
                    } else {
                        let mut c = crate::state::CompressingState::new(None);
                        c.deferred = true;
                        c.phase = crate::state::CompressingPhase::Summarizing;
                        c.detail = Some("Waiting for background compression to finish…".to_string());
                        tr.compressing = Some(c);
                    }
                    self.ensure_compress_ticker(cx);
                } else {
                    tr.compressing = None;
                    tr.status_text = None;
                    if let Some(out) = output {
                        tr.messages.push(ChatMessage::system_note(out));
                        let _ = self.cmd_tx.send(AppCommand::FetchContextBreakdown {
                            profile,
                            session_id,
                        });
                    }
                    if let Some(err) = error {
                        tr.messages.push(ChatMessage::system_note(format!("Error: {err}")));
                    }
                    if is_active {
                        self.sync_transcript_list_len();
                    }
                }
            }
            GatewayUiUpdate::PromptQueued {
                profile,
                session_id,
                admission_id,
                text,
                can_steer,
                can_replace,
            } => {
                let key = SessionKey::new(self.state.connection_id.clone(), &profile, &session_id);
                let tr = self.state.transcripts.entry(key).or_default();
                if !tr.queued_prompts.iter().any(|q| q.admission_id == admission_id) {
                    tr.queued_prompts.push(crate::state::QueuedPrompt {
                        admission_id,
                        text,
                        can_steer,
                        can_replace,
                        display_kind: None,
                        display_text: None,
                    });
                }
            }
            GatewayUiUpdate::SessionControlLoaded {
                profile,
                session_id,
                control,
            } => {
                let key = SessionKey::new(self.state.connection_id.clone(), &profile, &session_id);
                let tr = self.state.transcripts.entry(key).or_default();
                tr.control = crate::state::SessionControlState::from_value(&control);
            }
            GatewayUiUpdate::ContextBreakdownLoaded {
                profile,
                session_id,
                breakdown,
            } => {
                let key = SessionKey::new(self.state.connection_id.clone(), &profile, &session_id);
                let tr = self.state.transcripts.entry(key).or_default();
                let cb = crate::state::ContextBreakdownState::from_value(&breakdown);
                if cb.context_max > 0 {
                    tr.context_fill = Some(crate::state::ContextFillState {
                        used: cb.context_used,
                        max: cb.context_max,
                        percent: cb.context_percent.clamp(0.0, 100.0),
                    });
                }
                tr.context_breakdown = Some(cb);
            }
            GatewayUiUpdate::SessionFlagsLoaded {
                profile,
                session_id,
                busy_mode,
                yolo,
                processes,
            } => {
                let key = SessionKey::new(self.state.connection_id.clone(), &profile, &session_id);
                let tr = self.state.transcripts.entry(key).or_default();
                if let Some(bm) = busy_mode {
                    tr.busy_mode = crate::state::BusyInputMode::from_wire(&bm);
                }
                if let Some(y) = yolo {
                    tr.yolo_enabled = y;
                }
                if let Some(procs) = processes {
                    let newly_finished =
                        self.state.apply_bg_processes(&profile, &session_id, procs);
                    let any_running = self
                        .state
                        .transcripts
                        .get(&SessionKey::new(
                            self.state.connection_id.clone(),
                            &profile,
                            &session_id,
                        ))
                        .is_some_and(|t| t.bg_processes.iter().any(|p| p.is_running()));
                    if any_running {
                        self.ensure_bg_process_poller(cx);
                    }
                    if self.state.prefs.notifications_enabled
                        && self.state.active_session_id() != Some(session_id.as_str())
                    {
                        for proc_item in newly_finished {
                            let thread_name =
                                self.resolve_session_display_name(Some(&session_id));
                            let title = if proc_item.is_failed() {
                                format!("Background process failed in {thread_name}")
                            } else {
                                format!("Background process finished in {thread_name}")
                            };
                            let mut body = proc_item.title_line();
                            if let Some(ec) = proc_item.exit_code {
                                body.push_str(&format!(" (exit {ec})"));
                            }
                            let _ = self.cmd_tx.send(AppCommand::NotifyDesktop {
                                title: title.chars().take(60).collect(),
                                body: body.chars().take(180).collect(),
                                profile: Some(profile.clone()),
                                session_id: Some(session_id.clone()),
                            });
                        }
                    }
                }
            }
            GatewayUiUpdate::WorkspaceMoved {
                profile,
                session_id,
                cwd,
                ..
            } => {
                let key = SessionKey::new(self.state.connection_id.clone(), &profile, &session_id);
                let tr = self.state.transcripts.entry(key).or_default();
                tr.cwd = Some(cwd);
            }
            GatewayUiUpdate::MessageReactionsUpdated {
                profile,
                session_id,
                row_id,
                reactions,
            } => {
                let key = SessionKey::new(self.state.connection_id.clone(), &profile, &session_id);
                if let Some(tr) = self.state.transcripts.get_mut(&key)
                    && let Some(msg) = tr.messages.iter_mut().find(|m| m.row_id == Some(row_id))
                {
                    msg.reactions = reactions;
                }
            }
            GatewayUiUpdate::EventsReplayed {
                profile,
                session_id,
                events,
                latest_seq,
                snapshot_required,
            } => {
                if snapshot_required {
                    let _ = self.cmd_tx.send(AppCommand::ResumeSession {
                        profile,
                        session_id,
                    });
                } else {
                    for raw_ev in events {
                        let env = hermes_protocol::GatewayEventEnvelope::from_value(raw_ev);
                        self.state.apply_gateway_event(env);
                if self.state.has_any_compacting_session() {
                    self.ensure_compress_ticker(cx);
                }
                    }
                    let key =
                        SessionKey::new(self.state.connection_id.clone(), profile, session_id);
                    if let Some(tr) = self.state.transcripts.get_mut(&key) {
                        tr.last_seq = tr.last_seq.max(latest_seq);
                    }
                    self.sync_transcript_list_len();
                }
            }
            GatewayUiUpdate::SkillsHubLoaded { official, updates } => {
                self.state.skill_hub_official = official;
                self.state.skill_hub_updates = updates;
            }
            GatewayUiUpdate::SkillsHubSearchResults { items } => {
                self.state.skill_hub_search_results = items;
            }
            GatewayUiUpdate::SkillPreviewLoaded { id, content } => {
                self.state.skill_hub_preview = Some((id, content));
            }
            GatewayUiUpdate::SkillScanLoaded { id, summary } => {
                self.state.skill_hub_scan = Some((id, summary));
            }
            GatewayUiUpdate::SkillsHubNotice(msg) => {
                self.state.skill_hub_notice = Some(msg);
            }
            GatewayUiUpdate::OAuthProvidersLoaded(list) => {
                self.state.oauth_providers = list;
            }
            GatewayUiUpdate::OAuthFlowStarted {
                provider_id,
                session_id,
                auth_url,
                user_code,
            } => {
                self.state.oauth_active_flow = Some((provider_id, session_id, auth_url, user_code));
            }
            GatewayUiUpdate::OAuthNotice(msg) => {
                self.state.oauth_notice = Some(msg);
            }
            GatewayUiUpdate::RemoteSignInResult {
                connection_id,
                ok,
                message,
            } => {
                self.state.conn_status_msg = Some(message);
                self.state.refresh_saved_token_flags();
                if ok && self.state.connection_id == connection_id {
                    let _ = self.cmd_tx.send(AppCommand::Reconnect);
                }
            }
            GatewayUiUpdate::RemoteSignOutResult {
                connection_id,
                ok: _,
                message,
            } => {
                self.state.conn_status_msg = Some(message);
                self.state.conn_test_results.remove(&connection_id);
                self.state.refresh_saved_token_flags();
            }
            GatewayUiUpdate::ConnectionTestResult {
                connection_id,
                ok,
                message,
            } => {
                if self.state.conn_testing_id.as_deref() == Some(connection_id.as_str()) {
                    self.state.conn_testing_id = None;
                }
                self.state
                    .conn_test_results
                    .insert(connection_id, (ok, message));
            }
            GatewayUiUpdate::CloudMachinesLoaded { data, error } => {
                self.state.cloud_machines_loading = false;
                if let Some(d) = data {
                    self.state.cloud_machines = Some(d);
                    self.state.connection_registry.reload_shared();
                    self.state.refresh_saved_token_flags();
                }
                self.state.cloud_machines_error = error;
            }
            GatewayUiUpdate::McpOAuthNotice(msg) => {
                self.state.mcp_oauth_notice = Some(msg);
            }
            GatewayUiUpdate::SessionSearchResults(rows) => {
                self.state.session_search_loading = false;
                self.state.session_search_results = rows;
            }
            GatewayUiUpdate::RollbackDiffLoaded { stat, diff, error } => {
                self.state.rollback_diff_stat = stat;
                self.state.rollback_diff_text = diff;
                self.state.rollback_diff_error = error;
            }
            GatewayUiUpdate::MemoryLearningLoaded {
                memory,
                curator,
                graph,
            } => {
                self.state.memory_data = memory;
                self.state.curator_data = curator;
                self.state.learning_graph = graph;
            }
            GatewayUiUpdate::LearningNodeLoaded { id, label, content } => {
                self.learning_node_input
                    .update(cx, |i, cx| i.set_text(content.clone(), cx));
                self.state.selected_learning_node = Some((id, label, content));
            }
            GatewayUiUpdate::MemoryNotice(msg) => {
                self.state.memory_notice = Some(msg);
            }
            GatewayUiUpdate::RemoteFsList {
                path,
                entries,
                error,
            } => {
                self.state.fs_remote_path = path;
                self.state.fs_remote_entries = entries;
                self.state.fs_notice = error;
            }
            GatewayUiUpdate::RemoteFileContent {
                path,
                content,
                error,
            } => {
                self.state.preview_file_path = Some(std::path::PathBuf::from(&path));
                self.state.preview_file_text = content.or(error);
                self.state.fs_editing_file = false;
            }
            GatewayUiUpdate::RemoteFsNotice(msg) => {
                self.state.fs_notice = Some(msg);
            }
            GatewayUiUpdate::CronBlueprints(list) => {
                self.state.cron_blueprints = list;
            }
            GatewayUiUpdate::KanbanBoards(boards) => {
                self.state.kanban_boards = boards;
            }
            GatewayUiUpdate::OpsDiagnosticResult { kind, output, ok } => {
                self.state.ops_diag_kind = Some(kind);
                self.state.ops_diag_output = Some(output);
                self.state.ops_diag_ok = ok;
                self.state.ops_diag_running = false;
            }
            GatewayUiUpdate::BackupArchives(archives) => {
                self.state.backup_archives = archives;
            }
            GatewayUiUpdate::OnboardingStateData(data) => {
                self.state.onboarding_state = data;
            }
            GatewayUiUpdate::UpdateStatusData { data, notice } => {
                if data.is_some() {
                    self.state.update_status = data;
                }
                if notice.is_some() {
                    self.state.update_notice = notice;
                }
            }
            GatewayUiUpdate::WebappAccessData { data, notice } => {
                if data.is_some() {
                    self.state.webapp_access = data;
                }
                if notice.is_some() {
                    self.state.webapp_notice = notice;
                }
            }
            GatewayUiUpdate::LiveVoiceSessionState { active, notice } => {
                self.state.live_voice_active = active;
                if notice.is_some() {
                    self.state.voice_notice = notice;
                }
            }
            GatewayUiUpdate::PromptSteerDisabled {
                profile,
                session_id,
                admission_id,
            } => {
                let key = SessionKey::new(self.state.connection_id.clone(), &profile, &session_id);
                if let Some(tr) = self.state.transcripts.get_mut(&key)
                    && let Some(qp) = tr
                        .queued_prompts
                        .iter_mut()
                        .find(|q| q.admission_id == admission_id)
                {
                    qp.can_steer = false;
                }
            }
            GatewayUiUpdate::PromptQueueRemoved {
                profile,
                session_id,
                admission_id,
                promoted,
                fallback_text,
            } => {
                let key = SessionKey::new(self.state.connection_id.clone(), &profile, &session_id);
                if let Some(tr) = self.state.transcripts.get_mut(&key) {
                    let removed = tr
                        .queued_prompts
                        .iter()
                        .position(|q| q.admission_id == admission_id)
                        .map(|pos| tr.queued_prompts.remove(pos).text);
                    if promoted
                        && let Some(text) = removed.or(fallback_text)
                        && !text.trim().is_empty()
                    {
                        tr.append_steered_user_message(text);
                        self.ensure_spinner_running(cx);
                        self.sync_transcript_list_len();
                        self.transcript_list.scroll_to_end();
                    }
                }
            }
            GatewayUiUpdate::LiveCorrectionReverted {
                profile,
                session_id,
                message_id,
            } => {
                let key = SessionKey::new(self.state.connection_id.clone(), &profile, &session_id);
                if let Some(tr) = self.state.transcripts.get_mut(&key)
                    && tr.remove_message_by_id(&message_id)
                {
                    self.sync_transcript_list_len();
                }
            }
            GatewayUiUpdate::SubagentsList {
                profile,
                session_id,
                result,
            } => {
                self.state.apply_subagent_list(&profile, &session_id, result);
            }
            GatewayUiUpdate::SessionRewound {
                profile,
                session_id,
                restore_text,
            } => {
                if !restore_text.is_empty() {
                    self.composer_input
                        .update(cx, |inp, cx| inp.set_text(restore_text, cx));
                }
                self.resume_session(&profile, &session_id, cx);
            }
            GatewayUiUpdate::SessionResumed { profile, result } => {
                let is_split_only = self.state.split_session.as_ref().is_some_and(|sk| {
                    sk.profile == profile && sk.session_id == result.session_id
                }) && self.state.active_key().is_none_or(|ak| {
                    ak.profile != profile || ak.session_id != result.session_id
                });
                if is_split_only {
                    self.state.apply_session_resumed_background(&profile, result);
                    self.sync_split_transcript_list_len();
                } else {
                    let prev_sid = self.state.active_session_id().map(ToString::to_string);
                    self.save_active_draft(cx);
                    self.state.apply_session_resumed(&profile, result);
                    if self.state.active_session_id() != prev_sid.as_deref() {
                        self.load_active_draft(cx);
                        self.state.restore_right_open_for_active();
                    }
                    if let Some(tr) = self.state.active_transcript() {
                        let texts: Vec<String> = tr.messages.iter().map(|m| m.text.clone()).collect();
                        for t in texts {
                            self.queue_remote_images_for_text(&t);
                        }
                    }
                    self.sync_transcript_list_len();
                    self.sync_split_transcript_list_len();
                    self.sync_connection_env_inputs(cx);
                }
            }
            GatewayUiUpdate::SessionGone { session_id } => {
                if let Some(restored) = self.state.handle_gone_session(&session_id)
                    && self.composer_input.read(cx).text.trim().is_empty()
                {
                    self.composer_input
                        .update(cx, |inp, cx| inp.set_text(restored, cx));
                }
                self.sync_transcript_list_len();
            }
            GatewayUiUpdate::Models(m) => self.state.apply_models(m),
            GatewayUiUpdate::Catalog(c) => self.state.apply_catalog(c),
            GatewayUiUpdate::SlashOutput { session_id, output } => {
                let key = SessionKey::new(
                    self.state.connection_id.clone(),
                    self.state.active_profile.clone(),
                    session_id,
                );
                let tr = self.state.transcripts.entry(key).or_default();
                tr.messages.push(ChatMessage::system_note(output));
                self.sync_transcript_list_len();
            }
            GatewayUiUpdate::SlashSendPrompt {
                profile,
                session_id,
                message,
                display,
                notice,
                goal_resume,
            } => {
                let key = SessionKey::new(
                    self.state.connection_id.clone(),
                    profile.clone(),
                    session_id.clone(),
                );
                let is_running = {
                    let tr = self.state.transcripts.entry(key).or_default();
                    if let Some(note) = notice.filter(|s| !s.trim().is_empty()) {
                        tr.messages.push(ChatMessage::system_note(note));
                    }
                    let running = tr.running;
                    if !running {
                        let shown = display
                            .filter(|s| !s.trim().is_empty())
                            .unwrap_or_else(|| message.clone());
                        tr.messages.push(ChatMessage::user(shown));
                        tr.running = true;
                        tr.ensure_streaming_assistant();
                    }
                    running
                };
                if !is_running {
                    self.ensure_spinner_running(cx);
                }
                self.sync_transcript_list_len();
                let api_text = crate::bot_mentions::build_mention_agent_note(
                    &message,
                    &self.state.profiles,
                    &profile,
                )
                .map(|note| format!("{message}{note}"));
                let _ = self.cmd_tx.send(AppCommand::SubmitPrompt {
                    profile,
                    session_id,
                    text: message,
                    attachments: Vec::new(),
                    queued: is_running,
                    reply_to: None,
                    goal_resume,
                    api_text,
                });
            }
            GatewayUiUpdate::SlashPrefill {
                session_id,
                message,
                notice,
            } => {
                if let Some(note) = notice.filter(|s| !s.trim().is_empty()) {
                    let key = SessionKey::new(
                        self.state.connection_id.clone(),
                        self.state.active_profile.clone(),
                        session_id,
                    );
                    let tr = self.state.transcripts.entry(key).or_default();
                    tr.messages.push(ChatMessage::system_note(note));
                    self.sync_transcript_list_len();
                }
                self.composer_input
                    .update(cx, |inp, cx| inp.set_text(message, cx));
            }
            GatewayUiUpdate::Event(env) => {
                match &env.event {
                    GatewayEvent::PreviewOpen { url, label } => {
                        let target = url.trim();
                        if !target.is_empty()
                            && self.state.is_session_on_screen(env.session_id.as_deref())
                        {
                            let lbl = label
                                .as_deref()
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                                .map(ToString::to_string);
                            self.state.right_tab = RightPaneTab::Preview;
                            self.state.right_open = true;
                            self.state.remember_right_open_for_active();
                            if let Some(resolved_url) =
                                self.prepare_preview_target(target, lbl, cx)
                            {
                                self.pending_preview_html = None;
                                self.pending_preview_load = Some(resolved_url);
                            }
                        }
                    }
                    GatewayEvent::ProjectsChanged { raw } => {
                        let mut targets: Vec<String> = raw
                            .get("profiles")
                            .and_then(|v| v.as_array())
                            .map(|arr| {
                                arr.iter()
                                    .filter_map(|v| v.as_str())
                                    .map(ToString::to_string)
                                    .collect()
                            })
                            .unwrap_or_default();
                        if targets.is_empty() {
                            targets = self
                                .state
                                .profiles
                                .iter()
                                .map(|p| p.name.clone())
                                .collect();
                        }
                        if targets.is_empty() {
                            targets.push(self.state.active_profile.clone());
                        }
                        for prof in targets {
                            let _ = self.cmd_tx.send(AppCommand::RefreshProjects { profile: prof });
                        }
                    }
                    GatewayEvent::PreviewClose { url } => {
                        if self.state.is_session_on_screen(env.session_id.as_deref()) {
                            let target = url
                                .as_deref()
                                .map(str::trim)
                                .filter(|s| !s.is_empty());
                            if let Some(t) = target {
                                let (closed, next) = self.state.close_preview_tab_matching(t);
                                if closed {
                                    if let Some(next_tab) = next {
                                        self.preview_url_input
                                            .update(cx, |i, cx| i.set_text(next_tab.display_url, cx));
                                        if let Some(h) = next_tab.html {
                                            self.pending_preview_load = None;
                                            self.pending_preview_html = Some(h);
                                        } else if let Some(u) = next_tab.target_url {
                                            self.pending_preview_html = None;
                                            self.pending_preview_load = Some(u);
                                        }
                                    } else {
                                        self.state.right_open = false;
                                        if let Some(wv) = &self.webview {
                                            wv.set_visible(false);
                                        }
                                    }
                                }
                            } else {
                                self.state.clear_preview_tabs();
                                self.pending_preview_html = None;
                                self.pending_preview_load = None;
                                if self.state.right_tab == RightPaneTab::Preview {
                                    self.state.right_open = false;
                                }
                                if let Some(wv) = &self.webview {
                                    wv.set_visible(false);
                                }
                            }
                        }
                    }
                    GatewayEvent::ApprovalRequest { .. }
                    | GatewayEvent::ClarifyRequest { .. }
                    | GatewayEvent::ConnectionRequest { .. }
                        if self.state.prefs.notifications_enabled =>
                    {
                        let prof = env
                            .session_id
                            .as_deref()
                            .and_then(|sid| {
                                self.state
                                    .tabs
                                    .iter()
                                    .find(|t| t.key.session_id == sid)
                                    .map(|t| t.key.profile.clone())
                            })
                            .unwrap_or_else(|| self.state.active_profile.clone());
                        let thread_name = self.resolve_session_display_name(env.session_id.as_deref());
                        let (title, body) = match &env.event {
                            GatewayEvent::ConnectionRequest { raw } => {
                                let names = raw
                                    .get("targets")
                                    .and_then(serde_json::Value::as_array)
                                    .map(|arr| {
                                        arr.iter()
                                            .filter_map(|t| {
                                                t.get("display")
                                                    .or_else(|| t.get("name"))
                                                    .and_then(serde_json::Value::as_str)
                                            })
                                            .collect::<Vec<_>>()
                                            .join(", ")
                                    })
                                    .unwrap_or_default();
                                let b = if names.is_empty() {
                                    "Connection requested.".to_string()
                                } else {
                                    format!("Connect requested: {names}")
                                };
                                (format!("Connection needed in {thread_name}"), b)
                            }
                            _ => (
                                format!("Input needed in {thread_name}"),
                                "Action or reply requested.".to_string(),
                            ),
                        };
                        let _ = self.cmd_tx.send(AppCommand::NotifyDesktop {
                            title: title.chars().take(60).collect(),
                            body: body.chars().take(180).collect(),
                            profile: Some(prof),
                            session_id: env.session_id.clone(),
                        });
                    }
                    GatewayEvent::PaneReveal { pane } => {
                        if self.state.is_session_on_screen(env.session_id.as_deref()) {
                            let mapped = match pane.trim().to_ascii_lowercase().as_str() {
                                "terminal" => Some(RightPaneTab::Terminal),
                                "files" => Some(RightPaneTab::Files),
                                "review" => Some(RightPaneTab::Review),
                                "preview" | "browser" => Some(RightPaneTab::Preview),
                                "overview" => Some(RightPaneTab::Overview),
                                "screen" => Some(RightPaneTab::Screen),
                                _ => None,
                            };
                            if let Some(tab) = mapped {
                                self.state.right_tab = tab;
                                self.state.right_open = true;
                                self.state.remember_right_open_for_active();
                            }
                        }
                    }
                    GatewayEvent::SessionsChanged { raw } => {
                        let now = std::time::Instant::now();
                        let allow = self
                            .last_sessions_changed_refresh
                            .is_none_or(|t| now.duration_since(t) >= std::time::Duration::from_millis(500));
                        if allow {
                            self.last_sessions_changed_refresh = Some(now);
                            let mut targets: Vec<String> = raw
                                .get("profiles")
                                .and_then(|v| v.as_array())
                                .map(|arr| {
                                    arr.iter()
                                        .filter_map(|v| v.as_str())
                                        .map(ToString::to_string)
                                        .collect()
                                })
                                .unwrap_or_default();
                            if targets.is_empty() {
                                targets.push(self.state.active_profile.clone());
                            }
                            for prof in targets {
                                let _ = self.cmd_tx.send(AppCommand::RefreshSessions {
                                    profile: prof,
                                });
                            }
                        }
                    }
                    GatewayEvent::LiveSyncChanged { kind, .. } => {
                        let prof = self.state.active_profile.clone();
                        match kind.as_str() {
                            "cron.changed" => {
                                if self.state.active_page == ActivePage::Routines
                                    || self.state.cron_data.is_some()
                                {
                                    let _ = self.cmd_tx.send(AppCommand::FetchCron);
                                }
                            }
                            "groups.changed" => {
                                if self.state.active_page == ActivePage::Groups
                                    || !self.state.group_rooms.is_empty()
                                {
                                    let _ = self.cmd_tx.send(AppCommand::FetchGroups);
                                    if let Some(rid) = self.state.active_group_id.clone() {
                                        let _ = self
                                            .cmd_tx
                                            .send(AppCommand::OpenGroup { room_id: rid });
                                    }
                                }
                            }
                            "skills.changed" => {
                                if self.state.skills_data.is_some() {
                                    let _ = self
                                        .cmd_tx
                                        .send(AppCommand::FetchSkills { profile: prof });
                                }
                            }
                            "platforms.changed" | "pairing.changed" => {
                                if self.state.active_page == ActivePage::Messaging {
                                    let _ = self
                                        .cmd_tx
                                        .send(AppCommand::FetchMessaging { profile: prof });
                                }
                            }
                            "provider.auth.changed" => {
                                if matches!(
                                    self.state.active_page,
                                    ActivePage::Connections | ActivePage::Settings
                                ) {
                                    let _ = self
                                        .cmd_tx
                                        .send(AppCommand::FetchOAuthProviders { profile: prof });
                                }
                            }
                            _ => {}
                        }
                    }
                    GatewayEvent::SessionReclaimed { session_id, .. } => {
                        let is_open = self.state.active_session_id() == Some(session_id.as_str())
                            || self
                                .state
                                .split_session
                                .as_ref()
                                .is_some_and(|sk| sk.session_id == *session_id);
                        if is_open {
                            let prof = self.state.find_or_default_key(session_id).profile;
                            let _ = self.cmd_tx.send(AppCommand::ResumeSession {
                                profile: prof,
                                session_id: session_id.clone(),
                            });
                        }
                    }
                    GatewayEvent::SessionReplayGap { session_id } => {
                        let sid_opt = session_id.as_deref().or(env.session_id.as_deref());
                        if let Some(sid) = sid_opt {
                            let is_open = self.state.active_session_id() == Some(sid)
                                || self
                                    .state
                                    .split_session
                                    .as_ref()
                                    .is_some_and(|sk| sk.session_id == sid);
                            if is_open {
                                let prof = self.state.find_or_default_key(sid).profile;
                                let _ = self.cmd_tx.send(AppCommand::ResumeSession {
                                    profile: prof,
                                    session_id: sid.to_string(),
                                });
                            }
                        }
                    }
                    GatewayEvent::Error { message, .. }
                        if self.state.prefs.notifications_enabled
                            && env.session_id.as_deref() != self.state.active_session_id() =>
                    {
                        let thread_name =
                            self.resolve_session_display_name(env.session_id.as_deref());
                        let prof = env
                            .session_id
                            .as_deref()
                            .and_then(|sid| {
                                self.state
                                    .tabs
                                    .iter()
                                    .find(|t| t.key.session_id == sid)
                                    .map(|t| t.key.profile.clone())
                            })
                            .unwrap_or_else(|| self.state.active_profile.clone());
                        let _ = self.cmd_tx.send(AppCommand::NotifyDesktop {
                            title: format!("Error in {thread_name}").chars().take(60).collect(),
                            body: message.chars().take(180).collect(),
                            profile: Some(prof),
                            session_id: env.session_id.clone(),
                        });
                    }
                    GatewayEvent::ToolComplete { name, .. }
                        if matches!(
                            name.as_str(),
                            "terminal" | "process" | "process_manage" | "delegate_task" | "tool_call"
                        ) =>
                    {
                        if let Some(sid) = env.session_id.as_deref() {
                            let prof = self.state.find_or_default_key(sid).profile;
                            let _ = self.cmd_tx.send(AppCommand::FetchBgProcesses {
                                profile: prof,
                                session_id: sid.to_string(),
                            });
                        }
                    }
                    GatewayEvent::StatusUpdate { kind, .. }
                        if kind.as_deref() == Some("process") =>
                    {
                        if let Some(sid) = env.session_id.as_deref() {
                            let prof = self.state.find_or_default_key(sid).profile;
                            let _ = self.cmd_tx.send(AppCommand::FetchBgProcesses {
                                profile: prof,
                                session_id: sid.to_string(),
                            });
                        }
                    }
                    GatewayEvent::Subagent { kind, .. } if kind == "subagent.complete" => {
                        if let Some(sid) = env.session_id.as_deref() {
                            let prof = self.state.find_or_default_key(sid).profile;
                            let _ = self.cmd_tx.send(AppCommand::FetchBgProcesses {
                                profile: prof,
                                session_id: sid.to_string(),
                            });
                        }
                    }
                    GatewayEvent::AgentTerminalOutput { process_id, .. } => {
                        if let Some(sid) = env.session_id.as_deref() {
                            let key = self.state.find_or_default_key(sid);
                            let missing = self
                                .state
                                .transcripts
                                .get(&key)
                                .is_none_or(|t| !t.bg_processes.iter().any(|p| p.id == *process_id));
                            if missing {
                                let _ = self.cmd_tx.send(AppCommand::FetchBgProcesses {
                                    profile: key.profile,
                                    session_id: sid.to_string(),
                                });
                            }
                        }
                    }
                    GatewayEvent::MessageComplete { .. } => {
                        if let Some(sid) = env.session_id.as_deref() {
                            let prof = self.state.find_or_default_key(sid).profile;
                            let _ = self.cmd_tx.send(AppCommand::FetchBgProcesses {
                                profile: prof,
                                session_id: sid.to_string(),
                            });
                        }
                    }
                    _ => {}
                }
                let needs_conn_sync = matches!(
                    env.event,
                    GatewayEvent::ConnectionRequest { .. } | GatewayEvent::ConnectionUpdate { .. }
                );
                let completed = matches!(env.event, GatewayEvent::MessageComplete { .. });
                let completed_text = match &env.event {
                    GatewayEvent::MessageComplete { text, .. } => text.clone(),
                    _ => None,
                };
                let is_active_event = env.session_id.is_some()
                    && env.session_id.as_deref() == self.state.active_session_id();
                let completed_profile = if completed {
                    let prof = env
                        .session_id
                        .as_deref()
                        .and_then(|sid| {
                            self.state
                                .tabs
                                .iter()
                                .find(|t| t.key.session_id == sid)
                                .map(|t| t.key.profile.clone())
                        })
                        .unwrap_or_else(|| self.state.active_profile.clone());
                    let _ = self.cmd_tx.send(AppCommand::RefreshSessions {
                        profile: prof.clone(),
                    });
                    if !self.state.provider_usage_loading
                        && self
                            .last_auto_usage_refresh
                            .is_none_or(|t| t.elapsed() >= std::time::Duration::from_secs(180))
                    {
                        self.last_auto_usage_refresh = Some(std::time::Instant::now());
                        let _ = self.cmd_tx.send(AppCommand::FetchProviderUsage {
                            profile: self.state.active_profile.clone(),
                            days: self.state.provider_usage_days,
                        });
                    }
                    if self.state.voice_live_status.is_none() {
                        let _ = self.cmd_tx.send(AppCommand::FetchVoiceStatus {
                            profile: self.state.active_profile.clone(),
                        });
                    }
                    Some(prof)
                } else {
                    None
                };
                if self.state.prefs.sound_effects && completed {
                    hermes_host::play_ui_chime(hermes_host::UiSoundCue::ReplyDone);
                }
                if self.state.prefs.notifications_enabled && completed {
                    let window_focused = if cfg!(windows) {
                        hermes_host::is_window_foreground(self.main_hwnd)
                    } else {
                        self.window_active
                    };
                    let is_active_foreground = window_focused && is_active_event;
                    if !is_active_foreground {
                        let thread_name =
                            self.resolve_session_display_name(env.session_id.as_deref());
                        let preview_src = completed_text.as_deref().or_else(|| {
                            let sid = env.session_id.as_deref()?;
                            let prof = completed_profile
                                .as_deref()
                                .unwrap_or(&self.state.active_profile);
                            let key = SessionKey::new(
                                self.state.connection_id.clone(),
                                prof,
                                sid,
                            );
                            self.state.transcripts.get(&key).and_then(|tr| {
                                tr.messages
                                    .iter()
                                    .rev()
                                    .find(|m| m.role == crate::state::MessageRole::Assistant)
                                    .map(|m| m.text.as_str())
                            })
                        });
                        let (title, body) = format_notification_preview(&thread_name, preview_src);
                        let _ = self.cmd_tx.send(AppCommand::NotifyDesktop {
                            title,
                            body,
                            profile: completed_profile,
                            session_id: env.session_id.clone(),
                        });
                    }
                }
                self.state.apply_gateway_event(env);
                if self.state.has_any_compacting_session() {
                    self.ensure_compress_ticker(cx);
                }
                if is_active_event {
                    if completed
                        && let Some(tr) = self.state.active_transcript()
                        && let Some(last) = tr.messages.last()
                    {
                        let txt = last.text.clone();
                        self.queue_remote_images_for_text(&txt);
                        if self.state.voice_call_active {
                            if self.state.voice_call_is_gpt_live {
                                if !txt.trim().is_empty() {
                                    let _ = self.cmd_tx.send(AppCommand::GptLiveSpeak {
                                        delegation_id: self.state.gpt_live_delegation_id.take(),
                                        text: txt,
                                    });
                                }
                                if !self.state.voice_call_muted {
                                    self.state.voice_call_phase =
                                        crate::state::VoiceCallPhase::Listening;
                                }
                            } else if !txt.trim().is_empty() {
                                self.state.voice_call_phase =
                                    crate::state::VoiceCallPhase::Speaking;
                                self.speak_message(txt, cx);
                            } else if !self.state.voice_call_muted {
                                self.begin_voice_call_listening(cx);
                            }
                        } else if (self.state.voice_auto_speak || self.state.voice_hands_free)
                            && !txt.trim().is_empty()
                        {
                            self.speak_message(txt, cx);
                        }
                    }
                    self.sync_transcript_list_len();
                }
                if needs_conn_sync {
                    self.sync_connection_env_inputs(cx);
                }
            }
            GatewayUiUpdate::ConnectionOpSettled {
                profile,
                session_id,
                op_id,
            } => {
                self.state
                    .settle_connection_op(&profile, &session_id, &op_id);
                self.sync_connection_env_inputs(cx);
            }
            GatewayUiUpdate::ServerRequest(req) => {
                if let Some(interactive) = self.try_handle_desktop_bridge_request(req) {
                    if self.state.prefs.sound_effects && !interactive.replayed {
                        hermes_host::play_ui_chime(hermes_host::UiSoundCue::ApprovalNeeded);
                    }
                    if self.state.prefs.notifications_enabled && !interactive.replayed {
                        let req_sid = interactive.kind.session_id().map(ToString::to_string);
                        let thread_name =
                            self.resolve_session_display_name(req_sid.as_deref());
                        let prof = req_sid
                            .as_deref()
                            .and_then(|sid| {
                                self.state
                                    .tabs
                                    .iter()
                                    .find(|t| t.key.session_id == sid)
                                    .map(|t| t.key.profile.clone())
                            })
                            .unwrap_or_else(|| self.state.active_profile.clone());
                        let body = match &interactive.kind {
                            hermes_protocol::ServerRequestKind::Approval(ap) => ap
                                .command
                                .as_deref()
                                .or(ap.path.as_deref())
                                .or(ap.host.as_deref())
                                .or(ap.description.as_deref())
                                .unwrap_or("Approval requested")
                                .to_string(),
                            hermes_protocol::ServerRequestKind::Clarify(cl) => cl
                                .questions
                                .first()
                                .map(|q| q.question.clone())
                                .unwrap_or_else(|| "Clarification requested".to_string()),
                            hermes_protocol::ServerRequestKind::Sudo(_) => {
                                "Sudo password requested".to_string()
                            }
                            hermes_protocol::ServerRequestKind::DisplayInstallSudo(_) => {
                                "Bot Screen install sudo password requested".to_string()
                            }
                            hermes_protocol::ServerRequestKind::Secret(s) => {
                                format!("Secret requested: {}", s.env_var)
                            }
                            hermes_protocol::ServerRequestKind::VaultUnlock(v) => {
                                format!("Unlock vault: {}", v.display_name)
                            }
                            hermes_protocol::ServerRequestKind::VaultSaveLogin(v) => {
                                format!("Save login for {}", v.site)
                            }
                            hermes_protocol::ServerRequestKind::VaultCode(v) => {
                                format!(
                                    "Verification code needed{}",
                                    v.site
                                        .as_deref()
                                        .map(|s| format!(": {s}"))
                                        .unwrap_or_default()
                                )
                            }
                            hermes_protocol::ServerRequestKind::ThemePick(tp) => {
                                format!("Pick a {} theme option", tp.picker)
                            }
                            hermes_protocol::ServerRequestKind::SetupBeat(sb) => sb
                                .question
                                .clone()
                                .filter(|s| !s.trim().is_empty())
                                .unwrap_or_else(|| format!("Setup step: {}", sb.beat)),
                            hermes_protocol::ServerRequestKind::DeviceAuthorize(da) => {
                                format!("Remote agent requests access: {}", da.summary)
                            }
                            _ => format!("Action requested ({})", interactive.method),
                        };
                        let title = format!("Input needed in {thread_name}");
                        let _ = self.cmd_tx.send(AppCommand::NotifyDesktop {
                            title: title.chars().take(60).collect(),
                            body: body.chars().take(180).collect(),
                            profile: Some(prof),
                            session_id: req_sid,
                        });
                    }
                    self.state.push_server_request(interactive);
                    self.sync_tray_attention();
                }
            }
            GatewayUiUpdate::FocusQuickEntry => {
                self.state.active_page = ActivePage::Chat;
                self.state.overlay = ActiveOverlay::None;
            }
            GatewayUiUpdate::DeviceBridgeFacts(facts) => {
                self.state.device_facts = Some(facts);
            }
            GatewayUiUpdate::DeviceBridgeStatus { remote, supported } => {
                self.state.device_bridge_remote = remote;
                self.state.device_bridge_supported = supported;
            }
            GatewayUiUpdate::AppUpdateStatus { update, notice } => {
                self.state.app_update_checking = false;
                if update.is_some() {
                    self.state.app_update_available = update;
                }
                if notice.is_some() {
                    self.state.app_update_notice = notice;
                }
            }
            GatewayUiUpdate::Projects {
                profile,
                projects,
                active_id,
            } => {
                self.state.apply_projects(profile, projects, active_id);
            }
            GatewayUiUpdate::FocusSession {
                profile,
                session_id,
            } => {
                self.state.active_page = ActivePage::Chat;
                self.state.overlay = ActiveOverlay::None;
                if let Some(idx) = self
                    .state
                    .tabs
                    .iter()
                    .position(|t| t.key.session_id == session_id && t.key.profile == profile)
                {
                    self.select_tab(idx, cx);
                } else {
                    self.resume_session(&profile, &session_id, cx);
                }
                self.sync_transcript_list_len();
            }
            GatewayUiUpdate::CronData(v) => {
                self.state.cron_pending_ids.clear();
                let has_jobs = v.is_array()
                    || v.get("jobs").is_some_and(serde_json::Value::is_array)
                    || v.get("routines").is_some_and(serde_json::Value::is_array);
                if has_jobs {
                    self.state.cron_error = None;
                } else {
                    self.state.cron_error = v
                        .get("error")
                        .and_then(serde_json::Value::as_str)
                        .map(ToString::to_string);
                }
                self.state.cron_data = Some(v);
            }
            GatewayUiUpdate::CronDeliveryTargets(targets) => {
                self.state.cron_delivery_targets = targets;
            }
            GatewayUiUpdate::CronRuns { job_id, runs } => {
                self.state.cron_runs_by_job.insert(job_id, runs);
            }
            GatewayUiUpdate::ArchivedSessions { profile, sessions } => {
                self.state
                    .archived_sessions_by_profile
                    .insert(profile, sessions);
            }
            GatewayUiUpdate::SkillsData(v) => self.state.skills_data = Some(v),
            GatewayUiUpdate::SkillsNotice(msg) => self.state.skills_notice = Some(msg),
            GatewayUiUpdate::McpServersData(v) => self.state.mcp_data = Some(v),
            GatewayUiUpdate::McpTestResult { name, result } => {
                self.state.mcp_test_results.insert(name, result);
            }
            GatewayUiUpdate::McpNotice(msg) => self.state.mcp_notice = Some(msg),
            GatewayUiUpdate::ToolsetsData(v) => self.state.toolsets_data = Some(v),
            GatewayUiUpdate::ToolsetsNotice(msg) => self.state.toolsets_notice = Some(msg),
            GatewayUiUpdate::LocalModelsSnapshot {
                status,
                hardware,
                catalog,
                jobs,
                notice,
            } => {
                if status.is_some() {
                    self.state.local_models_status = status;
                }
                if hardware.is_some() {
                    self.state.local_models_hardware = hardware;
                }
                if catalog.is_some() {
                    self.state.local_models_catalog = catalog;
                }
                if let Some(j) = jobs {
                    self.state.local_models_jobs = Some(j);
                }
                if notice.is_some() {
                    self.state.local_models_notice = notice;
                }
                if crate::local_models_page::has_active_local_jobs(
                    self.state.local_models_jobs.as_ref(),
                ) {
                    self.start_local_jobs_poll(cx);
                }
            }
            GatewayUiUpdate::LocalModelsJobs(j) => {
                let was_active = crate::local_models_page::has_active_local_jobs(
                    self.state.local_models_jobs.as_ref(),
                );
                let now_active = crate::local_models_page::has_active_local_jobs(Some(&j));
                self.state.local_models_jobs = Some(j);
                if now_active {
                    self.start_local_jobs_poll(cx);
                } else if was_active {
                    let _ = self.cmd_tx.send(AppCommand::FetchLocalModels {
                        profile: self.state.active_profile.clone(),
                    });
                }
            }
            GatewayUiUpdate::LocalModelsNotice(msg) => {
                self.state.local_models_notice = Some(msg);
            }
            GatewayUiUpdate::HfSearchResults { query: _, hits } => {
                self.state.hf_search_hits = hits;
            }
            GatewayUiUpdate::HfRepoFiles { repo, files } => {
                self.state.hf_selected_repo = Some(repo);
                self.state.hf_repo_files = files;
            }
            GatewayUiUpdate::MessagingData(v) => self.state.messaging_data = Some(v),
            GatewayUiUpdate::PairingData(v) => self.state.pairing_data = Some(v),
            GatewayUiUpdate::MessagingNotice(msg) => self.state.messaging_notice = Some(msg),
            GatewayUiUpdate::AccountData { free_tier, billing } => {
                self.state.account_free_tier = free_tier;
                self.state.account_billing = billing;
            }
            GatewayUiUpdate::ConnectorsAndVault { connectors, vault } => {
                self.state.connectors_data = connectors;
                self.state.vault_data = vault;
            }
            GatewayUiUpdate::PreviewVaultLoaded {
                origin,
                request_seq,
                logins,
                sources,
                error,
            } => {
                let ui = &mut self.state.preview_vault_ui;
                if ui.request_seq == request_seq && ui.origin == origin {
                    ui.loading = false;
                    ui.error = error;
                    ui.logins = crate::preview_vault::parse_vault_logins_for_origin(
                        &logins, &origin,
                    );
                    ui.locked_sources =
                        crate::preview_vault::parse_locked_vault_sources(&sources);
                }
            }
            GatewayUiUpdate::PreviewVaultFillDone {
                target,
                label,
                success,
                filled_fields,
                error,
            } => {
                self.preview_vault.forget(&target);
                if success {
                    self.state.preview_error = None;
                    let text = match filled_fields {
                        Some(n) => format!("Filled {label} ({n} fields)"),
                        None => format!("Filled {label}"),
                    };
                    self.state.upsert_agent_notice(crate::state::AgentNotice {
                        key: "preview-vault-fill".to_string(),
                        text,
                        detail: None,
                        level: "info".to_string(),
                        action_url: None,
                        action_label: None,
                    });
                } else {
                    self.state.preview_error =
                        Some(error.unwrap_or_else(|| format!("Could not autofill {label}.")));
                }
            }
            GatewayUiUpdate::VaultSourceUnlocked {
                name: _,
                display_name,
                origin,
                request_seq,
                success,
                error,
            } => {
                if self.state.preview_vault_ui.request_seq == request_seq {
                    self.state.preview_vault_ui.unlock_busy = false;
                    if success {
                        self.state.preview_vault_ui.unlock_target = None;
                        self.state.preview_vault_ui.unlock_error = None;
                        self.state.preview_vault_ui.loading = true;
                        let next_seq = self.state.preview_vault_ui.request_seq.wrapping_add(1);
                        self.state.preview_vault_ui.request_seq = next_seq;
                        let _ = self.cmd_tx.send(AppCommand::FetchPreviewVault {
                            profile: self.state.preview_vault_ui.profile.clone(),
                            origin,
                            request_seq: next_seq,
                        });
                    } else {
                        self.state.preview_vault_ui.unlock_error = Some(
                            error.unwrap_or_else(|| format!("Could not unlock {display_name}.")),
                        );
                    }
                }
            }
            GatewayUiUpdate::PromptHistory(entries) => {
                self.state.prompt_history_remote = entries;
            }
            GatewayUiUpdate::SettingsNotice(msg) => {
                self.state.settings_notice = Some(msg);
            }
            GatewayUiUpdate::ProfileDescribed(detail) => {
                let row = self.state.profiles.iter().find(|r| r.name == detail.name);
                let title = row
                    .and_then(|r| r.bot_meta_title())
                    .unwrap_or("")
                    .to_string();
                let color = row
                    .and_then(|r| r.bot_meta_color())
                    .unwrap_or("#2a4bf0")
                    .to_string();
                let model = detail
                    .model
                    .get("default")
                    .and_then(serde_json::Value::as_str)
                    .or_else(|| row.and_then(|r| r.model.as_deref()))
                    .unwrap_or("")
                    .to_string();
                let provider = detail
                    .model
                    .get("provider")
                    .and_then(serde_json::Value::as_str)
                    .or_else(|| row.and_then(|r| r.provider.as_deref()))
                    .unwrap_or("")
                    .to_string();
                self.state.editing_profile = Some(detail.name.clone());
                self.state.bot_color_pick = color;
                self.state.bot_model_pick = model;
                self.state.bot_provider_pick = provider;
                self.bot_title_input
                    .update(cx, |i, cx| i.set_text(title, cx));
                self.bot_desc_input
                    .update(cx, |i, cx| i.set_text(detail.description.clone(), cx));
                self.bot_soul_input
                    .update(cx, |i, cx| i.set_text(detail.soul.clone(), cx));
                self.state.profile_detail = Some(detail);
            }
            GatewayUiUpdate::BotStatusNotice(msg) => {
                self.state.bot_status_msg = Some(msg);
            }
            GatewayUiUpdate::ConfigAndRoutingData {
                config,
                delegation,
                notice,
            } => {
                if let Some(c) = config {
                    if let Some(mode) = c
                        .get("approvals")
                        .and_then(|a| a.get("mode"))
                        .and_then(serde_json::Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                    {
                        self.state.approval_mode_by_profile.insert(
                            self.state.active_profile.clone(),
                            mode.to_ascii_lowercase(),
                        );
                    }
                    self.state.config_data = Some(c);
                }
                if let Some(d) = delegation {
                    self.state.delegation_routing = Some(d);
                }
                if let Some(n) = notice {
                    self.state.settings_notice = Some(n);
                }
            }
            GatewayUiUpdate::EnvAndEndpointsData {
                env_vars,
                endpoints,
                notice,
            } => {
                if let Some(e) = env_vars {
                    self.state.env_vars_data = Some(e);
                }
                if let Some(ep) = endpoints {
                    self.state.custom_endpoints_data = Some(ep);
                }
                if let Some(n) = notice {
                    self.state.settings_notice = Some(n);
                }
            }
            GatewayUiUpdate::CustomEndpointValidation(msg) => {
                self.state.custom_endpoint_probe = Some(msg);
            }
            GatewayUiUpdate::BackupTransferNotice(msg) => {
                self.state.backup_notice = Some(msg);
            }
            GatewayUiUpdate::InboxData {
                profile,
                items,
                unread_count,
                available,
                error,
            } => {
                if profile == self.state.active_profile {
                    self.state.inbox_profile = profile;
                    self.state.inbox_items = items;
                    self.state.inbox_unread_count = unread_count;
                    self.state.inbox_available = available;
                    self.state.inbox_error = error;
                }
            }
            GatewayUiUpdate::WebhooksData(data) => {
                self.state.webhooks_data = Some(data);
            }
            GatewayUiUpdate::WebhookCreatedSecret { name, secret } => {
                self.state.webhook_created_secret = Some((name, secret));
            }
            GatewayUiUpdate::CommandCenterData {
                status,
                analytics,
                empty_count,
                logs,
            } => {
                if let Some(s) = status {
                    self.state.cc_status = Some(s);
                }
                if let Some(a) = analytics {
                    self.state.cc_analytics = Some(a);
                }
                if let Some(c) = empty_count {
                    self.state.cc_empty_count = Some(c);
                }
                self.state.cc_logs = logs;
            }
            GatewayUiUpdate::OpsNotice(msg) => {
                self.state.ops_notice = Some(msg);
            }
            GatewayUiUpdate::ClearOpsNotice => {
                self.state.ops_notice = None;
            }
            GatewayUiUpdate::ProviderUsageLoaded {
                cards,
                checked_at,
                notice,
                done,
            } => {
                if done && self.state.prefs.notifications_enabled {
                    self.check_quota_threshold_alerts(&cards);
                }
                self.state.provider_usage_cards = cards;
                self.state.provider_usage_loading = !done;
                self.state.provider_usage_checked_at = Some(checked_at);
                if done || notice.is_some() {
                    self.state.provider_usage_notice = notice;
                }
            }
            GatewayUiUpdate::ProviderUsageNotice(msg) => {
                self.state.provider_usage_notice = Some(msg);
                let _ = self.cmd_tx.send(AppCommand::FetchProviderUsage {
                    profile: self.state.active_profile.clone(),
                    days: self.state.provider_usage_days,
                });
            }
            GatewayUiUpdate::VoiceStatusData {
                voice_config,
                live_status,
                elevenlabs_voices,
                gemini_models,
            } => {
                if let Some(c) = voice_config {
                    self.state.voice_config = Some(c);
                }
                if let Some(s) = live_status {
                    self.state.voice_live_status = Some(s);
                }
                self.state.voice_elevenlabs = elevenlabs_voices;
                self.state.voice_gemini_models = gemini_models;
            }
            GatewayUiUpdate::VoiceTranscriptReady {
                text,
                provider,
                auto_send,
            } => {
                let clean = text.trim().to_string();
                if self.state.voice_call_active {
                    if clean.is_empty() {
                        if !self.state.voice_call_muted {
                            self.begin_voice_call_listening(cx);
                        }
                    } else {
                        self.state.voice_call_phase = crate::state::VoiceCallPhase::Thinking;
                        self.submit_text(clean, cx);
                    }
                } else if clean.is_empty() {
                    self.state.voice_notice = Some("No speech detected.".to_string());
                } else if auto_send {
                    self.submit_text(clean, cx);
                } else {
                    let cur = self.composer_input.read(cx).text.clone();
                    let next = if cur.trim().is_empty() {
                        clean
                    } else {
                        format!("{cur} {clean}")
                    };
                    self.composer_input
                        .update(cx, |i, cx| i.set_text(next, cx));
                    if let Some(p) = provider {
                        self.state.voice_notice = Some(format!("Transcribed via {p}."));
                    }
                }
            }
            GatewayUiUpdate::VoiceNotice(msg) => {
                self.state.voice_notice = Some(msg);
            }
            GatewayUiUpdate::VoiceSpeaking(speaking) => {
                self.state.voice_speaking = speaking;
                if !speaking
                    && self.state.voice_call_active
                    && !self.state.voice_call_is_gpt_live
                    && self.state.voice_call_phase == crate::state::VoiceCallPhase::Speaking
                    && !self.state.voice_call_muted
                {
                    self.begin_voice_call_listening(cx);
                }
            }
            GatewayUiUpdate::GptLiveConnected { protocol, notice } => {
                if self.state.voice_call_active && self.state.voice_call_is_gpt_live {
                    self.state.voice_call_phase = crate::state::VoiceCallPhase::Listening;
                    self.state.voice_notice = notice.or_else(|| {
                        Some(format!("GPT-Live connected ({protocol}) — speak naturally."))
                    });
                }
            }
            GatewayUiUpdate::GptLiveLevel {
                mic,
                speaker,
                speaking,
            } => {
                if self.state.voice_call_active && self.state.voice_call_is_gpt_live {
                    self.state.voice_call_level = if speaking { speaker } else { mic };
                    if !self.state.voice_call_muted
                        && self.state.voice_call_phase != crate::state::VoiceCallPhase::Thinking
                    {
                        self.state.voice_call_phase = if speaking {
                            crate::state::VoiceCallPhase::Speaking
                        } else {
                            crate::state::VoiceCallPhase::Listening
                        };
                    }
                }
            }
            GatewayUiUpdate::GptLiveTranscript { speaker: _, delta } => {
                if self.state.voice_call_active && self.state.voice_call_is_gpt_live {
                    self.state.voice_call_caption.push_str(&delta);
                    let max_chars = 120;
                    if self.state.voice_call_caption.chars().count() > max_chars {
                        let tail: String = self
                            .state
                            .voice_call_caption
                            .chars()
                            .rev()
                            .take(max_chars)
                            .collect::<Vec<_>>()
                            .into_iter()
                            .rev()
                            .collect();
                        self.state.voice_call_caption = tail;
                    }
                }
            }
            GatewayUiUpdate::GptLiveDelegation {
                delegation_id,
                prompt,
                voice_context,
            } => {
                if self.state.voice_call_active
                    && self.state.voice_call_is_gpt_live
                    && let Some(key) = self.state.active_key().cloned()
                {
                    self.state.gpt_live_delegation_id = Some(delegation_id);
                    self.state.voice_call_phase = crate::state::VoiceCallPhase::Thinking;
                    let _ = self.cmd_tx.send(AppCommand::SubmitVoiceDelegation {
                        profile: key.profile,
                        session_id: key.session_id,
                        text: prompt,
                        voice_context,
                    });
                }
            }
            GatewayUiUpdate::GptLiveClosed {
                reason,
                fallback_to_chained,
            } => {
                if self.state.voice_call_is_gpt_live {
                    if fallback_to_chained && self.state.voice_call_active {
                        self.state.voice_call_is_gpt_live = false;
                        self.state.gpt_live_delegation_id = None;
                        self.state.voice_call_caption.clear();
                        self.state.voice_call_engine = "chained".to_string();
                        self.state.voice_notice = Some(format!(
                            "GPT-Live unavailable ({reason}) — switched to Chained Voice Chat."
                        ));
                        let profile = self.state.active_profile.clone();
                        let _ = self.cmd_tx.send(AppCommand::SetVoiceSttLease {
                            profile: profile.clone(),
                            active: true,
                        });
                        let _ = self.cmd_tx.send(AppCommand::SetVoiceTtsLease {
                            profile,
                            active: true,
                        });
                        self.begin_voice_call_listening(cx);
                    } else {
                        self.state.voice_call_active = false;
                        self.state.voice_call_is_gpt_live = false;
                        self.state.live_voice_active = false;
                        self.state.voice_call_muted = false;
                        self.state.gpt_live_delegation_id = None;
                        self.state.voice_call_caption.clear();
                        self.state.voice_call_level = 0.0;
                        self.state.voice_call_phase = crate::state::VoiceCallPhase::Idle;
                        self.state.voice_notice = Some(format!("GPT-Live ended ({reason})."));
                    }
                }
            }
            GatewayUiUpdate::ScreenStatusData {
                profile,
                status,
                unavailable,
                error,
            } => {
                if unavailable {
                    self.state.screen_unavailable.insert(profile.clone());
                } else {
                    self.state.screen_unavailable.remove(&profile);
                }
                if let Some(st) = status {
                    self.state.screen_status_by_profile.insert(profile, st);
                }
                self.state.screen_error = error;
            }
            GatewayUiUpdate::ScreenThumbnailBytes {
                profile,
                bytes,
                suppressed,
            } => {
                self.state.screen_suppressed = suppressed;
                if let Some(b) = bytes {
                    let fmt = if b.starts_with(b"\x89PNG") {
                        gpui::ImageFormat::Png
                    } else {
                        gpui::ImageFormat::Jpeg
                    };
                    let img = std::sync::Arc::new(gpui::Image::from_bytes(fmt, b));
                    self.state
                        .screen_thumbnails
                        .insert(profile, gpui::ImageSource::Image(img));
                }
            }
            GatewayUiUpdate::ScreenLeaseViewer {
                profile,
                viewer_id,
                notice,
            } => {
                if let Some(vid) = viewer_id {
                    self.state.screen_viewer_id_by_profile.insert(profile, vid);
                } else {
                    self.state.screen_viewer_id_by_profile.remove(&profile);
                }
                if let Some(n) = notice {
                    self.state.screen_notice = Some(n);
                }
            }
            GatewayUiUpdate::GroupsCaps(caps) => {
                self.state.groups_caps = Some(caps);
            }
            GatewayUiUpdate::GroupsList(rooms) => {
                self.state.group_rooms = rooms;
            }
            GatewayUiUpdate::GroupOpened { state, events } => {
                let rid = state.room.room_id.clone();
                self.state.active_group_id = Some(rid.clone());
                self.state.group_events.insert(rid.clone(), events);
                if let Some(ds) = state.driver_status {
                    self.state.group_driver_status.insert(rid, ds);
                }
            }
            GatewayUiUpdate::GroupSendRestored {
                room_id,
                text,
                error,
            } => {
                if self.state.active_group_id.as_deref() == Some(room_id.as_str())
                    && self.group_msg_input.read(cx).text.trim().is_empty()
                {
                    self.group_msg_input
                        .update(cx, |i, cx| i.set_text(text, cx));
                }
                self.state.group_status_msg = Some(format!("Message not admitted: {error}"));
            }
            GatewayUiUpdate::GroupStatusNotice(msg) => {
                self.state.group_status_msg = Some(msg);
            }
            GatewayUiUpdate::KanbanData {
                board,
                boards,
                error,
            } => {
                self.state.kanban_board = board;
                self.state.kanban_boards = boards;
                self.state.kanban_status_msg = error;
            }
            GatewayUiUpdate::KanbanTaskDetail {
                task_id,
                detail,
                log,
                error,
            } => {
                if self.state.kanban_selected_task_id.as_deref() == Some(task_id.as_str()) {
                    self.state.kanban_task_detail_loading = false;
                    self.state.kanban_task_detail_error = error;
                    self.state.kanban_task_log = log;
                    if let Some(ref d) = detail {
                        let task = d.get("task").unwrap_or(d);
                        let t_title = task
                            .get("title")
                            .and_then(serde_json::Value::as_str)
                            .unwrap_or("")
                            .to_string();
                        let t_body = task
                            .get("body")
                            .or_else(|| task.get("description"))
                            .and_then(serde_json::Value::as_str)
                            .unwrap_or("")
                            .to_string();
                        self.kanban_edit_title_input
                            .update(cx, |i, cx| i.set_text(t_title, cx));
                        self.kanban_edit_desc_input
                            .update(cx, |i, cx| i.set_text(t_body, cx));
                    }
                    self.state.kanban_task_detail = detail;
                }
            }
            GatewayUiUpdate::ErrorNotice {
                session_id,
                message,
            } => {
                if let Some(sid) = session_id {
                    let key = SessionKey::new(
                        self.state.connection_id.clone(),
                        self.state.active_profile.clone(),
                        &sid,
                    );
                    let tr = self.state.transcripts.entry(key).or_default();
                    tr.running = false;
                    tr.failed = true;
                    tr.turn_started_at = None;
                    tr.finish_streaming_placeholder();
                    tr.messages
                        .push(ChatMessage::system_note(format!("Error: {message}")));
                    self.state.clear_remote_status_for_session(&sid);
                    if self.state.voice_call_active
                        && self.state.voice_call_is_gpt_live
                        && self.state.voice_call_phase == crate::state::VoiceCallPhase::Thinking
                    {
                        self.state.gpt_live_delegation_id = None;
                        self.state.voice_call_phase = if self.state.voice_call_muted {
                            crate::state::VoiceCallPhase::Muted
                        } else {
                            crate::state::VoiceCallPhase::Listening
                        };
                    }
                    self.sync_transcript_list_len();
                } else {
                    self.state.connection = ConnectionBanner::Degraded(message);
                }
            }
            GatewayUiUpdate::ActiveSessions(map) => {
                self.state.remote_session_status = map;
                self.maybe_reattach_running_visible_sessions();
            }
        }
        self.ensure_spinner_running(cx);
        cx.notify();
    }

    pub fn ensure_spinner_running(&mut self, cx: &mut Context<Self>) {
        if self.state.prefs.smooth_animations
            || self.spinner_running
            || self.state.active_page != ActivePage::Chat
            || !self.state.has_any_running_session()
        {
            return;
        }
        self.spinner_running = true;
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(100))
                    .await;
                let keep_going = this
                    .update(cx, |view, cx| {
                        if view.state.active_page != ActivePage::Chat
                            || !view.state.has_any_running_session()
                        {
                            view.spinner_running = false;
                            cx.notify();
                            return false;
                        }
                        view.spinner_frame = view.spinner_frame.wrapping_add(1);
                        cx.notify();
                        true
                    })
                    .unwrap_or(false);
                if !keep_going {
                    break;
                }
            }
        })
        .detach();
    }

    pub fn sync_transcript_list_len(&mut self) {
        let active_key = self.state.active_key().cloned();
        let len = self
            .state
            .active_transcript()
            .map(|t| t.messages.len())
            .unwrap_or(0);
        let old_len = self.transcript_list.item_count();
        if let Some(active) = self.state.active_key().cloned() {
            self.state.touch_transcript_lru(&active);
            self.state.prune_transcripts();
        }
        if active_key != self.last_synced_key {
            self.last_synced_key = active_key;
            self.transcript_scroll_anim.borrow_mut().cancel();
            self.transcript_transition_seq = self.transcript_transition_seq.wrapping_add(1);
            self.transcript_list.reset(len);
            if len > 0 {
                self.transcript_list.scroll_to_end();
            }
        } else if len > old_len {
            self.transcript_list.splice(old_len..old_len, len - old_len);
        } else if len < old_len {
            self.transcript_list.reset(len);
        } else if len > 0 {
            self.transcript_list.remeasure_items((len - 1)..len);
        }
        self.sync_split_transcript_list_len();
    }

    pub fn sync_split_transcript_list_len(&mut self) {
        let split_key = self.state.split_session.clone();
        let len = split_key
            .as_ref()
            .and_then(|k| self.state.transcripts.get(k))
            .map(|t| t.messages.len())
            .unwrap_or(0);
        let old_len = self.split_transcript_list.item_count();
        if split_key != self.last_synced_split_key {
            self.last_synced_split_key = split_key;
            self.split_transcript_scroll_anim.borrow_mut().cancel();
            self.split_transcript_list.reset(len);
            if len > 0 {
                self.split_transcript_list.scroll_to_end();
            }
        } else if len > old_len {
            self.split_transcript_list
                .splice(old_len..old_len, len - old_len);
        } else if len < old_len {
            self.split_transcript_list.reset(len);
        } else if len > 0 {
            self.split_transcript_list.remeasure_items((len - 1)..len);
        }
    }

    pub fn open_in_split(&mut self, profile: &str, session_id: &str, cx: &mut Context<Self>) {
        let key = SessionKey::new(self.state.connection_id.clone(), profile, session_id);
        self.state.open_split_session(key.clone());
        self.state.active_page = ActivePage::Chat;
        let needs_resume = self
            .state
            .transcripts
            .get(&key)
            .is_none_or(|t| t.messages.is_empty());
        if needs_resume {
            let _ = self.cmd_tx.send(AppCommand::ResumeSession {
                profile: key.profile,
                session_id: key.session_id,
            });
        }
        self.sync_split_transcript_list_len();
        cx.notify();
    }

    pub fn toggle_split_pane(&mut self, cx: &mut Context<Self>) {
        if self.state.split_session.is_some() {
            self.state.close_split_pane();
            self.sync_split_transcript_list_len();
            cx.notify();
            return;
        }
        let active = self.state.active_key().cloned();
        let candidate = self
            .state
            .tabs
            .iter()
            .find(|t| active.as_ref() != Some(&t.key))
            .map(|t| (t.key.profile.clone(), t.key.session_id.clone()))
            .or_else(|| {
                let prof = self.state.active_profile.clone();
                self.state
                    .sessions_by_profile
                    .get(&prof)
                    .and_then(|rows| {
                        rows.iter().find(|r| {
                            active
                                .as_ref()
                                .is_none_or(|a| a.session_id != r.id || a.profile != prof)
                        })
                    })
                    .map(|r| (prof, r.id.clone()))
            })
            .or_else(|| active.map(|k| (k.profile, k.session_id)));
        if let Some((prof, sid)) = candidate {
            self.open_in_split(&prof, &sid, cx);
        }
    }

    pub fn submit_split_text(&mut self, raw: String, cx: &mut Context<Self>) {
        let trimmed = raw.trim().to_string();
        if trimmed.is_empty() {
            return;
        }
        let Some(key) = self.state.split_session.clone() else {
            return;
        };
        if let Some(tr) = self.state.transcripts.get_mut(&key)
            && let Some(c) = tr.compressing.as_mut()
        {
            c.blocked_send_at = Some(Instant::now());
            cx.notify();
            return;
        }
        self.split_composer_input.update(cx, |i, cx| i.clear(cx));
        let tr = self.state.transcripts.entry(key.clone()).or_default();
        tr.messages.push(ChatMessage::user(trimmed.clone()));
        tr.running = true;
        tr.ensure_streaming_assistant();
        self.ensure_spinner_running(cx);
        self.sync_split_transcript_list_len();
        let api_text = crate::bot_mentions::build_mention_agent_note(
            &trimmed,
            &self.state.profiles,
            &key.profile,
        )
        .map(|note| format!("{trimmed}{note}"));
        let _ = self.cmd_tx.send(AppCommand::SubmitPrompt {
            profile: key.profile,
            session_id: key.session_id,
            text: trimmed,
            attachments: Vec::new(),
            queued: false,
            reply_to: None,
            goal_resume: None,
            api_text,
        });
        cx.notify();
    }

    fn save_active_draft(&mut self, cx: &Context<Self>) {
        let Some(sid) = self.state.active_session_id().map(ToString::to_string) else {
            return;
        };
        let text = self.composer_input.read(cx).text.clone();
        let changed = if text.is_empty() {
            self.state.drafts.remove(&sid).is_some()
        } else {
            self.state.drafts.insert(sid, text.clone()).as_deref() != Some(text.as_str())
        };
        if changed {
            self.state.save_persisted_drafts();
        }
    }

    fn load_active_draft(&mut self, cx: &mut Context<Self>) {
        let next = self
            .state
            .active_session_id()
            .and_then(|sid| self.state.drafts.get(sid))
            .cloned()
            .unwrap_or_default();
        self.composer_input
            .update(cx, |inp, cx| inp.set_text(next, cx));
    }

    pub fn fetch_active_ops_tab(&mut self) {
        self.state.ops_notice = None;
        let profile = self.state.active_profile.clone();
        match self.state.ops_tab {
            crate::state::OpsTab::Inbox => {
                let _ = self.cmd_tx.send(AppCommand::FetchInbox { profile });
            }
            crate::state::OpsTab::Webhooks => {
                let _ = self.cmd_tx.send(AppCommand::FetchWebhooks { profile });
            }
            crate::state::OpsTab::CommandCenter => {
                let _ = self.cmd_tx.send(AppCommand::FetchCommandCenter {
                    profile,
                    days: self.state.cc_days,
                    log_file: self.state.cc_log_file.clone(),
                });
            }
            crate::state::OpsTab::Usage => {
                let _ = self.cmd_tx.send(AppCommand::FetchProviderUsage {
                    profile,
                    days: self.state.provider_usage_days,
                });
            }
        }
    }

    pub fn copy_chat_selection(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(text) = self.chat_selection.borrow().selected_text() else {
            return false;
        };
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
        self.mark_copied("chat-selection".to_string(), cx);
        true
    }

    pub fn quote_chat_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(text) = self.chat_selection.borrow().selected_text() else {
            return;
        };
        let quoted: String = text
            .lines()
            .map(|l| format!("> {l}"))
            .collect::<Vec<_>>()
            .join("\n");
        let existing = self.composer_input.read(cx).text.clone();
        let next = if existing.trim().is_empty() {
            format!("{quoted}\n\n")
        } else {
            format!("{existing}\n\n{quoted}\n\n")
        };
        self.composer_input.update(cx, |inp, cx| {
            inp.set_text(next, cx);
        });
        self.chat_selection.borrow_mut().clear_selection();
        let fh = self.composer_input.read(cx).focus_handle.clone();
        window.focus(&fh, cx);
        cx.notify();
    }

    pub fn open_page(&mut self, page: ActivePage, window: &mut Window, cx: &mut Context<Self>) {
        self.chat_selection.borrow_mut().clear_selection();
        self.state.active_page = page;
        match page {
            ActivePage::Agents => {
                let name = self
                    .state
                    .editing_profile
                    .clone()
                    .unwrap_or_else(|| self.state.active_profile.clone());
                self.state.editing_profile = Some(name.clone());
                let _ = self.cmd_tx.send(AppCommand::DescribeProfile { name: name.clone() });
                let _ = self.cmd_tx.send(AppCommand::FetchScreenStatus { profile: name });
            }
            ActivePage::Groups => {
                let _ = self.cmd_tx.send(AppCommand::FetchGroups);
            }
            ActivePage::Board => {
                let _ = self.cmd_tx.send(AppCommand::FetchKanbanBoards);
                let _ = self.cmd_tx.send(AppCommand::FetchKanban {
                    board: self.state.kanban_slug.clone(),
                    include_archived: self.state.kanban_include_archived,
                });
            }
            ActivePage::Routines => {
                let _ = self.cmd_tx.send(AppCommand::FetchCron);
                let _ = self.cmd_tx.send(AppCommand::FetchCronBlueprints {
                    profile: self.state.active_profile.clone(),
                });
                let _ = self.cmd_tx.send(AppCommand::FetchCronDeliveryTargets {
                    profile: self.state.active_profile.clone(),
                });
            }
            ActivePage::Skills => match self.state.capabilities_tab {
                crate::state::CapabilitiesTab::Skills => {
                    let _ = self.cmd_tx.send(AppCommand::FetchSkills {
                        profile: self.state.active_profile.clone(),
                    });
                }
                crate::state::CapabilitiesTab::Mcp => {
                    let _ = self.cmd_tx.send(AppCommand::FetchMcpServers {
                        profile: self.state.active_profile.clone(),
                    });
                }
                crate::state::CapabilitiesTab::Toolsets
                | crate::state::CapabilitiesTab::Plugins => {
                    let _ = self.cmd_tx.send(AppCommand::FetchToolsets {
                        profile: self.state.active_profile.clone(),
                    });
                }
                crate::state::CapabilitiesTab::Hub => {
                    let _ = self.cmd_tx.send(AppCommand::FetchSkillsHub {
                        profile: self.state.active_profile.clone(),
                    });
                }
            },
            ActivePage::Messaging => {
                let _ = self.cmd_tx.send(AppCommand::FetchMessaging {
                    profile: self.state.active_profile.clone(),
                });
            }
            ActivePage::Settings => {
                self.state.ensure_wallpaper_thumbs();
                let _ = self.cmd_tx.send(AppCommand::FetchAccountStatus);
                let _ = self.cmd_tx.send(AppCommand::FetchOAuthProviders {
                    profile: self.state.active_profile.clone(),
                });
                let _ = self.cmd_tx.send(AppCommand::FetchOnboardingState {
                    profile: self.state.active_profile.clone(),
                });
                let _ = self.cmd_tx.send(AppCommand::FetchUpdateStatus {
                    profile: self.state.active_profile.clone(),
                });
                if self.state.settings_tab == crate::state::SettingsTab::Usage {
                    self.state.provider_usage_loading = true;
                    let _ = self.cmd_tx.send(AppCommand::FetchProviderUsage {
                        profile: self.state.active_profile.clone(),
                        days: self.state.provider_usage_days,
                    });
                } else if self.state.settings_tab == crate::state::SettingsTab::LocalModels {
                    let _ = self.cmd_tx.send(AppCommand::FetchLocalModels {
                        profile: self.state.active_profile.clone(),
                    });
                } else if self.state.settings_tab == crate::state::SettingsTab::BackupImport {
                    let _ = self.cmd_tx.send(AppCommand::FetchBackupArchives {
                        profile: self.state.active_profile.clone(),
                    });
                }
            }
            ActivePage::Connections => {
                self.refresh_connections_page(cx);
                let _ = self.cmd_tx.send(AppCommand::FetchWebappAccess {
                    profile: self.state.active_profile.clone(),
                });
            }
            ActivePage::Library => {
                let urls: Vec<String> = self
                    .state
                    .transcripts
                    .values()
                    .flat_map(|t| t.messages.iter().map(|m| m.text.clone()))
                    .collect();
                for t in urls {
                    self.queue_remote_images_for_text(&t);
                }
            }
            ActivePage::Inbox => {
                self.fetch_active_ops_tab();
            }
            ActivePage::Chat => {
                self.ensure_spinner_running(cx);
            }
        }
        self.sync_preview_webview(window, cx);
        cx.notify();
    }

    pub fn toggle_right_sidebar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.state.right_open = !self.state.right_open;
        self.state.remember_right_open_for_active();
        if self.state.right_open {
            self.ensure_right_tab_loaded(window, cx);
        }
        self.sync_preview_webview(window, cx);
        cx.notify();
    }

    pub fn select_right_tab(
        &mut self,
        tab: RightPaneTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.state.right_tab = tab;
        self.state.right_open = true;
        self.state.remember_right_open_for_active();
        self.ensure_right_tab_loaded(window, cx);
        self.sync_preview_webview(window, cx);
        cx.notify();
    }

    fn ensure_right_tab_loaded(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.state.right_tab {
            RightPaneTab::Overview => {
                if self.state.cron_data.is_none() {
                    let _ = self.cmd_tx.send(AppCommand::FetchCron);
                }
            }
            RightPaneTab::Terminal => {
                let _ = self.pty.ensure_started(&self.state.workspace_root, 88, 28);
                self.sync_terminal_size(window);
                self.state.terminal_lines = self.pty.snapshot_lines();
                self.state.terminal_styled = self.pty.snapshot_styled_lines();
                self.start_pty_poll(cx);
            }
            RightPaneTab::Files => {
                if self.state.fs_entries.is_empty() {
                    self.state.rebuild_fs_entries();
                }
            }
            RightPaneTab::Review => {
                self.refresh_git_review(cx);
            }
            RightPaneTab::Preview => {
                self.sync_preview_webview(window, cx);
            }
            RightPaneTab::Screen => {
                let _ = self.cmd_tx.send(AppCommand::FetchScreenStatus {
                    profile: self.state.active_profile.clone(),
                });
                self.start_screen_poll(cx);
            }
        }
    }

    pub fn sync_terminal_size(&mut self, window: &Window) {
        let vp = window.viewport_size();
        let pane_w = crate::right_sidebar::right_pane_width(
            self.state.right_tab,
            self.state.right_wide,
            self.state.prefs.right_width,
        );
        let usable_w = (pane_w - 24.0).max(160.0);
        let usable_h = (f32::from(vp.height) - TITLEBAR_HEIGHT - 96.0).max(120.0);
        let cols = (usable_w / 7.3).floor().clamp(24.0, 240.0) as u16;
        let rows = (usable_h / 17.0).floor().clamp(6.0, 120.0) as u16;
        self.pty.resize(cols, rows);
    }

    fn start_screen_poll(&mut self, cx: &mut Context<Self>) {
        if self.screen_polling {
            return;
        }
        self.screen_polling = true;
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(2500))
                    .await;
                let keep_going = this
                    .update(cx, |view, _cx| {
                        let on_screen =
                            view.state.right_open && view.state.right_tab == RightPaneTab::Screen;
                        if !on_screen {
                            return false;
                        }
                        let prof = view.state.active_profile.clone();
                        let running = view
                            .state
                            .screen_status_by_profile
                            .get(&prof)
                            .and_then(|v| v.get("running"))
                            .and_then(serde_json::Value::as_bool)
                            == Some(true);
                        if running {
                            let _ = view
                                .cmd_tx
                                .send(AppCommand::FetchScreenThumbnail { profile: prof });
                        }
                        true
                    })
                    .unwrap_or(false);
                if !keep_going {
                    let _ = this.update(cx, |view, _| view.screen_polling = false);
                    break;
                }
            }
        })
        .detach();
    }

    fn start_local_jobs_poll(&mut self, cx: &mut Context<Self>) {
        if self.local_jobs_polling {
            return;
        }
        self.local_jobs_polling = true;
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_secs(2))
                    .await;
                let keep_going = this
                    .update(cx, |view, _cx| {
                        let active = crate::local_models_page::has_active_local_jobs(
                            view.state.local_models_jobs.as_ref(),
                        );
                        if active
                            && view.state.active_page == ActivePage::Settings
                            && view.state.settings_tab == crate::state::SettingsTab::LocalModels
                        {
                            let _ = view.cmd_tx.send(AppCommand::PollLocalModelsJobs {
                                profile: view.state.active_profile.clone(),
                            });
                            true
                        } else {
                            false
                        }
                    })
                    .unwrap_or(false);
                if !keep_going {
                    let _ = this.update(cx, |view, _| view.local_jobs_polling = false);
                    break;
                }
            }
        })
        .detach();
    }

    fn start_pty_poll(&mut self, cx: &mut Context<Self>) {
        if self.pty_polling {
            return;
        }
        self.pty_polling = true;
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(50))
                    .await;
                let keep_going = this
                    .update(cx, |view, cx| {
                        if view.pty.take_dirty() {
                            view.state.terminal_lines = view.pty.snapshot_lines();
                            view.state.terminal_styled = view.pty.snapshot_styled_lines();
                            cx.notify();
                        }
                        view.state.right_open && view.state.right_tab == RightPaneTab::Terminal
                    })
                    .unwrap_or(false);
                if !keep_going {
                    let _ = this.update(cx, |view, _| view.pty_polling = false);
                    break;
                }
            }
        })
        .detach();
    }

    pub fn handle_terminal_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let ks = &event.keystroke;
        let ctrl = ks.modifiers.control;
        let shift = ks.modifiers.shift;
        if ctrl {
            match ks.key.as_str() {
                "c" if shift => {
                    let text = self.pty.snapshot_lines().join("\n");
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
                    return;
                }
                "v" if shift => {
                    if let Some(item) = cx.read_from_clipboard()
                        && let Some(text) = item.text()
                    {
                        self.pty.write_bytes(text.as_bytes());
                    }
                }
                "c" => self.pty.write_bytes(&[0x03]),
                "d" => self.pty.write_bytes(&[0x04]),
                "l" => self.pty.write_bytes(&[0x0c]),
                _ => return,
            }
        } else {
            match ks.key.as_str() {
                "enter" => self.pty.write_bytes(b"\r"),
                "backspace" => self.pty.write_bytes(&[0x7f]),
                "tab" => self.pty.write_bytes(b"\t"),
                "escape" => self.pty.write_bytes(b"\x1b"),
                "up" => self.pty.write_bytes(b"\x1b[A"),
                "down" => self.pty.write_bytes(b"\x1b[B"),
                "right" => self.pty.write_bytes(b"\x1b[C"),
                "left" => self.pty.write_bytes(b"\x1b[D"),
                "space" => self.pty.write_bytes(b" "),
                _ => {
                    if let Some(ch) = &ks.key_char {
                        self.pty.write_bytes(ch.as_bytes());
                    } else if ks.key.chars().count() == 1 {
                        let s = if ks.modifiers.shift {
                            ks.key.to_uppercase()
                        } else {
                            ks.key.clone()
                        };
                        self.pty.write_bytes(s.as_bytes());
                    }
                }
            }
        }
        cx.notify();
    }

    pub fn refresh_git_review(&mut self, cx: &mut Context<Self>) {
        let root = self.state.workspace_root.clone();
        let bg = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let res = bg.spawn(async move { hermes_host::git_status(&root) }).await;
            let _ = this.update(cx, |view, cx| {
                match res {
                    Ok(snap) => view.state.git_snapshot = Some(snap),
                    Err(e) => {
                        view.state.git_snapshot = None;
                        view.state.git_status_msg = Some(e);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn open_git_diff(&mut self, file: String, staged: bool, cx: &mut Context<Self>) {
        let Some(repo_root) = self
            .state
            .git_snapshot
            .as_ref()
            .map(|s| s.repo_root.clone())
        else {
            return;
        };
        let bg = cx.background_executor().clone();
        let file_for_bg = file.clone();
        cx.spawn(async move |this, cx| {
            let text = bg
                .spawn(async move {
                    hermes_host::git_file_diff(&repo_root, &file_for_bg, staged)
                        .unwrap_or_else(|e| e)
                })
                .await;
            let _ = this.update(cx, |view, cx| {
                view.state.git_diff_text = text;
                view.state.git_selected_file = Some((file, staged));
                cx.notify();
            });
        })
        .detach();
    }

    pub fn git_stage_toggle(&mut self, path: String, staged: bool, cx: &mut Context<Self>) {
        let Some(repo_root) = self
            .state
            .git_snapshot
            .as_ref()
            .map(|s| s.repo_root.clone())
        else {
            return;
        };
        let bg = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let res = bg
                .spawn(async move {
                    if staged {
                        hermes_host::git_unstage(&repo_root, &path)
                    } else {
                        hermes_host::git_stage(&repo_root, &path)
                    }
                })
                .await;
            let _ = this.update(cx, |view, cx| {
                view.state.git_status_msg = res.err();
                view.refresh_git_review(cx);
                cx.notify();
            });
        })
        .detach();
    }

    pub fn git_revert_file(&mut self, path: String, cx: &mut Context<Self>) {
        let Some(repo_root) = self
            .state
            .git_snapshot
            .as_ref()
            .map(|s| s.repo_root.clone())
        else {
            return;
        };
        let bg = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let res = bg
                .spawn(async move { hermes_host::git_revert(&repo_root, &path) })
                .await;
            let _ = this.update(cx, |view, cx| {
                view.state.git_status_msg = res.err();
                view.refresh_git_review(cx);
                cx.notify();
            });
        })
        .detach();
    }

    pub fn git_checkout_branch(&mut self, branch: String, create: bool, cx: &mut Context<Self>) {
        let Some(repo_root) = self
            .state
            .git_snapshot
            .as_ref()
            .map(|s| s.repo_root.clone())
        else {
            return;
        };
        let bg = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let res = bg
                .spawn(async move { hermes_host::git_checkout_branch(&repo_root, &branch, create) })
                .await;
            let _ = this.update(cx, |view, cx| {
                view.state.git_status_msg = match res {
                    Ok(_) => {
                        view.state.git_branches_open = false;
                        None
                    }
                    Err(e) => Some(e),
                };
                view.refresh_git_review(cx);
                cx.notify();
            });
        })
        .detach();
    }

    pub fn git_add_worktree(&mut self, branch: String, cx: &mut Context<Self>) {
        let Some(repo_root) = self
            .state
            .git_snapshot
            .as_ref()
            .map(|s| s.repo_root.clone())
        else {
            return;
        };
        let b = branch.trim().to_string();
        if b.is_empty() {
            return;
        }
        let repo_name = repo_root
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("repo");
        let safe_branch: String = b
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '-' })
            .collect();
        let wt_path = repo_root
            .parent()
            .unwrap_or(&repo_root)
            .join(format!("{repo_name}-{safe_branch}"))
            .display()
            .to_string();
        let bg = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let wt_str = wt_path.clone();
            let res = bg
                .spawn(async move { hermes_host::git_worktree_add(&repo_root, &wt_str, &b) })
                .await;
            let _ = this.update(cx, |view, cx| {
                view.state.git_status_msg = match res {
                    Ok(_) => Some(format!("Added worktree at {wt_path}")),
                    Err(e) => Some(e),
                };
                view.refresh_git_review(cx);
                cx.notify();
            });
        })
        .detach();
    }

    pub fn git_remove_worktree(&mut self, path: String, cx: &mut Context<Self>) {
        let Some(repo_root) = self
            .state
            .git_snapshot
            .as_ref()
            .map(|s| s.repo_root.clone())
        else {
            return;
        };
        let bg = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let res = bg
                .spawn(async move { hermes_host::git_worktree_remove(&repo_root, &path) })
                .await;
            let _ = this.update(cx, |view, cx| {
                view.state.git_status_msg = match res {
                    Ok(_) => Some("Worktree removed.".to_string()),
                    Err(e) => Some(e),
                };
                view.refresh_git_review(cx);
                cx.notify();
            });
        })
        .detach();
    }

    pub fn refresh_git_prs(&mut self, cx: &mut Context<Self>) {
        let Some(repo_root) = self
            .state
            .git_snapshot
            .as_ref()
            .map(|s| s.repo_root.clone())
        else {
            return;
        };
        let bg = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let res = bg
                .spawn(async move { hermes_host::git_list_prs(&repo_root) })
                .await;
            let _ = this.update(cx, |view, cx| {
                match res {
                    Ok(prs) => {
                        view.state.git_prs = prs;
                        view.state.git_pr_error = None;
                    }
                    Err(e) => {
                        view.state.git_pr_error = Some(e);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn create_git_pr(&mut self, title: String, cx: &mut Context<Self>) {
        let Some(repo_root) = self
            .state
            .git_snapshot
            .as_ref()
            .map(|s| s.repo_root.clone())
        else {
            return;
        };
        let bg = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let res = bg
                .spawn(async move { hermes_host::git_create_pr(&repo_root, &title, "") })
                .await;
            let _ = this.update(cx, |view, cx| {
                match res {
                    Ok(msg) => {
                        view.state.git_status_msg = Some(format!("PR created: {}", msg.trim()));
                        view.refresh_git_prs(cx);
                    }
                    Err(e) => {
                        view.state.git_pr_error = Some(e);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn git_commit_changes(&mut self, msg: String, cx: &mut Context<Self>) {
        let Some(repo_root) = self
            .state
            .git_snapshot
            .as_ref()
            .map(|s| s.repo_root.clone())
        else {
            return;
        };
        let bg = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let res = bg
                .spawn(async move { hermes_host::git_commit(&repo_root, &msg) })
                .await;
            let _ = this.update(cx, |view, cx| {
                match res {
                    Ok(_) => {
                        view.commit_input.update(cx, |i, cx| i.clear(cx));
                        view.state.git_status_msg = Some("Committed.".to_string());
                    }
                    Err(e) => view.state.git_status_msg = Some(e),
                }
                view.refresh_git_review(cx);
                cx.notify();
            });
        })
        .detach();
    }

    pub fn git_push_changes(&mut self, cx: &mut Context<Self>) {
        let Some(repo_root) = self
            .state
            .git_snapshot
            .as_ref()
            .map(|s| s.repo_root.clone())
        else {
            return;
        };
        let bg = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let res = bg
                .spawn(async move { hermes_host::git_push(&repo_root) })
                .await;
            let _ = this.update(cx, |view, cx| {
                view.state.git_status_msg = Some(match res {
                    Ok(_) => "Pushed.".to_string(),
                    Err(e) => e,
                });
                cx.notify();
            });
        })
        .detach();
    }

    /// Hide child WebView2 whenever Preview tab is inactive or any modal overlay is open,
    /// so the native HWND never z-occludes GPUI dialogs. Also manages the embedded video modal WebView2.
    /// Creation is ALWAYS deferred off the active GPUI `App` `RefCell` borrow via `cx.spawn` + 1ms timer,
    /// because WebView2 init pumps Win32 messages synchronously on the main STA thread.
    pub fn sync_preview_webview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let should_show_preview = self.state.right_open
            && self.state.right_tab == RightPaneTab::Preview
            && self.state.active_page == ActivePage::Chat
            && self.state.overlay == ActiveOverlay::None;

        if !should_show_preview {
            if let Some(wv) = &self.webview {
                wv.set_visible(false);
            }
        } else {
            let vp = window.viewport_size();
            let pane_w = crate::right_sidebar::right_pane_width(
                self.state.right_tab,
                self.state.right_wide,
                self.state.prefs.right_width,
            );
            let tab_strip_h = if self.state.preview_tabs.len() > 1 {
                28.0
            } else {
                0.0
            };
            let err_h = if self.state.preview_error.is_some() {
                28.0
            } else {
                0.0
            };
            let top_y = (TITLEBAR_HEIGHT + 36.0 + 36.0 + tab_strip_h + err_h) as f64;
            let x = (f32::from(vp.width) - pane_w).max(0.0) as f64;
            let h = (f32::from(vp.height)
                - top_y as f32
                - statusbar_height(self.state.prefs.ui_text_scale))
            .max(120.0) as f64;
            self.last_preview_bounds = Some((x, top_y, pane_w as f64, h));
            self.ensure_preview_watcher(cx);

            if let Some(wv) = &self.webview {
                wv.set_bounds(x, top_y, pane_w as f64, h);
                wv.set_visible(true);
            } else if !self.webview_creating && self.main_hwnd != 0 {
                self.webview_creating = true;
                let hwnd = self.main_hwnd;
                let init_url = if self.pending_preview_html.is_some() {
                    None
                } else {
                    self.pending_preview_load.clone().or_else(|| {
                        (!self.state.preview_url.is_empty())
                            .then(|| self.state.preview_url.clone())
                    })
                };
                cx.spawn(async move |this, cx| {
                    cx.background_executor()
                        .timer(std::time::Duration::from_millis(1))
                        .await;
                    let created = EmbeddedWebView::create_child_hwnd(
                        hwnd,
                        x,
                        top_y,
                        pane_w as f64,
                        h,
                        init_url.as_deref(),
                    );
                    let _ = this.update(cx, |view, cx| {
                        view.webview_creating = false;
                        match created {
                            Ok(wv) => {
                                if let Some((bx, by, bw, bh)) = view.last_preview_bounds {
                                    wv.set_bounds(bx, by, bw, bh);
                                }
                                let show_now = view.state.right_open
                                    && view.state.right_tab == RightPaneTab::Preview
                                    && view.state.active_page == ActivePage::Chat
                                    && view.state.overlay == ActiveOverlay::None;
                                wv.set_visible(show_now);
                                if let Some(html) = view.pending_preview_html.take() {
                                    match wv.load_html(&html) {
                                        Ok(()) => view.state.preview_error = None,
                                        Err(e) => view.state.preview_error = Some(e),
                                    }
                                } else if let Some(url) = view.pending_preview_load.take()
                                    && init_url.as_deref() != Some(url.as_str())
                                {
                                    match wv.load_url(&url) {
                                        Ok(()) => view.state.preview_error = None,
                                        Err(e) => view.state.preview_error = Some(e),
                                    }
                                }
                                view.webview = Some(wv);
                                if !view.pending_preview_requests.is_empty() {
                                    let pending =
                                        std::mem::take(&mut view.pending_preview_requests);
                                    for req in pending {
                                        let _ = view.try_handle_desktop_bridge_request(req);
                                    }
                                }
                            }
                            Err(e) => {
                                view.state.preview_error = Some(e);
                            }
                        }
                        cx.notify();
                    });
                })
                .detach();
            }
        }

        // Embedded video modal WebView2
        if self.state.overlay == ActiveOverlay::VideoPlayer
            && let Some(ref vp_state) = self.state.video_player
        {
            let vp = window.viewport_size();
            let (mx, my, mw, mh) =
                crate::overlays::video_modal_rect(f32::from(vp.width), f32::from(vp.height));
            let header_h = if vp_state.is_audio { 80.0 } else { 44.0 };
            let vx = (mx + 1.0) as f64;
            let vy = (my + header_h) as f64;
            let vw = (mw - 2.0).max(10.0) as f64;
            let vh = (mh - header_h - 1.0).max(10.0) as f64;
            self.last_video_bounds = Some((vx, vy, vw, vh));
            if let Some(wv) = &self.video_webview {
                if wv.url().as_deref() != Some(vp_state.player_url.as_str()) {
                    let _ = wv.load_url(&vp_state.player_url);
                }
                wv.set_bounds(vx, vy, vw, vh);
                wv.set_visible(true);
            } else if !self.video_webview_creating && self.main_hwnd != 0 {
                self.video_webview_creating = true;
                self.video_webview_error = None;
                let hwnd = self.main_hwnd;
                let player_url = vp_state.player_url.clone();
                cx.spawn(async move |this, cx| {
                    cx.background_executor()
                        .timer(std::time::Duration::from_millis(1))
                        .await;
                    let created = EmbeddedWebView::create_child_hwnd(
                        hwnd,
                        vx,
                        vy,
                        vw,
                        vh,
                        Some(&player_url),
                    );
                    let _ = this.update(cx, |view, cx| {
                        view.video_webview_creating = false;
                        match created {
                            Ok(wv) => {
                                view.video_webview_error = None;
                                if let Some((bx, by, bw, bh)) = view.last_video_bounds {
                                    wv.set_bounds(bx, by, bw, bh);
                                }
                                let show_now = view.state.overlay == ActiveOverlay::VideoPlayer;
                                wv.set_visible(show_now);
                                if show_now
                                    && let Some(ref st) = view.state.video_player
                                    && wv.url().as_deref() != Some(st.player_url.as_str())
                                {
                                    let _ = wv.load_url(&st.player_url);
                                }
                                view.video_webview = Some(wv);
                            }
                            Err(e) => {
                                view.video_webview_error = Some(e);
                            }
                        }
                        cx.notify();
                    });
                })
                .detach();
            }
        } else if let Some(wv) = &self.video_webview {
            wv.set_visible(false);
        }
    }

    pub fn prepare_preview_target(
        &mut self,
        raw: &str,
        label: Option<String>,
        cx: &mut Context<Self>,
    ) -> Option<String> {
        let active_cwd = self
            .state
            .active_transcript()
            .and_then(|t| t.cwd.as_deref())
            .map(std::path::PathBuf::from);
        let profile_home = hermes_host::hermes_home(Some(&self.state.active_profile));
        let mut base_dirs: Vec<&std::path::Path> = Vec::new();
        if let Some(ref cwd) = active_cwd {
            base_dirs.push(cwd.as_path());
        }
        base_dirs.push(self.state.workspace_root.as_path());
        base_dirs.push(profile_home.as_path());

        match hermes_host::resolve_preview_target(raw, &base_dirs) {
            Ok(hermes_host::ResolvedPreviewTarget::Url(u)) => {
                let tab_label = label.unwrap_or_else(|| preview_label_for_url(&u));
                self.state.upsert_preview_tab(crate::state::PreviewTabItem {
                    id: u.clone(),
                    label: tab_label,
                    display_url: u.clone(),
                    target_url: Some(u.clone()),
                    html: None,
                    local_path: None,
                });
                self.state.preview_error = None;
                self.preview_url_input
                    .update(cx, |i, cx| i.set_text(u.clone(), cx));
                Some(u)
            }
            Ok(hermes_host::ResolvedPreviewTarget::LocalFile(path)) => {
                let srv = match hermes_host::LocalMediaServer::global() {
                    Ok(s) => s,
                    Err(e) => {
                        self.state.preview_error = Some(e);
                        return None;
                    }
                };
                match srv.register_local_preview_file(&path) {
                    Ok(loopback_url) => {
                        let fname = path
                            .file_name()
                            .and_then(|n| n.to_str())
                            .map(ToString::to_string)
                            .unwrap_or_else(|| "preview".to_string());
                        let disp = path.display().to_string();
                        self.state.upsert_preview_tab(crate::state::PreviewTabItem {
                            id: disp.clone(),
                            label: label.unwrap_or(fname),
                            display_url: disp.clone(),
                            target_url: Some(loopback_url.clone()),
                            html: None,
                            local_path: Some(path),
                        });
                        self.state.preview_error = None;
                        self.preview_url_input
                            .update(cx, |i, cx| i.set_text(disp, cx));
                        Some(loopback_url)
                    }
                    Err(e) => {
                        self.state.preview_error = Some(e);
                        None
                    }
                }
            }
            Err(e) => {
                self.state.preview_error = Some(e);
                None
            }
        }
    }

    pub fn select_preview_tab(
        &mut self,
        idx: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.state.select_preview_tab(idx) else {
            return;
        };
        self.preview_url_input
            .update(cx, |i, cx| i.set_text(tab.display_url, cx));
        self.state.preview_error = None;
        if let Some(html) = tab.html {
            self.pending_preview_load = None;
            if let Some(wv) = &self.webview {
                let _ = wv.load_html(&html);
            } else {
                self.pending_preview_html = Some(html);
            }
        } else if let Some(url) = tab.target_url {
            self.pending_preview_html = None;
            if let Some(wv) = &self.webview {
                match wv.load_url(&url) {
                    Ok(()) => self.state.preview_error = None,
                    Err(e) => self.state.preview_error = Some(e),
                }
            } else {
                self.pending_preview_load = Some(url);
            }
        }
        self.sync_preview_webview(window, cx);
        cx.notify();
    }

    pub fn close_preview_tab(
        &mut self,
        idx: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self.state.close_preview_tab(idx) {
            Some(next_tab) => {
                self.preview_url_input
                    .update(cx, |i, cx| i.set_text(next_tab.display_url, cx));
                if let Some(html) = next_tab.html {
                    self.pending_preview_load = None;
                    if let Some(wv) = &self.webview {
                        let _ = wv.load_html(&html);
                    } else {
                        self.pending_preview_html = Some(html);
                    }
                } else if let Some(url) = next_tab.target_url {
                    self.pending_preview_html = None;
                    if let Some(wv) = &self.webview {
                        let _ = wv.load_url(&url);
                    } else {
                        self.pending_preview_load = Some(url);
                    }
                }
            }
            None => {
                self.pending_preview_html = None;
                self.pending_preview_load = None;
                self.preview_url_input
                    .update(cx, |i, cx| i.set_text(String::new(), cx));
                self.state.right_open = false;
                if let Some(wv) = &self.webview {
                    wv.set_visible(false);
                }
            }
        }
        self.sync_preview_webview(window, cx);
        cx.notify();
    }

    pub fn open_image_lightbox(
        &mut self,
        source: gpui::ImageSource,
        label: String,
        local_path: Option<std::path::PathBuf>,
        remote_url: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.state.image_lightbox = Some(crate::state::ImageLightboxState {
            source,
            label,
            local_path,
            remote_url,
            zoom: 0.0,
        });
        self.open_overlay(ActiveOverlay::ImageLightbox, window, cx);
    }

    pub fn open_video_player(
        &mut self,
        label: String,
        local_path: Option<std::path::PathBuf>,
        remote_url: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let srv = match hermes_host::LocalMediaServer::global() {
            Ok(s) => s,
            Err(_) => {
                if let Some(ref p) = local_path {
                    let _ = hermes_host::open_local_file(p);
                } else if let Some(ref u) = remote_url {
                    let _ = hermes_host::open_external_url(u);
                }
                return;
            }
        };
        let is_audio = local_path
            .as_ref()
            .is_some_and(|p| hermes_host::is_audio_ext(&p.to_string_lossy()))
            || remote_url
                .as_ref()
                .is_some_and(|u| hermes_host::is_audio_ext(u));
        let reg = if let Some(ref p) = local_path {
            if is_audio {
                srv.register_local_audio(p)
            } else {
                srv.register_local_video(p)
            }
        } else if let Some(ref u) = remote_url {
            if is_audio {
                srv.register_remote_audio(u)
            } else {
                srv.register_remote_video(u)
            }
        } else {
            return;
        };
        let Ok(mut player_url) = reg else {
            if let Some(ref p) = local_path {
                let _ = hermes_host::open_local_file(p);
            } else if let Some(ref u) = remote_url {
                let _ = hermes_host::open_external_url(u);
            }
            return;
        };
        if is_audio {
            let accent = self.state.palette.surface_brand;
            let hex = format!(
                "{:02x}{:02x}{:02x}",
                (accent.color.red.clamp(0.0, 1.0) * 255.0).round() as u8,
                (accent.color.green.clamp(0.0, 1.0) * 255.0).round() as u8,
                (accent.color.blue.clamp(0.0, 1.0) * 255.0).round() as u8,
            );
            player_url = format!(
                "{player_url}?vibe={}&accent={hex}",
                self.state.prefs.audio_visualizer.slug()
            );
        }
        self.state.video_player = Some(crate::state::VideoPlayerState {
            label,
            player_url,
            local_path,
            remote_url,
            is_audio,
        });
        self.open_overlay(ActiveOverlay::VideoPlayer, window, cx);
    }

    pub fn set_audio_visualizer(
        &mut self,
        mode: crate::state::AudioVisualizerMode,
        cx: &mut Context<Self>,
    ) {
        self.state.prefs.audio_visualizer = mode;
        self.state.prefs.save();
        if self.state.video_player.as_ref().is_some_and(|v| v.is_audio)
            && let Some(wv) = &self.video_webview
        {
            let js = format!(
                "window.__tinkSetVibe && window.__tinkSetVibe('{}');",
                mode.slug()
            );
            let _ = wv.evaluate_script_with_callback(&js, |_| {});
        }
        cx.notify();
    }

    fn try_handle_desktop_bridge_request(
        &mut self,
        req: hermes_gateway::InboundServerRequest,
    ) -> Option<hermes_gateway::InboundServerRequest> {
        let params = match &req.kind {
            hermes_protocol::ServerRequestKind::Other { params, .. } => params.clone(),
            _ => return Some(req),
        };
        match req.method.as_str() {
            "terminal.read" => {
                let text = self.pty.snapshot_lines().join("\n");
                let chars: Vec<char> = text.chars().collect();
                let total = chars.len();
                let start = params
                    .get("start")
                    .and_then(serde_json::Value::as_u64)
                    .map(|n| n as usize)
                    .unwrap_or(0)
                    .min(total);
                let count = params
                    .get("count")
                    .and_then(serde_json::Value::as_u64)
                    .map(|n| n as usize)
                    .unwrap_or(24_000)
                    .clamp(1, 24_000);
                let end = start.saturating_add(count).min(total);
                let slice: String = chars[start..end].iter().collect();
                let payload = serde_json::json!({
                    "start": start,
                    "end": end,
                    "total_chars": total,
                    "text": slice,
                });
                let _ = req.handle.respond(serde_json::json!({
                    "value": serde_json::to_string(&payload).unwrap_or_default()
                }));
                None
            }
            "preview.read" => {
                self.handle_preview_read_request(req, params);
                None
            }
            "preview.act" => {
                self.handle_preview_act_request(req, params);
                None
            }
            "theme.apply" => {
                if let Some(mode) = params.get("mode").and_then(serde_json::Value::as_str) {
                    match mode {
                        "light" => self.state.set_theme_mode(hermes_theme::ThemeMode::Light),
                        "dark" => self.state.set_theme_mode(hermes_theme::ThemeMode::Dark),
                        _ => {}
                    }
                }
                if let Some(accent) = params.get("accent").and_then(serde_json::Value::as_str) {
                    let norm = accent.trim().to_ascii_lowercase();
                    let mapped = match norm.as_str() {
                        "blue" => Some(hermes_theme::PortalAccent::Blue),
                        "violet" | "purple" => Some(hermes_theme::PortalAccent::Violet),
                        "pink" | "rose" => Some(hermes_theme::PortalAccent::Pink),
                        "red" => Some(hermes_theme::PortalAccent::Red),
                        "orange" | "amber" => Some(hermes_theme::PortalAccent::Orange),
                        "yellow" => Some(hermes_theme::PortalAccent::Yellow),
                        "green" | "emerald" => Some(hermes_theme::PortalAccent::Green),
                        "cyan" | "teal" => Some(hermes_theme::PortalAccent::Cyan),
                        _ => None,
                    };
                    if let Some(a) = mapped {
                        self.state.set_accent(a);
                    }
                }
                let _ = req.handle.respond(serde_json::json!({
                    "value": serde_json::to_string(&serde_json::json!({ "success": true })).unwrap_or_default()
                }));
                None
            }
            "window.read" => {
                let payload = serde_json::json!({
                    "page": self.state.active_page.label(),
                    "profile": self.state.active_profile,
                    "session_id": self.state.active_session_id(),
                    "tabs": self.state.tabs.len(),
                    "sidebar_open": self.state.sidebar_open,
                    "right_open": self.state.right_open,
                    "right_tab": self.state.right_tab.label(),
                    "theme": format!("{:?}", self.state.prefs.mode).to_ascii_lowercase(),
                    "accent": format!("{:?}", self.state.prefs.accent).to_ascii_lowercase(),
                });
                let _ = req.handle.respond(serde_json::json!({
                    "value": serde_json::to_string(&payload).unwrap_or_default()
                }));
                None
            }
            "tour" => {
                let payload = serde_json::json!({
                    "completed": true,
                    "supported": false,
                    "note": "Interactive tour acknowledged in Tinklight."
                });
                let _ = req.handle.respond(serde_json::json!({
                    "value": serde_json::to_string(&payload).unwrap_or_default()
                }));
                None
            }
            _ => Some(req),
        }
    }

    fn handle_preview_read_request(
        &mut self,
        req: hermes_gateway::InboundServerRequest,
        params: serde_json::Value,
    ) {
        let Some(wv) = &self.webview else {
            if self.pending_preview_load.is_some()
                || self.pending_preview_html.is_some()
                || self.webview_creating
            {
                self.pending_preview_requests.push(req);
            } else {
                let _ = req.handle.respond(serde_json::json!({ "value": "" }));
            }
            return;
        };
        let start = params
            .get("start")
            .and_then(serde_json::Value::as_u64)
            .map(|n| n as usize);
        let count = params
            .get("count")
            .and_then(serde_json::Value::as_u64)
            .map(|n| n as usize);
        let handle = req.handle.clone();
        if let Err(e) = wv.evaluate_script_with_callback(
            hermes_host::build_preview_read_script(),
            move |raw| {
                let val = hermes_host::parse_webview_eval_json(&raw);
                let windowed = hermes_host::slice_preview_read_result(val, start, count);
                let _ = handle.respond(serde_json::json!({
                    "value": serde_json::to_string(&windowed).unwrap_or_default()
                }));
            },
        ) {
            let err = serde_json::json!({ "success": false, "error": e });
            let _ = req.handle.respond(serde_json::json!({
                "value": serde_json::to_string(&err).unwrap_or_default()
            }));
        }
    }

    pub fn active_preview_tab_id(&self) -> Option<String> {
        self.state
            .active_preview_tab
            .and_then(|i| self.state.preview_tabs.get(i))
            .map(|t| t.id.clone())
    }

    pub fn current_preview_url(&self) -> String {
        self.webview
            .as_ref()
            .and_then(|wv| wv.url())
            .filter(|u| !u.trim().is_empty())
            .unwrap_or_else(|| self.state.preview_url.clone())
    }

    fn handle_preview_vault_request(
        &mut self,
        req: hermes_gateway::InboundServerRequest,
        params: serde_json::Value,
    ) {
        use crate::preview_vault::{
            PREVIEW_VAULT_CHANGED, PREVIEW_VAULT_NOT_SHOWN_CODE, PREVIEW_VAULT_NO_PAGE,
            PREVIEW_VAULT_PAGE_FAILED, PreviewDocRef, PreviewVaultScope, VaultEvalCheck,
        };
        use std::sync::atomic::Ordering;
        use std::time::Instant;

        let req_session_id = params
            .get("session_id")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        let scope = PreviewVaultScope {
            connection_id: Some(self.state.connection_id.clone()),
            profile: self.state.active_profile.clone(),
            session_id: req_session_id.clone(),
        };
        let vault = params.get("vault").and_then(serde_json::Value::as_object);
        let operation = vault
            .and_then(|v| v.get("operation"))
            .and_then(serde_json::Value::as_str)
            .unwrap_or("");

        let reply_json = |h: &hermes_gateway::ServerRequestHandle, payload: serde_json::Value| {
            let _ = h.respond(serde_json::json!({
                "value": serde_json::to_string(&payload).unwrap_or_default()
            }));
        };

        match operation {
            "open" => {
                if !req_session_id.is_empty()
                    && self.state.active_session_id() != Some(req_session_id.as_str())
                {
                    let _ = req
                        .handle
                        .fail(PREVIEW_VAULT_NOT_SHOWN_CODE, "session not shown");
                    return;
                }
                let Some(wv) = &self.webview else {
                    if self.pending_preview_load.is_some()
                        || self.pending_preview_html.is_some()
                        || self.webview_creating
                    {
                        self.pending_preview_requests.push(req);
                    } else {
                        reply_json(
                            &req.handle,
                            serde_json::json!({
                                "success": false,
                                "error": PREVIEW_VAULT_NO_PAGE
                            }),
                        );
                    }
                    return;
                };
                let (inst, doc_gen, ready) = wv.document_token();
                if !ready {
                    reply_json(
                        &req.handle,
                        serde_json::json!({
                            "success": false,
                            "error": PREVIEW_VAULT_NO_PAGE
                        }),
                    );
                    return;
                }
                let target = self.preview_vault.open_agent(
                    scope,
                    PreviewDocRef {
                        webview_instance_id: inst,
                        doc_generation: doc_gen,
                        preview_tab_id: self.active_preview_tab_id(),
                    },
                    Instant::now(),
                );
                reply_json(
                    &req.handle,
                    serde_json::json!({
                        "success": true,
                        "target": target
                    }),
                );
            }
            "evaluate" => {
                let target = vault
                    .and_then(|v| v.get("target"))
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("");
                let expression = vault
                    .and_then(|v| v.get("expression"))
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("");
                if target.is_empty() || expression.is_empty() {
                    reply_json(
                        &req.handle,
                        serde_json::json!({
                            "success": false,
                            "error": PREVIEW_VAULT_PAGE_FAILED
                        }),
                    );
                    return;
                }
                let tab_id = self.active_preview_tab_id();
                let (live_doc, doc_ready) = match self.webview.as_ref() {
                    Some(wv) => {
                        let (inst, doc_gen, ready) = wv.document_token();
                        (
                            Some(PreviewDocRef {
                                webview_instance_id: inst,
                                doc_generation: doc_gen,
                                preview_tab_id: tab_id,
                            }),
                            ready,
                        )
                    }
                    None => (None, false),
                };
                let session_active = !req_session_id.is_empty()
                    && self.state.active_session_id() == Some(req_session_id.as_str());
                match self.preview_vault.check_evaluate(
                    target,
                    &scope,
                    live_doc.as_ref(),
                    doc_ready,
                    session_active,
                    Instant::now(),
                ) {
                    VaultEvalCheck::Decline => {
                        let _ = req.handle.fail(PREVIEW_VAULT_NOT_SHOWN_CODE, "not shown");
                    }
                    VaultEvalCheck::Changed => {
                        reply_json(
                            &req.handle,
                            serde_json::json!({
                                "success": false,
                                "error": PREVIEW_VAULT_CHANGED
                            }),
                        );
                    }
                    VaultEvalCheck::Proceed {
                        pinned_generation, ..
                    } => {
                        let Some(wv) = &self.webview else {
                            reply_json(
                                &req.handle,
                                serde_json::json!({
                                    "success": false,
                                    "error": PREVIEW_VAULT_CHANGED
                                }),
                            );
                            return;
                        };
                        let (_, gen_arc, ready_arc) = wv.document_handles();
                        let handle = req.handle.clone();
                        if wv
                            .evaluate_script_with_callback(expression, move |raw| {
                                let payload = if gen_arc.load(Ordering::Acquire)
                                    != pinned_generation
                                    || !ready_arc.load(Ordering::Acquire)
                                {
                                    serde_json::json!({
                                        "success": false,
                                        "error": PREVIEW_VAULT_CHANGED
                                    })
                                } else {
                                    match hermes_host::parse_webview_vault_eval_json(&raw) {
                                        Ok(val) => serde_json::json!({
                                            "success": true,
                                            "result": val
                                        }),
                                        Err(()) => serde_json::json!({
                                            "success": false,
                                            "error": PREVIEW_VAULT_PAGE_FAILED
                                        }),
                                    }
                                };
                                let _ = handle.respond(serde_json::json!({
                                    "value": serde_json::to_string(&payload).unwrap_or_default()
                                }));
                            })
                            .is_err()
                        {
                            reply_json(
                                &req.handle,
                                serde_json::json!({
                                    "success": false,
                                    "error": PREVIEW_VAULT_PAGE_FAILED
                                }),
                            );
                        }
                    }
                }
            }
            "close" => {
                let target = vault
                    .and_then(|v| v.get("target"))
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("");
                if self.preview_vault.close(target, &scope) {
                    reply_json(&req.handle, serde_json::json!({ "success": true }));
                } else {
                    let _ = req.handle.fail(PREVIEW_VAULT_NOT_SHOWN_CODE, "not shown");
                }
            }
            _ => {
                reply_json(
                    &req.handle,
                    serde_json::json!({
                        "success": false,
                        "error": PREVIEW_VAULT_PAGE_FAILED
                    }),
                );
            }
        }
    }

    pub fn open_preview_vault_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let live_url = self.current_preview_url();
        let Some(origin) = hermes_host::preview_page_origin(&live_url) else {
            return;
        };
        let next_seq = self.state.preview_vault_ui.request_seq.wrapping_add(1);
        let profile = self.state.active_profile.clone();
        self.state.preview_vault_ui = crate::state::PreviewVaultUiState {
            origin: origin.clone(),
            profile: profile.clone(),
            loading: true,
            logins: Vec::new(),
            locked_sources: Vec::new(),
            error: None,
            unlock_target: None,
            unlock_busy: false,
            unlock_error: None,
            request_seq: next_seq,
        };
        self.preview_vault_pw_input.update(cx, |i, cx| i.clear(cx));
        self.open_overlay(ActiveOverlay::PreviewVaultPicker, window, cx);
        let _ = self.cmd_tx.send(AppCommand::FetchPreviewVault {
            profile,
            origin,
            request_seq: next_seq,
        });
    }

    pub fn trigger_preview_vault_fill(
        &mut self,
        handle: String,
        label: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let profile = self.state.preview_vault_ui.profile.clone();
        self.close_overlay(window, cx);
        let Some(wv) = &self.webview else {
            self.state.preview_error =
                Some("Preview page is not ready — wait a moment and retry.".to_string());
            self.sync_preview_webview(window, cx);
            cx.notify();
            return;
        };
        let (inst, doc_gen, ready) = wv.document_token();
        if !ready {
            self.state.preview_error =
                Some("Preview page is still loading — wait a moment and retry.".to_string());
            self.sync_preview_webview(window, cx);
            cx.notify();
            return;
        }
        let target = self.preview_vault.open_user(
            crate::preview_vault::PreviewDocRef {
                webview_instance_id: inst,
                doc_generation: doc_gen,
                preview_tab_id: self.active_preview_tab_id(),
            },
            std::time::Instant::now(),
        );
        let _ = self.cmd_tx.send(AppCommand::VaultPreviewFill {
            profile,
            handle,
            target,
            label,
        });
    }

    pub fn start_preview_vault_unlock(
        &mut self,
        source: crate::preview_vault::PreviewVaultSource,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.preview_vault_pw_input.update(cx, |i, cx| i.clear(cx));
        self.state.preview_vault_ui.unlock_target = Some(source);
        self.state.preview_vault_ui.unlock_error = None;
        self.state.preview_vault_ui.unlock_busy = false;
        let fh = self.preview_vault_pw_input.read(cx).focus_handle.clone();
        window.focus(&fh, cx);
        cx.notify();
    }

    pub fn submit_preview_vault_unlock(&mut self, cx: &mut Context<Self>) {
        let password = self.preview_vault_pw_input.read(cx).text.clone();
        self.preview_vault_pw_input.update(cx, |i, cx| i.clear(cx));
        let Some(target) = self.state.preview_vault_ui.unlock_target.clone() else {
            return;
        };
        if password.is_empty() || self.state.preview_vault_ui.profile != self.state.active_profile {
            self.state.preview_vault_ui.unlock_target = None;
            cx.notify();
            return;
        }
        let next_seq = self.state.preview_vault_ui.request_seq.wrapping_add(1);
        self.state.preview_vault_ui.request_seq = next_seq;
        self.state.preview_vault_ui.unlock_busy = true;
        self.state.preview_vault_ui.unlock_error = None;
        let _ = self.cmd_tx.send(AppCommand::UnlockVaultSource {
            profile: self.state.preview_vault_ui.profile.clone(),
            name: target.name,
            password,
            display_name: target.display_name,
            origin: self.state.preview_vault_ui.origin.clone(),
            request_seq: next_seq,
        });
        cx.notify();
    }

    fn handle_preview_act_request(
        &mut self,
        req: hermes_gateway::InboundServerRequest,
        params: serde_json::Value,
    ) {
        let action = params
            .get("action")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        if action == "vault" {
            self.handle_preview_vault_request(req, params);
            return;
        }
        let Some(wv) = &self.webview else {
            if self.pending_preview_load.is_some()
                || self.pending_preview_html.is_some()
                || self.webview_creating
            {
                self.pending_preview_requests.push(req);
            } else {
                let msg = serde_json::json!({
                    "success": false,
                    "error": "No live page is open in the in-app browser — open one with open_preview first."
                });
                let _ = req.handle.respond(serde_json::json!({
                    "value": serde_json::to_string(&msg).unwrap_or_default()
                }));
            }
            return;
        };
        if action == "reload" {
            wv.reload();
            let msg = serde_json::json!({
                "success": true,
                "acted": "reloaded",
                "url": wv.url().unwrap_or_default(),
            });
            let _ = req.handle.respond(serde_json::json!({
                "value": serde_json::to_string(&msg).unwrap_or_default()
            }));
            return;
        }
        let script = match hermes_host::build_preview_act_script(&params) {
            Ok(s) => s,
            Err(e) => {
                let msg = serde_json::json!({ "success": false, "error": e });
                let _ = req.handle.respond(serde_json::json!({
                    "value": serde_json::to_string(&msg).unwrap_or_default()
                }));
                return;
            }
        };
        let handle = req.handle.clone();
        if let Err(e) = wv.evaluate_script_with_callback(&script, move |raw| {
            let val = hermes_host::parse_webview_eval_json(&raw);
            let _ = handle.respond(serde_json::json!({
                "value": serde_json::to_string(&val).unwrap_or_default()
            }));
        }) {
            let msg = serde_json::json!({ "success": false, "error": e });
            let _ = req.handle.respond(serde_json::json!({
                "value": serde_json::to_string(&msg).unwrap_or_default()
            }));
        }
    }

    pub fn load_preview_url(&mut self, raw: String, window: &mut Window, cx: &mut Context<Self>) {
        self.state.right_open = true;
        self.state.right_tab = RightPaneTab::Preview;
        self.state.remember_right_open_for_active();
        if let Some(resolved_url) = self.prepare_preview_target(&raw, None, cx) {
            self.pending_preview_html = None;
            if let Some(wv) = &self.webview {
                match wv.load_url(&resolved_url) {
                    Ok(()) => self.state.preview_error = None,
                    Err(e) => self.state.preview_error = Some(e),
                }
            } else {
                self.pending_preview_load = Some(resolved_url);
            }
        }
        self.sync_preview_webview(window, cx);
        cx.notify();
    }

    pub fn run_slash_command(&mut self, command: &str, cx: &mut Context<Self>) {
        if let Some(key) = self.state.active_key().cloned() {
            let _ = self.cmd_tx.send(AppCommand::SlashExec {
                profile: key.profile,
                session_id: key.session_id,
                command: command.to_string(),
            });
            cx.notify();
        }
    }

    pub fn load_more_sessions(&mut self, profile: &str, cx: &mut Context<Self>) {
        if let Some(limit) = self.state.expand_visible_sessions(profile, 20) {
            let _ = self.cmd_tx.send(AppCommand::LoadMoreSessions {
                profile: profile.to_string(),
                limit,
            });
        }
        cx.notify();
    }

    pub fn load_preview_artifact_demo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.preview_html_artifact(hermes_host::DEFAULT_ARTIFACT_HTML.to_string(), window, cx);
    }

    pub fn sign_in_remote_gateway(&mut self, conn: SavedConnection, cx: &mut Context<Self>) {
        self.state.conn_status_msg = Some(format!(
            "Opening browser to sign in to {}…",
            conn.label
        ));
        let _ = self.cmd_tx.send(AppCommand::SignInRemoteGateway { connection: conn });
        cx.notify();
    }

    pub fn sign_out_remote_gateway(&mut self, conn: SavedConnection, cx: &mut Context<Self>) {
        self.state.conn_status_msg = Some(format!("Signing out of {}…", conn.label));
        let _ = self.cmd_tx.send(AppCommand::SignOutRemoteGateway { connection: conn });
        cx.notify();
    }

    pub fn test_connection(&mut self, conn: SavedConnection, cx: &mut Context<Self>) {
        let token = if conn.kind == ConnectionKind::RemoteUrl {
            hermes_host::load_secret(&hermes_host::credential_target(&conn.id))
        } else {
            None
        };
        self.state.conn_testing_id = Some(conn.id.clone());
        let _ = self.cmd_tx.send(AppCommand::TestConnection {
            connection: conn,
            token,
        });
        cx.notify();
    }

    pub fn refresh_connections_page(&mut self, cx: &mut Context<Self>) {
        self.state.connection_registry.reload_shared();
        self.state.refresh_saved_token_flags();
        self.state.cloud_machines_loading = true;
        self.state.cloud_machines_error = None;
        let _ = self.cmd_tx.send(AppCommand::FetchCloudMachines);
        cx.notify();
    }

    pub fn begin_add_connection(
        &mut self,
        kind: crate::state::ConnEditorKind,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.state.conn_editor_open = true;
        self.state.conn_editor_kind = kind;
        self.state.conn_editor_edit_id = None;
        self.state.conn_editor_auth_mode = "oauth".to_string();
        self.state.conn_status_msg = None;
        self.conn_label_input.update(cx, |i, cx| i.clear(cx));
        self.conn_url_input.update(cx, |i, cx| i.clear(cx));
        self.conn_token_input.update(cx, |i, cx| i.clear(cx));
        self.ssh_label_input.update(cx, |i, cx| i.clear(cx));
        self.ssh_host_input.update(cx, |i, cx| i.clear(cx));
        self.ssh_user_input.update(cx, |i, cx| i.clear(cx));
        self.ssh_port_input.update(cx, |i, cx| i.clear(cx));
        self.ssh_key_input.update(cx, |i, cx| i.clear(cx));
        cx.notify();
    }

    pub fn begin_edit_connection(
        &mut self,
        conn: SavedConnection,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.state.conn_editor_open = true;
        self.state.conn_editor_edit_id = Some(conn.id.clone());
        self.state.conn_status_msg = None;
        match conn.kind {
            ConnectionKind::Ssh => {
                self.state.conn_editor_kind = crate::state::ConnEditorKind::Ssh;
                let lbl = conn.label.clone();
                let host = conn.ssh_host.clone().unwrap_or_default();
                let user = conn.ssh_user.clone().unwrap_or_default();
                let port = conn.ssh_port.map(|p| p.to_string()).unwrap_or_default();
                let key = conn.ssh_key_path.clone().unwrap_or_default();
                self.ssh_label_input.update(cx, |i, cx| i.set_text(lbl, cx));
                self.ssh_host_input.update(cx, |i, cx| i.set_text(host, cx));
                self.ssh_user_input.update(cx, |i, cx| i.set_text(user, cx));
                self.ssh_port_input.update(cx, |i, cx| i.set_text(port, cx));
                self.ssh_key_input.update(cx, |i, cx| i.set_text(key, cx));
            }
            ConnectionKind::RemoteUrl => {
                self.state.conn_editor_kind = crate::state::ConnEditorKind::RemoteUrl;
                self.state.conn_editor_auth_mode = conn
                    .auth_mode
                    .clone()
                    .unwrap_or_else(|| "token".to_string());
                let lbl = conn.label.clone();
                let url = conn
                    .api_origin
                    .clone()
                    .or(conn.ws_url.clone())
                    .unwrap_or_default();
                self.conn_label_input.update(cx, |i, cx| i.set_text(lbl, cx));
                self.conn_url_input.update(cx, |i, cx| i.set_text(url, cx));
                self.conn_token_input.update(cx, |i, cx| i.clear(cx));
            }
            ConnectionKind::Local => {}
        }
        cx.notify();
    }

    pub fn switch_connection(
        &mut self,
        conn: SavedConnection,
        token: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let resolved_token = token.or_else(|| {
            if conn.kind == ConnectionKind::RemoteUrl {
                hermes_host::load_secret(&hermes_host::credential_target(&conn.id))
            } else {
                None
            }
        });
        self.state.connection_registry.active_id = conn.id.clone();
        let _ = self.state.connection_registry.save();
        self.state.soft_rehome(conn.id.clone(), conn.label.clone());
        self.state.conn_status_msg = Some(format!("Switched to {}", conn.label));
        self.sync_transcript_list_len();
        let _ = self.cmd_tx.send(AppCommand::SwitchConnection {
            connection: conn,
            token: resolved_token,
        });
        cx.notify();
    }

    pub fn open_bot_model_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_overlay(ActiveOverlay::ModelPicker, window, cx);
        self.state.model_picker_for_bot = true;
        cx.notify();
    }

    pub fn open_overlay(
        &mut self,
        overlay: ActiveOverlay,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.chat_selection.borrow_mut().clear_selection();
        self.state.overlay = overlay;
        self.state.overlay_selected = 0;
        self.state.reasoning_menu_open = false;
        self.state.voice_engine_menu_open = false;
        self.state.model_picker_for_bot = false;
        let fh = match overlay {
            ActiveOverlay::CommandPalette => {
                self.palette_input.update(cx, |inp, cx| inp.clear(cx));
                Some(self.palette_input.read(cx).focus_handle.clone())
            }
            ActiveOverlay::ModelPicker => {
                self.model_input.update(cx, |inp, cx| inp.clear(cx));
                Some(self.model_input.read(cx).focus_handle.clone())
            }
            ActiveOverlay::SessionPicker => {
                self.session_picker_input.update(cx, |inp, cx| inp.clear(cx));
                self.state.session_search_results.clear();
                Some(self.session_picker_input.read(cx).focus_handle.clone())
            }
            ActiveOverlay::FindBar => Some(self.find_input.read(cx).focus_handle.clone()),
            ActiveOverlay::ImageLightbox
            | ActiveOverlay::VideoPlayer
            | ActiveOverlay::Shortcuts
            | ActiveOverlay::PreviewVaultPicker
            | ActiveOverlay::None => None,
        };
        if let Some(h) = fh {
            window.focus(&h, cx);
        }
        self.sync_preview_webview(window, cx);
        cx.notify();
    }

    pub fn close_overlay(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.state.overlay == ActiveOverlay::VideoPlayer
            && let Some(wv) = &self.video_webview
        {
            // Stop video & audio immediately on close.
            let _ = wv.load_url("about:blank");
            wv.set_visible(false);
        }
        if self.state.overlay == ActiveOverlay::PreviewVaultPicker {
            self.preview_vault_pw_input.update(cx, |i, cx| i.clear(cx));
            self.state.preview_vault_ui.unlock_target = None;
            self.state.preview_vault_ui.unlock_error = None;
            self.state.preview_vault_ui.unlock_busy = false;
        }
        self.state.image_lightbox = None;
        self.state.video_player = None;
        self.video_webview_error = None;
        self.state.overlay = ActiveOverlay::None;
        self.state.model_picker_for_bot = false;
        self.state.find_matches.clear();
        let fh = self.composer_input.read(cx).focus_handle.clone();
        window.focus(&fh, cx);
        self.sync_preview_webview(window, cx);
        cx.notify();
    }

    pub fn step_find_match(&mut self, delta: isize, cx: &mut Context<Self>) {
        let len = self.state.find_matches.len();
        if len == 0 {
            return;
        }
        let next = ((self.state.find_cursor as isize + delta).rem_euclid(len as isize)) as usize;
        self.state.find_cursor = next;
        let row = self.state.find_matches[next];
        self.transcript_scroll_anim.borrow_mut().cancel();
        self.transcript_list.scroll_to_reveal_item(row);
        cx.notify();
    }

    pub fn mark_copied(&mut self, key: String, cx: &mut Context<Self>) {
        self.state.copied_feedback = Some(key.clone());
        cx.notify();
        let bg = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            bg.timer(Duration::from_millis(1500)).await;
            let _ = this.update(cx, |view, cx| {
                if view.state.copied_feedback.as_deref() == Some(key.as_str()) {
                    view.state.copied_feedback = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn select_tab(&mut self, idx: usize, cx: &mut Context<Self>) {
        self.state.tab_context_menu = None;
        if idx < self.state.tabs.len() {
            let changed = self.state.active_tab != Some(idx);
            if changed {
                self.chat_selection.borrow_mut().clear_selection();
                self.save_active_draft(cx);
            }
            self.state.active_tab = Some(idx);
            let key = self.state.tabs[idx].key.clone();
            self.state.active_profile = key.profile.clone();
            self.state.active_page = ActivePage::Chat;
            if let Some(tr) = self.state.transcripts.get_mut(&key) {
                tr.unread = false;
            }
            if changed {
                self.load_active_draft(cx);
                self.state.restore_right_open_for_active();
            }
            self.sync_transcript_list_len();
            self.sync_connection_env_inputs(cx);
            self.maybe_reattach_running_visible_sessions();
            cx.notify();
        }
    }

    pub fn sync_connection_env_inputs(&mut self, cx: &mut Context<Self>) {
        let mut needed: Vec<(String, String, bool)> = Vec::new();
        if let Some(op) = self
            .state
            .active_transcript()
            .and_then(|tr| tr.pending_connection.as_ref())
            .filter(|c| !c.settled)
        {
            for t in &op.targets {
                for f in &t.required_env {
                    let key = format!("{}:{}:{}", op.op_id, t.name, f.name);
                    needed.push((key, f.default.clone(), f.secret));
                }
            }
        }
        let keep: std::collections::HashSet<&str> =
            needed.iter().map(|(k, _, _)| k.as_str()).collect();
        self.connection_env_inputs
            .retain(|k, _| keep.contains(k.as_str()));
        for (key, default_val, secret) in needed {
            self.connection_env_inputs.entry(key).or_insert_with(|| {
                cx.new(|cx| {
                    let mut inp = TextInput::new(cx, "Enter value…", false, secret);
                    if !default_val.is_empty() {
                        inp.set_text(default_val, cx);
                    }
                    inp
                })
            });
        }
    }

    pub fn respond_connection_target(
        &mut self,
        op_id: String,
        target_name: String,
        status: &str,
        env_field_names: Vec<String>,
        cx: &mut Context<Self>,
    ) {
        let Some(key) = self.state.active_key().cloned() else {
            return;
        };
        let mut entry = serde_json::json!({
            "name": target_name,
            "status": status,
        });
        if !env_field_names.is_empty() {
            let mut env_map = serde_json::Map::new();
            for fname in env_field_names {
                let inp_key = format!("{op_id}:{target_name}:{fname}");
                if let Some(ent) = self.connection_env_inputs.get(&inp_key) {
                    let val = ent.read(cx).text.clone();
                    if !val.is_empty() {
                        env_map.insert(fname, serde_json::Value::String(val));
                    }
                }
            }
            if !env_map.is_empty() {
                entry["env"] = serde_json::Value::Object(env_map);
            }
        }
        let _ = self.cmd_tx.send(AppCommand::RespondConnectionRequest {
            profile: key.profile,
            session_id: key.session_id,
            op_id,
            result: serde_json::json!({ "targets": [entry] }),
        });
        cx.notify();
    }

    pub fn skip_remaining_connection_targets(
        &mut self,
        op_id: String,
        payload: serde_json::Value,
        cx: &mut Context<Self>,
    ) {
        if let Some(key) = self.state.active_key().cloned() {
            let _ = self.cmd_tx.send(AppCommand::RespondConnectionRequest {
                profile: key.profile,
                session_id: key.session_id,
                op_id,
                result: payload,
            });
            cx.notify();
        }
    }

    pub fn continue_connection_op(&mut self, op_id: String, cx: &mut Context<Self>) {
        if let Some(key) = self.state.active_key().cloned() {
            let _ = self.cmd_tx.send(AppCommand::RespondConnectionRequest {
                profile: key.profile,
                session_id: key.session_id,
                op_id,
                result: serde_json::json!({ "settled_by": "continue" }),
            });
            cx.notify();
        }
    }

    pub fn reissue_connection_target(&mut self, name: String, cx: &mut Context<Self>) {
        if let Some(key) = self.state.active_key().cloned() {
            let _ = self.cmd_tx.send(AppCommand::ReissueConnectionTarget {
                profile: key.profile,
                session_id: key.session_id,
                name,
            });
            cx.notify();
        }
    }

    pub fn maybe_reattach_running_visible_sessions(&mut self) {
        let mut candidates = Vec::new();
        if let Some(ak) = self.state.active_key().cloned() {
            candidates.push(ak);
        }
        if let Some(sk) = self.state.split_session.clone() {
            candidates.push(sk);
        }
        let now = Instant::now();
        for key in candidates {
            let remote_working = matches!(
                self.state
                    .remote_session_status
                    .get(&key.session_id)
                    .map(String::as_str),
                Some("working" | "starting")
            );
            if !remote_working {
                continue;
            }
            let local_running = self
                .state
                .transcripts
                .get(&key)
                .is_some_and(|t| t.running);
            if local_running {
                continue;
            }
            let should_probe = self
                .last_auto_resume_probe
                .get(&key.session_id)
                .is_none_or(|t| now.duration_since(*t) >= Duration::from_secs(5));
            if should_probe {
                self.last_auto_resume_probe
                    .insert(key.session_id.clone(), now);
                let _ = self.cmd_tx.send(AppCommand::ResumeSession {
                    profile: key.profile,
                    session_id: key.session_id,
                });
            }
        }
    }

    pub fn open_kanban_task(&mut self, task_id: String, cx: &mut Context<Self>) {
        self.state.kanban_selected_task_id = Some(task_id.clone());
        self.state.kanban_task_detail = None;
        self.state.kanban_task_log = None;
        self.state.kanban_task_detail_error = None;
        self.state.kanban_task_detail_loading = true;
        self.state.kanban_detail_tab = crate::state::KanbanDetailTab::Comments;
        self.state.kanban_confirm_delete_task = None;
        let board = self.state.kanban_slug.clone();
        let _ = self
            .cmd_tx
            .send(AppCommand::FetchKanbanTaskDetail { board, task_id });
        cx.notify();
    }

    pub fn close_tab_at(&mut self, idx: usize, cx: &mut Context<Self>) {
        self.state.tab_context_menu = None;
        let prev_sid = self.state.active_session_id().map(ToString::to_string);
        self.save_active_draft(cx);
        self.state.close_tab(idx);
        if self.state.active_session_id() != prev_sid.as_deref() {
            self.load_active_draft(cx);
            self.state.restore_right_open_for_active();
        }
        self.sync_transcript_list_len();
        cx.notify();
    }

    pub fn close_other_tabs_at(&mut self, keep_idx: usize, cx: &mut Context<Self>) {
        let prev_sid = self.state.active_session_id().map(ToString::to_string);
        self.save_active_draft(cx);
        self.state.close_other_tabs(keep_idx);
        if self.state.active_session_id() != prev_sid.as_deref() {
            self.load_active_draft(cx);
            self.state.restore_right_open_for_active();
        }
        self.sync_transcript_list_len();
        cx.notify();
    }

    pub fn close_tabs_to_right_of(&mut self, keep_idx: usize, cx: &mut Context<Self>) {
        let prev_sid = self.state.active_session_id().map(ToString::to_string);
        self.save_active_draft(cx);
        self.state.close_tabs_to_right(keep_idx);
        if self.state.active_session_id() != prev_sid.as_deref() {
            self.load_active_draft(cx);
            self.state.restore_right_open_for_active();
        }
        self.sync_transcript_list_len();
        cx.notify();
    }

    pub fn close_all_tabs(&mut self, cx: &mut Context<Self>) {
        let prev_sid = self.state.active_session_id().map(ToString::to_string);
        self.save_active_draft(cx);
        self.state.close_all_tabs();
        if self.state.active_session_id() != prev_sid.as_deref() {
            self.load_active_draft(cx);
            self.state.restore_right_open_for_active();
        }
        self.sync_transcript_list_len();
        cx.notify();
    }

    pub fn branch_session_for(&mut self, profile: &str, session_id: &str, cx: &mut Context<Self>) {
        let key = SessionKey::new(self.state.connection_id.clone(), profile, session_id);
        let (revision, generation) = self
            .state
            .transcripts
            .get(&key)
            .map(|t| (t.revision, t.execution_generation))
            .unwrap_or((0, 0));
        let _ = self.cmd_tx.send(AppCommand::MutateBranch {
            profile: profile.to_string(),
            session_id: session_id.to_string(),
            through_message_id: None,
            title: None,
            revision,
            generation,
        });
        cx.notify();
    }

    pub fn toggle_session_unread(&mut self, profile: &str, session_id: &str, cx: &mut Context<Self>) {
        let next_unread = !self.state.is_session_unread(profile, session_id);
        let key = SessionKey::new(self.state.connection_id.clone(), profile, session_id);
        let revision = self
            .state
            .transcripts
            .get(&key)
            .map(|t| t.revision)
            .unwrap_or(0);
        self.state
            .set_session_unread_local(profile, session_id, next_unread);
        let _ = self.cmd_tx.send(AppCommand::SetSessionUnread {
            profile: profile.to_string(),
            session_id: session_id.to_string(),
            unread: next_unread,
            revision,
        });
        cx.notify();
    }

    pub fn open_session_in_new_tab(
        &mut self,
        profile: &str,
        session_id: &str,
        title: &str,
        cx: &mut Context<Self>,
    ) {
        self.state.active_page = ActivePage::Chat;
        self.state.active_profile = profile.to_string();
        let key = SessionKey::new(self.state.connection_id.clone(), profile, session_id);
        self.state.open_or_focus_tab(key, title.to_string());
        self.load_active_draft(cx);
        self.sync_transcript_list_len();
        self.resume_session(profile, session_id, cx);
    }

    pub fn copy_session_id(&mut self, session_id: &str, cx: &mut Context<Self>) {
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(session_id.to_string()));
        self.mark_copied(format!("sid-{session_id}"), cx);
    }

    pub fn open_session_in_terminal(
        &mut self,
        profile: &str,
        session_id: &str,
        cx: &mut Context<Self>,
    ) {
        let cwd = self.state.session_cwd(profile, session_id);
        let _ = self.cmd_tx.send(AppCommand::OpenSessionInTerminal {
            profile: profile.to_string(),
            session_id: session_id.to_string(),
            cwd,
        });
        cx.notify();
    }

    pub fn toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        self.state.sidebar_open = !self.state.sidebar_open;
        self.state.prefs.sidebar_open = self.state.sidebar_open;
        self.state.prefs.save();
        cx.notify();
    }

    pub fn remeasure_message_row(&mut self, msg_id: &str) {
        if let Some(idx) = self
            .state
            .active_transcript()
            .and_then(|t| t.messages.iter().position(|m| m.id == msg_id))
        {
            self.transcript_list.remeasure_items(idx..(idx + 1));
        }
        if let Some(sk) = self.state.split_session.clone()
            && let Some(idx) = self
                .state
                .transcripts
                .get(&sk)
                .and_then(|t| t.messages.iter().position(|m| m.id == msg_id))
        {
            self.split_transcript_list.remeasure_items(idx..(idx + 1));
        }
    }

    pub fn toggle_notice_expanded(&mut self, msg_id: &str, cx: &mut Context<Self>) {
        self.state.toggle_notice_expanded(msg_id);
        self.remeasure_message_row(msg_id);
        cx.notify();
    }

    pub fn toggle_thinking(&mut self, msg_id: &str, cx: &mut Context<Self>) {
        self.state.toggle_thinking(msg_id);
        self.remeasure_message_row(msg_id);
        cx.notify();
    }

    pub fn toggle_image_collapsed(&mut self, msg_id: &str, key: &str, cx: &mut Context<Self>) {
        self.state.toggle_image_collapsed(key);
        self.remeasure_message_row(msg_id);
        cx.notify();
    }

    pub fn open_session_ref(&mut self, raw_value: &str, cx: &mut Context<Self>) {
        let Some(sref) = crate::session_refs::parse_session_ref_value(raw_value) else {
            return;
        };
        let resolved = self.state.resolve_session_ref(&sref);
        let profile = resolved.profile;
        let session_id = resolved.session_id;
        self.state.active_page = ActivePage::Chat;
        self.state.active_profile = profile.clone();
        let key = SessionKey::new(
            self.state.connection_id.clone(),
            profile.clone(),
            session_id.clone(),
        );
        self.state.open_or_focus_tab(key, resolved.title);
        self.load_active_draft(cx);
        self.sync_transcript_list_len();
        let _ = self.cmd_tx.send(AppCommand::ResumeSession {
            profile,
            session_id,
        });
        cx.notify();
    }

    pub fn toggle_tool(&mut self, msg_id: &str, tool_idx: usize, cx: &mut Context<Self>) {
        self.state.toggle_tool(msg_id, tool_idx);
        self.remeasure_message_row(msg_id);
        cx.notify();
    }

    pub fn toggle_tools_group(&mut self, msg_id: &str, cx: &mut Context<Self>) {
        self.state.toggle_tools_group(msg_id);
        self.remeasure_message_row(msg_id);
        cx.notify();
    }

    pub fn smooth_scroll_transcript_to_end(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if self.state.prefs.smooth_animations {
            self.transcript_scroll_anim.borrow_mut().start_scroll_to_end();
        } else {
            self.transcript_list.set_follow_mode(FollowMode::Tail);
            self.transcript_list.scroll_to_end();
        }
        cx.notify();
    }

    pub fn toggle_select_message(
        &mut self,
        msg_id: String,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.state.selecting_message_id.as_deref() == Some(msg_id.as_str()) {
            self.state.selecting_message_id = None;
            let fh = self.composer_input.read(cx).focus_handle.clone();
            window.focus(&fh, cx);
        } else {
            self.state.selecting_message_id = Some(msg_id);
            self.select_msg_input
                .update(cx, |inp, cx| inp.set_text(text, cx));
            let fh = self.select_msg_input.read(cx).focus_handle.clone();
            window.focus(&fh, cx);
        }
        cx.notify();
    }

    pub fn prompt_attach_files(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Attach files".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                let _ = this.update(cx, |view, cx| {
                    for f in paths {
                        view.state
                            .attached_files
                            .push(crate::bridge::PendingAttachment::FilePath(
                                f.display().to_string(),
                            ));
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub fn prompt_avatar_image(&mut self, profile_name: String, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Choose bot avatar".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await
                && let Some(path) = paths.into_iter().next()
            {
                let ext = path
                    .extension()
                    .and_then(|s| s.to_str())
                    .map(str::to_ascii_lowercase)
                    .unwrap_or_default();
                let _ = this.update(cx, |view, cx| {
                    if matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp") {
                        let _ = view.cmd_tx.send(AppCommand::SetProfileAvatar {
                            name: profile_name,
                            path: Some(path.display().to_string()),
                        });
                    } else {
                        view.state.bot_status_msg = Some(
                            "Unsupported image format (use PNG, JPEG, or WebP).".to_string(),
                        );
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub fn prompt_upload_wallpaper(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Choose background image".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await
                && let Some(src) = paths.into_iter().next()
            {
                let res = hermes_host::import_custom_wallpaper(&src);
                let _ = this.update(cx, |view, cx| {
                    match res {
                        Ok(dst) => {
                            view.state.add_custom_wallpaper(dst.display().to_string());
                        }
                        Err(err) => {
                            view.state.ops_notice = Some(err);
                        }
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub fn prompt_workspace_folder(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Open workspace folder".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await
                && let Some(dir) = paths.into_iter().next()
            {
                let _ = this.update(cx, |view, cx| {
                    view.state.workspace_root = dir.clone();
                    view.state.fs_expanded.clear();
                    view.state.rebuild_fs_entries();
                    view.refresh_git_review(cx);
                    if let Some(key) = view.state.active_key().cloned() {
                        let _ = view.cmd_tx.send(AppCommand::MoveWorkspace {
                            profile: key.profile,
                            session_id: key.session_id,
                            cwd: dir.display().to_string(),
                        });
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub fn prompt_export_session(
        &mut self,
        profile: String,
        session_id: String,
        cx: &mut Context<Self>,
    ) {
        let dir = self.state.workspace_root.clone();
        let suggested = format!("hermes-session-{session_id}.json");
        let rx = cx.prompt_for_new_path(&dir, Some(&suggested));
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(dest))) = rx.await {
                let _ = this.update(cx, |view, cx| {
                    let _ = view.cmd_tx.send(AppCommand::ExportActiveSession {
                        profile,
                        session_id,
                        dest_path: dest.display().to_string(),
                    });
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub fn prompt_import_session(&mut self, profile: String, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Import session JSON".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await
                && let Some(src) = paths.into_iter().next()
            {
                let _ = this.update(cx, |view, cx| {
                    let _ = view.cmd_tx.send(AppCommand::ImportSessionFile {
                        profile,
                        source_path: src.display().to_string(),
                    });
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub fn toggle_mic_recording(&mut self, cx: &mut Context<Self>) {
        if let Some(rec) = self.audio_recorder.take() {
            self.state.voice_recording = false;
            self.state.voice_notice = Some("Transcribing…".to_string());
            let profile = self.state.active_profile.clone();
            let auto_send = self.state.voice_hands_free;
            let bg = cx.background_executor().clone();
            cx.spawn(async move |this, cx| {
                let res = bg.spawn(async move { rec.stop_and_encode_wav() }).await;
                let _ = this.update(cx, |view, cx| {
                    match res {
                        Ok(wav_bytes) => {
                            let _ = view.cmd_tx.send(AppCommand::TranscribeAudioWav {
                                profile,
                                wav_bytes,
                                auto_send,
                            });
                        }
                        Err(e) => {
                            view.state.voice_notice = Some(format!("Mic error: {e}"));
                        }
                    }
                    cx.notify();
                });
            })
            .detach();
        } else {
            match hermes_host::NativeAudioRecorder::start() {
                Ok(rec) => {
                    self.audio_recorder = Some(rec);
                    self.state.voice_recording = true;
                    self.state.voice_notice = Some("Recording… click Stop to transcribe.".to_string());
                    let _ = self.cmd_tx.send(AppCommand::SetVoiceSttLease {
                        profile: self.state.active_profile.clone(),
                        active: true,
                    });
                }
                Err(e) => {
                    self.state.voice_notice = Some(format!("Mic unavailable: {e}"));
                }
            }
        }
        cx.notify();
    }

    pub fn speak_message(&mut self, text: String, cx: &mut Context<Self>) {
        if text.trim().is_empty() {
            return;
        }
        self.state.voice_speaking = true;
        let _ = self.cmd_tx.send(AppCommand::SpeakText {
            profile: self.state.active_profile.clone(),
            text,
        });
        cx.notify();
    }

    pub fn stop_speaking(&mut self, cx: &mut Context<Self>) {
        self.state.voice_speaking = false;
        let _ = self.cmd_tx.send(AppCommand::StopAudioPlayback);
        cx.notify();
    }

    pub fn toggle_auto_speak(&mut self, cx: &mut Context<Self>) {
        let next = !self.state.voice_auto_speak;
        self.state.voice_auto_speak = next;
        let _ = self.cmd_tx.send(AppCommand::SetVoiceTtsLease {
            profile: self.state.active_profile.clone(),
            active: next,
        });
        cx.notify();
    }

    pub fn toggle_voice_engine_menu(&mut self, cx: &mut Context<Self>) {
        self.state.voice_engine_menu_open = !self.state.voice_engine_menu_open;
        if self.state.voice_engine_menu_open {
            self.state.reasoning_menu_open = false;
            self.state.context_popover_open = false;
            let _ = self.cmd_tx.send(AppCommand::FetchVoiceStatus {
                profile: self.state.active_profile.clone(),
            });
        }
        cx.notify();
    }

    pub fn select_voice_engine_mode(&mut self, mode: &str, cx: &mut Context<Self>) {
        self.state.voice_engine_menu_open = false;
        self.state.voice_call_engine = mode.to_string();
        let _ = self.cmd_tx.send(AppCommand::SetVoiceChatMode {
            profile: self.state.active_profile.clone(),
            mode: mode.to_string(),
        });
        cx.notify();
    }

    pub fn start_voice_call(&mut self, cx: &mut Context<Self>) {
        if self.audio_recorder.is_some() {
            self.audio_recorder.take();
            self.state.voice_recording = false;
        }
        let (_, resolved, _) =
            crate::voice_page::resolve_voice_chat_summary(self.state.voice_live_status.as_ref());
        self.state.voice_call_active = true;
        self.state.live_voice_active = true;
        self.state.voice_call_muted = false;
        self.state.voice_call_engine = resolved.clone();
        self.state.voice_engine_menu_open = false;
        self.state.voice_call_caption.clear();
        self.state.gpt_live_delegation_id = None;

        if resolved == "gpt-live" {
            self.state.voice_call_is_gpt_live = true;
            self.state.voice_call_phase = crate::state::VoiceCallPhase::Connecting;
            self.state.voice_notice = Some("Connecting to GPT-Live (pure Rust)…".to_string());
            let history = self
                .state
                .active_transcript()
                .map(|tr| crate::voice_page::build_gpt_live_history(&tr.messages))
                .unwrap_or_default();
            let _ = self.cmd_tx.send(AppCommand::StartGptLive {
                profile: self.state.active_profile.clone(),
                history,
            });
            cx.notify();
            return;
        }

        self.state.voice_call_is_gpt_live = false;
        self.state.voice_notice = Some(if resolved != "chained" && resolved != "auto" {
            let label = crate::voice_page::voice_mode_display_label(&resolved);
            format!(
                "Voice Chat active (running Chained STT→TTS for {label})"
            )
        } else {
            "Voice Chat active — speak naturally.".to_string()
        });
        let profile = self.state.active_profile.clone();
        let _ = self.cmd_tx.send(AppCommand::SetVoiceSttLease {
            profile: profile.clone(),
            active: true,
        });
        let _ = self.cmd_tx.send(AppCommand::SetVoiceTtsLease {
            profile,
            active: true,
        });
        self.begin_voice_call_listening(cx);
    }

    pub fn begin_voice_call_listening(&mut self, cx: &mut Context<Self>) {
        if !self.state.voice_call_active
            || self.state.voice_call_muted
            || self.state.voice_speaking
        {
            return;
        }
        if self.audio_recorder.is_some() {
            self.audio_recorder.take();
        }
        match hermes_host::NativeAudioRecorder::start_with_vad() {
            Ok(rec) => {
                self.audio_recorder = Some(rec);
                self.state.voice_recording = true;
                self.state.voice_call_phase = crate::state::VoiceCallPhase::Listening;
                self.state.voice_call_level = 0.0;
                cx.spawn(async move |this, cx| {
                    loop {
                        cx.background_executor()
                            .timer(std::time::Duration::from_millis(100))
                            .await;
                        let keep_going = this
                            .update(cx, |view, cx| {
                                if !view.state.voice_call_active
                                    || view.state.voice_call_phase
                                        != crate::state::VoiceCallPhase::Listening
                                {
                                    return false;
                                }
                                let Some(rec) = view.audio_recorder.as_ref() else {
                                    return false;
                                };
                                view.state.voice_call_level = rec.current_level();
                                let fired = rec.vad_triggered();
                                if fired {
                                    view.finish_voice_call_utterance(cx);
                                    return false;
                                }
                                cx.notify();
                                true
                            })
                            .unwrap_or(false);
                        if !keep_going {
                            break;
                        }
                    }
                })
                .detach();
            }
            Err(e) => {
                self.state.voice_notice = Some(format!("Mic unavailable: {e}"));
                self.stop_voice_call(cx);
                return;
            }
        }
        cx.notify();
    }

    pub fn finish_voice_call_utterance(&mut self, cx: &mut Context<Self>) {
        let Some(rec) = self.audio_recorder.take() else {
            return;
        };
        self.state.voice_recording = false;
        self.state.voice_call_level = 0.0;
        self.state.voice_call_phase = crate::state::VoiceCallPhase::Transcribing;
        let profile = self.state.active_profile.clone();
        let bg = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let res = bg.spawn(async move { rec.stop_and_encode_wav() }).await;
            let _ = this.update(cx, |view, cx| {
                if !view.state.voice_call_active {
                    return;
                }
                match res {
                    Ok(wav_bytes) => {
                        let _ = view.cmd_tx.send(AppCommand::TranscribeAudioWav {
                            profile,
                            wav_bytes,
                            auto_send: true,
                        });
                    }
                    Err(e) => {
                        view.state.voice_notice = Some(format!("Mic error: {e}"));
                        if !view.state.voice_call_muted {
                            view.begin_voice_call_listening(cx);
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn toggle_voice_call_mute(&mut self, cx: &mut Context<Self>) {
        if !self.state.voice_call_active {
            return;
        }
        let next_muted = !self.state.voice_call_muted;
        self.state.voice_call_muted = next_muted;
        if self.state.voice_call_is_gpt_live {
            let _ = self.cmd_tx.send(AppCommand::GptLiveSetMuted { muted: next_muted });
            self.state.voice_call_phase = if next_muted {
                crate::state::VoiceCallPhase::Muted
            } else {
                crate::state::VoiceCallPhase::Listening
            };
            if next_muted {
                self.state.voice_call_level = 0.0;
            }
            cx.notify();
            return;
        }
        if next_muted {
            self.audio_recorder.take();
            self.state.voice_recording = false;
            self.state.voice_call_level = 0.0;
            self.state.voice_call_phase = crate::state::VoiceCallPhase::Muted;
        } else if matches!(
            self.state.voice_call_phase,
            crate::state::VoiceCallPhase::Muted | crate::state::VoiceCallPhase::Idle
        ) {
            self.begin_voice_call_listening(cx);
            return;
        }
        cx.notify();
    }

    pub fn skip_voice_call_speech(&mut self, cx: &mut Context<Self>) {
        if self.state.voice_call_is_gpt_live {
            let _ = self.cmd_tx.send(AppCommand::GptLiveSkipSpeech);
            if !self.state.voice_call_muted {
                self.state.voice_call_phase = crate::state::VoiceCallPhase::Listening;
            }
            cx.notify();
            return;
        }
        self.stop_speaking(cx);
        if self.state.voice_call_active && !self.state.voice_call_muted {
            self.begin_voice_call_listening(cx);
        }
    }

    pub fn stop_voice_call(&mut self, cx: &mut Context<Self>) {
        self.audio_recorder.take();
        if self.state.voice_call_is_gpt_live {
            let _ = self.cmd_tx.send(AppCommand::StopGptLive);
        } else {
            let profile = self.state.active_profile.clone();
            let _ = self.cmd_tx.send(AppCommand::StopAudioPlayback);
            let _ = self.cmd_tx.send(AppCommand::SetVoiceSttLease {
                profile: profile.clone(),
                active: false,
            });
            let _ = self.cmd_tx.send(AppCommand::SetVoiceTtsLease {
                profile,
                active: false,
            });
        }
        self.state.voice_recording = false;
        self.state.voice_speaking = false;
        self.state.voice_call_active = false;
        self.state.voice_call_is_gpt_live = false;
        self.state.live_voice_active = false;
        self.state.voice_call_muted = false;
        self.state.gpt_live_delegation_id = None;
        self.state.voice_call_caption.clear();
        self.state.voice_call_phase = crate::state::VoiceCallPhase::Idle;
        self.state.voice_call_level = 0.0;
        self.state.voice_notice = Some("Voice Chat ended.".to_string());
        cx.notify();
    }

    pub fn open_remote_file(&mut self, path: String, label: String, cx: &mut Context<Self>) {
        let _ = self.cmd_tx.send(AppCommand::OpenRemoteFile { path, label });
        cx.notify();
    }

    pub fn queue_remote_images_for_text(&mut self, text: &str) {
        let is_remote = self.state.connection_id != "local";
        for url in extract_remote_image_refs(text, is_remote) {
            if self.state.remote_images.contains_key(&url)
                || !self.state.remote_images_requested.insert(url.clone())
            {
                continue;
            }
            let _ = self.cmd_tx.send(AppCommand::FetchRemoteImage { url });
        }
    }

    /// Strict canonical Bot Chat invariant (`apps/desktop/src/AGENTS.md`):
    /// always resolve `(profile, "Bot Chat")` server-side, never via stored session-id pin.
    pub fn open_profile(&mut self, profile: &str, cx: &mut Context<Self>) {
        self.state.active_profile = profile.to_string();
        self.state.active_page = ActivePage::Chat;
        self.ensure_spinner_running(cx);
        let _ = self.cmd_tx.send(AppCommand::OpenCanonicalBotChat {
            profile: profile.to_string(),
        });
        let needs_refresh = self
            .state
            .sessions_by_profile
            .get(profile)
            .is_none_or(Vec::is_empty);
        if needs_refresh {
            let _ = self.cmd_tx.send(AppCommand::RefreshSessions {
                profile: profile.to_string(),
            });
        }
        cx.notify();
    }

    pub fn create_session(&mut self, profile: &str, cx: &mut Context<Self>) {
        let _ = self.cmd_tx.send(AppCommand::CreateSession {
            profile: profile.to_string(),
            initial_prompt: None,
            attachments: Vec::new(),
            reply_to: None,
            project_id: None,
            cwd: None,
        });
        cx.notify();
    }

    pub fn create_session_in_project(
        &mut self,
        profile: &str,
        project_id: &str,
        cwd: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.state.project_context_menu = None;
        let _ = self.cmd_tx.send(AppCommand::CreateSession {
            profile: profile.to_string(),
            initial_prompt: None,
            attachments: Vec::new(),
            reply_to: None,
            project_id: Some(project_id.to_string()),
            cwd,
        });
        cx.notify();
    }

    pub fn assign_session_project(
        &mut self,
        profile: &str,
        session_id: &str,
        membership: hermes_protocol::ProjectMembershipEdit,
        cx: &mut Context<Self>,
    ) {
        self.state.move_to_project_session = None;
        self.state.context_menu_session = None;
        self.state.tab_context_menu = None;
        let key = SessionKey::new(self.state.connection_id.clone(), profile, session_id);
        let revision = self
            .state
            .transcripts
            .get(&key)
            .map(|t| t.revision)
            .unwrap_or(0);
        self.state
            .apply_local_session_project(profile, session_id, &membership);
        let _ = self.cmd_tx.send(AppCommand::SetSessionProject {
            profile: profile.to_string(),
            session_id: session_id.to_string(),
            membership,
            revision,
        });
        cx.notify();
    }

    pub fn open_move_to_project_modal(
        &mut self,
        profile: String,
        session_id: String,
        cx: &mut Context<Self>,
    ) {
        self.state.context_menu_session = None;
        self.state.tab_context_menu = None;
        self.state.project_context_menu = None;
        self.state.move_to_project_session = Some((profile.clone(), session_id));
        if !self.state.projects_by_profile.contains_key(&profile) {
            let _ = self.cmd_tx.send(AppCommand::RefreshProjects { profile });
        }
        cx.notify();
    }

    pub fn open_create_project_modal(
        &mut self,
        profile: String,
        assign_session: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.state.context_menu_session = None;
        self.state.tab_context_menu = None;
        self.state.project_context_menu = None;
        self.state.move_to_project_session = None;
        self.state.renaming_project = None;
        self.state.create_project_modal = Some(crate::state::CreateProjectModalState {
            profile,
            assign_session,
            folder_path: None,
        });
        self.project_name_input
            .update(cx, |i, cx| i.set_text(String::new(), cx));
        let fh = self.project_name_input.read(cx).focus_handle.clone();
        window.focus(&fh, cx);
        cx.notify();
    }

    pub fn pick_create_project_folder(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Choose project folder".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await
                && let Some(dir) = paths.into_iter().next()
            {
                let _ = this.update(cx, |view, cx| {
                    if let Some(m) = view.state.create_project_modal.as_mut() {
                        m.folder_path = Some(dir.display().to_string());
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub fn commit_create_project(&mut self, cx: &mut Context<Self>) {
        let Some(modal) = self.state.create_project_modal.take() else {
            return;
        };
        let name = self.project_name_input.read(cx).text.trim().to_string();
        if name.is_empty() {
            cx.notify();
            return;
        }
        let _ = self.cmd_tx.send(AppCommand::CreateProject {
            profile: modal.profile,
            name,
            primary_path: modal.folder_path,
            assign_session: modal.assign_session,
        });
        self.project_name_input.update(cx, |i, cx| i.clear(cx));
        cx.notify();
    }

    pub fn cancel_create_project(&mut self, cx: &mut Context<Self>) {
        self.state.create_project_modal = None;
        self.project_name_input.update(cx, |i, cx| i.clear(cx));
        cx.notify();
    }

    pub fn begin_rename_project(
        &mut self,
        profile: String,
        project_id: String,
        current_name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.state.project_context_menu = None;
        self.state.create_project_modal = None;
        self.state.renaming_project = Some((profile, project_id));
        self.project_name_input
            .update(cx, |i, cx| i.set_text(current_name, cx));
        let fh = self.project_name_input.read(cx).focus_handle.clone();
        window.focus(&fh, cx);
        cx.notify();
    }

    pub fn commit_rename_project(&mut self, cx: &mut Context<Self>) {
        let Some((profile, project_id)) = self.state.renaming_project.take() else {
            return;
        };
        let name = self.project_name_input.read(cx).text.trim().to_string();
        if !name.is_empty() {
            let _ = self.cmd_tx.send(AppCommand::RenameProject {
                profile,
                project_id,
                name,
            });
        }
        self.project_name_input.update(cx, |i, cx| i.clear(cx));
        cx.notify();
    }

    pub fn cancel_rename_project(&mut self, cx: &mut Context<Self>) {
        self.state.renaming_project = None;
        self.project_name_input.update(cx, |i, cx| i.clear(cx));
        cx.notify();
    }

    pub fn delete_project(&mut self, profile: &str, project_id: &str, cx: &mut Context<Self>) {
        self.state.project_context_menu = None;
        self.state.confirm_delete_project = None;
        let _ = self.cmd_tx.send(AppCommand::DeleteProject {
            profile: profile.to_string(),
            project_id: project_id.to_string(),
        });
        cx.notify();
    }

    pub fn prompt_add_project_folder(
        &mut self,
        profile: String,
        project_id: String,
        cx: &mut Context<Self>,
    ) {
        self.state.project_context_menu = None;
        let rx = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Add folder to project".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await
                && let Some(dir) = paths.into_iter().next()
            {
                let _ = this.update(cx, |view, cx| {
                    let _ = view.cmd_tx.send(AppCommand::AddProjectFolder {
                        profile,
                        project_id,
                        path: dir.display().to_string(),
                    });
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub fn set_composer_dragging(&mut self, dragging: bool) {
        self.composer_dragging = dragging;
    }

    pub fn is_composer_dragging(&self) -> bool {
        self.composer_dragging
    }

    pub fn set_reply_quote(&mut self, msg_id: String, text: &str, cx: &mut Context<Self>) {
        let snippet: String = text.trim().chars().take(120).collect();
        self.state.reply_to = Some((msg_id, snippet));
        cx.notify();
    }

    pub fn branch_message(&mut self, through_message_id: Option<i64>, cx: &mut Context<Self>) {
        if let Some(key) = self.state.active_key().cloned() {
            let (revision, generation) = self
                .state
                .transcripts
                .get(&key)
                .map(|t| (t.revision, t.execution_generation))
                .unwrap_or((0, 0));
            let _ = self.cmd_tx.send(AppCommand::MutateBranch {
                profile: key.profile,
                session_id: key.session_id,
                through_message_id,
                title: None,
                revision,
                generation,
            });
            cx.notify();
        }
    }

    pub fn branch_session_with_title(&mut self, title: Option<String>, cx: &mut Context<Self>) {
        if let Some(key) = self.state.active_key().cloned() {
            let (revision, generation) = self
                .state
                .transcripts
                .get(&key)
                .map(|t| (t.revision, t.execution_generation))
                .unwrap_or((0, 0));
            let _ = self.cmd_tx.send(AppCommand::MutateBranch {
                profile: key.profile,
                session_id: key.session_id,
                through_message_id: None,
                title,
                revision,
                generation,
            });
            cx.notify();
        }
    }

    pub fn rewind_message(
        &mut self,
        target_message_id: i64,
        restore_text: String,
        cx: &mut Context<Self>,
    ) {
        if let Some(key) = self.state.active_key().cloned() {
            let (revision, generation) = self
                .state
                .transcripts
                .get(&key)
                .map(|t| (t.revision, t.execution_generation))
                .unwrap_or((0, 0));
            let _ = self.cmd_tx.send(AppCommand::MutateRewind {
                profile: key.profile,
                session_id: key.session_id,
                target_message_id,
                restore_text,
                revision,
                generation,
            });
            cx.notify();
        }
    }

    pub fn toggle_reasoning_menu(&mut self, cx: &mut Context<Self>) {
        self.state.reasoning_menu_open = !self.state.reasoning_menu_open;
        cx.notify();
    }

    pub fn set_reasoning_effort(
        &mut self,
        effort: String,
        close_menu: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(key) = self.state.active_key().cloned() else {
            return;
        };
        let (revision, generation) = {
            let tr = self.state.transcripts.entry(key.clone()).or_default();
            tr.reasoning_effort = Some(effort.clone());
            tr.reasoning_effort_wire = None;
            if crate::state::is_thinking_enabled(Some(&effort)) {
                tr.last_non_none_effort = Some(effort.clone());
            }
            (tr.revision, tr.execution_generation)
        };
        if close_menu {
            self.state.reasoning_menu_open = false;
        }
        let _ = self.cmd_tx.send(AppCommand::MutateReasoning {
            profile: key.profile,
            session_id: key.session_id,
            effort,
            revision,
            generation,
        });
        cx.notify();
    }

    pub fn toggle_thinking_enabled(&mut self, cx: &mut Context<Self>) {
        let Some(key) = self.state.active_key().cloned() else {
            return;
        };
        let (currently_on, restore) = self
            .state
            .transcripts
            .get(&key)
            .map(|tr| {
                (
                    crate::state::is_thinking_enabled(tr.reasoning_effort.as_deref()),
                    tr.last_non_none_effort
                        .clone()
                        .unwrap_or_else(|| "medium".to_string()),
                )
            })
            .unwrap_or((true, "medium".to_string()));
        let next = if currently_on {
            "none".to_string()
        } else {
            restore
        };
        self.set_reasoning_effort(next, false, cx);
    }

    pub fn toggle_show_thinking(&mut self, cx: &mut Context<Self>) {
        let next = !self.state.prefs.show_thinking;
        self.state.prefs.show_thinking = next;
        self.state.prefs.save();
        let _ = self.cmd_tx.send(AppCommand::SetShowThinking {
            profile: self.state.active_profile.clone(),
            session_id: self.state.active_session_id().map(ToString::to_string),
            show: next,
        });
        cx.notify();
    }

    pub fn compress_active_session(&mut self, cx: &mut Context<Self>) {
        self.compress_active_session_with_focus(None, cx);
    }

    pub fn ensure_bg_process_poller(&mut self, cx: &mut Context<Self>) {
        let has_running = self
            .state
            .active_transcript()
            .is_some_and(|t| t.bg_processes.iter().any(|p| p.is_running()));
        if self.bg_process_poller_running || !has_running {
            return;
        }
        self.bg_process_poller_running = true;
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_secs(4))
                    .await;
                let keep_going = this
                    .update(cx, |view, _cx| {
                        let Some(key) = view.state.active_key().cloned() else {
                            view.bg_process_poller_running = false;
                            return false;
                        };
                        let has_running = view
                            .state
                            .transcripts
                            .get(&key)
                            .is_some_and(|t| t.bg_processes.iter().any(|p| p.is_running()));
                        if !has_running {
                            view.bg_process_poller_running = false;
                            return false;
                        }
                        let _ = view.cmd_tx.send(AppCommand::FetchBgProcesses {
                            profile: key.profile,
                            session_id: key.session_id,
                        });
                        true
                    })
                    .unwrap_or(false);
                if !keep_going {
                    break;
                }
            }
        })
        .detach();
    }

    pub fn ensure_compress_ticker(&mut self, cx: &mut Context<Self>) {
        if self.compress_ticker_running || !self.state.has_any_compacting_session() {
            return;
        }
        self.compress_ticker_running = true;
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(1000))
                    .await;
                let keep_going = this
                    .update(cx, |view, cx| {
                        if !view.state.has_any_compacting_session() {
                            view.compress_ticker_running = false;
                            cx.notify();
                            return false;
                        }
                        cx.notify();
                        true
                    })
                    .unwrap_or(false);
                if !keep_going {
                    break;
                }
            }
        })
        .detach();
    }

    pub fn compress_active_session_with_focus(
        &mut self,
        focus: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if let Some(key) = self.state.active_key().cloned() {
            let (already_compacting, revision, generation) = {
                let tr = self.state.transcripts.entry(key.clone()).or_default();
                let busy = tr.compressing.is_some();
                if !busy {
                    tr.compressing = Some(crate::state::CompressingState::new(focus.clone()));
                }
                (busy, tr.revision, tr.execution_generation)
            };
            if already_compacting {
                if let Some(tr) = self.state.transcripts.get_mut(&key)
                    && let Some(c) = tr.compressing.as_mut()
                {
                    c.blocked_send_at = Some(Instant::now());
                }
                cx.notify();
                return;
            }
            self.ensure_compress_ticker(cx);
            let _ = self.cmd_tx.send(AppCommand::MutateCompress {
                profile: key.profile,
                session_id: key.session_id,
                focus,
                revision,
                generation,
            });
            cx.notify();
        }
    }

    pub fn steer_queued_prompt(&mut self, admission_id: String, cx: &mut Context<Self>) {
        if let Some(key) = self.state.active_key().cloned() {
            let text = self
                .state
                .transcripts
                .get(&key)
                .and_then(|tr| {
                    tr.queued_prompts
                        .iter()
                        .find(|q| q.admission_id == admission_id)
                        .map(|q| q.text.clone())
                });
            let _ = self.cmd_tx.send(AppCommand::SteerQueued {
                profile: key.profile,
                session_id: key.session_id,
                admission_id,
                text,
            });
            cx.notify();
        }
    }

    pub fn cancel_queued_prompt(&mut self, admission_id: String, cx: &mut Context<Self>) {
        if let Some(key) = self.state.active_key().cloned() {
            if let Some(tr) = self.state.transcripts.get_mut(&key) {
                tr.queued_prompts.retain(|q| q.admission_id != admission_id);
            }
            let _ = self.cmd_tx.send(AppCommand::CancelQueued {
                profile: key.profile,
                session_id: key.session_id,
                admission_id,
            });
            cx.notify();
        }
    }

    pub fn preview_html_artifact(
        &mut self,
        html: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.state.right_open = true;
        self.state.right_tab = RightPaneTab::Preview;
        self.state.remember_right_open_for_active();
        let art_id = self.state.next_preview_artifact_id();
        self.state.upsert_preview_tab(crate::state::PreviewTabItem {
            id: art_id,
            label: "HTML Artifact".to_string(),
            display_url: String::new(),
            target_url: None,
            html: Some(html.clone()),
            local_path: None,
        });
        self.preview_url_input
            .update(cx, |i, cx| i.set_text(String::new(), cx));
        self.pending_preview_load = None;
        if let Some(wv) = &self.webview {
            match wv.load_html(&html) {
                Ok(()) => self.state.preview_error = None,
                Err(e) => self.state.preview_error = Some(e),
            }
        } else {
            self.pending_preview_html = Some(html);
        }
        self.sync_preview_webview(window, cx);
        cx.notify();
    }

    pub fn resume_session(&mut self, profile: &str, session_id: &str, cx: &mut Context<Self>) {
        if self.state.is_session_unread(profile, session_id) {
            let key = SessionKey::new(self.state.connection_id.clone(), profile, session_id);
            let revision = self
                .state
                .transcripts
                .get(&key)
                .map(|t| t.revision)
                .unwrap_or(0);
            self.state
                .set_session_unread_local(profile, session_id, false);
            let _ = self.cmd_tx.send(AppCommand::SetSessionUnread {
                profile: profile.to_string(),
                session_id: session_id.to_string(),
                unread: false,
                revision,
            });
        }
        let _ = self.cmd_tx.send(AppCommand::ResumeSession {
            profile: profile.to_string(),
            session_id: session_id.to_string(),
        });
        cx.notify();
    }

    pub fn archive_session(&mut self, profile: &str, session_id: &str, cx: &mut Context<Self>) {
        let key = SessionKey::new(self.state.connection_id.clone(), profile, session_id);
        let (revision, generation) = self
            .state
            .transcripts
            .get(&key)
            .map(|t| (t.revision, t.execution_generation))
            .unwrap_or((0, 0));
        self.state.remove_session_locally(profile, session_id);
        self.sync_transcript_list_len();
        let _ = self.cmd_tx.send(AppCommand::ArchiveSession {
            profile: profile.to_string(),
            session_id: session_id.to_string(),
            revision,
            generation,
        });
        cx.notify();
    }

    pub fn delete_session(&mut self, profile: &str, session_id: &str, cx: &mut Context<Self>) {
        let key = SessionKey::new(self.state.connection_id.clone(), profile, session_id);
        let (revision, generation) = self
            .state
            .transcripts
            .get(&key)
            .map(|t| (t.revision, t.execution_generation))
            .unwrap_or((0, 0));
        self.state.remove_session_locally(profile, session_id);
        self.sync_transcript_list_len();
        let _ = self.cmd_tx.send(AppCommand::DeleteSession {
            profile: profile.to_string(),
            session_id: session_id.to_string(),
            revision,
            generation,
        });
        cx.notify();
    }

    pub fn request_reconnect(&mut self, cx: &mut Context<Self>) {
        self.preview_vault.clear();
        self.state.connection = ConnectionBanner::Connecting;
        let _ = self.cmd_tx.send(AppCommand::Reconnect);
        cx.notify();
    }

    pub fn interrupt_active(&mut self, cx: &mut Context<Self>) {
        if let Some(key) = self.state.active_key().cloned() {
            let execution_generation = self
                .state
                .transcripts
                .get(&key)
                .map(|t| t.execution_generation)
                .unwrap_or(0);
            let _ = self.cmd_tx.send(AppCommand::InterruptSession {
                profile: key.profile,
                session_id: key.session_id,
                execution_generation,
            });
            cx.notify();
        }
    }

    pub fn sync_device_bridge_config(&self) {
        let _ = self.cmd_tx.send(AppCommand::UpdateDeviceBridgeConfig {
            mode: self.state.prefs.device_bridge_mode,
            agent_modes: self.state.prefs.device_agent_modes.clone(),
        });
    }

    pub fn answer_device_authorize(
        &mut self,
        req_id: &str,
        decision: &str,
        save_agent_mode: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        let found = self.state.transcripts.iter().find_map(|(key, tr)| {
            tr.pending_requests.iter().find(|r| r.id == req_id).and_then(|r| {
                let handle = r.handle.clone()?;
                let profile = match &r.kind {
                    hermes_protocol::ServerRequestKind::DeviceAuthorize(p) => p.profile.clone(),
                    _ => Some(key.profile.clone()),
                };
                let sid = r
                    .session_id
                    .clone()
                    .unwrap_or_else(|| key.session_id.clone());
                Some((handle, profile, sid))
            })
        });
        if let Some((handle, profile, session_id)) = found {
            let conn_id = self.state.connection_id.clone();
            if let Some(m) = save_agent_mode {
                let key = hermes_host::DeviceAuthority::agent_key(&conn_id, profile.as_deref());
                if m == "reset" {
                    self.state.prefs.device_agent_modes.remove(&key);
                } else {
                    self.state
                        .prefs
                        .device_agent_modes
                        .insert(key, m.to_string());
                }
                self.state.prefs.save();
            }
            let _ = self.cmd_tx.send(AppCommand::AnswerDeviceAuthorize {
                handle,
                connection_id: conn_id,
                profile,
                session_id,
                decision: decision.to_string(),
                save_agent_mode: save_agent_mode.map(ToString::to_string),
            });
        }
        self.remove_pending_request(req_id);
        cx.notify();
    }

    pub fn toggle_approval_job(
        &mut self,
        req_id: &str,
        job_idx: u64,
        cx: &mut Context<Self>,
    ) {
        for tr in self.state.transcripts.values_mut() {
            if let Some(req) = tr.pending_requests.iter_mut().find(|r| r.id == req_id) {
                if let Some(pos) = req.excluded_jobs.iter().position(|&x| x == job_idx) {
                    req.excluded_jobs.remove(pos);
                } else {
                    req.excluded_jobs.push(job_idx);
                }
                cx.notify();
                return;
            }
        }
    }

    pub fn answer_approval(&mut self, req_id: &str, choice: &str, cx: &mut Context<Self>) {
        let found = self.state.transcripts.iter().find_map(|(key, tr)| {
            tr.pending_requests.iter().find(|r| r.id == req_id).map(|r| {
                let included: Vec<u64> = r
                    .job_indices
                    .iter()
                    .copied()
                    .filter(|idx| !r.excluded_jobs.contains(idx))
                    .collect();
                (
                    key.profile.clone(),
                    r.session_id
                        .clone()
                        .unwrap_or_else(|| key.session_id.clone()),
                    r.handle.clone(),
                    r.execution_generation,
                    (!r.job_indices.is_empty()).then_some(included),
                )
            })
        });
        if let Some((profile, session_id, handle, exec_gen, job_indices)) = found {
            if let Some(h) = handle {
                if let Some(inc) = job_indices
                    && choice != "deny"
                {
                    h.respond(serde_json::json!({ "choice": choice, "include": inc }));
                } else {
                    h.respond(serde_json::json!({ "choice": choice }));
                }
            } else {
                let _ = self.cmd_tx.send(AppCommand::RespondApproval {
                    profile,
                    session_id,
                    execution_generation: exec_gen,
                    prompt_id: req_id.to_string(),
                    choice: choice.to_string(),
                    include: (choice != "deny").then_some(job_indices).flatten(),
                });
            }
        }
        self.remove_pending_request(req_id);
        cx.notify();
    }

    pub fn answer_clarify(
        &mut self,
        req_id: &str,
        qid: &str,
        answer: String,
        cx: &mut Context<Self>,
    ) {
        let found = self.state.transcripts.iter().find_map(|(key, tr)| {
            tr.pending_requests.iter().find(|r| r.id == req_id).map(|r| {
                (
                    key.profile.clone(),
                    r.session_id
                        .clone()
                        .unwrap_or_else(|| key.session_id.clone()),
                    r.handle.clone(),
                    r.execution_generation,
                )
            })
        });
        if let Some((profile, session_id, handle, exec_gen)) = found {
            if let Some(h) = handle {
                if answer.trim().is_empty() {
                    h.respond(serde_json::json!({}));
                } else {
                    h.respond(serde_json::json!({ "answers": { qid: answer } }));
                }
            } else {
                let _ = self.cmd_tx.send(AppCommand::RespondClarify {
                    profile,
                    session_id,
                    execution_generation: exec_gen,
                    prompt_id: req_id.to_string(),
                    answer,
                });
            }
        }
        self.remove_pending_request(req_id);
        cx.notify();
    }

    pub fn remove_pending_request(&mut self, req_id: &str) {
        self.state.settle_canonical_prompt(None, req_id);
        self.sync_tray_attention();
    }

    fn apply_model_selection(&mut self, provider: &str, model: &str, cx: &mut Context<Self>) {
        if self.state.model_picker_for_bot {
            self.state.bot_provider_pick = provider.to_string();
            self.state.bot_model_pick = model.to_string();
            self.state.model_picker_for_bot = false;
            self.state.overlay = ActiveOverlay::None;
            cx.notify();
            return;
        }
        self.state.active_provider = provider.to_string();
        self.state.active_model = model.to_string();
        // Keep prompt cache sacred: mutate session model via session.mutate, never global config.set.
        if let Some(key) = self.state.active_key().cloned() {
            let (revision, generation) = self
                .state
                .transcripts
                .get(&key)
                .map(|t| (t.revision, t.execution_generation))
                .unwrap_or((0, 0));
            let _ = self.cmd_tx.send(AppCommand::MutateModel {
                profile: key.profile,
                session_id: key.session_id,
                provider: provider.to_string(),
                model: model.to_string(),
                revision,
                generation,
            });
        }
        self.state.overlay = ActiveOverlay::None;
        cx.notify();
    }

    pub fn select_model(
        &mut self,
        provider: &str,
        model: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.apply_model_selection(provider, model, cx);
        self.close_overlay(window, cx);
    }

    pub fn exec_palette_cmd(
        &mut self,
        cmd: PaletteCmd,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match cmd {
            PaletteCmd::ModelPicker => {
                self.open_overlay(ActiveOverlay::ModelPicker, window, cx);
                return;
            }
            PaletteCmd::SessionPicker => {
                self.open_overlay(ActiveOverlay::SessionPicker, window, cx);
                return;
            }
            PaletteCmd::FindInPage => {
                self.open_overlay(ActiveOverlay::FindBar, window, cx);
                return;
            }
            PaletteCmd::ToggleRightSidebar => {
                self.close_overlay(window, cx);
                self.toggle_right_sidebar(window, cx);
                return;
            }
            PaletteCmd::ToggleSplit => {
                self.close_overlay(window, cx);
                self.toggle_split_pane(cx);
                return;
            }
            PaletteCmd::OpenPage(pg) => {
                self.close_overlay(window, cx);
                self.open_page(pg, window, cx);
                return;
            }
            PaletteCmd::OpenOpsTab(tab) => {
                self.close_overlay(window, cx);
                self.state.ops_tab = tab;
                self.state.active_page = ActivePage::Inbox;
                self.fetch_active_ops_tab();
                cx.notify();
                return;
            }
            other => self.apply_palette_cmd_no_win(other, cx),
        }
        self.close_overlay(window, cx);
    }

    pub fn set_chat_font_size(&mut self, size: f32, cx: &mut Context<Self>) {
        if !self.state.set_chat_font_size(size) {
            return;
        }
        let fs = self.state.prefs.chat_font_size;
        self.composer_input.update(cx, |inp, cx| {
            inp.font_size = fs + 1.0;
            cx.notify();
        });
        self.split_composer_input.update(cx, |inp, cx| {
            inp.font_size = fs;
            cx.notify();
        });
        self.select_msg_input.update(cx, |inp, cx| {
            inp.font_size = fs;
            cx.notify();
        });
        let len = self.transcript_list.item_count();
        if len > 0 {
            self.transcript_list.splice(0..len, len);
        }
        let slen = self.split_transcript_list.item_count();
        if slen > 0 {
            self.split_transcript_list.splice(0..slen, slen);
        }
        cx.notify();
    }

    pub fn step_chat_font_size(&mut self, delta: f32, cx: &mut Context<Self>) {
        self.set_chat_font_size(self.state.prefs.chat_font_size + delta, cx);
    }

    pub fn set_ui_text_scale(&mut self, scale: f32, cx: &mut Context<Self>) {
        if !self.state.set_ui_text_scale(scale) {
            return;
        }
        cx.notify();
    }

    pub fn step_ui_text_scale(&mut self, delta: f32, cx: &mut Context<Self>) {
        self.set_ui_text_scale(self.state.prefs.ui_text_scale + delta, cx);
    }

    pub fn set_smooth_animations(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.state.set_smooth_animations(enabled);
        cx.set_reduce_motion(!enabled);
        if !enabled {
            self.transcript_scroll_anim.borrow_mut().cancel();
            self.split_transcript_scroll_anim.borrow_mut().cancel();
            self.stream_reveals.clear();
        }
        cx.notify();
    }

    fn apply_palette_cmd_no_win(&mut self, cmd: PaletteCmd, cx: &mut Context<Self>) {
        match cmd {
            PaletteCmd::NewChat => {
                let prof = self.state.active_profile.clone();
                self.create_session(&prof, cx);
            }
            PaletteCmd::ToggleRightSidebar => {
                self.state.right_open = !self.state.right_open;
            }
            PaletteCmd::ToggleSplit => self.toggle_split_pane(cx),
            PaletteCmd::ToggleTheme => {
                self.state.set_theme_mode(self.state.prefs.mode.toggled());
            }
            PaletteCmd::SetAccent(ac) => self.state.set_accent(ac),
            PaletteCmd::SetDensity(st) => self.state.set_sidebar_style(st),
            PaletteCmd::OpenPage(pg) => self.state.active_page = pg,
            PaletteCmd::OpenOpsTab(tab) => {
                self.state.ops_tab = tab;
                self.state.active_page = ActivePage::Inbox;
                self.fetch_active_ops_tab();
            }
            PaletteCmd::Reconnect => self.request_reconnect(cx),
            PaletteCmd::OpenLogs => {
                let _ = hermes_host::open_logs_dir();
            }
            PaletteCmd::ToggleTimestamps => {
                self.state.prefs.show_timestamps = !self.state.prefs.show_timestamps;
                self.state.prefs.save();
            }
            PaletteCmd::ChatFontLarger => self.step_chat_font_size(1.0, cx),
            PaletteCmd::ChatFontSmaller => self.step_chat_font_size(-1.0, cx),
            PaletteCmd::ChatFontReset => {
                self.set_chat_font_size(crate::state::CHAT_FONT_SIZE_DEFAULT, cx)
            }
            PaletteCmd::UiTextLarger => self.step_ui_text_scale(0.05, cx),
            PaletteCmd::UiTextSmaller => self.step_ui_text_scale(-0.05, cx),
            PaletteCmd::UiTextReset => {
                self.set_ui_text_scale(crate::state::UI_TEXT_SCALE_DEFAULT, cx)
            }
            PaletteCmd::ToggleSmoothAnimations => {
                self.set_smooth_animations(!self.state.prefs.smooth_animations, cx)
            }
            PaletteCmd::PopOutWindow => self.pop_out_active_session(cx),
            PaletteCmd::ModelPicker => self.state.overlay = ActiveOverlay::ModelPicker,
            PaletteCmd::SessionPicker => self.state.overlay = ActiveOverlay::SessionPicker,
            PaletteCmd::FindInPage => self.state.overlay = ActiveOverlay::FindBar,
            PaletteCmd::Shortcuts => self.state.overlay = ActiveOverlay::Shortcuts,
        }
        if !matches!(
            cmd,
            PaletteCmd::ModelPicker | PaletteCmd::SessionPicker | PaletteCmd::FindInPage
        ) {
            self.state.overlay = ActiveOverlay::None;
        }
        cx.notify();
    }

    pub fn submit_text(&mut self, raw: String, cx: &mut Context<Self>) {
        let trimmed = raw.trim().to_string();
        if trimmed.is_empty() && self.state.attached_files.is_empty() {
            return;
        }
        // Draft-safe send lock while context compression is running.
        if let Some(key) = self.state.active_key().cloned()
            && self
                .state
                .transcripts
                .get(&key)
                .is_some_and(|t| t.compressing.is_some())
        {
            if let Some(tr) = self.state.transcripts.get_mut(&key)
                && let Some(c) = tr.compressing.as_mut()
            {
                c.blocked_send_at = Some(Instant::now());
            }
            cx.notify();
            return;
        }
        self.composer_input.update(cx, |inp, cx| inp.clear(cx));
        self.state.history_cursor = None;
        if !trimmed.is_empty() {
            self.state.prompt_history.push(trimmed.clone());
        }

        if trimmed.starts_with('/') {
            let mut parts = trimmed.splitn(2, char::is_whitespace);
            let cmd_head = parts.next().unwrap_or("");
            let cmd_arg = parts.next().unwrap_or("").trim();
            if cmd_head == "/resume" && cmd_arg.is_empty() {
                self.state.overlay = ActiveOverlay::SessionPicker;
                cx.notify();
                return;
            }
            if (cmd_head == "/btw" || cmd_head == "/bg")
                && !cmd_arg.is_empty()
                && let Some(key) = self.state.active_key().cloned()
            {
                let attachments = std::mem::take(&mut self.state.attached_files);
                let _ = self.cmd_tx.send(AppCommand::SubmitSideAgent {
                    profile: key.profile,
                    session_id: key.session_id,
                    text: cmd_arg.to_string(),
                    attachments,
                    background: cmd_head == "/bg",
                });
                cx.notify();
                return;
            }
            if cmd_head == "/steer" {
                let attachments = std::mem::take(&mut self.state.attached_files);
                if cmd_arg.is_empty() && attachments.is_empty() {
                    if let Some(tr) = self.state.active_transcript_mut() {
                        tr.messages.push(ChatMessage::system_note(
                            "Usage: /steer <instruction>".to_string(),
                        ));
                        self.sync_transcript_list_len();
                    }
                    cx.notify();
                    return;
                }
                if let Some(key) = self.state.active_key().cloned() {
                    let (is_running, exec_gen) = self
                        .state
                        .transcripts
                        .get(&key)
                        .map(|t| (t.running, t.execution_generation))
                        .unwrap_or((false, 0));
                    let display_text = format_prompt_display_text(cmd_arg, &attachments);
                    if self.state.drafts.remove(&key.session_id).is_some() {
                        self.state.save_persisted_drafts();
                    }
                    self.state.touch_session_activity(&key.profile, &key.session_id);
                    if is_running {
                        let optimistic_msg_id = self
                            .state
                            .transcripts
                            .entry(key.clone())
                            .or_default()
                            .append_steered_user_message(display_text);
                        self.ensure_spinner_running(cx);
                        self.sync_transcript_list_len();
                        self.transcript_list.scroll_to_end();
                        let _ = self.cmd_tx.send(AppCommand::LiveSteerOrRedirect {
                            profile: key.profile,
                            session_id: key.session_id,
                            execution_generation: exec_gen,
                            text: cmd_arg.to_string(),
                            attachments,
                            redirect: false,
                            optimistic_msg_id: Some(optimistic_msg_id),
                        });
                    } else {
                        let tr = self.state.transcripts.entry(key.clone()).or_default();
                        tr.messages.push(ChatMessage::user(display_text));
                        tr.running = true;
                        tr.failed = false;
                        tr.ensure_streaming_assistant();
                        self.ensure_spinner_running(cx);
                        self.sync_transcript_list_len();
                        self.transcript_list.scroll_to_end();
                        let _ = self.cmd_tx.send(AppCommand::SubmitPrompt {
                            profile: key.profile,
                            session_id: key.session_id,
                            text: cmd_arg.to_string(),
                            attachments,
                            queued: false,
                            reply_to: None,
                            goal_resume: None,
                            api_text: None,
                        });
                    }
                    cx.notify();
                    return;
                }
                let _ = self.cmd_tx.send(AppCommand::CreateSession {
                    profile: self.state.active_profile.clone(),
                    initial_prompt: Some(cmd_arg.to_string()),
                    attachments,
                    reply_to: None,
                    project_id: None,
                    cwd: None,
                });
                cx.notify();
                return;
            }
            if let Some(route) = parse_slash_mutation_route(&trimmed) {
                match route {
                    SlashMutationRoute::Compress(focus) => {
                        self.compress_active_session_with_focus(focus, cx);
                        return;
                    }
                    SlashMutationRoute::Branch(title) => {
                        self.branch_session_with_title(title, cx);
                        return;
                    }
                    SlashMutationRoute::Title(new_title) => {
                        if let Some(key) = self.state.active_key().cloned() {
                            let revision = self
                                .state
                                .transcripts
                                .get(&key)
                                .map(|t| t.revision)
                                .unwrap_or(0);
                            let _ = self.cmd_tx.send(AppCommand::MutateRename {
                                profile: key.profile,
                                session_id: key.session_id,
                                title: new_title,
                                revision,
                            });
                            cx.notify();
                            return;
                        }
                    }
                    SlashMutationRoute::Model { model, provider } => {
                        let prov = provider.unwrap_or_else(|| self.state.active_provider.clone());
                        self.apply_model_selection(&prov, &model, cx);
                        return;
                    }
                    SlashMutationRoute::Reasoning(effort) => {
                        self.set_reasoning_effort(effort, true, cx);
                        return;
                    }
                }
            }
            let name = canonical_slash_name(&trimmed);
            match lookup_command_surface(&name) {
                DesktopCommandSurface::Action(DesktopActionId::New) => {
                    let prof = self.state.active_profile.clone();
                    self.create_session(&prof, cx);
                    return;
                }
                DesktopCommandSurface::Action(DesktopActionId::Stop) => {
                    self.interrupt_active(cx);
                    return;
                }
                DesktopCommandSurface::Action(DesktopActionId::Timestamps) => {
                    self.state.prefs.show_timestamps = !self.state.prefs.show_timestamps;
                    self.state.prefs.save();
                    cx.notify();
                    return;
                }
                DesktopCommandSurface::Action(DesktopActionId::Palette) => {
                    self.state.overlay = ActiveOverlay::CommandPalette;
                    cx.notify();
                    return;
                }
                DesktopCommandSurface::Picker(DesktopPickerId::Model) => {
                    self.state.overlay = ActiveOverlay::ModelPicker;
                    cx.notify();
                    return;
                }
                DesktopCommandSurface::Action(DesktopActionId::Help) => {
                    let list = self
                        .state
                        .slash_suggestions
                        .iter()
                        .take(30)
                        .map(|s| format!("{:<18} {}", s.name, s.description))
                        .collect::<Vec<_>>()
                        .join("\n");
                    if let Some(tr) = self.state.active_transcript_mut() {
                        tr.messages
                            .push(ChatMessage::system_note(format!("Commands:\n{list}")));
                        self.sync_transcript_list_len();
                    }
                    cx.notify();
                    return;
                }
                _ => {
                    if let Some(key) = self.state.active_key().cloned() {
                        let _ = self.cmd_tx.send(AppCommand::SlashExec {
                            profile: key.profile,
                            session_id: key.session_id,
                            command: trimmed,
                        });
                    } else {
                        let _ = self.cmd_tx.send(AppCommand::CreateSessionAndSlash {
                            profile: self.state.active_profile.clone(),
                            command: trimmed,
                        });
                    }
                    cx.notify();
                    return;
                }
            }
        }

        let attachments = std::mem::take(&mut self.state.attached_files);
        let reply_to = self
            .state
            .reply_to
            .take()
            .map(|(id, preview)| serde_json::json!({ "message_id": id, "preview": preview }));

        let key = match self.state.active_key().cloned() {
            Some(k) => k,
            None => {
                let prof = self.state.active_profile.clone();
                let _ = self.cmd_tx.send(AppCommand::CreateSession {
                    profile: prof,
                    initial_prompt: Some(trimmed),
                    attachments,
                    reply_to,
                    project_id: None,
                    cwd: None,
                });
                cx.notify();
                return;
            }
        };

        let (is_running, busy_mode, exec_gen) = self
            .state
            .transcripts
            .get(&key)
            .map(|t| (t.running, t.busy_mode, t.execution_generation))
            .unwrap_or((false, crate::state::BusyInputMode::Queue, 0));
        if is_running && busy_mode != crate::state::BusyInputMode::Queue {
            let display_text = format_prompt_display_text(&trimmed, &attachments);
            let (media_paths, inline_images) = extract_user_message_media(&attachments);
            let optimistic_msg_id = self
                .state
                .transcripts
                .entry(key.clone())
                .or_default()
                .append_steered_user_message_with_media(
                    display_text,
                    media_paths,
                    inline_images,
                );
            if self.state.drafts.remove(&key.session_id).is_some() {
                self.state.save_persisted_drafts();
            }
            self.state.touch_session_activity(&key.profile, &key.session_id);
            self.ensure_spinner_running(cx);
            self.sync_transcript_list_len();
            self.transcript_list.scroll_to_end();
            let _ = self.cmd_tx.send(AppCommand::LiveSteerOrRedirect {
                profile: key.profile,
                session_id: key.session_id,
                execution_generation: exec_gen,
                text: trimmed,
                attachments,
                redirect: busy_mode == crate::state::BusyInputMode::Redirect,
                optimistic_msg_id: Some(optimistic_msg_id),
            });
            cx.notify();
            return;
        }
        if !is_running {
            let (media_paths, inline_images) = extract_user_message_media(&attachments);
            let tr = self.state.transcripts.entry(key.clone()).or_default();
            let display_text = format_prompt_display_text(&trimmed, &attachments);
            tr.messages.push(ChatMessage::user_with_media(
                display_text,
                media_paths,
                inline_images,
            ));
            tr.running = true;
            tr.failed = false;
            tr.ensure_streaming_assistant();
            self.ensure_spinner_running(cx);
            self.sync_transcript_list_len();
            self.transcript_list.scroll_to_end();
        }
        if self.state.drafts.remove(&key.session_id).is_some() {
            self.state.save_persisted_drafts();
        }

        // Optimistic title from first user prompt until the gateway emits session.title.
        let needs_title = self
            .state
            .sessions_by_profile
            .get(&key.profile)
            .and_then(|rows| rows.iter().find(|r| r.id == key.session_id))
            .is_some_and(|r| {
                let t = r.title.as_deref().unwrap_or("").trim();
                t.is_empty() || t.eq_ignore_ascii_case("New chat") || t.eq_ignore_ascii_case("Chat")
            });
        if needs_title && !trimmed.is_empty() {
            let preview: String = trimmed
                .lines()
                .next()
                .unwrap_or(&trimmed)
                .trim()
                .chars()
                .take(48)
                .collect();
            if !preview.is_empty() {
                self.state.apply_session_title(&key.session_id, &preview);
            }
        }
        self.state.touch_session_activity(&key.profile, &key.session_id);

        let api_text = crate::bot_mentions::build_mention_agent_note(
            &trimmed,
            &self.state.profiles,
            &key.profile,
        )
        .map(|note| format!("{trimmed}{note}"));
        let _ = self.cmd_tx.send(AppCommand::SubmitPrompt {
            profile: key.profile,
            session_id: key.session_id,
            text: trimmed,
            attachments,
            queued: is_running,
            reply_to,
            goal_resume: None,
            api_text,
        });
        cx.notify();
    }

    fn on_global_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ks = &event.keystroke;
        let ctrl = ks.modifiers.control || ks.modifiers.platform;
        if ctrl {
            match ks.key.as_str() {
                "c" if self.chat_selection.borrow().has_selection() => {
                    self.copy_chat_selection(cx);
                }
                "k" => self.open_overlay(ActiveOverlay::CommandPalette, window, cx),
                "p" => self.open_overlay(ActiveOverlay::SessionPicker, window, cx),
                "n" => {
                    let prof = self.state.active_profile.clone();
                    self.create_session(&prof, cx);
                }
                "f" => self.open_overlay(ActiveOverlay::FindBar, window, cx),
                "/" | "?" => self.open_overlay(ActiveOverlay::Shortcuts, window, cx),
                "\\" => {
                    if ks.modifiers.shift {
                        self.toggle_split_pane(cx);
                    } else {
                        self.toggle_right_sidebar(window, cx);
                    }
                }
                "b" => self.toggle_sidebar(cx),
                "=" | "+" => self.step_chat_font_size(1.0, cx),
                "-" => self.step_chat_font_size(-1.0, cx),
                "0" => self.set_chat_font_size(crate::state::CHAT_FONT_SIZE_DEFAULT, cx),
                "w" => {
                    if let Some(idx) = self.state.active_tab {
                        self.close_tab_at(idx, cx);
                    }
                }
                "tab" if !self.state.tabs.is_empty() => {
                    let len = self.state.tabs.len();
                    let cur = self.state.active_tab.unwrap_or(0);
                    let next = if ks.modifiers.shift {
                        (cur + len - 1) % len
                    } else {
                        (cur + 1) % len
                    };
                    self.select_tab(next, cx);
                }
                "pageup" if ks.modifiers.shift && self.state.tabs.len() > 1 => {
                    if let Some(cur) = self.state.active_tab
                        && cur > 0
                        && self.state.move_tab(cur, cur - 1)
                    {
                        cx.notify();
                    }
                }
                "pagedown" if ks.modifiers.shift && self.state.tabs.len() > 1 => {
                    if let Some(cur) = self.state.active_tab
                        && cur + 1 < self.state.tabs.len()
                        && self.state.move_tab(cur, cur + 1)
                    {
                        cx.notify();
                    }
                }
                k if k.len() == 1 && ('1'..='9').contains(&k.chars().next().unwrap()) => {
                    let idx = (k.as_bytes()[0] - b'1') as usize;
                    if idx < self.state.tabs.len() {
                        self.select_tab(idx, cx);
                    }
                }
                _ => {}
            }
        } else if self.state.overlay == ActiveOverlay::ImageLightbox
            && matches!(ks.key.as_str(), "+" | "=" | "-" | "0")
        {
            if let Some(ref mut lb) = self.state.image_lightbox {
                match ks.key.as_str() {
                    "+" | "=" => lb.step_zoom_in(),
                    "-" => lb.step_zoom_out(),
                    "0" => lb.reset_fit(),
                    _ => {}
                }
                cx.notify();
            }
        } else if ks.key == "escape" {
            if self.state.overlay != ActiveOverlay::None {
                self.close_overlay(window, cx);
            } else if self.state.reasoning_menu_open {
                self.state.reasoning_menu_open = false;
                cx.notify();
            } else if self.state.voice_engine_menu_open {
                self.state.voice_engine_menu_open = false;
                cx.notify();
            } else if self.state.context_popover_open {
                self.state.context_popover_open = false;
                cx.notify();
            } else if self.state.editing_queued_admission.is_some() {
                self.state.editing_queued_admission = None;
                cx.notify();
            } else if self
                .state
                .active_transcript()
                .is_some_and(|t| t.prompt_suggestion.is_some())
            {
                if let Some(tr) = self.state.active_transcript_mut() {
                    tr.prompt_suggestion = None;
                }
                cx.notify();
            } else if self.state.kanban_selected_task_id.is_some() {
                self.state.kanban_selected_task_id = None;
                self.state.kanban_confirm_delete_task = None;
                cx.notify();
            } else if self.state.tab_context_menu.is_some() {
                self.state.tab_context_menu = None;
                cx.notify();
            } else if self.state.context_menu_session.is_some() {
                self.state.context_menu_session = None;
                cx.notify();
            } else if self.state.confirm_delete_session.is_some() {
                self.state.confirm_delete_session = None;
                cx.notify();
            } else if self.state.renaming_session.is_some() {
                self.cancel_rename_session(cx);
            } else if self.state.sidebar_search_open {
                self.state.sidebar_search_open = false;
                self.state.sidebar_filter.clear();
                self.search_input.update(cx, |i, cx| i.clear(cx));
                cx.notify();
            } else if self.chat_selection.borrow().has_selection() {
                self.chat_selection.borrow_mut().clear_selection();
                cx.notify();
            } else if self.state.selecting_message_id.is_some() {
                self.state.selecting_message_id = None;
                let fh = self.composer_input.read(cx).focus_handle.clone();
                window.focus(&fh, cx);
                cx.notify();
            } else if self.state.active_page == ActivePage::Chat
                && self.state.active_transcript().is_some_and(|t| t.running)
            {
                self.interrupt_active(cx);
            }
        }
    }
}

impl Render for HermesAppView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let target_rem = 16.0 * self.state.prefs.ui_text_scale;
        if (f32::from(window.rem_size()) - target_rem).abs() > 0.05 {
            window.set_rem_size(px(target_rem));
        }
        let smooth_on = self.state.prefs.smooth_animations;
        cx.set_reduce_motion(!smooth_on);

        let now = Instant::now();
        let mut need_frame = self
            .transcript_scroll_anim
            .borrow_mut()
            .step(&self.transcript_list, now, smooth_on);
        if self.state.split_session.is_some() {
            need_frame |= self
                .split_transcript_scroll_anim
                .borrow_mut()
                .step(&self.split_transcript_list, now, smooth_on);
        }

        if smooth_on {
            let mut active_streaming_ids: HashSet<String> = HashSet::new();
            let active_tail = self.state.active_transcript().and_then(|tr| {
                let len = tr.messages.len();
                tr.messages
                    .last()
                    .filter(|m| m.streaming)
                    .map(|m| (m.id.clone(), m.text.clone(), len))
            });
            if let Some((id, text, len)) = active_tail {
                active_streaming_ids.insert(id.clone());
                let entry = self
                    .stream_reveals
                    .entry(id)
                    .or_insert_with(|| StreamRevealState::new_for_text(&text, now));
                let prev = entry.displayed_len;
                let (shown, more) = entry.advance(&text, now);
                if shown != prev && len > 0 {
                    self.transcript_list.remeasure_items((len - 1)..len);
                }
                need_frame |= more;
            }
            if let Some(sk) = self.state.split_session.clone() {
                let split_tail = self.state.transcripts.get(&sk).and_then(|tr| {
                    let len = tr.messages.len();
                    tr.messages
                        .last()
                        .filter(|m| m.streaming)
                        .map(|m| (m.id.clone(), m.text.clone(), len))
                });
                if let Some((id, text, len)) = split_tail {
                    active_streaming_ids.insert(id.clone());
                    let entry = self
                        .stream_reveals
                        .entry(id)
                        .or_insert_with(|| StreamRevealState::new_for_text(&text, now));
                    let prev = entry.displayed_len;
                    let (shown, more) = entry.advance(&text, now);
                    if shown != prev && len > 0 {
                        self.split_transcript_list.remeasure_items((len - 1)..len);
                    }
                    need_frame |= more;
                }
            }
            self.stream_reveals
                .retain(|k, _| active_streaming_ids.contains(k));
        } else if !self.stream_reveals.is_empty() {
            self.stream_reveals.clear();
        }
        if need_frame {
            let entity = cx.entity_id();
            window.on_next_frame(move |_, cx| cx.notify(entity));
        }

        self.chat_selection.borrow_mut().begin_frame();
        if self.webview.is_some() {
            if let Some(html) = self.pending_preview_html.take() {
                if let Some(wv) = &self.webview {
                    match wv.load_html(&html) {
                        Ok(()) => self.state.preview_error = None,
                        Err(e) => self.state.preview_error = Some(e),
                    }
                }
            } else if let Some(url) = self.pending_preview_load.take()
                && let Some(wv) = &self.webview
            {
                match wv.load_url(&url) {
                    Ok(()) => self.state.preview_error = None,
                    Err(e) => self.state.preview_error = Some(e),
                }
            }
            if !self.pending_preview_requests.is_empty() {
                let pending = std::mem::take(&mut self.pending_preview_requests);
                for req in pending {
                    let _ = self.try_handle_desktop_bridge_request(req);
                }
            }
        } else if self.pending_preview_load.is_some() || self.pending_preview_html.is_some() {
            self.sync_preview_webview(window, cx);
        }
        let wb = window.bounds();
        let vp = window.viewport_size();
        let vp_key = (
            f32::from(wb.origin.x) as i32,
            f32::from(wb.origin.y) as i32,
            f32::from(vp.width) as u32,
            f32::from(vp.height) as u32,
            self.state.right_wide,
        );
        if self.last_viewport != Some(vp_key) {
            self.last_viewport = Some(vp_key);
            if self.state.overlay == ActiveOverlay::VideoPlayer {
                self.sync_preview_webview(window, cx);
            } else if self.state.right_open {
                match self.state.right_tab {
                    RightPaneTab::Preview => self.sync_preview_webview(window, cx),
                    RightPaneTab::Terminal => self.sync_terminal_size(window),
                    _ => {}
                }
            }
        }

        let bg = to_hsla(self.state.palette.canvas);
        let fg = to_hsla(self.state.palette.text_primary);
        let banner = render_status_banner(self, cx);
        let server_reqs = render_server_requests(self, window, cx);
        let overlay = render_overlay(self, window, cx);
        let right_pane = (self.state.active_page == ActivePage::Chat && self.state.right_open)
            .then(|| render_right_sidebar(self, window, cx));

        let reasoning_menu = self
            .state
            .reasoning_menu_open
            .then(|| crate::chat_views::render_reasoning_menu(self, cx));
        let voice_engine_menu = self
            .state
            .voice_engine_menu_open
            .then(|| crate::chat_views::render_voice_engine_menu(self, cx));
        let has_chat_sel = self.chat_selection.borrow().has_selection();
        let sel_copied = self.state.copied_feedback.as_deref() == Some("chat-selection");
        let sel_bar = has_chat_sel.then(|| {
            let p = &self.state.palette;
            let hover = to_hsla(p.surface_hover);
            div()
                .flex()
                .flex_row()
                .justify_center()
                .w_full()
                .px(px(16.0))
                .pb(px(4.0))
                .child(
                    div()
                        .id("chat-selection-bar")
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .px(px(10.0))
                        .py(px(5.0))
                        .rounded(px(8.0))
                        .bg(to_hsla(p.elevated))
                        .border_1()
                        .border_color(to_hsla(p.stroke_brand))
                        .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| {
                            cx.stop_propagation();
                        })
                        .child(
                            div()
                                .id("chat-sel-copy")
                                .cursor_pointer()
                                .px(px(8.0))
                                .py(px(2.0))
                                .rounded(px(5.0))
                                .bg(to_hsla(if sel_copied {
                                    p.status_online
                                } else {
                                    p.surface_brand
                                }))
                                .text_size(hermes_theme::ui_px(11.0))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(to_hsla(p.text_on_brand))
                                .on_click(cx.listener(|this, _, _win, cx| {
                                    this.copy_chat_selection(cx);
                                }))
                                .child(if sel_copied {
                                    "Copied ✓"
                                } else {
                                    "Copy selection (Ctrl+C)"
                                }),
                        )
                        .child(
                            div()
                                .id("chat-sel-quote")
                                .cursor_pointer()
                                .px(px(8.0))
                                .py(px(2.0))
                                .rounded(px(5.0))
                                .bg(to_hsla(p.surface_keycap))
                                .text_size(hermes_theme::ui_px(11.0))
                                .text_color(to_hsla(p.text_secondary))
                                .hover(move |s| s.bg(hover))
                                .on_click(cx.listener(|this, _, win, cx| {
                                    this.quote_chat_selection(win, cx);
                                }))
                                .child("Quote"),
                        )
                        .child(
                            div()
                                .id("chat-sel-clear")
                                .cursor_pointer()
                                .px(px(6.0))
                                .py(px(2.0))
                                .rounded(px(5.0))
                                .text_size(hermes_theme::ui_px(11.0))
                                .text_color(to_hsla(p.text_tertiary))
                                .hover(move |s| s.bg(hover))
                                .on_click(cx.listener(|this, _, _win, cx| {
                                    this.chat_selection.borrow_mut().clear_selection();
                                    cx.notify();
                                }))
                                .child("×"),
                        ),
                )
        });
        let primary_chat = div()
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_hidden()
            .border_t_2()
            .border_color(to_hsla(
                if self.state.split_session.is_some() && !self.state.split_focused {
                    self.state.palette.stroke_brand
                } else {
                    self.state.palette.stage
                },
            ))
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|this, _, _win, cx| {
                    if this.state.split_focused {
                        this.state.split_focused = false;
                        cx.notify();
                    }
                }),
            )
            .when(
                self.state.active_wallpaper_image.is_some()
                    && self.state.prefs.wallpaper_scope
                        == hermes_theme::WallpaperScope::ChatOnly,
                |d| d.children(render_wallpaper_backdrop(self)),
            )
            .child(render_transcript(self, window, cx))
            .children(server_reqs)
            .children(sel_bar)
            .child(render_composer(self, window, cx))
            .children(reasoning_menu)
            .children(voice_engine_menu);

        let center = if self.state.active_page == ActivePage::Chat {
            if self.state.split_session.is_some() {
                let ratio = self.state.split_ratio.clamp(0.25, 0.75);
                let div_border = to_hsla(if self.resizing_split_pane {
                    self.state.palette.stroke_brand
                } else {
                    self.state.palette.stroke_divider
                });
                let div_hover = to_hsla(self.state.palette.stroke_brand);
                div()
                    .flex()
                    .flex_row()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .overflow_hidden()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .w(gpui::relative(ratio))
                            .min_w_0()
                            .h_full()
                            .overflow_hidden()
                            .child(primary_chat),
                    )
                    .child(
                        div()
                            .id("split-pane-resize-handle")
                            .flex_shrink_0()
                            .w(px(5.0))
                            .h_full()
                            .cursor_col_resize()
                            .bg(to_hsla(self.state.palette.canvas))
                            .border_l_1()
                            .border_color(div_border)
                            .hover(move |s| s.border_color(div_hover))
                            .on_mouse_down(
                                gpui::MouseButton::Left,
                                cx.listener(|this, _, _win, cx| {
                                    this.resizing_split_pane = true;
                                    cx.notify();
                                }),
                            ),
                    )
                    .child(crate::chat_views::render_split_pane(self, window, cx))
                    .into_any_element()
            } else {
                primary_chat.into_any_element()
            }
        } else {
            render_page(self, window, cx).into_any_element()
        };
        let chat_sidebar = (self.state.active_page == ActivePage::Chat && self.state.sidebar_open)
            .then(|| render_sidebar(self, window, cx));

        div()
            .id("hermes-root")
            .track_focus(&self.chat_selection_focus)
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .overflow_hidden()
            .bg(bg)
            .text_color(fg)
            .font_family(FONT_BODY)
            .when(
                self.state.active_wallpaper_image.is_some()
                    && self.state.prefs.wallpaper_scope
                        == hermes_theme::WallpaperScope::FullWindow,
                |d| d.relative().children(render_wallpaper_backdrop(self)),
            )
            .drag_over::<gpui::ExternalPaths>({
                let drop_border = to_hsla(self.state.palette.stroke_brand);
                move |style, _, _, _| style.border_2().border_color(drop_border)
            })
            .on_drop(cx.listener(|this, paths: &gpui::ExternalPaths, _win, cx| {
                let mut added = false;
                for p in paths.paths() {
                    if p.is_file() {
                        let s = p.display().to_string();
                        let dup = this.state.attached_files.iter().any(|a| {
                            matches!(a, crate::bridge::PendingAttachment::FilePath(existing) if *existing == s)
                        });
                        if !dup {
                            this.state
                                .attached_files
                                .push(crate::bridge::PendingAttachment::FilePath(s));
                            added = true;
                        }
                    }
                }
                if added {
                    this.state.active_page = ActivePage::Chat;
                    cx.notify();
                }
            }))
            .on_key_down(cx.listener(|this, ev, win, cx| this.on_global_key_down(ev, win, cx)))
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|this, _, _win, cx| {
                    let mut changed = false;
                    if this.chat_selection.borrow().has_selection() {
                        this.chat_selection.borrow_mut().clear_selection();
                        changed = true;
                    }
                    if this.state.context_menu_session.is_some()
                        || this.state.confirm_delete_session.is_some()
                        || this.state.tab_context_menu.is_some()
                    {
                        this.state.context_menu_session = None;
                        this.state.confirm_delete_session = None;
                        this.state.tab_context_menu = None;
                        changed = true;
                    }
                    if changed {
                        cx.notify();
                    }
                }),
            )
            .on_mouse_move(cx.listener(|this, ev: &gpui::MouseMoveEvent, win, cx| {
                let left = ev.pressed_button == Some(gpui::MouseButton::Left);
                if this.chat_selection.borrow().dragging {
                    if this
                        .chat_selection
                        .borrow_mut()
                        .handle_mouse_move(ev.position, left)
                    {
                        cx.notify();
                    }
                    return;
                }
                if !this.resizing_right_sidebar && !this.resizing_split_pane {
                    return;
                }
                if ev.pressed_button == Some(gpui::MouseButton::Left) {
                    let vp_w = f32::from(win.viewport_size().width).max(1.0);
                    if this.resizing_right_sidebar {
                        let new_w = (vp_w - f32::from(ev.position.x)).clamp(240.0, 820.0);
                        this.state.prefs.right_width = Some(new_w);
                        this.sync_terminal_size(win);
                        this.sync_preview_webview(win, cx);
                    } else if this.resizing_split_pane {
                        let nav_w = if this.state.prefs.nav_collapsed {
                            52.0
                        } else {
                            168.0
                        };
                        let side_w = if this.state.sidebar_open { 248.0 } else { 0.0 };
                        let right_w = if this.state.right_open {
                            crate::right_sidebar::right_pane_width(
                                this.state.right_tab,
                                this.state.right_wide,
                                this.state.prefs.right_width,
                            )
                        } else {
                            0.0
                        };
                        let avail = (vp_w - nav_w - side_w - right_w).max(200.0);
                        let rel = ((f32::from(ev.position.x) - nav_w - side_w) / avail)
                            .clamp(0.25, 0.75);
                        this.state.split_ratio = rel;
                    }
                    cx.notify();
                } else {
                    if this.resizing_right_sidebar {
                        this.resizing_right_sidebar = false;
                        this.state.prefs.save();
                    }
                    this.resizing_split_pane = false;
                    cx.notify();
                }
            }))
            .on_mouse_up(
                gpui::MouseButton::Left,
                cx.listener(|this, _, _win, cx| {
                    if this.chat_selection.borrow().dragging {
                        let clicked_url = this.chat_selection.borrow_mut().handle_mouse_up();
                        if let Some(url) = clicked_url {
                            if let Some(raw) = url.strip_prefix("#session/") {
                                let decoded = crate::session_refs::decode_session_href_value(raw);
                                this.open_session_ref(&decoded, cx);
                            } else {
                                let _ = hermes_host::open_external_url(&url);
                            }
                        }
                        cx.notify();
                    }
                    if this.resizing_right_sidebar {
                        this.resizing_right_sidebar = false;
                        this.state.prefs.save();
                        cx.notify();
                    }
                    if this.resizing_split_pane {
                        this.resizing_split_pane = false;
                        cx.notify();
                    }
                }),
            )
            .child(render_titlebar(self, window, cx))
            .children(banner)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_1()
                    .w_full()
                    .min_w_0()
                    .min_h_0()
                    .overflow_hidden()
                    .child(render_global_nav(self, window, cx))
                    .children(chat_sidebar)
                    .child(center)
                    .children(right_pane),
            )
            .child(render_status_bar(self, window, cx))
            .children(crate::shell_titlebar::render_tab_context_menu(self, window, cx))
            .children(crate::shell_sidebar::render_session_context_menu(self, window, cx))
            .children(crate::shell_titlebar::render_tab_rename_modal(self, cx))
            .children(crate::shell_sidebar::render_move_to_project_modal(self, cx))
            .children(crate::shell_sidebar::render_create_project_modal(
                self, window, cx,
            ))
            .children(crate::kanban_page::render_kanban_task_modal(self, window, cx))
            .children(overlay)
    }
}

pub(crate) fn render_wallpaper_backdrop(view: &HermesAppView) -> Option<gpui::Div> {
    let src = view.state.active_wallpaper_image.clone()?;
    let vis = crate::state::clamp_wallpaper_visibility(view.state.prefs.wallpaper_visibility);
    let veil_alpha = (1.0 - vis).clamp(0.0, 1.0);
    let veil_color = hermes_theme::with_alpha(view.state.palette.stage, veil_alpha);
    Some(
        div()
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .bottom_0()
            .overflow_hidden()
            .child(
                gpui::img(src)
                    .w_full()
                    .h_full()
                    .object_fit(gpui::ObjectFit::Cover),
            )
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .bottom_0()
                    .bg(to_hsla(veil_color)),
            ),
    )
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum SlashMutationRoute {
    Compress(Option<String>),
    Branch(Option<String>),
    Title(String),
    Model {
        model: String,
        provider: Option<String>,
    },
    Reasoning(String),
}

/// Mirror `canonical-protocol.ts::slashMutation`: intercept slash commands that must travel
/// over `session.mutate` instead of `slash.exec` (which returns `unsupported_command`).
fn parse_slash_mutation_route(input: &str) -> Option<SlashMutationRoute> {
    let trimmed = input.trim();
    if !trimmed.starts_with('/') {
        return None;
    }
    let name = canonical_slash_name(trimmed);
    let arg = trimmed
        .split_once(char::is_whitespace)
        .map(|(_, rest)| rest.trim())
        .filter(|s| !s.is_empty());

    match name.as_str() {
        "/compress" | "/compact" => Some(SlashMutationRoute::Compress(arg.map(ToString::to_string))),
        "/branch" | "/fork" => Some(SlashMutationRoute::Branch(arg.map(ToString::to_string))),
        "/title" => arg.map(|t| SlashMutationRoute::Title(t.to_string())),
        "/model" => {
            let raw = arg?;
            let tokens: Vec<&str> = raw.split_whitespace().collect();
            let mut filtered = Vec::with_capacity(tokens.len());
            for (i, &tok) in tokens.iter().enumerate() {
                if tok == "--session" && tokens.get(i.wrapping_sub(1)) != Some(&"--provider") {
                    continue;
                }
                filtered.push(tok);
            }
            let model = *filtered.first()?;
            if model.starts_with('-') {
                return None;
            }
            let rest = &filtered[1..];
            if rest.is_empty() {
                return Some(SlashMutationRoute::Model {
                    model: model.to_string(),
                    provider: None,
                });
            }
            if rest.len() == 2 && rest[0] == "--provider" && !rest[1].starts_with('-') {
                return Some(SlashMutationRoute::Model {
                    model: model.to_string(),
                    provider: Some(rest[1].to_string()),
                });
            }
            None
        }
        "/reasoning" => {
            let eff = arg?.to_ascii_lowercase();
            let norm = match eff.as_str() {
                "auto" => "",
                "off" | "none" | "false" | "disabled" => "none",
                "minimal" | "low" | "medium" | "high" | "xhigh" | "max" | "ultra"
                | "persistent" => eff.as_str(),
                _ => return None,
            };
            Some(SlashMutationRoute::Reasoning(norm.to_string()))
        }
        _ => None,
    }
}

fn extract_user_message_media(
    attachments: &[crate::bridge::PendingAttachment],
) -> (Vec<String>, Vec<crate::state::InlineImagePreview>) {
    let mut media_paths = Vec::new();
    let mut inline_images = Vec::new();
    for att in attachments {
        match att {
            crate::bridge::PendingAttachment::PastedImage {
                name,
                preview: Some(prev),
                ..
            } => {
                inline_images.push(crate::state::InlineImagePreview {
                    label: name.clone(),
                    source: gpui::ImageSource::Image(prev.0.clone()),
                });
            }
            crate::bridge::PendingAttachment::FilePath(path) => {
                let p = std::path::Path::new(path);
                let is_img = p
                    .extension()
                    .and_then(|s| s.to_str())
                    .and_then(crate::bridge::image_format_from_ext)
                    .is_some();
                if (is_img || hermes_host::is_video_ext(path) || hermes_host::is_audio_ext(path))
                    && p.is_file()
                {
                    media_paths.push(path.clone());
                }
            }
            _ => {}
        }
    }
    (media_paths, inline_images)
}

fn format_prompt_display_text(text: &str, attachments: &[crate::bridge::PendingAttachment]) -> String {
    let non_visual: Vec<String> = attachments
        .iter()
        .filter(|a| match a {
            crate::bridge::PendingAttachment::PastedImage { preview, .. } => preview.is_none(),
            crate::bridge::PendingAttachment::FilePath(path) => {
                let p = std::path::Path::new(path);
                let is_img = p
                    .extension()
                    .and_then(|s| s.to_str())
                    .and_then(crate::bridge::image_format_from_ext)
                    .is_some();
                !((is_img || hermes_host::is_video_ext(path) || hermes_host::is_audio_ext(path))
                    && p.is_file())
            }
        })
        .map(|a| format!("[Attachment: {}]", a.display_name()))
        .collect();
    if non_visual.is_empty() {
        text.to_string()
    } else {
        let refs = non_visual.join("\n");
        if text.is_empty() {
            refs
        } else {
            format!("{text}\n\n{refs}")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_slash_mutation_route_matches_canonical_ops() {
        assert_eq!(
            parse_slash_mutation_route("/compress"),
            Some(SlashMutationRoute::Compress(None))
        );
        assert_eq!(
            parse_slash_mutation_route("/compact keep auth"),
            Some(SlashMutationRoute::Compress(Some("keep auth".into())))
        );
        assert_eq!(
            parse_slash_mutation_route("/branch alt"),
            Some(SlashMutationRoute::Branch(Some("alt".into())))
        );
        assert_eq!(
            parse_slash_mutation_route("/fork"),
            Some(SlashMutationRoute::Branch(None))
        );
        assert_eq!(
            parse_slash_mutation_route("/title My chat"),
            Some(SlashMutationRoute::Title("My chat".into()))
        );
        assert_eq!(
            parse_slash_mutation_route("/model gpt-5 --provider openai"),
            Some(SlashMutationRoute::Model {
                model: "gpt-5".into(),
                provider: Some("openai".into()),
            })
        );
        assert_eq!(
            parse_slash_mutation_route("/model gpt-5 --global"),
            None
        );
        assert_eq!(
            parse_slash_mutation_route("/reasoning high"),
            Some(SlashMutationRoute::Reasoning("high".into()))
        );
        assert_eq!(
            parse_slash_mutation_route("/reasoning auto"),
            Some(SlashMutationRoute::Reasoning("".into()))
        );
        assert_eq!(
            parse_slash_mutation_route("/reasoning off"),
            Some(SlashMutationRoute::Reasoning("none".into()))
        );
        assert_eq!(parse_slash_mutation_route("/help"), None);
    }

    #[test]
    fn format_notification_preview_strips_markdown_and_truncates() {
        let (title, body) = format_notification_preview(
            "Build Fix",
            Some("## Done\n- Updated **config** with `foo`\n```rust\nfn x(){}\n```\nAll tests pass."),
        );
        assert_eq!(title, "Response in Build Fix");
        assert!(body.contains("Done Updated config with foo All tests pass."));
        assert!(!body.contains("```"));
        assert!(!body.contains("**"));

        let long = "x".repeat(300);
        let (_, long_body) = format_notification_preview("", Some(&long));
        assert!(long_body.chars().count() <= 180);
        assert!(long_body.ends_with('…'));

        let (empty_title, empty_body) = format_notification_preview("Chat", None);
        assert_eq!(empty_title, "Response in Chat");
        assert_eq!(empty_body, "Response ready.");
    }
}
