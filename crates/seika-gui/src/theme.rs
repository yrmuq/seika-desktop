use gpui::{Rgba, rgb};
use seika_core::config::ThemePref;

#[derive(Debug, Clone, Copy)]
pub struct Palette {
    pub window_radius: f32,
    pub metrics: crate::metrics::Metrics,
    pub bg: Rgba,
    pub chat_bg: Rgba,
    pub sidebar: Rgba,
    pub surface: Rgba,
    pub titlebar: Rgba,
    pub surface_alt: Rgba,
    pub tabs: Rgba,
    pub tabs_border: Rgba,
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

    fn rose(dark: bool) -> Self {
        let pair = |white, black| if dark { black } else { white };
        let accent = pair(0xf3a4a1, 0x764543);
        let attachment = pair(0xf9e3e2, 0x281d1c);
        let text = rgb(pair(0x3e2f2e, 0xf8e0de));
        let muted = rgb(pair(0x6d5b5a, 0xbca6a5));
        let border = rgb(pair(0xc3adab, 0x544443));
        let bg = rgb(pair(0xfff8f7, 0x130c0c));
        let sidebar = pair(0xfff0ef, 0x1a1111);
        let tabs = rgb(pair(0xf5dddb, 0x302222));
        let buttons = rgb(pair(0xffdad8, 0x503433));
        Self {
            window_radius: 0.,
            metrics: Default::default(),
            bg,
            chat_bg: bg,
            sidebar: rgb(sidebar),
            surface: rgb(pair(0xfee9e8, 0x211716)),
            titlebar: rgb(pair(0xfee9e8, 0x211716)),
            surface_alt: rgb(attachment),
            tabs,
            tabs_border: tabs.blend(border.opacity(0.5)),
            item_hover: tabs,
            item_active: rgb(accent),
            soft: buttons,
            tint: rgb(pair(0x8c4d4b, 0xf8b6b3)),
            border,
            divider: border,
            text,
            muted,
            accent: rgb(accent),
            accent_text: text,
            bubble_out: rgb(accent),
            bubble_out_text: text,
            bubble_in: rgb(sidebar),
            bubble_in_text: text,
            bubble_in_muted: muted,
            attachment_bg: rgb(attachment),
            attachment_text: text,
            attachment_muted: muted,
            success: rgb(pair(0x15803d, 0x4ade80)),
            danger: rgb(pair(0xb3261e, 0xf2b8b5)),
            badge_bg: buttons,
            bot_badge: rgb(accent),
            modal_backdrop: gpui::rgba(pair(0x130c0c66, 0x000000aa)),
            accent_hex: accent,
            bubble_out_hex: accent,
            bubble_in_hex: sidebar,
            attachment_hex: attachment,
        }
    }

