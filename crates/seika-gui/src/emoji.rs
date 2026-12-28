//! Unicode emoji catalog backed by the Renovate-tracked `emojis` crate.
use std::sync::OnceLock;

pub(crate) const FONT: &str = "Seika Emoji";

pub(crate) struct EmojiCategory {
    pub(crate) group: emojis::Group,
    pub(crate) icon: &'static str,
    pub(crate) label_id: u32,
}

pub(crate) const CATEGORIES: &[EmojiCategory] = &[
    EmojiCategory {
        group: emojis::Group::SmileysAndEmotion,
        icon: "😀",
        label_id: 392,
    },
    EmojiCategory {
        group: emojis::Group::PeopleAndBody,
        icon: "👋",
        label_id: 65,
    },
    EmojiCategory {
        group: emojis::Group::AnimalsAndNature,
        icon: "🌿",
        label_id: 393,
    },
    EmojiCategory {
        group: emojis::Group::FoodAndDrink,
        icon: "🍕",
        label_id: 394,
    },
    EmojiCategory {
        group: emojis::Group::TravelAndPlaces,
        icon: "✈️",
        label_id: 395,
    },
    EmojiCategory {
        group: emojis::Group::Activities,
        icon: "⚽",
        label_id: 396,
    },
    EmojiCategory {
        group: emojis::Group::Objects,
        icon: "💡",
        label_id: 397,
    },
    EmojiCategory {
        group: emojis::Group::Symbols,
        icon: "❤️",
        label_id: 398,
    },
    EmojiCategory {
        group: emojis::Group::Flags,
        icon: "🚩",
        label_id: 399,
    },
];

pub(crate) struct EmojiEntry {
    pub(crate) glyph: &'static str,
    pub(crate) group: emojis::Group,
    pub(crate) search: String,
}

const HIDDEN_FELINES: &[&str] = &[
    "😺",
    "😸",
    "😹",
    "😻",
    "😼",
    "😽",
    "🙀",
    "😿",
    "😾",
    "🐱",
    "🐈",
    "🐈\u{200D}⬛",
    "🦁",
    "🐯",
    "🐅",
    "🐆",
];

const FELINE_WORDS: &[&str] = &[
    "cat", "cats", "kitten", "kitty", "lion", "tiger", "leopard", "panther", "jaguar", "cheetah",
    "puma", "lynx", "cougar", "bobcat", "ocelot", "feline",
];

fn is_hidden_feline(glyph: &str, group: emojis::Group, name: &str) -> bool {
    if HIDDEN_FELINES.contains(&glyph) {
        return true;
    }
    if !matches!(
        group,
        emojis::Group::SmileysAndEmotion | emojis::Group::AnimalsAndNature
    ) {
        return false;
    }
    name.split(|c: char| !c.is_ascii_alphanumeric())
        .any(|word| {
            let lower = word.to_ascii_lowercase();
            FELINE_WORDS.contains(&lower.as_str())
        })
}

pub(crate) fn catalog() -> &'static [EmojiEntry] {
    static ENTRIES: OnceLock<Vec<EmojiEntry>> = OnceLock::new();
    ENTRIES.get_or_init(|| {
        let mut out = Vec::with_capacity(2048);
        for e in emojis::iter() {
            if matches!(e.skin_tone(), Some(t) if t != emojis::SkinTone::Default) {
                continue;
            }
            let glyph = e.as_str();
            let group = e.group();
            let name = e.name();
            if is_hidden_feline(glyph, group, name) {
                continue;
            }
            let mut search = String::with_capacity(name.len() + 32);
            search.push_str(glyph);
            search.push(' ');
            search.push_str(&name.to_lowercase());
            for code in e.shortcodes() {
                search.push(' ');
                search.push_str(&code.replace('_', " ").to_lowercase());
            }
            out.push(EmojiEntry {
                glyph,
                group,
                search,
            });
        }
        out
    })
}

pub(crate) fn filter_entries(category: usize, query: &str) -> Vec<&'static EmojiEntry> {
    let clean = query.trim().to_lowercase().replace('ё', "е");
    if !clean.is_empty() {
        let tokens: Vec<&str> = clean.split_whitespace().collect();
        return catalog()
            .iter()
            .filter(|e| tokens.iter().all(|tok| e.search.contains(tok)))
            .collect();
    }
    let group = CATEGORIES
        .get(category)
        .map(|c| c.group)
        .unwrap_or(emojis::Group::SmileysAndEmotion);
    catalog().iter().filter(|e| e.group == group).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_loads_filters_felines_and_searches() {
        let all = catalog();
        assert!(all.len() > 1500);
        for (i, cat) in CATEGORIES.iter().enumerate() {
            let entries = filter_entries(i, "");
            assert!(entries.len() > 25);
            assert!(entries.iter().all(|e| e.group == cat.group));
        }
        assert!(filter_entries(0, "🇷🇺").iter().any(|e| e.glyph == "🇷🇺"));
        for banned in ["🐱", "😺", "🦁", "🐯", "🐆"] {
            assert!(all.iter().all(|e| e.glyph != banned));
        }
        let rockets = filter_entries(0, "rocket");
        assert!(rockets.iter().any(|e| e.glyph == "🚀"));
    }
}
