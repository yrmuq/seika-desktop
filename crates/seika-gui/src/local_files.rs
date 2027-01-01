use super::{ChatMessage, ChatSummary, ConfirmAction, SeikaApp, Uuid};
use seika_core::config::FileButtonGrant;
use std::path::Path;
use std::process::{Command, Stdio};

/// Decode exactly once. Never resolve a host, normalize traversal or treat a path as a URL.
pub(crate) fn local_button_path(raw: &str) -> Option<String> {
    let path = raw.strip_prefix("file:///")?;
    if raw.len() > 2048 || path.contains(['?', '#', '\\']) {
        return None;
    }
    for (i, _) in path.match_indices('%') {
        let pair = path.get(i + 1..i + 3)?;
        if !pair.bytes().all(|b| b.is_ascii_hexdigit()) || pair.eq_ignore_ascii_case("2f") {
            return None;
        }
    }
    let decoded = percent_encoding::percent_decode_str(path)
        .decode_utf8()
        .ok()?;
    if decoded.split('/').any(|p| matches!(p, "" | "." | ".."))
        || decoded.chars().any(|c| {
            c.is_control() || matches!(c, '\\' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
    {
        return None;
    }
    Some(format!("/{decoded}"))
}

#[derive(Clone)]
pub(crate) enum ButtonTarget {
    Web(String),
    File { message: Uuid, url: String },
}

impl ButtonTarget {
    pub(crate) fn parse(
        url: &str,
        message: &ChatMessage,
        chat: &ChatSummary,
        viewer: Option<Uuid>,
    ) -> Option<Self> {
        if let Some(web) = crate::preview::web_url(url) {
            return Some(Self::Web(web.into()));
        }
        chat.owned_bot_sender(message, viewer?)?;
        local_button_path(url)?;
        Some(Self::File {
            message: message.id,
            url: url.to_owned(),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FileRequest {
    grant: FileButtonGrant,
    message: Uuid,
    url: String,
    pub(crate) name: String,
    pub(crate) path: String,
}

impl SeikaApp {
    fn file_request(&self, id: Uuid, url: &str) -> Option<FileRequest> {
        let user = self.session.as_ref()?.user.id;
        let chat = self
            .chats
            .iter()
            .find(|c| Some(c.id) == self.selected_chat_id)?;
        let msg = self.messages.iter().find(|m| m.id == id)?;
        let bot = chat.owned_bot_sender(msg, user)?;
        if !msg.buttons.iter().any(|b| b.url == url) {
            return None;
        }
        Some(FileRequest {
            grant: FileButtonGrant {
                server: self.client.as_ref()?.base_url().to_owned(),
                user,
                bot: bot.bot_id,
            },
            message: id,
            name: bot.name.clone(),
            url: url.to_owned(),
            path: local_button_path(url)?,
        })
    }

    pub(crate) fn click_local_file(&mut self, message: Uuid, url: &str) {
        if !self.chat_unobstructed() {
            return;
        }
        let Some(request) = self.file_request(message, url) else {
            return;
        };
        if self.config.file_button_grants.contains(&request.grant) {
            self.launch_local_file(request.path);
        } else {
            self.ask_confirmation(ConfirmAction::OpenLocalFile(request));
        }
    }

    pub(super) fn approve_local_file(&mut self, request: FileRequest) {
        // The user, chat or message may have changed while the dialog was open.
        if self.file_request(request.message, &request.url).as_ref() != Some(&request) {
            return;
        }
        if !self.config.file_button_grants.contains(&request.grant) {
            self.config.file_button_grants.push(request.grant);
            self.persist_session();
        }
        self.launch_local_file(request.path);
    }

    fn launch_local_file(&mut self, path: String) {
        self.background(async move {
            // A sleeping network mount must not stall rendering or calls.
            let opened = tokio::task::spawn_blocking(move || open_document(Path::new(&path)))
                .await
                .unwrap_or(false);
            move |app: &mut Self| {
                if !opened {
                    app.error_banner = Some(format!("[SEIKA-DESK-5018] {}", app.i18n.t(485)));
                }
            }
        });
    }
}

fn open_document(path: &Path) -> bool {
    let Ok(file) = path.canonicalize() else {
        return false;
    };
    if !file.is_file()
        || file
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("desktop"))
    {
        return false;
    }
    // Pass an absolute path as a single argument to the system's document handler, never a shell.
    let mut command = Command::new("gio");
    if std::env::var_os("APPIMAGE").is_some() {
        command.env_remove("LD_LIBRARY_PATH");
    }
    command
        .arg("open")
        .arg(file)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn file_button_requires_the_exact_owner_chat_and_sender() {
        let (owner, bot, dm) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
        let mut chat: ChatSummary = serde_json::from_value(json!({
            "id":dm,"kind":"direct","governance_mode":"direct","is_bot_dm":true,
            "bots":[{"bot_id":bot,"owner_id":owner,"name":"Downloads"}]
        }))
        .unwrap();
        let mut msg: ChatMessage = serde_json::from_value(json!({
            "id":Uuid::now_v7(),"chat_id":dm,"sender_bot_id":bot,"created_at":chrono::Utc::now()
        }))
        .unwrap();
        let raw = "file:///mnt/nas/%D0%AF%20%5B12%5D.mkv";
        assert!(matches!(
            ButtonTarget::parse(raw, &msg, &chat, Some(owner)),
            Some(ButtonTarget::File { .. })
        ));
        assert!(ButtonTarget::parse(raw, &msg, &chat, None).is_none());
        assert!(ButtonTarget::parse(raw, &msg, &chat, Some(Uuid::now_v7())).is_none());
        assert!(ButtonTarget::parse("javascript:alert(1)", &msg, &chat, Some(owner)).is_none());
        chat.kind = "group".into();
        assert!(ButtonTarget::parse(raw, &msg, &chat, Some(owner)).is_none());
        assert!(matches!(
            ButtonTarget::parse("https://example.org", &msg, &chat, None),
            Some(ButtonTarget::Web(_))
        ));
        chat.kind = "direct".into();
        msg.sender_user_id = Some(owner);
        assert!(ButtonTarget::parse(raw, &msg, &chat, Some(owner)).is_none());
        msg.sender_user_id = None;
        msg.sender_bot_id = Some(Uuid::now_v7());
        assert!(ButtonTarget::parse(raw, &msg, &chat, Some(owner)).is_none());
        msg.sender_bot_id = Some(bot);
        msg.chat_id = Uuid::now_v7();
        assert!(ButtonTarget::parse(raw, &msg, &chat, Some(owner)).is_none());
    }

    #[test]
    fn only_plain_absolute_local_paths_are_decoded_once() {
        assert_eq!(
            local_button_path("file:///mnt/nas/%D0%AF%20%5B12%5D%252F.mkv").as_deref(),
            Some("/mnt/nas/Я [12]%2F.mkv")
        );
        for bad in [
            "file://other/private",
            "file:////host/path",
            "file:///dir/%2e%2e/f",
            "file:///dir%2fother",
            "file:///one%00",
            "file:///x%0a",
            "file:///x#y",
            "file:///x?q",
            "file:///a%FF",
            "file:///a%5cb",
            "file:///a%",
            "file:///a%E2%80%AE",
        ] {
            assert!(local_button_path(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn executable_launchers_and_directories_are_not_documents() {
        let dir = tempfile::tempdir().unwrap();
        let launcher = dir.path().join("Example.desktop");
        std::fs::write(&launcher, b"").unwrap();
        assert!(!open_document(dir.path()));
        assert!(!open_document(&launcher));
        assert!(!open_document(&dir.path().join("missing.mkv")));
    }
}
