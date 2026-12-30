use gpui::{Rgba, rgb, rgba};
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
    pub outline: Rgba,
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
    pub online: Rgba,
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

/// Only independent colors belong here. Palette::resolve maps them to UI elements.
pub(crate) struct BaseColors {
    pub frame: u32,
    pub chat: u32,
    pub controls: u32,
    pub text: u32,
    pub muted: u32,
    pub accent: u32,
    pub bubble_out: u32,
    pub bubble_in: u32,
    pub badge_bg: u32,
    pub bot_badge: u32,
}

impl Palette {
    pub fn selection_fill(&self, background: Rgba) -> (Rgba, Rgba) {
        let a = luminance(self.accent) + 0.05;
        let b = luminance(background) + 0.05;
        if a.max(b) / a.min(b) < 1.4 {
            let fill = readable_tint(self.accent, background, self.text);
            (fill, on_fill(fill))
        } else {
            (self.accent, self.accent_text)
        }
    }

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
        let dark = pref.is_dark(system_dark);
        let rose = pref.is_rose();
        let tone = |light, graphite, rose_white, rose_black| match (rose, dark) {
            (false, false) => light,
            (false, true) => graphite,
            (true, false) => rose_white,
            (true, true) => rose_black,
        };

        // Rose is fixed. Material You supplies its own colors, without discarding manual settings.
        let seed = colors.material_seed.filter(|_| !rose);
        let manual = if rose || seed.is_some() {
            CustomColors::default()
        } else {
            colors
        };
        let base = match seed {
            Some(seed) => crate::material::palette_from_seed(seed, dark),
            None => BaseColors {
                frame: tone(0xeff0f2, 0x232325, 0xfff0ef, 0x1a1111),
                chat: tone(0xfafafb, 0x18181a, 0xfff8f7, 0x130c0c),
                controls: tone(0xe2e4e8, 0x303033, 0xfee9e8, 0x281d1c),
                text: tone(0x1c2028, 0xf2f2f4, 0x3e2f2e, 0xf8e0de),
                muted: tone(0x5b606b, 0xb5b5be, 0x675250, 0xbca6a5),
                accent: tone(0x2263ed, 0x8ab7ff, 0xf3a4a1, 0xac5c59),
                bubble_out: tone(0x2461dd, 0x275abe, 0xe89694, 0x764543),
                bubble_in: tone(0xe6eefb, 0x2b2e34, 0xf9e3e2, 0x302222),
                badge_bg: tone(0xdce8fd, 0x33415a, 0xffdad8, 0x503433),
                bot_badge: tone(0x7058c7, 0x8b73e5, 0xf3a4a1, 0xac5c59),
            },
        };

        let frame = rgb(base.frame);
        let controls = rgb(base.controls);
        let text = rgb(base.text);
        let muted = rgb(base.muted);
        let accent_hex = manual.accent.and_then(parse_hex_rgb).unwrap_or(base.accent);
        let accent = rgb(accent_hex);
        let custom_accent = accent_hex != base.accent;
        let (accent_text, soft, tint) = if custom_accent || seed.is_some() {
            let selection = if (luminance(frame) - luminance(accent)).abs() < 0.05 {
                readable_tint(accent, frame, text)
            } else {
                accent
            };
            let soft = frame.blend(selection.opacity(if dark { 0.21 } else { 0.12 }));
            (
                contrast_text_for(accent_hex).0,
                soft,
                readable_tint(accent, soft, text),
            )
        } else {
            (
                rgb(tone(0xffffff, 0x0a203d, 0x3e2f2e, 0xfffafa)),
                rgb(tone(0xc9ddff, 0x334568, 0xffc9c6, 0x5d3538)),
                rgb(tone(0x184eb2, 0xa4c6ff, 0x893f3d, 0xffb6b3)),
            )
        };
        let bubble_out_hex = manual
            .bubble_out
            .and_then(parse_hex_rgb)
            .unwrap_or(base.bubble_out);
        let bubble_in_hex = manual
            .bubble_in
            .and_then(parse_hex_rgb)
            .unwrap_or(base.bubble_in);
        let attachment_hex = manual
            .attachment
            .and_then(parse_hex_rgb)
            .unwrap_or(base.chat);
        let (bubble_out_text, bubble_out_muted) =
            if bubble_out_hex == base.bubble_out && seed.is_none() {
                (
                    rgb(tone(0xffffff, 0xffffff, 0x38201f, 0xffe8e5)),
                    rgb(tone(0xf1f6ff, 0xe6efff, 0x582726, 0xf9d5d3)),
                )
            } else {
                contrast_text_for(bubble_out_hex)
            };
        let (bubble_in_text, bubble_in_muted) = if bubble_in_hex == base.bubble_in {
            let meta = if seed.is_some() {
                readable_tint(muted, rgb(bubble_in_hex), text)
            } else {
                rgb(tone(0x526177, 0xbec6d4, 0x6d4746, 0xd2b3b0))
            };
            (text, meta)
        } else {
            contrast_text_for(bubble_in_hex)
        };
        let (attachment_text, attachment_muted) = if attachment_hex == base.chat {
            (text, muted)
        } else {
            contrast_text_for(attachment_hex)
        };
        let line = rgba(tone(0x1a233421, 0xfafaff20, 0x67302e32, 0xe6b9b838));
        let hover = rgba(tone(0x181f360d, 0xffffff0d, 0x6b252510, 0xffffff0b));

