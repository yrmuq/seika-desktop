use gpui::{Rgba, rgb};
use seika_core::config::ThemePref;

#[derive(Debug, Clone, Copy)]
pub struct Palette {
    pub bg: Rgba,
    pub sidebar: Rgba,
    pub surface: Rgba,
    pub surface_alt: Rgba,
    pub border: Rgba,
    pub text: Rgba,
    pub muted: Rgba,
    pub accent: Rgba,
    pub accent_text: Rgba,
    pub success: Rgba,
    pub danger: Rgba,
    pub badge_bg: Rgba,
}

impl Palette {
    pub fn resolve(pref: ThemePref, system_dark: bool) -> Self {
        let dark = match pref {
            ThemePref::Dark => true,
            ThemePref::Light => false,
            ThemePref::System => system_dark,
        };
        if dark {
            Self {
                bg: rgb(0x0b0f17),
                sidebar: rgb(0x111722),
                surface: rgb(0x171f2e),
                surface_alt: rgb(0x1f2a3d),
                border: rgb(0x2a364d),
                text: rgb(0xe8eef8),
                muted: rgb(0x8d9db5),
                accent: rgb(0x3b82f6),
                accent_text: rgb(0xffffff),
                success: rgb(0x22c55e),
                danger: rgb(0xef4444),
                badge_bg: rgb(0x1e3a5f),
            }
        } else {
            Self {
                bg: rgb(0xf4f6fa),
                sidebar: rgb(0xeaeff6),
                surface: rgb(0xffffff),
                surface_alt: rgb(0xeff3f9),
                border: rgb(0xd0d9e6),
                text: rgb(0x111827),
                muted: rgb(0x526074),
                accent: rgb(0x2563eb),
                accent_text: rgb(0xffffff),
                success: rgb(0x16a34a),
                danger: rgb(0xdc2626),
                badge_bg: rgb(0xdbeafe),
            }
        }
    }
}
