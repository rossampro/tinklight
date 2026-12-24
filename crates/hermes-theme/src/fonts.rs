use std::borrow::Cow;

use gpui::TextSystem;

/// Embedded OFL-licensed TTF fonts (never pass `.woff2` to DirectWrite).
pub const OSWALD_TTF: &[u8] = include_bytes!("../../../../desktop/src/fonts/Oswald.ttf");
pub const MONA_SANS_TTF: &[u8] = include_bytes!("../../../../desktop/src/fonts/MonaSans.ttf");
pub const NOTO_SANS_THAI_TTF: &[u8] =
    include_bytes!("../../../../desktop/src/fonts/NotoSansThai.ttf");

/// Register all bundled Portal fonts into GPUI's text system once at startup.
pub fn register_bundled_fonts(text_system: &TextSystem) -> gpui::Result<()> {
    text_system.add_fonts(vec![
        Cow::Borrowed(OSWALD_TTF),
        Cow::Borrowed(MONA_SANS_TTF),
        Cow::Borrowed(NOTO_SANS_THAI_TTF),
    ])
}
