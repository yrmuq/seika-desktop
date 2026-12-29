use super::*;
use crate::preview::{Gallery, Source};
use gpui::{ClipboardEntry, TextLayout};
use seika_core::client::MessageWrite;
use seika_core::models::{MessageAttachment, Quote};
use serde::{Deserialize, Serialize};
use std::io;
use std::path::Path;

#[derive(Clone, Serialize, Deserialize)]
pub(crate) enum File {
    Local(PathBuf),
    Voice(Uuid),
    Pasted(Uuid, String),
    Remote(MessageAttachment),
}
impl File {
    pub(crate) fn path(&self, dir: &Path) -> Option<PathBuf> {
        match self {
            Self::Local(path) => Some(path.clone()),
            Self::Voice(id) => Some(dir.join(format!("voice-{id}.ogg"))),
            Self::Pasted(id, ext) if ["png", "jpg", "webp", "gif"].contains(&ext.as_str()) => {
                Some(dir.join(format!("{id}.{ext}")))
            }
            _ => None,
        }
    }
    pub fn details(&self, dir: &Path) -> (String, i64, Option<Source>) {
        if let Self::Remote(att) = self {
            return (
                att.filename.clone(),
                att.size_bytes,
                is_photo(&att.filename).then_some(Source::File(att.id)),
            );
        }
        let path = self.path(dir).unwrap_or_default();
        let name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string();
        let bytes = path.metadata().map_or(0, |m| m.len() as i64);
        let source = is_photo(&name).then_some(Source::Local(path));
        (name, bytes, source)
    }
}
pub(crate) fn is_photo(name: &str) -> bool {
    name.rsplit_once('.').is_some_and(|(_, ext)| {
        matches!(
            ext.to_ascii_lowercase().as_str(),
            "png" | "jpg" | "jpeg" | "gif" | "webp"
        )
    })
}

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct DraftShare {
    pub kind: String,
    pub id: Uuid,
    pub name: String,
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub avatar_url: Option<String>,
}

#[derive(Default, Serialize, Deserialize, Clone)]
pub(crate) struct Draft {
    pub text: String,
    pub files: Vec<File>,
    #[serde(default)]
    pub shares: Vec<DraftShare>,
    pub reply: Option<Uuid>,
    pub edit: Option<Uuid>,
    pub original: Option<Box<Draft>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    attempt: Option<(Uuid, String)>,
}

impl Draft {
    fn sync_text(&mut self, text: &str) {
        if self.text != text {
            self.attempt = None;
            self.text = text.to_owned();
        }
    }
    fn operation(&mut self) -> MessageWrite {
        if let Some(id) = self.edit {
            return MessageWrite::Edit(id);
        }
        let content =
            serde_json::to_string(&(&self.files, &self.shares, self.reply)).unwrap_or_default();
        let client_id = match &self.attempt {
            Some((id, old)) if *old == content => *id,
            _ => {
                let id = Uuid::now_v7();
                self.attempt = Some((id, content));
                id
            }
        };
        MessageWrite::Send {
            client_id,
            reply: self.reply,
        }
    }
}
#[derive(Default, Clone, Copy, Serialize, Deserialize, PartialEq)]
struct Anchor {
    id: Uuid,
    offset: f32,
}
#[derive(Default, Serialize, Deserialize)]
struct Saved {
    draft: Draft,
    anchor: Option<Anchor>,
}
fn draft_path(dir: &Path) -> PathBuf {
    let recovery = dir.join("recovery.json");
    if recovery.is_file() {
        recovery
    } else {
        dir.join("draft.json")
    }
}

fn persist(path: &Path, state: &Saved) -> io::Result<()> {
    let dir = path.parent().unwrap();
    std::fs::create_dir_all(dir)?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    serde_json::to_writer(&mut tmp, state)?;
    tmp.persist(path)?;
    Ok(())
}
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Popup {
    Paste(Point<Pixels>),
    Message(Point<Pixels>, Uuid),
    Delete(Uuid),
}
pub(crate) struct TextRow {
    pub line: usize,
    pub text: String,
    pub layout: TextLayout,
    pub links: Vec<(Range<usize>, String)>,
}
#[derive(Default)]
pub(crate) struct Selection {
    pub id: Uuid,
    pub start: (usize, usize),
    pub end: (usize, usize),
    pub dragging: bool,
}
impl Selection {
    pub fn range(&self, id: Uuid, row: usize, len: usize) -> Range<usize> {
        let lo = self.start.min(self.end);
        let hi = self.start.max(self.end);
        if id != self.id || row < lo.0 || row > hi.0 {
            return 0..0;
        }
        let from = if row == lo.0 { lo.1.min(len) } else { 0 };
        let to = if row == hi.0 { hi.1.min(len) } else { len };
        from..to
    }
}
async fn history_window(
    client: SeikaClient,
    chat: Uuid,
    mut cursor: Option<Uuid>,
    target: Option<Uuid>,
) -> seika_core::errors::ClientResult<(Vec<ChatMessage>, bool)> {
    let mut pages = Vec::new();
    loop {
        let mut page = client.message_page(chat, cursor, 101).await?;
        let more = page.len() > 100;
        if more {
            page.remove(0);
        }
        let first = page.first().map(|m| m.id);
        let reached = target.is_none_or(|t| first.is_none_or(|f| f <= t));
        pages.push(page);
        if !more || reached || first == cursor {
            return Ok((
                pages.into_iter().rev().flatten().collect(),
                more && first != cursor,
            ));
        }
        cursor = first;
    }
}

