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
    pub assistant_bubble: Rgba,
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
                    assistant_bubble: with_alpha(color_mix(base_ink, 0.05, stage), 0.42),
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
                    assistant_bubble: with_alpha(rgb(0xffffff), 0.52),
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

    /// Re-tint the surface ladder and brand accent from an extracted wallpaper theme,
    /// clamping lightness so `text_on_brand` and `text_brand` always meet WCAG AA (>= 4.5).
    pub fn apply_image_theme(&mut self, surface_tint: Rgba, accent_raw: Rgba) {
        let pure_white = rgb(0xffffff);
        let black = rgb(0x000000);
        let navy = rgb(0x0b0b24);
        let white_ink = rgb(0xf2f2f2);
        let (th, ts, _tl) = rgb_to_hsl(surface_tint);
        let muted_tint = hsl_to_rgb(th, ts.clamp(0.18, 0.58), 0.36);

        match self.mode {
            ThemeMode::Dark => {
                let base_ink = rgb(0xf2f2f2);
                let ground = hsl_to_rgb(th, ts.clamp(0.16, 0.42), 0.08);
                let canvas = color_mix(
                    pure_white,
                    0.02,
                    color_mix(black, 0.88, color_mix(muted_tint, 0.28, ground)),
                );
                let sidebar = color_mix(
                    pure_white,
                    0.02,
                    color_mix(black, 0.80, color_mix(muted_tint, 0.32, canvas)),
                );
                let stage = color_mix(
                    pure_white,
                    0.05,
                    color_mix(black, 0.80, color_mix(muted_tint, 0.36, canvas)),
                );
                let composer_fill = color_mix(
                    pure_white,
                    0.08,
                    color_mix(muted_tint, 0.14, color_mix(black, 0.78, stage)),
                );
                self.canvas = canvas;
                self.sidebar = sidebar;
                self.stage = stage;
                self.elevated = color_mix(muted_tint, 0.18, rgb(0x0d0d1a));
                self.floating = color_mix(muted_tint, 0.20, rgb(0x1f1f2c));
                self.composer_fill = composer_fill;
                self.user_bubble = color_mix(base_ink, 0.08, stage);
                self.assistant_bubble = with_alpha(color_mix(base_ink, 0.05, stage), 0.42);
                self.code_bg = color_mix(black, 0.45, canvas);
                self.composer_cta_ink = composer_fill;
            }
            ThemeMode::Light => {
                let soft_tint = hsl_to_rgb(th, ts.clamp(0.08, 0.28), 0.94);
                let canvas = color_mix(soft_tint, 0.45, rgb(0xf2f2f4));
                let sidebar = color_mix(soft_tint, 0.35, rgb(0xf9f9fb));
                let stage = color_mix(soft_tint, 0.22, rgb(0xffffff));
                self.canvas = canvas;
                self.sidebar = sidebar;
                self.stage = stage;
                self.elevated = color_mix(soft_tint, 0.20, rgb(0xffffff));
                self.floating = color_mix(soft_tint, 0.16, rgb(0xffffff));
                self.composer_fill = color_mix(soft_tint, 0.20, rgb(0xffffff));
                self.user_bubble = color_mix(muted_tint, 0.08, rgb(0xededf2));
                self.assistant_bubble = with_alpha(color_mix(soft_tint, 0.14, rgb(0xffffff)), 0.52);
                self.code_bg = color_mix(muted_tint, 0.06, rgb(0xf2f2f6));
            }
        }

        // Choose WCAG AA-compliant surface_brand + text_on_brand.
        let (ah, asat, al) = rgb_to_hsl(accent_raw);
        let sat = asat.clamp(0.35, 0.88);
        let mut brand_fill = hsl_to_rgb(ah, sat, al.clamp(0.30, 0.72));
        let on_light = contrast_ratio(white_ink, brand_fill);
        let on_dark = contrast_ratio(navy, brand_fill);
        let on_brand = if on_light >= on_dark { white_ink } else { navy };
        let mut fill_l = al.clamp(0.30, 0.72);
        for _ in 0..24 {
            if contrast_ratio(on_brand, brand_fill) >= 4.5 {
                break;
            }
            fill_l = if on_brand == white_ink {
                (fill_l - 0.03).max(0.12)
            } else {
                (fill_l + 0.03).min(0.88)
            };
            brand_fill = hsl_to_rgb(ah, sat, fill_l);
        }

        // Choose WCAG AA-compliant text_brand against both stage and surface_brand_selected.
        let selected_alpha = if self.mode == ThemeMode::Dark { 0.24 } else { 0.14 };
        let selected_bg = color_mix(brand_fill, selected_alpha, self.stage);
        let mut brand_ink = match self.mode {
            ThemeMode::Dark => hsl_to_rgb(ah, sat.min(0.82), al.max(0.66)),
            ThemeMode::Light => hsl_to_rgb(ah, sat.min(0.85), al.min(0.38)),
        };
        let mut ink_l = match self.mode {
            ThemeMode::Dark => al.max(0.66),
            ThemeMode::Light => al.min(0.38),
        };
        for _ in 0..24 {
            if contrast_ratio(brand_ink, self.stage) >= 4.5
                && contrast_ratio(brand_ink, selected_bg) >= 4.5
            {
                break;
            }
            ink_l = match self.mode {
                ThemeMode::Dark => (ink_l + 0.03).min(0.95),
                ThemeMode::Light => (ink_l - 0.03).max(0.08),
            };
            brand_ink = hsl_to_rgb(ah, sat.min(0.85), ink_l);
        }

        let base_ink = match self.mode {
            ThemeMode::Dark => rgb(0xf2f2f2),
            ThemeMode::Light => rgb(0x0b0b24),
        };
        self.surface_brand = brand_fill;
        self.surface_brand_hover = color_mix(brand_fill, 0.86, base_ink);
        self.surface_brand_selected = with_alpha(brand_fill, selected_alpha);
        self.text_on_brand = on_brand;
        self.text_brand = brand_ink;
        self.stroke_brand = with_alpha(brand_ink, 0.52);
    }

    /// Soften chrome alphas when a wallpaper is active so the background peeks subtly through.
    /// Surfaces derived from `base_ink` (`surface_machine`, `surface_machine_header`) are first
    /// re-anchored onto `self.stage` so raising their alpha never turns them into white/black slabs.
    pub fn apply_wallpaper_translucency(&mut self, full_window: bool) {
        match self.mode {
            ThemeMode::Dark => {
                let base_ink = rgb(0xf2f2f2);
                let machine_fill = color_mix(base_ink, 0.05, self.stage);
                let machine_hdr = color_mix(base_ink, 0.08, self.stage);
                self.surface_machine = with_alpha(machine_fill, 0.78);
                self.surface_machine_header = with_alpha(machine_hdr, 0.84);
                self.composer_fill = with_alpha(self.composer_fill, 0.84);
                self.user_bubble = with_alpha(self.user_bubble, 0.80);
                self.assistant_bubble = with_alpha(color_mix(base_ink, 0.04, self.stage), 0.38);
                self.elevated = with_alpha(self.elevated, 0.86);
                self.text_secondary = with_alpha(base_ink, 0.82);
                self.text_tertiary = with_alpha(base_ink, 0.72);
                self.text_quaternary = with_alpha(base_ink, 0.66);
                if full_window {
                    self.canvas = with_alpha(self.canvas, 0.84);
                    self.sidebar = with_alpha(self.sidebar, 0.78);
                }
            }
            ThemeMode::Light => {
                let base_ink = rgb(0x0b0b24);
                let machine_fill = color_mix(base_ink, 0.04, self.stage);
                let machine_hdr = color_mix(base_ink, 0.06, self.stage);
                self.surface_machine = with_alpha(machine_fill, 0.84);
                self.surface_machine_header = with_alpha(machine_hdr, 0.88);
                self.composer_fill = with_alpha(self.composer_fill, 0.90);
                self.user_bubble = with_alpha(self.user_bubble, 0.84);
                self.assistant_bubble = with_alpha(rgb(0xffffff), 0.48);
                self.elevated = with_alpha(self.elevated, 0.90);
                self.text_secondary = with_alpha(base_ink, 0.84);
                self.text_tertiary = with_alpha(base_ink, 0.76);
                self.text_quaternary = with_alpha(base_ink, 0.68);
                if full_window {
                    self.canvas = with_alpha(self.canvas, 0.88);
                    self.sidebar = with_alpha(self.sidebar, 0.84);
                }
            }
        }
    }
}

