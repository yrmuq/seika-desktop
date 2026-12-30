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
// Keep pre-upgrade files in place. Bind each legacy account directory once, before switching servers.
pub(super) fn legacy_owners(root: &Path, config: &AppConfig) -> io::Result<HashMap<Uuid, String>> {
    let path = root.join("owners.json");
    match std::fs::read(&path) {
        Ok(raw) => return Ok(serde_json::from_slice(&raw)?),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    let mut owners = HashMap::new();
    if !root.try_exists()? {
        return Ok(owners);
    }
    let mut unidentified = Vec::new();
    for entry in std::fs::read_dir(root)? {
        let entry = entry?;
        let Ok(user) = Uuid::parse_str(&entry.file_name().to_string_lossy()) else {
            continue;
        };
        if !entry.file_type()?.is_dir() || user.is_nil() {
            continue;
        }
        let mut servers: HashSet<_> = config
            .accounts
            .iter()
            .filter(|a| a.user == user)
            .map(|a| a.server.as_str())
            .collect();
        if config.active_user == Some(user) {
            servers.insert(&config.server_url);
        }
        if servers.is_empty() {
            unidentified.push(user);
        } else if servers.len() == 1
            && let Some(server) = servers.into_iter().next()
            && !server.is_empty()
            && (config.active_user.is_some()
                || config.refresh_token.is_none()
                || server == config.server_url)
        {
            owners.insert(user, crate::cache::hash_key(server));
        }
    }
    if let [user] = unidentified.as_slice()
        && config.active_user.is_none()
        && !config.server_url.is_empty()
        && config.refresh_token.is_some()
        && config.accounts.iter().all(|a| !a.user.is_nil())
    {
        owners.insert(*user, crate::cache::hash_key(&config.server_url));
    }
    let mut tmp = tempfile::NamedTempFile::new_in(root)?;
    serde_json::to_writer(&mut tmp, &owners)?;
    tmp.persist_noclobber(path)?;
    Ok(owners)
}

fn account_dir(root: &Path, owners: &HashMap<Uuid, String>, user: Uuid, server: &str) -> PathBuf {
    let key = crate::cache::hash_key(server);
    let base = if owners.get(&user) == Some(&key) {
        root.to_path_buf()
    } else {
        root.join("servers").join(key)
    };
    base.join(user.to_string())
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
const PAGE_SIZE: u16 = 100;

#[derive(Clone, Copy, Default)]
struct HistoryRequest {
    before: Option<Uuid>,
    target: Option<Uuid>,
    jump: Option<Uuid>,
}

impl HistoryRequest {
    fn page_size(self) -> u16 {
        // The server accepts 200 rows. Keep one lookahead row to detect the end.
        if self.before.is_some() && self.target.is_some() {
            199
        } else {
            PAGE_SIZE
        }
    }

    fn next(self, rows: &[ChatMessage], more: bool) -> Option<Self> {
        let first = rows.first()?.id;
        if more && self.target? < first && self.before.is_none_or(|before| first < before) {
            Some(Self {
                before: Some(first),
                ..self
            })
        } else {
            None
        }
    }

    fn merge_page(
        self,
        current: &mut Vec<ChatMessage>,
        mut page: Vec<ChatMessage>,
        had_more: bool,
        more: bool,
    ) -> bool {
        if let Some(before) = self.before {
            if page.first().is_none_or(|row| row.id >= before) {
                return false;
            }
            page.append(current);
        } else if more
            && let Some(start) = page.first().map(|row| row.id)
            && current.iter().rev().any(|row| row.id == start)
        {
            // The refresh overlaps our history. Replace its tail, retaining all earlier pages.
            current.truncate(current.partition_point(|row| row.id < start));
            current.append(&mut page);
            return had_more;
        }
        *current = page;
        more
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

    fn merge(mut self, rows: &mut Vec<ChatMessage>, i18n: &Localizer) {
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
                    text: summary(msg, i18n),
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

pub(crate) struct PendingSend {
    title: String,
    edit: bool,
    result: oneshot::Receiver<Result<Option<ChatMessage>, String>>,
}

impl PendingSend {
    fn start<F>(
        rt: &Handle,
        title: String,
        edit: bool,
        upload: impl Future<Output = seika_core::errors::ClientResult<Vec<Uuid>>> + Send + 'static,
        publish: impl FnOnce(Vec<Uuid>) -> F + Send + 'static,
    ) -> Self
    where
        F: Future<Output = seika_core::errors::ClientResult<Option<ChatMessage>>> + Send + 'static,
    {
        let (mut tx, result) = oneshot::channel();
        rt.spawn(async move {
            let uploaded = tokio::select! {
                biased;
                _ = tx.closed() => return,
                result = upload => result,
            };
            // Removing the original chat or session closes the receiver, even between stages.
            let receipt = match uploaded {
                Ok(ids) => tokio::select! {
                    biased;
                    _ = tx.closed() => return,
                    result = publish(ids) => result,
                },
                Err(e) => Err(e),
            };
            let _ = tx.send(receipt.map_err(|e| e.code.to_owned()));
        });
        Self {
            title,
            edit,
            result,
        }
    }

    fn error_label(&self, code: &str) -> u32 {
        if code == "SEIKA-SRV-2008" {
            303
        } else if self.edit {
            313
        } else {
            312
        }
    }
}

#[derive(Default)]
struct SearchMatches {
    query: String,
    rows: Vec<usize>,
}

impl SearchMatches {
    fn update(&mut self, messages: &[ChatMessage], query: &str) {
        if self.query == query {
            return;
        }
        self.query = query.to_owned();
        let needle = query.to_lowercase();
        let matches = |s: &str| s.to_lowercase().contains(&needle);
        self.rows.clear();
        self.rows
            .extend(messages.iter().enumerate().filter_map(|(i, m)| {
                (matches(&m.body)
                    || m.title.as_deref().is_some_and(matches)
                    || m.shares
                        .iter()
                        .any(|s| s.name.as_deref().is_some_and(matches)))
                .then_some(i)
            }));
    }
}

#[derive(Default)]
pub(crate) struct ChatUi {
    pub(super) composer: Rc<RefCell<composer::Viewport>>,
    search: RefCell<SearchMatches>,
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
    saving: Option<std::sync::mpsc::Receiver<io::Result<()>>>,
    dirty: bool,
    pub(crate) loading: bool,
    pub(crate) preview_sizes: HashMap<Source, (f32, f32)>,
    changes: HistoryChanges,
    refresh_after_load: bool,
    retry_history: Option<(Instant, HistoryRequest)>,
    pub(crate) more: bool,
    pub rows: RefCell<HashMap<Uuid, Vec<TextRow>>>,
    pub selection: Selection,
    pub pending: HashMap<Uuid, PendingSend>,
}
impl ChatUi {
    fn restore_position(&mut self, anchor: Option<Anchor>) {
        self.anchor = anchor;
        self.away = anchor.is_some();
    }

    fn awaiting_anchor(&self, rows: &[ChatMessage]) -> bool {
        (self.loading || self.retry_history.is_some())
            && self
                .anchor
                .is_some_and(|a| rows.first().is_none_or(|m| a.id < m.id))
    }

    fn finish_save(&mut self) {
        if let Some(rx) = self.saving.take() {
            let _ = rx.recv();
        }
    }

    pub(super) fn record_change(&mut self, msg: &ChatMessage, created: bool) {
        self.search.get_mut().query.clear();
        if self.loading {
            self.changes.record(msg, created);
        }
    }

    pub(crate) fn matches<'a>(
        &'a self,
        messages: &[ChatMessage],
        query: &str,
    ) -> Option<std::cell::Ref<'a, [usize]>> {
        if query.is_empty() {
            return None;
        }
        self.search.borrow_mut().update(messages, query);
        Some(std::cell::Ref::map(self.search.borrow(), |search| {
            search.rows.as_slice()
        }))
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
    fn chat_dir(&self, id: Uuid) -> Option<PathBuf> {
        let user = self.session.as_ref()?.user.id;
        Some(
            account_dir(
                &AppConfig::config_path().with_file_name("chats"),
                &self.legacy_chats,
                user,
                &self.config.server_url,
            )
            .join(id.to_string()),
        )
    }

    pub(super) fn draft_changed(&mut self) {
        self.chat.dirty = true;
        self.chat.last_save.get_or_insert_with(Instant::now);
    }

    fn snapshot_draft(&mut self) -> Saved {
        self.chat.draft.sync_text(&self.message_draft);
        self.chat.last_save = Some(Instant::now());
        self.chat.dirty = false;
        Saved {
            draft: self.chat.draft.clone(),
            anchor: self.chat.anchor,
        }
    }

    fn saved_chat(&mut self, success: bool) {
        if success {
            self.chat.save_error.resolved(&mut self.error_banner);
        } else {
            self.chat.dirty = true;
            self.chat.save_error.show(
                &mut self.error_banner,
                format!("[SEIKA-DESK-5006] {}", self.i18n.t(299)),
            );
        }
    }

    // Before sending, switching or closing, finish older writes and commit the latest snapshot.
    pub(crate) fn save_chat(&mut self) {
        let Some(path) = self.chat.path.clone() else {
            return;
        };
        self.chat.finish_save();
        let state = self.snapshot_draft();
        self.saved_chat(persist(&path, &state).is_ok());
    }

    fn poll_draft_save(&mut self) -> bool {
        let mut changed = false;
        if let Some(rx) = &self.chat.saving {
            let result = rx.try_recv();
            if matches!(result, Err(std::sync::mpsc::TryRecvError::Empty)) {
                return false;
            }
            self.chat.saving = None;
            self.saved_chat(matches!(result, Ok(Ok(()))));
            changed = true;
        }
        if self.chat.dirty
            && self
                .chat
                .last_save
                .is_none_or(|t| t.elapsed() >= Duration::from_millis(240))
            && let Some(path) = self.chat.path.clone()
        {
            let state = self.snapshot_draft();
            let (tx, rx) = std::sync::mpsc::channel();
            self.chat.saving = Some(rx);
            self.rt.spawn_blocking(move || {
                let _ = tx.send(persist(&path, &state));
            });
        }
        changed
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
        self.lists.touch(id);
        self.chat.pending.remove(&id);
        self.missed_calls.remove(&id);
        if self.incoming_call.as_ref().is_some_and(|r| r.chat_id == id) {
            self.dismiss_incoming_call();
        }
        if self.selected_chat_id == Some(id) {
            self.chat.finish_save();
            cleanup_draft(&self.chat.dir, &self.chat.draft);
            self.history_cancel = None;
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
        if let Some(dir) = self.chat_dir(id) {
            remove_saved_drafts(&dir);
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
        self.input_selections.remove(&ActiveField::MessageDraft);
        self.messages_scroll_handle = ScrollHandle::new();
        let Some(dir) = self.chat_dir(id) else { return };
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
        self.chat.restore_position(saved.anchor);
        self.chat.draft = saved.draft;
        self.message_draft.clone_from(&self.chat.draft.text);
    }

    pub(crate) fn busy(&self) -> bool {
        self.selected_chat_id.is_some_and(|id| {
            self.chat.pending.contains_key(&id)
                || self.pending_actions.contains(&("remove-chat", id))
        })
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
        let Some(chat) = self.selected_chat_id.filter(|_| !self.busy()) else {
            return;
        };
        let nav = self.navigation;
        self.background(async move {
            let paths = rfd::AsyncFileDialog::new().pick_files().await.map(|files| {
                files
                    .iter()
                    .map(|f| f.path().to_owned())
                    .collect::<Vec<_>>()
            });
            move |app: &mut Self| {
                if app.selected_chat_id == Some(chat)
                    && app.navigation == nav
                    && !app.busy()
                    && let Some(paths) = paths
                {
                    app.add_files(&paths);
                }
            }
        });
    }
    pub(crate) fn paste(&mut self, cx: &mut Context<Self>) {
        self.menus.message.close();
        self.ensure_composer_focused_for_typing();
        let item = cx.read_from_clipboard();
        if self.active_field == ActiveField::MessageDraft
            && !self.busy()
            && let Some(chat) = self.selected_chat_id
            && (item.is_none()
                || item
                    .as_ref()
                    .and_then(|i| i.text())
                    .is_some_and(|s| s.starts_with('/')))
        {
            let wayland = self.is_wayland_session();
            let text = item.and_then(|i| i.text());
            let nav = self.navigation;
            let draft = self.message_draft.clone();
            self.background(async move {
                let paths = tokio::task::spawn_blocking(move || native_file_list(wayland))
                    .await
                    .ok()
                    .flatten();
                move |app: &mut Self| {
                    if app.selected_chat_id != Some(chat) || app.navigation != nav || app.busy() {
                        return;
                    }
                    if let Some(paths) = paths {
                        app.add_files(&paths);
                    } else if let Some(text) = text
                        && app.active_field == ActiveField::MessageDraft
                        && draft == app.message_draft
                    {
                        app.insert_text_at_cursor(&text);
                    }
                }
            });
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
            self.insert_text_at_cursor(&text);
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
        let Some(info) = self.chats.iter().find(|c| c.id == chat) else {
            return;
        };
        let title = self.chat_display_title(info);
        // Empty means that this chat had never been cleared when Send was pressed.
        let cleared = info
            .cleared_at
            .map(|at| at.to_rfc3339())
            .unwrap_or_default();
        self.chat.draft.sync_text(&self.message_draft);
        let operation = self.chat.draft.operation();
        self.save_chat();
        if self.chat.dirty {
            return;
        }
        let draft = self.chat.draft.clone();
        let dir = self.chat.dir.clone();
        let sender = client.clone();
        let pending = PendingSend::start(
            &self.rt,
            title,
            draft.edit.is_some(),
            async move {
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
                Ok(ids)
            },
            move |ids| async move {
                let shares: Vec<(String, Uuid)> = draft
                    .shares
                    .iter()
                    .map(|s| (s.kind.clone(), s.id))
                    .collect();
                sender
                    .write_draft_checked(
                        chat,
                        &draft.text,
                        &ids,
                        &shares,
                        operation,
                        Some(&cleared),
                    )
                    .await
            },
        );
        self.chat.pending.insert(chat, pending);
        self.finish_typing(chat);
    }

    fn poll_send(&mut self) -> bool {
        let Some((chat, result)) = self.chat.pending.iter_mut().find_map(|(&chat, pending)| {
            match pending.result.try_recv() {
                Ok(msg) => Some((chat, msg)),
                Err(oneshot::error::TryRecvError::Empty) => None,
                Err(_) => Some((chat, Err("SEIKA-DESK-2001".into()))),
            }
        }) else {
            return false;
        };
        let Some(pending) = self.chat.pending.remove(&chat) else {
            return false;
        };
        let open = self.selected_chat_id == Some(chat);
        let msg = match result {
            Ok(m) => m,
            Err(code) => {
                if code == "SEIKA-SRV-2011" {
                    self.refresh_chat_list();
                }
                let label = pending.error_label(&code);
                let message = format!("[{code}] {} · {}", self.i18n.t(label), pending.title);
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
        } else if let Some(dir) = self.chat_dir(chat) {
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
        self.lists.touch(msg.chat_id);
        if let Some(chat) = self.chats.iter_mut().find(|c| c.id == msg.chat_id)
            && chat.last_message_at.is_none_or(|t| t <= msg.created_at)
        {
            chat.last_call_history = None;
            chat.last_message_at = Some(msg.created_at);
            chat.last_message_preview = Some(summary(msg, &self.i18n).chars().take(80).collect());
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
                    text: summary(&msg, &self.i18n),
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
            self.chat.search.get_mut().query.clear();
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
            if self.messages.is_empty() && !self.awaiting_anchor() {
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
        if self.chat.loading || self.chat.retry_history.is_some() {
            self.chat.refresh_after_load = true;
            return;
        }
        let target = [
            self.chat.anchor.map(|a| a.id),
            self.chat.draft.reply,
            self.chat.draft.edit,
        ]
        .into_iter()
        .flatten()
        .min();
        self.fetch_history(
            client.clone(),
            id,
            HistoryRequest {
                target,
                ..Default::default()
            },
        );
    }

    fn fetch_history(&mut self, client: SeikaClient, id: Uuid, request: HistoryRequest) {
        self.history_generation += 1;
        let generation = self.history_generation;
        let (cancel, rx) = oneshot::channel();
        self.history_cancel = Some(cancel);
        self.chat.loading = true;
        self.chat.changes = HistoryChanges::default();
        let anchor = self.chat.anchor.map(|a| a.id);
        let measure = self.messages.is_empty() || self.awaiting_anchor() || request.jump.is_some();
        let external = self.config.external_images;
        let scope = self.cache_scope();
        let page_size = request.page_size();
        self.background(async move {
            let result = tokio::select! {
                _ = rx => None,
                res = client.message_page(id,request.before,page_size + 1) => Some(res),
            };
            let sizes = if measure
                && let Some(Ok(rows)) = &result
                && request
                    .jump
                    .or(anchor)
                    .is_none_or(|target| rows.len() <= page_size as usize || rows[1].id <= target)
            {
                Some(
                    crate::preview::initial_sizes(rows, request.jump.or(anchor), external, scope)
                        .await,
                )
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
                let Ok(mut rows) = result else {
                    app.chat.retry_history =
                        Some((Instant::now() + Duration::from_secs(5), request));
                    app.chat.history_error.show(
                        &mut app.error_banner,
                        format!("[SEIKA-DESK-2001] {}", app.i18n.t(304)),
                    );
                    return;
                };
                app.chat.history_error.resolved(&mut app.error_banner);
                app.chat.retry_history = None;
                let more = rows.len() > page_size as usize;
                if more {
                    rows.remove(0);
                }
                let more = request.merge_page(&mut app.messages, rows, app.chat.more, more);
                app.chat.search.get_mut().query.clear();
                changes.merge(&mut app.messages, &app.i18n);
                if let Some(sizes) = sizes {
                    app.chat.preview_sizes.extend(sizes);
                }
                app.chat.more = more;
                // Never use measurements from the old page to read or position the new one.
                app.messages_scroll_handle = ScrollHandle::new();
                app.chat.restore = !app.messages.is_empty();
                app.fold.messages_bounce.reset();
                app.chat.last_position = None;
                if request.before.is_none() {
                    app.chat.away = app.chat.anchor.is_some();
                }
                if let Some(next) = request.next(&app.messages, more)
                    && let Some(client) = app.client.clone()
                {
                    app.fetch_history(client, id, next);
                    return;
                }
                if let Some(to) = request.jump {
                    app.highlight_message(to)
                }
                if std::mem::take(&mut app.chat.refresh_after_load)
                    && let Some(client) = app.client.clone()
                {
                    app.reload_messages(&client, id);
                }
            }
        });
    }

    fn older(&mut self, client: SeikaClient, chat: Uuid) {
        if self.chat.loading || self.chat.retry_history.is_some() {
            return;
        }
        if let Some(first) = self.messages.first().map(|m| m.id) {
            self.fetch_history(
                client,
                chat,
                HistoryRequest {
                    before: Some(first),
                    ..Default::default()
                },
            )
        }
    }

    pub(crate) fn search_older(&mut self) {
        if self.chat.more
            && !self.fold.message_search.trim().is_empty()
            && let (Some(client), Some(chat)) = (self.client.clone(), self.selected_chat_id)
        {
            self.older(client, chat);
        }
    }

    pub(crate) fn jump_to(&mut self, id: Uuid) {
        if self.chat.more
            && let Some(first) = self.messages.first().map(|m| m.id)
            && first > id
            && let (Some(client), Some(chat)) = (self.client.clone(), self.selected_chat_id)
        {
            self.fetch_history(
                client,
                chat,
                HistoryRequest {
                    before: Some(first),
                    target: Some(id),
                    jump: Some(id),
                },
            );
        } else {
            self.highlight_message(id)
        }
    }
    fn highlight_message(&mut self, id: Uuid) {
        if self.messages.iter().any(|m| m.id == id) {
            self.fold.messages_bounce.reset();
            self.chat.highlight = Some((id, Instant::now()));
            self.chat.anchor = Some(Anchor { id, offset: 24. });
            self.chat.away = true;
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
    fn awaiting_anchor(&self) -> bool {
        self.chat.awaiting_anchor(&self.messages)
    }

    pub(crate) fn reading_position(&self) -> Option<(usize, Pixels)> {
        if self.awaiting_anchor() {
            return None;
        }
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
            || self.awaiting_anchor()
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
            && let Some((at, request)) = self.chat.retry_history
            && Instant::now() >= at
            && let (Some(client), Some(id)) = (self.client.clone(), self.selected_chat_id)
        {
            self.chat.retry_history = None;
            self.fetch_history(client, id, request);
        }
        dirty |= self.poll_draft_save();
        if self
            .chat
            .highlight
            .is_some_and(|(_, t)| t.elapsed() >= Duration::from_millis(1300))
        {
            self.chat.highlight = None;
            dirty = true;
        }
        if self.sidebar_drag.is_some()
            || self.awaiting_anchor()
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
        dirty || was_away != self.chat.away
    }
}

pub(crate) fn summary(msg: &ChatMessage, i18n: &Localizer) -> String {
    let source = msg
        .title
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(msg.body.trim());
    if !source.is_empty() {
        crate::rich::plain_preview(source, i18n.t(151), i18n.t(375))
            .chars()
            .take(240)
            .collect()
    } else if let Some(file) = msg.attachments.first() {
        file.filename.clone()
    } else if !msg.shares.is_empty() {
        format!("[{}]", i18n.t(365))
    } else {
        String::new()
    }
}
fn remove_saved_drafts(dir: &Path) {
    for name in ["draft.json", "recovery.json"] {
        let path = dir.join(name);
        if let Ok(bytes) = std::fs::read(&path)
            && let Ok(saved) = serde_json::from_slice::<Saved>(&bytes)
        {
            cleanup_draft(dir, &saved.draft);
        }
        let _ = std::fs::remove_file(path);
    }
}

fn cleanup_draft(dir: &Path, draft: &Draft) {
    if dir.as_os_str().is_empty() {
        return;
    }
    let mut current = Some(draft);
    while let Some(d) = current {
        cleanup(dir, &d.files);
        current = d.original.as_deref();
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
    fn upgrade_binds_existing_drafts_once_without_moving_files() {
        let root = tempfile::tempdir().unwrap();
        let user = Uuid::now_v7();
        let old = root.path().join(user.to_string());
        std::fs::create_dir(&old).unwrap();
        let path = old.join("draft.json");
        std::fs::write(&path, "existing").unwrap();
        let mut config = AppConfig {
            server_url: "https://first.example".into(),
            refresh_token: Some("dummy".into()),
            ..Default::default()
        };
        let owners = legacy_owners(root.path(), &config).unwrap();
        assert_eq!(
            account_dir(root.path(), &owners, user, &config.server_url),
            old
        );
        config.server_url = "https://second.example".into();
        let restarted = legacy_owners(root.path(), &config).unwrap();
        assert_ne!(
            account_dir(root.path(), &restarted, user, &config.server_url),
            old
        );
        assert_eq!(
            account_dir(root.path(), &restarted, user, "https://first.example"),
            old
        );
        std::fs::write(root.path().join("owners.json"), "malformed").unwrap();
        assert!(legacy_owners(root.path(), &config).is_err());
        assert_eq!(std::fs::read_to_string(path).unwrap(), "existing");
    }

    #[test]
    fn cloned_accounts_never_inherit_ambiguous_drafts() {
        let root = tempfile::tempdir().unwrap();
        let user = Uuid::now_v7();
        let old = root.path().join(user.to_string());
        std::fs::create_dir(&old).unwrap();
        let config = AppConfig {
            server_url: "https://one.example".into(),
            active_user: Some(user),
            accounts: vec![seika_core::config::SavedAccount {
                server: "https://two.example".into(),
                user,
                username: "dummy".into(),
                token: "dummy".into(),
            }],
            ..Default::default()
        };
        let owners = legacy_owners(root.path(), &config).unwrap();
        assert!(!owners.contains_key(&user));
        let one = account_dir(root.path(), &owners, user, &config.server_url);
        let two = account_dir(root.path(), &owners, user, &config.accounts[0].server);
        assert_ne!(one, two);
        assert_ne!(old, one);
        assert_ne!(old, two);
    }

    fn message(id: u128, text: &str) -> ChatMessage {
        serde_json::from_value(serde_json::json!({
            "id":Uuid::from_u128(id), "chat_id":Uuid::nil(), "body":text,
            "created_at":"2026-01-01T00:00:00Z"
        }))
        .unwrap()
    }

    #[test]
    fn unicode_search_includes_titles_and_names_and_refreshes_after_edits() {
        let mut messages = vec![message(1, "Привет"), message(2, ""), message(3, "")];
        messages[1].title = Some("ПРИВЕТ!".into());
        messages[2].shares.push(
            serde_json::from_value(serde_json::json!({
                "id":Uuid::now_v7(), "kind":"group", "name":"прИвЕт"
            }))
            .unwrap(),
        );
        let mut chat = ChatUi::default();
        assert_eq!(&*chat.matches(&messages, "привет").unwrap(), &[0, 1, 2]);
        messages[0].body.clear();
        chat.record_change(&messages[0], false);
        assert_eq!(&*chat.matches(&messages, "привет").unwrap(), &[1, 2]);
        assert_eq!(&*chat.matches(&messages, "ПРИВЕТ").unwrap(), &[1, 2]);
    }

    #[test]
    fn messages_during_open_do_not_replace_the_saved_position() {
        let anchor = Anchor {
            id: Uuid::from_u128(2),
            offset: -3.0,
        };
        let mut chat = ChatUi::default();
        chat.restore_position(Some(anchor));
        chat.loading = true;
        assert!(chat.away);
        assert!(chat.awaiting_anchor(&[message(3, "new")]));
        assert!(!chat.awaiting_anchor(&[message(2, "saved"), message(3, "new")]));
        assert!(chat.anchor == Some(anchor));
    }

    #[test]
    fn history_continues_at_the_next_cursor_then_retains_older_pages_on_refresh() {
        let target = Uuid::from_u128(2);
        let start = HistoryRequest {
            target: Some(target),
            jump: Some(target),
            ..Default::default()
        };
        let mut rows = vec![message(3, "three"), message(4, "four")];
        let next = start.next(&rows, true).unwrap();
        assert_eq!(next.before, Some(rows[0].id));
        assert_eq!(next.jump, Some(target));
        assert_eq!(next.page_size(), 199);
        let more = next.merge_page(
            &mut rows,
            vec![message(1, "one"), message(2, "two")],
            true,
            false,
        );
        assert!(next.next(&rows, more).is_none());
        let more = HistoryRequest::default().merge_page(
            &mut rows,
            vec![message(3, "updated"), message(5, "five")],
            more,
            true,
        );
        assert!(!more);
        assert_eq!(
            rows.iter().map(|m| m.body.as_str()).collect::<Vec<_>>(),
            ["one", "two", "updated", "five"]
        );
        let last = HistoryRequest {
            before: Some(rows[0].id),
            ..Default::default()
        };
        let more = last.merge_page(&mut rows, vec![], true, false);
        assert!(!more);
        assert_eq!(rows.len(), 4);
    }

    #[tokio::test]
    async fn cancellation_during_upload_prevents_publication() {
        let (ready, upload_started) = oneshot::channel();
        let (release, wait) = oneshot::channel();
        let (sent, published) = oneshot::channel();
        let pending = PendingSend::start(
            &Handle::current(),
            "A".into(),
            false,
            async move {
                ready.send(()).unwrap();
                let _ = wait.await;
                Ok(vec![Uuid::now_v7()])
            },
            move |_| async move {
                sent.send(()).unwrap();
                Ok(None)
            },
        );
        upload_started.await.unwrap();
        drop(pending);
        let _ = release.send(());
        assert!(published.await.is_err());
    }

    #[tokio::test]
    async fn late_errors_retain_identity_and_operation_of_the_original_chat() {
        let mut pending = PendingSend::start(
            &Handle::current(),
            "Chat A".into(),
            true,
            async { Ok(vec![]) },
            |_| async { Err(seika_core::errors::ClientError::new("SEIKA-DESK-2001", "")) },
        );
        let code = (&mut pending.result).await.unwrap().unwrap_err();
        assert_eq!(pending.error_label(&code), 313);
        assert_eq!(pending.title, "Chat A");
    }

    #[test]
    fn deleting_a_chat_removes_staged_files_even_from_originals_and_recovery() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let original = dir.join("manual.png");
        let pasted = File::Pasted(Uuid::now_v7(), "png".to_owned());
        let staged = pasted.path(dir).unwrap();
        let voice = File::Voice(Uuid::now_v7());
        let recorded = voice.path(dir).unwrap();
        for path in [&original, &staged, &recorded] {
            std::fs::write(path, b"x").unwrap();
        }
        let mut state = Saved::default();
        state.draft.files = vec![File::Local(original.clone())];
        state.draft.original = Some(Box::new(Draft {
            files: vec![pasted],
            ..Default::default()
        }));
        persist(&dir.join("draft.json"), &state).unwrap();
        state.draft = Draft {
            files: vec![voice],
            ..Default::default()
        };
        persist(&dir.join("recovery.json"), &state).unwrap();
        remove_saved_drafts(dir);
        assert!(original.exists());
        assert!(!staged.exists() && !recorded.exists());
        assert!(!dir.join("draft.json").exists() && !dir.join("recovery.json").exists());
    }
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
        changes.merge(
            &mut rows,
            &Localizer::load(seika_core::config::LanguagePref::En),
        );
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