#[derive(Default)]
struct HistoryChanges {
    created: HashSet<Uuid>,
    changed: HashMap<Uuid, Option<ChatMessage>>,
}

impl HistoryChanges {
    fn record(&mut self, msg: &ChatMessage, created: bool) {
        if created {
            self.created.insert(msg.id);
        }
        if let Some(old) = self.changed.get(&msg.id)
            && old.as_ref().is_none_or(|old| !at_least_as_recent(msg, old))
        {
            return;
        }
        self.changed.insert(msg.id, Some(msg.clone()));
    }

    fn merge(mut self, rows: &mut Vec<ChatMessage>) {
        if self.changed.is_empty() {
            return;
        }
        rows.retain_mut(|row| {
            self.created.remove(&row.id);
            match self.changed.get(&row.id) {
                Some(None) => return false,
                Some(Some(new)) if at_least_as_recent(new, row) => *row = new.clone(),
                _ => {}
            }
            true
        });
        if !self.created.is_empty() {
            rows.extend(
                self.created
                    .into_iter()
                    .filter_map(|id| self.changed.get(&id)?.clone()),
            );
            rows.sort_by_key(|row| row.id);
        }
        for row in rows {
            if let Some(change) = row.reply.and_then(|id| self.changed.get(&id)) {
                row.quote = change.as_ref().map(|msg| Quote {
                    name: msg.sender_name.clone().unwrap_or_default(),
                    text: summary(msg),
                });
            }
        }
    }
}

fn at_least_as_recent(msg: &ChatMessage, old: &ChatMessage) -> bool {
    match (&msg.call_history, &old.call_history) {
        (Some(new), Some(old)) => new.supersedes(old),
        _ => msg.edited_at >= old.edited_at,
    }
}

#[derive(Default)]
struct RetryNotice(Option<String>);

impl RetryNotice {
    fn show(&mut self, banner: &mut Option<String>, message: String) {
        self.0 = Some(message.clone());
        *banner = Some(message);
    }

    fn resolved(&mut self, banner: &mut Option<String>) {
        if self.0.take() == *banner {
            *banner = None;
        }
    }
}

#[derive(Default)]
pub(crate) struct ChatUi {
    send_error: RetryNotice,
    save_error: RetryNotice,
    history_error: RetryNotice,
    pub voice: super::voice::State,
    pub waves: super::voice::Waves,
    pub gallery: Option<Gallery>,
    pub draft: Draft,
    pub dir: PathBuf,
    path: Option<PathBuf>,
    anchor: Option<Anchor>,
    pub away: bool,
    pub highlight: Option<(Uuid, Instant)>,
    pub animating: bool,
    pub restore: bool,
    pub last_position: Option<Pixels>,
    last_save: Option<Instant>,
    dirty: bool,
    pub(crate) loading: bool,
    pub(crate) preview_sizes: HashMap<Source, (f32, f32)>,
    changes: HistoryChanges,
    refresh_after_load: bool,
    retry_history: Option<Instant>,
    more: bool,
    pub rows: RefCell<HashMap<Uuid, Vec<TextRow>>>,
    pub selection: Selection,
    pub pending: HashMap<Uuid, oneshot::Receiver<Result<Option<ChatMessage>, String>>>,
}
impl ChatUi {
    pub(super) fn record_change(&mut self, msg: &ChatMessage, created: bool) {
        if self.loading {
            self.changes.record(msg, created);
        }
    }
    pub fn selected(&self) -> Option<String> {
        let rows = self.rows.borrow();
        let s = &self.selection;
        if s.start == s.end {
            return None;
        }
        let result = rows
            .get(&s.id)?
            .iter()
            .filter_map(|row| {
                let range = s.range(s.id, row.line, row.text.len());
                if range.is_empty() {
                    return None;
                }
                let mut part = String::new();
                let mut cursor = range.start;
                for (badge, raw) in &row.links {
                    if badge.end <= range.start || badge.start >= range.end {
                        continue;
                    }
                    if cursor < badge.start {
                        part.push_str(row.text.get(cursor..badge.start)?);
                    }
                    part.push_str(raw);
                    cursor = badge.end;
                }
                if cursor < range.end {
                    part.push_str(row.text.get(cursor..range.end)?);
                }
                Some(part)
            })
            .collect::<Vec<_>>()
            .join("\n");
        (!result.is_empty()).then_some(result)
    }
    pub fn drag_text(&mut self, point: Point<Pixels>) {
        let s = &mut self.selection;
        let rows = self.rows.borrow();
        if let Some(lines) = rows.get(&s.id)
            && let Some(row) = lines
                .iter()
                .find(|r| r.layout.bounds().bottom() >= point.y)
                .or_else(|| lines.last())
        {
            let at = row.layout.index_for_position(point).unwrap_or_else(|i| i);
            s.end = (row.line, at);
        }
    }
    pub fn clear_selection(&mut self) {
        self.selection = Selection::default();
    }
}

impl SeikaApp {
    pub(crate) fn save_chat(&mut self) {
        let Some(path) = &self.chat.path else { return };
        self.chat.draft.sync_text(&self.message_draft);
        let state = Saved {
            draft: self.chat.draft.clone(),
            anchor: self.chat.anchor,
        };
        self.chat.last_save = Some(Instant::now());
        if persist(path, &state).is_err() {
            self.chat.dirty = true;
            self.chat.save_error.show(
                &mut self.error_banner,
                format!("[SEIKA-DESK-5006] {}", self.i18n.t(299)),
            );
            return;
        }
        self.chat.save_error.resolved(&mut self.error_banner);
        self.chat.dirty = false;
    }