pub fn from_rgb24(hex: u32) -> Rgba {
    rgb(hex & 0x00ff_ffff)
}

/// Convert RGB (`0.0..=1.0`) to HSL (`h: 0.0..360.0, s: 0.0..=1.0, l: 0.0..=1.0`).
pub(crate) fn rgb_to_hsl(c: Rgba) -> (f32, f32, f32) {
    let r = c.color.red.clamp(0.0, 1.0);
    let g = c.color.green.clamp(0.0, 1.0);
    let b = c.color.blue.clamp(0.0, 1.0);
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let d = max - min;
    let l = (max + min) * 0.5;
    if d <= 1e-6 {
        return (0.0, 0.0, l);
    }
    let s = if l > 0.5 {
        d / (2.0 - max - min)
    } else {
        d / (max + min)
    };
    let h = if (max - r).abs() <= 1e-6 {
        60.0 * (((g - b) / d).rem_euclid(6.0))
    } else if (max - g).abs() <= 1e-6 {
        60.0 * (((b - r) / d) + 2.0)
    } else {
        60.0 * (((r - g) / d) + 4.0)
    };
    (h, s.clamp(0.0, 1.0), l.clamp(0.0, 1.0))
}

/// Convert HSL (`h: 0.0..360.0, s: 0.0..=1.0, l: 0.0..=1.0`) to opaque RGB.
pub(crate) fn hsl_to_rgb(h: f32, s: f32, l: f32) -> Rgba {
    let h = h.rem_euclid(360.0);
    let s = s.clamp(0.0, 1.0);
    let l = l.clamp(0.0, 1.0);
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = c * (1.0 - (((h / 60.0).rem_euclid(2.0)) - 1.0).abs());
    let m = l - c * 0.5;
    let (r1, g1, b1) = match (h / 60.0).floor() as i32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    Rgba::new(r1 + m, g1 + m, b1 + m, 1.0)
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

    #[test]
    fn apply_image_theme_keeps_wcag_aa_contrast_across_extremes() {
        let extremes = [
            (0x0b0b24, 0xf2f200), // neon yellow
            (0x101820, 0x050814), // very dark navy
            (0x2a0826, 0xff5fa2), // hot pink
            (0xedf4f8, 0x8ff7ff), // pale cyan
            (0x808080, 0x9a9a9a), // pure grey
        ];
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            for (tint, accent) in extremes {
                let mut p = PortalPalette::build(mode, PortalAccent::Blue);
                p.apply_image_theme(from_rgb24(tint), from_rgb24(accent));
                let on_brand = contrast_ratio(p.text_on_brand, p.surface_brand);
                let brand_ink = contrast_ratio(p.text_brand, p.stage);
                assert!(
                    on_brand >= 4.5,
                    "{mode:?} tint={tint:#x} accent={accent:#x} on_brand {on_brand:.2} < 4.5"
                );
                assert!(
                    brand_ink >= 4.5,
                    "{mode:?} tint={tint:#x} accent={accent:#x} brand_ink {brand_ink:.2} < 4.5"
                );
            }
        }
    }

    fn composite_over(fg: Rgba, bg: Rgba) -> Rgba {
        let a = fg.alpha.clamp(0.0, 1.0);
        Rgba::new(
            fg.color.red * a + bg.color.red * (1.0 - a),
            fg.color.green * a + bg.color.green * (1.0 - a),
            fg.color.blue * a + bg.color.blue * (1.0 - a),
            1.0,
        )
    }

    #[test]
    fn all_presets_maintain_surface_contrast_with_translucency() {
        for preset in crate::wallpaper::WallpaperPreset::ALL {
            let theme = crate::wallpaper::extract_theme_from_bytes(preset.image_bytes())
                .unwrap_or_else(|| panic!("{} theme extraction failed", preset.id()));
            let accent = theme.accents[0];
            for mode in [ThemeMode::Dark, ThemeMode::Light] {
                for full_window in [false, true] {
                    let mut p = PortalPalette::build(mode, PortalAccent::Blue);
                    p.apply_image_theme(from_rgb24(theme.surface_tint), from_rgb24(accent));
                    p.apply_wallpaper_translucency(full_window);

                    let stage = p.stage;
                    let machine = composite_over(p.surface_machine, stage);
                    let machine_hdr = composite_over(p.surface_machine_header, stage);
                    let composer = composite_over(p.composer_fill, stage);
                    let bubble = composite_over(p.user_bubble, stage);
                    let elevated = composite_over(p.elevated, stage);
                    let sidebar = composite_over(p.sidebar, p.canvas);
                    let selected_bg = composite_over(p.surface_brand_selected, stage);

                    for (name, surf) in [
                        ("stage", stage),
                        ("surface_machine", machine),
                        ("surface_machine_header", machine_hdr),
                        ("composer_fill", composer),
                        ("user_bubble", bubble),
                        ("elevated", elevated),
                        ("sidebar", sidebar),
                    ] {
                        let c = contrast_ratio(composite_over(p.text_primary, surf), surf);
                        assert!(
                            c >= 7.0,
                            "{} {mode:?} full={full_window} {name} text_primary contrast {c:.2} < 7.0",
                            preset.id()
                        );
                    }
                    for (name, surf) in [
                        ("stage", stage),
                        ("surface_machine", machine),
                        ("composer_fill", composer),
                    ] {
                        let c = contrast_ratio(composite_over(p.text_secondary, surf), surf);
                        assert!(
                            c >= 4.5,
                            "{} {mode:?} full={full_window} {name} text_secondary contrast {c:.2} < 4.5",
                            preset.id()
                        );
                    }
                    assert!(
                        contrast_ratio(p.text_brand, stage) >= 4.5,
                        "{} {mode:?} full={full_window} text_brand vs stage < 4.5",
                        preset.id()
                    );
                    assert!(
                        contrast_ratio(p.text_brand, selected_bg) >= 4.5,
                        "{} {mode:?} full={full_window} text_brand vs selected < 4.5",
                        preset.id()
                    );
                    assert!(
                        contrast_ratio(p.text_on_brand, p.surface_brand) >= 4.5,
                        "{} {mode:?} full={full_window} text_on_brand vs surface_brand < 4.5",
                        preset.id()
                    );
                }
            }
        }
    }
}
