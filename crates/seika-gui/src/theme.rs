use gpui::{Rgba, rgb};
use seika_core::config::ThemePref;

#[derive(Debug, Clone, Copy)]
pub struct Palette {
    pub metrics: crate::metrics::Metrics,
    pub bg: Rgba,
    pub chat_bg: Rgba,
    pub sidebar: Rgba,
    pub surface: Rgba,
    pub surface_alt: Rgba,
    pub item_hover: Rgba,
    pub item_active: Rgba,
    pub soft: Rgba,
    pub tint: Rgba,
    pub border: Rgba,
    pub divider: Rgba,
    pub text: Rgba,
    pub muted: Rgba,
    pub accent: Rgba,
    pub accent_text: Rgba,
    pub bubble_out: Rgba,
    pub bubble_out_text: Rgba,
    pub bubble_in: Rgba,
    pub bubble_in_text: Rgba,
    pub bubble_in_muted: Rgba,
    pub attachment_bg: Rgba,
    pub attachment_text: Rgba,
    pub attachment_muted: Rgba,
    pub success: Rgba,
    pub danger: Rgba,
    pub badge_bg: Rgba,
    pub bot_badge: Rgba,
    pub modal_backdrop: Rgba,
    pub accent_hex: u32,
    pub bubble_out_hex: u32,
    pub bubble_in_hex: u32,
    pub attachment_hex: u32,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct CustomColors<'a> {
    pub accent: Option<&'a str>,
    pub bubble_out: Option<&'a str>,
    pub bubble_in: Option<&'a str>,
    pub attachment: Option<&'a str>,
    pub material_seed: Option<u32>,
}

impl Palette {
    pub fn selection(&self, background: Rgba) -> (Rgba, Rgba) {
        let base = luminance(background) + 0.05;
        let contrast = |color| {
            let ink = luminance(color) + 0.05;
            ink.max(base) / ink.min(base)
        };
        if contrast(self.accent) >= 3. || contrast(self.accent) > contrast(self.accent_text) {
            (self.accent, self.accent_text)
        } else {
            (self.accent_text, self.accent)
        }
    }

