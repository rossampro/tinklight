//! Bundled chat/window wallpaper presets, soft blur preprocessing, and dominant-color theme extraction.

use std::io::Cursor;

use gpui::{ImageFormat, Rgba};
use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;
use image::{ColorType, ImageEncoder};
use serde::{Deserialize, Serialize};

use crate::palette::{hsl_to_rgb, rgb_to_hsl};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum WallpaperPreset {
    MidnightBroadcast,
    ObsidianLattice,
    MistForest,
    AbyssalCyan,
    CrimsonEclipse,
    AlabasterCloud,
}

impl WallpaperPreset {
    pub const ALL: &'static [WallpaperPreset] = &[
        Self::MidnightBroadcast,
        Self::ObsidianLattice,
        Self::MistForest,
        Self::AbyssalCyan,
        Self::CrimsonEclipse,
        Self::AlabasterCloud,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::MidnightBroadcast => "midnight-broadcast",
            Self::ObsidianLattice => "obsidian-lattice",
            Self::MistForest => "mist-forest",
            Self::AbyssalCyan => "abyssal-cyan",
            Self::CrimsonEclipse => "crimson-eclipse",
            Self::AlabasterCloud => "alabaster-cloud",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::MidnightBroadcast => "Midnight",
            Self::ObsidianLattice => "Obsidian",
            Self::MistForest => "Mist Forest",
            Self::AbyssalCyan => "Abyssal Cyan",
            Self::CrimsonEclipse => "Eclipse",
            Self::AlabasterCloud => "Alabaster",
        }
    }

    pub fn is_light_preset(self) -> bool {
        matches!(self, Self::AlabasterCloud)
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|p| p.id() == id)
    }

    pub fn image_bytes(self) -> &'static [u8] {
        match self {
            Self::MidnightBroadcast => include_bytes!("../assets/wallpapers/midnight-broadcast.jpg"),
            Self::ObsidianLattice => include_bytes!("../assets/wallpapers/obsidian-lattice.jpg"),
            Self::MistForest => include_bytes!("../assets/wallpapers/mist-forest.jpg"),
            Self::AbyssalCyan => include_bytes!("../assets/wallpapers/abyssal-cyan.jpg"),
            Self::CrimsonEclipse => include_bytes!("../assets/wallpapers/crimson-eclipse.jpg"),
            Self::AlabasterCloud => include_bytes!("../assets/wallpapers/alabaster-cloud.jpg"),
        }
    }

    pub fn thumb_bytes(self) -> &'static [u8] {
        match self {
            Self::MidnightBroadcast => {
                include_bytes!("../assets/wallpapers/midnight-broadcast-thumb.jpg")
            }
            Self::ObsidianLattice => {
                include_bytes!("../assets/wallpapers/obsidian-lattice-thumb.jpg")
            }
            Self::MistForest => include_bytes!("../assets/wallpapers/mist-forest-thumb.jpg"),
            Self::AbyssalCyan => include_bytes!("../assets/wallpapers/abyssal-cyan-thumb.jpg"),
            Self::CrimsonEclipse => {
                include_bytes!("../assets/wallpapers/crimson-eclipse-thumb.jpg")
            }
            Self::AlabasterCloud => {
                include_bytes!("../assets/wallpapers/alabaster-cloud-thumb.jpg")
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum WallpaperSource {
    #[default]
    None,
    Preset {
        id: String,
    },
    Custom {
        path: String,
    },
}

impl WallpaperSource {
    pub fn cache_key(&self) -> Option<String> {
        match self {
            Self::None => None,
            Self::Preset { id } => Some(format!("preset:{id}")),
            Self::Custom { path } => Some(format!("custom:{path}")),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WallpaperBlur {
    #[default]
    Off,
    Subtle,
    Frosted,
}

impl WallpaperBlur {
    pub const ALL: &'static [WallpaperBlur] = &[Self::Off, Self::Subtle, Self::Frosted];

    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Subtle => "Subtle",
            Self::Frosted => "Frosted",
        }
    }

    pub fn sigma(self) -> f32 {
        match self {
            Self::Off => 0.0,
            Self::Subtle => 3.5,
            Self::Frosted => 10.0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WallpaperScope {
    #[default]
    ChatOnly,
    FullWindow,
}

impl WallpaperScope {
    pub const ALL: &'static [WallpaperScope] = &[Self::ChatOnly, Self::FullWindow];

    pub fn label(self) -> &'static str {
        match self {
            Self::ChatOnly => "Chat only",
            Self::FullWindow => "Full window",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExtractedTheme {
    pub surface_tint: u32,
    pub accents: Vec<u32>,
}

fn rgba_to_rgb24(c: Rgba) -> u32 {
    let r = (c.color.red.clamp(0.0, 1.0) * 255.0).round() as u32;
    let g = (c.color.green.clamp(0.0, 1.0) * 255.0).round() as u32;
    let b = (c.color.blue.clamp(0.0, 1.0) * 255.0).round() as u32;
    (r << 16) | (g << 8) | b
}

fn hue_distance_deg(a: f32, b: f32) -> f32 {
    let d = (a - b).abs().rem_euclid(360.0);
    d.min(360.0 - d)
}

/// Extract a dominant surface tint and up to 4 distinct accent swatches from image bytes.
pub fn extract_theme_from_bytes(bytes: &[u8]) -> Option<ExtractedTheme> {
    let img = image::load_from_memory(bytes).ok()?;
    let small = img
        .resize_exact(96, 96, FilterType::Triangle)
        .to_rgb8();

    const BINS: usize = 24;
    let mut bin_count = [0_u32; BINS];
    let mut bin_sat = [0_f32; BINS];
    let mut bin_lum = [0_f32; BINS];
    let mut bin_hue_x = [0_f32; BINS];
    let mut bin_hue_y = [0_f32; BINS];

    let mut dom_x = 0.0_f32;
    let mut dom_y = 0.0_f32;
    let mut dom_sat = 0.0_f32;
    let mut dom_lum = 0.0_f32;
    let mut dom_w = 0.0_f32;

    for px in small.pixels() {
        let c = Rgba::new(
            px[0] as f32 / 255.0,
            px[1] as f32 / 255.0,
            px[2] as f32 / 255.0,
            1.0,
        );
        let (h, s, l) = rgb_to_hsl(c);
        let rad = h.to_radians();

        if (0.04..=0.96).contains(&l) {
            let w = 0.15 + s * 1.4;
            dom_x += rad.cos() * w;
            dom_y += rad.sin() * w;
            dom_sat += s * w;
            dom_lum += l * w;
            dom_w += w;
        }

        if s >= 0.18 && (0.12..=0.88).contains(&l) {
            let idx = ((h / 15.0).floor() as usize).min(BINS - 1);
            bin_count[idx] += 1;
            bin_sat[idx] += s;
            bin_lum[idx] += l;
            bin_hue_x[idx] += rad.cos();
            bin_hue_y[idx] += rad.sin();
        }
    }

    let surface_tint = if dom_w > 1e-4 {
        let h = dom_y.atan2(dom_x).to_degrees().rem_euclid(360.0);
        let s = (dom_sat / dom_w).clamp(0.0, 0.72);
        let l = (dom_lum / dom_w).clamp(0.18, 0.68);
        rgba_to_rgb24(hsl_to_rgb(h, s, l))
    } else {
        0x3b4259
    };

    let mut scored: Vec<(f32, f32, u32)> = Vec::new();
    for i in 0..BINS {
        let count = bin_count[i];
        if count == 0 {
            continue;
        }
        let n = count as f32;
        let avg_s = bin_sat[i] / n;
        let avg_l = bin_lum[i] / n;
        let h = bin_hue_y[i].atan2(bin_hue_x[i]).to_degrees().rem_euclid(360.0);
        let score = n * (0.35 + avg_s);
        let color = rgba_to_rgb24(hsl_to_rgb(h, avg_s.clamp(0.32, 0.90), avg_l.clamp(0.34, 0.68)));
        scored.push((score, h, color));
    }
    scored.sort_by(|a, b| b.0.total_cmp(&a.0));

    let mut chosen_hues: Vec<f32> = Vec::new();
    let mut accents: Vec<u32> = Vec::new();
    for (_score, h, color) in scored {
        if chosen_hues.iter().all(|&prev| hue_distance_deg(prev, h) >= 30.0) {
            chosen_hues.push(h);
            accents.push(color);
            if accents.len() >= 4 {
                break;
            }
        }
    }
    if accents.is_empty() {
        accents.push(surface_tint);
    }

    Some(ExtractedTheme {
        surface_tint,
        accents,
    })
}

/// Prepare wallpaper image bytes for GPUI, applying a cached soft blur when requested.
pub fn prepare_wallpaper_image(bytes: &[u8], blur: WallpaperBlur) -> Option<(Vec<u8>, ImageFormat)> {
    if blur == WallpaperBlur::Off {
        let fmt = match image::guess_format(bytes).ok() {
            Some(image::ImageFormat::Png) => ImageFormat::Png,
            Some(image::ImageFormat::WebP) => ImageFormat::Webp,
            _ => ImageFormat::Jpeg,
        };
        return Some((bytes.to_vec(), fmt));
    }

    let img = image::load_from_memory(bytes).ok()?;
    let scaled = if img.width() > 1280 {
        let new_h = ((img.height() as f32) * (1280.0 / img.width() as f32)).round() as u32;
        img.resize_exact(1280, new_h.max(1), FilterType::Triangle)
    } else {
        img
    };
    let blurred = image::imageops::blur(&scaled.to_rgba8(), blur.sigma());
    let rgb_img = image::DynamicImage::ImageRgba8(blurred).to_rgb8();
    let mut buf = Cursor::new(Vec::new());
    JpegEncoder::new_with_quality(&mut buf, 82)
        .write_image(
            rgb_img.as_raw(),
            rgb_img.width(),
            rgb_img.height(),
            ColorType::Rgb8.into(),
        )
        .ok()?;
    Some((buf.into_inner(), ImageFormat::Jpeg))
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::codecs::png::PngEncoder;
    use image::{Rgb, RgbImage};

    #[test]
    fn all_presets_decode_and_extract_themes() {
        for preset in WallpaperPreset::ALL {
            let bytes = preset.image_bytes();
            assert!(!bytes.is_empty(), "{} image missing", preset.id());
            assert!(!preset.thumb_bytes().is_empty(), "{} thumb missing", preset.id());
            let theme = extract_theme_from_bytes(bytes)
                .unwrap_or_else(|| panic!("{} failed theme extraction", preset.id()));
            assert!(!theme.accents.is_empty(), "{} has no accents", preset.id());
        }
    }

    #[test]
    fn extract_theme_handles_multicolor_and_monochrome() {
        let mut img = RgbImage::new(64, 64);
        for (x, y, px) in img.enumerate_pixels_mut() {
            *px = if x < 32 {
                Rgb([230, 50, 120]) // vivid pink
            } else if y < 32 {
                Rgb([40, 200, 190]) // teal
            } else {
                Rgb([220, 175, 45]) // amber gold
            };
        }
        let mut buf = Cursor::new(Vec::new());
        PngEncoder::new(&mut buf)
            .write_image(img.as_raw(), 64, 64, ColorType::Rgb8.into())
            .unwrap();
        let theme = extract_theme_from_bytes(buf.get_ref()).unwrap();
        assert!(theme.accents.len() >= 2);

        let mono = RgbImage::from_pixel(32, 32, Rgb([40, 40, 40]));
        let mut mbuf = Cursor::new(Vec::new());
        PngEncoder::new(&mut mbuf)
            .write_image(mono.as_raw(), 32, 32, ColorType::Rgb8.into())
            .unwrap();
        let mtheme = extract_theme_from_bytes(mbuf.get_ref()).unwrap();
        assert!(!mtheme.accents.is_empty());
    }

    #[test]
    fn prepare_wallpaper_image_supports_all_blur_levels() {
        let bytes = WallpaperPreset::MidnightBroadcast.image_bytes();
        for blur in WallpaperBlur::ALL {
            let (out, fmt) = prepare_wallpaper_image(bytes, *blur).unwrap();
            assert!(!out.is_empty());
            assert_eq!(fmt, ImageFormat::Jpeg);
        }
    }
}