        // Shared frame (01). Keep the role assignments identical for every color source.
        Self {
            window_radius: 0.,
            metrics: Default::default(),
            bg: rgb(base.chat),
            chat_bg: rgb(base.chat),
            sidebar: frame,
            surface: frame,
            titlebar: frame,
            surface_alt: controls,
            tabs: controls,
            tabs_border: rgba(tone(0x141c2c14, 0xffffff11, 0x67302e20, 0xffeae71f)),
            item_hover: frame.blend(hover),
            item_active: accent,
            soft,
            tint,
            outline: rgba(tone(0x18223838, 0xeff0fa35, 0x67302e4d, 0xfab8b34b)),
            border: frame.blend(line),
            divider: line,
            text,
            muted,
            accent,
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
            online: rgb(tone(0x087851, 0x35d594, 0x116e34, 0x4ade80)),
            success: rgb(0x10b77a),
            danger: rgb(tone(0xcf3e50, 0xff7f8e, 0xb3261e, 0xf2b8b5)),
            badge_bg: rgb(base.badge_bg),
            bot_badge: rgb(base.bot_badge),
            modal_backdrop: rgba(tone(0x07183152, 0x000000aa, 0x130c0c66, 0x000000aa)),
            accent_hex,
            bubble_out_hex,
            bubble_in_hex,
            attachment_hex,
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
                rgb(if dark { 0x275abe } else { 0x2461dd })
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
    fn matching_manual_accent_keeps_selection_visible() {
        for (theme, color) in [(ThemePref::Dark, "#232325"), (ThemePref::Light, "#eff0f2")] {
            let p = Palette::resolve(
                theme,
                false,
                CustomColors {
                    accent: Some(color),
                    ..Default::default()
                },
            );
            assert_eq!(p.accent, p.sidebar);
            assert_ne!(p.soft, p.sidebar);
            for surface in [p.sidebar, p.tabs] {
                let (fill, label) = p.selection_fill(surface);
                assert_ne!(fill, surface);
                assert_ne!(label, fill);
            }
        }
    }

    #[test]
    fn built_in_colors_match_the_shared_frame_design() {
        use ThemePref::*;
        for (pref, dark, frame, chat, controls, incoming, outgoing, accent, selected) in [
            (
                Light, true, 0xeff0f2, 0xfafafb, 0xe2e4e8, 0xe6eefb, 0x2461dd, 0x2263ed, 0xc9ddff,
            ),
            (
                Dark, false, 0x232325, 0x18181a, 0x303033, 0x2b2e34, 0x275abe, 0x8ab7ff, 0x334568,
            ),
            (
                RoseWhite, true, 0xfff0ef, 0xfff8f7, 0xfee9e8, 0xf9e3e2, 0xe89694, 0xf3a4a1,
                0xffc9c6,
            ),
            (
                RoseBlack, false, 0x1a1111, 0x130c0c, 0x281d1c, 0x302222, 0x764543, 0xac5c59,
                0x5d3538,
            ),
        ] {
            let p = Palette::resolve(pref, dark, CustomColors::default());
            assert_eq!(p.surface, rgb(frame));
            assert_eq!(p.chat_bg, rgb(chat));
            assert_eq!(p.tabs, rgb(controls));
            assert_eq!(p.bubble_in, rgb(incoming));
            assert_eq!(p.bubble_out, rgb(outgoing));
            assert_eq!(p.accent, rgb(accent));
            assert_eq!(p.soft, rgb(selected));
        }
    }

    #[test]
    fn shared_frame_uses_the_same_fill_groups_in_every_theme() {
        use ThemePref::*;
        for pref in [System, Light, Dark, RoseWhite, RoseBlack] {
            for dark in [false, true] {
                for material_seed in [None, Some(0x177060), Some(0xff00ff), Some(0xffffff)] {
                    let p = Palette::resolve(
                        pref,
                        dark,
                        CustomColors {
                            material_seed,
                            ..Default::default()
                        },
                    );
                    assert_eq!(p.titlebar, p.sidebar);
                    assert_eq!(p.surface, p.sidebar);
                    assert_eq!(p.tabs, p.surface_alt);
                    assert_eq!(p.attachment_bg, p.chat_bg);
                    assert_ne!(p.surface, p.chat_bg);
                    assert_ne!(p.tabs, p.surface);
                    assert_ne!(p.tabs, p.chat_bg);
                    assert_ne!(p.bubble_in, p.chat_bg);
                    assert_ne!(p.bubble_out, p.chat_bg);
                    assert_ne!(p.accent, p.bubble_out);
                    assert_ne!(p.soft, p.sidebar);
                    assert!(p.divider.a > 0.);
                    let light_to_dark = luminance(p.chat_bg) > luminance(p.surface);
                    assert_eq!(light_to_dark, !pref.is_dark(dark));
                    assert_eq!(light_to_dark, luminance(p.surface) > luminance(p.tabs));
                    for (fg, bg) in [
                        (p.online, p.surface),
                        (p.muted, p.tabs),
                        (p.tint, p.soft),
                        (p.bubble_in_muted, p.bubble_in),
                        (p.bubble_out_muted, p.bubble_out),
                        (p.attachment_muted, p.attachment_bg),
                    ] {
                        let a = luminance(fg) + 0.05;
                        let b = luminance(bg) + 0.05;
                        assert!(a.max(b) / a.min(b) >= 4.5, "{fg:?} on {bg:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn manual_colors_leave_the_frame_and_controls_intact() {
        for dark in [false, true] {
            let defaults = Palette::resolve(ThemePref::System, dark, CustomColors::default());
            let p = Palette::resolve(
                ThemePref::System,
                dark,
                CustomColors {
                    accent: Some("#ffaa66"),
                    bubble_in: Some("#335577"),
                    bubble_out: Some("#441122"),
                    attachment: Some("#223344"),
                    ..Default::default()
                },
            );
            assert_eq!(p.surface, defaults.surface);
            assert_eq!(p.sidebar, defaults.sidebar);
            assert_eq!(p.tabs, defaults.tabs);
            assert_eq!(p.chat_bg, defaults.chat_bg);
            assert_eq!(p.accent, rgb(0xffaa66));
            assert_eq!(p.bubble_in, rgb(0x335577));
            assert_eq!(p.bubble_out, rgb(0x441122));
            assert_eq!(p.attachment_bg, rgb(0x223344));

            let accent_only = Palette::resolve(
                ThemePref::System,
                dark,
                CustomColors {
                    accent: Some("#ffaa66"),
                    ..Default::default()
                },
            );
            assert_eq!(accent_only.bubble_out, defaults.bubble_out);
            assert_eq!(accent_only.bubble_in, defaults.bubble_in);
            assert_eq!(accent_only.attachment_bg, defaults.chat_bg);
        }
    }

    #[test]
    fn rose_has_fixed_colors_and_readable_controls() {
        for (pref, bg, accent) in [
            (ThemePref::RoseWhite, 0xfff8f7, 0xf3a4a1),
            (ThemePref::RoseBlack, 0x130c0c, 0xac5c59),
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
            assert_eq!(background(ThemePref::Dark, dark), rgb(0x18181a));
            assert_eq!(background(ThemePref::Light, dark), rgb(0xfafafb));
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
        assert_ne!(mat.bg, rgb(0x18181a));
    }
}