    pub fn resolve(pref: ThemePref, system_dark: bool, colors: CustomColors<'_>) -> Self {
        let dark = match pref {
            ThemePref::Dark => true,
            ThemePref::Light => false,
            ThemePref::System => system_dark,
        };
        if let Some(seed) = colors.material_seed {
            let m = crate::material::palette_from_seed(seed, dark);
            let (accent_text, _) = contrast_text_for(m.accent);
            let (bubble_out_text, _) = contrast_text_for(m.bubble_out);
            let (bubble_in_text, _) = contrast_text_for(m.bubble_in);
            let (attachment_text, attachment_muted) = contrast_text_for(m.attachment_bg);
            return Self {
                metrics: Default::default(),
                bg: rgb(m.bg),
                chat_bg: rgb(m.chat_bg),
                sidebar: rgb(m.sidebar),
                surface: rgb(m.surface),
                surface_alt: rgb(m.surface_alt),
                item_hover: rgb(m.item_hover),
                item_active: rgb(m.accent),
                soft: rgb(m.sidebar).blend(rgb(m.accent).opacity(if dark { 0.21 } else { 0.12 })),
                tint: readable_tint(rgb(m.accent), rgb(m.sidebar), rgb(m.text)),
                border: rgb(m.border),
                divider: rgb(m.divider),
                text: rgb(m.text),
                muted: rgb(m.muted),
                accent: rgb(m.accent),
                accent_text,
                bubble_out: rgb(m.bubble_out),
                bubble_out_text,
                bubble_in: rgb(m.bubble_in),
                bubble_in_text,
                bubble_in_muted: readable_tint(rgb(m.muted), rgb(m.bubble_in), bubble_in_text),
                attachment_bg: rgb(m.attachment_bg),
                attachment_text,
                attachment_muted,
                success: rgb(if dark { 0x4fae4e } else { 0x22a854 }),
                danger: rgb(if dark { 0xe53935 } else { 0xdc2626 }),
                badge_bg: rgb(m.badge_bg),
                bot_badge: rgb(m.bot_badge),
                modal_backdrop: gpui::rgba(if dark { 0x000000aa } else { 0x00000066 }),
                accent_hex: m.accent,
                bubble_out_hex: m.bubble_out,
                bubble_in_hex: m.bubble_in,
                attachment_hex: m.attachment_bg,
            };
        }
        if dark {
            let accent_hex = colors.accent.and_then(parse_hex_rgb).unwrap_or(0x82afff);
            let bubble_out_hex = colors
                .bubble_out
                .and_then(parse_hex_rgb)
                .unwrap_or(0x295ecb);
            let bubble_in_hex = colors.bubble_in.and_then(parse_hex_rgb).unwrap_or(0x212e43);
            let attachment_hex = colors
                .attachment
                .and_then(parse_hex_rgb)
                .unwrap_or(0x212e40);
            let accent_text = if accent_hex == 0x82afff {
                rgb(0x0a1c37)
            } else {
                contrast_text_for(accent_hex).0
            };
            let (bubble_out_text, _) = contrast_text_for(bubble_out_hex);
            let bubble_in_text = if bubble_in_hex == 0x212e43 {
                rgb(0xeff5ff)
            } else {
                contrast_text_for(bubble_in_hex).0
            };
            let (attachment_text, attachment_muted) = contrast_text_for(attachment_hex);

            Self {
                metrics: Default::default(),
                bg: rgb(0x0e1725),
                chat_bg: rgb(0x0e1725),
                sidebar: rgb(0x182131),
                surface: rgb(0x182131),
                surface_alt: rgb(0x212e40),
                item_hover: rgb(0x202c3e),
                item_active: rgb(accent_hex),
                soft: if accent_hex == 0x82afff {
                    rgb(0x243c65)
                } else {
                    rgb(0x182131).blend(rgb(accent_hex).opacity(0.21))
                },
                tint: if accent_hex == 0x82afff {
                    rgb(0x9fbfff)
                } else {
                    readable_tint(rgb(accent_hex), rgb(0x182131), rgb(0xeff5ff))
                },
                border: rgb(0x2d3b50),
                divider: rgb(0x3c4b60),
                text: rgb(0xeff5ff),
                muted: rgb(0xa1b1c8),
                accent: rgb(accent_hex),
                accent_text,
                bubble_out: rgb(bubble_out_hex),
                bubble_out_text,
                bubble_in: rgb(bubble_in_hex),
                bubble_in_text,
                bubble_in_muted: readable_tint(rgb(0xa1b1c8), rgb(bubble_in_hex), bubble_in_text),
                attachment_bg: rgb(attachment_hex),
                attachment_text,
                attachment_muted,
                success: rgb(0x48d6a1),
                danger: rgb(0xff7f8e),
                badge_bg: rgb(0x243c65),
                bot_badge: rgb(0x8b73e5),
                modal_backdrop: gpui::rgba(0x000000aa),
                accent_hex,
                bubble_out_hex,
                bubble_in_hex,
                attachment_hex,
            }
        } else {
            let accent_hex = colors.accent.and_then(parse_hex_rgb).unwrap_or(0x2864ee);
            let bubble_out_hex = colors
                .bubble_out
                .and_then(parse_hex_rgb)
                .unwrap_or(accent_hex);
            let bubble_in_hex = colors.bubble_in.and_then(parse_hex_rgb).unwrap_or(0xffffff);
            let attachment_hex = colors
                .attachment
                .and_then(parse_hex_rgb)
                .unwrap_or(0xf1f4f8);
            let (accent_text, _) = contrast_text_for(accent_hex);
            let (bubble_out_text, _) = contrast_text_for(bubble_out_hex);
            let bubble_in_text = if bubble_in_hex == 0xffffff {
                rgb(0x152238)
            } else {
                contrast_text_for(bubble_in_hex).0
            };
            let (attachment_text, attachment_muted) = contrast_text_for(attachment_hex);

            Self {
                metrics: Default::default(),
                bg: rgb(0xedf2f9),
                chat_bg: rgb(0xedf2f9),
                sidebar: rgb(0xffffff),
                surface: rgb(0xffffff),
                surface_alt: rgb(0xf1f4f8),
                item_hover: rgb(0xf1f4f8),
                item_active: rgb(accent_hex),
                soft: if accent_hex == 0x2864ee {
                    rgb(0xe6efff)
                } else {
                    rgb(0xffffff).blend(rgb(accent_hex).opacity(0.12))
                },
                tint: if accent_hex == 0x2864ee {
                    rgb(0x1756d6)
                } else {
                    readable_tint(rgb(accent_hex), rgb(0xffffff), rgb(0x152238))
                },
                border: rgb(0xe4e9f1),
                divider: rgb(0xcdd6e3),
                text: rgb(0x152238),
                muted: rgb(0x667489),
                accent: rgb(accent_hex),
                accent_text,
                bubble_out: rgb(bubble_out_hex),
                bubble_out_text,
                bubble_in: rgb(bubble_in_hex),
                bubble_in_text,
                bubble_in_muted: readable_tint(rgb(0x667489), rgb(bubble_in_hex), bubble_in_text),
                attachment_bg: rgb(attachment_hex),
                attachment_text,
                attachment_muted,
                success: rgb(0x108462),
                danger: rgb(0xcf3e50),
                badge_bg: rgb(0xe6efff),
                bot_badge: rgb(0x7058c7),
                modal_backdrop: gpui::rgba(0x00000066),
                accent_hex,
                bubble_out_hex,
                bubble_in_hex,
                attachment_hex,
            }
        }
    }
}

