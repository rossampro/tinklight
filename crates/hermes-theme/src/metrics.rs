use serde::{Deserialize, Serialize};

/// Sidebar density modes matching `DESIGN.md` (`cards`, `slim`, `rows`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SidebarStyle {
    #[default]
    Cards,
    Slim,
    Rows,
}

impl SidebarStyle {
    pub const ALL: &'static [SidebarStyle] = &[Self::Cards, Self::Slim, Self::Rows];

    pub fn label(self) -> &'static str {
        match self {
            Self::Cards => "Default (cards)",
            Self::Slim => "Compact (slim)",
            Self::Rows => "Extra compact (rows)",
        }
    }

    pub fn machine_header_height(self) -> f32 {
        match self {
            Self::Cards => 38.0,
            Self::Slim => 32.0,
            Self::Rows => 28.0,
        }
    }

    pub fn agent_row_height(self) -> f32 {
        match self {
            Self::Cards => 54.0,
            Self::Slim => 40.0,
            Self::Rows => 30.0,
        }
    }

    pub fn session_row_height(self) -> f32 {
        match self {
            Self::Cards => 36.0,
            Self::Slim => 31.0,
            Self::Rows => 28.0,
        }
    }

    pub fn show_inline_count(self) -> bool {
        !matches!(self, Self::Cards)
    }
}

pub const GLOBAL_NAV_WIDTH: f32 = 160.0;
pub const GLOBAL_NAV_COLLAPSED_WIDTH: f32 = 54.0;
pub const TITLEBAR_HEIGHT: f32 = 42.0;
pub const SIDEBAR_WIDTH: f32 = 304.0;
pub const TABS_HEIGHT: f32 = 34.0;
pub const MACHINE_RADIUS: f32 = 14.0;
pub const AGENT_TILE_SIZE: f32 = 32.0;
pub const AGENT_COLLAPSE_GUTTER: f32 = 16.0;
pub const INDENT_GUIDE_X: f32 = 28.0;
pub const TITLE_ALIGN_X: f32 = 42.0;

// Type scale from apps/desktop/src/app/redesign/tokens/type.css
pub const TYPE_DISPLAY_XL: f32 = 40.0;
pub const TYPE_DISPLAY_LG: f32 = 30.0;
pub const TYPE_DISPLAY_SM: f32 = 20.0;
pub const TYPE_BODY: f32 = 14.0;
pub const TYPE_COMPOSER: f32 = 15.0;
pub const TYPE_COMPACT: f32 = 13.0;
pub const TYPE_META: f32 = 12.0;
pub const TYPE_KEYCAP: f32 = 11.0;

pub const FONT_DISPLAY: &str = "Oswald";
pub const FONT_BODY: &str = "Mona Sans";
pub const FONT_MONO: &str = "Cascadia Mono";

/// Convert a nominal 16px-base UI font size into GPUI `Rems` so it scales
/// dynamically with `window.set_rem_size(px(16.0 * ui_text_scale))`.
#[inline]
pub fn ui_px(size_px: f32) -> gpui::Rems {
    gpui::rems(size_px / 16.0)
}
