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
    pub border: Rgba,
    pub divider: Rgba,
    pub text: Rgba,
    pub muted: Rgba,
    pub accent: Rgba,
    pub accent_text: Rgba,
    pub bubble_out: Rgba,
    pub bubble_out_text: Rgba,
    pub bubble_out_muted: Rgba,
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
    pub fn resolve(pref: ThemePref, system_dark: bool, colors: CustomColors<'_>) -> Self {
        let dark = match pref {
            ThemePref::Dark => true,
            ThemePref::Light => false,
            ThemePref::System => system_dark,
        };
        if let Some(seed) = colors.material_seed {
            let m = crate::material::palette_from_seed(seed, dark);
            let (accent_text, _) = contrast_text_for(m.accent);
            let (bubble_out_text, bubble_out_muted) = contrast_text_for(m.bubble_out);
            let (bubble_in_text, bubble_in_muted) = contrast_text_for(m.bubble_in);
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
                border: rgb(m.border),
                divider: rgb(m.divider),
                text: rgb(m.text),
                muted: rgb(m.muted),
                accent: rgb(m.accent),
                accent_text,
                bubble_out: rgb(m.bubble_out),
                bubble_out_text,
                bubble_out_muted,
                bubble_in: rgb(m.bubble_in),
                bubble_in_text,
                bubble_in_muted,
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
            let accent_hex = colors.accent.and_then(parse_hex_rgb).unwrap_or(0x5288c1);
            let bubble_out_hex = colors
                .bubble_out
                .and_then(parse_hex_rgb)
                .unwrap_or(0x323238);
            let bubble_in_hex = colors.bubble_in.and_then(parse_hex_rgb).unwrap_or(0x222226);
            let attachment_hex = colors
                .attachment
                .and_then(parse_hex_rgb)
                .unwrap_or(0x27272b);
            let (accent_text, _) = contrast_text_for(accent_hex);
            let (bubble_out_text, bubble_out_muted) = contrast_text_for(bubble_out_hex);
            let (bubble_in_text, bubble_in_muted) = contrast_text_for(bubble_in_hex);
            let (attachment_text, attachment_muted) = contrast_text_for(attachment_hex);

            Self {
                metrics: Default::default(),
                bg: rgb(0x141416),
                chat_bg: rgb(0x1c1c20),
                sidebar: rgb(0x1a1a1d),
                surface: rgb(0x1c1c1f),
                surface_alt: rgb(0x27272b),
                item_hover: rgb(0x232327),
                item_active: rgb(accent_hex),
                border: rgb(0x26262a),
                divider: rgb(0x323238),
                text: rgb(0xf2f2f4),
                muted: rgb(0x94949c),
                accent: rgb(accent_hex),
                accent_text,
                bubble_out: rgb(bubble_out_hex),
                bubble_out_text,
                bubble_out_muted,
                bubble_in: rgb(bubble_in_hex),
                bubble_in_text,
                bubble_in_muted,
                attachment_bg: rgb(attachment_hex),
                attachment_text,
                attachment_muted,
                success: rgb(0x4fae4e),
                danger: rgb(0xe53935),
                badge_bg: rgb(0x35353c),
                bot_badge: rgb(0x7c5cbf),
                modal_backdrop: gpui::rgba(0x000000aa),
                accent_hex,
                bubble_out_hex,
                bubble_in_hex,
                attachment_hex,
            }
        } else {
            let accent_hex = colors.accent.and_then(parse_hex_rgb).unwrap_or(0x3390ec);
            let bubble_out_hex = colors
                .bubble_out
                .and_then(parse_hex_rgb)
                .unwrap_or(0xeeffde);
            let bubble_in_hex = colors.bubble_in.and_then(parse_hex_rgb).unwrap_or(0xffffff);
            let attachment_hex = colors
                .attachment
                .and_then(parse_hex_rgb)
                .unwrap_or(0xf1f3f5);
            let (accent_text, _) = contrast_text_for(accent_hex);
            let (bubble_out_text, bubble_out_muted) = contrast_text_for(bubble_out_hex);
            let (bubble_in_text, bubble_in_muted) = contrast_text_for(bubble_in_hex);
            let (attachment_text, attachment_muted) = contrast_text_for(attachment_hex);

            Self {
                metrics: Default::default(),
                bg: rgb(0xf0f2f5),
                chat_bg: rgb(0xe7ebf0),
                sidebar: rgb(0xffffff),
                surface: rgb(0xffffff),
                surface_alt: rgb(0xf1f3f5),
                item_hover: rgb(0xf1f3f5),
                item_active: rgb(accent_hex),
                border: rgb(0xdce1e8),
                divider: rgb(0xc8d2de),
                text: rgb(0x111827),
                muted: rgb(0x707579),
                accent: rgb(accent_hex),
                accent_text,
                bubble_out: rgb(bubble_out_hex),
                bubble_out_text,
                bubble_out_muted,
                bubble_in: rgb(bubble_in_hex),
                bubble_in_text,
                bubble_in_muted,
                attachment_bg: rgb(attachment_hex),
                attachment_text,
                attachment_muted,
                success: rgb(0x22a854),
                danger: rgb(0xdc2626),
                badge_bg: rgb(0xe3f2fd),
                bot_badge: rgb(0x7c3aed),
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

pub fn contrast_text_for(hex: u32) -> (Rgba, Rgba) {
    let r = ((hex >> 16) & 0xff) as f32 / 255.0;
    let g = ((hex >> 8) & 0xff) as f32 / 255.0;
    let b = (hex & 0xff) as f32 / 255.0;
    let lum = 0.2126 * r + 0.7152 * g + 0.0722 * b;
    if lum > 0.58 {
        (rgb(0x111827), rgb(0x4b5563))
    } else {
        (rgb(0xf5f5f7), rgb(0xc4c4cc))
    }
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
        0xe17076, 0x7bc862, 0xe5ca77, 0x65aadd, 0xa695e7, 0xee7aae, 0x6ec9cb, 0xfaa774,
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
    fn only_system_theme_follows_desktop_changes() {
        let background = |pref, dark| Palette::resolve(pref, dark, CustomColors::default()).chat_bg;
        for dark in [false, true] {
            assert_eq!(background(ThemePref::Dark, dark), rgb(0x1c1c20));
            assert_eq!(background(ThemePref::Light, dark), rgb(0xe7ebf0));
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
        assert_ne!(mat.bg, rgb(0x141416));
    }
}
