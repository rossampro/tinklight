pub mod app_view;
pub mod bot_mentions;
pub mod bot_pages;
pub mod bridge;
pub mod capabilities_page;
pub mod chat_views;
pub mod connections_page;
pub mod kanban_page;
pub mod library_page;
pub mod local_models_page;
pub mod ops_page;
pub mod overlays;
pub mod overview_pane;
pub mod pages;
pub mod preview_vault;
pub mod primitives;
pub mod right_sidebar;
pub mod session_refs;
pub mod settings_extra;
pub mod shell_nav;
pub mod shell_sidebar;
pub mod shell_statusbar;
pub mod shell_titlebar;
pub mod state;
pub mod tool_display;
pub mod usage_page;
pub mod voice_page;

pub use app_view::HermesAppView;
pub use bridge::{AppCommand, GatewayUiUpdate, PendingAttachment};
pub use state::{
    ActiveOverlay, ActivePage, AppState, AttentionLevel, CapabilitiesTab, ChatMessage,
    ConnectionBanner, MessageRole, OverviewItemFilter, ProviderUsageCard, ProviderUsageStatus,
    RightPaneTab, SessionKey, SessionTab, SettingsTab, UiPreferences, UsageWindowRow,
    compute_attention,
};
