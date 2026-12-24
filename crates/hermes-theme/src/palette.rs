use gpui::{Hsla, Rgba, rgb, rgb_to_hsla, rgba};
use serde::{Deserialize, Serialize};

/// Exact CSS `color-mix(in srgb, c1 weight%, c2)` helper.
pub fn color_mix(c1: Rgba, weight1: f32, c2: Rgba) -> Rgba {
    let w1 = weight1.clamp(0.0, 1.0);
    let w2 = 1.0 - w1;
    let a = c1.alpha * w1 + c2.alpha * w2;
    if a <= 1e-6 {
        return Rgba::new(0.0, 0.0, 0.0, 0.0);
    }
    Rgba::new(
        (c1.color.red * c1.alpha * w1 + c2.color.red * c2.alpha * w2) / a,
        (c1.color.green * c1.alpha * w1 + c2.color.green * c2.alpha * w2) / a,
        (c1.color.blue * c1.alpha * w1 + c2.color.blue * c2.alpha * w2) / a,
        a,
    )
}

pub fn with_alpha(c: Rgba, alpha: f32) -> Rgba {
    Rgba::new(c.color.red, c.color.green, c.color.blue, alpha.clamp(0.0, 1.0))
}

pub fn to_hsla(c: Rgba) -> Hsla {
    rgb_to_hsla(c)
}

/// Relative luminance per WCAG 2.1 (sRGB linearized).
pub fn relative_luminance(c: Rgba) -> f32 {
    fn lin(ch: f32) -> f32 {
        let ch = ch.clamp(0.0, 1.0);
        if ch <= 0.04045 {
            ch / 12.92
        } else {
            ((ch + 0.055) / 1.055).powf(2.4)
        }
    }
    0.2126 * lin(c.color.red) + 0.7152 * lin(c.color.green) + 0.0722 * lin(c.color.blue)
}

/// WCAG 2.1 contrast ratio between two opaque colors (1.0 ..= 21.0).
pub fn contrast_ratio(fg: Rgba, bg: Rgba) -> f32 {
    let l1 = relative_luminance(fg);
    let l2 = relative_luminance(bg);
    let (hi, lo) = if l1 > l2 { (l1, l2) } else { (l2, l1) };
    (hi + 0.05) / (lo + 0.05)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThemeMode {
    #[default]
    Dark,
    Light,
}

impl ThemeMode {
    pub fn toggled(self) -> Self {
        match self {
            Self::Dark => Self::Light,
            Self::Light => Self::Dark,
        }
    }
}

/// The 8 Portal accents from `apps/desktop/src/app/redesign/tokens/raw.css`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PortalAccent {
    #[default]
    Blue,
    Violet,
    Pink,
    Red,
    Orange,
    Yellow,
    Green,
    Cyan,
}

