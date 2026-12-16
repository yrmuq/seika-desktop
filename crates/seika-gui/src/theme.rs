use gpui::{Rgba, rgb};
use seika_core::config::ThemePref;

#[derive(Debug, Clone, Copy)]
pub struct Palette {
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
    pub bubble_in: Rgba,
    pub success: Rgba,
    pub danger: Rgba,
    pub badge_bg: Rgba,
    pub bot_badge: Rgba,
    pub modal_backdrop: Rgba,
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
                bg: rgb(0x0e1621),
                chat_bg: rgb(0x0e1621),
                sidebar: rgb(0x17212b),
                surface: rgb(0x17212b),
                surface_alt: rgb(0x242f3d),
                item_hover: rgb(0x202b36),
                item_active: rgb(0x2b5278),
                border: rgb(0x101921),
                divider: rgb(0x293747),
                text: rgb(0xf5f5f5),
                muted: rgb(0x7f91a4),
                accent: rgb(0x5288c1),
                accent_text: rgb(0xffffff),
                bubble_out: rgb(0x2b5278),
                bubble_in: rgb(0x182533),
                success: rgb(0x4fae4e),
                danger: rgb(0xe53935),
                badge_bg: rgb(0x3e546a),
                bot_badge: rgb(0x7c5cbf),
                modal_backdrop: gpui::rgba(0x000000aa),
            }
        } else {
            Self {
                bg: rgb(0xf0f2f5),
                chat_bg: rgb(0xe7ebf0),
                sidebar: rgb(0xffffff),
                surface: rgb(0xffffff),
                surface_alt: rgb(0xf1f3f5),
                item_hover: rgb(0xf1f3f5),
                item_active: rgb(0x419fd9),
                border: rgb(0xdce1e8),
                divider: rgb(0xc8d2de),
                text: rgb(0x111827),
                muted: rgb(0x707579),
                accent: rgb(0x3390ec),
                accent_text: rgb(0xffffff),
                bubble_out: rgb(0xeeffde),
                bubble_in: rgb(0xffffff),
                success: rgb(0x22a854),
                danger: rgb(0xdc2626),
                badge_bg: rgb(0xe3f2fd),
                bot_badge: rgb(0x7c3aed),
                modal_backdrop: gpui::rgba(0x00000066),
            }
        }
    }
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
