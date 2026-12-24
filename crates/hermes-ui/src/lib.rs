pub mod app_view;
pub mod bot_pages;
pub mod bridge;
pub mod chat_views;
pub mod overlays;
pub mod overview_pane;
pub mod pages;
pub mod primitives;
pub mod right_sidebar;
pub mod shell_nav;
pub mod shell_sidebar;
pub mod shell_statusbar;
pub mod shell_titlebar;
pub mod state;

pub use app_view::HermesAppView;
pub use bridge::{AppCommand, GatewayUiUpdate, PendingAttachment};
pub use state::{
    ActiveOverlay, ActivePage, AppState, AttentionLevel, ChatMessage, ConnectionBanner,
    MessageRole, OverviewItemFilter, RightPaneTab, SessionKey, SessionTab, UiPreferences,
    compute_attention,
};