    pub(super) fn save_before_switch(&mut self) -> bool {
        self.save_chat();
        !self.chat.dirty || self.chat.path.is_none()
    }

    pub(super) fn replace_chats(&mut self, list: Vec<ChatSummary>) {
        let obsolete: Vec<_> = self
            .chats
            .iter()
            .filter(|old| {
                !list
                    .iter()
                    .any(|c| c.id == old.id && c.cleared_at == old.cleared_at)
            })
            .map(|c| c.id)
            .collect();
        for id in obsolete {
            self.forget_chat(id);
        }
        if self
            .incoming_call
            .as_ref()
            .is_some_and(|r| list.iter().any(|c| c.id == r.chat_id && c.muted()))
        {
            self.dismiss_incoming_call();
        }
        let me = self.session.as_ref().map(|session| session.user.id);
        let faces = list
            .iter()
            .filter(|chat| chat.kind == "direct" && !chat.is_bot_dm)
            .flat_map(|chat| chat.members.iter())
            .filter(|m| Some(m.user_id) != me && m.avatar_url.is_some())
            .map(|m| m.user_id)
            .collect();
        self.load_faces(faces);
        self.load_group_avatars(
            list.iter()
                .filter(|chat| chat.kind == "group" && chat.avatar_url.is_some())
                .map(|chat| chat.id)
                .collect(),
        );
        self.chats = list;
    }

    pub(crate) fn forget_chat(&mut self, id: Uuid) {
        self.missed_calls.remove(&id);
        if self.incoming_call.as_ref().is_some_and(|r| r.chat_id == id) {
            self.dismiss_incoming_call();
        }
        if self.selected_chat_id == Some(id) {
            self.close_photo();
            self.selected_chat_id = None;
            self.messages.clear();
            self.message_draft.clear();
            self.menus.message.clear();
            self.chat = ChatUi {
                pending: std::mem::take(&mut self.chat.pending),
                ..Default::default()
            };
            self.previews.clear(&mut self.retired_images);
            self.rich = Default::default();
            if self.active_modal.is_some() {
                self.finish_modal();
            }
        }
        if let Some(session) = &self.session {
            let path = AppConfig::config_path()
                .with_file_name("chats")
                .join(session.user.id.to_string())
                .join(id.to_string())
                .join("draft.json");
            let _ = std::fs::remove_file(path.with_file_name("recovery.json"));
            let _ = std::fs::remove_file(path);
        }
    }

    pub(super) fn open_chat_state(&mut self, id: Uuid) {
        self.close_photo();
        let pending = std::mem::take(&mut self.chat.pending);
        self.menus.message.clear();
        self.chat = ChatUi {
            pending,
            ..Default::default()
        };
        self.message_draft.clear();
        self.messages_scroll_handle = ScrollHandle::new();
        let Some(session) = self.session.as_ref() else {
            return;
        };
        let mut dir = AppConfig::config_path().with_file_name("chats");
        dir.push(session.user.id.to_string());
        dir.push(id.to_string());
        let path = draft_path(&dir);
        self.chat.dir = dir;
        let saved = match std::fs::read(&path) {
            Ok(bytes) => serde_json::from_slice::<Saved>(&bytes).ok(),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Some(Saved::default()),
            _ => None,
        };
        let Some(saved) = saved else {
            self.error_banner = Some(format!("[SEIKA-DESK-5007] {}", self.i18n.t(306)));
            self.chat.path = Some(self.chat.dir.join("recovery.json"));
            return;
        };
        self.chat.path = Some(path);
        self.chat.anchor = saved.anchor;
        self.chat.draft = saved.draft;
        self.message_draft.clone_from(&self.chat.draft.text);
    }