impl PortalAccent {
    pub const ALL: &'static [PortalAccent] = &[
        Self::Blue,
        Self::Violet,
        Self::Pink,
        Self::Red,
        Self::Orange,
        Self::Yellow,
        Self::Green,
        Self::Cyan,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Blue => "Blue",
            Self::Violet => "Violet",
            Self::Pink => "Pink",
            Self::Red => "Red",
            Self::Orange => "Orange",
            Self::Yellow => "Yellow",
            Self::Green => "Green",
            Self::Cyan => "Cyan",
        }
    }

    /// `(fill, on_brand, ink_light, ink_dark)` matching `raw.css`.
    pub fn tokens(self) -> (Rgba, Rgba, Rgba, Rgba) {
        let white = rgb(0xf2f2f2);
        let navy = rgb(0x0b0b24);
        match self {
            Self::Blue => (rgb(0x0000f2), white, rgb(0x0000f2), rgb(0x8585ff)),
            Self::Violet => (rgb(0x6d28d9), white, rgb(0x6d28d9), rgb(0xb79cff)),
            Self::Pink => (rgb(0xb0124f), white, rgb(0xb0124f), rgb(0xff80b0)),
            Self::Red => (rgb(0xc40d0d), white, rgb(0xb00c0c), rgb(0xff8080)),
            Self::Orange => (rgb(0xa33f00), white, rgb(0xa33f00), rgb(0xff9a52)),
            Self::Yellow => (rgb(0xf2f200), navy, rgb(0x666000), rgb(0xf2f200)),
            Self::Green => (rgb(0x00f279), navy, rgb(0x086b36), rgb(0x3fd68a)),
            Self::Cyan => (rgb(0x00f2f2), navy, rgb(0x00696b), rgb(0x00f2f2)),
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct PortalPalette {
    pub mode: ThemeMode,
    pub accent: PortalAccent,

    // Surfaces
    pub canvas: Rgba,
    pub sidebar: Rgba,
    pub stage: Rgba,
    pub elevated: Rgba,
    pub floating: Rgba,
    pub composer_fill: Rgba,
    pub surface_hover: Rgba,
    pub surface_selected: Rgba,
    pub surface_machine: Rgba,
    pub surface_machine_header: Rgba,
    pub surface_keycap: Rgba,
    pub surface_brand: Rgba,
    pub surface_brand_hover: Rgba,
    pub surface_brand_selected: Rgba,
    pub composer_cta_fill: Rgba,
    pub composer_cta_ink: Rgba,
    pub backdrop: Rgba,
    pub user_bubble: Rgba,
    pub code_bg: Rgba,

    // Text ladder
    pub text_primary: Rgba,
    pub text_secondary: Rgba,
    pub text_tertiary: Rgba,
    pub text_quaternary: Rgba,
    pub text_on_brand: Rgba,
    pub text_brand: Rgba,
    pub text_danger: Rgba,

    // Strokes
    pub stroke_hairline: Rgba,
    pub stroke_divider: Rgba,
    pub stroke_control: Rgba,
    pub stroke_field: Rgba,
    pub stroke_floating: Rgba,
    pub stroke_keycap: Rgba,
    pub stroke_brand: Rgba,
    pub indent_guide: Rgba,

    // Semantic / Status
    pub status_online: Rgba,
    pub status_pending: Rgba,
    pub status_attention: Rgba,
    pub status_error: Rgba,
    pub badge_green_fill: Rgba,
    pub badge_green_ink: Rgba,
    pub badge_red_fill: Rgba,
    pub badge_red_ink: Rgba,
    pub badge_amber_fill: Rgba,
    pub badge_amber_ink: Rgba,
    pub badge_neutral_fill: Rgba,
    pub badge_neutral_ink: Rgba,
    pub danger_fill: Rgba,
    pub danger_tint: Rgba,
}

impl PortalPalette {
    pub fn build(mode: ThemeMode, accent: PortalAccent) -> Self {
        let (brand_fill, on_brand, brand_ink_light, brand_ink_dark) = accent.tokens();
        let pure_white = rgb(0xffffff);
        let black = rgb(0x000000);
        let navy = rgb(0x0b0b24);
        let blue_tint = rgb(0x0000f2);

        match mode {
            ThemeMode::Dark => {
                // Exact 3-column HADESK-861 "After B" ladder from color.css.
                let base_ink = rgb(0xf2f2f2);
                let canvas = color_mix(
                    pure_white,
                    0.02,
                    color_mix(black, 0.94, color_mix(blue_tint, 0.20, navy)),
                );
                let sidebar = color_mix(
                    pure_white,
                    0.02,
                    color_mix(black, 0.85, color_mix(blue_tint, 0.30, canvas)),
                );
                let stage = color_mix(
                    pure_white,
                    0.05,
                    color_mix(black, 0.85, color_mix(blue_tint, 0.35, canvas)),
                );
                let composer_fill = color_mix(
                    pure_white,
                    0.08,
                    color_mix(blue_tint, 0.10, color_mix(black, 0.80, stage)),
                );
                let elevated = rgb(0x0d0d1e);
                let floating = rgb(0x202033);
                let status_online = with_alpha(rgb(0x00f279), 0.72);
                let status_pending = rgb(0xf27900);
                let status_attention = rgb(0xf2c230);
                let status_error = rgb(0xff7373);
                let danger_fill = rgb(0xa22a20);

                Self {
                    mode,
                    accent,
                    canvas,
                    sidebar,
                    stage,
                    elevated,
                    floating,
                    composer_fill,
                    surface_hover: with_alpha(base_ink, 0.05),
                    surface_selected: with_alpha(base_ink, 0.10),
                    surface_machine: with_alpha(base_ink, 0.05),
                    surface_machine_header: with_alpha(base_ink, 0.07),
                    surface_keycap: with_alpha(base_ink, 0.04),
                    surface_brand: brand_fill,
                    surface_brand_hover: color_mix(brand_fill, 0.86, base_ink),
                    surface_brand_selected: with_alpha(brand_fill, 0.25),
                    composer_cta_fill: with_alpha(base_ink, 0.90),
                    composer_cta_ink: composer_fill,
                    backdrop: rgba(0x0000008c),
                    user_bubble: color_mix(base_ink, 0.07, stage),
                    code_bg: rgb(0x070714),
                    text_primary: base_ink,
                    text_secondary: with_alpha(base_ink, 0.74),
                    text_tertiary: with_alpha(base_ink, 0.64),
                    text_quaternary: with_alpha(base_ink, 0.60),
                    text_on_brand: on_brand,
                    text_brand: brand_ink_dark,
                    text_danger: rgb(0xff7373),
                    stroke_hairline: with_alpha(base_ink, 0.08),
                    stroke_divider: with_alpha(base_ink, 0.10),
                    stroke_control: with_alpha(base_ink, 0.18),
                    stroke_field: with_alpha(base_ink, 0.24),
                    stroke_floating: with_alpha(base_ink, 0.14),
                    stroke_keycap: with_alpha(base_ink, 0.14),
                    stroke_brand: with_alpha(brand_ink_dark, 0.50),
                    indent_guide: with_alpha(base_ink, 0.20),
                    status_online,
                    status_pending,
                    status_attention,
                    status_error,
                    badge_green_fill: rgb(0x007a3d),
                    badge_green_ink: rgb(0xffffff),
                    badge_red_fill: rgb(0xb42318),
                    badge_red_ink: rgb(0xffffff),
                    badge_amber_fill: rgb(0xf2c230),
                    badge_amber_ink: rgb(0x3a2600),
                    badge_neutral_fill: rgb(0x2b2b3d),
                    badge_neutral_ink: rgb(0xe8e8f0),
                    danger_fill,
                    danger_tint: with_alpha(danger_fill, 0.14),
                }
            }
            ThemeMode::Light => {
                let base_ink = rgb(0x0b0b24);
                let canvas = rgb(0xf2f2f2);
                let sidebar = rgb(0xfafafa);
                let stage = rgb(0xffffff);
                let elevated = rgb(0xffffff);
                let floating = rgb(0xffffff);
                let composer_fill = rgb(0xffffff);
                let danger_fill = rgb(0xa22a20);

                Self {
                    mode,
                    accent,
                    canvas,
                    sidebar,
                    stage,
                    elevated,
                    floating,
                    composer_fill,
                    surface_hover: with_alpha(base_ink, 0.05),
                    surface_selected: with_alpha(base_ink, 0.09),
                    surface_machine: with_alpha(base_ink, 0.04),
                    surface_machine_header: with_alpha(base_ink, 0.06),
                    surface_keycap: with_alpha(base_ink, 0.04),
                    surface_brand: brand_fill,
                    surface_brand_hover: color_mix(brand_fill, 0.86, base_ink),
                    surface_brand_selected: with_alpha(brand_fill, 0.12),
                    composer_cta_fill: with_alpha(base_ink, 0.90),
                    composer_cta_ink: pure_white,
                    backdrop: rgba(0x0b0b2455),
                    user_bubble: rgb(0xededf5),
                    code_bg: rgb(0xf3f3f8),
                    text_primary: base_ink,
                    text_secondary: with_alpha(base_ink, 0.80),
                    text_tertiary: with_alpha(base_ink, 0.72),
                    text_quaternary: with_alpha(base_ink, 0.64),
                    text_on_brand: on_brand,
                    text_brand: brand_ink_light,
                    text_danger: rgb(0xb00c0c),
                    stroke_hairline: with_alpha(base_ink, 0.10),
                    stroke_divider: with_alpha(base_ink, 0.12),
                    stroke_control: with_alpha(base_ink, 0.20),
                    stroke_field: with_alpha(base_ink, 0.26),
                    stroke_floating: with_alpha(base_ink, 0.14),
                    stroke_keycap: with_alpha(base_ink, 0.14),
                    stroke_brand: with_alpha(brand_ink_light, 0.50),
                    indent_guide: with_alpha(base_ink, 0.18),
                    status_online: rgb(0x0f6d4a),
                    status_pending: rgb(0xa33f00),
                    status_attention: rgb(0x8a4b00),
                    status_error: rgb(0xb00c0c),
                    badge_green_fill: rgb(0xe6f4ec),
                    badge_green_ink: rgb(0x006230),
                    badge_red_fill: rgb(0xfdecec),
                    badge_red_ink: rgb(0x9a1c12),
                    badge_amber_fill: rgb(0xfff4e0),
                    badge_amber_ink: rgb(0x7a4200),
                    badge_neutral_fill: rgb(0xececef),
                    badge_neutral_ink: rgb(0x3f3f46),
                    danger_fill,
                    danger_tint: with_alpha(danger_fill, 0.10),
                }
            }
        }
    }

    /// Apply optional skin overrides from `gateway.ready` without dropping contrast guarantees.
    pub fn apply_skin_json(&mut self, skin: &serde_json::Value) {
        let Some(colors) = skin.get("colors").and_then(|c| c.as_object()) else {
            return;
        };
        if let Some(hex) = colors.get("accent").and_then(|v| v.as_str()).and_then(parse_hex) {
            if contrast_ratio(self.text_on_brand, hex) >= 4.5 {
                self.surface_brand = hex;
            }
            if contrast_ratio(hex, self.stage) >= 4.5 {
                self.text_brand = hex;
            }
        }
    }
}

pub fn parse_hex(s: &str) -> Option<Rgba> {
    let hex = s.trim().trim_start_matches('#');
    if hex.len() != 6 {
        return None;
    }
    let v = u32::from_str_radix(hex, 16).ok()?;
    Some(rgb(v))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn color_mix_matches_portal_dark_rungs() {
        let p = PortalPalette::build(ThemeMode::Dark, PortalAccent::Blue);
        // Dark sidebar/stage should land in deep navy near #0A0A17 and #0D0D1C.
        assert!(p.sidebar.color.blue > p.sidebar.color.red);
        assert!(p.stage.color.blue > p.sidebar.color.blue);
        assert_eq!(p.elevated, rgb(0x0d0d1e));
    }

    #[test]
    fn all_accents_meet_wcag_aa_contrast() {
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            for &accent in PortalAccent::ALL {
                let p = PortalPalette::build(mode, accent);
                let on_brand_ratio = contrast_ratio(p.text_on_brand, p.surface_brand);
                assert!(
                    on_brand_ratio >= 4.5,
                    "{mode:?} {accent:?} on_brand contrast {on_brand_ratio:.2} < 4.5"
                );
                let brand_ink_ratio = contrast_ratio(p.text_brand, p.stage);
                assert!(
                    brand_ink_ratio >= 4.5,
                    "{mode:?} {accent:?} text_brand contrast {brand_ink_ratio:.2} < 4.5"
                );
            }
        }
    }
}
