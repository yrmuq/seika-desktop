use std::path::PathBuf;
use std::process::Stdio;

use seika_core::{APP_ID, APP_NAME};
use std::collections::{HashMap, VecDeque};
use std::sync::Condvar;
use std::sync::{LazyLock, Mutex};

struct Notice {
    summary: String,
    body: String,
    urgent: bool,
    key: Option<String>,
}

fn queue_notice(queue: &mut VecDeque<Notice>, notice: Notice) {
    if notice.key.is_some() {
        queue.retain(|n| n.key != notice.key);
    }
    if queue.len() >= 64 {
        if let Some(i) = queue.iter().position(|n| !n.urgent) {
            queue.remove(i);
        } else if notice.urgent {
            queue.pop_front();
        } else {
            return;
        }
    }
    queue.push_back(notice);
}

#[derive(Default)]
struct Queue {
    pending: Mutex<VecDeque<Notice>>,
    wake: Condvar,
}
static QUEUE: LazyLock<Queue> = LazyLock::new(Queue::default);
static WORKER: std::sync::Once = std::sync::Once::new();

const MAX_SUMMARY_CHARS: usize = 120;
const MAX_BODY_CHARS: usize = 400;

/// Sends a standard freedesktop desktop notification via session D-Bus (`gdbus call`).
/// Works natively on KDE Plasma and other Linux desktops without extra crates.
pub(crate) fn send(summary: &str, body: &str, priority: &str, key: Option<String>) {
    let notice = Notice {
        summary: truncate_chars(summary, MAX_SUMMARY_CHARS),
        body: truncate_chars(body, MAX_BODY_CHARS),
        urgent: matches!(priority, "critical" | "high"),
        key,
    };
    if let Ok(mut pending) = QUEUE.pending.lock() {
        queue_notice(&mut pending, notice);
    }
    WORKER.call_once(|| {
        std::thread::spawn(|| {
            let mut ids = HashMap::new();
            loop {
                let notice = {
                    let Ok(guard) = QUEUE.pending.lock() else {
                        return;
                    };
                    let Ok(mut queue) = QUEUE.wake.wait_while(guard, |q| q.is_empty()) else {
                        return;
                    };
                    queue.pop_front().unwrap()
                };
                deliver(notice, &mut ids);
            }
        });
    });
    QUEUE.wake.notify_one();
}

fn deliver(notice: Notice, ids: &mut HashMap<String, u32>) {
    let urgency = if notice.urgent { 2 } else { 1 };
    let replace = notice
        .key
        .as_ref()
        .and_then(|k| ids.get(k))
        .copied()
        .unwrap_or_default();
    let reply = crate::material::host_command("gdbus")
        .args([
            "call",
            "--session",
            "--timeout",
            "4",
            "--dest",
            "org.freedesktop.Notifications",
            "--object-path",
            "/org/freedesktop/Notifications",
            "--method",
            "org.freedesktop.Notifications.Notify",
            &gvariant_string(APP_NAME),
            &replace.to_string(),
            &gvariant_string(&resolve_app_icon()),
            &gvariant_string(&notice.summary),
            &gvariant_string(&escape_markup(&notice.body)),
            "[]",
            &format!("{{'desktop-entry': <'{APP_ID}'>, 'urgency': <byte {urgency}>}}"),
            "5000",
        ])
        .stderr(Stdio::null())
        .output();
    if let (Some(key), Ok(out)) = (notice.key, reply)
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
    fn bounded_notice_queue_coalesces_groups_and_preserves_urgent() {
        let mut q = VecDeque::new();
        for i in 0..100 {
            queue_notice(
                &mut q,
                Notice {
                    summary: i.to_string(),
                    body: String::new(),
                    urgent: i == 0,
                    key: Some(i.to_string()),
                },
            );
        }
        queue_notice(
            &mut q,
            Notice {
                summary: "new".into(),
                body: String::new(),
                urgent: false,
                key: Some("99".into()),
            },
        );
        assert_eq!(q.len(), 64);
        assert!(q[0].urgent);
        assert_eq!(q.back().unwrap().summary, "new");
    }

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