    pub(crate) fn busy(&self) -> bool {
        self.selected_chat_id
            .is_some_and(|id| self.chat.pending.contains_key(&id))
    }
    pub(crate) fn add_files(&mut self, paths: &[PathBuf]) {
        if self.busy() || self.selected_chat_id.is_none() {
            return;
        }
        for path in paths {
            if path.is_file() {
                if !self
                    .chat
                    .draft
                    .files
                    .iter()
                    .any(|file| matches!(file,File::Local(p) if p==path))
                {
                    self.chat.draft.files.push(File::Local(path.clone()));
                }
            } else {
                self.error_banner = Some(format!("[SEIKA-DESK-5008] {}", self.i18n.t(300)));
            }
        }
        self.select_field_end(ActiveField::MessageDraft);
        self.save_chat();
    }
    pub(crate) fn pick_files(&mut self) {
        if !self.busy()
            && let Some(paths) = rfd::FileDialog::new().pick_files()
        {
            self.add_files(&paths);
        }
    }
    pub(crate) fn paste(&mut self, cx: &mut Context<Self>) {
        self.menus.message.close();
        self.ensure_composer_focused_for_typing();
        let item = cx.read_from_clipboard();
        if self.active_field == ActiveField::MessageDraft
            && !self.busy()
            && (item.is_none()
                || item
                    .as_ref()
                    .and_then(|i| i.text())
                    .is_some_and(|s| s.starts_with('/')))
            && let Some(paths) = native_file_list(self.is_wayland_session())
        {
            self.add_files(&paths);
            return;
        }
        let Some(item) = item else {
            return;
        };
        if self.active_field == ActiveField::MessageDraft {
            if self.busy() {
                return;
            }
            for entry in item.entries() {
                match entry {
                    ClipboardEntry::ExternalPaths(p) => {
                        self.add_files(p.paths());
                        return;
                    }
                    ClipboardEntry::Image(img) => {
                        if self.paste_image(&img.bytes).is_err() {
                            self.error_banner =
                                Some(format!("[SEIKA-DESK-5008] {}", self.i18n.t(300)));
                        }
                        return;
                    }
                    _ => {}
                }
            }
        }
        if let Some(text) = item.text() {
            if self.active_field == ActiveField::MessageDraft
                && let Some(paths) = file_urls(&text)
            {
                self.add_files(&paths);
                return;
            }
            self.insert_text_at_cursor(text.trim_end_matches(['\r', '\n']));
        }
    }
    fn paste_image(&mut self, bytes: &[u8]) -> io::Result<()> {
        let ext = match image::guess_format(bytes) {
            Ok(image::ImageFormat::Png) => "png",
            Ok(image::ImageFormat::Jpeg) => "jpg",
            Ok(image::ImageFormat::Gif) => "gif",
            Ok(image::ImageFormat::WebP) => "webp",
            _ => return Err(io::ErrorKind::InvalidData.into()),
        };
        let file = File::Pasted(Uuid::now_v7(), ext.into());
        let dir = &self.chat.dir;
        std::fs::create_dir_all(dir)?;
        let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
        use std::io::Write;
        tmp.write_all(bytes)?;
        tmp.persist(file.path(dir).unwrap())?;
        self.chat.draft.files.push(file);
        self.save_chat();
        Ok(())
    }
    pub(crate) fn remove_file(&mut self, i: usize) {
        if self.busy() || i >= self.chat.draft.files.len() {
            return;
        }
        let removed = self.chat.draft.files.remove(i);
        self.save_chat();
        cleanup(&self.chat.dir, &[removed]);
    }
    pub(crate) fn add_share(&mut self, share: DraftShare) {
        if self.busy() || self.selected_chat_id.is_none() {
            return;
        }
        if !self
            .chat
            .draft
            .shares
            .iter()
            .any(|s| s.kind == share.kind && s.id == share.id)
        {
            self.chat.draft.shares.push(share);
            self.save_chat();
        }
    }
    pub(crate) fn remove_share(&mut self, i: usize) {
        if self.busy() || i >= self.chat.draft.shares.len() {
            return;
        }
        self.chat.draft.shares.remove(i);
        self.save_chat();
    }
    pub(crate) fn compose_for(&mut self, id: Uuid, edit: bool) {
        if self.busy() {
            return;
        }
        let Some(msg) = self.messages.iter().find(|m| m.id == id).cloned() else {
            return;
        };
        if self.chat.draft.edit.is_some() {
            self.cancel_context();
        }
        if edit {
            self.chat.draft.sync_text(&self.message_draft);
            let original = Box::new(std::mem::take(&mut self.chat.draft));
            self.message_draft = msg.body;
            self.chat.draft = Draft {
                edit: Some(id),
                files: msg.attachments.into_iter().map(File::Remote).collect(),
                shares: msg
                    .shares
                    .into_iter()
                    .map(|s| DraftShare {
                        kind: s.kind,
                        id: s.id,
                        name: s.name.unwrap_or_default(),
                        username: s.username.unwrap_or_default(),
                        avatar_url: s.avatar_url,
                    })
                    .collect(),
                original: Some(original),
                ..Default::default()
            };
        } else {
            self.chat.draft.reply = Some(id);
        }
        self.select_field_end(ActiveField::MessageDraft);
        self.save_chat();
    }
    pub(crate) fn cancel_context(&mut self) {
        if self.busy() {
            return;
        }
        if let Some(original) = self.chat.draft.original.take() {
            cleanup(&self.chat.dir, &self.chat.draft.files);
            self.chat.draft = *original;
            self.message_draft.clone_from(&self.chat.draft.text);
        } else {
            self.chat.draft.reply = None;
        }
        self.save_chat();
        self.select_field_end(ActiveField::MessageDraft);
    }

    pub(crate) fn send_current_message(&mut self) {
        let (Some(client), Some(chat)) = (self.client.clone(), self.selected_chat_id) else {
            return;
        };
        if self.chat.voice.recording()
            || self.busy()
            || (self.message_draft.trim().is_empty()
                && self.chat.draft.files.is_empty()
                && self.chat.draft.shares.is_empty())
        {
            return;
        }
        self.chat.draft.sync_text(&self.message_draft);
        let operation = self.chat.draft.operation();
        self.save_chat();
        if self.chat.dirty {
            return;
        }
        let draft = self.chat.draft.clone();
        let dir = self.chat.dir.clone();
        let (tx, rx) = oneshot::channel();
        self.chat.pending.insert(chat, rx);
        self.finish_typing(chat);
        self.rt.spawn(async move {
            let result = async {
                let mut ids = Vec::new();
                for file in &draft.files {
                    if let File::Remote(att) = file {
                        ids.push(att.id);
                    } else if let Some(path) = file.path(&dir) {
                        ids.push(client.upload_file(chat, &path).await?.id);
                    } else {
                        return Err(seika_core::errors::ClientError::new(
                            "SEIKA-DESK-5008",
                            "Invalid file",
                        ));
                    }
                }
                let shares: Vec<(String, Uuid)> = draft
                    .shares
                    .iter()
                    .map(|s| (s.kind.clone(), s.id))
                    .collect();
                client
                    .write_draft(chat, &draft.text, &ids, &shares, operation)
                    .await
            }
            .await;
            let _ = tx.send(result.map_err(|e| e.code.to_string()));
        });
    }

