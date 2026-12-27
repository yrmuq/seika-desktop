use std::process::{Command, Stdio};
use std::sync::Mutex;

static LAST_BADGE: Mutex<Option<(i64, bool)>> = Mutex::new(None);

/// Updates the KDE Plasma / Unity LauncherEntry taskbar badge on
/// `application://io.github.yrmuq.Seika.desktop` via session D-Bus (`gdbus emit`).
///
/// Deduplicates identical updates and runs asynchronously off the UI thread.
pub(crate) fn update_taskbar_badge(count: i64, urgent: bool) {
    let clamped = count.max(0);
    if let Ok(mut guard) = LAST_BADGE.lock() {
        if *guard == Some((clamped, urgent)) {
            return;
        }
        *guard = Some((clamped, urgent));
    }

    std::thread::spawn(move || {
        let visible = clamped > 0;
        let props = format!(
            "{{'count': <int64 {clamped}>, 'count-visible': <{visible}>, 'urgent': <{urgent}>}}"
        );
        let _ = Command::new("gdbus")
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
            .status();
    });
}
