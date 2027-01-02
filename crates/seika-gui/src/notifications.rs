use seika_core::{APP_ID, APP_NAME};
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Condvar, LazyLock, Mutex};
use std::time::Duration;
use zbus::{blocking::connection::Builder, zvariant::Value};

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

pub(crate) fn send(summary: &str, body: &str, priority: &str, key: Option<String>) {
    let notice = Notice {
        summary: notification_text(summary, MAX_SUMMARY_CHARS),
        body: notification_text(body, MAX_BODY_CHARS),
        urgent: matches!(priority, "critical" | "high"),
        key,
    };
    if let Ok(mut pending) = QUEUE.pending.lock() {
        queue_notice(&mut pending, notice);
    }
    WORKER.call_once(|| {
        std::thread::spawn(|| {
            let mut delivery = Delivery::default();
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
                if let Err(error) = delivery.send(notice) {
                    report_error(&error);
                }
            }
        });
    });
    QUEUE.wake.notify_one();
}

enum NotificationId {
    Native(u32),
    Portal(String),
}

#[derive(Default)]
struct Delivery {
    ids: HashMap<String, NotificationId>,
}

impl Delivery {
    fn send(&mut self, notice: Notice) -> zbus::Result<()> {
        let bus = Builder::session()?
            .method_timeout(Duration::from_secs(4))
            .build()?;
        let previous = notice.key.as_ref().and_then(|key| self.ids.get(key));
        let id = if Path::new("/.flatpak-info").exists() || std::env::var_os("FLATPAK_ID").is_some()
        {
            // Keep the server, chat and bot collapse key private.
            let id = match previous {
                Some(NotificationId::Portal(id)) => id.clone(),
                _ => uuid::Uuid::now_v7().to_string(),
            };
            let fields = HashMap::from([
                ("title", Value::from(notice.summary.as_str())),
                ("body", Value::from(notice.body.as_str())),
                (
                    "priority",
                    Value::from(if notice.urgent { "urgent" } else { "normal" }),
                ),
            ]);
            bus.call_method(
                Some("org.freedesktop.portal.Desktop"),
                "/org/freedesktop/portal/desktop",
                Some("org.freedesktop.portal.Notification"),
                "AddNotification",
                &(&id, fields),
            )?;
            NotificationId::Portal(id)
        } else {
            let replace = match previous {
                Some(NotificationId::Native(id)) => *id,
                _ => 0u32,
            };
            let hints = HashMap::from([
                ("desktop-entry", Value::from(APP_ID)),
                (
                    "urgency",
                    Value::from(if notice.urgent { 2u8 } else { 1u8 }),
                ),
            ]);
            let reply = bus.call_method(
                Some("org.freedesktop.Notifications"),
                "/org/freedesktop/Notifications",
                Some("org.freedesktop.Notifications"),
                "Notify",
                &(
                    APP_NAME,
                    replace,
                    resolve_app_icon(),
                    notice.summary,
                    escape_markup(&notice.body),
                    Vec::<String>::new(),
                    hints,
                    5000i32,
                ),
            )?;
            NotificationId::Native(reply.body().deserialize()?)
        };
        if let Some(key) = notice.key {
            if self.ids.len() >= 256 && !self.ids.contains_key(&key) {
                self.ids.clear();
            }
            self.ids.insert(key, id);
        }
        Ok(())
    }
}

pub(crate) fn report_error(error: &zbus::Error) {
    // Service error descriptions can include private message content.
    match error {
        zbus::Error::MethodError(name, ..) => {
            tracing::warn!(%name, "[SEIKA-DESK-5019] Desktop notification rejected")
        }
        zbus::Error::InputOutput(e) => {
            tracing::warn!(kind = ?e.kind(), "[SEIKA-DESK-5020] Notification service unavailable")
        }
        _ => tracing::warn!("[SEIKA-DESK-5021] Desktop notification exchange failed"),
    }
}

pub(crate) fn check() -> zbus::Result<()> {
    let mut delivery = Delivery::default();
    for urgent in [false, true] {
        delivery.send(Notice {
            summary: APP_NAME.to_string(),
            body: "Test <1> & 2".to_string(),
            urgent,
            key: Some("delivery-check".to_string()),
        })?;
    }
    Ok(())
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

fn notification_text(text: &str, max_chars: usize) -> String {
    let mut chars = text
        .chars()
        .filter(|c| !c.is_control() || matches!(c, '\n' | '\r' | '\t'));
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
    fn notification_text_removes_invalid_controls_before_truncating() {
        assert_eq!(notification_text("a\0b\n\tc", 5), "ab\n\tc");
        assert_eq!(notification_text("Привет мир", 6), "Привет…");
        assert_eq!(notification_text("Привет", 6), "Привет");
    }

    #[test]
    fn escape_markup_preserves_plain_text() {
        assert_eq!(escape_markup("a < b & c > d"), "a &lt; b &amp; c &gt; d");
    }
}