    fn poll_send(&mut self) -> bool {
        let Some((chat, result)) =
            self.chat
                .pending
                .iter_mut()
                .find_map(|(&chat, rx)| match rx.try_recv() {
                    Ok(msg) => Some((chat, msg)),
                    Err(oneshot::error::TryRecvError::Empty) => None,
                    Err(_) => Some((chat, Err("SEIKA-DESK-2001".into()))),
                })
        else {
            return false;
        };
        self.chat.pending.remove(&chat);
        let open = self.selected_chat_id == Some(chat);
        let msg = match result {
            Ok(m) => m,
            Err(code) => {
                let label = if code == "SEIKA-SRV-2008" {
                    303
                } else if self.chat.draft.edit.is_some() {
                    313
                } else {
                    312
                };
                let message = format!("[{code}] {}", self.i18n.t(label));
                if open {
                    self.chat.send_error.show(&mut self.error_banner, message);
                } else {
                    self.error_banner = Some(message);
                }
                return true;
            }
        };
        if open {
            self.chat.send_error.resolved(&mut self.error_banner);
            let mut draft = std::mem::take(&mut self.chat.draft);
            cleanup(&self.chat.dir, &draft.files);
            self.chat.draft = draft.original.take().map(|d| *d).unwrap_or_default();
            self.message_draft.clone_from(&self.chat.draft.text);
            self.select_field_end(ActiveField::MessageDraft);
            self.save_chat();
        } else if let Some(session) = &self.session {
            let dir = AppConfig::config_path()
                .with_file_name("chats")
                .join(session.user.id.to_string())
                .join(chat.to_string());
            let path = draft_path(&dir);
            if let Ok(bytes) = std::fs::read(&path)
                && let Ok(mut state) = serde_json::from_slice::<Saved>(&bytes)
            {
                cleanup(&dir, &state.draft.files);
                state.draft = state.draft.original.take().map(|d| *d).unwrap_or_default();
                if persist(&path, &state).is_err() {
                    self.error_banner = Some(format!("[SEIKA-DESK-5006] {}", self.i18n.t(299)));
                }
            }
        }
        let Some(msg) = msg else {
            self.refresh_chat_list();
            return true;
        };
        if msg.edited_at.is_some() {
            self.update_message(msg);
        } else {
            self.preview_message(&msg);
            if open {
                self.chat.record_change(&msg, true);
                if !self.messages.iter().any(|m| m.id == msg.id) {
                    self.messages.push(msg);
                }
                self.follow_bottom();
            }
        }
        true
    }

    fn preview_message(&mut self, msg: &ChatMessage) {
        if let Some(chat) = self.chats.iter_mut().find(|c| c.id == msg.chat_id)
            && chat.last_message_at.is_none_or(|t| t <= msg.created_at)
        {
            chat.last_call_history = None;
            chat.last_message_at = Some(msg.created_at);
            chat.last_message_preview = Some(summary(msg).chars().take(80).collect());
            chat.last_message_from_bot = msg.sender_bot_id.is_some();
            chat.last_message_is_mine = self
                .session
                .as_ref()
                .is_some_and(|s| Some(s.user.id) == msg.sender_user_id);
        }
    }
    pub(super) fn update_message(&mut self, msg: ChatMessage) {
        self.preview_message(&msg);
        if self.selected_chat_id != Some(msg.chat_id) {
            return;
        }
        self.chat.record_change(&msg, false);
        self.chat.clear_selection();
        for m in &mut self.messages {
            if m.reply == Some(msg.id) {
                m.quote = Some(Quote {
                    name: msg.sender_name.clone().unwrap_or_default(),
                    text: summary(&msg),
                });
            }
            if m.id == msg.id && msg.edited_at >= m.edited_at {
                *m = msg.clone();
            }
        }
    }
    pub(crate) fn confirm_delete(&mut self, id: Uuid) {
        if let (Some(client), Some(chat)) = (self.client.clone(), self.selected_chat_id) {
            self.request(
                ("delete-message", id),
                async move { client.delete_message(chat, id).await },
                move |app, ()| app.remove_message(chat, id),
            );
        }
    }
    pub(super) fn remove_message(&mut self, chat: Uuid, id: Uuid) {
        if self.selected_chat_id == Some(chat) {
            if self.chat.loading {
                self.chat.changes.changed.insert(id, None);
            }
            self.messages.retain(|m| m.id != id);
            for msg in &mut self.messages {
                if msg.reply == Some(id) {
                    msg.quote = None;
                }
            }
            self.chat.rows.borrow_mut().remove(&id);
            if self.messages.is_empty() {
                self.chat.anchor = None;
                self.chat.away = false;
                self.save_chat();
            }
            self.chat.clear_selection();
            self.menus.message.clear();
            if self.chat.draft.edit == Some(id) || self.chat.draft.reply == Some(id) {
                self.cancel_context();
            }
            self.close_photo();
        }
        self.refresh_chat_list();
    }
    pub(super) fn reload_messages(&mut self, client: &SeikaClient, id: Uuid) {
        if self.chat.loading {
            self.chat.refresh_after_load = true;
            return;
        }
        let target = [
            self.chat.anchor.map(|a| a.id),
            self.chat.draft.reply,
            self.chat.draft.edit,
            self.messages.first().map(|m| m.id),
        ]
        .into_iter()
        .flatten()
        .min();
        self.fetch_history(client.clone(), id, None, target, None);
    }

