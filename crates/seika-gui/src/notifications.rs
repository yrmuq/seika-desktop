use std::path::PathBuf;
use std::process::Stdio;

use seika_core::{APP_ID, APP_NAME};
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};
static REPLACEMENTS: LazyLock<Mutex<HashMap<String, u32>>> = LazyLock::new(Default::default);
const MAX_SUMMARY_CHARS: usize = 120;
const MAX_BODY_CHARS: usize = 400;

/// Sends a standard freedesktop desktop notification via session D-Bus (`gdbus call`).
/// Works natively on KDE Plasma and other Linux desktops without extra crates.
pub(crate) fn send(summary: &str, body: &str, priority: &str, key: Option<String>) {
    let summary_arg = gvariant_string(&truncate_chars(summary, MAX_SUMMARY_CHARS));
    let body_arg = gvariant_string(&escape_markup(&truncate_chars(body, MAX_BODY_CHARS)));
    let app_arg = gvariant_string(APP_NAME);
    let icon_arg = gvariant_string(&resolve_app_icon());
    let urgency = if matches!(priority, "critical" | "high") {
        2
    } else {
        1
    };
    let hints_arg = format!("{{'desktop-entry': <'{APP_ID}'>, 'urgency': <byte {urgency}>}}");

    std::thread::spawn(move || {
        let mut ids = key.as_ref().and_then(|_| REPLACEMENTS.lock().ok());
        let replace = key
            .as_ref()
            .and_then(|k| ids.as_ref()?.get(k))
            .copied()
            .unwrap_or(0)
            .to_string();
        let reply = crate::material::host_command("gdbus")
            .args([
                "call",
                "--session",
                "--dest",
                "org.freedesktop.Notifications",
                "--object-path",
                "/org/freedesktop/Notifications",
                "--method",
                "org.freedesktop.Notifications.Notify",
                &app_arg,
                &replace,
                &icon_arg,
                &summary_arg,
                &body_arg,
                "[]",
                &hints_arg,
                "5000",
            ])
            .stderr(Stdio::null())
            .output();
        if let (Some(key), Some(ids), Ok(out)) = (key, ids.as_mut(), reply)
            && out.status.success()
            && let Some(id) = String::from_utf8_lossy(&out.stdout)
                .split("uint32 ")
                .nth(1)
                .and_then(|v| v.split(',').next()?.parse().ok())
        {
            if ids.len() >= 256 {
                ids.clear()
            }
            ids.insert(key, id);
        }
    });
}

fn resolve_app_icon() -> String {
    let data_home = std::env::var_os("XDG_DATA_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME")
                .filter(|v| !v.is_empty())
                .map(|h| PathBuf::from(h).join(".local/share"))
        });

    if let Some(base) = data_home {
        let icon_path = base.join(format!("icons/hicolor/256x256/apps/{APP_ID}.png"));
        if icon_path.is_file()
            && let Some(path_str) = icon_path.to_str()
        {
            return path_str.to_string();
        }
    }
    APP_ID.to_string()
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    let mut chars = text.chars();
    let prefix: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{prefix}…")
    } else {
        prefix
    }
}

fn escape_markup(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(ch),
        }
    }
    out
}

fn gvariant_string(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for ch in text.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gvariant_string_escapes_special_chars_and_strips_controls() {
        assert_eq!(
            gvariant_string("Hi \"bot\"\\ok\nline\t2\u{0007}"),
            "\"Hi \\\"bot\\\"\\\\ok\\nline\\t2\""
        );
        assert_eq!(gvariant_string(""), "\"\"");
        assert_eq!(gvariant_string("--flag"), "\"--flag\"");
    }

    #[test]
    fn escape_markup_preserves_plain_text() {
        assert_eq!(escape_markup("a < b & c > d"), "a &lt; b &amp; c &gt; d");
    }

    #[test]
    fn truncate_chars_handles_utf8() {
        assert_eq!(truncate_chars("Привет мир", 6), "Привет…");
        assert_eq!(truncate_chars("Привет", 6), "Привет");
    }
}
