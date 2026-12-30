use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use crate::config::LanguagePref;

#[derive(Debug, Clone)]
pub struct Catalog {
    pub code: String,
    pub name: String,
    pub entries: HashMap<u32, String>,
}

impl Catalog {
    pub fn parse(raw: &str) -> Self {
        let text = raw.strip_prefix('\u{feff}').unwrap_or(raw);
        let mut code = String::from("en");
        let mut name = String::from("English");
        let mut entries = HashMap::new();

        for line in text.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Some(meta) = trimmed.strip_prefix(';') {
                if let Some((k, v)) = meta.split_once('=') {
                    match k.trim() {
                        "code" => code = v.trim().to_string(),
                        "name" => name = v.trim().to_string(),
                        _ => {}
                    }
                }
                continue;
            }
            if let Some((id_part, rest)) = trimmed.split_once('=')
                && let Ok(id) = id_part.trim().parse::<u32>()
            {
                let translated = match rest.split_once('=') {
                    Some((_orig, trans)) => trans.trim(),
                    None => rest.trim(),
                };
                if !translated.is_empty() {
                    entries.insert(id, translated.to_string());
                }
            }
        }
        Self {
            code,
            name,
            entries,
        }
    }

    pub fn resolve<'a>(&'a self, fallback: &'a Catalog, id: u32) -> &'a str {
        match (self.entries.get(&id), fallback.entries.get(&id)) {
            (Some(val), Some(en)) if placeholders_match(en, val) => val.as_str(),
            (Some(val), None) => val.as_str(),
            (_, Some(en)) => en.as_str(),
            (None, None) => "",
        }
    }
}

#[derive(Debug, Clone)]
pub struct Localizer {
    en: Catalog,
    active: Catalog,
}

impl Localizer {
    pub fn load(pref: LanguagePref) -> Self {
        let dir = find_languages_dir();
        let en = load_file(&dir, "English.ini")
            .unwrap_or_else(|| Catalog::parse(include_str!("../../../languages/English.ini")));
        let target = match pref {
            LanguagePref::En => "en",
            LanguagePref::Ru => "ru",
            LanguagePref::Auto => detect_env_language(),
        };
        let active = if target == "ru" {
            load_file(&dir, "Russian.ini")
                .unwrap_or_else(|| Catalog::parse(include_str!("../../../languages/Russian.ini")))
        } else {
            en.clone()
        };
        Self { en, active }
    }

    pub fn t(&self, id: u32) -> &str {
        self.active.resolve(&self.en, id)
    }

    pub fn t_fmt(&self, id: u32, pairs: &[(&str, &str)]) -> String {
        let mut out = self.t(id).to_string();
        for (k, v) in pairs {
            out = out.replace(&format!("{{{k}}}"), v);
        }
        out
    }
}

pub fn detect_env_language() -> &'static str {
    for key in ["LANGUAGE", "LC_ALL", "LC_MESSAGES", "LANG"] {
        if let Ok(val) = std::env::var(key)
            && !val.trim().is_empty()
        {
            return detect_system_language(Some(&val));
        }
    }
    "en"
}

pub fn detect_system_language(raw: Option<&str>) -> &'static str {
    if let Some(val) = raw {
        let first = val
            .split(':')
            .next()
            .unwrap_or(val)
            .trim()
            .to_ascii_lowercase();
        if first.starts_with("ru") {
            return "ru";
        }
    }
    "en"
}

fn find_languages_dir() -> PathBuf {
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        let bundled = dir.join("../share/seika/languages");
        if bundled.is_dir() {
            return bundled;
        }
    }
    for candidate in [
        "/app/share/seika/languages",
        "/usr/share/seika/languages",
        "languages",
    ] {
        let p = PathBuf::from(candidate);
        if p.is_dir() {
            return p;
        }
    }
    PathBuf::from("languages")
}

fn load_file(dir: &Path, filename: &str) -> Option<Catalog> {
    if filename.contains('/') || filename.contains('\\') || filename.contains("..") {
        return None;
    }
    let canon_dir = fs::canonicalize(dir).ok()?;
    let canon_file = fs::canonicalize(dir.join(filename)).ok()?;
    if !canon_file.starts_with(&canon_dir) {
        return None;
    }
    let raw = fs::read_to_string(canon_file).ok()?;
    Some(Catalog::parse(&raw))
}

fn placeholders_match(source: &str, translated: &str) -> bool {
    extract_placeholders(source) == extract_placeholders(translated)
}

fn extract_placeholders(text: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '{' {
            let mut name = String::new();
            while let Some(&next) = chars.peek() {
                chars.next();
                if next == '}' {
                    break;
                }
                name.push(next);
            }
            if !name.is_empty() {
                found.push(name);
            }
        }
    }
    found.sort();
    found
}