    fn fetch_history(
        &mut self,
        client: SeikaClient,
        id: Uuid,
        before: Option<Uuid>,
        target: Option<Uuid>,
        jump: Option<Uuid>,
    ) {
        self.history_generation += 1;
        let generation = self.history_generation;
        let (cancel, rx) = oneshot::channel();
        self.history_cancel = Some(cancel);
        self.chat.loading = true;
        self.chat.changes = HistoryChanges::default();
        let initial = self.messages.is_empty();
        let anchor = self.chat.anchor.map(|a| a.id);
        let external = self.config.external_images;
        self.background(async move {
            let result = tokio::select! {
                _ = rx => None,
                res = history_window(client,id,before,target) => Some(res),
            };
            let sizes = if initial && let Some(Ok((rows, _))) = &result {
                Some(crate::preview::initial_sizes(rows, anchor, external).await)
            } else {
                None
            };
            move |app: &mut Self| {
                let Some(result) = result else { return };
                if app.selected_chat_id != Some(id) || generation != app.history_generation {
                    return;
                }
                app.chat.loading = false;
                app.history_cancel = None;
                let changes = std::mem::take(&mut app.chat.changes);
                let refresh = std::mem::take(&mut app.chat.refresh_after_load);
                let Ok((mut rows, more)) = result else {
                    app.chat.retry_history = Some(Instant::now() + Duration::from_secs(5));
                    app.chat.history_error.show(
                        &mut app.error_banner,
                        format!("[SEIKA-DESK-2001] {}", app.i18n.t(304)),
                    );
                    return;
                };
                app.chat.history_error.resolved(&mut app.error_banner);
                app.chat.retry_history = None;
                if before.is_some() {
                    rows.append(&mut app.messages);
                }
                changes.merge(&mut rows);
                if let Some(sizes) = sizes {
                    app.chat.preview_sizes = sizes;
                }
                app.messages = rows;
                app.chat.more = more;
                // Never use measurements from the old page to read or position the new one.
                app.messages_scroll_handle = ScrollHandle::new();
                app.chat.restore = !app.messages.is_empty();
                app.fold.messages_bounce.reset();
                app.chat.last_position = None;
                if let Some(to) = jump {
                    app.highlight_message(to)
                } else if before.is_none() {
                    app.chat.away = app.chat.anchor.is_some();
                }
                if refresh && let Some(client) = app.client.clone() {
                    app.reload_messages(&client, id);
                }
            }
        });
    }

    fn older(&mut self, client: SeikaClient, chat: Uuid) {
        if self.chat.loading || self.chat.retry_history.is_some_and(|t| Instant::now() < t) {
            return;
        }
        if let Some(first) = self.messages.first().map(|m| m.id) {
            self.fetch_history(client, chat, Some(first), None, None)
        }
    }

    pub(crate) fn jump_to(&mut self, id: Uuid) {
        if self.chat.more
            && let Some(first) = self.messages.first().map(|m| m.id)
            && first > id
            && let (Some(client), Some(chat)) = (self.client.clone(), self.selected_chat_id)
        {
            self.fetch_history(client, chat, Some(first), Some(id), Some(id));
        } else {
            self.highlight_message(id)
        }
    }
    fn highlight_message(&mut self, id: Uuid) {
        if self.messages.iter().any(|m| m.id == id) {
            self.fold.messages_bounce.reset();
            self.chat.highlight = Some((id, Instant::now()));
            self.chat.anchor = Some(Anchor { id, offset: 24. });
            self.chat.restore = true;
            self.chat.animating = false;
            self.chat.dirty = true;
        }
    }
    pub(crate) fn follow_bottom(&mut self) {
        self.fold.messages_bounce.reset();
        self.chat.anchor = None;
        self.chat.dirty = true;
        self.chat.away = false;
        self.chat.restore = true;
        self.messages_scroll_handle.scroll_to_bottom();
    }
    pub(crate) fn reading_position(&self) -> Option<(usize, Pixels)> {
        let anchor = self.chat.anchor?;
        let ix = self
            .messages
            .partition_point(|m| m.id < anchor.id)
            .min(self.messages.len().checked_sub(1)?);
        Some((ix, px(anchor.offset)))
    }

    pub(super) fn visible_end(&self) -> Option<usize> {
        let h = &self.messages_scroll_handle;
        if self.chat.restore
            || !self.fold.message_search.trim().is_empty()
            || self.chat.animating
            || self.chat.gallery.is_some()
            || h.bounds().size.height <= px(0.)
        {
            return None;
        }
        let mut i = h.bottom_item().min(self.messages.len().checked_sub(1)?);
        if h.bounds_for_item(i)?.bottom() + h.offset().y > h.bounds().bottom() + px(1.) {
            i = i.checked_sub(1)?;
        }
        Some(i)
    }

