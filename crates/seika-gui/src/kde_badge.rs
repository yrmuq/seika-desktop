use seika_core::models::ChatSummary;
use std::process::{Command, Stdio};
use std::sync::Mutex;

pub(crate) fn unread(chats: &[ChatSummary], now: i64) -> i64 {
    chats
        .iter()
        .filter(|chat| !chat.muted_at(now))
        .map(ChatSummary::unread_total)
        .sum()
}

type Badge = (i64, bool);

#[derive(Default)]
struct Updates {
    wanted: Option<Badge>,
    delivered: Option<Badge>,
    running: bool,
}

impl Updates {
    fn schedule(&mut self, value: Badge) -> bool {
        self.wanted = Some(value);
        if self.running || self.delivered == self.wanted {
            return false;
        }
        self.running = true;
        true
    }
}

static BADGES: std::sync::LazyLock<Mutex<Updates>> = std::sync::LazyLock::new(Default::default);

pub(crate) fn update_taskbar_badge(count: i64, urgent: bool) {
    if !BADGES
        .lock()
        .is_ok_and(|mut b| b.schedule((count.max(0), urgent)))
    {
        return;
    }
    std::thread::spawn(|| {
        let mut failures = 0;
        loop {
            let Some(value) = BADGES.lock().ok().and_then(|b| b.wanted) else {
                return;
            };
            let success = emit(value);
            {
                let Ok(mut state) = BADGES.lock() else { return };
                if success {
                    state.delivered = Some(value);
                }
                if state.wanted != Some(value) {
                    failures = 0;
                    continue;
                }
                if success || failures >= 2 {
                    state.running = false;
                    return;
                }
            }
            failures += 1;
            std::thread::sleep(std::time::Duration::from_millis(250 * failures));
        }
    });
}

fn emit((clamped, urgent): Badge) -> bool {
    let visible = clamped > 0;
    let props = format!(
        "{{'count': <int64 {clamped}>, 'count-visible': <{visible}>, 'urgent': <{urgent}>}}"
    );
    Command::new("gdbus")
        .args([
            "emit",
            "--session",
            "--object-path",
            "/io/github/yrmuq/Seika",
            "--signal",
            "com.canonical.Unity.LauncherEntry.Update",
            &format!("application://{}.desktop", seika_core::APP_ID),
            &props,
        ])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

#[test]
fn muted_chats_only_stop_contributing_to_the_taskbar() {
    let chat = |muted_until, unread_count, manual_unread| {
        serde_json::from_value(serde_json::json!({
            "id": uuid::Uuid::now_v7(), "kind":"direct", "governance_mode":"direct",
            "muted_until": muted_until, "unread_count": unread_count, "manual_unread": manual_unread
        }))
        .unwrap()
    };
    let mut chats = [
        chat(-1, 7, true),
        chat(120, 3, false),
        chat(0, 2, false),
        chat(0, 0, true),
    ];
    assert_eq!(unread(&chats[..2], 119), 0);
    assert_eq!(unread(&chats, 119), 3);
    assert_eq!(unread(&chats, 120), 6);
    assert_eq!(chats.iter().map(ChatSummary::unread_total).sum::<i64>(), 13);
    chats[0].muted_until = 0;
    assert_eq!(unread(&chats, 120), 13);
}

#[test]
fn latest_update_wins_even_if_matching_last_success() {
    let mut updates = Updates::default();
    assert!(updates.schedule((0, false)));
    updates.delivered = Some((0, false));
    updates.running = false;
    assert!(!updates.schedule((0, false)));
    assert!(updates.schedule((2, true)));
    assert!(!updates.schedule((0, false)));
    assert_eq!(updates.wanted, Some((0, false)));
    assert!(!updates.schedule((3, true)));
    updates.running = false;
    assert!(updates.schedule((3, true)));
}
