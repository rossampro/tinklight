pub mod fonts;
pub mod metrics;
pub mod palette;
pub mod wallpaper;

pub use fonts::register_bundled_fonts;
pub use metrics::{
    AGENT_COLLAPSE_GUTTER, AGENT_TILE_SIZE, FONT_BODY, FONT_DISPLAY, FONT_MONO,
    GLOBAL_NAV_COLLAPSED_WIDTH, GLOBAL_NAV_WIDTH, INDENT_GUIDE_X, MACHINE_RADIUS, SIDEBAR_WIDTH,
    SidebarStyle, TABS_HEIGHT, TITLE_ALIGN_X, TITLEBAR_HEIGHT, TYPE_BODY, TYPE_COMPACT,
    TYPE_COMPOSER, TYPE_DISPLAY_LG, TYPE_DISPLAY_SM, TYPE_DISPLAY_XL, TYPE_KEYCAP, TYPE_META,
    ui_px,
};
pub use palette::{
    PortalAccent, PortalPalette, ThemeMode, color_mix, contrast_ratio, from_rgb24, parse_hex,
    relative_luminance, to_hsla, with_alpha,
};
pub use wallpaper::{
    ExtractedTheme, WallpaperBlur, WallpaperPreset, WallpaperScope, WallpaperSource,
    extract_theme_from_bytes, prepare_wallpaper_image,
};