pub fn parse_hex_rgb(raw: &str) -> Option<u32> {
    let trimmed = raw.trim();
    let hex = trimmed.strip_prefix('#').unwrap_or(trimmed);
    if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    u32::from_str_radix(hex, 16).ok()
}

pub fn format_hex_rgb(val: u32) -> String {
    format!("#{:06x}", val & 0x00ff_ffff)
}

fn luminance(color: Rgba) -> f32 {
    let channel = |value: f32| {
        if value <= 0.04045 {
            value / 12.92
        } else {
            ((value + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * channel(color.r) + 0.7152 * channel(color.g) + 0.0722 * channel(color.b)
}

pub fn readable_tint(mut color: Rgba, background: Rgba, foreground: Rgba) -> Rgba {
    let base = luminance(background) + 0.05;
    for _ in 0..12 {
        let ink = luminance(color) + 0.05;
        if ink.max(base) / ink.min(base) >= 4.5 {
            return color;
        }
        color = color.blend(foreground.opacity(0.25));
    }
    foreground
}

pub fn contrast_text_for(hex: u32) -> (Rgba, Rgba) {
    let bg = rgb(hex);
    let light = luminance(bg) < 0.179;
    let strong = if light { rgb(0xffffff) } else { rgb(0x000000) };
    let normal = if light {
        strong
    } else {
        readable_tint(rgb(0x152238), bg, strong)
    };
    let muted = readable_tint(
        if light { rgb(0xb6c4d9) } else { rgb(0x607089) },
        bg,
        strong,
    );
    (normal, muted)
}

pub fn rgb_u32_to_hsv(hex: u32) -> (f32, f32, f32) {
    let r = ((hex >> 16) & 0xff) as f32 / 255.0;
    let g = ((hex >> 8) & 0xff) as f32 / 255.0;
    let b = (hex & 0xff) as f32 / 255.0;
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let delta = max - min;

    let h = if delta < 1e-6 {
        0.0
    } else if (max - r).abs() < 1e-6 {
        60.0 * (((g - b) / delta).rem_euclid(6.0))
    } else if (max - g).abs() < 1e-6 {
        60.0 * (((b - r) / delta) + 2.0)
    } else {
        60.0 * (((r - g) / delta) + 4.0)
    };
    let s = if max < 1e-6 { 0.0 } else { delta / max };
    (h.clamp(0.0, 360.0), s.clamp(0.0, 1.0), max.clamp(0.0, 1.0))
}

pub fn hsv_to_rgb_u32(h: f32, s: f32, v: f32) -> u32 {
    let h = h.rem_euclid(360.0);
    let s = s.clamp(0.0, 1.0);
    let v = v.clamp(0.0, 1.0);
    let c = v * s;
    let x = c * (1.0 - (((h / 60.0) % 2.0) - 1.0).abs());
    let m = v - c;
    let (r1, g1, b1) = if h < 60.0 {
        (c, x, 0.0)
    } else if h < 120.0 {
        (x, c, 0.0)
    } else if h < 180.0 {
        (0.0, c, x)
    } else if h < 240.0 {
        (0.0, x, c)
    } else if h < 300.0 {
        (x, 0.0, c)
    } else {
        (c, 0.0, x)
    };
    let r = ((r1 + m) * 255.0).round().clamp(0.0, 255.0) as u32;
    let g = ((g1 + m) * 255.0).round().clamp(0.0, 255.0) as u32;
    let b = ((b1 + m) * 255.0).round().clamp(0.0, 255.0) as u32;
    (r << 16) | (g << 8) | b
}

pub fn avatar_color_for(seed: &str) -> Rgba {
    const COLORS: [u32; 8] = [
        0xc35362, 0x328068, 0xb2652a, 0x376bcb, 0x7455c7, 0xb54b87, 0x167e89, 0xbe603c,
    ];
    let hash = seed.bytes().fold(0usize, |acc, b| {
        acc.wrapping_mul(31).wrapping_add(b as usize)
    });
    rgb(COLORS[hash % COLORS.len()])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chat_palette_keeps_distinct_selections_and_legible_content() {
        for dark in [false, true] {
            let defaults = Palette::resolve(ThemePref::System, dark, CustomColors::default());
            assert_eq!(
                defaults.bubble_out,
                rgb(if dark { 0x295ecb } else { 0x2864ee })
            );
            assert_eq!(defaults.bubble_out_text, rgb(0xffffff));
            assert_ne!(defaults.soft, defaults.accent);
            assert_ne!(
                defaults.selection(defaults.bubble_out).0,
                defaults.bubble_out
            );
            for colors in [
                CustomColors::default(),
                CustomColors {
                    material_seed: Some(0x177060),
                    ..Default::default()
                },
                CustomColors {
                    accent: Some("#fcffcc"),
                    bubble_out: Some("#eedddb"),
                    bubble_in: Some("#7529cc"),
                    attachment: Some("#223344"),
                    ..Default::default()
                },
            ] {
                let p = Palette::resolve(ThemePref::System, dark, colors);
                for (fg, bg) in [
                    (p.bubble_in_text, p.bubble_in),
                    (p.bubble_in_muted, p.bubble_in),
                    (p.bubble_out_text, p.bubble_out),
                    (p.attachment_text, p.attachment_bg),
                    (p.attachment_muted, p.attachment_bg),
                    (p.accent_text, p.accent),
                ] {
                    let a = luminance(fg) + 0.05;
                    let b = luminance(bg) + 0.05;
                    assert!(a.max(b) / a.min(b) >= 4.5, "{fg:?} on {bg:?}");
                }
            }
        }
    }

    #[test]
    fn only_system_theme_follows_desktop_changes() {
        let background = |pref, dark| Palette::resolve(pref, dark, CustomColors::default()).chat_bg;
        for dark in [false, true] {
            assert_eq!(background(ThemePref::Dark, dark), rgb(0x0e1725));
            assert_eq!(background(ThemePref::Light, dark), rgb(0xedf2f9));
            assert_eq!(
                background(ThemePref::System, dark),
                background(
                    if dark {
                        ThemePref::Dark
                    } else {
                        ThemePref::Light
                    },
                    dark
                )
            );
        }
        let custom = Palette::resolve(
            ThemePref::Dark,
            true,
            CustomColors {
                attachment: Some("#112233"),
                ..Default::default()
            },
        );
        assert_eq!(custom.attachment_hex, 0x112233);
        let mat = Palette::resolve(
            ThemePref::Dark,
            true,
            CustomColors {
                material_seed: Some(0x2e7d32),
                ..Default::default()
            },
        );
        assert_ne!(mat.bg, rgb(0x0e1725));
    }
}