    pub fn resolve(pref: ThemePref, system_dark: bool, colors: CustomColors<'_>) -> Self {
        let dark = pref.is_dark(system_dark);
        if pref.is_rose() {
            return Self::rose(dark);
        }
        if let Some(seed) = colors.material_seed {
            let m = crate::material::palette_from_seed(seed, dark);
            let (accent_text, _) = contrast_text_for(m.accent);
            let (bubble_out_text, _) = contrast_text_for(m.bubble_out);
            let (bubble_in_text, _) = contrast_text_for(m.bubble_in);
            let (attachment_text, attachment_muted) = contrast_text_for(m.attachment_bg);
            return Self {
                window_radius: 0.,
                metrics: Default::default(),
                bg: rgb(m.bg),
                chat_bg: rgb(m.chat_bg),
                sidebar: rgb(m.sidebar),
                tabs: rgb(m.surface_alt),
                tabs_border: rgb(m.divider),
                surface: rgb(m.surface),
                titlebar: rgb(m.surface),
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
            let bubble_in_hex = colors.bubble_in.and_then(parse_hex_rgb).unwrap_or(0x2c2d31);
            let attachment_hex = colors
                .attachment
                .and_then(parse_hex_rgb)
                .unwrap_or(0x2c2d31);
            let accent_text = if accent_hex == 0x82afff {
                rgb(0x0a1c37)
            } else {
                contrast_text_for(accent_hex).0
            };
            let (bubble_out_text, _) = contrast_text_for(bubble_out_hex);
            let bubble_in_text = if bubble_in_hex == 0x2c2d31 {
                rgb(0xf2f2f3)
            } else {
                contrast_text_for(bubble_in_hex).0
            };
            let (attachment_text, attachment_muted) = if attachment_hex == 0x2c2d31 {
                (rgb(0xf2f2f3), rgb(0xb4b5bb))
            } else {
                contrast_text_for(attachment_hex)
            };

            Self {
                window_radius: 0.,
                metrics: Default::default(),
                bg: rgb(0x18191b),
                chat_bg: rgb(0x18191b),
                sidebar: rgb(0x202124),
                tabs: rgb(0x2c2d31),
                tabs_border: rgb(0x3a3b40),
                surface: rgb(0x242528),
                titlebar: rgb(0x242528),
                surface_alt: rgb(0x2c2d31),
                item_hover: rgb(0x2c2d31),
                item_active: rgb(accent_hex),
                soft: if accent_hex == 0x82afff {
                    rgb(0x333943)
                } else {
                    rgb(0x242528).blend(rgb(accent_hex).opacity(0.21))
                },
                tint: if accent_hex == 0x82afff {
                    rgb(0x9fbfff)
                } else {
                    readable_tint(rgb(accent_hex), rgb(0x242528), rgb(0xf2f2f3))
                },
                border: rgb(0x3a3b40),
                divider: rgb(0x3a3b40),
                text: rgb(0xf2f2f3),
                muted: rgb(0xb4b5bb),
                accent: rgb(accent_hex),
                accent_text,
                bubble_out: rgb(bubble_out_hex),
                bubble_out_text,
                bubble_in: rgb(bubble_in_hex),
                bubble_in_text,
                bubble_in_muted: readable_tint(rgb(0xb4b5bb), rgb(bubble_in_hex), bubble_in_text),
                attachment_bg: rgb(attachment_hex),
                attachment_text,
                attachment_muted,
                success: rgb(0x13b877),
                danger: rgb(0xff7f8e),
                badge_bg: rgb(0x333943),
                bot_badge: rgb(0x8b73e5),
                modal_backdrop: gpui::rgba(0x000000aa),
                accent_hex,
                bubble_out_hex,
                bubble_in_hex,
                attachment_hex,
            }
        } else {
            let accent_hex = colors.accent.and_then(parse_hex_rgb).unwrap_or(0x2463ee);
            let bubble_out_hex = colors
                .bubble_out
                .and_then(parse_hex_rgb)
                .unwrap_or(accent_hex);
            let bubble_in_hex = colors.bubble_in.and_then(parse_hex_rgb).unwrap_or(0xe7effb);
            let attachment_hex = colors
                .attachment
                .and_then(parse_hex_rgb)
                .unwrap_or(0xedf2f8);
            let (accent_text, _) = contrast_text_for(accent_hex);
            let (bubble_out_text, _) = contrast_text_for(bubble_out_hex);
            let bubble_in_text = if matches!(bubble_in_hex, 0xe7effb | 0xffffff) {
                rgb(0x162439)
            } else {
                contrast_text_for(bubble_in_hex).0
            };
            let (attachment_text, attachment_muted) = contrast_text_for(attachment_hex);

            Self {
                window_radius: 0.,
                metrics: Default::default(),
                bg: rgb(0xf4f7fb),
                chat_bg: rgb(0xffffff),
                sidebar: rgb(0xf4f7fb),
                tabs: rgb(0xe3ebf6),
                tabs_border: rgb(0xcfdced),
                surface: rgb(0xffffff),
                titlebar: rgb(0xe8effb),
                surface_alt: rgb(0xedf2f8),
                item_hover: rgb(0xedf2f8),
                item_active: rgb(accent_hex),
                soft: if accent_hex == 0x2463ee {
                    rgb(0xe2edff)
                } else {
                    rgb(0xffffff).blend(rgb(accent_hex).opacity(0.12))
                },
                tint: if accent_hex == 0x2463ee {
                    rgb(0x1853bc)
                } else {
                    readable_tint(rgb(accent_hex), rgb(0xffffff), rgb(0x162439))
                },
                border: rgb(0xdce5f1),
                divider: rgb(0xdce5f1),
                text: rgb(0x162439),
                muted: rgb(0x5e6f84),
                accent: rgb(accent_hex),
                accent_text,
                bubble_out: rgb(bubble_out_hex),
                bubble_out_text,
                bubble_in: rgb(bubble_in_hex),
                bubble_in_text,
                bubble_in_muted: readable_tint(rgb(0x5e6f84), rgb(bubble_in_hex), bubble_in_text),
                attachment_bg: rgb(attachment_hex),
                attachment_text,
                attachment_muted,
                success: rgb(0x00a367),
                danger: rgb(0xcf3e50),
                badge_bg: rgb(0xe2edff),
                bot_badge: rgb(0x7058c7),
                modal_backdrop: gpui::rgba(0x07183152),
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

pub fn on_fill(background: Rgba) -> Rgba {
    if luminance(background) < 0.179 {
        rgb(0xffffff)
    } else {
        rgb(0x000000)
    }
}

pub fn contrast_text_for(hex: u32) -> (Rgba, Rgba) {
    let bg = rgb(hex);
    let light = luminance(bg) < 0.179;
    let strong = on_fill(bg);
    let normal = if light {
        strong
    } else {
        readable_tint(rgb(0x162439), bg, strong)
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
                rgb(if dark { 0x295ecb } else { 0x2463ee })
            );
            assert_eq!(defaults.bubble_out_text, rgb(0xffffff));
            assert_ne!(defaults.bubble_in, defaults.chat_bg);
            if !dark {
                assert_ne!(defaults.bubble_in, defaults.attachment_bg);
            }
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
    fn graphite_is_neutral_and_keeps_blue_actions() {
        let p = Palette::resolve(ThemePref::Dark, false, CustomColors::default());
        assert_eq!(p.sidebar, rgb(0x202124));
        assert_eq!(p.surface, rgb(0x242528));
        assert_eq!(p.attachment_bg, rgb(0x2c2d31));
        assert_eq!(p.surface_alt, p.attachment_bg);
        assert_eq!(p.border, rgb(0x3a3b40));
        assert_eq!(p.soft, rgb(0x333943));
        assert_eq!(p.text, rgb(0xf2f2f3));
        assert_eq!(p.muted, rgb(0xb4b5bb));
        assert_eq!(p.accent, rgb(0x82afff));
    }

    #[test]
    fn rose_has_fixed_colors_and_readable_controls() {
        for (pref, bg, accent) in [
            (ThemePref::RoseWhite, 0xfff8f7, 0xf3a4a1),
            (ThemePref::RoseBlack, 0x130c0c, 0x764543),
        ] {
            for dark in [false, true] {
                let p = Palette::resolve(
                    pref,
                    dark,
                    CustomColors {
                        material_seed: Some(0x012345),
                        accent: Some("#abcdef"),
                        attachment: Some("#fedcba"),
                        ..Default::default()
                    },
                );
                assert_eq!(p.chat_bg, rgb(bg));
                assert_eq!(p.accent, rgb(accent));
                for (fg, bg) in [
                    (p.text, p.chat_bg),
                    (p.muted, p.sidebar),
                    (p.muted, p.tabs),
                    (p.tint, p.soft),
                    (p.accent_text, p.accent),
                    (p.attachment_text, p.attachment_bg),
                    (on_fill(p.success), p.success),
                    (on_fill(p.danger), p.danger),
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
            assert_eq!(background(ThemePref::Dark, dark), rgb(0x18191b));
            assert_eq!(background(ThemePref::Light, dark), rgb(0xffffff));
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
        assert_ne!(mat.bg, rgb(0x18191b));
    }
}