    pub(super) fn tick_chat(&mut self) -> bool {
        let mut dirty = self.poll_send() | self.poll_gallery();
        if !self.chat.loading
            && self
                .chat
                .retry_history
                .is_some_and(|at| Instant::now() >= at)
            && let (Some(client), Some(id)) = (self.client.clone(), self.selected_chat_id)
        {
            self.chat.retry_history = None;
            self.reload_messages(&client, id);
        }
        if self.chat.dirty
            && self
                .chat
                .last_save
                .is_some_and(|t| t.elapsed() > Duration::from_secs(2))
        {
            self.save_chat();
        }
        if self
            .chat
            .highlight
            .is_some_and(|(_, t)| t.elapsed() >= Duration::from_millis(1300))
        {
            self.chat.highlight = None;
            dirty = true;
        }
        if self.sidebar_drag.is_some()
            || !self.fold.message_search.trim().is_empty()
            || self.blur_chat()
        {
            return dirty;
        }
        if self.selected_chat_id.is_none() || self.messages.is_empty() || self.expanded_chat() {
            if self.messages.is_empty() {
                self.chat.restore = false;
                self.chat.animating = false;
            }
            return dirty;
        }
        let h = self.messages_scroll_handle.clone();
        if h.children_count() != self.messages.len() || h.bounds().size.height <= px(0.) {
            return dirty;
        }
        let y = h.offset().y;
        let max = h.max_offset().y;
        let was_away = self.chat.away;
        if self.fold.messages_bounce.scrolling() {
            self.chat.restore = false;
            self.chat.animating = false;
            self.chat.last_position = Some(y);
            self.chat.away = max + y > px(3.);
            let top = h.top_item().min(self.messages.len() - 1);
            self.chat.anchor = if self.chat.away {
                h.bounds_for_item(top).map(|b| Anchor {
                    id: self.messages[top].id,
                    offset: (b.top() + y - h.bounds().top()).into(),
                })
            } else {
                None
            };
            self.chat.dirty = true;
            if self.chat.away
                && y >= px(-8.)
                && self.chat.more
                && let (Some(client), Some(chat)) = (self.client.clone(), self.selected_chat_id)
            {
                self.older(client, chat);
                self.fold.messages_bounce.reset();
            }
            return true;
        }
        if self.chat.animating {
            let left = max + y;
            if left <= px(2.) {
                self.chat.animating = false;
                self.follow_bottom();
            } else {
                let next = y - left * 0.18;
                h.set_offset(point(px(0.), next));
                self.fold.messages_bounce.snap_to(next.into());
            }
            return true;
        }
        let moved = self
            .chat
            .last_position
            .is_some_and(|prev| (prev - y).abs() > px(0.5));
        dirty |= std::mem::take(&mut self.chat.restore);
        self.chat.last_position = Some(y);
        self.chat.away = max + y > px(3.);
        let top = h.top_item().min(self.messages.len() - 1);
        if moved || self.chat.anchor.is_none() && self.chat.away {
            self.chat.anchor = if self.chat.away {
                h.bounds_for_item(top).map(|b| Anchor {
                    id: self.messages[top].id,
                    offset: (b.top() + y - h.bounds().top()).into(),
                })
            } else {
                None
            };
            self.chat.dirty = true;
            dirty = true;
        }
        if self.chat.away
            && y >= px(-8.)
            && self.chat.more
            && let (Some(client), Some(chat)) = (self.client.clone(), self.selected_chat_id)
        {
            self.older(client, chat);
            dirty = true;
        }
        if self.chat.dirty
            && self
                .chat
                .last_save
                .is_none_or(|t| t.elapsed() > Duration::from_millis(240))
        {
            self.save_chat();
        }
        dirty || was_away != self.chat.away
    }
}

