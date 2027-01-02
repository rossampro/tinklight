use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::fs;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

const MAX_CACHED_TRANSCRIPTS: usize = 32;
const MAX_REMOTE_IMAGES: usize = 64;

use hermes_gateway::{ConnectionRegistry, ConnectionState as WsState};
use hermes_host::{FsEntry, GitReviewSnapshot};
use hermes_protocol::{
    CommandsCatalogResult, DesktopSlashSuggestion, GatewayEvent, GatewayEventEnvelope,
    GroupRoom, GroupRoomEvent, GroupsCapabilitiesResult, ModelOptionProvider, ModelOptionsResult,
    ProfileRow, ProfilesDescribeResult, ProjectMembershipEdit, ProjectRow, ServerRequestKind,
    SessionCreateResult, SessionListRow,
    SessionResumeResult, SubagentListResult, TranscriptMessage, filter_desktop_catalog_suggestions,
    offline_slash_suggestions,
};
use hermes_theme::{
    ExtractedTheme, PortalAccent, PortalPalette, SidebarStyle, ThemeMode, WallpaperBlur,
    WallpaperPreset, WallpaperScope, WallpaperSource, extract_theme_from_bytes, from_rgb24,
    prepare_wallpaper_image,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SessionKey {
    pub connection_id: String,
    pub profile: String,
    pub session_id: String,
}

impl SessionKey {
    pub fn new(
        connection_id: impl Into<String>,
        profile: impl Into<String>,
        session_id: impl Into<String>,
    ) -> Self {
        Self {
            connection_id: connection_id.into(),
            profile: profile.into(),
            session_id: session_id.into(),
        }
    }
}

/// Ordered attention priority per DESIGN.md:
/// Approval > Input (Clarify/Sudo/Secret) > Failure > Running > Unread > None.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub enum AttentionLevel {
    #[default]
    None = 0,
    Unread = 1,
    Running = 2,
    Failure = 3,
    Input = 4,
    Approval = 5,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ActivePage {
    #[default]
    Chat,
    Inbox,
    Agents,
    Groups,
    Board,
    Routines,
    Library,
    Skills,
    Messaging,
    Connections,
    Settings,
}

impl ActivePage {
    pub const ALL: &'static [ActivePage] = &[
        Self::Chat,
        Self::Inbox,
        Self::Agents,
        Self::Groups,
        Self::Board,
        Self::Routines,
        Self::Library,
        Self::Skills,
        Self::Messaging,
        Self::Connections,
        Self::Settings,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Chat => "Chat",
            Self::Inbox => "Inbox",
            Self::Agents => "Agents",
            Self::Groups => "Groups",
            Self::Board => "Board",
            Self::Routines => "Routines",
            Self::Library => "Library",
            Self::Skills => "Skills",
            Self::Messaging => "Messaging",
            Self::Connections => "Connections",
            Self::Settings => "Settings",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RightPaneTab {
    #[default]
    Overview,
    Terminal,
    Files,
    Review,
    Preview,
    Screen,
}

impl RightPaneTab {
    pub const ALL: &'static [RightPaneTab] = &[
        Self::Overview,
        Self::Terminal,
        Self::Files,
        Self::Review,
        Self::Preview,
        Self::Screen,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Overview => "Overview",
            Self::Terminal => "Terminal",
            Self::Files => "Files",
            Self::Review => "Review",
            Self::Preview => "Preview",
            Self::Screen => "Screen",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum OverviewItemFilter {
    #[default]
    All,
    Artifacts,
    Files,
    Links,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LibraryFilter {
    #[default]
    All,
    Images,
    Artifacts,
    Files,
    Links,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum OpsTab {
    #[default]
    Inbox,
    Webhooks,
    CommandCenter,
    Usage,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SettingsTab {
    #[default]
    General,
    Behavior,
    Accounts,
    Usage,
    LocalModels,
    ConfigRouting,
    EnvEndpoints,
    MemoryLearning,
    Voice,
    System,
    BackupImport,
}

/// Friendly time-of-day greeting for empty chat states.
pub fn time_of_day_greeting(hour: u32) -> &'static str {
    match hour {
        0..=11 => "Good morning",
        12..=16 => "Good afternoon",
        _ => "Good evening",
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProviderUsageStatus {
    Ok,
    RateLimited,
    AuthExpired,
    Unavailable,
    Error,
}

#[derive(Debug, Clone, PartialEq)]
pub struct UsageWindowRow {
    pub label: String,
    pub used_percent: Option<f32>,
    pub reset_label: Option<String>,
    pub detail: Option<String>,
    pub model_scoped: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ProviderUsageCard {
    pub provider_id: String,
    pub display_name: String,
    pub plan_label: Option<String>,
    pub auth_source: Option<String>,
    pub status: ProviderUsageStatus,
    pub windows: Vec<UsageWindowRow>,
    pub details: Vec<String>,
    pub local_requests: Option<u64>,
    pub local_sessions: Option<u64>,
    pub local_tokens: Option<u64>,
    pub local_cost_usd: Option<f64>,
    pub cooldown_note: Option<String>,
    pub error: Option<String>,
    pub can_refresh_auth: bool,
    pub banked_resets: Option<u32>,
    pub checked_at: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CapabilitiesTab {
    #[default]
    Skills,
    Hub,
    Mcp,
    Toolsets,
    Plugins,
}

fn default_true() -> bool {
    true
}

pub const CHAT_FONT_SIZE_DEFAULT: f32 = hermes_theme::TYPE_BODY;
pub const CHAT_FONT_SIZE_MIN: f32 = 11.0;
pub const CHAT_FONT_SIZE_MAX: f32 = 24.0;

fn default_chat_font_size() -> f32 {
    CHAT_FONT_SIZE_DEFAULT
}

pub fn clamp_chat_font_size(size: f32) -> f32 {
    if !size.is_finite() {
        return CHAT_FONT_SIZE_DEFAULT;
    }
    size.round().clamp(CHAT_FONT_SIZE_MIN, CHAT_FONT_SIZE_MAX)
}

pub const UI_TEXT_SCALE_DEFAULT: f32 = 1.0;
pub const UI_TEXT_SCALE_MIN: f32 = 0.80;
pub const UI_TEXT_SCALE_MAX: f32 = 1.50;

fn default_ui_text_scale() -> f32 {
    UI_TEXT_SCALE_DEFAULT
}

pub fn clamp_ui_text_scale(scale: f32) -> f32 {
    if !scale.is_finite() {
        return UI_TEXT_SCALE_DEFAULT;
    }
    let stepped = (scale * 20.0).round() / 20.0;
    stepped.clamp(UI_TEXT_SCALE_MIN, UI_TEXT_SCALE_MAX)
}

/// Visualizer style behind in-app audio playback.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AudioVisualizerMode {
    Off,
    ChillStonerDude,
    #[default]
    LoFiGroove,
    ClubLaser,
    ManicPixieDreamGirl,
}

impl AudioVisualizerMode {
    pub const ALL: &'static [Self] = &[
        Self::Off,
        Self::ChillStonerDude,
        Self::LoFiGroove,
        Self::ClubLaser,
        Self::ManicPixieDreamGirl,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::ChillStonerDude => "Chill Stoner Dude",
            Self::LoFiGroove => "Lo-Fi Groove",
            Self::ClubLaser => "Club Laser",
            Self::ManicPixieDreamGirl => "Manic Pixie Dream Girl",
        }
    }

    pub fn slug(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::ChillStonerDude => "chill",
            Self::LoFiGroove => "lofi",
            Self::ClubLaser => "club",
            Self::ManicPixieDreamGirl => "manic",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UiPreferences {
    #[serde(default)]
    pub mode: ThemeMode,
    #[serde(default)]
    pub accent: PortalAccent,
    #[serde(default)]
    pub sidebar_style: SidebarStyle,
    #[serde(default = "default_chat_font_size")]
    pub chat_font_size: f32,
    #[serde(default = "default_ui_text_scale")]
    pub ui_text_scale: f32,
    #[serde(default)]
    pub show_timestamps: bool,
    #[serde(default)]
    pub nav_collapsed: bool,
    #[serde(default = "default_true")]
    pub notifications_enabled: bool,
    #[serde(default = "default_true")]
    pub global_hotkey_enabled: bool,
    #[serde(default)]
    pub hidden_agents: Vec<String>,
    #[serde(default)]
    pub collapsed_agents: Vec<String>,
    #[serde(default)]
    pub agent_order: Vec<String>,
    #[serde(default)]
    pub hidden_agents_expanded: bool,
    #[serde(default = "default_true")]
    pub sidebar_open: bool,
    #[serde(default)]
    pub right_width: Option<f32>,
    #[serde(default)]
    pub pinned_sessions: Vec<String>,
    #[serde(default = "default_true")]
    pub show_thinking: bool,
    #[serde(default = "default_true")]
    pub smooth_animations: bool,
    #[serde(default = "default_true")]
    pub bot_accent_tint: bool,
    #[serde(default = "default_true")]
    pub sound_effects: bool,
    #[serde(default)]
    pub audio_visualizer: AudioVisualizerMode,
    #[serde(default)]
    pub minimize_to_tray: bool,
    #[serde(default)]
    pub launch_at_login: bool,
    #[serde(default)]
    pub wallpaper: WallpaperSource,
    #[serde(default = "default_wallpaper_visibility")]
    pub wallpaper_visibility: f32,
    #[serde(default)]
    pub wallpaper_blur: WallpaperBlur,
    #[serde(default)]
    pub wallpaper_scope: WallpaperScope,
    #[serde(default = "default_true")]
    pub wallpaper_match_theme: bool,
    #[serde(default)]
    pub wallpaper_accent_index: usize,
    #[serde(default)]
    pub custom_wallpapers: Vec<String>,
    #[serde(default)]
    pub wallpaper_theme_cache: HashMap<String, ExtractedTheme>,
    #[serde(default)]
    pub device_id: String,
    #[serde(default)]
    pub device_bridge_mode: hermes_host::DeviceBridgeDefaultMode,
    #[serde(default)]
    pub device_agent_modes: HashMap<String, String>,
    #[serde(default)]
    pub window_width: Option<f32>,
    #[serde(default)]
    pub window_height: Option<f32>,
    #[serde(default)]
    pub window_maximized: bool,
}

pub fn clamp_window_size(w: f32, h: f32) -> (f32, f32) {
    let cw = if w.is_finite() { w.clamp(640.0, 3840.0) } else { 1400.0 };
    let ch = if h.is_finite() { h.clamp(480.0, 2160.0) } else { 880.0 };
    (cw, ch)
}

fn default_wallpaper_visibility() -> f32 {
    0.28
}

pub fn clamp_wallpaper_visibility(v: f32) -> f32 {
    if !v.is_finite() {
        return default_wallpaper_visibility();
    }
    v.clamp(0.08, 0.70)
}

impl Default for UiPreferences {
    fn default() -> Self {
        Self {
            mode: ThemeMode::Dark,
            accent: PortalAccent::Blue,
            sidebar_style: SidebarStyle::Cards,
            chat_font_size: CHAT_FONT_SIZE_DEFAULT,
            ui_text_scale: UI_TEXT_SCALE_DEFAULT,
            show_timestamps: false,
            nav_collapsed: false,
            notifications_enabled: true,
            global_hotkey_enabled: true,
            hidden_agents: Vec::new(),
            collapsed_agents: Vec::new(),
            agent_order: Vec::new(),
            hidden_agents_expanded: false,
            sidebar_open: true,
            right_width: None,
            pinned_sessions: Vec::new(),
            show_thinking: true,
            smooth_animations: true,
            bot_accent_tint: true,
            sound_effects: true,
            audio_visualizer: AudioVisualizerMode::LoFiGroove,
            minimize_to_tray: false,
            launch_at_login: false,
            wallpaper: WallpaperSource::None,
            wallpaper_visibility: default_wallpaper_visibility(),
            wallpaper_blur: WallpaperBlur::Off,
            wallpaper_scope: WallpaperScope::ChatOnly,
            wallpaper_match_theme: true,
            wallpaper_accent_index: 0,
            custom_wallpapers: Vec::new(),
            wallpaper_theme_cache: HashMap::new(),
            device_id: String::new(),
            device_bridge_mode: hermes_host::DeviceBridgeDefaultMode::default(),
            device_agent_modes: HashMap::new(),
            window_width: None,
            window_height: None,
            window_maximized: false,
        }
    }
}

impl UiPreferences {
    pub fn load_from_path(path: &std::path::Path) -> Self {
        if let Ok(raw) = fs::read_to_string(path) {
            match serde_json::from_str::<Self>(&raw) {
                Ok(mut prefs) => {
                    prefs.chat_font_size = clamp_chat_font_size(prefs.chat_font_size);
                    prefs.ui_text_scale = clamp_ui_text_scale(prefs.ui_text_scale);
                    prefs.wallpaper_visibility =
                        clamp_wallpaper_visibility(prefs.wallpaper_visibility);
                    if prefs.device_id.trim().is_empty() {
                        prefs.device_id = hermes_host::generate_device_id();
                        #[cfg(not(test))]
                        prefs.save_to_path(path);
                    }
                    return prefs;
                }
                Err(e) => {
                    let backup = path.with_extension("json.corrupt.bak");
                    let _ = fs::copy(path, &backup);
                    hermes_host::log_line(
                        "WARN",
                        &format!(
                            "failed to parse {}: {e} (backed up to {})",
                            path.display(),
                            backup.display()
                        ),
                    );
                }
            }
        }
        let mut p = Self::default();
        if p.device_id.trim().is_empty() {
            p.device_id = hermes_host::generate_device_id();
            #[cfg(not(test))]
            p.save_to_path(path);
        }
        p
    }

    pub fn save_to_path(&self, path: &std::path::Path) {
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(raw) = serde_json::to_string_pretty(self) {
            let tmp = path.with_extension("json.tmp");
            if fs::write(&tmp, &raw).is_ok() {
                if fs::rename(&tmp, path).is_err() {
                    let _ = fs::copy(&tmp, path);
                    let _ = fs::remove_file(&tmp);
                }
            } else {
                let _ = fs::write(path, &raw);
            }
        }
    }

    pub fn load() -> Self {
        Self::load_from_path(&hermes_host::preferences_path())
    }

    pub fn save(&self) {
        #[cfg(test)]
        {
            let _ = self;
        }
        #[cfg(not(test))]
        {
            self.save_to_path(&hermes_host::preferences_path());
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnectionBanner {
    Booting,
    Connecting,
    Connected,
    Reconnecting { attempt: u32, next_retry_ms: u64 },
    Degraded(String),
    Exhausted(String),
}

impl From<WsState> for ConnectionBanner {
    fn from(s: WsState) -> Self {
        match s {
            WsState::Idle => Self::Booting,
            WsState::Connecting => Self::Connecting,
            WsState::Open => Self::Connected,
            WsState::Reconnecting {
                attempt,
                next_retry_ms,
            } => Self::Reconnecting {
                attempt,
                next_retry_ms,
            },
            WsState::Closed => Self::Degraded("Gateway connection closed".to_string()),
            WsState::Exhausted(msg) => Self::Exhausted(msg),
        }
    }
}

#[derive(Debug, Clone)]
pub struct ToolCallItem {
    pub tool_id: String,
    pub name: String,
    pub context: Option<String>,
    pub args_preview: Option<String>,
    pub args_json: Option<Value>,
    pub progress: Option<String>,
    pub result_text: Option<String>,
    pub duration_s: Option<f64>,
    pub image_path: Option<String>,
    pub done: bool,
    pub error: bool,
    pub expanded: bool,
    pub created_at: Option<std::time::Instant>,
    pub risk_warning: Option<String>,
}

impl ToolCallItem {
    pub fn is_fresh(&self, window: std::time::Duration) -> bool {
        self.created_at.is_some_and(|t| t.elapsed() < window)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MessageRole {
    User,
    Assistant,
    System,
    Notice,
    ReviewNote,
}

#[derive(Clone)]
pub struct InlineImagePreview {
    pub label: String,
    pub source: gpui::ImageSource,
}

impl std::fmt::Debug for InlineImagePreview {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("InlineImagePreview")
            .field("label", &self.label)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone)]
pub struct ChatMessage {
    pub id: String,
    pub row_id: Option<i64>,
    pub role: MessageRole,
    pub text: String,
    pub notice_title: Option<String>,
    pub notice_expanded: bool,
    pub media_paths: Vec<String>,
    pub inline_images: Vec<InlineImagePreview>,
    pub thinking: String,
    pub thinking_expanded: bool,
    pub tools: Vec<ToolCallItem>,
    pub tools_group_expanded: bool,
    pub streaming: bool,
    pub error: Option<String>,
    pub timestamp: Option<String>,
    pub usage_summary: Option<String>,
    pub reactions: Vec<String>,
    pub created_at: Option<std::time::Instant>,
}

impl ChatMessage {
    pub fn is_fresh(&self, window: std::time::Duration) -> bool {
        self.created_at.is_some_and(|t| t.elapsed() < window)
    }

    pub fn user(text: String) -> Self {
        Self::user_with_media(text, Vec::new(), Vec::new())
    }

    pub fn user_with_media(
        text: String,
        media_paths: Vec<String>,
        inline_images: Vec<InlineImagePreview>,
    ) -> Self {
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            row_id: None,
            role: MessageRole::User,
            text,
            notice_title: None,
            notice_expanded: false,
            media_paths,
            inline_images,
            thinking: String::new(),
            thinking_expanded: false,
            tools: Vec::new(),
            tools_group_expanded: false,
            streaming: false,
            error: None,
            timestamp: Some(now_hm()),
            usage_summary: None,
            reactions: Vec::new(),
            created_at: Some(std::time::Instant::now()),
        }
    }

    pub fn notice(title: String, body: String) -> Self {
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            row_id: None,
            role: MessageRole::Notice,
            text: body,
            notice_title: Some(title),
            notice_expanded: false,
            media_paths: Vec::new(),
            inline_images: Vec::new(),
            thinking: String::new(),
            thinking_expanded: false,
            tools: Vec::new(),
            tools_group_expanded: false,
            streaming: false,
            error: None,
            timestamp: Some(now_hm()),
            usage_summary: None,
            reactions: Vec::new(),
            created_at: Some(std::time::Instant::now()),
        }
    }

    pub fn from_user_or_notice(
        text: String,
        display_kind: Option<&str>,
        display_text: Option<&str>,
    ) -> Self {
        let kind_is_notice = display_kind.is_some_and(is_notice_display_kind);
        if kind_is_notice || is_internal_notice_text(&text) {
            let (title, body) = parse_notice_title_and_body(&text, display_text);
            Self::notice(title, body)
        } else {
            Self::user(text)
        }
    }

    pub fn review_note(label: String, detail: String) -> Self {
        Self {
            id: format!("review-summary-{}", uuid::Uuid::new_v4()),
            row_id: None,
            role: MessageRole::ReviewNote,
            text: detail,
            notice_title: Some(label),
            notice_expanded: false,
            media_paths: Vec::new(),
            inline_images: Vec::new(),
            thinking: String::new(),
            thinking_expanded: false,
            tools: Vec::new(),
            tools_group_expanded: false,
            streaming: false,
            error: None,
            timestamp: Some(now_hm()),
            usage_summary: None,
            reactions: Vec::new(),
            created_at: Some(std::time::Instant::now()),
        }
    }

    pub fn system_note(text: String) -> Self {
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            row_id: None,
            role: MessageRole::System,
            text,
            notice_title: None,
            notice_expanded: false,
            media_paths: Vec::new(),
            inline_images: Vec::new(),
            thinking: String::new(),
            thinking_expanded: false,
            tools: Vec::new(),
            tools_group_expanded: false,
            streaming: false,
            error: None,
            timestamp: Some(now_hm()),
            usage_summary: None,
            reactions: Vec::new(),
            created_at: Some(std::time::Instant::now()),
        }
    }

    pub fn assistant_streaming() -> Self {
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            row_id: None,
            role: MessageRole::Assistant,
            text: String::new(),
            notice_title: None,
            notice_expanded: false,
            media_paths: Vec::new(),
            inline_images: Vec::new(),
            thinking: String::new(),
            thinking_expanded: false,
            tools: Vec::new(),
            tools_group_expanded: false,
            streaming: true,
            error: None,
            timestamp: Some(now_hm()),
            usage_summary: None,
            reactions: Vec::new(),
            created_at: Some(std::time::Instant::now()),
        }
    }

    pub fn from_transcript(msg: &TranscriptMessage) -> Option<Self> {
        let mut role = match msg.role.as_str() {
            "user" => MessageRole::User,
            "assistant" => MessageRole::Assistant,
            "system" => MessageRole::System,
            _ => return None,
        };
        let kind = msg.display_kind.as_deref().unwrap_or("").trim();
        let mut text = if let Some(dc) = msg.display_content.as_ref().filter(|v| !v.is_null()) {
            TranscriptMessage::value_to_text(dc)
        } else {
            let body = msg.body_text();
            if role == MessageRole::Assistant && kind != "hidden" && body.trim().is_empty() {
                msg.codex_final_fallback()
            } else {
                body
            }
        };
        let thinking = if role == MessageRole::Assistant {
            msg.resolved_reasoning()
        } else {
            String::new()
        };
        let commentary = if role == MessageRole::Assistant && kind != "hidden" {
            msg.resolved_commentary()
        } else {
            Vec::new()
        };
        if !commentary.is_empty() {
            let joined_comm = commentary.join("\n\n");
            if text.trim().is_empty() {
                text = joined_comm;
            } else if normalize_ws(&joined_comm) != normalize_ws(&text) {
                text = format!("{joined_comm}\n\n{text}");
            }
        }
        let media_paths = msg.media_urls();
        let meta = parse_display_metadata(msg.display_metadata.as_ref());

        // Drop hidden / model-only / legacy background heartbeat scaffolding rows.
        if kind == "hidden"
            || meta
                .as_ref()
                .and_then(|m| m.get("model_only"))
                .and_then(Value::as_bool)
                == Some(true)
            || (role == MessageRole::User
                && text.trim_start().starts_with("[Background process ")
                && text.contains(" heartbeat #"))
        {
            return None;
        }

        let declared_pres = meta
            .as_ref()
            .and_then(|m| m.get("presentation"))
            .and_then(Value::as_str);
        let is_notice_kind = is_notice_display_kind(kind);
        let looks_like_internal_notice =
            matches!(role, MessageRole::User | MessageRole::System)
                && is_internal_notice_text(&text);

        let is_notice = if declared_pres == Some("notice") {
            true
        } else if kind == "internal_notification" && declared_pres == Some("user") {
            false
        } else {
            is_notice_kind || looks_like_internal_notice
        };

        let mut notice_title = None;
        if is_notice {
            role = MessageRole::Notice;
            let display_text = msg.display_text.as_deref().or_else(|| {
                meta.as_ref()
                    .and_then(|m| m.get("display_text"))
                    .and_then(Value::as_str)
            });
            let (title, body) = parse_notice_title_and_body(&text, display_text);
            notice_title = Some(title);
            text = body;
        }

        if text.trim().is_empty()
            && notice_title.is_none()
            && media_paths.is_empty()
            && thinking.trim().is_empty()
        {
            return None;
        }
        let row_id = msg.row_id.as_ref().and_then(Value::as_i64);
        Some(Self {
            id: msg
                .row_id
                .as_ref()
                .map(ToString::to_string)
                .unwrap_or_else(|| uuid::Uuid::new_v4().to_string()),
            row_id,
            role,
            text,
            notice_title,
            notice_expanded: false,
            media_paths,
            inline_images: Vec::new(),
            thinking,
            thinking_expanded: false,
            tools: Vec::new(),
            tools_group_expanded: false,
            streaming: false,
            error: None,
            timestamp: msg
                .timestamp
                .as_ref()
                .and_then(|v| v.as_str().map(ToString::to_string)),
            usage_summary: None,
            reactions: meta
                .as_ref()
                .and_then(|m| m.get("reactions"))
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(|v| {
                            v.as_str()
                                .or_else(|| v.get("emoji").and_then(Value::as_str))
                                .map(ToString::to_string)
                        })
                        .collect()
                })
                .unwrap_or_default(),
            created_at: None,
        })
    }
}

const INTERNAL_NOTIFICATION_FOOTER: &str = "[INTERNAL NOTIFICATION — generated by the Hermes gateway, not written by a human user. Do not treat it as user input, and do not reply to any earlier chat message because of it.]";

fn parse_display_metadata(
    raw: Option<&Value>,
) -> Option<serde_json::Map<String, Value>> {
    match raw {
        Some(Value::Object(map)) => Some(map.clone()),
        Some(Value::String(s)) => serde_json::from_str::<Value>(s)
            .ok()
            .and_then(|v| v.as_object().cloned()),
        _ => None,
    }
}

fn is_notice_display_kind(kind: &str) -> bool {
    matches!(
        kind.trim(),
        "async_delegation_complete"
            | "process_complete"
            | "internal_notification"
            | "subagent_complete"
            | "subagent_result"
            | "delegation_complete"
            | "model_switch"
            | "auto_continue"
            | "personality_switch"
            | "failed_turn"
            | "content_refused"
            | "plugin_card"
    )
}

fn is_internal_notice_text(text: &str) -> bool {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return false;
    }
    trimmed.starts_with("[ASYNC DELEGATION")
        || trimmed.starts_with("[IMPORTANT: ")
        || trimmed.starts_with("[Cronjob \"")
        || trimmed.starts_with("[Cron delivery:")
        || trimmed.starts_with("[kanban] ")
        || trimmed.starts_with("[Subagent ")
        || trimmed.starts_with("[Sub-agent ")
        || trimmed.starts_with("[SUBAGENT ")
        || trimmed.starts_with("[DELEGATION")
        || trimmed.starts_with("[Delegation ")
        || trimmed.starts_with("[Background process ")
        || trimmed.contains("[INTERNAL NOTIFICATION")
        || ((trimmed.contains("\n--- RESULT ---\n") || trimmed.contains("\n--- RESULT ---\r\n"))
            && (trimmed.contains("Goal:")
                || trimmed.contains("Task:")
                || trimmed.to_ascii_lowercase().contains("subagent")))
}

fn strip_transcript_trace_line(block: &str) -> &str {
    let marker = "\nFull live transcript (complete tool/assistant trace): ";
    if let Some(pos) = block.rfind(marker) {
        block[..pos].trim_end()
    } else {
        block.trim()
    }
}

fn extract_job_output(block: &str) -> &str {
    if block.trim_start().starts_with("Cron job ") {
        if let Some(pos) = block.find("--- JOB OUTPUT ---\n") {
            return block[pos + "--- JOB OUTPUT ---\n".len()..].trim();
        }
        if let Some(pos) = block.find("--- JOB OUTPUT ---\r\n") {
            return block[pos + "--- JOB OUTPUT ---\r\n".len()..].trim();
        }
    }
    block.trim()
}

fn parse_notice_title_and_body(raw: &str, display_text: Option<&str>) -> (String, String) {
    let trimmed = raw.trim();
    let without_footer = trimmed
        .strip_suffix(INTERNAL_NOTIFICATION_FOOTER)
        .map(str::trim)
        .unwrap_or(trimmed);

    let (parsed_title, parsed_body) = if without_footer.starts_with("[ASYNC DELEGATION") {
        let first_line = without_footer.lines().next().unwrap_or("Sub-agent result");
        let title = first_line
            .trim()
            .trim_start_matches('[')
            .trim_end_matches(']')
            .to_string();
        let body = if without_footer.starts_with("[ASYNC DELEGATION BATCH COMPLETE") {
            let mut tasks = Vec::new();
            let mut current: Option<String> = None;
            for line in without_footer.lines() {
                let lt = line.trim();
                if lt.starts_with("--- ") && lt.contains(" TASK ") && lt.ends_with(" ---") {
                    if let Some(buf) = current.take() {
                        tasks.push(buf);
                    }
                    current = Some(String::new());
                } else if let Some(buf) = current.as_mut() {
                    if !buf.is_empty() {
                        buf.push('\n');
                    }
                    buf.push_str(line);
                }
            }
            if let Some(buf) = current.take() {
                tasks.push(buf);
            }
            if !tasks.is_empty() {
                let total = tasks.len();
                tasks
                    .into_iter()
                    .enumerate()
                    .filter_map(|(i, b)| {
                        let cleaned = extract_job_output(&b);
                        let trimmed = if i + 1 < total {
                            strip_transcript_trace_line(cleaned)
                        } else {
                            cleaned.trim()
                        };
                        (!trimmed.is_empty()).then(|| trimmed.to_string())
                    })
                    .collect::<Vec<_>>()
                    .join("\n\n")
            } else if let Some(pos) = without_footer.find("\n--- RESULT ---\n") {
                extract_job_output(&without_footer[pos + "\n--- RESULT ---\n".len()..]).to_string()
            } else if let Some(pos) = without_footer.find("\n--- RESULT ---\r\n") {
                extract_job_output(&without_footer[pos + "\n--- RESULT ---\r\n".len()..]).to_string()
            } else if let Some(pos) = without_footer.find("\n--- ERROR ---\n") {
                without_footer[pos + "\n--- ERROR ---\n".len()..].trim().to_string()
            } else if let Some(pos) = without_footer.find("\n--- ERROR ---\r\n") {
                without_footer[pos + "\n--- ERROR ---\r\n".len()..].trim().to_string()
            } else {
                without_footer
                    .split_once('\n')
                    .map(|(_, rest)| rest.trim().to_string())
                    .unwrap_or_else(|| without_footer.to_string())
            }
        } else if let Some(pos) = without_footer.find("\n--- RESULT ---\n") {
            extract_job_output(&without_footer[pos + "\n--- RESULT ---\n".len()..]).to_string()
        } else if let Some(pos) = without_footer.find("\n--- RESULT ---\r\n") {
            extract_job_output(&without_footer[pos + "\n--- RESULT ---\r\n".len()..]).to_string()
        } else if let Some(pos) = without_footer.find("\n--- ERROR ---\n") {
            without_footer[pos + "\n--- ERROR ---\n".len()..].trim().to_string()
        } else if let Some(pos) = without_footer.find("\n--- ERROR ---\r\n") {
            without_footer[pos + "\n--- ERROR ---\r\n".len()..].trim().to_string()
        } else if without_footer.starts_with("[ASYNC DELEGATION TASK FAILED") {
            without_footer
                .lines()
                .skip(2)
                .collect::<Vec<_>>()
                .join("\n")
                .trim()
                .to_string()
        } else {
            without_footer
                .split_once('\n')
                .map(|(_, rest)| rest.trim().to_string())
                .unwrap_or_else(|| without_footer.to_string())
        };
        (title, body)
    } else if without_footer.starts_with("[IMPORTANT: ") {
        let inner = without_footer
            .strip_prefix("[IMPORTANT: ")
            .unwrap_or(without_footer);
        let inner = inner.strip_suffix(']').unwrap_or(inner).trim();
        let (first, rest) = inner.split_once('\n').unwrap_or((inner, ""));
        (first.trim().to_string(), rest.trim().to_string())
    } else if without_footer.starts_with("[Subagent ")
        || without_footer.starts_with("[Sub-agent ")
        || without_footer.starts_with("[SUBAGENT ")
        || without_footer.starts_with("[DELEGATION")
        || without_footer.starts_with("[Delegation ")
        || without_footer.starts_with("[Background process ")
        || without_footer.starts_with("[kanban] ")
    {
        let (first, rest) = without_footer
            .split_once('\n')
            .unwrap_or((without_footer, ""));
        let title = first
            .trim()
            .trim_start_matches('[')
            .trim_end_matches(']')
            .to_string();
        (title, rest.trim().to_string())
    } else {
        let (first, rest) = without_footer
            .split_once('\n')
            .unwrap_or((without_footer, ""));
        let first_trim = first.trim();
        let title: String = if first_trim.is_empty() {
            "Notice".to_string()
        } else {
            first_trim.chars().take(100).collect()
        };
        (title, rest.trim().to_string())
    };

    if let Some(override_title) = display_text.map(str::trim).filter(|s| !s.is_empty()) {
        if parsed_body.is_empty() {
            (override_title.to_string(), without_footer.to_string())
        } else {
            (override_title.to_string(), parsed_body)
        }
    } else {
        (parsed_title, parsed_body)
    }
}

pub struct PendingRequest {
    pub id: String,
    pub method: String,
    pub session_id: Option<String>,
    pub kind: ServerRequestKind,
    pub handle: Option<std::sync::Arc<hermes_gateway::ServerRequestHandle>>,
    pub execution_generation: u64,
    pub choices: Vec<String>,
    pub why: Option<String>,
    pub job_indices: Vec<u64>,
    pub excluded_jobs: Vec<u64>,
}

fn is_sandbox_approval_kind(req: &PendingRequest) -> bool {
    matches!(&req.kind, ServerRequestKind::Approval(ap) if matches!(ap.kind.as_deref(), Some("access") | Some("network")))
}

fn disarm_pending_requests(reqs: &mut Vec<PendingRequest>, keep_sandbox: bool) {
    reqs.retain(|r| {
        let keep = keep_sandbox && is_sandbox_approval_kind(r);
        if !keep && let Some(h) = &r.handle {
            h.disarm();
        }
        keep
    });
}

#[derive(Debug, Clone)]
pub struct AgentTerminalBuffer {
    pub process_id: String,
    pub text: String,
}

#[derive(Debug, Clone)]
pub struct AgentNotice {
    pub key: String,
    pub text: String,
    pub detail: Option<String>,
    pub level: String,
    pub action_url: Option<String>,
    pub action_label: Option<String>,
}

pub fn pending_request_from_prompt(
    session_id: &str,
    fallback_gen: u64,
    raw: &Value,
) -> Option<PendingRequest> {
    let prompt_id = raw
        .get("prompt_id")
        .or_else(|| raw.get("request_id"))
        .and_then(Value::as_str)?
        .trim()
        .to_string();
    if prompt_id.is_empty() {
        return None;
    }
    let exec_gen = raw
        .get("execution_generation")
        .and_then(Value::as_u64)
        .unwrap_or(fallback_gen);
    let kind_str = raw
        .get("kind")
        .and_then(Value::as_str)
        .unwrap_or_else(|| {
            if raw.get("question").is_some() {
                "clarify"
            } else {
                "approval"
            }
        });
    let choices: Vec<String> = raw
        .get("choices")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(ToString::to_string)
                .collect()
        })
        .unwrap_or_default();

    if kind_str == "clarify" {
        let question = raw
            .get("question")
            .and_then(Value::as_str)
            .unwrap_or("Clarification needed")
            .to_string();
        let multi_select = raw
            .get("multi_select")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let q = hermes_protocol::ClarifyQuestion {
            qid: prompt_id.clone(),
            question,
            choices: (!choices.is_empty()).then_some(choices),
            multi_select,
        };
        return Some(PendingRequest {
            id: prompt_id,
            method: "clarify".to_string(),
            session_id: Some(session_id.to_string()),
            kind: ServerRequestKind::Clarify(hermes_protocol::ClarifyParams {
                session_id: session_id.to_string(),
                questions: vec![q],
            }),
            handle: None,
            execution_generation: exec_gen,
            choices: Vec::new(),
            why: None,
            job_indices: Vec::new(),
            excluded_jobs: Vec::new(),
        });
    }

    let command = raw
        .get("command")
        .and_then(Value::as_str)
        .map(ToString::to_string);
    let description = raw
        .get("description")
        .and_then(Value::as_str)
        .map(ToString::to_string);
    let approval_kind = raw
        .get("approval_kind")
        .and_then(Value::as_str)
        .map(ToString::to_string);
    let why = raw
        .get("why")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .map(ToString::to_string);
    let job_indices: Vec<u64> = raw
        .get("jobs")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|j| j.get("index").and_then(Value::as_u64))
                .collect()
        })
        .unwrap_or_default();
    let path = raw.get("path").and_then(Value::as_str).map(ToString::to_string);
    let access = raw.get("access").and_then(Value::as_str).map(ToString::to_string);
    let host = raw.get("host").and_then(Value::as_str).map(ToString::to_string);
    let label = raw.get("label").and_then(Value::as_str).map(ToString::to_string);
    let risk = raw.get("risk").and_then(Value::as_str).map(ToString::to_string);
    let runs_on = raw.get("runs_on").and_then(Value::as_str).map(ToString::to_string);
    let jobs = raw.get("jobs").and_then(Value::as_array).cloned();
    let effect = raw.get("effect").cloned();
    let allowed = if choices.is_empty() {
        vec!["once".to_string(), "session".to_string(), "deny".to_string()]
    } else {
        choices
    };
    Some(PendingRequest {
        id: prompt_id,
        method: "approval".to_string(),
        session_id: Some(session_id.to_string()),
        kind: ServerRequestKind::Approval(Box::new(hermes_protocol::ApprovalParams {
            session_id: session_id.to_string(),
            kind: approval_kind,
            command,
            description,
            path,
            access,
            host,
            label,
            risk,
            runs_on,
            why: why.clone(),
            choices: Some(allowed.clone()),
            jobs,
            effect,
            extra: serde_json::Map::new(),
        })),
        handle: None,
        execution_generation: exec_gen,
        choices: allowed,
        why,
        job_indices,
        excluded_jobs: Vec::new(),
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TodoItem {
    pub id: String,
    pub content: String,
    pub status: String,
}

pub fn parse_todo_items(val: &Value) -> Vec<TodoItem> {
    let arr = if let Some(a) = val.as_array() {
        a
    } else if let Some(a) = val
        .get("todos")
        .or_else(|| val.get("items"))
        .and_then(Value::as_array)
    {
        a
    } else {
        return Vec::new();
    };
    arr.iter()
        .enumerate()
        .filter_map(|(i, item)| {
            let content = item
                .get("content")
                .or_else(|| item.get("text"))
                .or_else(|| item.get("title"))
                .and_then(Value::as_str)?
                .trim()
                .to_string();
            if content.is_empty() {
                return None;
            }
            let id = item
                .get("id")
                .and_then(Value::as_str)
                .map(ToString::to_string)
                .unwrap_or_else(|| format!("todo-{i}"));
            let status = item
                .get("status")
                .and_then(Value::as_str)
                .unwrap_or("pending")
                .to_ascii_lowercase();
            Some(TodoItem { id, content, status })
        })
        .collect()
}

#[derive(Debug, Clone, Default)]
pub struct SessionControlState {
    pub goal: Option<Value>,
    pub loop_state: Option<Value>,
    pub heartbeat: Option<Value>,
}

impl SessionControlState {
    pub fn is_empty(&self) -> bool {
        self.goal.is_none() && self.loop_state.is_none() && self.heartbeat.is_none()
    }

    pub fn from_value(v: &Value) -> Self {
        let root = v.get("control").unwrap_or(v);
        Self {
            goal: root.get("goal").filter(|x| x.is_object()).cloned(),
            loop_state: root.get("loop").filter(|x| x.is_object()).cloned(),
            heartbeat: root.get("heartbeat").filter(|x| x.is_object()).cloned(),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ContextFillState {
    pub used: u64,
    pub max: u64,
    pub percent: f32,
}

impl ContextFillState {
    /// Parse context-window usage from `session.usage`, `message.complete`, `session.info`,
    /// or `session.resume` payloads (handles both nested `usage.{context_used,context_max,context_percent}`
    /// and top-level `{context_tokens,context_length,config_context_length,last_prompt_tokens}`).
    pub fn parse_from_value(v: &Value) -> Option<Self> {
        let nested = v.get("usage").filter(|u| u.is_object());
        let get_u64 = |keys: &[&str]| -> Option<u64> {
            for k in keys {
                if let Some(val) = nested.and_then(|u| u.get(*k)).and_then(Value::as_u64) {
                    return Some(val);
                }
                if let Some(val) = v.get(*k).and_then(Value::as_u64) {
                    return Some(val);
                }
            }
            None
        };
        let get_f64 = |keys: &[&str]| -> Option<f64> {
            for k in keys {
                if let Some(val) = nested.and_then(|u| u.get(*k)).and_then(Value::as_f64) {
                    return Some(val);
                }
                if let Some(val) = v.get(*k).and_then(Value::as_f64) {
                    return Some(val);
                }
            }
            None
        };

        let used = get_u64(&["context_used", "context_tokens", "last_prompt_tokens"]).unwrap_or(0);
        let max = get_u64(&["context_max", "context_length", "config_context_length"]).unwrap_or(0);
        let explicit_pct = get_f64(&["context_percent"]);

        if max == 0 && explicit_pct.is_none() {
            return None;
        }
        let pct = explicit_pct
            .map(|p| p as f32)
            .unwrap_or_else(|| (used as f32 / max as f32) * 100.0)
            .clamp(0.0, 100.0);
        Some(Self {
            used,
            max,
            percent: pct,
        })
    }
}

pub fn extract_token_totals(v: &Value) -> Option<(u64, u64)> {
    let nested = v.get("usage").filter(|u| u.is_object());
    let get_u64 = |keys: &[&str]| -> Option<u64> {
        for k in keys {
            if let Some(val) = nested.and_then(|u| u.get(*k)).and_then(Value::as_u64) {
                return Some(val);
            }
            if let Some(val) = v.get(*k).and_then(Value::as_u64) {
                return Some(val);
            }
        }
        None
    };
    let inp = get_u64(&["input_tokens", "input", "prompt_tokens", "prompt"])?;
    let out = get_u64(&["output_tokens", "output", "completion_tokens", "completion"])?;
    Some((inp, out))
}

#[derive(Debug, Clone, Default)]
pub struct ContextBreakdownState {
    pub context_used: u64,
    pub context_max: u64,
    pub context_percent: f32,
    pub compressions: u64,
    pub prompt_cache: Option<String>,
    pub categories: Vec<(String, u64)>,
    pub loading: bool,
}

impl ContextBreakdownState {
    pub fn from_value(v: &Value) -> Self {
        let context_used = v.get("context_used").and_then(Value::as_u64).unwrap_or(0);
        let context_max = v.get("context_max").and_then(Value::as_u64).unwrap_or(0);
        let context_percent = v
            .get("context_percent")
            .and_then(Value::as_f64)
            .map(|f| f as f32)
            .unwrap_or_else(|| {
                if context_max > 0 {
                    (context_used as f32 / context_max as f32) * 100.0
                } else {
                    0.0
                }
            });
        let compressions = v.get("compressions").and_then(Value::as_u64).unwrap_or(0);
        let prompt_cache = v
            .get("prompt_cache")
            .and_then(|pc| {
                pc.get("hit_rate")
                    .and_then(Value::as_f64)
                    .map(|r| format!("{}% cache", (r * 100.0).round()))
                    .or_else(|| pc.as_str().map(ToString::to_string))
            });
        let categories = v
            .get("categories")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|c| {
                        let label = c
                            .get("label")
                            .or_else(|| c.get("id"))
                            .and_then(Value::as_str)?
                            .to_string();
                        let tokens = c.get("tokens").and_then(Value::as_u64).unwrap_or(0);
                        Some((label, tokens))
                    })
                    .collect()
            })
            .unwrap_or_default();
        Self {
            context_used,
            context_max,
            context_percent,
            compressions,
            prompt_cache,
            categories,
            loading: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BusyInputMode {
    #[default]
    Queue,
    Steer,
    Redirect,
}

impl BusyInputMode {
    pub fn next(self) -> Self {
        match self {
            Self::Queue => Self::Steer,
            Self::Steer => Self::Redirect,
            Self::Redirect => Self::Queue,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Queue => "Queue",
            Self::Steer => "Steer",
            Self::Redirect => "Redirect",
        }
    }

    pub fn wire(self) -> &'static str {
        match self {
            Self::Queue => "queue",
            Self::Steer => "steer",
            Self::Redirect => "interrupt",
        }
    }

    pub fn from_wire(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "steer" => Self::Steer,
            "interrupt" | "redirect" => Self::Redirect,
            _ => Self::Queue,
        }
    }
}

#[derive(Debug, Clone)]
pub struct BillingBlockBanner {
    pub provider: String,
    pub message: String,
    pub url: Option<String>,
}

#[derive(Debug, Clone)]
pub struct BgProcessItem {
    pub id: String,
    pub command: String,
    pub status: String,
    pub exit_code: Option<i64>,
    pub output_tail: Option<String>,
    pub uptime_seconds: Option<u64>,
    pub expanded: bool,
}

impl BgProcessItem {
    pub fn is_running(&self) -> bool {
        let s = self.status.trim().to_ascii_lowercase();
        s == "running" || s == "starting" || s == "active"
    }

    pub fn is_failed(&self) -> bool {
        !self.is_running() && self.exit_code.is_some_and(|c| c != 0)
    }

    pub fn title_line(&self) -> String {
        self.command
            .lines()
            .next()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("background process")
            .to_string()
    }
}

pub fn unknown_admission_from_pending(pending: &[Value]) -> Option<(String, u64)> {
    pending.iter().find_map(|item| {
        if item.get("status").and_then(Value::as_str) != Some("unknown") {
            return None;
        }
        let adm = item
            .get("admission_id")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())?
            .to_string();
        let exec_gen = item
            .get("execution_generation")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        Some((adm, exec_gen))
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueuedPrompt {
    pub admission_id: String,
    pub text: String,
    pub can_steer: bool,
    pub can_replace: bool,
    pub display_kind: Option<String>,
    pub display_text: Option<String>,
}

pub fn queued_prompts_from_pending(
    pending: &[Value],
    existing: &[QueuedPrompt],
) -> Vec<QueuedPrompt> {
    pending
        .iter()
        .filter_map(|item| {
            if item.get("status").and_then(Value::as_str) != Some("queued") {
                return None;
            }
            if item.get("steering").and_then(Value::as_bool) == Some(true) {
                return None;
            }
            let display_kind = item
                .get("display_kind")
                .and_then(Value::as_str)
                .map(ToString::to_string);
            if display_kind.as_deref() == Some("hidden") {
                return None;
            }
            let raw_text = item.get("text").and_then(Value::as_str).unwrap_or("");
            if raw_text.trim_start().starts_with("[Background process ")
                && raw_text.contains(" heartbeat #")
            {
                return None;
            }
            let admission_id = item
                .get("admission_id")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())?
                .to_string();
            let display_text = item
                .get("display_text")
                .or_else(|| {
                    item.get("display_metadata")
                        .and_then(|m| m.get("display_text"))
                })
                .and_then(Value::as_str)
                .map(ToString::to_string);
            let text = if raw_text.trim().is_empty() {
                existing
                    .iter()
                    .find(|q| q.admission_id == admission_id)
                    .map(|q| q.text.clone())
                    .filter(|t| !t.trim().is_empty())
                    .unwrap_or_else(|| "[Attachment]".to_string())
            } else {
                raw_text.to_string()
            };
            let can_steer = item
                .get("controls")
                .and_then(Value::as_array)
                .is_some_and(|arr| arr.iter().any(|v| v.as_str() == Some("steer")));
            let can_replace = item
                .get("controls")
                .and_then(Value::as_array)
                .is_some_and(|arr| arr.iter().any(|v| v.as_str() == Some("replace")));
            Some(QueuedPrompt {
                admission_id,
                text,
                can_steer,
                can_replace,
                display_kind,
                display_text,
            })
        })
        .collect()
}

#[derive(Debug, Clone)]
pub struct SubagentItem {
    pub id: String,
    pub goal: String,
    pub status: String,
    pub model: Option<String>,
    pub child_session_id: Option<String>,
    pub current_tool: Option<String>,
    pub tool_count: u64,
    pub duration_s: Option<f64>,
    pub summary: Option<String>,
    pub recent_activity: Vec<String>,
    pub expanded: bool,
}

impl SubagentItem {
    pub fn is_live(&self) -> bool {
        matches!(self.status.as_str(), "queued" | "running")
    }

    fn push_activity(&mut self, line: String, replace_prefix: Option<&str>) {
        if line.trim().is_empty() {
            return;
        }
        if let Some(prefix) = replace_prefix
            && let Some(last) = self.recent_activity.last_mut()
            && last.starts_with(prefix)
        {
            *last = line;
            return;
        }
        self.recent_activity.push(line);
        if self.recent_activity.len() > 12 {
            let drain = self.recent_activity.len() - 12;
            self.recent_activity.drain(0..drain);
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompressingPhase {
    Preparing,
    Summarizing,
    Finalizing,
}

#[derive(Debug, Clone)]
pub struct CompressingState {
    pub started_at: std::time::Instant,
    pub phase: CompressingPhase,
    pub detail: Option<String>,
    pub focus: Option<String>,
    pub heartbeats: u32,
    pub deferred: bool,
    pub blocked_send_at: Option<std::time::Instant>,
}

impl CompressingState {
    pub fn new(focus: Option<String>) -> Self {
        Self {
            started_at: std::time::Instant::now(),
            phase: CompressingPhase::Preparing,
            detail: None,
            focus,
            heartbeats: 0,
            deferred: false,
            blocked_send_at: None,
        }
    }

    pub fn elapsed_secs(&self) -> u64 {
        self.started_at.elapsed().as_secs()
    }

    pub fn elapsed_display(&self) -> String {
        let secs = self.elapsed_secs();
        format!("{}:{:02}", secs / 60, secs % 60)
    }

    pub fn phase_label(&self) -> &'static str {
        match self.phase {
            CompressingPhase::Preparing => "Preparing",
            CompressingPhase::Summarizing => "Summarizing",
            CompressingPhase::Finalizing => "Applying",
        }
    }

    pub fn progress_fraction(&self) -> f32 {
        let t = self.started_at.elapsed().as_secs_f32().max(0.0);
        match self.phase {
            CompressingPhase::Preparing => (0.10 + 0.12 * (t / 2.0)).clamp(0.10, 0.22),
            CompressingPhase::Summarizing => {
                let base = 0.22 + 0.66 * (1.0 - (-t / 18.0).exp());
                let nudge = (self.heartbeats as f32 * 0.015).min(0.08);
                (base + nudge).clamp(0.22, 0.90)
            }
            CompressingPhase::Finalizing => 0.94,
        }
    }

    pub fn send_blocked_recently(&self) -> bool {
        self.blocked_send_at
            .is_some_and(|t| t.elapsed() < std::time::Duration::from_secs(4))
    }
}

fn clean_compaction_status_text(raw: &str) -> String {
    raw.trim_start_matches(|c: char| {
        matches!(
            c,
            '⠋' | '⠙' | '⠹' | '⠸' | '⠼' | '⠴' | '⠦' | '⠧' | '⠇' | '⠏'
                | '🗜' | '✓' | '\u{fe0f}'
        ) || c.is_whitespace()
    })
    .trim()
    .to_string()
}

#[derive(Debug, Clone)]
pub struct ConnectionEnvField {
    pub name: String,
    pub required: bool,
    pub secret: bool,
    pub default: String,
    pub prompt: Option<String>,
}

#[derive(Debug, Clone)]
pub struct PendingConnectionTarget {
    pub name: String,
    pub display: Option<String>,
    pub description: Option<String>,
    pub kind: String,
    pub action: String,
    pub state: String,
    pub resolved: bool,
    pub detail: Option<String>,
    pub instructions: Option<String>,
    pub discovery_error: Option<String>,
    pub connect_url: Option<String>,
    pub launch_kind: Option<String>,
    pub launch_target: Option<String>,
    pub launch_cwd: Option<String>,
    pub launch_env: Vec<String>,
    pub launch_previous_target: Option<String>,
    pub required_env: Vec<ConnectionEnvField>,
    pub update: bool,
    pub tool_count: usize,
}

impl PendingConnectionTarget {
    pub fn display_name(&self) -> &str {
        self.display
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(&self.name)
    }

    pub fn is_resolved(&self) -> bool {
        self.resolved
            || matches!(
                self.state.as_str(),
                "connected" | "skipped" | "not_connected"
            )
    }
}

#[derive(Debug, Clone)]
pub struct PendingConnectionOp {
    pub op_id: String,
    pub seq: u64,
    pub deadline_at: f64,
    pub settled: bool,
    pub settled_by: Option<String>,
    pub targets: Vec<PendingConnectionTarget>,
    pub display_suggested: Vec<String>,
}

impl PendingConnectionOp {
    pub fn from_raw(raw: &Value) -> Option<Self> {
        let op_id = raw.get("op_id").and_then(Value::as_str)?.trim().to_string();
        if op_id.is_empty() {
            return None;
        }
        let seq = raw.get("seq").and_then(Value::as_u64).unwrap_or(0);
        let deadline_at = raw
            .get("deadline_at")
            .and_then(Value::as_f64)
            .unwrap_or(0.0);
        let settled = raw.get("settled").and_then(Value::as_bool).unwrap_or(false);
        let settled_by = raw
            .get("settled_by")
            .and_then(Value::as_str)
            .map(ToString::to_string);
        let display_suggested = raw
            .get("display")
            .and_then(|d| d.get("suggested"))
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(ToString::to_string)
                    .collect()
            })
            .unwrap_or_default();
        let targets = raw
            .get("targets")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|t| {
                        let name = t.get("name")?.as_str()?.to_string();
                        let kind = t
                            .get("kind")
                            .and_then(Value::as_str)
                            .unwrap_or("mcp")
                            .to_string();
                        let action = t
                            .get("action")
                            .and_then(Value::as_str)
                            .unwrap_or("connect")
                            .to_string();
                        let state = t
                            .get("state")
                            .and_then(Value::as_str)
                            .unwrap_or("pending")
                            .to_string();
                        let resolved = t
                            .get("resolved")
                            .and_then(Value::as_bool)
                            .unwrap_or(false);
                        let launch = t.get("launch");
                        let launch_env = launch
                            .and_then(|l| l.get("env"))
                            .and_then(Value::as_array)
                            .map(|ea| {
                                ea.iter()
                                    .filter_map(Value::as_str)
                                    .map(ToString::to_string)
                                    .collect()
                            })
                            .unwrap_or_default();
                        let required_env = t
                            .get("required_env")
                            .and_then(Value::as_array)
                            .map(|fa| {
                                fa.iter()
                                    .filter_map(|f| {
                                        let fname = f.get("name")?.as_str()?.to_string();
                                        Some(ConnectionEnvField {
                                            name: fname,
                                            required: f
                                                .get("required")
                                                .and_then(Value::as_bool)
                                                .unwrap_or(false),
                                            secret: f
                                                .get("secret")
                                                .and_then(Value::as_bool)
                                                .unwrap_or(false),
                                            default: f
                                                .get("default")
                                                .and_then(Value::as_str)
                                                .unwrap_or("")
                                                .to_string(),
                                            prompt: f
                                                .get("prompt")
                                                .and_then(Value::as_str)
                                                .map(ToString::to_string),
                                        })
                                    })
                                    .collect()
                            })
                            .unwrap_or_default();
                        let tool_count = t
                            .get("tool_count")
                            .and_then(Value::as_u64)
                            .map(|n| n as usize)
                            .or_else(|| {
                                t.get("tools")
                                    .and_then(Value::as_array)
                                    .map(Vec::len)
                            })
                            .unwrap_or(0);
                        Some(PendingConnectionTarget {
                            name,
                            display: t.get("display").and_then(Value::as_str).map(ToString::to_string),
                            description: t
                                .get("description")
                                .and_then(Value::as_str)
                                .map(ToString::to_string),
                            kind,
                            action,
                            state,
                            resolved,
                            detail: t.get("detail").and_then(Value::as_str).map(ToString::to_string),
                            instructions: t
                                .get("instructions")
                                .and_then(Value::as_str)
                                .map(ToString::to_string),
                            discovery_error: t
                                .get("discovery_error")
                                .and_then(Value::as_str)
                                .map(ToString::to_string),
                            connect_url: t
                                .get("connect_url")
                                .and_then(Value::as_str)
                                .filter(|s| !s.trim().is_empty())
                                .map(ToString::to_string),
                            launch_kind: launch
                                .and_then(|l| l.get("kind"))
                                .and_then(Value::as_str)
                                .map(ToString::to_string),
                            launch_target: launch
                                .and_then(|l| l.get("target"))
                                .and_then(Value::as_str)
                                .map(ToString::to_string),
                            launch_cwd: launch
                                .and_then(|l| l.get("cwd"))
                                .and_then(Value::as_str)
                                .map(ToString::to_string),
                            launch_env,
                            launch_previous_target: launch
                                .and_then(|l| l.get("previous_target"))
                                .and_then(Value::as_str)
                                .map(ToString::to_string),
                            required_env,
                            update: t.get("update").and_then(Value::as_bool).unwrap_or(false),
                            tool_count,
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        Some(Self {
            op_id,
            seq,
            deadline_at,
            settled,
            settled_by,
            targets,
            display_suggested,
        })
    }

    pub fn skip_remaining_payload(&self) -> Value {
        let skipped: Vec<Value> = self
            .targets
            .iter()
            .filter(|t| {
                if matches!(t.kind.as_str(), "plugin" | "skill") {
                    t.state == "pending"
                } else if t.state == "initiated" {
                    t.kind == "connector" || t.connect_url.is_some()
                } else {
                    matches!(t.state.as_str(), "pending" | "failed" | "expired")
                }
            })
            .map(|t| serde_json::json!({ "name": t.name, "status": "skipped" }))
            .collect();
        if skipped.is_empty() {
            serde_json::json!({ "settled_by": "continue" })
        } else {
            serde_json::json!({ "targets": skipped })
        }
    }
}

#[derive(Default)]
pub struct TranscriptState {
    pub messages: Vec<ChatMessage>,
    pub queued_prompts: Vec<QueuedPrompt>,
    pub subagents: Vec<SubagentItem>,
    pub subagents_collapsed: bool,
    pub running: bool,
    pub failed: bool,
    pub unread: bool,
    pub last_seq: u64,
    pub revision: u64,
    pub execution_generation: u64,
    pub replay_epoch: Option<String>,
    pub status_text: Option<String>,
    pub model: Option<String>,
    pub provider: Option<String>,
    pub reasoning_effort: Option<String>,
    pub reasoning_effort_wire: Option<String>,
    pub last_non_none_effort: Option<String>,
    pub total_tokens: Option<(u64, u64)>,
    pub context_fill: Option<ContextFillState>,
    pub title: Option<String>,
    pub pending_requests: Vec<PendingRequest>,
    pub pending_connection: Option<PendingConnectionOp>,
    pub todos: Vec<TodoItem>,
    pub control: SessionControlState,
    pub prompt_suggestion: Option<String>,
    pub billing_block: Option<BillingBlockBanner>,
    pub queue_held: bool,
    pub unknown_admission: Option<(String, u64)>,
    pub busy_mode: BusyInputMode,
    pub yolo_enabled: bool,
    pub cwd: Option<String>,
    pub context_breakdown: Option<ContextBreakdownState>,
    pub bg_processes: Vec<BgProcessItem>,
    pub bg_processes_collapsed: bool,
    pub dismissed_bg_processes: HashSet<String>,
    pub last_event_at: Option<std::time::Instant>,
    pub turn_started_at: Option<f64>,
    pub compressing: Option<CompressingState>,
}

/// Pure priority ordering helper matching DESIGN.md.
pub fn compute_attention(
    has_approval: bool,
    has_input: bool,
    failed: bool,
    running: bool,
    unread: bool,
) -> AttentionLevel {
    if has_approval {
        AttentionLevel::Approval
    } else if has_input {
        AttentionLevel::Input
    } else if failed {
        AttentionLevel::Failure
    } else if running {
        AttentionLevel::Running
    } else if unread {
        AttentionLevel::Unread
    } else {
        AttentionLevel::None
    }
}

impl TranscriptState {
    pub fn effective_context_fill(&self) -> Option<ContextFillState> {
        self.context_fill.or_else(|| {
            self.context_breakdown
                .as_ref()
                .filter(|b| b.context_max > 0)
                .map(|b| ContextFillState {
                    used: b.context_used,
                    max: b.context_max,
                    percent: b.context_percent.clamp(0.0, 100.0),
                })
        })
    }

    pub fn attention(&self) -> AttentionLevel {
        let has_approval = self
            .pending_requests
            .iter()
            .any(|r| matches!(r.kind, ServerRequestKind::Approval(_)));
        let has_input = !self.pending_requests.is_empty()
            || self
                .pending_connection
                .as_ref()
                .is_some_and(|c| !c.settled);
        let running = self.running
            || self.compressing.is_some()
            || self.subagents.iter().any(SubagentItem::is_live)
            || self.bg_processes.iter().any(BgProcessItem::is_running);
        compute_attention(has_approval, has_input, self.failed, running, self.unread)
    }

    pub fn ensure_streaming_assistant(&mut self) -> &mut ChatMessage {
        let needs_new = self
            .messages
            .last()
            .is_none_or(|m| m.role != MessageRole::Assistant || !m.streaming);
        if needs_new {
            self.messages.push(ChatMessage::assistant_streaming());
        }
        self.messages.last_mut().unwrap()
    }

    pub fn finish_streaming_placeholder(&mut self) {
        let is_empty_placeholder = self.messages.last().is_some_and(|m| {
            m.role == MessageRole::Assistant
                && m.streaming
                && m.text.is_empty()
                && m.thinking.is_empty()
                && m.tools.is_empty()
                && m.media_paths.is_empty()
                && m.error.is_none()
        });
        if is_empty_placeholder {
            self.messages.pop();
        } else if let Some(last) = self.messages.last_mut()
            && last.role == MessageRole::Assistant
            && last.streaming
        {
            last.streaming = false;
        }
    }

    pub fn append_steered_user_message(&mut self, display_text: String) -> String {
        self.append_steered_user_message_with_media(display_text, Vec::new(), Vec::new())
    }

    pub fn append_steered_user_message_with_media(
        &mut self,
        display_text: String,
        media_paths: Vec<String>,
        inline_images: Vec<InlineImagePreview>,
    ) -> String {
        self.finish_streaming_placeholder();
        let msg = ChatMessage::user_with_media(display_text, media_paths, inline_images);
        let id = msg.id.clone();
        self.messages.push(msg);
        self.running = true;
        self.failed = false;
        self.ensure_streaming_assistant();
        id
    }

    pub fn remove_message_by_id(&mut self, message_id: &str) -> bool {
        if let Some(pos) = self.messages.iter().position(|m| m.id == message_id) {
            self.messages.remove(pos);
            true
        } else {
            false
        }
    }
}

fn resume_effective_running(res: &SessionResumeResult) -> bool {
    res.running
        || matches!(res.status.as_deref(), Some("streaming" | "working"))
        || res
            .inflight
            .as_ref()
            .is_some_and(|i| i.streaming && i.error.as_deref().unwrap_or("").trim().is_empty())
}

fn normalize_ws(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn parse_stored_tool_calls(calls: &[Value]) -> Vec<ToolCallItem> {
    calls
        .iter()
        .filter_map(|call| {
            let obj = call.as_object()?;
            let tool_id = obj
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let func = obj.get("function").and_then(Value::as_object);
            let name = func
                .and_then(|f| f.get("name"))
                .or_else(|| obj.get("name"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string();
            if name.is_empty() {
                return None;
            }
            let raw_args = func
                .and_then(|f| f.get("arguments"))
                .or_else(|| obj.get("arguments"))
                .or_else(|| obj.get("args"));
            let (args_json, args_preview) = match raw_args {
                Some(Value::String(s)) => {
                    let parsed = serde_json::from_str::<Value>(s).ok();
                    let preview = if s.trim().is_empty() {
                        None
                    } else {
                        Some(truncate_chars(s, 220))
                    };
                    (parsed, preview)
                }
                Some(v) if !v.is_null() => {
                    let preview = serde_json::to_string(v)
                        .ok()
                        .map(|s| truncate_chars(&s, 220));
                    (Some(v.clone()), preview)
                }
                _ => (None, None),
            };
            Some(ToolCallItem {
                tool_id,
                name,
                context: None,
                args_preview,
                args_json,
                progress: None,
                result_text: None,
                duration_s: None,
                image_path: None,
                done: true,
                error: false,
                expanded: false,
                created_at: None,
                risk_warning: None,
            })
        })
        .collect()
}

fn hydrate_stored_messages(rows: &[TranscriptMessage]) -> Vec<ChatMessage> {
    let mut out: Vec<ChatMessage> = Vec::with_capacity(rows.len());
    for row in rows {
        if row.role == "tool" {
            let result_raw = row.body_text();
            let result_text = (!result_raw.trim().is_empty()).then(|| truncate_chars(&result_raw, 4000));
            let is_err = result_raw.contains("\"success\": false")
                || result_raw.contains("\"success\":false")
                || serde_json::from_str::<Value>(&result_raw)
                    .ok()
                    .and_then(|v| v.get("error").cloned())
                    .is_some_and(|e| !e.is_null() && e.as_str() != Some(""));
            let call_id = row
                .tool_call_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty());

            let mut target_tool: Option<&mut ToolCallItem> = None;
            if let Some(cid) = call_id {
                'outer: for m in out.iter_mut().rev() {
                    if m.role != MessageRole::Assistant {
                        continue;
                    }
                    for t in m.tools.iter_mut().rev() {
                        if t.tool_id == cid {
                            target_tool = Some(t);
                            break 'outer;
                        }
                    }
                }
            }
            if target_tool.is_none() {
                target_tool = out
                    .iter_mut()
                    .rev()
                    .find(|m| m.role == MessageRole::Assistant && !m.tools.is_empty())
                    .and_then(|m| m.tools.iter_mut().find(|t| t.result_text.is_none()));
            }
            if let Some(tool) = target_tool {
                tool.done = true;
                if is_err {
                    tool.error = true;
                }
                if tool.name == "image_generate"
                    && let Ok(v) = serde_json::from_str::<Value>(&result_raw)
                    && let Some(p) = v
                        .get("image_path")
                        .or_else(|| v.get("path"))
                        .and_then(Value::as_str)
                        .filter(|s| !s.trim().is_empty())
                {
                    tool.image_path = Some(p.to_string());
                }
                tool.result_text = result_text;
            }
            continue;
        }

        let tools = if row.role == "assistant" {
            row.tool_calls
                .as_deref()
                .map(parse_stored_tool_calls)
                .unwrap_or_default()
        } else {
            Vec::new()
        };

        match ChatMessage::from_transcript(row) {
            Some(mut msg) => {
                if !tools.is_empty() {
                    if msg.text.trim().is_empty() {
                        msg.tools = tools;
                        out.push(msg);
                    } else {
                        let tools_id = format!("{}-tools", msg.id);
                        out.push(msg);
                        let mut tools_msg = ChatMessage::assistant_streaming();
                        tools_msg.id = tools_id;
                        tools_msg.streaming = false;
                        tools_msg.tools = tools;
                        out.push(tools_msg);
                    }
                } else {
                    out.push(msg);
                }
            }
            None if !tools.is_empty() => {
                let mut tools_msg = ChatMessage::assistant_streaming();
                tools_msg.id = row
                    .row_id
                    .as_ref()
                    .map(ToString::to_string)
                    .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
                tools_msg.row_id = row.row_id.as_ref().and_then(Value::as_i64);
                tools_msg.streaming = false;
                tools_msg.tools = tools;
                out.push(tools_msg);
            }
            None => {}
        }
    }
    out
}

fn hydrate_resumed_messages(
    tr: &mut TranscriptState,
    res: &SessionResumeResult,
    effective_running: bool,
) {
    let prev_streaming = if tr.running
        && effective_running
        && tr.execution_generation == res.execution_generation
    {
        tr.messages
            .last()
            .filter(|m| m.role == MessageRole::Assistant && m.streaming)
            .cloned()
    } else {
        None
    };

    tr.messages = hydrate_stored_messages(&res.messages);

    if let Some(inf) = &res.inflight {
        let user_trimmed = inf.user.trim();
        if !user_trimmed.is_empty() {
            let already_tail = tr.messages.last().is_some_and(|m| {
                matches!(m.role, MessageRole::User | MessageRole::Notice)
                    && m.text.trim() == user_trimmed
            });
            if !already_tail {
                let mut u = ChatMessage::from_user_or_notice(
                    inf.user.clone(),
                    inf.display_kind.as_deref(),
                    None,
                );
                u.created_at = None;
                tr.messages.push(u);
            }
        }
        for corr in &inf.corrections {
            let ct = corr.trim();
            if ct.is_empty() {
                continue;
            }
            let dup = tr
                .messages
                .last()
                .is_some_and(|m| m.role == MessageRole::User && m.text.trim() == ct);
            if !dup {
                let mut cm = ChatMessage::user(ct.to_string());
                cm.created_at = None;
                tr.messages.push(cm);
            }
        }
        if let Some(err) = inf
            .error
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let mut em = ChatMessage::assistant_streaming();
            em.streaming = false;
            em.text = inf.assistant.clone();
            em.error = Some(err.to_string());
            em.created_at = None;
            tr.messages.push(em);
        }
    }

    if effective_running {
        let mut msg = prev_streaming.unwrap_or_else(|| {
            let mut m = ChatMessage::assistant_streaming();
            m.created_at = None;
            m
        });
        if let Some(inf) = &res.inflight
            && !inf.assistant.is_empty()
            && inf.assistant.len() >= msg.text.len()
        {
            msg.text = inf.assistant.clone();
        }
        msg.streaming = true;
        tr.messages.push(msg);
        tr.turn_started_at = res.turn_started_at.or(tr.turn_started_at);
    } else {
        tr.turn_started_at = None;
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum KanbanDetailTab {
    #[default]
    Comments,
    Runs,
    Log,
    Activity,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ConnEditorKind {
    #[default]
    Ssh,
    RemoteUrl,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SessionContextMenuState {
    pub profile: String,
    pub session_id: String,
    pub title: String,
    pub anchor_x: f32,
    pub anchor_y: f32,
    pub confirm_delete: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TabContextMenuState {
    pub tab_idx: usize,
    pub anchor_x: f32,
    pub confirm_delete: bool,
}

#[derive(Debug, Clone)]
pub struct CreateProjectModalState {
    pub profile: String,
    pub assign_session: Option<String>,
    pub folder_path: Option<String>,
}

fn normalize_match_path(raw: &str) -> String {
    let mut s = raw.trim().replace('\\', "/");
    while s.len() > 1 && s.ends_with('/') {
        s.pop();
    }
    if cfg!(windows) {
        s.to_ascii_lowercase()
    } else {
        s
    }
}

/// Resolve which active project owns a session row, mirroring Hermes `project_tree.py`:
/// 1. Explicit `""` means detached (never infer from folder).
/// 2. Explicit active `project_id` wins.
/// 3. Otherwise fall back to longest normalized path prefix match against active project folders.
pub fn resolve_session_project_id<'a>(
    row: &SessionListRow,
    projects: &'a [ProjectRow],
) -> Option<&'a str> {
    if let Some(pid) = row.project_id.as_deref() {
        if pid.is_empty() {
            return None;
        }
        if let Some(p) = projects.iter().find(|p| !p.archived && p.id == pid) {
            return Some(p.id.as_str());
        }
    }

    let candidates: Vec<String> = [row.cwd.as_deref(), row.git_repo_root.as_deref()]
        .into_iter()
        .flatten()
        .filter(|s| !s.trim().is_empty())
        .map(normalize_match_path)
        .collect();
    if candidates.is_empty() {
        return None;
    }

    let mut best: Option<(usize, &str)> = None;
    for proj in projects.iter().filter(|p| !p.archived) {
        let paths = proj
            .folders
            .iter()
            .map(|f| f.path.as_str())
            .chain(proj.primary_path.as_deref());
        for raw_folder in paths {
            if raw_folder.trim().is_empty() {
                continue;
            }
            let folder = normalize_match_path(raw_folder);
            let folder_prefix = if folder == "/" {
                "/".to_string()
            } else {
                format!("{folder}/")
            };
            for cand in &candidates {
                if cand == &folder || cand.starts_with(&folder_prefix) {
                    let len = folder.len();
                    if best.is_none_or(|(best_len, _)| len > best_len) {
                        best = Some((len, proj.id.as_str()));
                    }
                }
            }
        }
    }
    best.map(|(_, pid)| pid)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionTab {
    pub key: SessionKey,
    pub title: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ActiveOverlay {
    #[default]
    None,
    CommandPalette,
    ModelPicker,
    SessionPicker,
    FindBar,
    ImageLightbox,
    VideoPlayer,
    Shortcuts,
    PreviewVaultPicker,
}

#[derive(Debug, Clone, Default)]
pub struct PreviewVaultUiState {
    pub origin: String,
    pub profile: String,
    pub loading: bool,
    pub logins: Vec<crate::preview_vault::PreviewVaultLogin>,
    pub locked_sources: Vec<crate::preview_vault::PreviewVaultSource>,
    pub error: Option<String>,
    pub unlock_target: Option<crate::preview_vault::PreviewVaultSource>,
    pub unlock_busy: bool,
    pub unlock_error: Option<String>,
    pub request_seq: u64,
}

#[derive(Clone)]
pub struct ImageLightboxState {
    pub source: gpui::ImageSource,
    pub label: String,
    pub local_path: Option<PathBuf>,
    pub remote_url: Option<String>,
    /// `0.0` = Fit to window; otherwise explicit zoom multiplier (`0.25..=4.0`).
    pub zoom: f32,
}

impl ImageLightboxState {
    pub fn step_zoom_in(&mut self) {
        let base = if self.zoom <= 0.0 { 1.0 } else { self.zoom };
        self.zoom = (base + 0.25).clamp(0.25, 4.0);
    }

    pub fn step_zoom_out(&mut self) {
        let base = if self.zoom <= 0.0 { 1.0 } else { self.zoom };
        self.zoom = (base - 0.25).clamp(0.25, 4.0);
    }

    pub fn reset_fit(&mut self) {
        self.zoom = 0.0;
    }

    pub fn zoom_label(&self) -> String {
        if self.zoom <= 0.0 {
            "Fit".to_string()
        } else {
            format!("{}%", (self.zoom * 100.0).round() as u32)
        }
    }
}

#[derive(Clone)]
pub struct VideoPlayerState {
    pub label: String,
    pub player_url: String,
    pub local_path: Option<PathBuf>,
    pub remote_url: Option<String>,
    pub is_audio: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreviewTabItem {
    pub id: String,
    pub label: String,
    pub display_url: String,
    pub target_url: Option<String>,
    pub html: Option<String>,
    pub local_path: Option<PathBuf>,
}

const MAX_PREVIEW_TABS: usize = 12;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedSessionRef {
    pub raw_value: String,
    pub profile: String,
    pub profile_label: String,
    pub session_id: String,
    pub title: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum VoiceCallPhase {
    #[default]
    Idle,
    Connecting,
    Listening,
    Transcribing,
    Thinking,
    Speaking,
    Muted,
}

impl VoiceCallPhase {
    pub fn label(self) -> &'static str {
        match self {
            Self::Idle => "Idle",
            Self::Connecting => "Connecting…",
            Self::Listening => "Listening…",
            Self::Transcribing => "Transcribing…",
            Self::Thinking => "Thinking…",
            Self::Speaking => "Speaking…",
            Self::Muted => "Muted",
        }
    }
}

pub struct AppState {
    pub prefs: UiPreferences,
    pub palette: PortalPalette,
    pub active_page: ActivePage,
    pub connection: ConnectionBanner,
    pub connection_registry: ConnectionRegistry,
    pub connection_id: String,
    pub machine_label: String,
    pub machine_collapsed: bool,
    pub profiles: Vec<ProfileRow>,
    pub profile_avatars: HashMap<String, gpui::ImageSource>,
    pub active_wallpaper_image: Option<gpui::ImageSource>,
    pub active_wallpaper_theme: Option<ExtractedTheme>,
    pub wallpaper_thumbs: HashMap<String, gpui::ImageSource>,
    pub remote_images: Rc<HashMap<String, gpui::ImageSource>>,
    pub remote_image_order: VecDeque<String>,
    pub remote_images_requested: HashSet<String>,
    pub conn_has_saved_token: HashMap<String, bool>,
    pub conn_auth_status: HashMap<String, hermes_gateway::RemoteAuthStatus>,
    pub conn_test_results: HashMap<String, (bool, String)>,
    pub conn_testing_id: Option<String>,
    pub conn_editor_open: bool,
    pub conn_editor_kind: ConnEditorKind,
    pub conn_editor_edit_id: Option<String>,
    pub conn_editor_auth_mode: String,
    pub conn_confirm_remove_id: Option<String>,
    pub cloud_machines: Option<Value>,
    pub cloud_machines_loading: bool,
    pub cloud_machines_error: Option<String>,
    pub active_profile: String,
    pub sessions_by_profile: HashMap<String, Vec<SessionListRow>>,
    pub session_visible_limit: HashMap<String, usize>,
    pub session_fetch_limit: HashMap<String, u32>,
    pub session_has_more_remote: HashMap<String, bool>,
    pub remote_session_status: HashMap<String, String>,
    pub transcripts: HashMap<SessionKey, TranscriptState>,
    pub transcript_lru: VecDeque<SessionKey>,
    pub tabs: Vec<SessionTab>,
    pub active_tab: Option<usize>,
    pub split_session: Option<SessionKey>,
    pub split_focused: bool,
    pub split_ratio: f32,
    pub drafts: HashMap<String, String>,
    pub gone_draft_notice: Option<String>,
    pub active_model: String,
    pub active_provider: String,
    pub model_providers: Vec<ModelOptionProvider>,
    pub slash_suggestions: Vec<DesktopSlashSuggestion>,
    pub slash_selected: usize,
    pub at_ref_selected: usize,
    pub overlay: ActiveOverlay,
    pub overlay_selected: usize,
    pub reasoning_menu_open: bool,
    pub editing_queued_admission: Option<String>,
    pub context_popover_open: bool,
    pub sidebar_filter: String,
    pub sidebar_open: bool,
    pub sidebar_search_open: bool,
    pub show_archived_sidebar: bool,
    pub archived_sessions_by_profile: HashMap<String, Vec<SessionListRow>>,
    pub pinned_set: HashSet<String>,
    pub selecting_message_id: Option<String>,
    pub context_menu_session: Option<SessionContextMenuState>,
    pub confirm_delete_session: Option<(String, String)>,
    pub renaming_session: Option<(String, String)>,
    pub tab_context_menu: Option<TabContextMenuState>,
    pub renaming_from_tab: bool,
    pub projects_by_profile: BTreeMap<String, Vec<ProjectRow>>,
    pub active_project_by_profile: BTreeMap<String, String>,
    pub collapsed_projects: HashSet<String>,
    pub collapsed_images: HashSet<String>,
    pub project_context_menu: Option<(String, String)>,
    pub renaming_project: Option<(String, String)>,
    pub confirm_delete_project: Option<(String, String)>,
    pub move_to_project_session: Option<(String, String)>,
    pub create_project_modal: Option<CreateProjectModalState>,
    pub copied_feedback: Option<String>,
    pub find_query: String,
    pub find_matches: Vec<usize>,
    pub find_cursor: usize,
    pub attached_files: Vec<crate::bridge::PendingAttachment>,
    pub reply_to: Option<(String, String)>,
    pub prompt_history: Vec<String>,
    pub history_cursor: Option<usize>,
    pub history_draft_backup: Option<String>,
    pub skin_override: Option<Value>,
    pub hidden_set: HashSet<String>,
    pub collapsed_set: HashSet<String>,
    pub spawn_to_window_ms: Option<u64>,
    pub gateway_attach_ms: Option<u64>,

    // Right sidebar (Phase 3 + Portal Overview)
    pub right_open: bool,
    pub right_wide: bool,
    pub right_tab: RightPaneTab,
    pub overview_item_filter: OverviewItemFilter,
    pub library_filter: LibraryFilter,
    pub library_search: String,
    pub ops_tab: OpsTab,
    pub ops_notice: Option<String>,
    pub inbox_profile: String,
    pub inbox_items: Vec<Value>,
    pub inbox_unread_count: u64,
    pub inbox_available: bool,
    pub inbox_error: Option<String>,
    pub webhooks_data: Option<Value>,
    pub webhook_created_secret: Option<(String, String)>,
    pub cc_status: Option<Value>,
    pub cc_analytics: Option<Value>,
    pub cc_days: u32,
    pub cc_empty_count: Option<u64>,
    pub cc_log_file: String,
    pub cc_log_level: String,
    pub cc_logs: Vec<String>,
    pub provider_usage_cards: Vec<ProviderUsageCard>,
    pub provider_usage_loading: bool,
    pub provider_usage_notice: Option<String>,
    pub provider_usage_days: u32,
    pub provider_usage_checked_at: Option<String>,
    pub notified_quota_thresholds: HashSet<String>,
    pub right_panel_by_session: HashMap<String, bool>,
    pub workspace_root: PathBuf,
    pub fs_expanded: HashSet<PathBuf>,
    pub fs_entries: Vec<FsEntry>,
    pub preview_file_path: Option<PathBuf>,
    pub preview_file_text: Option<String>,
    pub git_snapshot: Option<GitReviewSnapshot>,
    pub git_selected_file: Option<(String, bool)>,
    pub git_diff_text: String,
    pub git_status_msg: Option<String>,
    pub preview_url: String,
    pub preview_local_path: Option<PathBuf>,
    pub preview_label: Option<String>,
    pub preview_error: Option<String>,
    pub preview_tabs: Vec<PreviewTabItem>,
    pub active_preview_tab: Option<usize>,
    preview_tab_seq: u64,
    pub preview_vault_ui: PreviewVaultUiState,
    pub terminal_lines: Vec<String>,
    pub terminal_styled: Vec<hermes_host::TerminalLine>,

    // Phase 4 page data
    pub cron_data: Option<Value>,
    pub cron_error: Option<String>,
    pub cron_pending_ids: HashSet<String>,
    pub editing_cron: Option<(String, String)>,
    pub cron_deliver_pick: String,
    pub cron_delivery_targets: Vec<Value>,
    pub cron_runs_open_id: Option<String>,
    pub cron_runs_by_job: HashMap<String, Vec<Value>>,
    pub skills_data: Option<Value>,
    pub skills_notice: Option<String>,
    pub skills_filter: String,
    pub capabilities_tab: CapabilitiesTab,
    pub mcp_data: Option<Value>,
    pub mcp_test_results: HashMap<String, Value>,
    pub mcp_notice: Option<String>,
    pub toolsets_data: Option<Value>,
    pub toolsets_notice: Option<String>,
    pub settings_tab: SettingsTab,
    pub local_models_status: Option<Value>,
    pub local_models_hardware: Option<Value>,
    pub local_models_catalog: Option<Value>,
    pub local_models_jobs: Option<Value>,
    pub local_models_notice: Option<String>,
    pub hf_search_hits: Vec<Value>,
    pub hf_selected_repo: Option<String>,
    pub hf_repo_files: Vec<Value>,
    pub messaging_data: Option<Value>,
    pub pairing_data: Option<Value>,
    pub messaging_notice: Option<String>,
    pub expanded_platform_id: Option<String>,
    pub connectors_data: Option<Value>,
    pub vault_data: Option<Value>,
    pub prompt_history_remote: Vec<String>,
    pub settings_notice: Option<String>,
    pub config_data: Option<Value>,
    pub delegation_routing: Option<Value>,
    pub env_vars_data: Option<Value>,
    pub custom_endpoints_data: Option<Value>,
    pub custom_endpoint_probe: Option<String>,
    pub backup_notice: Option<String>,
    pub env_filter: String,
    pub voice_config: Option<Value>,
    pub voice_live_status: Option<Value>,
    pub voice_elevenlabs: Vec<Value>,
    pub voice_gemini_models: Vec<Value>,
    pub voice_recording: bool,
    pub voice_speaking: bool,
    pub voice_auto_speak: bool,
    pub voice_hands_free: bool,
    pub voice_notice: Option<String>,
    pub agent_notices: Vec<AgentNotice>,
    pub device_facts: Option<hermes_host::DeviceFacts>,
    pub agent_terminals: Vec<AgentTerminalBuffer>,
    pub selected_terminal_tab: Option<String>,
    pub display_install_logs: HashMap<String, Vec<String>>,
    pub vibe_hearts_until: Option<std::time::Instant>,
    pub kanban_done_celebrate: Option<(String, std::time::Instant)>,
    pub device_bridge_remote: bool,
    pub device_bridge_supported: bool,
    pub approval_mode_by_profile: HashMap<String, String>,
    pub app_update_available: Option<crate::bridge::AppUpdateInfo>,
    pub app_update_notice: Option<String>,
    pub app_update_checking: bool,
    pub screen_status_by_profile: HashMap<String, Value>,
    pub screen_unavailable: HashSet<String>,
    pub screen_error: Option<String>,
    pub screen_thumbnails: HashMap<String, gpui::ImageSource>,
    pub screen_suppressed: Option<String>,
    pub screen_viewer_id_by_profile: HashMap<String, String>,
    pub screen_notice: Option<String>,
    pub provider_slug_pick: String,
    pub account_free_tier: Option<Value>,
    pub account_billing: Option<Value>,
    pub conn_status_msg: Option<String>,

    // Milestone 2: Bot Mode, Groups, Kanban
    pub editing_profile: Option<String>,
    pub profile_detail: Option<ProfilesDescribeResult>,
    pub bot_color_pick: String,
    pub bot_model_pick: String,
    pub bot_provider_pick: String,
    pub model_picker_for_bot: bool,
    pub bot_status_msg: Option<String>,
    pub groups_caps: Option<GroupsCapabilitiesResult>,
    pub group_rooms: Vec<GroupRoom>,
    pub active_group_id: Option<String>,
    pub group_events: HashMap<String, Vec<GroupRoomEvent>>,
    pub group_driver_status: HashMap<String, Value>,
    pub new_group_members: HashSet<String>,
    pub group_status_msg: Option<String>,
    pub kanban_board: Option<Value>,
    pub kanban_boards: Vec<Value>,
    pub kanban_slug: String,
    pub kanban_assignee: String,
    pub kanban_status_msg: Option<String>,

    // Wave 2: Skills Hub, OAuth, Server Search, Rollback Diff, Memory & Learning
    pub skill_hub_official: Vec<Value>,
    pub skill_hub_search_results: Vec<Value>,
    pub skill_hub_updates: Vec<Value>,
    pub skill_hub_preview: Option<(String, String)>,
    pub skill_hub_scan: Option<(String, String)>,
    pub skill_hub_notice: Option<String>,
    pub oauth_providers: Vec<Value>,
    pub oauth_active_flow: Option<(String, String, Option<String>, Option<String>)>,
    pub oauth_notice: Option<String>,
    pub mcp_oauth_notice: Option<String>,
    pub session_search_results: Vec<SessionListRow>,
    pub session_search_loading: bool,
    pub rollback_diff_stat: Option<String>,
    pub rollback_diff_text: Option<String>,
    pub rollback_diff_error: Option<String>,
    pub memory_data: Option<Value>,
    pub curator_data: Option<Value>,
    pub learning_graph: Option<Value>,
    pub selected_learning_node: Option<(String, String, String)>,
    pub memory_notice: Option<String>,
    // Wave 3: Git drawers/PRs, Files CRUD/remote FS, Blueprints, Kanban editor, Diagnostics, Backups
    pub git_branches_open: bool,
    pub git_worktrees_open: bool,
    pub git_prs_open: bool,
    pub git_prs: Vec<hermes_host::GitPullRequest>,
    pub git_pr_error: Option<String>,
    pub fs_remote_mode: bool,
    pub fs_remote_path: String,
    pub fs_remote_entries: Vec<Value>,
    pub fs_notice: Option<String>,
    pub fs_editing_file: bool,
    pub fs_confirm_delete: Option<PathBuf>,
    pub cron_blueprints: Vec<Value>,
    pub kanban_include_archived: bool,
    pub kanban_create_lane: String,
    pub kanban_create_priority: u8,
    pub kanban_filter_query: String,
    pub kanban_filter_assignee: String,
    pub kanban_collapsed_lanes: HashMap<String, bool>,
    pub kanban_board_menu_open: bool,
    pub kanban_assignee_menu_open: bool,
    pub kanban_create_open: bool,
    pub kanban_hide_empty_lanes: bool,
    pub kanban_selected_task_id: Option<String>,
    pub kanban_task_detail: Option<Value>,
    pub kanban_task_log: Option<Value>,
    pub kanban_task_detail_loading: bool,
    pub kanban_task_detail_error: Option<String>,
    pub kanban_detail_tab: KanbanDetailTab,
    pub kanban_desc_preview: bool,
    pub kanban_confirm_delete_task: Option<String>,
    pub kanban_confirm_delete_board: Option<String>,
    pub ops_diag_kind: Option<String>,
    pub ops_diag_output: Option<String>,
    pub ops_diag_ok: bool,
    pub ops_diag_running: bool,
    pub backup_archives: Vec<Value>,
    pub backup_confirm_restore: Option<String>,
    // Wave 4: Onboarding, Updates, Webapp Access, Live Voice
    pub onboarding_state: Option<Value>,
    pub update_status: Option<Value>,
    pub update_notice: Option<String>,
    pub webapp_access: Option<Value>,
    pub webapp_notice: Option<String>,
    pub live_voice_active: bool,
    pub voice_call_active: bool,
    pub voice_call_is_gpt_live: bool,
    pub voice_call_phase: VoiceCallPhase,
    pub voice_call_muted: bool,
    pub voice_call_engine: String,
    pub voice_call_level: f32,
    pub voice_call_caption: String,
    pub gpt_live_delegation_id: Option<String>,
    pub voice_engine_menu_open: bool,
    pub image_lightbox: Option<ImageLightboxState>,
    pub video_player: Option<VideoPlayerState>,
}

impl Default for AppState {
    fn default() -> Self {
        Self::new(UiPreferences::default(), "default".to_string())
    }
}

impl AppState {
    pub fn new(prefs: UiPreferences, active_profile: String) -> Self {
        let palette = PortalPalette::build(prefs.mode, prefs.accent);
        let hidden_set = prefs.hidden_agents.iter().cloned().collect();
        let collapsed_set = prefs.collapsed_agents.iter().cloned().collect();
        let pinned_set = prefs.pinned_sessions.iter().cloned().collect();
        let workspace_root = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        let sidebar_open = prefs.sidebar_open;
        let connection_registry = ConnectionRegistry::load();
        let connection_id = connection_registry.active().id.clone();
        let machine_label = connection_registry.active().label.clone();
        let mut st = Self {
            prefs,
            palette,
            active_page: ActivePage::Chat,
            connection: ConnectionBanner::Booting,
            connection_registry,
            connection_id,
            machine_label,
            machine_collapsed: false,
            profiles: vec![ProfileRow {
                name: active_profile.clone(),
                is_default: true,
                display_name: Some("Hermes".to_string()),
                ..Default::default()
            }],
            profile_avatars: HashMap::new(),
            active_wallpaper_image: None,
            active_wallpaper_theme: None,
            wallpaper_thumbs: HashMap::new(),
            remote_images: Rc::new(HashMap::new()),
            remote_image_order: VecDeque::new(),
            remote_images_requested: HashSet::new(),
            conn_has_saved_token: HashMap::new(),
            conn_auth_status: HashMap::new(),
            conn_test_results: HashMap::new(),
            conn_testing_id: None,
            conn_editor_open: false,
            conn_editor_kind: ConnEditorKind::Ssh,
            conn_editor_edit_id: None,
            conn_editor_auth_mode: "oauth".to_string(),
            conn_confirm_remove_id: None,
            cloud_machines: None,
            cloud_machines_loading: false,
            cloud_machines_error: None,
            active_profile,
            sessions_by_profile: HashMap::new(),
            session_visible_limit: HashMap::new(),
            session_fetch_limit: HashMap::new(),
            session_has_more_remote: HashMap::new(),
            remote_session_status: HashMap::new(),
            transcripts: HashMap::new(),
            transcript_lru: VecDeque::new(),
            tabs: Vec::new(),
            active_tab: None,
            split_session: None,
            split_focused: false,
            split_ratio: 0.5,
            drafts: HashMap::new(),
            gone_draft_notice: None,
            active_model: String::new(),
            active_provider: String::new(),
            model_providers: Vec::new(),
            slash_suggestions: offline_slash_suggestions(),
            slash_selected: 0,
            at_ref_selected: 0,
            overlay: ActiveOverlay::None,
            overlay_selected: 0,
            reasoning_menu_open: false,
            editing_queued_admission: None,
            context_popover_open: false,
            sidebar_filter: String::new(),
            sidebar_open,
            sidebar_search_open: false,
            show_archived_sidebar: false,
            archived_sessions_by_profile: HashMap::new(),
            pinned_set,
            selecting_message_id: None,
            context_menu_session: None,
            confirm_delete_session: None,
            renaming_session: None,
            tab_context_menu: None,
            renaming_from_tab: false,
            projects_by_profile: BTreeMap::new(),
            active_project_by_profile: BTreeMap::new(),
            collapsed_projects: HashSet::new(),
            collapsed_images: HashSet::new(),
            project_context_menu: None,
            renaming_project: None,
            confirm_delete_project: None,
            move_to_project_session: None,
            create_project_modal: None,
            copied_feedback: None,
            find_query: String::new(),
            find_matches: Vec::new(),
            find_cursor: 0,
            attached_files: Vec::new(),
            reply_to: None,
            prompt_history: Vec::new(),
            history_cursor: None,
            history_draft_backup: None,
            skin_override: None,
            hidden_set,
            collapsed_set,
            spawn_to_window_ms: None,
            gateway_attach_ms: None,
            right_open: false,
            right_wide: false,
            right_tab: RightPaneTab::Overview,
            overview_item_filter: OverviewItemFilter::All,
            library_filter: LibraryFilter::All,
            library_search: String::new(),
            ops_tab: OpsTab::Inbox,
            ops_notice: None,
            inbox_profile: "default".to_string(),
            inbox_items: Vec::new(),
            inbox_unread_count: 0,
            inbox_available: true,
            inbox_error: None,
            webhooks_data: None,
            webhook_created_secret: None,
            cc_status: None,
            cc_analytics: None,
            cc_days: 30,
            cc_empty_count: None,
            cc_log_file: "desktop".to_string(),
            cc_log_level: "ALL".to_string(),
            cc_logs: Vec::new(),
            provider_usage_cards: Vec::new(),
            provider_usage_loading: false,
            provider_usage_notice: None,
            provider_usage_days: 30,
            provider_usage_checked_at: None,
            notified_quota_thresholds: HashSet::new(),
            right_panel_by_session: HashMap::new(),
            workspace_root,
            fs_expanded: HashSet::new(),
            fs_entries: Vec::new(),
            preview_file_path: None,
            preview_file_text: None,
            git_snapshot: None,
            git_selected_file: None,
            git_diff_text: String::new(),
            git_status_msg: None,
            preview_url: String::new(),
            preview_local_path: None,
            preview_label: None,
            preview_error: None,
            preview_tabs: Vec::new(),
            active_preview_tab: None,
            preview_tab_seq: 0,
            preview_vault_ui: PreviewVaultUiState::default(),
            terminal_lines: Vec::new(),
            terminal_styled: Vec::new(),
            cron_data: None,
            cron_error: None,
            cron_pending_ids: HashSet::new(),
            editing_cron: None,
            cron_deliver_pick: "local".to_string(),
            cron_delivery_targets: Vec::new(),
            cron_runs_open_id: None,
            cron_runs_by_job: HashMap::new(),
            skills_data: None,
            skills_notice: None,
            skills_filter: String::new(),
            capabilities_tab: CapabilitiesTab::Skills,
            mcp_data: None,
            mcp_test_results: HashMap::new(),
            mcp_notice: None,
            toolsets_data: None,
            toolsets_notice: None,
            settings_tab: SettingsTab::General,
            local_models_status: None,
            local_models_hardware: None,
            local_models_catalog: None,
            local_models_jobs: None,
            local_models_notice: None,
            hf_search_hits: Vec::new(),
            hf_selected_repo: None,
            hf_repo_files: Vec::new(),
            messaging_data: None,
            pairing_data: None,
            messaging_notice: None,
            expanded_platform_id: None,
            connectors_data: None,
            vault_data: None,
            prompt_history_remote: Vec::new(),
            settings_notice: None,
            config_data: None,
            delegation_routing: None,
            env_vars_data: None,
            custom_endpoints_data: None,
            custom_endpoint_probe: None,
            backup_notice: None,
            env_filter: String::new(),
            voice_config: None,
            voice_live_status: None,
            voice_elevenlabs: Vec::new(),
            voice_gemini_models: Vec::new(),
            voice_recording: false,
            voice_speaking: false,
            voice_auto_speak: false,
            voice_hands_free: false,
            voice_notice: None,
            agent_notices: Vec::new(),
            device_facts: None,
            agent_terminals: Vec::new(),
            selected_terminal_tab: None,
            display_install_logs: HashMap::new(),
            vibe_hearts_until: None,
            kanban_done_celebrate: None,
            device_bridge_remote: false,
            device_bridge_supported: false,
            approval_mode_by_profile: HashMap::new(),
            app_update_available: None,
            app_update_notice: None,
            app_update_checking: false,
            screen_status_by_profile: HashMap::new(),
            screen_unavailable: HashSet::new(),
            screen_error: None,
            screen_thumbnails: HashMap::new(),
            screen_suppressed: None,
            screen_viewer_id_by_profile: HashMap::new(),
            screen_notice: None,
            provider_slug_pick: "openrouter".to_string(),
            account_free_tier: None,
            account_billing: None,
            conn_status_msg: None,
            editing_profile: None,
            profile_detail: None,
            bot_color_pick: "#2a4bf0".to_string(),
            bot_model_pick: String::new(),
            bot_provider_pick: String::new(),
            model_picker_for_bot: false,
            bot_status_msg: None,
            groups_caps: None,
            group_rooms: Vec::new(),
            active_group_id: None,
            group_events: HashMap::new(),
            group_driver_status: HashMap::new(),
            new_group_members: HashSet::new(),
            group_status_msg: None,
            kanban_board: None,
            kanban_boards: Vec::new(),
            kanban_slug: String::new(),
            kanban_assignee: String::new(),
            kanban_status_msg: None,
            skill_hub_official: Vec::new(),
            skill_hub_search_results: Vec::new(),
            skill_hub_updates: Vec::new(),
            skill_hub_preview: None,
            skill_hub_scan: None,
            skill_hub_notice: None,
            oauth_providers: Vec::new(),
            oauth_active_flow: None,
            oauth_notice: None,
            mcp_oauth_notice: None,
            session_search_results: Vec::new(),
            session_search_loading: false,
            rollback_diff_stat: None,
            rollback_diff_text: None,
            rollback_diff_error: None,
            memory_data: None,
            curator_data: None,
            learning_graph: None,
            selected_learning_node: None,
            memory_notice: None,
            git_branches_open: false,
            git_worktrees_open: false,
            git_prs_open: false,
            git_prs: Vec::new(),
            git_pr_error: None,
            fs_remote_mode: false,
            fs_remote_path: ".".to_string(),
            fs_remote_entries: Vec::new(),
            fs_notice: None,
            fs_editing_file: false,
            fs_confirm_delete: None,
            cron_blueprints: Vec::new(),
            kanban_include_archived: false,
            kanban_create_lane: "todo".to_string(),
            kanban_create_priority: 0,
            kanban_filter_query: String::new(),
            kanban_filter_assignee: String::new(),
            kanban_collapsed_lanes: HashMap::new(),
            kanban_board_menu_open: false,
            kanban_assignee_menu_open: false,
            kanban_create_open: false,
            kanban_hide_empty_lanes: false,
            kanban_selected_task_id: None,
            kanban_task_detail: None,
            kanban_task_log: None,
            kanban_task_detail_loading: false,
            kanban_task_detail_error: None,
            kanban_detail_tab: KanbanDetailTab::default(),
            kanban_desc_preview: true,
            kanban_confirm_delete_task: None,
            kanban_confirm_delete_board: None,
            ops_diag_kind: None,
            ops_diag_output: None,
            ops_diag_ok: true,
            ops_diag_running: false,
            backup_archives: Vec::new(),
            backup_confirm_restore: None,
            onboarding_state: None,
            update_status: None,
            update_notice: None,
            webapp_access: None,
            webapp_notice: None,
            live_voice_active: false,
            voice_call_active: false,
            voice_call_is_gpt_live: false,
            voice_call_phase: VoiceCallPhase::Idle,
            voice_call_muted: false,
            voice_call_engine: "auto".to_string(),
            voice_call_level: 0.0,
            voice_call_caption: String::new(),
            gpt_live_delegation_id: None,
            voice_engine_menu_open: false,
            image_lightbox: None,
            video_player: None,
        };
        st.rebuild_fs_entries();
        st.refresh_saved_token_flags();
        st.reload_active_wallpaper();
        st.load_persisted_drafts();
        st
    }

    pub fn effective_approval_mode(&self) -> &'static str {
        if self.active_transcript().is_some_and(|t| t.yolo_enabled) {
            return "off";
        }
        let raw = self
            .approval_mode_by_profile
            .get(&self.active_profile)
            .map(String::as_str)
            .or_else(|| {
                self.config_data
                    .as_ref()
                    .and_then(|v| v.get("approvals"))
                    .and_then(|a| a.get("mode"))
                    .and_then(Value::as_str)
            })
            .unwrap_or("manual");
        match raw.trim().to_ascii_lowercase().as_str() {
            "smart" => "smart",
            "off" | "yolo" => "off",
            _ => "manual",
        }
    }

    pub fn load_persisted_drafts(&mut self) {
        #[cfg(not(test))]
        {
            let path = hermes_host::desktop_state_dir().join("drafts.json");
            let loaded = load_drafts_from_path(&path);
            for (k, v) in loaded {
                self.drafts.entry(k).or_insert(v);
            }
        }
    }

    pub fn save_persisted_drafts(&self) {
        #[cfg(not(test))]
        {
            let path = hermes_host::desktop_state_dir().join("drafts.json");
            save_drafts_to_path(&path, &self.drafts);
        }
    }

    /// Cache Windows Credential Manager token presence so `render_connections`
    /// never calls `CredReadW` on every frame.
    pub fn refresh_saved_token_flags(&mut self) {
        self.conn_has_saved_token.clear();
        self.conn_auth_status.clear();
        for conn in &self.connection_registry.connections {
            let present = if conn.kind != hermes_gateway::ConnectionKind::Local {
                let p = hermes_host::load_secret(&hermes_host::credential_target(&conn.id))
                    .is_some();
                self.conn_has_saved_token.insert(conn.id.clone(), p);
                p
            } else {
                false
            };
            let status = hermes_gateway::inspect_connection_auth_status(conn, present);
            self.conn_auth_status.insert(conn.id.clone(), status);
        }
    }

    pub fn touch_transcript_lru(&mut self, key: &SessionKey) {
        self.transcript_lru.retain(|k| k != key);
        self.transcript_lru.push_back(key.clone());
    }

    /// Evict oldest inactive transcripts past `MAX_CACHED_TRANSCRIPTS`,
    /// never dropping the active session or any open tab.
    pub fn prune_transcripts(&mut self) {
        if self.transcripts.len() <= MAX_CACHED_TRANSCRIPTS {
            return;
        }
        let mut protected: HashSet<SessionKey> = self.tabs.iter().map(|t| t.key.clone()).collect();
        if let Some(active) = self.active_key().cloned() {
            protected.insert(active);
        }
        if let Some(split) = self.split_session.clone() {
            protected.insert(split);
        }
        let mut kept = VecDeque::with_capacity(self.transcript_lru.len());
        while let Some(candidate) = self.transcript_lru.pop_front() {
            if self.transcripts.len() > MAX_CACHED_TRANSCRIPTS && !protected.contains(&candidate) {
                self.transcripts.remove(&candidate);
            } else {
                kept.push_back(candidate);
            }
        }
        self.transcript_lru = kept;
        if self.transcripts.len() > MAX_CACHED_TRANSCRIPTS {
            let overflow: Vec<SessionKey> = self
                .transcripts
                .keys()
                .filter(|k| !protected.contains(*k))
                .take(self.transcripts.len().saturating_sub(MAX_CACHED_TRANSCRIPTS))
                .cloned()
                .collect();
            for k in overflow {
                self.transcripts.remove(&k);
            }
        }
    }

    /// Soft re-home per `apps/desktop/AGENTS.md`: wipe gateway-bound caches explicitly,
    /// keep shell and UI preferences intact, then dial the new connection.
    pub fn soft_rehome(&mut self, connection_id: String, machine_label: String) {
        self.connection_id = connection_id;
        self.machine_label = machine_label;
        self.connection = ConnectionBanner::Connecting;
        self.sessions_by_profile.clear();
        self.remote_session_status.clear();
        self.transcripts.clear();
        self.transcript_lru.clear();
        self.tabs.clear();
        self.active_tab = None;
        self.split_session = None;
        self.split_focused = false;
        self.active_model.clear();
        self.active_provider.clear();
        self.model_providers.clear();
        self.profile_avatars.clear();
        self.session_visible_limit.clear();
        self.session_fetch_limit.clear();
        self.session_has_more_remote.clear();
        self.remote_images = Rc::new(HashMap::new());
        self.remote_image_order.clear();
        self.remote_images_requested.clear();
        self.selecting_message_id = None;
        self.context_menu_session = None;
        self.confirm_delete_session = None;
        self.renaming_session = None;
        self.tab_context_menu = None;
        self.renaming_from_tab = false;
        self.copied_feedback = None;
        self.reasoning_menu_open = false;
        self.slash_suggestions = offline_slash_suggestions();
        self.cron_data = None;
        self.skills_data = None;
        self.skills_notice = None;
        self.messaging_data = None;
        self.pairing_data = None;
        self.messaging_notice = None;
        self.expanded_platform_id = None;
        self.connectors_data = None;
        self.vault_data = None;
        self.prompt_history_remote.clear();
        self.account_free_tier = None;
        self.account_billing = None;
        self.profile_detail = None;
        self.bot_model_pick.clear();
        self.bot_provider_pick.clear();
        self.model_picker_for_bot = false;
        self.groups_caps = None;
        self.group_rooms.clear();
        self.active_group_id = None;
        self.group_events.clear();
        self.group_driver_status.clear();
        self.kanban_board = None;
        self.kanban_boards.clear();
        self.kanban_selected_task_id = None;
        self.kanban_task_detail = None;
        self.kanban_task_log = None;
        self.kanban_task_detail_loading = false;
        self.kanban_task_detail_error = None;
        self.kanban_detail_tab = KanbanDetailTab::default();
        self.kanban_confirm_delete_task = None;
        self.kanban_confirm_delete_board = None;
        self.kanban_filter_query.clear();
        self.kanban_filter_assignee.clear();
        self.inbox_profile = "default".to_string();
        self.inbox_items.clear();
        self.inbox_unread_count = 0;
        self.webhooks_data = None;
        self.webhook_created_secret = None;
        self.cc_status = None;
        self.cc_analytics = None;
        self.cc_empty_count = None;
        self.cc_logs.clear();
        self.provider_usage_cards.clear();
        self.provider_usage_loading = false;
        self.provider_usage_notice = None;
        self.provider_usage_checked_at = None;
        self.notified_quota_thresholds.clear();
        self.preview_local_path = None;
        self.preview_label = None;
        self.preview_tabs.clear();
        self.active_preview_tab = None;
        self.screen_status_by_profile.clear();
        self.screen_unavailable.clear();
        self.screen_thumbnails.clear();
        self.screen_viewer_id_by_profile.clear();
        self.screen_suppressed = None;
        self.screen_error = None;
        self.screen_notice = None;
    }

    pub fn next_preview_artifact_id(&mut self) -> String {
        self.preview_tab_seq = self.preview_tab_seq.wrapping_add(1);
        format!("artifact-{}", self.preview_tab_seq)
    }

    fn sync_active_preview_fields(&mut self) {
        if let Some(tab) = self
            .active_preview_tab
            .and_then(|i| self.preview_tabs.get(i))
        {
            self.preview_url = tab.target_url.clone().unwrap_or_default();
            self.preview_local_path = tab.local_path.clone();
            self.preview_label = Some(tab.label.clone());
        } else {
            self.preview_url.clear();
            self.preview_local_path = None;
            self.preview_label = None;
        }
    }

    pub fn upsert_preview_tab(&mut self, item: PreviewTabItem) -> usize {
        let existing = self.preview_tabs.iter().position(|t| {
            t.id == item.id
                || (item.local_path.is_some() && t.local_path == item.local_path)
                || (item.target_url.is_some()
                    && item.local_path.is_none()
                    && t.local_path.is_none()
                    && t.target_url == item.target_url)
        });
        let idx = if let Some(i) = existing {
            self.preview_tabs[i] = item;
            i
        } else {
            if self.preview_tabs.len() >= MAX_PREVIEW_TABS {
                let evict = if self.active_preview_tab == Some(0) {
                    1
                } else {
                    0
                };
                self.preview_tabs.remove(evict);
                if let Some(act) = self.active_preview_tab
                    && evict < act
                {
                    self.active_preview_tab = Some(act - 1);
                }
            }
            self.preview_tabs.push(item);
            self.preview_tabs.len() - 1
        };
        self.active_preview_tab = Some(idx);
        self.sync_active_preview_fields();
        idx
    }

    pub fn select_preview_tab(&mut self, idx: usize) -> Option<PreviewTabItem> {
        if idx >= self.preview_tabs.len() {
            return None;
        }
        self.active_preview_tab = Some(idx);
        self.sync_active_preview_fields();
        self.preview_tabs.get(idx).cloned()
    }

    pub fn close_preview_tab(&mut self, idx: usize) -> Option<PreviewTabItem> {
        if idx >= self.preview_tabs.len() {
            return self
                .active_preview_tab
                .and_then(|i| self.preview_tabs.get(i).cloned());
        }
        self.preview_tabs.remove(idx);
        self.active_preview_tab = if self.preview_tabs.is_empty() {
            None
        } else if let Some(act) = self.active_preview_tab {
            if idx < act {
                Some(act - 1)
            } else {
                Some(act.min(self.preview_tabs.len() - 1))
            }
        } else {
            Some(0)
        };
        self.sync_active_preview_fields();
        self.active_preview_tab
            .and_then(|i| self.preview_tabs.get(i).cloned())
    }

    pub fn close_preview_tab_matching(&mut self, raw_target: &str) -> (bool, Option<PreviewTabItem>) {
        let needle = raw_target.trim().replace('\\', "/").to_ascii_lowercase();
        if needle.is_empty() {
            return (
                false,
                self.active_preview_tab
                    .and_then(|i| self.preview_tabs.get(i).cloned()),
            );
        }
        let found = self.preview_tabs.iter().position(|t| {
            t.display_url.replace('\\', "/").to_ascii_lowercase() == needle
                || t.target_url
                    .as_deref()
                    .is_some_and(|u| u.to_ascii_lowercase() == needle)
                || t.label.to_ascii_lowercase() == needle
                || t.local_path.as_ref().is_some_and(|p| {
                    let full = p.display().to_string().replace('\\', "/").to_ascii_lowercase();
                    let fname = full
                        .trim_end_matches('/')
                        .rsplit('/')
                        .next()
                        .filter(|s| !s.is_empty());
                    full == needle || fname == Some(needle.as_str())
                })
        });
        if let Some(idx) = found {
            (true, self.close_preview_tab(idx))
        } else {
            (
                false,
                self.active_preview_tab
                    .and_then(|i| self.preview_tabs.get(i).cloned()),
            )
        }
    }

    pub fn clear_preview_tabs(&mut self) {
        self.preview_tabs.clear();
        self.active_preview_tab = None;
        self.preview_url.clear();
        self.preview_local_path = None;
        self.preview_label = None;
        self.preview_error = None;
    }

    pub fn rebuild_fs_entries(&mut self) {
        let mut out = Vec::new();
        self.collect_fs_dir(&self.workspace_root.clone(), 0, &mut out);
        self.fs_entries = out;
    }

    fn collect_fs_dir(&self, dir: &std::path::Path, depth: usize, out: &mut Vec<FsEntry>) {
        if depth > 4 || out.len() > 600 {
            return;
        }
        for entry in hermes_host::list_dir_children(dir, depth) {
            let is_dir = entry.is_dir;
            let path = entry.path.clone();
            out.push(entry);
            if is_dir && self.fs_expanded.contains(&path) {
                self.collect_fs_dir(&path, depth + 1, out);
            }
        }
    }

    pub fn active_key(&self) -> Option<&SessionKey> {
        self.active_tab
            .and_then(|idx| self.tabs.get(idx))
            .map(|t| &t.key)
    }

    pub fn active_transcript(&self) -> Option<&TranscriptState> {
        self.active_key().and_then(|k| self.transcripts.get(k))
    }

    pub fn active_transcript_mut(&mut self) -> Option<&mut TranscriptState> {
        let key = self.active_key()?.clone();
        Some(self.transcripts.entry(key).or_default())
    }

    pub fn active_session_id(&self) -> Option<&str> {
        self.active_key().map(|k| k.session_id.as_str())
    }

    /// Returns whether `session_id` is currently visible on screen (the active primary
    /// chat tab or the open split pane while on the Chat page). Matches Hermes Desktop's
    /// `sessionIsOnScreen` gate for `preview.open` / `preview.close` / `pane.reveal`.
    pub fn is_session_on_screen(&self, session_id: Option<&str>) -> bool {
        if self.active_page != ActivePage::Chat {
            return false;
        }
        let Some(sid) = session_id.map(str::trim).filter(|s| !s.is_empty()) else {
            return true;
        };
        if self.active_session_id() == Some(sid) {
            return true;
        }
        self.split_session
            .as_ref()
            .is_some_and(|k| k.session_id == sid)
    }

    pub fn remember_right_open_for_active(&mut self) {
        if let Some(sid) = self.active_session_id().map(ToString::to_string) {
            if self.right_panel_by_session.len() >= 256
                && !self.right_panel_by_session.contains_key(&sid)
                && let Some(drop_key) = self.right_panel_by_session.keys().next().cloned()
            {
                self.right_panel_by_session.remove(&drop_key);
            }
            self.right_panel_by_session.insert(sid, self.right_open);
        }
    }

    pub fn restore_right_open_for_active(&mut self) {
        if let Some(sid) = self.active_session_id()
            && let Some(&open) = self.right_panel_by_session.get(sid)
        {
            self.right_open = open;
        }
    }

    pub fn ordered_profiles(&self) -> Vec<ProfileRow> {
        let mut list = self.profiles.clone();
        if self.prefs.agent_order.is_empty() {
            return list;
        }
        list.sort_by_key(|p| {
            self.prefs
                .agent_order
                .iter()
                .position(|n| n == &p.name)
                .unwrap_or(usize::MAX)
        });
        list
    }

    pub fn reorder_agent(&mut self, source: &str, target: &str) {
        if source == target {
            return;
        }
        let mut order: Vec<String> = self
            .ordered_profiles()
            .into_iter()
            .map(|p| p.name)
            .collect();
        for name in &self.prefs.agent_order {
            if !order.contains(name) {
                order.push(name.clone());
            }
        }
        let Some(from_idx) = order.iter().position(|n| n == source) else {
            return;
        };
        let Some(to_idx) = order.iter().position(|n| n == target) else {
            return;
        };
        let moved = order.remove(from_idx);
        order.insert(to_idx.min(order.len()), moved);
        self.prefs.agent_order = order;
        self.prefs.save();
    }

    pub fn visible_session_limit(&self, profile: &str) -> usize {
        *self.session_visible_limit.get(profile).unwrap_or(&10)
    }

    pub fn expand_visible_sessions(&mut self, profile: &str, step: usize) -> Option<u32> {
        let next_visible = self.visible_session_limit(profile).saturating_add(step);
        self.session_visible_limit
            .insert(profile.to_string(), next_visible);
        let loaded_count = self
            .sessions_by_profile
            .get(profile)
            .map_or(0, Vec::len);
        let has_more_remote = self
            .session_has_more_remote
            .get(profile)
            .copied()
            .unwrap_or(false);
        if next_visible >= loaded_count && has_more_remote {
            let cur_fetch = *self.session_fetch_limit.get(profile).unwrap_or(&100);
            let next_fetch = cur_fetch.saturating_add(100);
            self.session_fetch_limit
                .insert(profile.to_string(), next_fetch);
            return Some(next_fetch);
        }
        None
    }

    pub fn refresh_local_profile_avatars(&mut self) {
        let is_local = self.connection_id == "local";
        let profiles = self.profiles.clone();
        for prof in profiles {
            if !prof.has_avatar {
                self.profile_avatars.remove(&prof.name);
                continue;
            }
            if !is_local {
                continue;
            }
            if self.profile_avatars.contains_key(&prof.name) {
                continue;
            }
            let from_row = (!prof.path.trim().is_empty())
                .then(|| hermes_host::profile_avatar_in_dir(std::path::Path::new(&prof.path)))
                .flatten();
            let resolved = from_row.or_else(|| hermes_host::profile_avatar_path(&prof.name));
            if let Some(path) = resolved {
                self.profile_avatars
                    .insert(prof.name, gpui::ImageSource::from(path));
            }
        }
    }

    pub fn set_profile_avatar_bytes(&mut self, profile: &str, mime: &str, bytes: Vec<u8>) {
        let format = match mime.trim().to_ascii_lowercase().as_str() {
            "image/png" => gpui::ImageFormat::Png,
            "image/jpeg" | "image/jpg" => gpui::ImageFormat::Jpeg,
            "image/webp" => gpui::ImageFormat::Webp,
            _ => return,
        };
        let img = std::sync::Arc::new(gpui::Image::from_bytes(format, bytes));
        self.profile_avatars
            .insert(profile.to_string(), gpui::ImageSource::Image(img));
    }

    pub fn set_remote_image_bytes(&mut self, url: &str, mime: &str, bytes: Vec<u8>) {
        let format = match mime.trim().to_ascii_lowercase().as_str() {
            "image/png" => gpui::ImageFormat::Png,
            "image/jpeg" | "image/jpg" => gpui::ImageFormat::Jpeg,
            "image/webp" => gpui::ImageFormat::Webp,
            "image/gif" => gpui::ImageFormat::Gif,
            _ => return,
        };
        let img = Arc::new(gpui::Image::from_bytes(format, bytes));
        let map = Rc::make_mut(&mut self.remote_images);
        let key = url.to_string();
        if !map.contains_key(&key) {
            self.remote_image_order.push_back(key.clone());
        }
        map.insert(key, gpui::ImageSource::Image(img));
        while self.remote_image_order.len() > MAX_REMOTE_IMAGES {
            if let Some(oldest) = self.remote_image_order.pop_front() {
                map.remove(&oldest);
                self.remote_images_requested.remove(&oldest);
            }
        }
    }

    pub fn refresh_palette(&mut self) {
        let mut p = PortalPalette::build(self.prefs.mode, self.prefs.accent);
        if let Some(skin) = &self.skin_override {
            p.apply_skin_json(skin);
        }
        if self.active_wallpaper_image.is_some() {
            if self.prefs.wallpaper_match_theme
                && let Some(theme) = &self.active_wallpaper_theme
            {
                let accent_hex = theme
                    .accents
                    .get(self.prefs.wallpaper_accent_index)
                    .or_else(|| theme.accents.first())
                    .copied()
                    .unwrap_or(theme.surface_tint);
                p.apply_image_theme(from_rgb24(theme.surface_tint), from_rgb24(accent_hex));
            }
            p.apply_wallpaper_translucency(
                self.prefs.wallpaper_scope == WallpaperScope::FullWindow,
            );
        }
        self.palette = p;
    }

    pub fn ensure_wallpaper_thumbs(&mut self) {
        for preset in WallpaperPreset::ALL {
            let key = format!("preset:{}", preset.id());
            self.wallpaper_thumbs.entry(key).or_insert_with(|| {
                let img = Arc::new(gpui::Image::from_bytes(
                    gpui::ImageFormat::Jpeg,
                    preset.thumb_bytes().to_vec(),
                ));
                gpui::ImageSource::Image(img)
            });
        }
        for path in &self.prefs.custom_wallpapers {
            let key = format!("custom:{path}");
            if self.wallpaper_thumbs.contains_key(&key) {
                continue;
            }
            let pb = PathBuf::from(path);
            if pb.is_file() {
                self.wallpaper_thumbs
                    .insert(key, gpui::ImageSource::from(pb));
            }
        }
    }

    pub fn reload_active_wallpaper(&mut self) {
        let Some(cache_key) = self.prefs.wallpaper.cache_key() else {
            self.active_wallpaper_image = None;
            self.active_wallpaper_theme = None;
            self.refresh_palette();
            return;
        };

        let raw_bytes: Option<Vec<u8>> = match &self.prefs.wallpaper {
            WallpaperSource::None => None,
            WallpaperSource::Preset { id } => {
                WallpaperPreset::from_id(id).map(|p| p.image_bytes().to_vec())
            }
            WallpaperSource::Custom { path } => fs::read(path).ok(),
        };

        let Some(bytes) = raw_bytes else {
            self.active_wallpaper_image = None;
            self.active_wallpaper_theme = None;
            self.refresh_palette();
            return;
        };

        let theme = if let Some(cached) = self.prefs.wallpaper_theme_cache.get(&cache_key) {
            Some(cached.clone())
        } else {
            let extracted = extract_theme_from_bytes(&bytes);
            if let Some(ref t) = extracted {
                self.prefs
                    .wallpaper_theme_cache
                    .insert(cache_key.clone(), t.clone());
            }
            extracted
        };

        let prepared = prepare_wallpaper_image(&bytes, self.prefs.wallpaper_blur);
        self.active_wallpaper_image = prepared.map(|(data, fmt)| {
            gpui::ImageSource::Image(Arc::new(gpui::Image::from_bytes(fmt, data)))
        });
        self.active_wallpaper_theme = theme;
        if let WallpaperSource::Custom { path } = &self.prefs.wallpaper {
            self.wallpaper_thumbs
                .entry(cache_key)
                .or_insert_with(|| gpui::ImageSource::from(PathBuf::from(path)));
        }
        self.refresh_palette();
    }

    pub fn set_wallpaper(&mut self, source: WallpaperSource) {
        if self.prefs.wallpaper != source {
            self.prefs.wallpaper_accent_index = 0;
        }
        self.prefs.wallpaper = source;
        self.reload_active_wallpaper();
        self.prefs.save();
    }

    pub fn set_wallpaper_visibility(&mut self, visibility: f32) {
        self.prefs.wallpaper_visibility = clamp_wallpaper_visibility(visibility);
        self.prefs.save();
    }

    pub fn set_wallpaper_blur(&mut self, blur: WallpaperBlur) {
        if self.prefs.wallpaper_blur == blur {
            return;
        }
        self.prefs.wallpaper_blur = blur;
        self.reload_active_wallpaper();
        self.prefs.save();
    }

    pub fn set_wallpaper_scope(&mut self, scope: WallpaperScope) {
        self.prefs.wallpaper_scope = scope;
        self.refresh_palette();
        self.prefs.save();
    }

    pub fn set_wallpaper_match_theme(&mut self, enabled: bool) {
        self.prefs.wallpaper_match_theme = enabled;
        self.refresh_palette();
        self.prefs.save();
    }

    pub fn set_wallpaper_accent_index(&mut self, idx: usize) {
        self.prefs.wallpaper_accent_index = idx;
        self.refresh_palette();
        self.prefs.save();
    }

    pub fn add_custom_wallpaper(&mut self, path: String) {
        if !self.prefs.custom_wallpapers.iter().any(|p| p == &path) {
            self.prefs.custom_wallpapers.insert(0, path.clone());
        }
        self.prefs.wallpaper_accent_index = 0;
        self.prefs.wallpaper = WallpaperSource::Custom { path };
        self.reload_active_wallpaper();
        self.prefs.save();
    }

    pub fn remove_custom_wallpaper(&mut self, path: &str) {
        self.prefs.custom_wallpapers.retain(|p| p != path);
        let key = format!("custom:{path}");
        self.prefs.wallpaper_theme_cache.remove(&key);
        self.wallpaper_thumbs.remove(&key);
        if matches!(&self.prefs.wallpaper, WallpaperSource::Custom { path: p } if p == path) {
            self.prefs.wallpaper = WallpaperSource::None;
            self.reload_active_wallpaper();
        }
        let _ = fs::remove_file(path);
        self.prefs.save();
    }

    pub fn set_theme_mode(&mut self, mode: ThemeMode) {
        self.prefs.mode = mode;
        self.refresh_palette();
        self.prefs.save();
    }

    pub fn set_accent(&mut self, accent: PortalAccent) {
        self.prefs.accent = accent;
        self.refresh_palette();
        self.prefs.save();
    }

    pub fn set_sidebar_style(&mut self, style: SidebarStyle) {
        self.prefs.sidebar_style = style;
        self.prefs.save();
    }

    pub fn set_chat_font_size(&mut self, size: f32) -> bool {
        let clamped = clamp_chat_font_size(size);
        if (self.prefs.chat_font_size - clamped).abs() < f32::EPSILON {
            return false;
        }
        self.prefs.chat_font_size = clamped;
        self.prefs.save();
        true
    }

    pub fn set_ui_text_scale(&mut self, scale: f32) -> bool {
        let clamped = clamp_ui_text_scale(scale);
        if (self.prefs.ui_text_scale - clamped).abs() < 0.001 {
            return false;
        }
        self.prefs.ui_text_scale = clamped;
        self.prefs.save();
        true
    }

    pub fn set_smooth_animations(&mut self, enabled: bool) {
        if self.prefs.smooth_animations == enabled {
            return;
        }
        self.prefs.smooth_animations = enabled;
        self.prefs.save();
    }

    pub fn toggle_agent_hidden(&mut self, profile: &str) {
        if self.hidden_set.contains(profile) {
            self.hidden_set.remove(profile);
        } else {
            self.hidden_set.insert(profile.to_string());
        }
        self.prefs.hidden_agents = self.hidden_set.iter().cloned().collect();
        self.prefs.save();
    }

    pub fn toggle_agent_collapsed(&mut self, profile: &str) {
        if self.collapsed_set.contains(profile) {
            self.collapsed_set.remove(profile);
        } else {
            self.collapsed_set.insert(profile.to_string());
        }
        self.prefs.collapsed_agents = self.collapsed_set.iter().cloned().collect();
        self.prefs.save();
    }

    pub fn open_or_focus_tab(&mut self, key: SessionKey, title: String) {
        if let Some(idx) = self.tabs.iter().position(|t| t.key == key) {
            self.active_tab = Some(idx);
        } else {
            self.tabs.push(SessionTab {
                key: key.clone(),
                title,
            });
            self.active_tab = Some(self.tabs.len() - 1);
        }
        self.active_profile = key.profile.clone();
        self.active_page = ActivePage::Chat;
        if let Some(tr) = self.transcripts.get_mut(&key) {
            tr.unread = false;
        }
        self.gone_draft_notice = None;
    }

    pub fn close_tab(&mut self, idx: usize) {
        if idx >= self.tabs.len() {
            return;
        }
        self.tab_context_menu = None;
        self.tabs.remove(idx);
        if self.tabs.is_empty() {
            self.active_tab = None;
        } else if let Some(active) = self.active_tab {
            if active == idx {
                self.active_tab = Some(idx.min(self.tabs.len() - 1));
            } else if active > idx {
                self.active_tab = Some(active - 1);
            }
        }
    }

    pub fn close_other_tabs(&mut self, keep_idx: usize) {
        if keep_idx >= self.tabs.len() {
            return;
        }
        let kept = self.tabs.remove(keep_idx);
        self.tabs.clear();
        self.tabs.push(kept);
        self.active_tab = Some(0);
        self.tab_context_menu = None;
    }

    pub fn close_tabs_to_right(&mut self, keep_idx: usize) {
        if keep_idx >= self.tabs.len() {
            return;
        }
        self.tabs.truncate(keep_idx + 1);
        if let Some(active) = self.active_tab
            && active > keep_idx
        {
            self.active_tab = Some(keep_idx);
        }
        self.tab_context_menu = None;
    }

    pub fn close_all_tabs(&mut self) {
        self.tabs.clear();
        self.active_tab = None;
        self.tab_context_menu = None;
    }

    /// Reorder open session tab from `from` to `to`, keeping `active_tab`
    /// pointing at the same session. Returns `true` if the order changed.
    pub fn move_tab(&mut self, from: usize, to: usize) -> bool {
        if from >= self.tabs.len() || to >= self.tabs.len() || from == to {
            return false;
        }
        let tab = self.tabs.remove(from);
        self.tabs.insert(to, tab);
        if let Some(active) = self.active_tab {
            self.active_tab = Some(if active == from {
                to
            } else if from < active && active <= to {
                active - 1
            } else if to <= active && active < from {
                active + 1
            } else {
                active
            });
        }
        self.tab_context_menu = None;
        true
    }

    pub fn is_session_unread(&self, profile: &str, session_id: &str) -> bool {
        let key = SessionKey::new(self.connection_id.clone(), profile, session_id);
        if self.transcripts.get(&key).is_some_and(|t| t.unread) {
            return true;
        }
        if self
            .sessions_by_profile
            .get(profile)
            .is_some_and(|rows| {
                rows.iter().any(|r| {
                    (r.id == session_id || r.resolved_id.as_deref() == Some(session_id))
                        && r.unread == Some(true)
                })
            })
        {
            return true;
        }
        self.inbox_items.iter().any(|item| {
            item.get("session_id").and_then(|v| v.as_str()) == Some(session_id)
                && item.get("unread").and_then(|v| v.as_bool()) == Some(true)
        })
    }

    pub fn set_session_unread_local(&mut self, profile: &str, session_id: &str, unread: bool) {
        let mut target_ids = vec![session_id.to_string()];
        if let Some(rows) = self.sessions_by_profile.get_mut(profile) {
            for r in rows.iter_mut() {
                if r.id == session_id || r.resolved_id.as_deref() == Some(session_id) {
                    r.unread = Some(unread);
                    if !target_ids.contains(&r.id) {
                        target_ids.push(r.id.clone());
                    }
                    if let Some(rid) = r.resolved_id.as_ref()
                        && !target_ids.contains(rid)
                    {
                        target_ids.push(rid.clone());
                    }
                }
            }
        }
        for tid in &target_ids {
            let key = SessionKey::new(self.connection_id.clone(), profile, tid);
            if let Some(tr) = self.transcripts.get_mut(&key) {
                tr.unread = unread;
            }
        }
        let mut changed_inbox = false;
        for item in &mut self.inbox_items {
            let match_id = item
                .get("session_id")
                .and_then(Value::as_str)
                .is_some_and(|sid| target_ids.iter().any(|t| t == sid));
            if match_id && let Some(obj) = item.as_object_mut() {
                obj.insert("unread".to_string(), Value::Bool(unread));
                changed_inbox = true;
            }
        }
        if changed_inbox {
            self.inbox_unread_count = self
                .inbox_items
                .iter()
                .filter(|item| item.get("unread").and_then(Value::as_bool) == Some(true))
                .count() as u64;
        }
    }

    pub fn session_cwd(&self, profile: &str, session_id: &str) -> Option<String> {
        let key = SessionKey::new(self.connection_id.clone(), profile, session_id);
        self.transcripts
            .get(&key)
            .and_then(|t| t.cwd.clone())
            .filter(|s| !s.trim().is_empty())
    }

    pub fn remove_session_locally(&mut self, profile: &str, session_id: &str) {
        if let Some(rows) = self.sessions_by_profile.get_mut(profile) {
            rows.retain(|r| r.id != session_id);
        }
        if let Some(idx) = self.tabs.iter().position(|t| t.key.session_id == session_id) {
            self.close_tab(idx);
        }
    }

    pub fn handle_gone_session(&mut self, missing_id: &str) -> Option<String> {
        let unsent = self.drafts.remove(missing_id).filter(|s| !s.is_empty());
        if let Some(idx) = self
            .tabs
            .iter()
            .position(|t| t.key.session_id == missing_id)
        {
            self.close_tab(idx);
        }
        if let Some(text) = &unsent {
            self.gone_draft_notice = Some(
                "Previous session no longer exists — restored your unsent draft.".to_string(),
            );
            return Some(text.clone());
        }
        None
    }

    pub fn apply_session_created(&mut self, profile: &str, res: SessionCreateResult) {
        let key = SessionKey::new(self.connection_id.clone(), profile, &res.session_id);
        let title = res
            .info
            .as_ref()
            .and_then(|i| i.title.clone())
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "New chat".to_string());
        if res.running {
            self.remote_session_status
                .insert(res.session_id.clone(), "working".to_string());
        } else {
            self.clear_remote_status_for_session(&res.session_id);
        }
        let tr = self.transcripts.entry(key.clone()).or_default();
        tr.running = res.running;
        tr.revision = res.revision;
        tr.execution_generation = res.execution_generation;
        if res.replay_epoch.is_some() {
            tr.replay_epoch = res.replay_epoch;
        }
        tr.last_seq = tr.last_seq.max(res.last_sequence);
        if let Some(info) = &res.info {
            tr.model = info.model.clone();
            tr.provider = info.provider.clone();
            tr.reasoning_effort = info.reasoning_effort.clone();
            tr.reasoning_effort_wire = info.reasoning_effort_wire.clone();
            if let Some(eff) = info
                .reasoning_effort
                .as_deref()
                .filter(|s| !s.trim().is_empty() && is_thinking_enabled(Some(s)))
            {
                tr.last_non_none_effort = Some(eff.to_string());
            }
            if let Some(m) = &info.model {
                self.active_model = m.clone();
            }
            if let Some(p) = &info.provider {
                self.active_provider = p.clone();
            }
            if !info.extra.is_empty() {
                let extra_val = Value::Object(info.extra.clone());
                if let Some(cf) = ContextFillState::parse_from_value(&extra_val) {
                    tr.context_fill = Some(cf);
                }
                if let Some(tot) = extract_token_totals(&extra_val) {
                    tr.total_tokens = Some(tot);
                }
            }
        }
        tr.messages = res
            .messages
            .iter()
            .filter_map(ChatMessage::from_transcript)
            .collect();
        let rows = self
            .sessions_by_profile
            .entry(profile.to_string())
            .or_default();
        if !rows.iter().any(|r| r.id == res.session_id) {
            let now_secs = chrono::Utc::now().timestamp() as f64;
            rows.push(SessionListRow {
                id: res.session_id.clone(),
                title: Some(title.clone()),
                started_at: Some(serde_json::json!(now_secs)),
                last_active_at: Some(serde_json::json!(now_secs)),
                ..Default::default()
            });
            hermes_protocol::sort_session_rows(rows);
        }
        self.open_or_focus_tab(key, title);
    }

    pub fn open_split_session(&mut self, key: SessionKey) {
        self.split_session = Some(key);
        self.split_focused = true;
    }

    pub fn close_split_pane(&mut self) {
        self.split_session = None;
        self.split_focused = false;
    }

    pub fn swap_split_with_primary(&mut self) {
        let Some(split_key) = self.split_session.clone() else {
            return;
        };
        let Some(active_idx) = self.active_tab else {
            return;
        };
        let Some(primary_key) = self.tabs.get(active_idx).map(|t| t.key.clone()) else {
            return;
        };
        self.split_session = Some(primary_key);
        let title = self
            .transcripts
            .get(&split_key)
            .and_then(|t| t.title.clone())
            .filter(|s| !s.trim().is_empty())
            .or_else(|| {
                self.sessions_by_profile
                    .get(&split_key.profile)
                    .and_then(|rows| rows.iter().find(|r| r.id == split_key.session_id))
                    .map(|r| r.display_title().to_string())
            })
            .unwrap_or_else(|| "Chat".to_string());
        self.open_or_focus_tab(split_key, title);
    }

    pub fn apply_session_resumed_background(&mut self, profile: &str, res: SessionResumeResult) {
        let key = SessionKey::new(self.connection_id.clone(), profile, &res.session_id);
        let effective_running = resume_effective_running(&res);
        if effective_running {
            self.remote_session_status
                .insert(res.session_id.clone(), "working".to_string());
        } else {
            self.clear_remote_status_for_session(&res.session_id);
        }
        let tr = self.transcripts.entry(key).or_default();
        hydrate_resumed_messages(tr, &res, effective_running);
        tr.running = effective_running;
        tr.revision = res.revision;
        tr.execution_generation = res.execution_generation;
        if res.replay_epoch.is_some() {
            tr.replay_epoch = res.replay_epoch;
        }
        tr.last_seq = tr.last_seq.max(res.last_sequence);
        if let Some(info) = &res.info {
            tr.model = info.model.clone();
            tr.provider = info.provider.clone();
            tr.reasoning_effort = info.reasoning_effort.clone();
            tr.reasoning_effort_wire = info.reasoning_effort_wire.clone();
            if let Some(t) = info.title.as_deref().filter(|s| !s.trim().is_empty()) {
                tr.title = Some(t.to_string());
            }
            if !info.extra.is_empty() {
                let extra_val = Value::Object(info.extra.clone());
                if let Some(cf) = ContextFillState::parse_from_value(&extra_val) {
                    tr.context_fill = Some(cf);
                }
                if let Some(tot) = extract_token_totals(&extra_val) {
                    tr.total_tokens = Some(tot);
                }
            }
        }
        tr.pending_requests.retain(|r| r.handle.is_some());
        let mut has_prompts = false;
        for raw_prompt in &res.prompts {
            if let Some(pr) =
                pending_request_from_prompt(&res.session_id, res.execution_generation, raw_prompt)
            {
                has_prompts = true;
                if !tr.pending_requests.iter().any(|r| r.id == pr.id) {
                    tr.pending_requests.push(pr);
                }
            }
        }
        tr.queued_prompts = queued_prompts_from_pending(&res.pending, &tr.queued_prompts);
        tr.unknown_admission = unknown_admission_from_pending(&res.pending);
        if let Some(ts) = &res.todo_state {
            tr.todos = parse_todo_items(ts);
        }
        if has_prompts {
            self.remote_session_status
                .insert(res.session_id.clone(), "waiting".to_string());
        }
    }

    pub fn apply_session_resumed(&mut self, profile: &str, res: SessionResumeResult) {
        let key = SessionKey::new(self.connection_id.clone(), profile, &res.session_id);
        let title = res
            .info
            .as_ref()
            .and_then(|i| i.title.clone())
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| {
                self.sessions_by_profile
                    .get(profile)
                    .and_then(|rows| rows.iter().find(|r| r.id == res.session_id))
                    .map(|r| r.display_title().to_string())
                    .unwrap_or_else(|| "Chat".to_string())
            });
        let effective_running = resume_effective_running(&res);
        if effective_running {
            self.remote_session_status
                .insert(res.session_id.clone(), "working".to_string());
        } else {
            self.clear_remote_status_for_session(&res.session_id);
        }
        let tr = self.transcripts.entry(key.clone()).or_default();
        hydrate_resumed_messages(tr, &res, effective_running);
        tr.running = effective_running;
        tr.revision = res.revision;
        tr.execution_generation = res.execution_generation;
        if res.replay_epoch.is_some() {
            tr.replay_epoch = res.replay_epoch;
        }
        tr.last_seq = tr.last_seq.max(res.last_sequence);
        if let Some(info) = &res.info {
            tr.model = info.model.clone();
            tr.provider = info.provider.clone();
            tr.reasoning_effort = info.reasoning_effort.clone();
            tr.reasoning_effort_wire = info.reasoning_effort_wire.clone();
            if let Some(eff) = info
                .reasoning_effort
                .as_deref()
                .filter(|s| !s.trim().is_empty() && is_thinking_enabled(Some(s)))
            {
                tr.last_non_none_effort = Some(eff.to_string());
            }
            if let Some(m) = &info.model {
                self.active_model = m.clone();
            }
            if let Some(p) = &info.provider {
                self.active_provider = p.clone();
            }
            if !info.extra.is_empty() {
                let extra_val = Value::Object(info.extra.clone());
                if let Some(cf) = ContextFillState::parse_from_value(&extra_val) {
                    tr.context_fill = Some(cf);
                }
                if let Some(tot) = extract_token_totals(&extra_val) {
                    tr.total_tokens = Some(tot);
                }
            }
        }
        tr.pending_requests.retain(|r| r.handle.is_some());
        tr.pending_connection = res
            .pending_connection
            .as_deref()
            .and_then(PendingConnectionOp::from_raw)
            .filter(|op| !op.settled);
        let mut has_prompts = tr.pending_connection.is_some();
        for raw_prompt in &res.prompts {
            if let Some(pr) =
                pending_request_from_prompt(&res.session_id, res.execution_generation, raw_prompt)
            {
                has_prompts = true;
                if !tr.pending_requests.iter().any(|r| r.id == pr.id) {
                    tr.pending_requests.push(pr);
                }
            }
        }
        tr.queued_prompts = queued_prompts_from_pending(&res.pending, &tr.queued_prompts);
        tr.unknown_admission = unknown_admission_from_pending(&res.pending);
        if let Some(ts) = &res.todo_state {
            tr.todos = parse_todo_items(ts);
        }
        if has_prompts {
            self.remote_session_status
                .insert(res.session_id.clone(), "waiting".to_string());
        }
        self.open_or_focus_tab(key, title);
    }

    pub fn apply_models(&mut self, res: ModelOptionsResult) {
        if !res.model.is_empty() {
            self.active_model = res.model;
        }
        if !res.provider.is_empty() {
            self.active_provider = res.provider;
        }
        self.model_providers = res.providers;
    }

    pub fn flattened_models(&self) -> Vec<(String, String, String, String)> {
        // (provider_slug, provider_name, model_id, search_text)
        let mut out = Vec::new();
        for prov in &self.model_providers {
            for m in prov.model_ids() {
                let search = format!("{} {} {}", prov.name, prov.slug, m);
                out.push((prov.slug.clone(), prov.name.clone(), m, search));
            }
        }
        out
    }

    pub fn apply_catalog(&mut self, catalog: CommandsCatalogResult) {
        self.slash_suggestions = filter_desktop_catalog_suggestions(&catalog);
    }

    pub fn active_projects_for(&self, profile: &str) -> Vec<&ProjectRow> {
        self.projects_by_profile
            .get(profile)
            .map(|list| list.iter().filter(|p| !p.archived).collect())
            .unwrap_or_default()
    }

    pub fn is_project_collapsed(&self, profile: &str, project_id: &str) -> bool {
        self.collapsed_projects
            .contains(&format!("{profile}:{project_id}"))
    }

    pub fn toggle_project_collapsed(&mut self, profile: &str, project_id: &str) {
        let key = format!("{profile}:{project_id}");
        if !self.collapsed_projects.remove(&key) {
            self.collapsed_projects.insert(key);
        }
    }

    pub fn apply_projects(
        &mut self,
        profile: String,
        projects: Vec<ProjectRow>,
        active_id: Option<String>,
    ) {
        self.projects_by_profile.insert(profile.clone(), projects);
        if let Some(aid) = active_id.filter(|s| !s.trim().is_empty()) {
            self.active_project_by_profile.insert(profile, aid);
        } else {
            self.active_project_by_profile.remove(&profile);
        }
    }

    pub fn apply_local_session_project(
        &mut self,
        profile: &str,
        session_id: &str,
        membership: &ProjectMembershipEdit,
    ) {
        let new_val = match membership {
            ProjectMembershipEdit::Assigned(pid) => Some(pid.clone()),
            ProjectMembershipEdit::Detached => Some(String::new()),
            ProjectMembershipEdit::Auto => None,
        };
        if let Some(rows) = self.sessions_by_profile.get_mut(profile) {
            for row in rows.iter_mut() {
                if row.id == session_id || row.effective_id() == session_id {
                    row.project_id = new_val.clone();
                }
            }
        }
    }

    pub fn apply_gateway_event(&mut self, env: GatewayEventEnvelope) {
        if let Some(sid) = env.session_id.as_deref() {
            let key = self.find_or_default_key(sid);
            if let Some(tr) = self.transcripts.get_mut(&key) {
                tr.last_event_at = Some(std::time::Instant::now());
                if let Some(seq) = env.seq {
                    tr.last_seq = tr.last_seq.max(seq);
                }
                if let Some(exec_gen) = env.execution_generation {
                    tr.execution_generation = tr.execution_generation.max(exec_gen);
                }
            }
        }

        match env.event {
            GatewayEvent::GatewayReady { skin, .. } => {
                self.connection = ConnectionBanner::Connected;
                if let Some(s) = skin {
                    self.skin_override = Some(s);
                    self.refresh_palette();
                }
            }
            GatewayEvent::MessageStart { raw } => {
                if let Some(sid) = env.session_id {
                    let key = self.find_or_default_key(&sid);
                    self.remote_session_status
                        .insert(sid, "working".to_string());
                    let tr = self.transcripts.entry(key).or_default();
                    let dk = raw.get("display_kind").and_then(Value::as_str);
                    let dt = raw.get("display_text").and_then(Value::as_str);
                    let txt = raw.get("text").and_then(Value::as_str);
                    if dk.is_some_and(is_notice_display_kind)
                        || txt.is_some_and(is_internal_notice_text)
                    {
                        let notice = ChatMessage::from_user_or_notice(
                            txt.unwrap_or("").to_string(),
                            dk,
                            dt,
                        );
                        let is_dup = tr.messages.iter().rev().find(|m| !m.streaming).is_some_and(
                            |last| {
                                last.role == MessageRole::Notice
                                    && last.notice_title == notice.notice_title
                                    && last.text == notice.text
                            },
                        );
                        if !is_dup {
                            let has_empty_placeholder = tr.messages.last().is_some_and(|m| {
                                m.role == MessageRole::Assistant
                                    && m.streaming
                                    && m.text.is_empty()
                                    && m.thinking.is_empty()
                                    && m.tools.is_empty()
                                    && m.media_paths.is_empty()
                            });
                            if has_empty_placeholder {
                                let idx = tr.messages.len() - 1;
                                tr.messages.insert(idx, notice);
                            } else {
                                tr.messages.push(notice);
                            }
                        }
                    }
                    tr.running = true;
                    tr.failed = false;
                    tr.prompt_suggestion = None;
                    tr.billing_block = None;
                    if dk.is_none()
                        && raw.get("user_prompt_deferred").and_then(Value::as_bool) != Some(true)
                        && let Some(peer_text) = raw
                            .get("user_text")
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                    {
                        let dup_user = tr
                            .messages
                            .iter()
                            .rev()
                            .find(|m| !m.streaming && m.role == MessageRole::User)
                            .is_some_and(|m| m.text.trim() == peer_text);
                        if !dup_user {
                            let user_msg = ChatMessage::user(peer_text.to_string());
                            let has_empty_placeholder = tr.messages.last().is_some_and(|m| {
                                m.role == MessageRole::Assistant
                                    && m.streaming
                                    && m.text.is_empty()
                                    && m.thinking.is_empty()
                                    && m.tools.is_empty()
                                    && m.media_paths.is_empty()
                            });
                            if has_empty_placeholder {
                                let idx = tr.messages.len() - 1;
                                tr.messages.insert(idx, user_msg);
                            } else {
                                tr.messages.push(user_msg);
                            }
                        }
                    }
                    tr.ensure_streaming_assistant();
                }
            }
            GatewayEvent::MessageDelta { text, .. } => {
                if let Some(sid) = env.session_id {
                    let key = self.find_or_default_key(&sid);
                    self.remote_session_status
                        .insert(sid, "working".to_string());
                    let tr = self.transcripts.entry(key).or_default();
                    tr.running = true;
                    if tr
                        .status_text
                        .as_deref()
                        .is_some_and(|s| s.starts_with("Drafting "))
                    {
                        tr.status_text = None;
                    }
                    let msg = tr.ensure_streaming_assistant();
                    msg.text.push_str(&text);
                }
            }
            GatewayEvent::MessageInterim {
                text,
                already_streamed,
            } => {
                if let Some(sid) = env.session_id
                    && !text.trim().is_empty()
                {
                    let key = self.find_or_default_key(&sid);
                    self.remote_session_status
                        .insert(sid, "working".to_string());
                    let tr = self.transcripts.entry(key).or_default();
                    tr.running = true;
                    if tr.compressing.is_none() {
                        tr.status_text = None;
                    }
                    let trimmed = text.trim().to_string();
                    let msg = tr.ensure_streaming_assistant();
                    if msg.text.trim().is_empty() {
                        msg.text = text;
                        msg.streaming = false;
                    } else if already_streamed || msg.text.trim() == trimmed {
                        if text.len() > msg.text.len() {
                            msg.text = text;
                        }
                        msg.streaming = false;
                    } else {
                        msg.streaming = false;
                        let mut interim = ChatMessage::assistant_streaming();
                        interim.text = text;
                        interim.streaming = false;
                        tr.messages.push(interim);
                    }
                    tr.messages.push(ChatMessage::assistant_streaming());
                }
            }
            GatewayEvent::ThinkingDelta { text } => {
                if let Some(sid) = env.session_id {
                    let key = self.find_or_default_key(&sid);
                    if text.trim().is_empty() {
                        let tr = self.transcripts.entry(key).or_default();
                        if tr.compressing.is_none() {
                            tr.status_text = None;
                        }
                    } else {
                        self.remote_session_status
                            .insert(sid, "working".to_string());
                        let tr = self.transcripts.entry(key).or_default();
                        tr.running = true;
                        if tr.compressing.is_none() {
                            tr.status_text = Some(text);
                        }
                    }
                }
            }
            GatewayEvent::ReasoningDelta { text } => {
                if let Some(sid) = env.session_id {
                    let key = self.find_or_default_key(&sid);
                    self.remote_session_status
                        .insert(sid, "working".to_string());
                    let tr = self.transcripts.entry(key).or_default();
                    tr.running = true;
                    let msg = tr.ensure_streaming_assistant();
                    msg.thinking.push_str(&text);
                }
            }
            GatewayEvent::MoaProgress {
                kind,
                label,
                index,
                count,
                text,
            } => {
                if let Some(sid) = env.session_id {
                    let key = self.find_or_default_key(&sid);
                    let tr = self.transcripts.entry(key).or_default();
                    if kind == "moa.reference" {
                        let lbl = label.unwrap_or_else(|| "reference".to_string());
                        let header = match (index, count) {
                            (Some(i), Some(n)) => format!("◇ Reference {i}/{n} — {lbl}"),
                            _ => format!("◇ Reference — {lbl}"),
                        };
                        let body = text.unwrap_or_default();
                        let msg = tr.ensure_streaming_assistant();
                        msg.thinking.push_str(&format!("{header}\n{body}\n\n"));
                    } else if kind == "moa.aggregating" || kind == "moa.phase" {
                        tr.status_text = Some("MoA: aggregating…".to_string());
                    } else if let (Some(i), Some(n)) = (index, count) {
                        tr.status_text = Some(format!("MoA: {i}/{n} references"));
                    }
                }
            }
            GatewayEvent::TodoUpdated { todos, .. } => {
                if let Some(sid) = env.session_id {
                    let key = self.find_or_default_key(&sid);
                    let tr = self.transcripts.entry(key).or_default();
                    tr.todos = parse_todo_items(&Value::Array(todos));
                }
            }
            GatewayEvent::SessionControlUpdate { control } => {
                if let Some(sid) = env.session_id {
                    let key = self.find_or_default_key(&sid);
                    let tr = self.transcripts.entry(key).or_default();
                    tr.control = SessionControlState::from_value(&control);
                }
            }
            GatewayEvent::PromptSuggestion { text, clear } => {
                if let Some(sid) = env.session_id {
                    let key = self.find_or_default_key(&sid);
                    let tr = self.transcripts.entry(key).or_default();
                    tr.prompt_suggestion = if clear {
                        None
                    } else {
                        text.filter(|s| !s.trim().is_empty())
                    };
                }
            }
            GatewayEvent::ReviewSummary { text } => {
                let trimmed = text.trim();
                if !trimmed.is_empty() {
                    let (label, detail) = parse_review_summary_text(trimmed);
                    let key = env
                        .session_id
                        .as_deref()
                        .map(|sid| self.find_or_default_key(sid))
                        .or_else(|| self.active_key().cloned());
                    if let Some(key) = key {
                        let tr = self.transcripts.entry(key).or_default();
                        tr.messages.push(ChatMessage::review_note(label, detail));
                    }
                }
            }
            GatewayEvent::ToolStart {
                tool_id,
                name,
                context,
                args,
            } => {
                if let Some(sid) = env.session_id {
                    let key = self.find_or_default_key(&sid);
                    self.remote_session_status
                        .insert(sid, "working".to_string());
                    let tr = self.transcripts.entry(key).or_default();
                    tr.running = true;
                    if tr
                        .status_text
                        .as_deref()
                        .is_some_and(|s| s.starts_with("Drafting "))
                    {
                        tr.status_text = None;
                    }
                    let msg = tr.ensure_streaming_assistant();
                    let args_preview = args
                        .as_ref()
                        .and_then(|v| serde_json::to_string(v).ok())
                        .map(|s| truncate_chars(&s, 220));
                    if !msg
                        .tools
                        .iter()
                        .any(|t| t.tool_id == tool_id && !tool_id.is_empty())
                    {
                        msg.tools.push(ToolCallItem {
                            tool_id,
                            name,
                            context,
                            args_preview,
                            args_json: args,
                            progress: None,
                            result_text: None,
                            duration_s: None,
                            image_path: None,
                            done: false,
                            error: false,
                            expanded: false,
                            created_at: Some(std::time::Instant::now()),
                            risk_warning: None,
                        });
                    }
                }
            }
            GatewayEvent::ToolGenerating { name, .. } => {
                if let Some(sid) = env.session_id {
                    let key = self.find_or_default_key(&sid);
                    if let Some(tr) = self.transcripts.get_mut(&key)
                        && tr.running
                    {
                        let label = name
                            .as_deref()
                            .filter(|s| !s.trim().is_empty())
                            .map(|n| format!("Drafting {n}…"))
                            .unwrap_or_else(|| "Drafting tool call…".to_string());
                        tr.status_text = Some(label);
                    }
                }
            }
            GatewayEvent::ToolOutputRisk {
                tool_id,
                name,
                risk,
                findings,
                redacted,
            } => {
                if let Some(sid) = env.session_id {
                    let key = self.find_or_default_key(&sid);
                    if let Some(tr) = self.transcripts.get_mut(&key)
                        && let Some(msg) = tr
                            .messages
                            .iter_mut()
                            .rev()
                            .find(|m| m.role == MessageRole::Assistant)
                        && let Some(item) = msg.tools.iter_mut().rev().find(|t| {
                            (!tool_id.is_empty() && t.tool_id == tool_id)
                                || (!name.is_empty() && t.name == name)
                        })
                    {
                        let red = if redacted { " (redacted)" } else { "" };
                        let detail = if findings.is_empty() {
                            String::new()
                        } else {
                            format!(": {}", findings.join("; "))
                        };
                        item.risk_warning = Some(format!("{risk} risk{red}{detail}"));
                    }
                }
            }
            GatewayEvent::ToolProgress { tool_id, text } => {
                if let Some(sid) = env.session_id
                    && let Some(prog) = text.map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
                {
                    let key = self.find_or_default_key(&sid);
                    if let Some(tr) = self.transcripts.get_mut(&key)
                        && let Some(msg) = tr
                            .messages
                            .iter_mut()
                            .rev()
                            .find(|m| m.role == MessageRole::Assistant)
                    {
                        let target = if let Some(tid) = tool_id.as_deref().filter(|s| !s.is_empty())
                        {
                            msg.tools
                                .iter_mut()
                                .rev()
                                .find(|t| t.tool_id == tid)
                        } else {
                            msg.tools.iter_mut().rev().find(|t| !t.done)
                        };
                        if let Some(item) = target {
                            item.progress = Some(truncate_chars(&prog, 140));
                        }
                    }
                }
            }
            GatewayEvent::ToolComplete {
                tool_id,
                name,
                duration_s,
                summary,
                result_text,
                result,
                image_path,
            } => {
                if let Some(sid) = env.session_id {
                    let key = self.find_or_default_key(&sid);
                    let tr = self.transcripts.entry(key).or_default();
                    let msg = tr.ensure_streaming_assistant();
                    let result_err = result.as_ref().is_some_and(|r| {
                        r.get("error").is_some_and(|e| !e.is_null())
                            || r.get("ok").and_then(Value::as_bool) == Some(false)
                    });
                    let text = result_text
                        .or(summary)
                        .or_else(|| result.map(|r| r.to_string()))
                        .map(|s| truncate_chars(&s, 4000));
                    let text_err = text.as_deref().is_some_and(|t| {
                        let l = t.trim_start();
                        let lower = l.to_ascii_lowercase();
                        l.starts_with("Error:")
                            || l.starts_with("error:")
                            || lower.contains("user's computer is not connected")
                            || lower.contains("execution on this computer")
                    });
                    let is_err = result_err || text_err;
                    if name == "image_generate"
                        && !is_err
                        && let Some(ref img_p) = image_path
                        && !img_p.trim().is_empty()
                        && !msg.media_paths.contains(img_p)
                    {
                        msg.media_paths.push(img_p.clone());
                    }
                    if is_err {
                        msg.tools_group_expanded = true;
                    }
                    if let Some(item) = msg
                        .tools
                        .iter_mut()
                        .rev()
                        .find(|t| (!tool_id.is_empty() && t.tool_id == tool_id) || t.name == name)
                    {
                        item.done = true;
                        item.error = is_err;
                        if is_err {
                            item.expanded = true;
                        }
                        item.progress = None;
                        item.duration_s = duration_s;
                        item.result_text = text;
                        item.image_path = image_path;
                    }
                }
            }
            GatewayEvent::MessageComplete {
                text,
                reasoning,
                error,
                usage,
                raw,
                ..
            } => {
                if let Some(sid) = env.session_id {
                    let is_active = self.active_session_id() == Some(sid.as_str());
                    let key = self.find_or_default_key(&sid);
                    let prof = key.profile.clone();
                    self.clear_remote_status_for_session(&sid);
                    let tr = self.transcripts.entry(key).or_default();
                    tr.running = false;
                    tr.last_event_at = None;
                    tr.status_text = None;
                    tr.turn_started_at = None;
                    if tr.compressing.as_ref().is_some_and(|c| !c.deferred) {
                        tr.compressing = None;
                    }
                    if error.is_some() {
                        tr.failed = true;
                    }
                    if !is_active {
                        tr.unread = true;
                    }
                    let drop_empty_placeholder = error.is_none()
                        && tr.messages.len() >= 2
                        && tr.messages.last().is_some_and(|m| {
                            m.role == MessageRole::Assistant
                                && m.streaming
                                && m.text.is_empty()
                                && m.thinking.is_empty()
                                && m.tools.is_empty()
                                && m.media_paths.is_empty()
                                && m.error.is_none()
                        })
                        && tr.messages[tr.messages.len() - 2].role == MessageRole::Assistant
                        && !tr.messages[tr.messages.len() - 2].streaming
                        && match text.as_deref().map(str::trim) {
                            None | Some("") => true,
                            Some(t) => t == tr.messages[tr.messages.len() - 2].text.trim(),
                        };
                    if drop_empty_placeholder {
                        tr.messages.pop();
                        if let Some(msg) = tr.messages.last_mut() {
                            if let Some(r) = raw
                                .get("display_reasoning")
                                .and_then(Value::as_str)
                                .map(ToString::to_string)
                                .or(reasoning)
                                && msg.thinking.is_empty()
                            {
                                msg.thinking = r;
                            }
                            if let Some(u) = usage {
                                let inp = u.get("input_tokens").and_then(Value::as_u64);
                                let out = u.get("output_tokens").and_then(Value::as_u64);
                                if let (Some(i), Some(o)) = (inp, out) {
                                    msg.usage_summary = Some(format!("{i} in / {o} out"));
                                    tr.total_tokens = Some((i, o));
                                }
                            }
                        }
                    } else {
                        let msg = tr.ensure_streaming_assistant();
                        msg.streaming = false;
                        if let Some(t) = text
                            && (msg.text.is_empty() || t.len() >= msg.text.len())
                        {
                            msg.text = t;
                        }
                        if let Some(r) = raw
                            .get("display_reasoning")
                            .and_then(Value::as_str)
                            .map(ToString::to_string)
                            .or(reasoning)
                            && msg.thinking.is_empty()
                        {
                            msg.thinking = r;
                        }
                        msg.error = error;
                        if let Some(u) = usage {
                            let inp = u.get("input_tokens").and_then(Value::as_u64);
                            let out = u.get("output_tokens").and_then(Value::as_u64);
                            if let (Some(i), Some(o)) = (inp, out) {
                                msg.usage_summary = Some(format!("{i} in / {o} out"));
                                tr.total_tokens = Some((i, o));
                            }
                            if let Some(cf) = ContextFillState::parse_from_value(&u) {
                                tr.context_fill = Some(cf);
                            }
                        }
                        if tr.context_fill.is_none()
                            && let Some(cf) = ContextFillState::parse_from_value(&raw)
                        {
                            tr.context_fill = Some(cf);
                        }
                    }
                    if let Some(bb) = raw
                        .get("billing")
                        .or_else(|| raw.get("billing_block"))
                        .filter(|v| v.is_object())
                    {
                        let provider = bb
                            .get("provider_label")
                            .or_else(|| bb.get("provider"))
                            .and_then(Value::as_str)
                            .unwrap_or("Provider")
                            .to_string();
                        let message = bb
                            .get("message")
                            .and_then(Value::as_str)
                            .unwrap_or("Credits exhausted or billing required.")
                            .to_string();
                        let url = bb
                            .get("billing_url")
                            .or_else(|| bb.get("url"))
                            .and_then(Value::as_str)
                            .map(ToString::to_string);
                        tr.billing_block = Some(BillingBlockBanner {
                            provider,
                            message,
                            url,
                        });
                    }
                    if let Some(w) = raw
                        .get("warning")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                    {
                        tr.messages.push(ChatMessage::system_note(w.to_string()));
                    }
                    disarm_pending_requests(&mut tr.pending_requests, true);
                    if !tr.queued_prompts.is_empty() {
                        let next = tr.queued_prompts.remove(0);
                        tr.messages.push(ChatMessage::from_user_or_notice(
                            next.text,
                            next.display_kind.as_deref(),
                            next.display_text.as_deref(),
                        ));
                        tr.running = true;
                        tr.ensure_streaming_assistant();
                    }
                    self.touch_session_activity(&prof, &sid);
                }
            }
            GatewayEvent::SessionUsage {
                input_tokens,
                output_tokens,
                raw,
            } => {
                if let Some(sid) = env.session_id {
                    let key = self.find_or_default_key(&sid);
                    let tr = self.transcripts.entry(key).or_default();
                    if let (Some(i), Some(o)) = (input_tokens, output_tokens) {
                        tr.total_tokens = Some((i, o));
                    } else if let Some(tot) = extract_token_totals(&raw) {
                        tr.total_tokens = Some(tot);
                    }
                    if let Some(cf) = ContextFillState::parse_from_value(&raw) {
                        tr.context_fill = Some(cf);
                    }
                }
            }
            GatewayEvent::SessionTitle { session_id, title } => {
                if !title.trim().is_empty() {
                    if !session_id.is_empty() {
                        self.apply_session_title(&session_id, &title);
                    }
                    if let Some(outer_sid) = env.session_id.as_deref()
                        && outer_sid != session_id
                    {
                        self.apply_session_title(outer_sid, &title);
                    }
                }
            }
            GatewayEvent::SessionInfo { raw } => {
                let inner_sid = raw.get("session_id").and_then(Value::as_str);
                if let Some(title) = raw.get("title").and_then(Value::as_str)
                    && !title.trim().is_empty()
                {
                    if let Some(sid) = inner_sid {
                        self.apply_session_title(sid, title);
                    }
                    if let Some(outer_sid) = env.session_id.as_deref() {
                        self.apply_session_title(outer_sid, title);
                    }
                }
                if let Some(sid) = inner_sid.or(env.session_id.as_deref()) {
                    let key = self.find_or_default_key(sid);
                    let is_active = self.active_key() == Some(&key);
                    let tr = self.transcripts.entry(key).or_default();
                    if let Some(eff) = raw.get("reasoning_effort").and_then(Value::as_str) {
                        tr.reasoning_effort = Some(eff.to_string());
                        if !eff.trim().is_empty() && is_thinking_enabled(Some(eff)) {
                            tr.last_non_none_effort = Some(eff.to_string());
                        }
                    }
                    if let Some(wire) = raw.get("reasoning_effort_wire").and_then(Value::as_str) {
                        tr.reasoning_effort_wire = Some(wire.to_string());
                    }
                    if let Some(m) = raw.get("model").and_then(Value::as_str)
                        && !m.is_empty()
                    {
                        tr.model = Some(m.to_string());
                        if is_active {
                            self.active_model = m.to_string();
                        }
                    }
                    if let Some(p) = raw.get("provider").and_then(Value::as_str)
                        && !p.is_empty()
                    {
                        tr.provider = Some(p.to_string());
                        if is_active {
                            self.active_provider = p.to_string();
                        }
                    }
                    if let Some(rev) = raw.get("revision").and_then(Value::as_u64) {
                        tr.revision = tr.revision.max(rev);
                    }
                    if let Some(eg) = raw.get("execution_generation").and_then(Value::as_u64) {
                        tr.execution_generation = tr.execution_generation.max(eg);
                    }
                    if let Some(cf) = ContextFillState::parse_from_value(&raw) {
                        tr.context_fill = Some(cf);
                    }
                    if let Some(tot) = extract_token_totals(&raw) {
                        tr.total_tokens = Some(tot);
                    }
                    if let Some(pending) = raw.get("pending").and_then(Value::as_array) {
                        tr.queued_prompts =
                            queued_prompts_from_pending(pending, &tr.queued_prompts);
                        tr.unknown_admission = unknown_admission_from_pending(pending);
                    }
                    if let Some(held) = raw.get("queue_held").and_then(Value::as_bool) {
                        tr.queue_held = held;
                    }
                    if let Some(cwd) = raw
                        .get("cwd")
                        .and_then(Value::as_str)
                        .filter(|s| !s.trim().is_empty())
                    {
                        tr.cwd = Some(cwd.to_string());
                    }
                }
            }
            GatewayEvent::StatusUpdate { kind, text, .. } => {
                if let Some(sid) = env.session_id {
                    let key = self.find_or_default_key(&sid);
                    let tr = self.transcripts.entry(key).or_default();
                    let k = kind.as_deref().unwrap_or("");
                    let raw_t = text.as_deref().map(str::trim).unwrap_or("");
                    if matches!(k, "compressing" | "compacting")
                        || raw_t.contains("Compacting context")
                    {
                        let cleaned = clean_compaction_status_text(raw_t);
                        let detail = (!cleaned.is_empty()).then_some(cleaned);
                        if let Some(c) = tr.compressing.as_mut() {
                            c.phase = CompressingPhase::Summarizing;
                            if detail.is_some() {
                                c.detail = detail.clone();
                            }
                            c.heartbeats = c.heartbeats.saturating_add(1);
                        } else {
                            let mut c = CompressingState::new(None);
                            c.phase = CompressingPhase::Summarizing;
                            c.detail = detail.clone();
                            tr.compressing = Some(c);
                        }
                        tr.status_text = detail;
                    } else if k == "compacted"
                        || raw_t.eq_ignore_ascii_case("ready")
                        || raw_t.contains("Context compaction complete")
                        || raw_t.contains("Context compression complete")
                    {
                        if let Some(prev) = tr.compressing.take()
                            && prev.deferred
                        {
                            tr.messages.push(ChatMessage::system_note(
                                "Context compacted.".to_string(),
                            ));
                        }
                        if raw_t.eq_ignore_ascii_case("ready") {
                            tr.status_text = None;
                        } else {
                            tr.status_text = text;
                        }
                    } else {
                        tr.status_text = text;
                    }
                }
            }
            GatewayEvent::ApprovalRequest { raw } | GatewayEvent::ClarifyRequest { raw } => {
                if let Some(sid) = env
                    .session_id
                    .as_deref()
                    .or_else(|| raw.get("session_id").and_then(Value::as_str))
                {
                    let key = self.find_or_default_key(sid);
                    let fallback_gen = self
                        .transcripts
                        .get(&key)
                        .map(|t| t.execution_generation)
                        .unwrap_or(0);
                    if let Some(pr) = pending_request_from_prompt(sid, fallback_gen, &raw) {
                        self.upsert_canonical_prompt(&key.profile, sid, pr);
                    }
                }
            }
            GatewayEvent::ApprovalSettled { prompt_id }
            | GatewayEvent::ClarifySettled { prompt_id } => {
                if !prompt_id.is_empty() {
                    self.settle_canonical_prompt(env.session_id.as_deref(), &prompt_id);
                }
            }
            GatewayEvent::ConnectionRequest { raw } => {
                if let Some(sid) = env
                    .session_id
                    .as_deref()
                    .or_else(|| raw.get("session_id").and_then(Value::as_str))
                    .or_else(|| raw.pointer("/owner/session_id").and_then(Value::as_str))
                    && let Some(op) = PendingConnectionOp::from_raw(&raw)
                {
                    let key = self.find_or_default_key(sid);
                    let tr = self.transcripts.entry(key).or_default();
                    let should_replace = tr
                        .pending_connection
                        .as_ref()
                        .is_none_or(|cur| cur.op_id != op.op_id || op.seq >= cur.seq);
                    if should_replace {
                        let is_settled = op.settled;
                        tr.pending_connection = (!is_settled).then_some(op);
                        if !is_settled {
                            self.remote_session_status
                                .insert(sid.to_string(), "waiting".to_string());
                        }
                    }
                }
            }
            GatewayEvent::ConnectionUpdate { raw } => {
                if raw.pointer("/owner/type").and_then(Value::as_str) == Some("account") {
                    return;
                }
                if let Some(sid) = env
                    .session_id
                    .as_deref()
                    .or_else(|| raw.pointer("/owner/session_id").and_then(Value::as_str))
                    .or_else(|| raw.get("session_id").and_then(Value::as_str))
                    && let Some(op) = PendingConnectionOp::from_raw(&raw)
                {
                    let key = self.find_or_default_key(sid);
                    let tr = self.transcripts.entry(key).or_default();
                    let applies = match tr.pending_connection.as_ref() {
                        Some(cur) if cur.op_id == op.op_id => op.seq >= cur.seq,
                        None => !op.settled,
                        Some(_) => false,
                    };
                    if applies {
                        if op.settled {
                            tr.pending_connection = None;
                            if tr.pending_requests.is_empty()
                                && self
                                    .remote_session_status
                                    .get(sid)
                                    .is_some_and(|s| s == "waiting")
                            {
                                self.clear_remote_status_for_session(sid);
                            }
                        } else {
                            tr.pending_connection = Some(op);
                            self.remote_session_status
                                .insert(sid.to_string(), "waiting".to_string());
                        }
                    }
                }
            }
            GatewayEvent::RequestCancel { id, .. } => {
                for tr in self.transcripts.values_mut() {
                    tr.pending_requests.retain(|r| {
                        let drop = r.id == id;
                        if drop && let Some(h) = &r.handle {
                            h.disarm();
                        }
                        !drop
                    });
                }
            }
            GatewayEvent::ApprovalCancelled {
                session_id,
                request_ids,
                ..
            } => {
                let key = self.find_or_default_key(&session_id);
                if let Some(tr) = self.transcripts.get_mut(&key) {
                    tr.pending_requests.retain(|r| {
                        let drop = if request_ids.is_empty() {
                            matches!(r.kind, ServerRequestKind::Approval(_))
                        } else {
                            request_ids.contains(&r.id)
                        };
                        if drop && let Some(h) = &r.handle {
                            h.disarm();
                        }
                        !drop
                    });
                }
            }
            GatewayEvent::Error { message, .. } => {
                let msg_text = if message.trim().is_empty() {
                    "Hermes reported an error".to_string()
                } else {
                    message
                };
                if let Some(sid) = env.session_id {
                    let key = self.find_or_default_key(&sid);
                    self.clear_remote_status_for_session(&sid);
                    let tr = self.transcripts.entry(key).or_default();
                    tr.running = false;
                    tr.failed = true;
                    tr.status_text = None;
                    tr.turn_started_at = None;
                    tr.compressing = None;
                    disarm_pending_requests(&mut tr.pending_requests, false);
                    if let Some(last) = tr.messages.iter_mut().rev().find(|m| m.streaming) {
                        last.streaming = false;
                        last.error = Some(msg_text);
                    } else {
                        tr.messages
                            .push(ChatMessage::system_note(format!("Error: {msg_text}")));
                    }
                } else {
                    self.upsert_agent_notice(AgentNotice {
                        key: format!("error:{msg_text}"),
                        text: msg_text,
                        detail: None,
                        level: "error".to_string(),
                        action_url: None,
                        action_label: None,
                    });
                }
            }
            GatewayEvent::Notice { message } => {
                let trimmed = message.trim();
                if !trimmed.is_empty() {
                    if let Some(sid) = env.session_id {
                        let key = self.find_or_default_key(&sid);
                        let tr = self.transcripts.entry(key).or_default();
                        tr.messages
                            .push(ChatMessage::system_note(trimmed.to_string()));
                    } else {
                        self.upsert_agent_notice(AgentNotice {
                            key: format!("notice:{trimmed}"),
                            text: trimmed.to_string(),
                            detail: None,
                            level: "info".to_string(),
                            action_url: None,
                            action_label: None,
                        });
                    }
                }
            }
            GatewayEvent::NotificationShow {
                key,
                text,
                detail,
                level,
                ..
            } => {
                let trimmed = text.trim();
                if !trimmed.is_empty() {
                    let nkey = key
                        .filter(|k| !k.trim().is_empty())
                        .unwrap_or_else(|| trimmed.to_string());
                    self.upsert_agent_notice(AgentNotice {
                        key: nkey,
                        text: trimmed.to_string(),
                        detail: detail.filter(|d| !d.trim().is_empty()),
                        level,
                        action_url: None,
                        action_label: None,
                    });
                }
            }
            GatewayEvent::NotificationClear { key, .. } => {
                if !key.trim().is_empty() {
                    self.agent_notices.retain(|n| n.key != key);
                }
            }
            GatewayEvent::BillingStepUp {
                verification_url,
                user_code,
            } => {
                self.upsert_agent_notice(AgentNotice {
                    key: "billing.step_up".to_string(),
                    text: format!("Verify billing in browser — code: {user_code}"),
                    detail: None,
                    level: "warn".to_string(),
                    action_url: (!verification_url.trim().is_empty()).then_some(verification_url),
                    action_label: Some("Open verification".to_string()),
                });
            }
            GatewayEvent::SideAgentComplete {
                kind,
                task_id,
                question,
                text,
            } => {
                if let Some(sid) = env.session_id
                    && !text.trim().is_empty()
                {
                    let key = self.find_or_default_key(&sid);
                    let tr = self.transcripts.entry(key).or_default();
                    let stable_id = format!("{kind}-{}", task_id.as_deref().unwrap_or("done"));
                    let already = tr
                        .messages
                        .iter()
                        .any(|m| m.id == stable_id && m.text == text);
                    if !already {
                        let (title, expanded) = if kind == "btw.complete" {
                            let q = question
                                .as_deref()
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                                .map(|s| format!(": {s}"))
                                .unwrap_or_default();
                            (format!("btw{q}"), true)
                        } else {
                            let tid = task_id
                                .as_deref()
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                                .map(|s| format!(" {s}"))
                                .unwrap_or_default();
                            (format!("Background task{tid}"), false)
                        };
                        let mut msg = ChatMessage::notice(title, text);
                        msg.id = stable_id;
                        msg.notice_expanded = expanded;
                        tr.messages.push(msg);
                    }
                }
            }
            GatewayEvent::PluginCard {
                plugin_id,
                card_id,
                text,
            } => {
                if let Some(sid) = env.session_id
                    && !text.trim().is_empty()
                {
                    let key = self.find_or_default_key(&sid);
                    let tr = self.transcripts.entry(key).or_default();
                    let stable_id = format!("plugin-card-{plugin_id}-{card_id}");
                    if !tr.messages.iter().any(|m| m.id == stable_id) {
                        let title = if plugin_id.trim().is_empty() {
                            "Plugin".to_string()
                        } else {
                            format!("Plugin · {plugin_id}")
                        };
                        let mut msg = ChatMessage::notice(title, text);
                        msg.id = stable_id;
                        msg.notice_expanded = true;
                        tr.messages.push(msg);
                    }
                }
            }
            GatewayEvent::MessageReaction {
                row_id,
                reactions,
                role,
            } => {
                if let Some(sid) = env.session_id {
                    let key = self.find_or_default_key(&sid);
                    if let Some(tr) = self.transcripts.get_mut(&key) {
                        if let Some(msg) = tr.messages.iter_mut().find(|m| m.row_id == Some(row_id))
                        {
                            msg.reactions = reactions;
                        } else {
                            let target_role = match role.as_deref() {
                                Some("assistant") => Some(MessageRole::Assistant),
                                Some("user") => Some(MessageRole::User),
                                _ => None,
                            };
                            if let Some(tr_role) = target_role
                                && let Some(msg) = tr
                                    .messages
                                    .iter_mut()
                                    .rev()
                                    .find(|m| m.role == tr_role && m.row_id.is_none())
                            {
                                msg.row_id = Some(row_id);
                                msg.reactions = reactions;
                            }
                        }
                    }
                }
            }
            GatewayEvent::SessionUpdated { raw } => {
                let op = raw.get("operation").and_then(Value::as_str).unwrap_or("");
                let status = raw.get("status").and_then(Value::as_str).unwrap_or("");
                if let Some(sid) = env
                    .session_id
                    .as_deref()
                    .or_else(|| raw.get("session_id").and_then(Value::as_str))
                {
                    let key = self.find_or_default_key(sid);
                    let is_active = self.active_key() == Some(&key);
                    let tr = self.transcripts.entry(key).or_default();
                    if let Some(rev) = raw.get("revision").and_then(Value::as_u64) {
                        tr.revision = tr.revision.max(rev);
                    }
                    if op == "model" {
                        if status == "refused" {
                            let reason = raw
                                .get("detail")
                                .or_else(|| raw.get("reason"))
                                .and_then(Value::as_str)
                                .unwrap_or("Model switch refused.");
                            if let Some(m) = raw
                                .get("model")
                                .and_then(Value::as_str)
                                .filter(|s| !s.is_empty())
                            {
                                tr.model = Some(m.to_string());
                                if is_active {
                                    self.active_model = m.to_string();
                                }
                            }
                            self.upsert_agent_notice(AgentNotice {
                                key: "session.model_refused".to_string(),
                                text: format!("Model switch refused: {reason}"),
                                detail: None,
                                level: "warn".to_string(),
                                action_url: None,
                                action_label: None,
                            });
                        } else if status != "confirmation_required" {
                            if let Some(m) = raw
                                .get("model")
                                .and_then(Value::as_str)
                                .filter(|s| !s.is_empty())
                            {
                                tr.model = Some(m.to_string());
                                if is_active {
                                    self.active_model = m.to_string();
                                }
                            }
                            if let Some(p) = raw
                                .get("provider")
                                .and_then(Value::as_str)
                                .filter(|s| !s.is_empty())
                            {
                                tr.provider = Some(p.to_string());
                                if is_active {
                                    self.active_provider = p.to_string();
                                }
                            }
                            if let Some(eff) = raw.get("effort").and_then(Value::as_str) {
                                tr.reasoning_effort = Some(eff.to_string());
                            }
                        }
                    } else if op == "reasoning" {
                        if status == "refused" {
                            let reason = raw
                                .get("detail")
                                .or_else(|| raw.get("reason"))
                                .and_then(Value::as_str)
                                .unwrap_or("Reasoning change refused.");
                            self.upsert_agent_notice(AgentNotice {
                                key: "session.reasoning_refused".to_string(),
                                text: format!("Reasoning update refused: {reason}"),
                                detail: None,
                                level: "warn".to_string(),
                                action_url: None,
                                action_label: None,
                            });
                        } else if let Some(eff) = raw.get("effort").and_then(Value::as_str) {
                            tr.reasoning_effort = Some(eff.to_string());
                        }
                    }
                }
            }
            GatewayEvent::SessionReclaimed { session_id, .. } => {
                self.clear_remote_status_for_session(&session_id);
                let key = self.find_or_default_key(&session_id);
                if let Some(tr) = self.transcripts.get_mut(&key) {
                    tr.running = false;
                    tr.status_text = None;
                    disarm_pending_requests(&mut tr.pending_requests, false);
                }
            }
            GatewayEvent::BrowserProgress { message, .. } => {
                if let Some(sid) = env.session_id
                    && !message.trim().is_empty()
                {
                    let key = self.find_or_default_key(&sid);
                    if let Some(tr) = self.transcripts.get_mut(&key) {
                        tr.status_text = Some(message);
                    }
                }
            }
            GatewayEvent::AgentTerminalOutput { process_id, chunk } => {
                if !process_id.trim().is_empty() && !chunk.is_empty() {
                    const CAP: usize = 64 * 1024;
                    let entry = if let Some(buf) = self
                        .agent_terminals
                        .iter_mut()
                        .find(|b| b.process_id == process_id)
                    {
                        buf
                    } else {
                        self.agent_terminals.push(AgentTerminalBuffer {
                            process_id: process_id.clone(),
                            text: String::new(),
                        });
                        self.agent_terminals.last_mut().unwrap()
                    };
                    entry.text.push_str(&chunk);
                    if entry.text.len() > CAP {
                        let mut cut = entry.text.len() - CAP;
                        while cut < entry.text.len() && !entry.text.is_char_boundary(cut) {
                            cut += 1;
                        }
                        entry.text.drain(0..cut);
                    }
                }
            }
            GatewayEvent::TerminalClose { process_id } => {
                self.agent_terminals.retain(|b| b.process_id != process_id);
                if self.selected_terminal_tab.as_deref() == Some(process_id.as_str()) {
                    self.selected_terminal_tab = None;
                }
            }
            GatewayEvent::SkinChanged { skin } => {
                let skin_profile = skin.get("profile").and_then(Value::as_str);
                let matches_profile = skin_profile
                    .is_none_or(|p| p.trim().is_empty() || p == self.active_profile);
                if matches_profile
                    && skin.as_object().is_some_and(|o| !o.is_empty())
                {
                    self.skin_override = Some(skin);
                    self.refresh_palette();
                }
            }
            GatewayEvent::DisplayInstallLog { profile_key, line } => {
                let key = if profile_key.trim().is_empty() {
                    self.active_profile.clone()
                } else {
                    profile_key
                };
                let logs = self.display_install_logs.entry(key).or_default();
                logs.push(line);
                if logs.len() > 200 {
                    let excess = logs.len() - 200;
                    logs.drain(0..excess);
                }
            }
            GatewayEvent::DisplayInstallDone {
                profile_key,
                code,
                status,
            } => {
                let key = if profile_key.trim().is_empty() {
                    self.active_profile.clone()
                } else {
                    profile_key
                };
                if status.is_object() {
                    self.screen_status_by_profile.insert(key.clone(), status);
                }
                let (level, text) = if code == 0 {
                    ("info", format!("Bot Screen dependencies installed ({key})."))
                } else {
                    (
                        "warn",
                        format!("Bot Screen install finished with exit code {code} ({key})."),
                    )
                };
                self.upsert_agent_notice(AgentNotice {
                    key: format!("display.install:{key}"),
                    text,
                    detail: None,
                    level: level.to_string(),
                    action_url: None,
                    action_label: None,
                });
            }
            GatewayEvent::PreviewRestartProgress { text, .. } => {
                if let Some(sid) = env.session_id
                    && !text.trim().is_empty()
                {
                    let key = self.find_or_default_key(&sid);
                    if let Some(tr) = self.transcripts.get_mut(&key) {
                        tr.status_text = Some(text);
                    }
                }
            }
            GatewayEvent::PreviewRestartComplete { text, .. } => {
                if let Some(sid) = env.session_id {
                    let key = self.find_or_default_key(&sid);
                    if let Some(tr) = self.transcripts.get_mut(&key) {
                        tr.status_text = None;
                        if !text.trim().is_empty() {
                            tr.messages.push(ChatMessage::system_note(text));
                        }
                    }
                }
            }
            GatewayEvent::OnboardingEnded {
                stored_session_id, ..
            } => {
                for (key, tr) in &mut self.transcripts {
                    if !stored_session_id.is_empty()
                        && key.session_id != stored_session_id
                        && env.session_id.as_deref() != Some(key.session_id.as_str())
                    {
                        continue;
                    }
                    tr.pending_requests.retain(|r| {
                        let drop = matches!(r.kind, ServerRequestKind::SetupBeat(_));
                        if drop && let Some(h) = &r.handle {
                            h.disarm();
                        }
                        !drop
                    });
                }
            }
            GatewayEvent::SetupReady { error, .. } => {
                if !error.trim().is_empty() {
                    self.upsert_agent_notice(AgentNotice {
                        key: "setup.ready".to_string(),
                        text: format!("Setup warning: {error}"),
                        detail: None,
                        level: "warn".to_string(),
                        action_url: None,
                        action_label: None,
                    });
                }
            }
            GatewayEvent::FreeTierChallenge { url, .. } => {
                if let Some(u) = url.filter(|s| !s.trim().is_empty()) {
                    self.upsert_agent_notice(AgentNotice {
                        key: "free_tier.challenge".to_string(),
                        text: "Browser verification required to finish free-tier setup.".to_string(),
                        detail: None,
                        level: "warn".to_string(),
                        action_url: Some(u),
                        action_label: Some("Open verification".to_string()),
                    });
                }
            }
            GatewayEvent::TipShow {
                selector,
                text,
                title,
                ..
            } => {
                if !text.trim().is_empty() {
                    let msg = match title.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                        Some(t) => format!("{t}: {text}"),
                        None => text,
                    };
                    self.upsert_agent_notice(AgentNotice {
                        key: format!("tip:{selector}"),
                        text: msg,
                        detail: None,
                        level: "info".to_string(),
                        action_url: None,
                        action_label: None,
                    });
                }
            }
            GatewayEvent::Reaction { .. } => {
                let is_active = env.session_id.is_none()
                    || env.session_id.as_deref() == self.active_session_id();
                if is_active {
                    self.vibe_hearts_until = Some(
                        std::time::Instant::now() + std::time::Duration::from_millis(2600),
                    );
                }
            }
            GatewayEvent::Subagent { kind, raw } => {
                if let Some(sid) = env.session_id {
                    let key = self.find_or_default_key(&sid);
                    let tr = self.transcripts.entry(key).or_default();
                    let sub_id = raw
                        .get("subagent_id")
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                        .map(ToString::to_string)
                        .unwrap_or_else(|| {
                            format!("task-{}", raw.get("task_index").and_then(Value::as_u64).unwrap_or(0))
                        });
                    let pos = tr.subagents.iter().position(|s| s.id == sub_id);
                    let item = if let Some(idx) = pos {
                        &mut tr.subagents[idx]
                    } else {
                        tr.subagents.push(SubagentItem {
                            id: sub_id,
                            goal: String::new(),
                            status: "queued".to_string(),
                            model: None,
                            child_session_id: None,
                            current_tool: None,
                            tool_count: 0,
                            duration_s: None,
                            summary: None,
                            recent_activity: Vec::new(),
                            expanded: false,
                        });
                        tr.subagents.last_mut().unwrap()
                    };

                    if let Some(goal) = raw.get("goal").and_then(Value::as_str)
                        && !goal.trim().is_empty()
                    {
                        item.goal = goal.to_string();
                    }
                    if let Some(model) = raw.get("model").and_then(Value::as_str)
                        && !model.trim().is_empty()
                    {
                        item.model = Some(model.to_string());
                    }
                    if let Some(csid) = raw.get("child_session_id").and_then(Value::as_str)
                        && !csid.trim().is_empty()
                    {
                        item.child_session_id = Some(csid.to_string());
                    }
                    if let Some(tc) = raw.get("tool_count").and_then(Value::as_u64) {
                        item.tool_count = tc;
                    }
                    if let Some(dur) = raw.get("duration_seconds").and_then(Value::as_f64) {
                        item.duration_s = Some(dur);
                    }
                    if let Some(sum) = raw.get("summary").and_then(Value::as_str)
                        && !sum.trim().is_empty()
                    {
                        item.summary = Some(truncate_chars(sum, 400));
                    }

                    match kind.as_str() {
                        "subagent.spawn_requested" => {
                            if !item.is_live()
                                && !matches!(
                                    item.status.as_str(),
                                    "completed" | "failed" | "interrupted"
                                )
                            {
                                item.status = "queued".to_string();
                            }
                        }
                        "subagent.start" => {
                            item.status = "running".to_string();
                        }
                        "subagent.tool" => {
                            item.status = "running".to_string();
                            let tool_name = raw
                                .get("tool_name")
                                .and_then(Value::as_str)
                                .unwrap_or("tool");
                            item.current_tool = Some(tool_name.to_string());
                            if raw.get("tool_count").is_none() {
                                item.tool_count = item.tool_count.saturating_add(1);
                            }
                            let preview = raw
                                .get("tool_preview")
                                .or_else(|| raw.get("text"))
                                .and_then(Value::as_str)
                                .unwrap_or("");
                            let line = if preview.trim().is_empty() {
                                format!("⚙ {tool_name}")
                            } else {
                                format!("⚙ {tool_name}: {}", truncate_chars(preview.trim(), 96))
                            };
                            item.push_activity(line, None);
                        }
                        "subagent.progress" => {
                            item.status = "running".to_string();
                            if let Some(text) = raw.get("text").and_then(Value::as_str) {
                                item.push_activity(truncate_chars(text.trim(), 140), None);
                            }
                        }
                        "subagent.thinking" => {
                            item.status = "running".to_string();
                            if let Some(text) = raw.get("text").and_then(Value::as_str)
                                && !text.trim().is_empty()
                            {
                                item.push_activity(
                                    format!("💭 {}", truncate_chars(text.trim(), 140)),
                                    Some("💭 "),
                                );
                            }
                        }
                        "subagent.text" => {
                            item.status = "running".to_string();
                            if let Some(text) = raw.get("text").and_then(Value::as_str)
                                && !text.trim().is_empty()
                            {
                                item.push_activity(
                                    format!("› {}", truncate_chars(text.trim(), 140)),
                                    Some("› "),
                                );
                            }
                        }
                        "subagent.complete" => {
                            let status = raw
                                .get("status")
                                .and_then(Value::as_str)
                                .unwrap_or("completed");
                            item.status = status.to_string();
                            item.current_tool = None;
                            if let Some(sum) = item.summary.clone() {
                                item.push_activity(format!("✓ {}", truncate_chars(&sum, 160)), None);
                            }
                        }
                        _ => {}
                    }
                }
            }
            GatewayEvent::Unknown { event_type, raw } => {
                if event_type == "display.status"
                    && let Some(prof) = raw.get("profile").and_then(Value::as_str)
                {
                    self.screen_status_by_profile
                        .insert(prof.to_string(), raw);
                } else if event_type == "display.lease"
                    && let Some(lease) = raw.get("lease")
                {
                    let prof = raw
                        .get("profile")
                        .and_then(Value::as_str)
                        .unwrap_or(&self.active_profile);
                    if let Some(entry) = self.screen_status_by_profile.get_mut(prof)
                        && let Some(obj) = entry.as_object_mut()
                    {
                        obj.insert("lease".to_string(), lease.clone());
                    }
                }
            }
            _ => {}
        }
    }

    pub fn apply_subagent_list(
        &mut self,
        profile: &str,
        session_id: &str,
        res: SubagentListResult,
    ) {
        let key = SessionKey::new(self.connection_id.clone(), profile, session_id);
        let tr = self.transcripts.entry(key).or_default();

        for row in res.subagents {
            let Some(id) = row.subagent_id.filter(|s| !s.is_empty()) else {
                continue;
            };
            if let Some(existing) = tr.subagents.iter_mut().find(|s| s.id == id) {
                if let Some(g) = row.goal.filter(|s| !s.trim().is_empty()) {
                    existing.goal = g;
                }
                if let Some(st) = row.status.filter(|s| !s.is_empty()) {
                    existing.status = st;
                }
                if row.model.is_some() {
                    existing.model = row.model;
                }
                if row.child_session_id.is_some() {
                    existing.child_session_id = row.child_session_id;
                }
                if let Some(tc) = row.tool_count {
                    existing.tool_count = existing.tool_count.max(tc);
                }
                if row.duration_seconds.is_some() {
                    existing.duration_s = row.duration_seconds;
                }
                if row.summary.is_some() {
                    existing.summary = row.summary;
                }
                if row.current_tool.is_some() {
                    existing.current_tool = row.current_tool;
                }
            } else {
                tr.subagents.push(SubagentItem {
                    id,
                    goal: row.goal.unwrap_or_default(),
                    status: row.status.unwrap_or_else(|| "running".to_string()),
                    model: row.model,
                    child_session_id: row.child_session_id,
                    current_tool: row.current_tool,
                    tool_count: row.tool_count.unwrap_or(0),
                    duration_s: row.duration_seconds,
                    summary: row.summary,
                    recent_activity: Vec::new(),
                    expanded: false,
                });
            }
        }

        for out in res.outcomes {
            let Some(id) = out.get("subagent_id").and_then(Value::as_str).filter(|s| !s.is_empty()) else {
                continue;
            };
            if tr.subagents.iter().any(|s| s.id == id) {
                continue;
            }
            let status = out
                .get("status")
                .and_then(Value::as_str)
                .unwrap_or("completed")
                .to_string();
            let goal = out
                .get("goal")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            tr.subagents.push(SubagentItem {
                id: id.to_string(),
                goal,
                status,
                model: out.get("model").and_then(Value::as_str).map(ToString::to_string),
                child_session_id: out
                    .get("child_session_id")
                    .and_then(Value::as_str)
                    .map(ToString::to_string),
                current_tool: None,
                tool_count: out.get("tool_count").and_then(Value::as_u64).unwrap_or(0),
                duration_s: out.get("duration_seconds").and_then(Value::as_f64),
                summary: out
                    .get("summary")
                    .and_then(Value::as_str)
                    .map(|s| truncate_chars(s, 400)),
                recent_activity: Vec::new(),
                expanded: false,
            });
        }
    }

    pub fn active_subagent_count(&self, profile: &str, session_id: &str) -> usize {
        let key = SessionKey::new(self.connection_id.clone(), profile, session_id);
        self.transcripts
            .get(&key)
            .map(|t| t.subagents.iter().filter(|s| s.is_live()).count())
            .unwrap_or(0)
    }

    pub fn toggle_subagent_expanded(&mut self, subagent_id: &str) {
        if let Some(tr) = self.active_transcript_mut()
            && let Some(item) = tr.subagents.iter_mut().find(|s| s.id == subagent_id)
        {
            item.expanded = !item.expanded;
        }
    }

    pub fn toggle_notice_expanded(&mut self, msg_id: &str) {
        if let Some(tr) = self.active_transcript_mut()
            && let Some(msg) = tr.messages.iter_mut().find(|m| m.id == msg_id)
        {
            msg.notice_expanded = !msg.notice_expanded;
            return;
        }
        if let Some(sk) = self.split_session.clone()
            && let Some(tr) = self.transcripts.get_mut(&sk)
            && let Some(msg) = tr.messages.iter_mut().find(|m| m.id == msg_id)
        {
            msg.notice_expanded = !msg.notice_expanded;
        }
    }

    pub fn toggle_pin_session(&mut self, session_id: &str) {
        if !self.pinned_set.insert(session_id.to_string()) {
            self.pinned_set.remove(session_id);
        }
        self.prefs.pinned_sessions = self.pinned_set.iter().cloned().collect();
        self.prefs.pinned_sessions.sort();
        self.prefs.save();
    }

    pub fn clear_finished_subagents(&mut self) {
        if let Some(tr) = self.active_transcript_mut() {
            tr.subagents.retain(SubagentItem::is_live);
        }
    }

    pub fn dismiss_bg_process(&mut self, key: &SessionKey, process_id: &str) {
        if let Some(tr) = self.transcripts.get_mut(key) {
            tr.dismissed_bg_processes.insert(process_id.to_string());
            tr.bg_processes.retain(|bp| bp.id != process_id);
        }
    }

    pub fn clear_finished_bg_processes(&mut self, key: &SessionKey) {
        if let Some(tr) = self.transcripts.get_mut(key) {
            for bp in &tr.bg_processes {
                if !bp.is_running() {
                    tr.dismissed_bg_processes.insert(bp.id.clone());
                }
            }
            tr.bg_processes.retain(BgProcessItem::is_running);
        }
    }

    pub fn apply_bg_processes(
        &mut self,
        profile: &str,
        session_id: &str,
        procs: Vec<Value>,
    ) -> Vec<BgProcessItem> {
        let key = SessionKey::new(self.connection_id.clone(), profile, session_id);
        let tr = self.transcripts.entry(key).or_default();
        let prev_running: HashSet<String> = tr
            .bg_processes
            .iter()
            .filter(|p| p.is_running())
            .map(|p| p.id.clone())
            .collect();
        let prev_expanded: HashSet<String> = tr
            .bg_processes
            .iter()
            .filter(|p| p.expanded)
            .map(|p| p.id.clone())
            .collect();
        let mut server_ids: HashSet<String> = HashSet::new();
        let mut newly_finished = Vec::new();
        let mut items: Vec<BgProcessItem> = Vec::new();
        for (i, v) in procs.into_iter().enumerate() {
            let id = v
                .get("session_id")
                .or_else(|| v.get("id"))
                .and_then(Value::as_str)
                .map(ToString::to_string)
                .unwrap_or_else(|| format!("proc-{i}"));
            server_ids.insert(id.clone());
            let command = v
                .get("command")
                .or_else(|| v.get("cmd"))
                .and_then(Value::as_str)
                .unwrap_or("process")
                .to_string();
            let status = v
                .get("status")
                .and_then(Value::as_str)
                .unwrap_or("running")
                .to_string();
            let exit_code = v.get("exit_code").and_then(Value::as_i64);
            let output_tail = v
                .get("output_tail")
                .or_else(|| v.get("output_preview"))
                .or_else(|| v.get("output"))
                .and_then(Value::as_str)
                .map(|s| s.trim_end().to_string())
                .filter(|s| !s.is_empty());
            let uptime_seconds = v
                .get("uptime_seconds")
                .or_else(|| v.get("uptime"))
                .and_then(Value::as_u64);
            let item = BgProcessItem {
                expanded: prev_expanded.contains(&id),
                id,
                command,
                status,
                exit_code,
                output_tail,
                uptime_seconds,
            };
            if !item.is_running() && tr.dismissed_bg_processes.contains(&item.id) {
                continue;
            }
            if !item.is_running() && prev_running.contains(&item.id) {
                newly_finished.push(item.clone());
            }
            items.push(item);
        }
        tr.dismissed_bg_processes
            .retain(|id| server_ids.contains(id));
        tr.bg_processes = items;
        newly_finished
    }

    pub fn upsert_agent_notice(&mut self, notice: AgentNotice) {
        if let Some(existing) = self.agent_notices.iter_mut().find(|n| n.key == notice.key) {
            *existing = notice;
        } else {
            self.agent_notices.push(notice);
            if self.agent_notices.len() > 5 {
                let excess = self.agent_notices.len() - 5;
                self.agent_notices.drain(0..excess);
            }
        }
    }

    pub fn upsert_canonical_prompt(
        &mut self,
        profile: &str,
        session_id: &str,
        prompt: PendingRequest,
    ) {
        let key = SessionKey::new(self.connection_id.clone(), profile, session_id);
        let tr = self.transcripts.entry(key).or_default();
        if let Some(existing) = tr.pending_requests.iter_mut().find(|r| r.id == prompt.id) {
            if let Some(h) = &existing.handle {
                h.disarm();
            }
            *existing = prompt;
        } else {
            tr.pending_requests.push(prompt);
        }
        self.remote_session_status
            .insert(session_id.to_string(), "waiting".to_string());
    }

    pub fn settle_canonical_prompt(&mut self, session_id: Option<&str>, prompt_id: &str) {
        let mut cleared_sids = Vec::new();
        for (key, tr) in &mut self.transcripts {
            if session_id.is_some_and(|s| key.session_id != s) {
                continue;
            }
            let before = tr.pending_requests.len();
            tr.pending_requests.retain(|r| {
                let drop = r.id == prompt_id;
                if drop && let Some(h) = &r.handle {
                    h.disarm();
                }
                !drop
            });
            if tr.pending_requests.len() < before && tr.pending_requests.is_empty() {
                cleared_sids.push(key.session_id.clone());
            }
        }
        for sid in cleared_sids {
            if self
                .remote_session_status
                .get(&sid)
                .is_some_and(|s| s == "waiting")
            {
                self.clear_remote_status_for_session(&sid);
            }
        }
    }

    pub fn settle_connection_op(&mut self, profile: &str, session_id: &str, op_id: &str) {
        let key = SessionKey::new(self.connection_id.clone(), profile, session_id);
        let mut clear_waiting = false;
        if let Some(tr) = self.transcripts.get_mut(&key)
            && tr
                .pending_connection
                .as_ref()
                .is_some_and(|c| c.op_id == op_id)
        {
            tr.pending_connection = None;
            clear_waiting = tr.pending_requests.is_empty();
        }
        if clear_waiting
            && self
                .remote_session_status
                .get(session_id)
                .is_some_and(|s| s == "waiting")
        {
            self.clear_remote_status_for_session(session_id);
        }
    }

    pub fn push_server_request(&mut self, req: hermes_gateway::InboundServerRequest) {
        let sid = req.kind.session_id().map(ToString::to_string);
        let key = match sid.as_deref() {
            Some(s) => self.find_or_default_key(s),
            None => match self.active_key() {
                Some(k) => k.clone(),
                None => SessionKey::new(
                    self.connection_id.clone(),
                    self.active_profile.clone(),
                    "pending",
                ),
            },
        };
        let tr = self.transcripts.entry(key).or_default();
        if tr.pending_requests.iter().any(|r| r.id == req.id) {
            req.handle.disarm();
            return;
        }
        let (choices, why, job_indices) = match &req.kind {
            ServerRequestKind::Approval(ap) => {
                let choices = ap.choices.clone().unwrap_or_default();
                let why = ap.why.clone();
                let job_indices = ap
                    .jobs
                    .as_ref()
                    .map(|jobs| {
                        jobs.iter()
                            .enumerate()
                            .map(|(i, j)| {
                                j.get("index")
                                    .and_then(Value::as_u64)
                                    .unwrap_or((i + 1) as u64)
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                (choices, why, job_indices)
            }
            _ => (Vec::new(), None, Vec::new()),
        };
        if let Some(ref s) = sid {
            self.remote_session_status
                .insert(s.clone(), "waiting".to_string());
        }
        tr.pending_requests.push(PendingRequest {
            id: req.id,
            method: req.method,
            session_id: sid,
            kind: req.kind,
            handle: Some(req.handle),
            execution_generation: tr.execution_generation,
            choices,
            why,
            job_indices,
            excluded_jobs: Vec::new(),
        });
    }

    pub fn toggle_thinking(&mut self, msg_id: &str) {
        if let Some(tr) = self.active_transcript_mut()
            && let Some(msg) = tr.messages.iter_mut().find(|m| m.id == msg_id)
        {
            msg.thinking_expanded = !msg.thinking_expanded;
            return;
        }
        if let Some(sk) = self.split_session.clone()
            && let Some(tr) = self.transcripts.get_mut(&sk)
            && let Some(msg) = tr.messages.iter_mut().find(|m| m.id == msg_id)
        {
            msg.thinking_expanded = !msg.thinking_expanded;
        }
    }

    pub fn toggle_image_collapsed(&mut self, key: &str) {
        if !self.collapsed_images.remove(key) {
            self.collapsed_images.insert(key.to_string());
        }
    }

    pub fn resolve_session_ref(
        &self,
        sref: &crate::session_refs::SessionRef,
    ) -> ResolvedSessionRef {
        let matched_profile_and_title = if let Some(prof) = sref.profile.as_deref() {
            let found = self
                .sessions_by_profile
                .get(prof)
                .and_then(|rows| rows.iter().find(|r| r.id == sref.session_id))
                .and_then(|r| {
                    r.title
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(ToString::to_string)
                });
            (prof.to_string(), found)
        } else {
            let mut hit = None;
            for (prof, rows) in &self.sessions_by_profile {
                if let Some(row) = rows.iter().find(|r| r.id == sref.session_id) {
                    let t = row
                        .title
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(ToString::to_string);
                    hit = Some((prof.clone(), t));
                    break;
                }
            }
            hit.unwrap_or_else(|| (self.active_profile.clone(), None))
        };
        let (profile, found_title) = matched_profile_and_title;
        let profile_label = self
            .profiles
            .iter()
            .find(|p| p.name == profile)
            .map(|p| p.display_label())
            .unwrap_or_else(|| {
                if profile.eq_ignore_ascii_case("default") {
                    "Hermes".to_string()
                } else {
                    profile.clone()
                }
            });
        let title = found_title
            .unwrap_or_else(|| crate::session_refs::session_ref_fallback_label(&sref.raw_value));
        ResolvedSessionRef {
            raw_value: sref.raw_value.clone(),
            profile,
            profile_label,
            session_id: sref.session_id.clone(),
            title,
        }
    }

    pub fn toggle_tool(&mut self, msg_id: &str, tool_idx: usize) {
        if let Some(tr) = self.active_transcript_mut()
            && let Some(msg) = tr.messages.iter_mut().find(|m| m.id == msg_id)
            && let Some(t) = msg.tools.get_mut(tool_idx)
        {
            t.expanded = !t.expanded;
            return;
        }
        if let Some(sk) = self.split_session.clone()
            && let Some(tr) = self.transcripts.get_mut(&sk)
            && let Some(msg) = tr.messages.iter_mut().find(|m| m.id == msg_id)
            && let Some(t) = msg.tools.get_mut(tool_idx)
        {
            t.expanded = !t.expanded;
        }
    }

    pub fn toggle_tools_group(&mut self, msg_id: &str) {
        if let Some(tr) = self.active_transcript_mut()
            && let Some(msg) = tr.messages.iter_mut().find(|m| m.id == msg_id)
        {
            msg.tools_group_expanded = !msg.tools_group_expanded;
            return;
        }
        if let Some(sk) = self.split_session.clone()
            && let Some(tr) = self.transcripts.get_mut(&sk)
            && let Some(msg) = tr.messages.iter_mut().find(|m| m.id == msg_id)
        {
            msg.tools_group_expanded = !msg.tools_group_expanded;
        }
    }

    pub fn touch_session_activity(&mut self, profile: &str, session_id: &str) {
        let now_secs = chrono::Utc::now().timestamp_millis() as f64 / 1000.0;
        let fallback_title = self
            .tabs
            .iter()
            .find(|t| t.key.session_id == session_id)
            .map(|t| t.title.clone());
        let rows = self
            .sessions_by_profile
            .entry(profile.to_string())
            .or_default();
        if let Some(row) = rows
            .iter_mut()
            .find(|r| r.id == session_id || r.effective_id() == session_id)
        {
            row.last_active_at = Some(serde_json::json!(now_secs));
        } else {
            rows.push(SessionListRow {
                id: session_id.to_string(),
                title: fallback_title,
                started_at: Some(serde_json::json!(now_secs)),
                last_active_at: Some(serde_json::json!(now_secs)),
                ..Default::default()
            });
        }
        hermes_protocol::sort_session_rows(rows);
    }

    pub fn apply_session_title(&mut self, session_id: &str, title: &str) {
        let trimmed = title.trim();
        if trimmed.is_empty() {
            return;
        }
        let key = self.find_or_default_key(session_id);
        if let Some(tr) = self.transcripts.get_mut(&key) {
            tr.title = Some(trimmed.to_string());
        }
        for tab in &mut self.tabs {
            if tab.key.session_id == session_id {
                tab.title = trimmed.to_string();
            }
        }
        for rows in self.sessions_by_profile.values_mut() {
            if let Some(row) = rows
                .iter_mut()
                .find(|r| r.id == session_id || r.effective_id() == session_id)
            {
                row.title = Some(trimmed.to_string());
            }
        }
    }

    pub fn session_attention(&self, profile: &str, session_id: &str) -> AttentionLevel {
        let key = SessionKey::new(self.connection_id.clone(), profile, session_id);
        let local = self
            .transcripts
            .get(&key)
            .map(TranscriptState::attention)
            .unwrap_or(AttentionLevel::None);
        let remote = match self.remote_session_status.get(session_id).map(String::as_str) {
            Some("waiting") => AttentionLevel::Input,
            Some("working" | "starting") => AttentionLevel::Running,
            _ => AttentionLevel::None,
        };
        local.max(remote)
    }

    pub fn session_row_attention(&self, profile: &str, row: &SessionListRow) -> AttentionLevel {
        let mut level = self.session_attention(profile, &row.id);
        if let Some(rid) = row.resolved_id.as_deref()
            && rid != row.id
        {
            level = level.max(self.session_attention(profile, rid));
        }
        if row.unread == Some(true) {
            level = level.max(AttentionLevel::Unread);
        }
        level
    }

    pub fn agent_attention(&self, profile: &str) -> AttentionLevel {
        let mut max_level = AttentionLevel::None;
        if let Some(rows) = self.sessions_by_profile.get(profile) {
            for r in rows {
                let lvl = self.session_row_attention(profile, r);
                if lvl > max_level {
                    max_level = lvl;
                }
            }
        }
        max_level
    }

    pub fn clear_remote_status_for_session(&mut self, session_id: &str) {
        self.remote_session_status.remove(session_id);
        let aliases: Vec<String> = self
            .sessions_by_profile
            .values()
            .flatten()
            .filter(|r| r.id == session_id || r.resolved_id.as_deref() == Some(session_id))
            .flat_map(|r| {
                std::iter::once(r.id.clone()).chain(r.resolved_id.clone())
            })
            .collect();
        for alias in aliases {
            self.remote_session_status.remove(&alias);
        }
    }

    pub fn is_session_compacting(&self, profile: &str, session_id: &str) -> bool {
        let key = SessionKey::new(self.connection_id.clone(), profile, session_id);
        self.transcripts
            .get(&key)
            .is_some_and(|t| t.compressing.is_some())
    }

    pub fn has_any_compacting_session(&self) -> bool {
        self.transcripts.values().any(|t| t.compressing.is_some())
    }

    pub fn has_any_running_session(&self) -> bool {
        self.transcripts
            .values()
            .any(|tr| tr.running || tr.compressing.is_some() || tr.subagents.iter().any(SubagentItem::is_live))
            || self
                .remote_session_status
                .values()
                .any(|s| matches!(s.as_str(), "working" | "starting"))
    }

    pub fn recompute_find_matches(&mut self) {
        self.find_cursor = 0;
        let q = self.find_query.trim().to_ascii_lowercase();
        if q.is_empty() {
            self.find_matches.clear();
            return;
        }
        let matches = self
            .active_transcript()
            .map(|tr| {
                tr.messages
                    .iter()
                    .enumerate()
                    .filter(|(_, msg)| {
                        msg.text.to_ascii_lowercase().contains(&q)
                            || msg.thinking.to_ascii_lowercase().contains(&q)
                    })
                    .map(|(idx, _)| idx)
                    .collect()
            })
            .unwrap_or_default();
        self.find_matches = matches;
    }

    pub(crate) fn find_or_default_key(&self, session_id: &str) -> SessionKey {
        if let Some(tab) = self.tabs.iter().find(|t| t.key.session_id == session_id) {
            return tab.key.clone();
        }
        for (profile, rows) in &self.sessions_by_profile {
            if rows.iter().any(|r| r.id == session_id) {
                return SessionKey::new(self.connection_id.clone(), profile.clone(), session_id);
            }
        }
        SessionKey::new(self.connection_id.clone(), self.active_profile.clone(), session_id)
    }
}

/// Extract the first fenced ```html artifact block from assistant markdown, if any.
pub fn extract_html_code_block(markdown: &str) -> Option<String> {
    let mut in_html = false;
    let mut buf = String::new();
    for line in markdown.lines() {
        let trimmed = line.trim();
        if !in_html {
            if let Some(rest) = trimmed.strip_prefix("```") {
                let lang = rest.trim().to_ascii_lowercase();
                if lang == "html" || lang == "htm" {
                    in_html = true;
                }
            }
        } else if trimmed.starts_with("```") {
            return (!buf.trim().is_empty()).then_some(buf);
        } else {
            buf.push_str(line);
            buf.push('\n');
        }
    }
    None
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        return s.to_string();
    }
    let mut out: String = s.chars().take(max_chars).collect();
    out.push('…');
    out
}

fn now_hm() -> String {
    chrono::Local::now().format("%H:%M").to_string()
}

/// Reasoning capabilities resolved from the gateway's `model.options` catalog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelReasoningCaps {
    pub supports_reasoning: bool,
    pub can_disable: bool,
    pub levels: Vec<String>,
}

const DEFAULT_REASONING_LEVELS: &[&str] = &[
    "minimal", "low", "medium", "high", "xhigh", "max", "ultra",
];

pub fn model_reasoning_caps(
    providers: &[ModelOptionProvider],
    provider: &str,
    model: &str,
) -> ModelReasoningCaps {
    let prov_norm = provider
        .trim()
        .strip_prefix("custom:")
        .unwrap_or(provider.trim())
        .to_ascii_lowercase();
    let cap = providers
        .iter()
        .find(|p| {
            let slug = p
                .slug
                .trim()
                .strip_prefix("custom:")
                .unwrap_or(p.slug.trim())
                .to_ascii_lowercase();
            slug == prov_norm || (!prov_norm.is_empty() && p.name.eq_ignore_ascii_case(&prov_norm))
        })
        .and_then(|p| p.capabilities.get(model));

    let Some(val) = cap else {
        return ModelReasoningCaps {
            supports_reasoning: true,
            can_disable: true,
            levels: DEFAULT_REASONING_LEVELS.iter().map(|s| (*s).to_string()).collect(),
        };
    };

    let supports_reasoning = val
        .get("supports_reasoning")
        .or_else(|| val.get("reasoning"))
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let can_disable = val
        .get("can_disable_reasoning")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let declared: Vec<String> = val
        .get("reasoning_efforts")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(|s| s.trim().to_ascii_lowercase())
                .filter(|s| !s.is_empty() && s != "none")
                .collect()
        })
        .unwrap_or_default();
    let levels = if declared.is_empty() {
        DEFAULT_REASONING_LEVELS.iter().map(|s| (*s).to_string()).collect()
    } else {
        declared
    };
    ModelReasoningCaps {
        supports_reasoning,
        can_disable,
        levels,
    }
}

pub fn is_thinking_enabled(effort: Option<&str>) -> bool {
    !matches!(
        effort.map(str::trim),
        Some(e)
            if e.eq_ignore_ascii_case("none")
                || e.eq_ignore_ascii_case("off")
                || e.eq_ignore_ascii_case("false")
    )
}

pub fn reasoning_short_label(level: &str) -> &str {
    match level.trim().to_ascii_lowercase().as_str() {
        "none" | "off" | "false" => "Off",
        "minimal" => "Min",
        "low" => "Low",
        "medium" => "Med",
        "high" => "High",
        "xhigh" => "XHigh",
        "max" => "Max",
        "ultra" => "Ultra",
        "persistent" => "Persistent",
        _ => level,
    }
}

pub fn reasoning_long_label(level: &str) -> &str {
    match level.trim().to_ascii_lowercase().as_str() {
        "none" | "off" | "false" => "Off",
        "minimal" => "Minimal",
        "low" => "Low",
        "medium" => "Medium",
        "high" => "High",
        "xhigh" => "XHigh",
        "max" => "Max",
        "ultra" => "Ultra",
        "persistent" => "Persistent",
        _ => level,
    }
}

pub fn reasoning_pill_label(effort: Option<&str>, wire: Option<&str>) -> String {
    if !is_thinking_enabled(effort) {
        return "Thinking: Off".to_string();
    }
    let Some(eff) = effort.map(str::trim).filter(|s| !s.is_empty()) else {
        return "Auto".to_string();
    };
    if let Some(w) = wire.map(str::trim).filter(|s| !s.is_empty())
        && !w.eq_ignore_ascii_case(eff)
    {
        return format!("{}→{}", reasoning_short_label(eff), reasoning_short_label(w));
    }
    reasoning_short_label(eff).to_string()
}

pub fn parse_review_summary_text(raw: &str) -> (String, String) {
    let mut s = raw.trim();
    if let Some(rest) = s
        .strip_prefix("review:")
        .or_else(|| s.strip_prefix("REVIEW:"))
        .or_else(|| s.strip_prefix("Review:"))
    {
        s = rest.trim();
    }
    let cleaned = s
        .trim_start_matches(|c: char| !c.is_alphanumeric() && c != '/')
        .trim();
    if let Some((lbl, rest)) = cleaned.split_once(':') {
        let label = lbl.trim();
        let detail = rest.trim();
        if !label.is_empty() && !detail.is_empty() {
            return (label.to_string(), detail.to_string());
        }
    }
    ("Self-improvement review".to_string(), cleaned.to_string())
}

const MAX_PERSISTED_DRAFTS: usize = 100;
const MAX_DRAFT_BYTES: usize = 64 * 1024;

pub fn load_drafts_from_path(path: &std::path::Path) -> HashMap<String, String> {
    let Ok(raw) = fs::read_to_string(path) else {
        return HashMap::new();
    };
    let Ok(map) = serde_json::from_str::<HashMap<String, String>>(&raw) else {
        return HashMap::new();
    };
    map.into_iter()
        .filter(|(k, v)| !k.trim().is_empty() && !v.trim().is_empty() && v.len() <= MAX_DRAFT_BYTES)
        .take(MAX_PERSISTED_DRAFTS)
        .collect()
}

pub fn save_drafts_to_path(path: &std::path::Path, drafts: &HashMap<String, String>) {
    let mut entries: Vec<(&String, &String)> = drafts
        .iter()
        .filter(|(k, v)| !k.trim().is_empty() && !v.trim().is_empty() && v.len() <= MAX_DRAFT_BYTES)
        .collect();
    entries.sort_by(|a, b| a.0.cmp(b.0));
    entries.truncate(MAX_PERSISTED_DRAFTS);
    let filtered: HashMap<&str, &str> = entries
        .into_iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    let Ok(json) = serde_json::to_string(&filtered) else {
        return;
    };
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let tmp = path.with_extension("json.tmp");
    if fs::write(&tmp, json.as_bytes()).is_ok() {
        let _ = fs::rename(&tmp, path);
    } else {
        let _ = fs::remove_file(&tmp);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gone_session_adopts_unsent_draft_once() {
        let mut st = AppState::default();
        let key = SessionKey::new("local", "default", "s-dead");
        st.open_or_focus_tab(key, "Old".into());
        st.drafts.insert("s-dead".into(), "unsent prompt".into());

        let restored = st.handle_gone_session("s-dead");
        assert_eq!(restored.as_deref(), Some("unsent prompt"));
        assert!(st.tabs.is_empty());
        assert!(st.gone_draft_notice.is_some());
        assert!(st.handle_gone_session("s-dead").is_none());
    }

    #[test]
    fn background_events_never_steal_active_tab() {
        let mut st = AppState::default();
        st.open_or_focus_tab(SessionKey::new("local", "default", "s-fg"), "FG".into());
        st.open_or_focus_tab(SessionKey::new("local", "default", "s-bg"), "BG".into());
        st.active_tab = Some(0);

        st.apply_gateway_event(GatewayEventEnvelope {
            event_type: "message.complete".into(),
            session_id: Some("s-bg".into()),
            seq: Some(7),
            execution_generation: None,
            timestamp: None,
            event: GatewayEvent::MessageComplete {
                text: Some("done".into()),
                reasoning: None,
                status: None,
                error: None,
                usage: None,
                raw: Value::Null,
            },
        });
        assert_eq!(st.active_session_id(), Some("s-fg"));
        assert_eq!(
            st.session_attention("default", "s-bg"),
            AttentionLevel::Unread
        );
    }

    #[test]
    fn attention_priority_orders_approval_highest() {
        assert_eq!(
            compute_attention(true, true, true, true, true),
            AttentionLevel::Approval
        );
        assert_eq!(
            compute_attention(false, true, true, true, true),
            AttentionLevel::Input
        );
        assert_eq!(
            compute_attention(false, false, true, true, true),
            AttentionLevel::Failure
        );
        assert_eq!(
            compute_attention(false, false, false, true, true),
            AttentionLevel::Running
        );
        assert_eq!(
            compute_attention(false, false, false, false, true),
            AttentionLevel::Unread
        );
        assert_eq!(
            compute_attention(false, false, false, false, false),
            AttentionLevel::None
        );
    }

    #[test]
    fn soft_rehome_clears_gateway_state_preserves_prefs() {
        let mut st = AppState::default();
        st.set_accent(PortalAccent::Violet);
        st.open_or_focus_tab(SessionKey::new("local", "default", "s1"), "One".into());
        st.active_model = "gpt-5".into();
        st.cron_data = Some(serde_json::json!({"jobs": []}));

        st.soft_rehome("remote-1".into(), "VPS".into());
        assert_eq!(st.connection_id, "remote-1");
        assert!(st.tabs.is_empty());
        assert!(st.sessions_by_profile.is_empty());
        assert!(st.active_model.is_empty());
        assert!(st.cron_data.is_none());
        // UI preferences survive soft re-home.
        assert_eq!(st.prefs.accent, PortalAccent::Violet);
    }

    #[test]
    fn delegating_subagent_marks_session_running() {
        let mut st = AppState::default();
        let key = SessionKey::new("local", "default", "s-del");
        let tr = st.transcripts.entry(key).or_default();
        tr.running = false;
        tr.subagents.push(SubagentItem {
            id: "sub-1".into(),
            goal: "Inspect repo".into(),
            status: "running".into(),
            model: None,
            child_session_id: None,
            current_tool: None,
            tool_count: 0,
            duration_s: None,
            summary: None,
            recent_activity: Vec::new(),
            expanded: false,
        });
        assert_eq!(
            st.session_attention("default", "s-del"),
            AttentionLevel::Running
        );
        assert!(st.has_any_running_session());
    }

    #[test]
    fn remote_active_status_drives_session_and_agent_attention() {
        let mut st = AppState::default();
        st.sessions_by_profile.insert(
            "default".into(),
            vec![SessionListRow {
                id: "s-ext".into(),
                ..Default::default()
            }],
        );
        st.remote_session_status
            .insert("s-ext".into(), "working".into());
        assert_eq!(
            st.session_attention("default", "s-ext"),
            AttentionLevel::Running
        );
        assert_eq!(st.agent_attention("default"), AttentionLevel::Running);
        assert!(st.has_any_running_session());

        st.remote_session_status
            .insert("s-ext".into(), "waiting".into());
        assert_eq!(
            st.session_attention("default", "s-ext"),
            AttentionLevel::Input
        );

        st.remote_session_status
            .insert("s-ext".into(), "working".into());
        st.apply_gateway_event(GatewayEventEnvelope {
            event_type: "message.complete".into(),
            session_id: Some("s-ext".into()),
            seq: Some(1),
            execution_generation: None,
            timestamp: None,
            event: GatewayEvent::MessageComplete {
                text: Some("done".into()),
                reasoning: None,
                status: None,
                error: None,
                usage: None,
                raw: Value::Null,
            },
        });
        assert!(!st.remote_session_status.contains_key("s-ext"));
        assert!(!st.has_any_running_session());
    }

    #[test]
    fn prune_transcripts_protects_open_split_pane() {
        let mut st = AppState::default();
        let split_key = SessionKey::new("local", "default", "s-split");
        st.transcripts.insert(split_key.clone(), TranscriptState::default());
        st.touch_transcript_lru(&split_key);
        st.open_split_session(split_key.clone());

        for i in 0..(MAX_CACHED_TRANSCRIPTS + 5) {
            let k = SessionKey::new("local", "default", format!("s-{i}"));
            st.transcripts.insert(k.clone(), TranscriptState::default());
            st.touch_transcript_lru(&k);
        }
        st.prune_transcripts();
        assert!(st.transcripts.contains_key(&split_key));
    }

    #[test]
    fn clear_remote_status_clears_resolved_id_aliases_and_background_resume() {
        let mut st = AppState::default();
        st.sessions_by_profile.insert(
            "default".into(),
            vec![SessionListRow {
                id: "old-id".into(),
                resolved_id: Some("tip-id".into()),
                ..Default::default()
            }],
        );
        st.remote_session_status
            .insert("old-id".into(), "working".into());
        st.remote_session_status
            .insert("tip-id".into(), "working".into());

        st.apply_gateway_event(GatewayEventEnvelope {
            event_type: "message.complete".into(),
            session_id: Some("tip-id".into()),
            seq: Some(2),
            execution_generation: None,
            timestamp: None,
            event: GatewayEvent::MessageComplete {
                text: Some("done".into()),
                reasoning: None,
                status: None,
                error: None,
                usage: None,
                raw: Value::Null,
            },
        });
        assert!(!st.remote_session_status.contains_key("old-id"));
        assert!(!st.remote_session_status.contains_key("tip-id"));

        st.remote_session_status
            .insert("old-id".into(), "working".into());
        st.apply_session_resumed_background(
            "default",
            SessionResumeResult {
                session_id: "tip-id".into(),
                running: false,
                ..Default::default()
            },
        );
        assert!(!st.remote_session_status.contains_key("old-id"));
        assert!(!st.remote_session_status.contains_key("tip-id"));
    }

    #[test]
    fn canonical_approval_and_clarify_events_populate_and_settle_pending_requests() {
        let mut st = AppState::default();
        st.apply_gateway_event(GatewayEventEnvelope {
            event_type: "approval.request".into(),
            session_id: Some("s-ap".into()),
            seq: Some(1),
            execution_generation: Some(4),
            timestamp: None,
            event: GatewayEvent::ApprovalRequest {
                raw: serde_json::json!({
                    "kind": "approval",
                    "prompt_id": "ap-1",
                    "execution_generation": 4,
                    "command": "rm -rf /tmp/test",
                    "description": "Dangerous command",
                    "choices": ["once", "session", "deny"]
                }),
            },
        });
        assert_eq!(
            st.session_attention("default", "s-ap"),
            AttentionLevel::Approval
        );
        let key = SessionKey::new("local", "default", "s-ap");
        assert_eq!(st.transcripts[&key].pending_requests.len(), 1);
        assert_eq!(st.transcripts[&key].pending_requests[0].execution_generation, 4);

        st.apply_gateway_event(GatewayEventEnvelope {
            event_type: "approval.settled".into(),
            session_id: Some("s-ap".into()),
            seq: Some(2),
            execution_generation: Some(4),
            timestamp: None,
            event: GatewayEvent::ApprovalSettled {
                prompt_id: "ap-1".into(),
            },
        });
        assert!(st.transcripts[&key].pending_requests.is_empty());
        assert_eq!(st.session_attention("default", "s-ap"), AttentionLevel::None);
    }

    #[test]
    fn session_resume_hydrates_parked_prompts() {
        let mut st = AppState::default();
        st.apply_session_resumed(
            "default",
            SessionResumeResult {
                session_id: "s-park".into(),
                execution_generation: 9,
                prompts: vec![serde_json::json!({
                    "kind": "clarify",
                    "prompt_id": "cl-9",
                    "question": "Which branch?",
                    "choices": ["main", "dev"]
                })],
                ..Default::default()
            },
        );
        let key = SessionKey::new("local", "default", "s-park");
        assert_eq!(st.transcripts[&key].pending_requests.len(), 1);
        assert_eq!(st.session_attention("default", "s-park"), AttentionLevel::Input);
    }

    #[test]
    fn extract_html_code_block_finds_first_fenced_html() {
        let md = "Intro\n```rust\nfn main() {}\n```\n```html\n<h1>Hello</h1>\n```\nDone";
        assert_eq!(
            extract_html_code_block(md).as_deref(),
            Some("<h1>Hello</h1>\n")
        );
        assert!(extract_html_code_block("no html here").is_none());
    }

    #[test]
    fn subagent_lifecycle_tracks_spawn_tool_and_completion() {
        let mut st = AppState::default();
        let key = SessionKey::new("local", "default", "s1");
        st.open_or_focus_tab(key, "Main".into());

        st.apply_gateway_event(GatewayEventEnvelope {
            event_type: "subagent.start".into(),
            session_id: Some("s1".into()),
            seq: Some(1),
            execution_generation: None,
            timestamp: None,
            event: GatewayEvent::Subagent {
                kind: "subagent.start".into(),
                raw: serde_json::json!({
                    "subagent_id": "sub-1",
                    "goal": "Run tests",
                    "model": "claude-sonnet",
                    "child_session_id": "child-1"
                }),
            },
        });
        assert_eq!(st.active_subagent_count("default", "s1"), 1);

        st.apply_gateway_event(GatewayEventEnvelope {
            event_type: "subagent.tool".into(),
            session_id: Some("s1".into()),
            seq: Some(2),
            execution_generation: None,
            timestamp: None,
            event: GatewayEvent::Subagent {
                kind: "subagent.tool".into(),
                raw: serde_json::json!({
                    "subagent_id": "sub-1",
                    "tool_name": "terminal",
                    "tool_preview": "cargo test"
                }),
            },
        });
        {
            let sub = &st.active_transcript().unwrap().subagents[0];
            assert_eq!(sub.tool_count, 1);
            assert_eq!(sub.current_tool.as_deref(), Some("terminal"));
            assert_eq!(sub.child_session_id.as_deref(), Some("child-1"));
        }

        st.apply_gateway_event(GatewayEventEnvelope {
            event_type: "subagent.complete".into(),
            session_id: Some("s1".into()),
            seq: Some(3),
            execution_generation: None,
            timestamp: None,
            event: GatewayEvent::Subagent {
                kind: "subagent.complete".into(),
                raw: serde_json::json!({
                    "subagent_id": "sub-1",
                    "status": "completed",
                    "duration_seconds": 4.2,
                    "summary": "All passed"
                }),
            },
        });
        assert_eq!(st.active_subagent_count("default", "s1"), 0);
        let sub = &st.active_transcript().unwrap().subagents[0];
        assert_eq!(sub.status, "completed");
        assert!(sub.current_tool.is_none());
        assert_eq!(sub.duration_s, Some(4.2));
        assert_eq!(sub.summary.as_deref(), Some("All passed"));
    }

    #[test]
    fn from_transcript_classifies_async_delegation_and_internal_notices() {
        let deleg = TranscriptMessage {
            role: "user".into(),
            content: Some(serde_json::json!(format!(
                "[ASYNC DELEGATION COMPLETE — task sub-9]\nGoal: map repo\n--- RESULT ---\nAll clear.\n\n{INTERNAL_NOTIFICATION_FOOTER}"
            ))),
            ..Default::default()
        };
        let msg = ChatMessage::from_transcript(&deleg).expect("notice kept");
        assert_eq!(msg.role, MessageRole::Notice);
        assert!(!msg.notice_expanded);
        assert!(
            msg.notice_title
                .as_deref()
                .unwrap_or("")
                .starts_with("ASYNC DELEGATION COMPLETE")
        );
        assert_eq!(msg.text, "All clear.");

        let hidden = TranscriptMessage {
            role: "user".into(),
            display_kind: Some("hidden".into()),
            content: Some(serde_json::json!("scaffolding")),
            ..Default::default()
        };
        assert!(ChatMessage::from_transcript(&hidden).is_none());

        let normal_user = TranscriptMessage {
            role: "user".into(),
            content: Some(serde_json::json!("hello hermes")),
            ..Default::default()
        };
        let umsg = ChatMessage::from_transcript(&normal_user).unwrap();
        assert_eq!(umsg.role, MessageRole::User);
        assert!(umsg.notice_title.is_none());
    }

    #[test]
    fn queued_followup_drains_on_message_complete() {
        let mut st = AppState::default();
        let key = SessionKey::new("local", "default", "s1");
        st.open_or_focus_tab(key.clone(), "Main".into());
        {
            let tr = st.transcripts.entry(key.clone()).or_default();
            tr.running = true;
            tr.queued_prompts.push(QueuedPrompt {
                admission_id: "adm-2".into(),
                text: "follow up".into(),
                can_steer: true,
                can_replace: true,
                display_kind: None,
                display_text: None,
            });
        }
        st.apply_gateway_event(GatewayEventEnvelope {
            event_type: "message.complete".into(),
            session_id: Some("s1".into()),
            seq: Some(5),
            execution_generation: None,
            timestamp: None,
            event: GatewayEvent::MessageComplete {
                text: Some("first answer".into()),
                reasoning: None,
                status: None,
                error: None,
                usage: None,
                raw: Value::Null,
            },
        });
        let tr = st.transcripts.get(&key).unwrap();
        assert!(tr.queued_prompts.is_empty());
        assert!(tr.running);
        assert!(
            tr.messages
                .iter()
                .any(|m| m.role == MessageRole::User && m.text == "follow up")
        );
    }

    #[test]
    fn prune_transcripts_caps_inactive_and_keeps_open_tabs() {
        let mut st = AppState::default();
        let tab_key = SessionKey::new("local", "default", "pinned-tab");
        st.open_or_focus_tab(tab_key.clone(), "Tab".into());
        st.transcripts.insert(tab_key.clone(), TranscriptState::default());
        st.touch_transcript_lru(&tab_key);
        for i in 0..(MAX_CACHED_TRANSCRIPTS + 10) {
            let k = SessionKey::new("local", "default", format!("s-{i}"));
            st.transcripts.insert(k.clone(), TranscriptState::default());
            st.touch_transcript_lru(&k);
        }
        st.prune_transcripts();
        assert!(st.transcripts.len() <= MAX_CACHED_TRANSCRIPTS);
        assert!(st.transcripts.contains_key(&tab_key));
        assert!(
            st.transcripts
                .contains_key(&SessionKey::new("local", "default", "s-41"))
        );
        assert!(
            !st.transcripts
                .contains_key(&SessionKey::new("local", "default", "s-0"))
        );
    }

    #[test]
    fn reasoning_caps_and_labels_handle_off_clamped_and_declared_levels() {
        assert!(!is_thinking_enabled(Some("none")));
        assert!(!is_thinking_enabled(Some("off")));
        assert!(!is_thinking_enabled(Some("false")));
        assert!(is_thinking_enabled(Some("high")));
        assert!(is_thinking_enabled(None));

        assert_eq!(reasoning_pill_label(Some("none"), None), "Thinking: Off");
        assert_eq!(reasoning_pill_label(Some("medium"), None), "Med");
        assert_eq!(reasoning_pill_label(Some("ultra"), Some("max")), "Ultra→Max");
        assert_eq!(reasoning_pill_label(Some("high"), Some("high")), "High");
        assert_eq!(reasoning_pill_label(None, None), "Auto");

        let mut caps_map = std::collections::HashMap::new();
        caps_map.insert(
            "custom-reasoner".to_string(),
            serde_json::json!({
                "reasoning": true,
                "can_disable_reasoning": false,
                "reasoning_efforts": ["low", "high", "persistent"]
            }),
        );
        let providers = vec![ModelOptionProvider {
            slug: "openai".to_string(),
            name: "OpenAI".to_string(),
            models: vec![serde_json::json!("custom-reasoner")],
            is_current: true,
            authenticated: Some(true),
            capabilities: caps_map,
        }];
        let caps = model_reasoning_caps(&providers, "custom:openai", "custom-reasoner");
        assert!(caps.supports_reasoning);
        assert!(!caps.can_disable);
        assert_eq!(caps.levels, vec!["low", "high", "persistent"]);

        let fallback = model_reasoning_caps(&providers, "openai", "unknown-model");
        assert!(fallback.supports_reasoning);
        assert!(fallback.can_disable);
        assert!(!fallback.levels.contains(&"persistent".to_string()));
        assert!(fallback.levels.contains(&"medium".to_string()));
    }

    #[test]
    fn session_is_on_screen_gates_background_sessions_and_allows_split_pane() {
        let mut st = AppState {
            active_page: ActivePage::Chat,
            ..Default::default()
        };
        let primary = SessionKey::new("local", "default", "s-primary");
        let inactive = SessionKey::new("local", "default", "s-inactive");
        let split = SessionKey::new("local", "default", "s-split");

        st.open_or_focus_tab(inactive.clone(), "Inactive".into());
        st.open_or_focus_tab(primary.clone(), "Primary".into());
        st.open_split_session(split.clone());

        assert!(st.is_session_on_screen(Some("s-primary")));
        assert!(st.is_session_on_screen(Some("s-split")));
        assert!(st.is_session_on_screen(None));
        assert!(st.is_session_on_screen(Some("   ")));
        assert!(!st.is_session_on_screen(Some("s-inactive")));
        assert!(!st.is_session_on_screen(Some("s-background")));

        st.active_page = ActivePage::Settings;
        assert!(!st.is_session_on_screen(Some("s-primary")));
        assert!(!st.is_session_on_screen(Some("s-split")));
        assert!(!st.is_session_on_screen(None));
    }

    #[test]
    fn context_fill_parses_nested_and_top_level_session_usage() {
        let mut st = AppState::default();
        let key = SessionKey::new("local", "default", "s-ctx");
        st.open_or_focus_tab(key.clone(), "Ctx".into());

        // Nested usage object from gateway session.usage
        st.apply_gateway_event(GatewayEventEnvelope {
            event_type: "session.usage".into(),
            session_id: Some("s-ctx".into()),
            seq: Some(1),
            execution_generation: None,
            timestamp: None,
            event: GatewayEvent::SessionUsage {
                input_tokens: None,
                output_tokens: None,
                raw: serde_json::json!({
                    "usage": {
                        "context_used": 42_000,
                        "context_max": 200_000,
                        "context_percent": 21,
                        "input": 1_200,
                        "output": 380
                    }
                }),
            },
        });
        assert_eq!(st.transcripts[&key].total_tokens, Some((1_200, 380)));
        assert_eq!(
            st.transcripts[&key].effective_context_fill(),
            Some(ContextFillState {
                used: 42_000,
                max: 200_000,
                percent: 21.0,
            })
        );

        // Top-level fields without explicit context_percent
        st.apply_gateway_event(GatewayEventEnvelope {
            event_type: "session.usage".into(),
            session_id: Some("s-ctx".into()),
            seq: Some(2),
            execution_generation: None,
            timestamp: None,
            event: GatewayEvent::SessionUsage {
                input_tokens: Some(329_500),
                output_tokens: Some(33_900),
                raw: serde_json::json!({
                    "context_tokens": 150_000,
                    "context_length": 200_000
                }),
            },
        });
        assert_eq!(st.transcripts[&key].total_tokens, Some((329_500, 33_900)));
        let cf = st.transcripts[&key].effective_context_fill().unwrap();
        assert_eq!(cf.used, 150_000);
        assert_eq!(cf.max, 200_000);
        assert!((cf.percent - 75.0).abs() < 0.01);

        // SessionInfo updates context_fill
        st.apply_gateway_event(GatewayEventEnvelope {
            event_type: "session.info".into(),
            session_id: Some("s-ctx".into()),
            seq: Some(3),
            execution_generation: None,
            timestamp: None,
            event: GatewayEvent::SessionInfo {
                raw: serde_json::json!({
                    "context_used": 180_000,
                    "context_max": 200_000,
                    "context_percent": 90
                }),
            },
        });
        assert_eq!(
            st.transcripts[&key].effective_context_fill().unwrap().percent,
            90.0
        );

        // MessageComplete updates context_fill
        st.apply_gateway_event(GatewayEventEnvelope {
            event_type: "message.complete".into(),
            session_id: Some("s-ctx".into()),
            seq: Some(4),
            execution_generation: None,
            timestamp: None,
            event: GatewayEvent::MessageComplete {
                text: Some("done".into()),
                reasoning: None,
                status: Some("ok".into()),
                error: None,
                usage: Some(serde_json::json!({
                    "input_tokens": 500,
                    "output_tokens": 50,
                    "context_used": 60_000,
                    "context_max": 200_000
                })),
                raw: serde_json::json!({}),
            },
        });
        let cf_end = st.transcripts[&key].effective_context_fill().unwrap();
        assert_eq!(cf_end.used, 60_000);
        assert!((cf_end.percent - 30.0).abs() < 0.01);
    }

    #[test]
    fn audio_visualizer_mode_default_and_serde_roundtrip() {
        assert_eq!(AudioVisualizerMode::default(), AudioVisualizerMode::LoFiGroove);
        for mode in AudioVisualizerMode::ALL {
            let json = serde_json::to_string(mode).unwrap();
            let back: AudioVisualizerMode = serde_json::from_str(&json).unwrap();
            assert_eq!(&back, mode);
        }
    }

    #[test]
    fn split_pane_open_swap_and_close() {
        let mut st = AppState::default();
        let k1 = SessionKey::new("local", "default", "s1");
        let k2 = SessionKey::new("local", "default", "s2");
        st.open_or_focus_tab(k1.clone(), "Primary".into());
        assert!(st.split_session.is_none());

        st.open_split_session(k2.clone());
        assert_eq!(st.split_session.as_ref(), Some(&k2));
        assert!(st.split_focused);

        st.swap_split_with_primary();
        assert_eq!(st.active_key(), Some(&k2));
        assert_eq!(st.split_session.as_ref(), Some(&k1));

        st.close_split_pane();
        assert!(st.split_session.is_none());
        assert!(!st.split_focused);
    }

    #[test]
    fn chat_font_size_clamps_defaults_and_updates() {
        assert_eq!(clamp_chat_font_size(8.0), CHAT_FONT_SIZE_MIN);
        assert_eq!(clamp_chat_font_size(40.0), CHAT_FONT_SIZE_MAX);
        assert_eq!(clamp_chat_font_size(15.6), 16.0);
        assert_eq!(clamp_chat_font_size(f32::NAN), CHAT_FONT_SIZE_DEFAULT);
        assert_eq!(clamp_chat_font_size(f32::INFINITY), CHAT_FONT_SIZE_DEFAULT);

        let prefs: UiPreferences = serde_json::from_str("{}").unwrap();
        assert_eq!(prefs.chat_font_size, CHAT_FONT_SIZE_DEFAULT);

        let mut st = AppState::default();
        assert!(st.set_chat_font_size(18.0));
        assert_eq!(st.prefs.chat_font_size, 18.0);
        assert!(!st.set_chat_font_size(18.0));
        assert!(st.set_chat_font_size(99.0));
        assert_eq!(st.prefs.chat_font_size, CHAT_FONT_SIZE_MAX);
    }

    #[test]
    fn queued_prompts_from_pending_respects_controls_and_filters_non_queued() {
        use serde_json::json;
        let existing = vec![QueuedPrompt {
            admission_id: "adm-att".into(),
            text: "[2 attachments]".into(),
            can_steer: true,
            can_replace: false,
            display_kind: None,
            display_text: None,
        }];
        let pending = vec![
            json!({
                "admission_id": "adm-plain",
                "status": "queued",
                "text": "follow up",
                "controls": ["steer", "replace"]
            }),
            json!({
                "admission_id": "adm-att",
                "status": "queued",
                "text": "",
                "controls": []
            }),
            json!({
                "admission_id": "adm-quote",
                "status": "queued",
                "text": "/compact",
                "controls": ["replace"]
            }),
            json!({
                "admission_id": "adm-started",
                "status": "started",
                "text": "running",
                "controls": ["steer", "replace"]
            }),
            json!({
                "admission_id": "adm-steering",
                "status": "queued",
                "steering": true,
                "text": "transferring",
                "controls": ["steer"]
            }),
            json!({
                "admission_id": "adm-hidden",
                "status": "queued",
                "display_kind": "hidden",
                "text": "internal",
                "controls": ["steer"]
            }),
        ];
        let parsed = queued_prompts_from_pending(&pending, &existing);
        assert_eq!(
            parsed,
            vec![
                QueuedPrompt {
                    admission_id: "adm-plain".into(),
                    text: "follow up".into(),
                    can_steer: true,
                    can_replace: true,
                    display_kind: None,
                    display_text: None,
                },
                QueuedPrompt {
                    admission_id: "adm-att".into(),
                    text: "[2 attachments]".into(),
                    can_steer: false,
                    can_replace: false,
                    display_kind: None,
                    display_text: None,
                },
                QueuedPrompt {
                    admission_id: "adm-quote".into(),
                    text: "/compact".into(),
                    can_steer: false,
                    can_replace: true,
                    display_kind: None,
                    display_text: None,
                },
            ]
        );

        let mut st = AppState::default();
        let key = SessionKey::new("local", "default", "s1");
        st.open_or_focus_tab(key.clone(), "Test".into());
        st.apply_gateway_event(GatewayEventEnvelope {
            event_type: "session.info".into(),
            session_id: Some("s1".into()),
            seq: Some(10),
            execution_generation: None,
            timestamp: None,
            event: GatewayEvent::SessionInfo {
                raw: json!({
                    "session_id": "s1",
                    "revision": 7,
                    "execution_generation": 3,
                    "pending": pending,
                }),
            },
        });
        let tr = st.transcripts.get(&key).unwrap();
        assert_eq!(tr.revision, 7);
        assert_eq!(tr.execution_generation, 3);
        assert_eq!(tr.queued_prompts.len(), 3);
        assert!(tr.queued_prompts[0].can_steer);
        assert!(!tr.queued_prompts[1].can_steer);
        assert_eq!(tr.queued_prompts[1].text, "[Attachment]");
        assert!(!tr.queued_prompts[2].can_steer);
        assert!(tr.queued_prompts[2].can_replace);
    }

    #[test]
    fn wave1_events_update_reasoning_todos_control_suggestion_and_moa() {
        use serde_json::json;
        let mut st = AppState::default();
        let key = SessionKey::new("local", "default", "s1");
        st.open_or_focus_tab(key.clone(), "Test".into());

        st.apply_gateway_event(GatewayEventEnvelope {
            event_type: "reasoning.delta".into(),
            session_id: Some("s1".into()),
            seq: Some(1),
            execution_generation: None,
            timestamp: None,
            event: GatewayEvent::ReasoningDelta {
                text: "think step".into(),
            },
        });
        st.apply_gateway_event(GatewayEventEnvelope {
            event_type: "moa.reference".into(),
            session_id: Some("s1".into()),
            seq: Some(2),
            execution_generation: None,
            timestamp: None,
            event: GatewayEvent::MoaProgress {
                kind: "moa.reference".into(),
                label: Some("model-a".into()),
                index: Some(1),
                count: Some(2),
                text: Some("idea".into()),
            },
        });
        st.apply_gateway_event(GatewayEventEnvelope {
            event_type: "todo.updated".into(),
            session_id: Some("s1".into()),
            seq: Some(3),
            execution_generation: None,
            timestamp: None,
            event: GatewayEvent::TodoUpdated {
                todos: vec![json!({"id":"t1","content":"Ship Wave 1","status":"in_progress"})],
                revision: Some(1),
            },
        });
        st.apply_gateway_event(GatewayEventEnvelope {
            event_type: "session.control.update".into(),
            session_id: Some("s1".into()),
            seq: Some(4),
            execution_generation: None,
            timestamp: None,
            event: GatewayEvent::SessionControlUpdate {
                control: json!({"goal":{"title":"Finish parity","status":"active","turns_used":2}}),
            },
        });
        st.apply_gateway_event(GatewayEventEnvelope {
            event_type: "prompt.suggestion".into(),
            session_id: Some("s1".into()),
            seq: Some(5),
            execution_generation: None,
            timestamp: None,
            event: GatewayEvent::PromptSuggestion {
                text: Some("Run tests next".into()),
                clear: false,
            },
        });

        let tr = st.transcripts.get(&key).unwrap();
        assert!(tr.messages.last().unwrap().thinking.contains("think step"));
        assert!(tr.messages.last().unwrap().thinking.contains("Reference 1/2"));
        assert_eq!(tr.todos.len(), 1);
        assert_eq!(tr.todos[0].content, "Ship Wave 1");
        assert!(!tr.control.is_empty());
        assert_eq!(tr.prompt_suggestion.as_deref(), Some("Run tests next"));
    }

    #[test]
    fn wave2_state_defaults_and_node_parsing() {
        let st = AppState::default();
        assert!(st.skill_hub_official.is_empty());
        assert!(st.oauth_providers.is_empty());
        assert!(st.session_search_results.is_empty());
        assert!(st.memory_data.is_none());
        assert!(st.rollback_diff_text.is_none());
    }

    #[test]
    fn wave4_state_and_stalled_detection() {
        let mut st = AppState::default();
        assert!(st.onboarding_state.is_none());
        assert!(st.update_status.is_none());
        assert!(st.webapp_access.is_none());
        assert!(!st.live_voice_active);

        let key = SessionKey::new(st.connection_id.clone(), "default", "s4");
        st.transcripts.entry(key.clone()).or_default();
        st.apply_gateway_event(GatewayEventEnvelope {
            event_type: "message.start".into(),
            session_id: Some("s4".into()),
            seq: Some(1),
            execution_generation: None,
            timestamp: None,
            event: GatewayEvent::MessageStart {
                raw: serde_json::json!({}),
            },
        });
        assert!(st.transcripts.get(&key).unwrap().last_event_at.is_some());

        st.apply_gateway_event(GatewayEventEnvelope {
            event_type: "message.complete".into(),
            session_id: Some("s4".into()),
            seq: Some(2),
            execution_generation: None,
            timestamp: None,
            event: GatewayEvent::MessageComplete {
                text: Some("done".into()),
                reasoning: None,
                status: None,
                error: None,
                usage: None,
                raw: serde_json::json!({}),
            },
        });
        assert!(st.transcripts.get(&key).unwrap().last_event_at.is_none());
    }

    #[test]
    fn preview_tabs_upsert_select_close_and_match() {
        let mut st = AppState::new(UiPreferences::default(), "default".to_string());
        let i0 = st.upsert_preview_tab(PreviewTabItem {
            id: "u1".into(),
            label: "example.com".into(),
            display_url: "https://example.com".into(),
            target_url: Some("https://example.com".into()),
            html: None,
            local_path: None,
        });
        let i1 = st.upsert_preview_tab(PreviewTabItem {
            id: "f1".into(),
            label: "report.html".into(),
            display_url: "C:\\tmp\\report.html".into(),
            target_url: Some("http://127.0.0.1:9999/preview/t/report.html".into()),
            html: None,
            local_path: Some(PathBuf::from("C:\\tmp\\report.html")),
        });
        assert_eq!((i0, i1), (0, 1));
        assert_eq!(st.active_preview_tab, Some(1));

        // Upserting same local_path deduplicates in place.
        let i1_dup = st.upsert_preview_tab(PreviewTabItem {
            id: "f2".into(),
            label: "Report".into(),
            display_url: "C:\\tmp\\report.html".into(),
            target_url: Some("http://127.0.0.1:9999/preview/t2/report.html".into()),
            html: None,
            local_path: Some(PathBuf::from("C:\\tmp\\report.html")),
        });
        assert_eq!(i1_dup, 1);
        assert_eq!(st.preview_tabs.len(), 2);

        // Selecting tab 0 updates active fields.
        let picked = st.select_preview_tab(0).unwrap();
        assert_eq!(picked.label, "example.com");
        assert_eq!(st.preview_url, "https://example.com");

        // Closing by filename removes report.html and keeps example.com active.
        let (closed, next) = st.close_preview_tab_matching("report.html");
        assert!(closed);
        assert_eq!(next.unwrap().label, "example.com");
        assert_eq!(st.preview_tabs.len(), 1);

        // Closing last tab clears state.
        assert!(st.close_preview_tab(0).is_none());
        assert!(st.preview_tabs.is_empty());
        assert_eq!(st.active_preview_tab, None);
    }

    #[test]
    fn tab_bulk_close_helpers_keep_expected_tabs_and_active_index() {
        let mut st = AppState::new(UiPreferences::default(), "default".to_string());
        for i in 0..4 {
            let key = SessionKey::new("local", "default", format!("s{i}"));
            st.tabs.push(SessionTab {
                key,
                title: format!("Tab {i}"),
            });
        }
        st.active_tab = Some(3);
        st.tab_context_menu = Some(TabContextMenuState {
            tab_idx: 1,
            anchor_x: 120.0,
            confirm_delete: false,
        });

        st.close_tabs_to_right(2);
        assert_eq!(
            st.tabs.iter().map(|t| t.key.session_id.as_str()).collect::<Vec<_>>(),
            vec!["s0", "s1", "s2"]
        );
        assert_eq!(st.active_tab, Some(2));
        assert!(st.tab_context_menu.is_none());

        st.close_other_tabs(1);
        assert_eq!(
            st.tabs.iter().map(|t| t.key.session_id.as_str()).collect::<Vec<_>>(),
            vec!["s1"]
        );
        assert_eq!(st.active_tab, Some(0));

        st.close_all_tabs();
        assert!(st.tabs.is_empty());
        assert_eq!(st.active_tab, None);
    }

    #[test]
    fn queued_delegation_and_live_message_start_render_as_collapsed_notices() {
        let mut st = AppState::default();
        let key = SessionKey::new("local", "default", "s1");
        st.open_or_focus_tab(key.clone(), "Main".into());
        let deleg_text = format!(
            "[ASYNC DELEGATION COMPLETE — task sub-4]\nGoal: analyze logs\n--- RESULT ---\nFound 0 errors.\n\n{INTERNAL_NOTIFICATION_FOOTER}"
        );
        {
            let tr = st.transcripts.entry(key.clone()).or_default();
            tr.running = true;
            tr.queued_prompts.push(QueuedPrompt {
                admission_id: "adm-sub".into(),
                text: deleg_text.clone(),
                can_steer: false,
                can_replace: false,
                display_kind: Some("async_delegation_complete".into()),
                display_text: None,
            });
        }
        st.apply_gateway_event(GatewayEventEnvelope {
            event_type: "message.complete".into(),
            session_id: Some("s1".into()),
            seq: Some(2),
            execution_generation: None,
            timestamp: None,
            event: GatewayEvent::MessageComplete {
                text: Some("first".into()),
                reasoning: None,
                status: None,
                error: None,
                usage: None,
                raw: serde_json::Value::Null,
            },
        });
        // Duplicate message.start should not double-append the notice.
        st.apply_gateway_event(GatewayEventEnvelope {
            event_type: "message.start".into(),
            session_id: Some("s1".into()),
            seq: Some(3),
            execution_generation: None,
            timestamp: None,
            event: GatewayEvent::MessageStart {
                raw: serde_json::json!({
                    "display_kind": "async_delegation_complete",
                    "text": deleg_text,
                }),
            },
        });
        let notices: Vec<&ChatMessage> = st.transcripts[&key]
            .messages
            .iter()
            .filter(|m| m.role == MessageRole::Notice)
            .collect();
        assert_eq!(notices.len(), 1);
        assert!(!notices[0].notice_expanded);
        assert_eq!(notices[0].text, "Found 0 errors.");
    }

    #[test]
    fn ui_text_scale_clamps_steps_and_defaults() {
        assert!((clamp_ui_text_scale(f32::NAN) - UI_TEXT_SCALE_DEFAULT).abs() < 0.001);
        assert!((clamp_ui_text_scale(0.5) - UI_TEXT_SCALE_MIN).abs() < 0.001);
        assert!((clamp_ui_text_scale(2.0) - UI_TEXT_SCALE_MAX).abs() < 0.001);
        assert!((clamp_ui_text_scale(1.13) - 1.15).abs() < 0.001);
        let mut st = AppState::default();
        assert!((st.prefs.ui_text_scale - UI_TEXT_SCALE_DEFAULT).abs() < 0.001);
        assert!(st.set_ui_text_scale(1.25));
        assert!(!st.set_ui_text_scale(1.25));
    }

    #[test]
    fn smooth_animations_pref_defaults_and_freshness() {
        assert!(UiPreferences::default().smooth_animations);
        let loaded: UiPreferences = serde_json::from_str("{}").expect("empty prefs json");
        assert!(loaded.smooth_animations);

        let live = ChatMessage::user("hello".to_string());
        assert!(live.created_at.is_some());
        assert!(live.is_fresh(std::time::Duration::from_secs(1)));

        let hist = ChatMessage::from_transcript(&TranscriptMessage {
            role: "user".to_string(),
            content: Some(serde_json::Value::String("old".to_string())),
            ..Default::default()
        })
        .expect("historical message");
        assert!(hist.created_at.is_none());
        assert!(!hist.is_fresh(std::time::Duration::from_secs(1)));
    }

    #[test]
    fn session_resume_hydrates_running_placeholder_and_inflight_turn() {
        let mut st = AppState::default();
        // Case 1: running=true with inflight=None adds non-fresh streaming placeholder.
        st.apply_session_resumed(
            "default",
            SessionResumeResult {
                session_id: "s-run".into(),
                running: true,
                execution_generation: 3,
                messages: vec![TranscriptMessage {
                    role: "user".into(),
                    content: Some(serde_json::Value::String("Do the thing".into())),
                    ..Default::default()
                }],
                ..Default::default()
            },
        );
        let key = SessionKey::new("local", "default", "s-run");
        let tr = &st.transcripts[&key];
        assert!(tr.running);
        let last = tr.messages.last().expect("streaming placeholder");
        assert_eq!(last.role, MessageRole::Assistant);
        assert!(last.streaming);
        assert!(last.created_at.is_none());

        // Case 2: same-generation re-resume preserves tools/thinking and merges inflight assistant.
        {
            let tr_mut = st.transcripts.get_mut(&key).unwrap();
            let last_mut = tr_mut.messages.last_mut().unwrap();
            last_mut.thinking = "step 1".into();
        }
        st.apply_session_resumed(
            "default",
            SessionResumeResult {
                session_id: "s-run".into(),
                running: true,
                execution_generation: 3,
                inflight: Some(Box::new(hermes_protocol::InflightTurnSnapshot {
                    user: "Do the thing".into(),
                    assistant: "Working on it".into(),
                    streaming: true,
                    corrections: vec!["Actually make it blue".into()],
                    ..Default::default()
                })),
                messages: vec![TranscriptMessage {
                    role: "user".into(),
                    content: Some(serde_json::Value::String("Do the thing".into())),
                    ..Default::default()
                }],
                ..Default::default()
            },
        );
        let tr = &st.transcripts[&key];
        assert_eq!(tr.messages.len(), 3); // user, correction, streaming assistant
        assert_eq!(tr.messages[1].text, "Actually make it blue");
        assert_eq!(tr.messages[2].text, "Working on it");
        assert_eq!(tr.messages[2].thinking, "step 1");
        assert!(tr.messages[2].streaming);

        // Case 3: inflight.error creates non-streaming error assistant message.
        st.apply_session_resumed(
            "default",
            SessionResumeResult {
                session_id: "s-err".into(),
                running: false,
                inflight: Some(Box::new(hermes_protocol::InflightTurnSnapshot {
                    user: "Hi".into(),
                    assistant: "Partial".into(),
                    streaming: false,
                    error: Some("boom".into()),
                    ..Default::default()
                })),
                ..Default::default()
            },
        );
        let err_key = SessionKey::new("local", "default", "s-err");
        let err_tr = &st.transcripts[&err_key];
        assert!(!err_tr.running);
        assert_eq!(err_tr.messages.len(), 2);
        assert_eq!(err_tr.messages[1].text, "Partial");
        assert_eq!(err_tr.messages[1].error.as_deref(), Some("boom"));
        assert!(!err_tr.messages[1].streaming);
    }

    #[test]
    fn message_start_notice_inserts_before_empty_streaming_placeholder() {
        let mut st = AppState::default();
        let key = SessionKey::new("local", "default", "s-ord");
        let tr = st.transcripts.entry(key.clone()).or_default();
        tr.messages.push(ChatMessage::user("start".into()));
        tr.running = true;
        tr.ensure_streaming_assistant();

        st.apply_gateway_event(GatewayEventEnvelope {
            event_type: "message.start".into(),
            session_id: Some("s-ord".into()),
            seq: Some(1),
            execution_generation: None,
            timestamp: None,
            event: GatewayEvent::MessageStart {
                raw: serde_json::json!({
                    "display_kind": "async_delegation_complete",
                    "text": "Sub-agent finished.",
                }),
            },
        });
        let msgs = &st.transcripts[&key].messages;
        assert_eq!(msgs.len(), 3);
        assert_eq!(msgs[0].role, MessageRole::User);
        assert_eq!(msgs[1].role, MessageRole::Notice);
        assert_eq!(msgs[2].role, MessageRole::Assistant);
        assert!(msgs[2].streaming);
    }

    #[test]
    fn status_update_compacting_lifecycle_tracks_progress_and_deferred_completion() {
        let mut st = AppState::default();
        let key = SessionKey::new("local", "default", "s-cmp");
        st.transcripts.entry(key.clone()).or_default();

        st.apply_gateway_event(GatewayEventEnvelope {
            event_type: "status.update".into(),
            session_id: Some("s-cmp".into()),
            seq: Some(1),
            execution_generation: None,
            timestamp: None,
            event: GatewayEvent::StatusUpdate {
                kind: Some("compressing".into()),
                text: Some("⠋ compressing 84 messages (~142,300 tok)…".into()),
                raw: serde_json::Value::Null,
            },
        });
        assert!(st.is_session_compacting("default", "s-cmp"));
        assert!(st.has_any_compacting_session());
        assert_eq!(st.session_attention("default", "s-cmp"), AttentionLevel::Running);
        let c = st.transcripts[&key].compressing.as_ref().unwrap();
        assert_eq!(c.phase, CompressingPhase::Summarizing);
        assert_eq!(
            c.detail.as_deref(),
            Some("compressing 84 messages (~142,300 tok)…")
        );

        // Simulate deferred completion path.
        st.transcripts
            .get_mut(&key)
            .unwrap()
            .compressing
            .as_mut()
            .unwrap()
            .deferred = true;
        st.apply_gateway_event(GatewayEventEnvelope {
            event_type: "status.update".into(),
            session_id: Some("s-cmp".into()),
            seq: Some(2),
            execution_generation: None,
            timestamp: None,
            event: GatewayEvent::StatusUpdate {
                kind: Some("compacted".into()),
                text: Some("✓ Context compression complete".into()),
                raw: serde_json::Value::Null,
            },
        });
        assert!(!st.is_session_compacting("default", "s-cmp"));
        assert!(!st.has_any_compacting_session());
        assert_eq!(
            st.transcripts[&key].messages.last().map(|m| m.text.as_str()),
            Some("Context compacted.")
        );
    }

    #[test]
    fn compressing_state_progress_fraction_is_bounded() {
        let mut c = CompressingState::new(None);
        let p0 = c.progress_fraction();
        assert!((0.10..=0.22).contains(&p0));
        c.phase = CompressingPhase::Summarizing;
        let p1 = c.progress_fraction();
        assert!((0.22..=0.90).contains(&p1));
        c.heartbeats = 100;
        assert!(c.progress_fraction() <= 0.90);
        c.phase = CompressingPhase::Finalizing;
        assert!((c.progress_fraction() - 0.94).abs() < 0.001);
    }

    #[test]
    fn thinking_delta_updates_status_without_polluting_reasoning() {
        let mut st = AppState::default();
        let key = SessionKey::new("local", "default", "s-think");
        st.transcripts.entry(key.clone()).or_default();

        st.apply_gateway_event(GatewayEventEnvelope {
            event_type: "thinking.delta".into(),
            session_id: Some("s-think".into()),
            seq: Some(1),
            execution_generation: None,
            timestamp: None,
            event: GatewayEvent::ThinkingDelta {
                text: "( ˘o˘)♡ mulling...".into(),
            },
        });
        assert_eq!(
            st.transcripts[&key].status_text.as_deref(),
            Some("( ˘o˘)♡ mulling...")
        );
        assert!(
            st.transcripts[&key]
                .messages
                .iter()
                .all(|m| m.thinking.is_empty())
        );

        st.apply_gateway_event(GatewayEventEnvelope {
            event_type: "reasoning.delta".into(),
            session_id: Some("s-think".into()),
            seq: Some(2),
            execution_generation: None,
            timestamp: None,
            event: GatewayEvent::ReasoningDelta {
                text: "Checking purge criteria".into(),
            },
        });
        assert_eq!(
            st.transcripts[&key].messages[0].thinking,
            "Checking purge criteria"
        );

        st.apply_gateway_event(GatewayEventEnvelope {
            event_type: "thinking.delta".into(),
            session_id: Some("s-think".into()),
            seq: Some(3),
            execution_generation: None,
            timestamp: None,
            event: GatewayEvent::ThinkingDelta { text: "".into() },
        });
        assert_eq!(st.transcripts[&key].status_text, None);
        assert_eq!(
            st.transcripts[&key].messages[0].thinking,
            "Checking purge criteria"
        );
    }

    #[test]
    fn message_interim_seals_segment_and_complete_avoids_duplicates() {
        let mut st = AppState::default();
        let key = SessionKey::new("local", "default", "s-int");
        st.transcripts.entry(key.clone()).or_default();

        st.apply_gateway_event(GatewayEventEnvelope {
            event_type: "thinking.delta".into(),
            session_id: Some("s-int".into()),
            seq: Some(1),
            execution_generation: None,
            timestamp: None,
            event: GatewayEvent::ThinkingDelta {
                text: "mulling...".into(),
            },
        });
        st.apply_gateway_event(GatewayEventEnvelope {
            event_type: "message.interim".into(),
            session_id: Some("s-int".into()),
            seq: Some(2),
            execution_generation: None,
            timestamp: None,
            event: GatewayEvent::MessageInterim {
                text: "You're right. Checking finished tickets.".into(),
                already_streamed: false,
            },
        });

        let tr = &st.transcripts[&key];
        assert_eq!(tr.status_text, None);
        assert_eq!(tr.messages.len(), 2);
        assert_eq!(tr.messages[0].text, "You're right. Checking finished tickets.");
        assert!(!tr.messages[0].streaming);
        assert!(tr.messages[1].streaming);
        assert!(tr.messages[1].text.is_empty());

        // Case (a): distinct final answer lands cleanly in the second message.
        st.apply_gateway_event(GatewayEventEnvelope {
            event_type: "message.complete".into(),
            session_id: Some("s-int".into()),
            seq: Some(3),
            execution_generation: None,
            timestamp: None,
            event: GatewayEvent::MessageComplete {
                text: Some("All done.".into()),
                reasoning: None,
                status: None,
                error: None,
                usage: None,
                raw: serde_json::Value::Null,
            },
        });
        assert_eq!(st.transcripts[&key].messages.len(), 2);
        assert_eq!(st.transcripts[&key].messages[1].text, "All done.");
        assert!(!st.transcripts[&key].messages[1].streaming);

        // Case (b): repeated/empty MessageComplete after an interim message drops empty placeholder.
        let mut st2 = AppState::default();
        st2.transcripts.entry(key.clone()).or_default();
        st2.apply_gateway_event(GatewayEventEnvelope {
            event_type: "message.interim".into(),
            session_id: Some("s-int".into()),
            seq: Some(1),
            execution_generation: None,
            timestamp: None,
            event: GatewayEvent::MessageInterim {
                text: "Same final reply.".into(),
                already_streamed: true,
            },
        });
        st2.apply_gateway_event(GatewayEventEnvelope {
            event_type: "message.complete".into(),
            session_id: Some("s-int".into()),
            seq: Some(2),
            execution_generation: None,
            timestamp: None,
            event: GatewayEvent::MessageComplete {
                text: Some("Same final reply.".into()),
                reasoning: None,
                status: None,
                error: None,
                usage: Some(serde_json::json!({ "input_tokens": 120, "output_tokens": 30 })),
                raw: serde_json::Value::Null,
            },
        });
        assert_eq!(st2.transcripts[&key].messages.len(), 1);
        assert_eq!(st2.transcripts[&key].messages[0].text, "Same final reply.");
        assert_eq!(
            st2.transcripts[&key].messages[0].usage_summary.as_deref(),
            Some("120 in / 30 out")
        );
        assert_eq!(st2.transcripts[&key].total_tokens, Some((120, 30)));
    }

    #[test]
    fn resolve_session_project_id_handles_explicit_detached_and_folder_inference() {
        let projects = vec![
            ProjectRow {
                id: "p_root".into(),
                name: "Root".into(),
                primary_path: Some("C:\\work".into()),
                ..Default::default()
            },
            ProjectRow {
                id: "p_app".into(),
                name: "App".into(),
                folders: vec![hermes_protocol::ProjectFolderRow {
                    path: "C:\\work\\tinklight".into(),
                    label: None,
                    is_primary: true,
                }],
                ..Default::default()
            },
            ProjectRow {
                id: "p_arch".into(),
                name: "Archived".into(),
                archived: true,
                primary_path: Some("C:\\work\\old".into()),
                ..Default::default()
            },
        ];

        // Explicit assigned wins even when folder points elsewhere.
        let assigned = SessionListRow {
            id: "s1".into(),
            project_id: Some("p_root".into()),
            cwd: Some("C:\\work\\tinklight\\crates".into()),
            ..Default::default()
        };
        assert_eq!(resolve_session_project_id(&assigned, &projects), Some("p_root"));

        // Explicit detached "" never falls back to folder inference.
        let detached = SessionListRow {
            id: "s2".into(),
            project_id: Some(String::new()),
            cwd: Some("C:\\work\\tinklight\\crates".into()),
            ..Default::default()
        };
        assert_eq!(resolve_session_project_id(&detached, &projects), None);

        // Auto-inference chooses the longest normalized prefix match.
        let inferred = SessionListRow {
            id: "s3".into(),
            cwd: Some("C:/work/tinklight/crates/hermes-ui".into()),
            ..Default::default()
        };
        assert_eq!(resolve_session_project_id(&inferred, &projects), Some("p_app"));

        // Archived explicit project falls back to folder match (p_root) instead of p_arch.
        let archived = SessionListRow {
            id: "s4".into(),
            project_id: Some("p_arch".into()),
            cwd: Some("C:\\work\\old".into()),
            ..Default::default()
        };
        assert_eq!(resolve_session_project_id(&archived, &projects), Some("p_root"));
    }

    #[test]
    fn apply_local_session_project_updates_row_membership_optimistically() {
        let mut st = AppState::default();
        st.sessions_by_profile.insert(
            "default".into(),
            vec![SessionListRow {
                id: "s-1".into(),
                ..Default::default()
            }],
        );
        st.apply_local_session_project(
            "default",
            "s-1",
            &ProjectMembershipEdit::Assigned("p_1".into()),
        );
        assert_eq!(
            st.sessions_by_profile["default"][0].project_id.as_deref(),
            Some("p_1")
        );
        st.apply_local_session_project("default", "s-1", &ProjectMembershipEdit::Detached);
        assert_eq!(
            st.sessions_by_profile["default"][0].project_id.as_deref(),
            Some("")
        );
        st.apply_local_session_project("default", "s-1", &ProjectMembershipEdit::Auto);
        assert_eq!(st.sessions_by_profile["default"][0].project_id, None);
    }

    #[test]
    fn reorder_agent_moves_bots_and_keeps_new_bots_last() {
        let mut st = AppState {
            profiles: vec![
                ProfileRow { name: "alpha".into(), ..Default::default() },
                ProfileRow { name: "beta".into(), ..Default::default() },
                ProfileRow { name: "gamma".into(), ..Default::default() },
            ],
            ..Default::default()
        };
        st.reorder_agent("gamma", "alpha");
        let names: Vec<_> = st.ordered_profiles().into_iter().map(|p| p.name).collect();
        assert_eq!(names, vec!["gamma", "alpha", "beta"]);

        st.reorder_agent("gamma", "beta");
        let names: Vec<_> = st.ordered_profiles().into_iter().map(|p| p.name).collect();
        assert_eq!(names, vec!["alpha", "beta", "gamma"]);

        // Newly added profile not in agent_order stays at the end.
        st.profiles.push(ProfileRow { name: "delta".into(), ..Default::default() });
        let names: Vec<_> = st.ordered_profiles().into_iter().map(|p| p.name).collect();
        assert_eq!(names, vec!["alpha", "beta", "gamma", "delta"]);
    }

    #[test]
    fn move_tab_reorders_and_preserves_active_session() {
        let mut st = AppState::default();
        for id in ["a", "b", "c", "d"] {
            st.tabs.push(SessionTab {
                key: SessionKey::new("local", "default", id),
                title: id.to_string(),
            });
        }
        st.active_tab = Some(1); // "b"
        let order = |s: &AppState| -> Vec<String> {
            s.tabs.iter().map(|t| t.key.session_id.clone()).collect()
        };

        // No-ops
        assert!(!st.move_tab(1, 1));
        assert!(!st.move_tab(1, 9));
        assert!(!st.move_tab(9, 1));

        // Move active tab forward: "b" from 1 -> 3
        assert!(st.move_tab(1, 3));
        assert_eq!(order(&st), vec!["a", "c", "d", "b"]);
        assert_eq!(st.active_tab, Some(3));
        assert_eq!(st.active_session_id(), Some("b"));

        // Move active tab backward: "b" from 3 -> 1
        assert!(st.move_tab(3, 1));
        assert_eq!(order(&st), vec!["a", "b", "c", "d"]);
        assert_eq!(st.active_tab, Some(1));
        assert_eq!(st.active_session_id(), Some("b"));

        // Move inactive tab before active -> after active: "a" 0 -> 2
        assert!(st.move_tab(0, 2));
        assert_eq!(order(&st), vec!["b", "c", "a", "d"]);
        assert_eq!(st.active_tab, Some(0));
        assert_eq!(st.active_session_id(), Some("b"));

        // Move inactive tab after active -> before active: "d" 3 -> 0
        assert!(st.move_tab(3, 0));
        assert_eq!(order(&st), vec!["d", "b", "c", "a"]);
        assert_eq!(st.active_tab, Some(1));
        assert_eq!(st.active_session_id(), Some("b"));
    }

    #[test]
    fn codex_commentary_reprojects_into_assistant_text_not_thinking() {
        let rows = vec![
            TranscriptMessage {
                role: "assistant".into(),
                row_id: Some(serde_json::json!(310)),
                content: Some(serde_json::json!("")),
                reasoning: Some(
                    "**Locating design context**\n\nDev and prod only. I will build it out.".into(),
                ),
                display_reasoning: Some(serde_json::json!("**Locating design context**")),
                display_commentary: Some(vec!["Dev and prod only. I will build it out.".into()]),
                tool_calls: Some(vec![serde_json::json!({
                    "id": "call-1",
                    "type": "function",
                    "function": {
                        "name": "execute_code",
                        "arguments": "{\"code\":\"print(1)\"}"
                    }
                })]),
                ..Default::default()
            },
            TranscriptMessage {
                role: "tool".into(),
                tool_call_id: Some("call-1".into()),
                content: Some(serde_json::json!("1\n")),
                ..Default::default()
            },
        ];

        let msgs = hydrate_stored_messages(&rows);
        assert_eq!(msgs.len(), 2);
        // First message: Thought heading only + public commentary body above tools.
        assert_eq!(msgs[0].thinking, "**Locating design context**");
        assert_eq!(msgs[0].text, "Dev and prod only. I will build it out.");
        assert!(msgs[0].tools.is_empty());
        // Companion tools message carries the stored call and hydrated tool result.
        assert_eq!(msgs[1].tools.len(), 1);
        assert_eq!(msgs[1].tools[0].name, "execute_code");
        assert_eq!(msgs[1].tools[0].result_text.as_deref(), Some("1\n"));
        assert!(msgs[1].tools[0].done);
    }

    #[test]
    fn display_commentary_dedups_matching_reply_and_keeps_distinct_final_reply() {
        let dup = TranscriptMessage {
            role: "assistant".into(),
            content: Some(serde_json::json!("Checking.")),
            display_commentary: Some(vec!["Checking.".into()]),
            ..Default::default()
        };
        assert_eq!(ChatMessage::from_transcript(&dup).unwrap().text, "Checking.");

        let distinct = TranscriptMessage {
            role: "assistant".into(),
            content: Some(serde_json::json!("Final result.")),
            display_commentary: Some(vec!["Inspecting files.".into()]),
            ..Default::default()
        };
        assert_eq!(
            ChatMessage::from_transcript(&distinct).unwrap().text,
            "Inspecting files.\n\nFinal result."
        );
    }

    #[test]
    fn display_content_empty_string_is_authoritative_over_stale_sidecar() {
        let row = TranscriptMessage {
            role: "assistant".into(),
            content: Some(serde_json::json!("Working")),
            display_content: Some(serde_json::json!("")),
            display_commentary: Some(vec![]),
            display_reasoning: Some(serde_json::json!("Private.")),
            codex_message_items: Some(serde_json::json!([
                {
                    "type": "message",
                    "role": "assistant",
                    "phase": "final",
                    "content": [{ "type": "output_text", "text": "Stale sidecar" }]
                }
            ])),
            ..Default::default()
        };
        let msg = ChatMessage::from_transcript(&row).unwrap();
        assert_eq!(msg.text, "");
        assert_eq!(msg.thinking, "Private.");
    }

    #[test]
    fn tool_complete_only_hoists_image_generate_to_media_paths() {
        let mut st = AppState::default();
        let sid = "s-img".to_string();
        st.apply_gateway_event(GatewayEventEnvelope {
            event_type: "tool.start".into(),
            seq: Some(1),
            session_id: Some(sid.clone()),
            execution_generation: None,
            timestamp: None,
            event: GatewayEvent::ToolStart {
                tool_id: "t1".into(),
                name: "vision_analyze".into(),
                context: None,
                args: None,
            },
        });
        st.apply_gateway_event(GatewayEventEnvelope {
            event_type: "tool.complete".into(),
            seq: Some(2),
            session_id: Some(sid.clone()),
            execution_generation: None,
            timestamp: None,
            event: GatewayEvent::ToolComplete {
                tool_id: "t1".into(),
                name: "vision_analyze".into(),
                duration_s: Some(0.5),
                summary: None,
                result_text: Some("saw a cat".into()),
                result: None,
                image_path: Some("C:/tmp/input.png".into()),
            },
        });
        st.apply_gateway_event(GatewayEventEnvelope {
            event_type: "tool.start".into(),
            seq: Some(3),
            session_id: Some(sid.clone()),
            execution_generation: None,
            timestamp: None,
            event: GatewayEvent::ToolStart {
                tool_id: "t2".into(),
                name: "image_generate".into(),
                context: None,
                args: None,
            },
        });
        st.apply_gateway_event(GatewayEventEnvelope {
            event_type: "tool.complete".into(),
            seq: Some(4),
            session_id: Some(sid.clone()),
            execution_generation: None,
            timestamp: None,
            event: GatewayEvent::ToolComplete {
                tool_id: "t2".into(),
                name: "image_generate".into(),
                duration_s: Some(2.0),
                summary: None,
                result_text: None,
                result: None,
                image_path: Some("C:/tmp/generated.png".into()),
            },
        });
        let key = st.find_or_default_key(&sid);
        let msg = st.transcripts[&key].messages.last().unwrap();
        assert_eq!(msg.media_paths, vec!["C:/tmp/generated.png".to_string()]);
        assert_eq!(msg.tools[0].image_path.as_deref(), Some("C:/tmp/input.png"));
        assert_eq!(msg.tools[1].image_path.as_deref(), Some("C:/tmp/generated.png"));
    }

    #[test]
    fn ui_preferences_roundtrip_and_corrupt_backup_in_temp_dir() {
        let dir = std::env::temp_dir().join(format!(
            "tinklight-prefs-test-{}",
            uuid::Uuid::new_v4()
        ));
        let path = dir.join("ui-preferences.json");
        let prefs = UiPreferences {
            mode: ThemeMode::Light,
            accent: PortalAccent::Violet,
            chat_font_size: 17.0,
            ui_text_scale: 1.25,
            wallpaper: WallpaperSource::Preset {
                id: "crimson-eclipse".into(),
            },
            agent_order: vec!["mother-brain".into(), "lyra".into()],
            ..Default::default()
        };
        prefs.save_to_path(&path);
        let loaded = UiPreferences::load_from_path(&path);
        assert_eq!(loaded.mode, ThemeMode::Light);
        assert_eq!(loaded.accent, PortalAccent::Violet);
        assert!((loaded.chat_font_size - 17.0).abs() < f32::EPSILON);
        assert!((loaded.ui_text_scale - 1.25).abs() < 0.001);
        assert_eq!(
            loaded.wallpaper,
            WallpaperSource::Preset {
                id: "crimson-eclipse".into(),
            }
        );
        assert_eq!(loaded.agent_order, vec!["mother-brain", "lyra"]);
        assert!(!path.with_extension("json.tmp").exists());

        // Corrupt JSON falls back to default and writes a backup beside it.
        fs::write(&path, "{not-valid-json").unwrap();
        let fallback = UiPreferences::load_from_path(&path);
        assert_eq!(fallback.mode, ThemeMode::Dark);
        assert!(path.with_extension("json.corrupt.bak").is_file());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn session_unread_tracks_row_transcript_and_inbox_state() {
        let mut st = AppState::default();
        let row = SessionListRow {
            id: "s-u1".into(),
            unread: Some(true),
            ..Default::default()
        };
        st.sessions_by_profile
            .insert("default".into(), vec![row.clone()]);
        st.inbox_items.push(serde_json::json!({
            "session_id": "s-u1",
            "unread": true,
        }));
        st.inbox_unread_count = 1;

        assert!(st.is_session_unread("default", "s-u1"));
        assert_eq!(
            st.session_row_attention("default", &row),
            AttentionLevel::Unread
        );

        st.set_session_unread_local("default", "s-u1", false);
        assert!(!st.is_session_unread("default", "s-u1"));
        assert_eq!(st.inbox_unread_count, 0);
        let updated = &st.sessions_by_profile["default"][0];
        assert_eq!(
            st.session_row_attention("default", updated),
            AttentionLevel::None
        );

        st.set_session_unread_local("default", "s-u1", true);
        assert!(st.is_session_unread("default", "s-u1"));
        assert_eq!(st.inbox_unread_count, 1);
    }

    #[test]
    fn append_steered_user_message_seals_stream_and_revert_removes_it() {
        let mut tr = TranscriptState::default();
        tr.ensure_streaming_assistant().text = "Working on step 1".to_string();
        let steered_id = tr.append_steered_user_message("Focus on step 2".to_string());
        assert_eq!(tr.messages.len(), 3);
        assert_eq!(tr.messages[0].role, MessageRole::Assistant);
        assert!(!tr.messages[0].streaming);
        assert_eq!(tr.messages[0].text, "Working on step 1");
        assert_eq!(tr.messages[1].role, MessageRole::User);
        assert_eq!(tr.messages[1].text, "Focus on step 2");
        assert_eq!(tr.messages[2].role, MessageRole::Assistant);
        assert!(tr.messages[2].streaming);
        assert!(tr.running);
        assert!(!tr.failed);

        // Removing the optimistic bubble leaves the sealed assistant message and placeholder.
        assert!(tr.remove_message_by_id(&steered_id));
        assert!(!tr.remove_message_by_id(&steered_id));
        assert_eq!(tr.messages.len(), 2);

        // Empty streaming placeholder before a steer is dropped rather than left blank.
        let mut tr_empty = TranscriptState::default();
        tr_empty.ensure_streaming_assistant();
        let _ = tr_empty.append_steered_user_message("Check logs".to_string());
        assert_eq!(tr_empty.messages.len(), 2);
        assert_eq!(tr_empty.messages[0].role, MessageRole::User);
        assert_eq!(tr_empty.messages[0].text, "Check logs");
        assert_eq!(tr_empty.messages[1].role, MessageRole::Assistant);
        assert!(tr_empty.messages[1].streaming);
    }

    #[test]
    fn connection_request_update_resume_and_skip_payload() {
        let mut st = AppState::default();
        st.apply_gateway_event(GatewayEventEnvelope {
            event_type: "connection.request".into(),
            session_id: Some("s-conn".into()),
            seq: Some(1),
            execution_generation: None,
            timestamp: None,
            event: GatewayEvent::ConnectionRequest {
                raw: serde_json::json!({
                    "op_id": "op-42",
                    "seq": 1,
                    "deadline_at": 1700000300.0,
                    "targets": [{
                        "name": "linear",
                        "kind": "mcp",
                        "action": "install",
                        "state": "pending",
                        "launch": { "kind": "remote", "target": "https://mcp.linear.app" },
                        "required_env": [{ "name": "LINEAR_KEY", "required": true, "secret": true, "default": "" }]
                    }]
                }),
            },
        });
        let key = SessionKey::new("local", "default", "s-conn");
        assert_eq!(st.session_attention("default", "s-conn"), AttentionLevel::Input);
        let op = st.transcripts[&key].pending_connection.as_ref().unwrap();
        assert_eq!(op.targets.len(), 1);
        assert_eq!(op.targets[0].required_env.len(), 1);
        assert_eq!(
            op.skip_remaining_payload(),
            serde_json::json!({ "targets": [{ "name": "linear", "status": "skipped" }] })
        );

        // Update moves to initiated with connect_url
        st.apply_gateway_event(GatewayEventEnvelope {
            event_type: "connection.update".into(),
            session_id: Some("s-conn".into()),
            seq: Some(2),
            execution_generation: None,
            timestamp: None,
            event: GatewayEvent::ConnectionUpdate {
                raw: serde_json::json!({
                    "op_id": "op-42",
                    "seq": 2,
                    "settled": false,
                    "owner": { "type": "session", "session_id": "s-conn" },
                    "targets": [{
                        "name": "linear",
                        "kind": "mcp",
                        "action": "authorize",
                        "state": "initiated",
                        "connect_url": "https://linear.app/oauth"
                    }]
                }),
            },
        });
        assert_eq!(
            st.transcripts[&key].pending_connection.as_ref().unwrap().targets[0]
                .connect_url
                .as_deref(),
            Some("https://linear.app/oauth")
        );

        // Settlement clears the card and waiting attention
        st.apply_gateway_event(GatewayEventEnvelope {
            event_type: "connection.update".into(),
            session_id: Some("s-conn".into()),
            seq: Some(3),
            execution_generation: None,
            timestamp: None,
            event: GatewayEvent::ConnectionUpdate {
                raw: serde_json::json!({
                    "op_id": "op-42",
                    "seq": 3,
                    "settled": true,
                    "owner": { "type": "session", "session_id": "s-conn" },
                    "targets": [{
                        "name": "linear",
                        "kind": "mcp",
                        "action": "authorize",
                        "state": "connected"
                    }]
                }),
            },
        });
        assert!(st.transcripts[&key].pending_connection.is_none());
        assert_eq!(st.session_attention("default", "s-conn"), AttentionLevel::None);

        // Resume restores open pending_connection
        st.apply_session_resumed(
            "default",
            SessionResumeResult {
                session_id: "s-conn".into(),
                pending_connection: Some(Box::new(serde_json::json!({
                    "op_id": "op-99",
                    "seq": 1,
                    "targets": [{
                        "name": "notion",
                        "kind": "mcp",
                        "action": "connect",
                        "state": "pending"
                    }]
                }))),
                ..Default::default()
            },
        );
        assert_eq!(
            st.transcripts[&key].pending_connection.as_ref().unwrap().op_id,
            "op-99"
        );
        assert_eq!(st.session_attention("default", "s-conn"), AttentionLevel::Input);
    }

    #[test]
    fn bg_process_dismiss_and_clear_persist_across_refreshes_and_prune() {
        use serde_json::json;
        let mut st = AppState::new(UiPreferences::default(), "default".to_string());
        let key = SessionKey::new(st.connection_id.clone(), "default", "s-bg");

        let finished = st.apply_bg_processes(
            "default",
            "s-bg",
            vec![
                json!({ "session_id": "p1", "command": "cargo watch", "status": "running" }),
                json!({ "session_id": "p2", "command": "echo done", "status": "exited", "exit_code": 0 }),
                json!({ "session_id": "p3", "command": "false", "status": "exited", "exit_code": 1 }),
            ],
        );
        assert!(finished.is_empty());
        assert_eq!(st.transcripts[&key].bg_processes.len(), 3);
        assert_eq!(st.session_attention("default", "s-bg"), AttentionLevel::Running);

        // Dismiss one finished row; clear remaining finished rows while running row stays.
        st.dismiss_bg_process(&key, "p2");
        assert_eq!(st.transcripts[&key].bg_processes.len(), 2);
        st.clear_finished_bg_processes(&key);
        assert_eq!(st.transcripts[&key].bg_processes.len(), 1);
        assert_eq!(st.transcripts[&key].bg_processes[0].id, "p1");

        // Re-applying the same server list keeps p2 and p3 hidden.
        st.apply_bg_processes(
            "default",
            "s-bg",
            vec![
                json!({ "session_id": "p1", "command": "cargo watch", "status": "running" }),
                json!({ "session_id": "p2", "command": "echo done", "status": "exited", "exit_code": 0 }),
                json!({ "session_id": "p3", "command": "false", "status": "exited", "exit_code": 1 }),
            ],
        );
        assert_eq!(st.transcripts[&key].bg_processes.len(), 1);
        assert_eq!(st.transcripts[&key].bg_processes[0].id, "p1");

        // Once p2 drops off the server list, its dismissal is pruned.
        let newly = st.apply_bg_processes(
            "default",
            "s-bg",
            vec![json!({ "session_id": "p1", "command": "cargo watch", "status": "exited", "exit_code": 0 })],
        );
        assert_eq!(newly.len(), 1);
        assert_eq!(newly[0].id, "p1");
        assert!(st.transcripts[&key].dismissed_bg_processes.is_empty());

        st.clear_finished_bg_processes(&key);
        assert!(st.transcripts[&key].bg_processes.is_empty());
        assert_eq!(st.session_attention("default", "s-bg"), AttentionLevel::None);
    }

    #[test]
    fn drafts_persistence_round_trips_and_enforces_limits() {
        let dir = std::env::temp_dir().join(format!("tinklight_drafts_test_{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let path = dir.join("drafts.json");

        let mut map = HashMap::new();
        map.insert("s1".to_string(), "hello world".to_string());
        map.insert("empty".to_string(), "   ".to_string());
        map.insert("huge".to_string(), "a".repeat(MAX_DRAFT_BYTES + 100));
        for i in 0..(MAX_PERSISTED_DRAFTS + 15) {
            map.insert(format!("k-{i:03}"), format!("draft {i}"));
        }

        save_drafts_to_path(&path, &map);
        let loaded = load_drafts_from_path(&path);
        let _ = fs::remove_dir_all(&dir);

        assert!(!loaded.contains_key("empty"));
        assert!(!loaded.contains_key("huge"));
        assert_eq!(loaded.len(), MAX_PERSISTED_DRAFTS);
        assert!(loaded.contains_key("s1") || loaded.values().any(|v| v == "draft 0"));
    }

    #[test]
    fn effective_approval_mode_prefers_yolo_then_profile_then_config() {
        let mut st = AppState::new(UiPreferences::default(), "default".to_string());
        assert_eq!(st.effective_approval_mode(), "manual");
        st.config_data = Some(serde_json::json!({ "approvals": { "mode": "smart" } }));
        assert_eq!(st.effective_approval_mode(), "smart");
        st.approval_mode_by_profile
            .insert(st.active_profile.clone(), "manual".to_string());
        assert_eq!(st.effective_approval_mode(), "manual");
        if let Some(key) = st.active_key().cloned() {
            st.transcripts.entry(key).or_default().yolo_enabled = true;
            assert_eq!(st.effective_approval_mode(), "off");
        }
    }

    #[test]
    fn time_of_day_greeting_covers_all_hours() {
        assert_eq!(time_of_day_greeting(0), "Good morning");
        assert_eq!(time_of_day_greeting(11), "Good morning");
        assert_eq!(time_of_day_greeting(12), "Good afternoon");
        assert_eq!(time_of_day_greeting(16), "Good afternoon");
        assert_eq!(time_of_day_greeting(17), "Good evening");
        assert_eq!(time_of_day_greeting(23), "Good evening");
    }
}