pub(crate) fn summary(msg: &ChatMessage) -> String {
    let source = msg
        .title
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(msg.body.trim());
    if !source.is_empty() {
        crate::rich::plain_preview(source, "Spoiler", "Hidden")
            .chars()
            .take(240)
            .collect()
    } else if let Some(file) = msg.attachments.first() {
        file.filename.clone()
    } else if !msg.shares.is_empty() {
        "[Card]".into()
    } else {
        String::new()
    }
}
fn cleanup(dir: &Path, files: &[File]) {
    for file in files {
        if matches!(file, File::Pasted(..) | File::Voice(_))
            && let Some(path) = file.path(dir)
        {
            let _ = std::fs::remove_file(path);
        }
    }
}
// Some file managers advertise only text/uri-list, which GPUI may omit.
fn native_file_list(wayland: bool) -> Option<Vec<PathBuf>> {
    let mut command = std::process::Command::new("timeout");
    command.arg("1");
    if wayland {
        command.args(["wl-paste", "--no-newline", "--type", "text/uri-list"]);
    } else {
        command.args([
            "xclip",
            "-selection",
            "clipboard",
            "-out",
            "-target",
            "text/uri-list",
        ]);
    }
    let result = command.output().ok()?;
    if !result.status.success() {
        return None;
    }
    file_urls(std::str::from_utf8(&result.stdout).ok()?)
}
fn file_urls(text: &str) -> Option<Vec<PathBuf>> {
    let paths = text
        .lines()
        .filter(|s| !matches!(*s, "copy" | "cut" | ""))
        .map(|s| url::Url::parse(s).ok()?.to_file_path().ok())
        .collect::<Option<Vec<_>>>()?;
    (!paths.is_empty() && paths.iter().all(|p| p.is_file())).then_some(paths)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn selected_badges_copy_full_urls_even_when_partially_selected() {
        let id = Uuid::now_v7();
        let mut chat = ChatUi::default();
        chat.rows.get_mut().insert(
            id,
            vec![TextRow {
                line: 0,
                text: "a abc + xyz b".into(),
                layout: TextLayout::default(),
                links: vec![
                    (2..5, "https://abc.org/a".into()),
                    (8..11, "https://xyz.org/B".into()),
                ],
            }],
        );
        chat.selection = Selection {
            id,
            start: (0, 10),
            end: (0, 3),
            dragging: false,
        };
        assert_eq!(
            chat.selected().unwrap(),
            "https://abc.org/a + https://xyz.org/B"
        );
    }
    #[test]
    fn backwards_selection_is_limited_to_one_message() {
        let id = Uuid::now_v7();
        let selection = Selection {
            id,
            start: (3, 4),
            end: (1, 2),
            dragging: false,
        };
        assert_eq!(selection.range(id, 1, 6), 2..6);
        assert_eq!(selection.range(id, 2, 6), 0..6);
        assert_eq!(selection.range(id, 3, 6), 0..4);
        assert!(selection.range(id, 4, 6).is_empty());
        assert!(selection.range(Uuid::now_v7(), 2, 6).is_empty());
    }
    #[test]
    fn copied_files_decode_spaces_and_reject_mixed_text() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("Мой файл.txt");
        std::fs::write(&file, b"x").unwrap();
        let uri = url::Url::from_file_path(&file).unwrap();
        assert_eq!(
            file_urls(&format!("copy\r\n{uri}\r\n")).unwrap(),
            vec![file]
        );
        assert!(file_urls(&format!("text\n{uri}")).is_none());
        assert!(file_urls("https://example.org/a.png").is_none());
    }
    #[test]
    fn history_preserves_concurrent_sends_edits_and_deleted_quotes() {
        let chat = Uuid::now_v7();
        let message = |text| {
            serde_json::from_value::<ChatMessage>(serde_json::json!({
            "chat_id":chat, "id":Uuid::now_v7(), "body":text, "created_at":"2026-01-01T00:00:00Z"
        })).unwrap()
        };
        let mut first = message("before");
        let removed = message("gone");
        let mut reply = message("reply");
        reply.reply = Some(removed.id);
        reply.quote = Some(Quote {
            name: "Ada".into(),
            text: "gone".into(),
        });
        let recent = message("recent");
        let mut rows = vec![first.clone(), removed.clone(), reply, recent.clone()];
        let mut changes = HistoryChanges::default();
        first.body = "after".into();
        first.edited_at = Some(chrono::Utc::now());
        changes.record(&first, false);
        changes.changed.insert(removed.id, None);
        changes.record(&recent, true);
        changes.record(&message("new"), true);
        changes.merge(&mut rows);
        assert!(rows[1].quote.is_none());
        assert_eq!(
            rows.iter().map(|m| m.body.as_str()).collect::<Vec<_>>(),
            ["after", "reply", "recent", "new"]
        );
    }

    #[test]
    fn retry_clears_its_notice_without_erasing_other_failures() {
        let mut send = RetryNotice::default();
        let mut save = RetryNotice::default();
        let mut banner = None;
        send.show(&mut banner, "send".into());
        save.show(&mut banner, "save".into());
        send.resolved(&mut banner);
        assert_eq!(banner.as_deref(), Some("save"));
        save.resolved(&mut banner);
        assert!(banner.is_none());
        send.show(&mut banner, "send".into());
        send.resolved(&mut banner);
        assert!(banner.is_none());
    }
    #[test]
    fn retry_reuses_the_receipt_until_draft_changes() {
        let id = |d: &mut Draft| match d.operation() {
            MessageWrite::Send { client_id, .. } => client_id,
            _ => unreachable!(),
        };
        let mut draft = Draft::default();
        draft.sync_text("one");
        let first = id(&mut draft);
        let mut restored: Draft =
            serde_json::from_slice(&serde_json::to_vec(&draft).unwrap()).unwrap();
        restored.sync_text("one");
        assert_eq!(first, id(&mut restored));
        restored.sync_text("two");
        let second = id(&mut restored);
        assert_ne!(first, second);
        restored.reply = Some(Uuid::now_v7());
        assert_ne!(second, id(&mut restored));
    }
    #[test]
    fn recovery_draft_survives_restart_without_overwriting_the_original() {
        let tmp = tempfile::tempdir().unwrap();
        let original = draft_path(tmp.path());
        std::fs::write(&original, b"broken").unwrap();
        let recovery = tmp.path().join("recovery.json");
        persist(&recovery, &Saved::default()).unwrap();
        assert_eq!(draft_path(tmp.path()), recovery);
        assert_eq!(std::fs::read(original).unwrap(), b"broken");
    }
    #[test]
    fn draft_keeps_original_and_scroll_anchor_on_restart() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("draft.json");
        let id = Uuid::now_v7();
        let pasted = File::Pasted(Uuid::now_v7(), "png".into());
        let original = Draft {
            text: "черновик".to_string(),
            files: vec![pasted],
            reply: Some(id),
            ..Default::default()
        };
        let state = Saved {
            anchor: Some(Anchor { id, offset: -10.5 }),
            draft: Draft {
                edit: Some(id),
                text: "правка".into(),
                original: Some(Box::new(original)),
                ..Default::default()
            },
        };
        persist(&path, &state).unwrap();
        let saved: Saved = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        assert_eq!(saved.anchor.unwrap().offset, -10.5);
        assert_eq!(saved.draft.edit, Some(id));
        let restored = saved.draft.original.unwrap();
        assert_eq!(restored.text, "черновик");
        assert_eq!(restored.reply, Some(id));
        assert_eq!(restored.files.len(), 1);
    }
    #[test]
    fn removing_an_attachment_never_deletes_the_source() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("source.jpg");
        let pasted = File::Pasted(Uuid::now_v7(), "png".into());
        let staged = pasted.path(dir.path()).unwrap();
        std::fs::write(&path, b"local").unwrap();
        std::fs::write(&staged, b"paste").unwrap();
        cleanup(dir.path(), &[File::Local(path.clone()), pasted]);
        assert!(path.exists());
        assert!(!staged.exists());
    }
}
