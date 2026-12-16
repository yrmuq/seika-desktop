use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui::{
    App, Bounds, ClipboardItem, Context, ElementInputHandler, EntityInputHandler, FocusHandle,
    Focusable, Hsla, InteractiveElement, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, ObjectFit, ParentElement, Pixels, Point, Render, RenderImage,
    ShapedLine, SharedString, StatefulInteractiveElement, Styled, StyledImage, TextAlign, TextRun,
    UTF16Selection, Window, canvas, div, fill, img, point, px, size,
};
use image::{Frame, RgbaImage};
use seika_core::client::SeikaClient;
use seika_core::config::{AppConfig, LanguagePref, ThemePref};
use seika_core::i18n::Localizer;
use seika_core::models::{
    AuthChallenge, AuthSession, BotInfo, CallJoinInfo, ChatMessage, ChatSummary, GroupVote,
    ServerMeta, UserInfo, WsEvent,
};
use seika_media::rtc::{CallSnapshot, LiveCallSession};
use seika_media::{AudioSettings, MediaCapabilities, ScreenQualityPreset, probe_capabilities};
use smallvec::smallvec;
use tokio::runtime::Runtime;
use tokio::sync::mpsc::UnboundedReceiver;
use uuid::Uuid;

use crate::APP_ICON_PNG;
use crate::theme::Palette;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum ActiveField {
    None,
    ServerUrl,
    Username,
    Password,
    InviteCode,
    TotpCode,
    MessageDraft,
    GroupName,
    VoteNameDraft,
    BotName,
    BotWebhookUrl,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ScreenTab {
    Chats,
    Bots,
    Settings,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AuthStep {
    Choose,
    Login,
    Register,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FieldSelection {
    anchor: usize,
    cursor: usize,
}

impl FieldSelection {
    fn caret(pos: usize) -> Self {
        Self {
            anchor: pos,
            cursor: pos,
        }
    }

    fn range(self) -> (usize, usize) {
        if self.anchor <= self.cursor {
            (self.anchor, self.cursor)
        } else {
            (self.cursor, self.anchor)
        }
    }

    fn has_selection(self) -> bool {
        self.anchor != self.cursor
    }
}

struct InputGeometry {
    text_origin_x: Pixels,
    scroll_x: Pixels,
    line: ShapedLine,
    masked: bool,
}

struct RenderedVideoTile {
    id: String,
    label: String,
    is_screen: bool,
    seq: u64,
    image: Arc<RenderImage>,
}

struct IncomingCallAlert {
    chat_id: Uuid,
    caller_name: String,
}

pub struct SeikaApp {
    rt: Arc<Runtime>,
    focus_handle: FocusHandle,
    config: AppConfig,
    i18n: Localizer,
    media: MediaCapabilities,
    audio: AudioSettings,
    screen_preset: ScreenQualityPreset,
    active_field: ActiveField,
    input_selections: HashMap<ActiveField, FieldSelection>,
    dragging_field: Option<ActiveField>,
    input_geometries: Rc<RefCell<HashMap<ActiveField, InputGeometry>>>,
    app_icon_image: Option<Arc<RenderImage>>,

    // Auth & connection state
    auth_step: AuthStep,
    server_url_input: String,
    username_input: String,
    password_input: String,
    invite_input: String,
    totp_input: String,
    server_meta: Option<ServerMeta>,
    challenge: Option<AuthChallenge>,
    totp_qr_image: Option<Arc<RenderImage>>,
    session: Option<AuthSession>,
    client: Option<SeikaClient>,
    ws_rx: Option<UnboundedReceiver<WsEvent>>,
    status_banner: Option<String>,
    error_banner: Option<String>,

    // Main workspace state
    tab: ScreenTab,
    users: Vec<UserInfo>,
    chats: Vec<ChatSummary>,
    selected_chat_id: Option<Uuid>,
    messages: Vec<ChatMessage>,
    votes: Vec<GroupVote>,
    bots: Vec<BotInfo>,
    incoming_call: Option<IncomingCallAlert>,

    // Drafts & modals
    message_draft: String,
    new_group_name: String,
    new_group_mode: String,
    vote_name_draft: String,
    new_bot_name: String,
    new_bot_webhook: String,
    last_bot_secret_notice: Option<String>,
    show_owner_leave_prompt: bool,
    show_dm_picker: bool,

    // Live WebRTC call & GPU video rendering state
    active_call: Option<CallJoinInfo>,
    live_session: Option<LiveCallSession>,
    call_snapshot: CallSnapshot,
    video_tiles: HashMap<String, RenderedVideoTile>,
    retired_images: Vec<Arc<RenderImage>>,
}

impl SeikaApp {
    pub fn new(rt: Arc<Runtime>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus_handle = cx.focus_handle();
        window.focus(&focus_handle, cx);
        let config = AppConfig::load();
        let i18n = Localizer::load(config.language);
        let media = probe_capabilities();
        let screen_preset = ScreenQualityPreset::from_id(&config.screen_preset);
        let audio = AudioSettings {
            bitrate_kbps: if config.studio_audio { 510 } else { 128 },
            noise_suppression: config.noise_suppression,
            ..AudioSettings::default()
        };
        let server_url_input = config.server_url.clone();
        let username_input = config.saved_username.clone();
        let app_icon_image = build_png_render_image(APP_ICON_PNG);

        // Periodic foreground tick for live WebSocket events and 30+ FPS video tile updates
        cx.spawn(async move |this, cx| {
            loop {
                let in_call = this
                    .read_with(cx, |app, _| app.live_session.is_some())
                    .unwrap_or(false);
                let delay = if in_call {
                    Duration::from_millis(33)
                } else {
                    Duration::from_millis(200)
                };
                cx.background_executor().timer(delay).await;
                let ok = this.update(cx, |app, cx| {
                    if app.poll_live_state() {
                        cx.notify();
                    }
                });
                if ok.is_err() {
                    break;
                }
            }
        })
        .detach();

        Self {
            rt,
            focus_handle,
            config,
            i18n,
            media,
            audio,
            screen_preset,
            active_field: ActiveField::None,
            input_selections: HashMap::new(),
            dragging_field: None,
            input_geometries: Rc::new(RefCell::new(HashMap::new())),
            app_icon_image,
            auth_step: AuthStep::Choose,
            server_url_input,
            username_input,
            password_input: String::new(),
            invite_input: String::new(),
            totp_input: String::new(),
            server_meta: None,
            challenge: None,
            totp_qr_image: None,
            session: None,
            client: None,
            ws_rx: None,
            status_banner: None,
            error_banner: None,
            tab: ScreenTab::Chats,
            users: Vec::new(),
            chats: Vec::new(),
            selected_chat_id: None,
            messages: Vec::new(),
            votes: Vec::new(),
            bots: Vec::new(),
            incoming_call: None,
            message_draft: String::new(),
            new_group_name: String::new(),
            new_group_mode: "owner".to_string(),
            vote_name_draft: String::new(),
            new_bot_name: String::new(),
            new_bot_webhook: String::new(),
            last_bot_secret_notice: None,
            show_owner_leave_prompt: false,
            show_dm_picker: false,
            active_call: None,
            live_session: None,
            call_snapshot: CallSnapshot::default(),
            video_tiles: HashMap::new(),
            retired_images: Vec::new(),
        }
    }

    fn poll_live_state(&mut self) -> bool {
        let mut changed = false;

        // 1. Drain live WebSocket events
        let mut ws_events = Vec::new();
        if let Some(rx) = self.ws_rx.as_mut() {
            while let Ok(ev) = rx.try_recv() {
                ws_events.push(ev);
            }
        }
        for ev in ws_events {
            changed = true;
            self.apply_ws_event(ev);
        }

        // 2. Refresh live LiveKit snapshot and video/screen frames
        if let Some(session) = &self.live_session {
            let snap = session.snapshot();
            if snap.connected != self.call_snapshot.connected
                || snap.participants.len() != self.call_snapshot.participants.len()
                || snap.status_text != self.call_snapshot.status_text
                || snap.error_text != self.call_snapshot.error_text
            {
                changed = true;
            }
            self.call_snapshot = snap;

            let latest = session.latest_frames();
            let active_ids: Vec<String> = latest.iter().map(|f| f.id.clone()).collect();
            let stale_keys: Vec<String> = self
                .video_tiles
                .keys()
                .filter(|k| !active_ids.contains(k))
                .cloned()
                .collect();
            for key in stale_keys {
                if let Some(old) = self.video_tiles.remove(&key) {
                    self.retired_images.push(old.image);
                    changed = true;
                }
            }

            for frame in latest {
                let already_latest = self
                    .video_tiles
                    .get(&frame.id)
                    .map(|t| t.seq == frame.seq)
                    .unwrap_or(false);
                if already_latest {
                    continue;
                }
                if let Some(rgba) = RgbaImage::from_raw(frame.width, frame.height, frame.bgra) {
                    let render_img = Arc::new(RenderImage::new(smallvec![Frame::new(rgba)]));
                    if let Some(old) = self.video_tiles.insert(
                        frame.id.clone(),
                        RenderedVideoTile {
                            id: frame.id,
                            label: frame.label,
                            is_screen: frame.is_screen,
                            seq: frame.seq,
                            image: render_img,
                        },
                    ) {
                        self.retired_images.push(old.image);
                    }
                    changed = true;
                }
            }
        }

        changed
    }

    fn apply_ws_event(&mut self, ev: WsEvent) {
        match ev.event_type.as_str() {
            "message.created" => {
                if let Ok(msg) = serde_json::from_value::<ChatMessage>(ev.payload)
                    && self.selected_chat_id == Some(msg.chat_id)
                    && !self.messages.iter().any(|m| m.id == msg.id)
                {
                    self.messages.push(msg);
                }
            }
            "message.updated" => {
                if let Ok(msg) = serde_json::from_value::<ChatMessage>(ev.payload)
                    && let Some(existing) = self.messages.iter_mut().find(|m| m.id == msg.id)
                {
                    existing.content = msg.content;
                    existing.buttons = msg.buttons;
                }
            }
            "chat.created" | "chat.updated" | "chat.member_joined" | "chat.member_left" => {
                self.refresh_workspace();
            }
            "vote.created" | "vote.updated" | "vote.resolved" => {
                self.refresh_selected_chat();
            }
            "call.ringing" => {
                if let Some(cid_str) = ev.payload.get("chat_id").and_then(|v| v.as_str())
                    && let Ok(chat_id) = Uuid::parse_str(cid_str)
                {
                    let caller_name = ev
                        .payload
                        .get("caller_name")
                        .and_then(|v| v.as_str())
                        .unwrap_or("Someone")
                        .to_string();
                    self.incoming_call = Some(IncomingCallAlert {
                        chat_id,
                        caller_name,
                    });
                }
            }
            "call.ended" => {
                if let Some(cid_str) = ev.payload.get("chat_id").and_then(|v| v.as_str())
                    && let Ok(cid) = Uuid::parse_str(cid_str)
                    && self
                        .incoming_call
                        .as_ref()
                        .map(|a| a.chat_id == cid)
                        .unwrap_or(false)
                {
                    self.incoming_call = None;
                }
            }
            _ => {}
        }
    }

    fn set_language(&mut self, pref: LanguagePref) {
        self.config.language = pref;
        self.i18n = Localizer::load(pref);
        let _ = self.config.save();
    }

    fn set_theme(&mut self, pref: ThemePref) {
        self.config.theme = pref;
        let _ = self.config.save();
    }

    fn set_screen_preset(&mut self, preset: ScreenQualityPreset) {
        self.screen_preset = preset;
        self.config.screen_preset = preset.id().to_string();
        let _ = self.config.save();
        if self.call_snapshot.screen_sharing
            && let Some(session) = self.live_session.as_mut()
        {
            if let Err(e) = self.rt.block_on(session.set_screen_sharing(true, preset)) {
                self.error_banner = Some(
                    self.i18n
                        .t_fmt(58, &[("code", "SEIKA-DESK-4002"), ("message", &e)]),
                );
            } else {
                self.call_snapshot = session.snapshot();
            }
        }
    }

    fn handle_key_down(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        let ctrl = event.keystroke.modifiers.control || event.keystroke.modifiers.platform;
        let shift = event.keystroke.modifiers.shift;

        if ctrl && (key == "a" || key == "ф") {
            let field = self.active_field;
            if field != ActiveField::None {
                let len = self.field_char_len(field);
                self.input_selections.insert(
                    field,
                    FieldSelection {
                        anchor: 0,
                        cursor: len,
                    },
                );
                cx.notify();
            }
            cx.stop_propagation();
            return;
        }
        if ctrl && (key == "v" || key == "м") {
            if let Some(item) = cx.read_from_clipboard()
                && let Some(text) = item.text()
            {
                self.insert_text_at_cursor(text.trim_end_matches(['\r', '\n']));
                cx.notify();
            }
            cx.stop_propagation();
            return;
        }
        if ctrl && (key == "c" || key == "с") {
            if let Some(copied) = self.selected_or_all_copyable()
                && !copied.is_empty()
            {
                cx.write_to_clipboard(ClipboardItem::new_string(copied));
            }
            cx.stop_propagation();
            return;
        }
        if ctrl && (key == "x" || key == "ч") {
            if let Some(copied) = self.selected_or_all_copyable()
                && !copied.is_empty()
            {
                cx.write_to_clipboard(ClipboardItem::new_string(copied));
            }
            let field = self.active_field;
            if self.field_selection(field).has_selection() {
                self.delete_selected_range();
            } else if let Some(target) = self.active_input_mut() {
                target.clear();
                self.input_selections
                    .insert(field, FieldSelection::caret(0));
            }
            cx.notify();
            cx.stop_propagation();
            return;
        }
        if ctrl && (key == "u" || key == "г") {
            let field = self.active_field;
            if let Some(target) = self.active_input_mut() {
                target.clear();
                self.input_selections
                    .insert(field, FieldSelection::caret(0));
                cx.notify();
            }
            cx.stop_propagation();
            return;
        }

        match key {
            "left" => {
                self.move_cursor_left(ctrl, shift);
                cx.notify();
                cx.stop_propagation();
            }
            "right" => {
                self.move_cursor_right(ctrl, shift);
                cx.notify();
                cx.stop_propagation();
            }
            "home" => {
                self.move_cursor_home(shift);
                cx.notify();
                cx.stop_propagation();
            }
            "end" => {
                self.move_cursor_end(shift);
                cx.notify();
                cx.stop_propagation();
            }
            "backspace" => {
                self.backspace_at_cursor(ctrl);
                cx.notify();
                cx.stop_propagation();
            }
            "delete" => {
                self.delete_at_cursor();
                cx.notify();
                cx.stop_propagation();
            }
            "tab" => {
                let next = match self.active_field {
                    ActiveField::ServerUrl => ActiveField::Username,
                    ActiveField::Username => ActiveField::Password,
                    ActiveField::Password => {
                        if self.auth_step == AuthStep::Register {
                            ActiveField::InviteCode
                        } else {
                            ActiveField::ServerUrl
                        }
                    }
                    ActiveField::InviteCode => ActiveField::ServerUrl,
                    ActiveField::BotName => ActiveField::BotWebhookUrl,
                    ActiveField::BotWebhookUrl => ActiveField::BotName,
                    other => other,
                };
                self.select_field_end(next);
                cx.notify();
                cx.stop_propagation();
            }
            "escape" => {
                self.active_field = ActiveField::None;
                self.dragging_field = None;
                self.show_owner_leave_prompt = false;
                self.show_dm_picker = false;
                cx.notify();
                cx.stop_propagation();
            }
            "enter" => {
                match self.active_field {
                    ActiveField::ServerUrl => self.select_field_end(ActiveField::Username),
                    ActiveField::Username => self.select_field_end(ActiveField::Password),
                    ActiveField::Password | ActiveField::InviteCode => self.submit_auth(),
                    ActiveField::TotpCode => self.submit_totp(),
                    ActiveField::MessageDraft => self.send_current_message(),
                    ActiveField::GroupName => self.create_new_group(),
                    ActiveField::VoteNameDraft => self.propose_group_name_vote(),
                    ActiveField::BotName | ActiveField::BotWebhookUrl => self.create_new_bot(),
                    _ => {}
                }
                cx.notify();
                cx.stop_propagation();
            }
            _ => {}
        }
    }

    fn field_value(&self, field: ActiveField) -> Option<&str> {
        match field {
            ActiveField::ServerUrl => Some(&self.server_url_input),
            ActiveField::Username => Some(&self.username_input),
            ActiveField::Password => Some(&self.password_input),
            ActiveField::InviteCode => Some(&self.invite_input),
            ActiveField::TotpCode => Some(&self.totp_input),
            ActiveField::MessageDraft => Some(&self.message_draft),
            ActiveField::GroupName => Some(&self.new_group_name),
            ActiveField::VoteNameDraft => Some(&self.vote_name_draft),
            ActiveField::BotName => Some(&self.new_bot_name),
            ActiveField::BotWebhookUrl => Some(&self.new_bot_webhook),
            ActiveField::None => None,
        }
    }

    fn field_char_len(&self, field: ActiveField) -> usize {
        self.field_value(field)
            .map(|s| s.chars().count())
            .unwrap_or(0)
    }

    fn field_selection(&self, field: ActiveField) -> FieldSelection {
        let len = self.field_char_len(field);
        let sel = self
            .input_selections
            .get(&field)
            .copied()
            .unwrap_or_else(|| FieldSelection::caret(len));
        FieldSelection {
            anchor: sel.anchor.min(len),
            cursor: sel.cursor.min(len),
        }
    }

    fn selected_or_all_copyable(&self) -> Option<String> {
        let target = self.active_input_ref()?;
        let sel = self.field_selection(self.active_field);
        if sel.has_selection() {
            let (s, e) = sel.range();
            let sb = char_to_byte_idx(target, s);
            let eb = char_to_byte_idx(target, e);
            Some(target[sb..eb].to_string())
        } else {
            Some(target.to_string())
        }
    }

    fn select_field_end(&mut self, field: ActiveField) {
        self.active_field = field;
        let len = self.field_char_len(field);
        self.input_selections
            .insert(field, FieldSelection::caret(len));
    }

    fn delete_selected_range(&mut self) -> bool {
        let field = self.active_field;
        let sel = self.field_selection(field);
        if !sel.has_selection() {
            return false;
        }
        let (start_c, end_c) = sel.range();
        if let Some(target) = self.active_input_mut() {
            let start = char_to_byte_idx(target, start_c);
            let end = char_to_byte_idx(target, end_c);
            target.drain(start..end);
            self.input_selections
                .insert(field, FieldSelection::caret(start_c));
            return true;
        }
        false
    }

    fn insert_text_at_cursor(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        let field = self.active_field;
        self.delete_selected_range();
        let cur = self.field_selection(field).cursor;
        let added = text.chars().count();
        if let Some(target) = self.active_input_mut() {
            let byte_idx = char_to_byte_idx(target, cur);
            target.insert_str(byte_idx, text);
            self.input_selections
                .insert(field, FieldSelection::caret(cur + added));
        }
    }

    fn backspace_at_cursor(&mut self, by_word: bool) {
        if self.delete_selected_range() {
            return;
        }
        let field = self.active_field;
        let cur = self.field_selection(field).cursor;
        if cur == 0 {
            return;
        }
        if let Some(target) = self.active_input_mut() {
            let new_cur = if by_word {
                prev_word_boundary(target, cur)
            } else {
                cur - 1
            };
            let start = char_to_byte_idx(target, new_cur);
            let end = char_to_byte_idx(target, cur);
            target.drain(start..end);
            self.input_selections
                .insert(field, FieldSelection::caret(new_cur));
        }
    }

    fn delete_at_cursor(&mut self) {
        if self.delete_selected_range() {
            return;
        }
        let field = self.active_field;
        let cur = self.field_selection(field).cursor;
        if let Some(target) = self.active_input_mut() {
            let len = target.chars().count();
            if cur >= len {
                return;
            }
            let start = char_to_byte_idx(target, cur);
            let end = char_to_byte_idx(target, cur + 1);
            target.drain(start..end);
            self.input_selections
                .insert(field, FieldSelection::caret(cur));
        }
    }

    fn move_cursor_left(&mut self, by_word: bool, extend: bool) {
        let field = self.active_field;
        let Some(text) = self.field_value(field) else {
            return;
        };
        let sel = self.field_selection(field);
        if !extend && sel.has_selection() {
            let (start, _) = sel.range();
            self.input_selections
                .insert(field, FieldSelection::caret(start));
            return;
        }
        let next = if by_word {
            prev_word_boundary(text, sel.cursor)
        } else {
            sel.cursor.saturating_sub(1)
        };
        let updated = if extend {
            FieldSelection {
                anchor: sel.anchor,
                cursor: next,
            }
        } else {
            FieldSelection::caret(next)
        };
        self.input_selections.insert(field, updated);
    }

    fn move_cursor_right(&mut self, by_word: bool, extend: bool) {
        let field = self.active_field;
        let Some(text) = self.field_value(field) else {
            return;
        };
        let len = text.chars().count();
        let sel = self.field_selection(field);
        if !extend && sel.has_selection() {
            let (_, end) = sel.range();
            self.input_selections
                .insert(field, FieldSelection::caret(end));
            return;
        }
        let next = if by_word {
            next_word_boundary(text, sel.cursor)
        } else {
            (sel.cursor + 1).min(len)
        };
        let updated = if extend {
            FieldSelection {
                anchor: sel.anchor,
                cursor: next,
            }
        } else {
            FieldSelection::caret(next)
        };
        self.input_selections.insert(field, updated);
    }

    fn move_cursor_home(&mut self, extend: bool) {
        let field = self.active_field;
        if field == ActiveField::None {
            return;
        }
        let sel = self.field_selection(field);
        let updated = if extend {
            FieldSelection {
                anchor: sel.anchor,
                cursor: 0,
            }
        } else {
            FieldSelection::caret(0)
        };
        self.input_selections.insert(field, updated);
    }

    fn move_cursor_end(&mut self, extend: bool) {
        let field = self.active_field;
        let len = self.field_char_len(field);
        if field == ActiveField::None {
            return;
        }
        let sel = self.field_selection(field);
        let updated = if extend {
            FieldSelection {
                anchor: sel.anchor,
                cursor: len,
            }
        } else {
            FieldSelection::caret(len)
        };
        self.input_selections.insert(field, updated);
    }

    fn char_index_at_x(&self, field: ActiveField, click_x: Pixels) -> usize {
        if let Some(geom) = self.input_geometries.borrow().get(&field) {
            let local_x = (click_x - geom.text_origin_x + geom.scroll_x).max(px(0.0));
            let byte_idx = geom.line.closest_index_for_x(local_x);
            if geom.masked {
                let len = self.field_char_len(field);
                (byte_idx / "•".len()).min(len)
            } else if let Some(text) = self.field_value(field) {
                let mut clamped = byte_idx.min(text.len());
                while clamped > 0 && !text.is_char_boundary(clamped) {
                    clamped -= 1;
                }
                text[..clamped].chars().count()
            } else {
                0
            }
        } else {
            self.field_char_len(field)
        }
    }

    fn handle_input_mouse_down(
        &mut self,
        field: ActiveField,
        ev: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let same_field = self.active_field == field;
        self.active_field = field;
        window.focus(&self.focus_handle, cx);

        if ev.click_count >= 2 {
            let len = self.field_char_len(field);
            self.input_selections.insert(
                field,
                FieldSelection {
                    anchor: 0,
                    cursor: len,
                },
            );
            self.dragging_field = None;
        } else {
            let pos = self.char_index_at_x(field, ev.position.x);
            let sel = if ev.modifiers.shift && same_field {
                let prev = self.field_selection(field);
                FieldSelection {
                    anchor: prev.anchor,
                    cursor: pos,
                }
            } else {
                FieldSelection::caret(pos)
            };
            self.input_selections.insert(field, sel);
            self.dragging_field = Some(field);
        }
        cx.notify();
    }

    fn handle_mouse_move(&mut self, ev: &MouseMoveEvent, cx: &mut Context<Self>) {
        let Some(field) = self.dragging_field else {
            return;
        };
        if ev.pressed_button != Some(MouseButton::Left) {
            self.dragging_field = None;
            return;
        }
        let pos = self.char_index_at_x(field, ev.position.x);
        let prev = self.field_selection(field);
        if prev.cursor != pos {
            self.input_selections.insert(
                field,
                FieldSelection {
                    anchor: prev.anchor,
                    cursor: pos,
                },
            );
            cx.notify();
        }
    }

    fn handle_mouse_up(&mut self, _ev: &MouseUpEvent) {
        self.dragging_field = None;
    }

    fn active_input_ref(&self) -> Option<&str> {
        match self.active_field {
            ActiveField::ServerUrl => Some(&self.server_url_input),
            ActiveField::Username => Some(&self.username_input),
            ActiveField::Password => None,
            ActiveField::InviteCode => Some(&self.invite_input),
            ActiveField::TotpCode => Some(&self.totp_input),
            ActiveField::MessageDraft => Some(&self.message_draft),
            ActiveField::GroupName => Some(&self.new_group_name),
            ActiveField::VoteNameDraft => Some(&self.vote_name_draft),
            ActiveField::BotName => Some(&self.new_bot_name),
            ActiveField::BotWebhookUrl => Some(&self.new_bot_webhook),
            ActiveField::None => None,
        }
    }

    fn active_input_mut(&mut self) -> Option<&mut String> {
        match self.active_field {
            ActiveField::ServerUrl => Some(&mut self.server_url_input),
            ActiveField::Username => Some(&mut self.username_input),
            ActiveField::Password => Some(&mut self.password_input),
            ActiveField::InviteCode => Some(&mut self.invite_input),
            ActiveField::TotpCode => Some(&mut self.totp_input),
            ActiveField::MessageDraft => Some(&mut self.message_draft),
            ActiveField::GroupName => Some(&mut self.new_group_name),
            ActiveField::VoteNameDraft => Some(&mut self.vote_name_draft),
            ActiveField::BotName => Some(&mut self.new_bot_name),
            ActiveField::BotWebhookUrl => Some(&mut self.new_bot_webhook),
            ActiveField::None => None,
        }
    }

    fn connect_server(&mut self) {
        self.error_banner = None;
        self.config.set_server_url(&self.server_url_input);
        let _ = self.config.save();
        match SeikaClient::new(&self.config.server_url) {
            Ok(client) => {
                let res = self.rt.block_on(client.fetch_meta());
                match res {
                    Ok(meta) => {
                        self.status_banner = Some(format!(
                            "{} v{} ({})",
                            self.i18n.t(54),
                            meta.version,
                            meta.registration_mode
                        ));
                        self.server_meta = Some(meta);
                        self.client = Some(client);
                    }
                    Err(e) => {
                        self.error_banner = Some(
                            self.i18n
                                .t_fmt(58, &[("code", e.code), ("message", &e.message)]),
                        );
                    }
                }
            }
            Err(e) => {
                self.error_banner = Some(
                    self.i18n
                        .t_fmt(58, &[("code", e.code), ("message", &e.message)]),
                );
            }
        }
    }

    fn submit_auth(&mut self) {
        self.error_banner = None;
        self.status_banner = None;
        let url_trimmed = self.server_url_input.trim().to_string();
        if url_trimmed.is_empty() {
            self.error_banner = Some(self.i18n.t_fmt(
                58,
                &[
                    ("code", "SEIKA-DESK-1001"),
                    ("message", "Server URL required"),
                ],
            ));
            return;
        }
        let needs_reconnect = self.client.is_none() || self.config.server_url != url_trimmed;
        if needs_reconnect {
            self.connect_server();
        }
        let Some(client) = self.client.clone() else {
            return;
        };
        let username = self.username_input.trim().to_string();
        let password = self.password_input.clone();
        let invite = self.invite_input.trim().to_string();

        let res = match self.auth_step {
            AuthStep::Register => self.rt.block_on(client.register(
                &username,
                Some(&username),
                &password,
                if invite.is_empty() {
                    None
                } else {
                    Some(invite.as_str())
                },
            )),
            AuthStep::Login | AuthStep::Choose => {
                self.rt.block_on(client.login(&username, &password))
            }
        };

        match res {
            Ok(challenge) => {
                self.config.saved_username = username;
                let _ = self.config.save();
                if let Some(old) = self.totp_qr_image.take() {
                    self.retired_images.push(old);
                }
                if let Some(uri) = challenge.totp_uri.as_deref() {
                    self.totp_qr_image = build_qr_render_image(uri);
                }
                self.challenge = Some(challenge);
                self.select_field_end(ActiveField::TotpCode);
                self.password_input.clear();
                self.input_selections
                    .insert(ActiveField::Password, FieldSelection::caret(0));
            }
            Err(e) => {
                self.error_banner = Some(
                    self.i18n
                        .t_fmt(58, &[("code", e.code), ("message", &e.message)]),
                );
            }
        }
    }

    fn submit_totp(&mut self) {
        let Some(client) = self.client.as_mut() else {
            return;
        };
        let Some(ch) = &self.challenge else {
            return;
        };
        self.error_banner = None;
        let res = self
            .rt
            .block_on(client.verify_totp(&ch.challenge_token, &self.totp_input));
        match res {
            Ok(session) => {
                client.set_access_token(Some(session.access_token.clone()));
                self.config.refresh_token = Some(session.refresh_token.clone());
                let _ = self.config.save();
                self.ws_rx = client.spawn_websocket(self.rt.handle()).ok();
                self.session = Some(session);
                self.challenge = None;
                if let Some(old) = self.totp_qr_image.take() {
                    self.retired_images.push(old);
                }
                self.totp_input.clear();
                self.active_field = ActiveField::MessageDraft;
                self.refresh_workspace();
            }
            Err(e) => {
                self.error_banner = Some(
                    self.i18n
                        .t_fmt(58, &[("code", e.code), ("message", &e.message)]),
                );
            }
        }
    }

    fn refresh_workspace(&mut self) {
        let Some(client) = self.client.clone() else {
            return;
        };
        if let Ok(users) = self.rt.block_on(client.list_users("")) {
            self.users = users;
        }
        if let Ok(chats) = self.rt.block_on(client.list_chats()) {
            if self.selected_chat_id.is_none() {
                self.selected_chat_id = chats.first().map(|c| c.id);
            }
            self.chats = chats;
        }
        if let Ok(bots) = self.rt.block_on(client.list_bots()) {
            self.bots = bots;
        }
        self.refresh_selected_chat();
    }

    fn refresh_selected_chat(&mut self) {
        let (Some(client), Some(chat_id)) = (self.client.clone(), self.selected_chat_id) else {
            return;
        };
        if let Ok(msgs) = self.rt.block_on(client.list_messages(chat_id)) {
            self.messages = msgs;
        }
        if let Ok(votes) = self.rt.block_on(client.list_votes(chat_id)) {
            self.votes = votes;
        }
    }

    fn send_current_message(&mut self) {
        let (Some(client), Some(chat_id)) = (self.client.clone(), self.selected_chat_id) else {
            return;
        };
        let text = self.message_draft.trim().to_string();
        if text.is_empty() {
            return;
        }
        match self.rt.block_on(client.send_message(chat_id, &text)) {
            Ok(msg) => {
                self.message_draft.clear();
                if !self.messages.iter().any(|m| m.id == msg.id) {
                    self.messages.push(msg);
                }
            }
            Err(e) => {
                self.error_banner = Some(
                    self.i18n
                        .t_fmt(58, &[("code", e.code), ("message", &e.message)]),
                );
            }
        }
    }

    fn attach_and_send_file(&mut self) {
        let (Some(client), Some(chat_id)) = (self.client.clone(), self.selected_chat_id) else {
            return;
        };
        let Some(path) = rfd::FileDialog::new().pick_file() else {
            return;
        };
        match self.rt.block_on(client.upload_file(chat_id, &path)) {
            Ok(att) => {
                let caption = if self.message_draft.trim().is_empty() {
                    format!("Uploaded {}", att.filename)
                } else {
                    self.message_draft.trim().to_string()
                };
                match self.rt.block_on(client.send_message_with_attachments(
                    chat_id,
                    &caption,
                    &[att.id],
                )) {
                    Ok(msg) => {
                        self.message_draft.clear();
                        if !self.messages.iter().any(|m| m.id == msg.id) {
                            self.messages.push(msg);
                        }
                    }
                    Err(e) => {
                        self.error_banner = Some(
                            self.i18n
                                .t_fmt(58, &[("code", e.code), ("message", &e.message)]),
                        );
                    }
                }
            }
            Err(e) => {
                self.error_banner = Some(
                    self.i18n
                        .t_fmt(58, &[("code", e.code), ("message", &e.message)]),
                );
            }
        }
    }

    fn upload_user_avatar(&mut self) {
        let Some(client) = self.client.clone() else {
            return;
        };
        let Some(path) = rfd::FileDialog::new()
            .add_filter("Images", &["png", "jpg", "jpeg", "webp", "gif"])
            .pick_file()
        else {
            return;
        };
        match self.rt.block_on(client.upload_my_avatar(&path)) {
            Ok(_) => self.status_banner = Some("Avatar updated".to_string()),
            Err(e) => {
                self.error_banner = Some(
                    self.i18n
                        .t_fmt(58, &[("code", e.code), ("message", &e.message)]),
                );
            }
        }
    }

    fn open_or_create_dm(&mut self, peer_user_id: Uuid) {
        let Some(client) = self.client.clone() else {
            return;
        };
        match self.rt.block_on(client.create_direct_chat(peer_user_id)) {
            Ok(chat) => {
                self.show_dm_picker = false;
                self.selected_chat_id = Some(chat.id);
                if !self.chats.iter().any(|c| c.id == chat.id) {
                    self.chats.insert(0, chat);
                }
                self.refresh_selected_chat();
            }
            Err(e) => {
                self.error_banner = Some(
                    self.i18n
                        .t_fmt(58, &[("code", e.code), ("message", &e.message)]),
                );
            }
        }
    }

    fn create_new_group(&mut self) {
        let Some(client) = self.client.clone() else {
            return;
        };
        let name = self.new_group_name.trim().to_string();
        if name.is_empty() {
            return;
        }
        match self
            .rt
            .block_on(client.create_group(&name, &self.new_group_mode, &[]))
        {
            Ok(chat) => {
                self.new_group_name.clear();
                self.selected_chat_id = Some(chat.id);
                self.chats.insert(0, chat);
                self.refresh_selected_chat();
            }
            Err(e) => {
                self.error_banner = Some(
                    self.i18n
                        .t_fmt(58, &[("code", e.code), ("message", &e.message)]),
                );
            }
        }
    }

    fn propose_group_name_vote(&mut self) {
        let (Some(client), Some(chat_id)) = (self.client.clone(), self.selected_chat_id) else {
            return;
        };
        let name = self.vote_name_draft.trim().to_string();
        if name.is_empty() {
            return;
        }
        let open_name_vote = self
            .votes
            .iter()
            .find(|v| v.status == "open" && v.kind == "change_name")
            .map(|v| v.id);
        let res = match open_name_vote {
            Some(vid) => self.rt.block_on(client.add_vote_name_option(vid, &name)),
            None => self.rt.block_on(client.create_name_vote(chat_id, &name)),
        };
        match res {
            Ok(_) => {
                self.vote_name_draft.clear();
                self.refresh_selected_chat();
            }
            Err(e) => {
                self.error_banner = Some(
                    self.i18n
                        .t_fmt(58, &[("code", e.code), ("message", &e.message)]),
                );
            }
        }
    }

    fn cast_vote_binary(&mut self, vote_id: Uuid, approve: bool) {
        let Some(client) = self.client.clone() else {
            return;
        };
        if let Err(e) = self.rt.block_on(client.cast_binary_vote(vote_id, approve)) {
            self.error_banner = Some(
                self.i18n
                    .t_fmt(58, &[("code", e.code), ("message", &e.message)]),
            );
        } else {
            self.refresh_workspace();
        }
    }

    fn cast_vote_option(&mut self, vote_id: Uuid, option_id: Uuid) {
        let Some(client) = self.client.clone() else {
            return;
        };
        if let Err(e) = self
            .rt
            .block_on(client.cast_option_vote(vote_id, option_id))
        {
            self.error_banner = Some(
                self.i18n
                    .t_fmt(58, &[("code", e.code), ("message", &e.message)]),
            );
        } else {
            self.refresh_workspace();
        }
    }

    fn trigger_leave_group(&mut self, action: Option<&str>, successor: Option<Uuid>) {
        let (Some(client), Some(chat_id)) = (self.client.clone(), self.selected_chat_id) else {
            return;
        };
        match self
            .rt
            .block_on(client.leave_group(chat_id, action, successor))
        {
            Ok(_) => {
                self.show_owner_leave_prompt = false;
                self.selected_chat_id = None;
                self.refresh_workspace();
            }
            Err(e) => {
                self.error_banner = Some(
                    self.i18n
                        .t_fmt(58, &[("code", e.code), ("message", &e.message)]),
                );
            }
        }
    }

    fn create_new_bot(&mut self) {
        let Some(client) = self.client.clone() else {
            return;
        };
        let name = self.new_bot_name.trim().to_string();
        if name.is_empty() {
            return;
        }
        let webhook = self.new_bot_webhook.trim().to_string();
        match self.rt.block_on(client.create_bot(
            &name,
            if webhook.is_empty() {
                None
            } else {
                Some(webhook.as_str())
            },
        )) {
            Ok(bot) => {
                self.last_bot_secret_notice = Some(format!(
                    "Token: {} | HMAC Secret: {}",
                    bot.api_token.clone().unwrap_or_default(),
                    bot.signing_secret.clone().unwrap_or_default()
                ));
                self.new_bot_name.clear();
                self.new_bot_webhook.clear();
                self.bots.insert(0, bot);
            }
            Err(e) => {
                self.error_banner = Some(
                    self.i18n
                        .t_fmt(58, &[("code", e.code), ("message", &e.message)]),
                );
            }
        }
    }

    fn reroll_bot_token(&mut self, bot_id: Uuid) {
        let Some(client) = self.client.clone() else {
            return;
        };
        match self.rt.block_on(client.reroll_bot_token(bot_id)) {
            Ok(val) => {
                if let Some(tok) = val.get("api_token").and_then(|v| v.as_str()) {
                    self.last_bot_secret_notice = Some(format!("New Token: {tok}"));
                }
            }
            Err(e) => {
                self.error_banner = Some(
                    self.i18n
                        .t_fmt(58, &[("code", e.code), ("message", &e.message)]),
                );
            }
        }
    }

    fn click_bot_button(&mut self, msg_id: Uuid, action_id: &str) {
        let Some(client) = self.client.clone() else {
            return;
        };
        match self.rt.block_on(client.click_button(msg_id, action_id)) {
            Ok(val) => {
                if let Some(notice) = val.get("ephemeral_notice").and_then(|v| v.as_str()) {
                    self.status_banner = Some(notice.to_string());
                }
                self.refresh_selected_chat();
            }
            Err(e) => {
                self.error_banner = Some(
                    self.i18n
                        .t_fmt(58, &[("code", e.code), ("message", &e.message)]),
                );
            }
        }
    }

    fn start_or_join_call(&mut self) {
        let (Some(client), Some(chat_id)) = (self.client.clone(), self.selected_chat_id) else {
            return;
        };
        self.error_banner = None;
        if self.live_session.is_some() {
            self.leave_active_call();
        }
        match self.rt.block_on(client.start_or_join_call(chat_id)) {
            Ok(call) => {
                match self.rt.block_on(LiveCallSession::connect(
                    &call.livekit_url,
                    &call.livekit_token,
                    &call.e2ee_key_b64,
                    &call.room_name,
                    self.audio.clone(),
                    self.screen_preset,
                )) {
                    Ok(session) => {
                        self.call_snapshot = session.snapshot();
                        self.live_session = Some(session);
                        self.active_call = Some(call);
                        self.incoming_call = None;
                        self.status_banner = Some(format!(
                            "LiveKit call connected ({})",
                            self.call_snapshot.status_text
                        ));
                    }
                    Err(e) => {
                        let _ = self.rt.block_on(client.leave_call(chat_id));
                        self.error_banner = Some(
                            self.i18n
                                .t_fmt(58, &[("code", "SEIKA-DESK-4001"), ("message", &e)]),
                        );
                    }
                }
            }
            Err(e) => {
                self.error_banner = Some(
                    self.i18n
                        .t_fmt(58, &[("code", e.code), ("message", &e.message)]),
                );
            }
        }
    }

    fn leave_active_call(&mut self) {
        if let Some(session) = self.live_session.take() {
            self.rt.block_on(session.disconnect());
        }
        for (_, tile) in self.video_tiles.drain() {
            self.retired_images.push(tile.image);
        }
        self.call_snapshot = CallSnapshot::default();
        if let (Some(client), Some(call)) = (self.client.clone(), self.active_call.take()) {
            let _ = self.rt.block_on(client.leave_call(call.chat_id));
        }
    }

    fn toggle_mic(&mut self) {
        if let Some(session) = &self.live_session {
            let next = !self.call_snapshot.mic_enabled;
            session.set_mic_enabled(next);
            self.call_snapshot = session.snapshot();
        }
    }

    fn toggle_cam(&mut self) {
        if let Some(session) = self.live_session.as_mut() {
            let next = !self.call_snapshot.cam_enabled;
            if let Err(e) = self.rt.block_on(session.set_cam_enabled(next)) {
                self.error_banner = Some(
                    self.i18n
                        .t_fmt(58, &[("code", "SEIKA-DESK-4002"), ("message", &e)]),
                );
            }
            self.call_snapshot = session.snapshot();
        }
    }

    fn toggle_screen_share(&mut self) {
        if let Some(session) = self.live_session.as_mut() {
            let next = !self.call_snapshot.screen_sharing;
            if let Err(e) = self
                .rt
                .block_on(session.set_screen_sharing(next, self.screen_preset))
            {
                self.error_banner = Some(
                    self.i18n
                        .t_fmt(58, &[("code", "SEIKA-DESK-4002"), ("message", &e)]),
                );
            }
            self.call_snapshot = session.snapshot();
        }
    }

    fn sign_out(&mut self) {
        self.leave_active_call();
        self.session = None;
        self.challenge = None;
        self.auth_step = AuthStep::Choose;
        self.active_field = ActiveField::None;
        if let Some(old) = self.totp_qr_image.take() {
            self.retired_images.push(old);
        }
        self.ws_rx = None;
        self.chats.clear();
        self.messages.clear();
        self.votes.clear();
        self.bots.clear();
        self.users.clear();
        self.config.refresh_token = None;
        let _ = self.config.save();
    }

    #[allow(clippy::too_many_arguments)]
    fn render_input_box(
        &self,
        id: &'static str,
        label: String,
        value: &str,
        masked: bool,
        field: ActiveField,
        pal: Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let active = self.active_field == field;
        let shown: SharedString = if masked {
            "•".repeat(value.chars().count()).into()
        } else {
            value.to_string().into()
        };
        let sel = self.field_selection(field);
        let (sel_start_chars, sel_end_chars) = sel.range();
        let to_byte = |c: usize| {
            if masked {
                c * "•".len()
            } else {
                char_to_byte_idx(value, c)
            }
        };
        let cursor_byte = to_byte(sel.cursor);
        let sel_start_byte = to_byte(sel_start_chars);
        let sel_end_byte = to_byte(sel_end_chars);
        let geometries = self.input_geometries.clone();
        let text_color = pal.text;
        let accent_color = pal.accent;

        div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(div().text_sm().text_color(pal.muted).child(label))
            .child(
                div()
                    .id(id)
                    .w_full()
                    .min_h(px(44.0))
                    .px(px(14.0))
                    .py(px(10.0))
                    .rounded(px(8.0))
                    .bg(pal.bg)
                    .border_2()
                    .border_color(if active { pal.accent } else { pal.border })
                    .cursor_text()
                    .overflow_hidden()
                    .flex()
                    .items_center()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                            this.handle_input_mouse_down(field, ev, window, cx);
                        }),
                    )
                    .child(
                        canvas(
                            |_, _, _| {},
                            move |bounds, _, window, cx| {
                                let style = window.text_style();
                                let font_size = px(15.0);
                                let line_height = px(22.0);
                                let run = TextRun {
                                    len: shown.len(),
                                    font: style.font(),
                                    color: text_color.into(),
                                    background_color: None,
                                    underline: None,
                                    strikethrough: None,
                                };
                                let line = window.text_system().shape_line(
                                    shown.clone(),
                                    font_size,
                                    &[run],
                                    None,
                                );
                                let cursor_x = line.x_for_index(cursor_byte);
                                let visible_w = (bounds.size.width - px(4.0)).max(px(1.0));
                                let scroll_x = if cursor_x > visible_w {
                                    cursor_x - visible_w
                                } else {
                                    px(0.0)
                                };
                                geometries.borrow_mut().insert(
                                    field,
                                    InputGeometry {
                                        text_origin_x: bounds.origin.x,
                                        scroll_x,
                                        line: line.clone(),
                                        masked,
                                    },
                                );
                                if active && sel_start_byte < sel_end_byte {
                                    let x0 = (bounds.origin.x - scroll_x
                                        + line.x_for_index(sel_start_byte))
                                    .max(bounds.origin.x);
                                    let x1 = (bounds.origin.x - scroll_x
                                        + line.x_for_index(sel_end_byte))
                                    .min(bounds.origin.x + bounds.size.width);
                                    if x1 > x0 {
                                        let mut sel_bg: Hsla = accent_color.into();
                                        sel_bg.a = 0.35;
                                        let sel_bounds = Bounds::new(
                                            point(x0, bounds.origin.y + px(1.0)),
                                            size(
                                                x1 - x0,
                                                (bounds.size.height - px(2.0)).max(px(16.0)),
                                            ),
                                        );
                                        window.paint_quad(fill(sel_bounds, sel_bg));
                                    }
                                }
                                let origin = point(
                                    bounds.origin.x - scroll_x,
                                    bounds.origin.y + (bounds.size.height - line_height) * 0.5,
                                );
                                let _ = line.paint(
                                    origin,
                                    line_height,
                                    TextAlign::Left,
                                    None,
                                    window,
                                    cx,
                                );
                                if active {
                                    let caret_x = bounds.origin.x - scroll_x + cursor_x;
                                    let caret_bounds = Bounds::new(
                                        point(caret_x, bounds.origin.y + px(1.0)),
                                        size(px(2.0), (bounds.size.height - px(2.0)).max(px(16.0))),
                                    );
                                    window.paint_quad(fill(caret_bounds, accent_color));
                                }
                            },
                        )
                        .w_full()
                        .h(px(22.0)),
                    ),
            )
    }

    fn render_auth_view(&self, pal: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let mut card = div()
            .w(px(500.0))
            .p(px(28.0))
            .rounded(px(14.0))
            .bg(pal.surface)
            .border_1()
            .border_color(pal.border)
            .flex()
            .flex_col()
            .gap(px(14.0));

        if let Some(ch) = &self.challenge {
            card = card.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.0))
                    .child(
                        div()
                            .id("btn-back-totp")
                            .w(px(36.0))
                            .h(px(36.0))
                            .rounded(px(8.0))
                            .bg(pal.surface_alt)
                            .border_1()
                            .border_color(pal.border)
                            .text_color(pal.text)
                            .text_lg()
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.challenge = None;
                                this.totp_input.clear();
                                this.error_banner = None;
                                this.status_banner = None;
                                if let Some(old) = this.totp_qr_image.take() {
                                    this.retired_images.push(old);
                                }
                                this.select_field_end(ActiveField::Password);
                                window.focus(&this.focus_handle, cx);
                                cx.notify();
                            }))
                            .child("←"),
                    )
                    .child(
                        div()
                            .text_xl()
                            .text_color(pal.text)
                            .child(self.i18n.t(9).to_string()),
                    ),
            );

            if let Some(err) = &self.error_banner {
                card = card.child(
                    div()
                        .p(px(10.0))
                        .rounded(px(8.0))
                        .border_1()
                        .border_color(pal.danger)
                        .text_color(pal.danger)
                        .text_sm()
                        .child(err.clone()),
                );
            }

            if let Some(qr_img) = &self.totp_qr_image {
                card = card.child(
                    div()
                        .p(px(12.0))
                        .rounded(px(10.0))
                        .bg(gpui::rgb(0xffffff))
                        .flex()
                        .justify_center()
                        .child(
                            img(qr_img.clone())
                                .w(px(210.0))
                                .h(px(210.0))
                                .object_fit(ObjectFit::Contain),
                        ),
                );
            }
            if let Some(secret) = &ch.totp_secret {
                let secret_copy = secret.clone();
                card = card.child(
                    div()
                        .id("copy-totp-secret")
                        .p(px(10.0))
                        .rounded(px(8.0))
                        .bg(pal.surface_alt)
                        .cursor_pointer()
                        .flex()
                        .flex_col()
                        .gap(px(4.0))
                        .on_click(cx.listener(move |_, _, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(secret_copy.clone()));
                        }))
                        .child(
                            div()
                                .text_xs()
                                .text_color(pal.muted)
                                .child(self.i18n.t(11).to_string()),
                        )
                        .child(div().text_sm().text_color(pal.text).child(secret.clone())),
                );
            }
            card = card
                .child(self.render_input_box(
                    "input-totp",
                    self.i18n.t(9).to_string(),
                    &self.totp_input,
                    false,
                    ActiveField::TotpCode,
                    pal,
                    cx,
                ))
                .child(
                    div()
                        .id("btn-verify-totp")
                        .w_full()
                        .h(px(46.0))
                        .rounded(px(8.0))
                        .bg(pal.accent)
                        .text_color(pal.accent_text)
                        .text_base()
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.submit_totp();
                            cx.notify();
                        }))
                        .child(self.i18n.t(10).to_string()),
                );
        } else if self.auth_step == AuthStep::Choose {
            let mut header = div()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(10.0))
                .py(px(8.0));
            if let Some(icon_img) = &self.app_icon_image {
                header = header.child(
                    img(icon_img.clone())
                        .w(px(64.0))
                        .h(px(64.0))
                        .object_fit(ObjectFit::Contain),
                );
            }
            header = header.child(
                div()
                    .text_2xl()
                    .text_color(pal.text)
                    .child(self.i18n.t(1).to_string()),
            );

            card = card
                .child(header)
                .child(
                    div()
                        .id("btn-choose-login")
                        .w_full()
                        .h(px(48.0))
                        .rounded(px(8.0))
                        .bg(pal.accent)
                        .text_color(pal.accent_text)
                        .text_base()
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.auth_step = AuthStep::Login;
                            this.error_banner = None;
                            this.status_banner = None;
                            let first = if this.server_url_input.trim().is_empty() {
                                ActiveField::ServerUrl
                            } else {
                                ActiveField::Username
                            };
                            this.select_field_end(first);
                            window.focus(&this.focus_handle, cx);
                            cx.notify();
                        }))
                        .child(self.i18n.t(3).to_string()),
                )
                .child(
                    div()
                        .id("btn-choose-register")
                        .w_full()
                        .h(px(48.0))
                        .rounded(px(8.0))
                        .bg(pal.surface_alt)
                        .border_1()
                        .border_color(pal.border)
                        .text_color(pal.text)
                        .text_base()
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.auth_step = AuthStep::Register;
                            this.error_banner = None;
                            this.status_banner = None;
                            let first = if this.server_url_input.trim().is_empty() {
                                ActiveField::ServerUrl
                            } else {
                                ActiveField::Username
                            };
                            this.select_field_end(first);
                            window.focus(&this.focus_handle, cx);
                            cx.notify();
                        }))
                        .child(self.i18n.t(4).to_string()),
                );
        } else {
            let step_title = if self.auth_step == AuthStep::Login {
                self.i18n.t(3).to_string()
            } else {
                self.i18n.t(4).to_string()
            };
            card = card.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.0))
                    .child(
                        div()
                            .id("btn-back-auth")
                            .w(px(36.0))
                            .h(px(36.0))
                            .rounded(px(8.0))
                            .bg(pal.surface_alt)
                            .border_1()
                            .border_color(pal.border)
                            .text_color(pal.text)
                            .text_lg()
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.auth_step = AuthStep::Choose;
                                this.active_field = ActiveField::None;
                                this.error_banner = None;
                                this.status_banner = None;
                                cx.notify();
                            }))
                            .child("←"),
                    )
                    .child(div().text_xl().text_color(pal.text).child(step_title)),
            );

            if let Some(err) = &self.error_banner {
                card = card.child(
                    div()
                        .p(px(10.0))
                        .rounded(px(8.0))
                        .border_1()
                        .border_color(pal.danger)
                        .text_color(pal.danger)
                        .text_sm()
                        .child(err.clone()),
                );
            }

            card = card
                .child(self.render_input_box(
                    "input-server-url",
                    self.i18n.t(2).to_string(),
                    &self.server_url_input,
                    false,
                    ActiveField::ServerUrl,
                    pal,
                    cx,
                ))
                .child(self.render_input_box(
                    "input-username",
                    self.i18n.t(5).to_string(),
                    &self.username_input,
                    false,
                    ActiveField::Username,
                    pal,
                    cx,
                ))
                .child(self.render_input_box(
                    "input-password",
                    self.i18n.t(7).to_string(),
                    &self.password_input,
                    true,
                    ActiveField::Password,
                    pal,
                    cx,
                ));

            if self.auth_step == AuthStep::Register {
                card = card.child(self.render_input_box(
                    "input-invite",
                    self.i18n.t(8).to_string(),
                    &self.invite_input,
                    false,
                    ActiveField::InviteCode,
                    pal,
                    cx,
                ));
            }

            card = card.child(
                div()
                    .id("btn-submit-auth")
                    .w_full()
                    .h(px(46.0))
                    .rounded(px(8.0))
                    .bg(pal.accent)
                    .text_color(pal.accent_text)
                    .text_base()
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.submit_auth();
                        cx.notify();
                    }))
                    .child(if self.auth_step == AuthStep::Login {
                        self.i18n.t(3).to_string()
                    } else {
                        self.i18n.t(4).to_string()
                    }),
            );
        }

        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .child(card)
    }

    fn render_workspace(&self, pal: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let selected_chat = self
            .selected_chat_id
            .and_then(|id| self.chats.iter().find(|c| c.id == id));

        let mut brand_row = div().flex().items_center().gap(px(8.0)).pb(px(4.0));
        if let Some(icon_img) = &self.app_icon_image {
            brand_row = brand_row.child(
                img(icon_img.clone())
                    .w(px(26.0))
                    .h(px(26.0))
                    .object_fit(ObjectFit::Contain),
            );
        }
        brand_row = brand_row.child(
            div()
                .text_base()
                .text_color(pal.text)
                .child(self.i18n.t(1).to_string()),
        );

        let mut sidebar = div()
            .w(px(270.0))
            .h_full()
            .p(px(12.0))
            .bg(pal.sidebar)
            .border_r_1()
            .border_color(pal.border)
            .flex()
            .flex_col()
            .gap(px(10.0))
            .child(brand_row)
            .child(
                div()
                    .flex()
                    .gap(px(6.0))
                    .child(
                        div()
                            .id("nav-chats")
                            .px(px(8.0))
                            .py(px(5.0))
                            .rounded(px(6.0))
                            .bg(if self.tab == ScreenTab::Chats {
                                pal.accent
                            } else {
                                pal.surface
                            })
                            .text_color(if self.tab == ScreenTab::Chats {
                                pal.accent_text
                            } else {
                                pal.text
                            })
                            .text_xs()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.tab = ScreenTab::Chats;
                                cx.notify();
                            }))
                            .child(self.i18n.t(12).to_string()),
                    )
                    .child(
                        div()
                            .id("nav-bots")
                            .px(px(8.0))
                            .py(px(5.0))
                            .rounded(px(6.0))
                            .bg(if self.tab == ScreenTab::Bots {
                                pal.accent
                            } else {
                                pal.surface
                            })
                            .text_color(if self.tab == ScreenTab::Bots {
                                pal.accent_text
                            } else {
                                pal.text
                            })
                            .text_xs()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.tab = ScreenTab::Bots;
                                cx.notify();
                            }))
                            .child(self.i18n.t(17).to_string()),
                    )
                    .child(
                        div()
                            .id("nav-settings")
                            .px(px(8.0))
                            .py(px(5.0))
                            .rounded(px(6.0))
                            .bg(if self.tab == ScreenTab::Settings {
                                pal.accent
                            } else {
                                pal.surface
                            })
                            .text_color(if self.tab == ScreenTab::Settings {
                                pal.accent_text
                            } else {
                                pal.text
                            })
                            .text_xs()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.tab = ScreenTab::Settings;
                                cx.notify();
                            }))
                            .child(self.i18n.t(18).to_string()),
                    ),
            )
            .child(
                div()
                    .id("btn-toggle-dm-picker")
                    .px(px(10.0))
                    .py(px(6.0))
                    .rounded(px(6.0))
                    .bg(pal.surface)
                    .border_1()
                    .border_color(pal.border)
                    .text_xs()
                    .text_color(pal.text)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.show_dm_picker = !this.show_dm_picker;
                        cx.notify();
                    }))
                    .child(format!("+ {}", self.i18n.t(13))),
            );

        if self.show_dm_picker {
            let me_id = self.session.as_ref().map(|s| s.user.id);
            let mut dm_box = div()
                .p(px(6.0))
                .rounded(px(6.0))
                .bg(pal.surface)
                .border_1()
                .border_color(pal.accent)
                .flex()
                .flex_col()
                .gap(px(4.0));
            for (idx, u) in self.users.iter().enumerate() {
                if Some(u.id) == me_id {
                    continue;
                }
                let uid = u.id;
                let dot = if u.online { "● " } else { "○ " };
                dm_box = dm_box.child(
                    div()
                        .id(("dm-user", idx))
                        .px(px(8.0))
                        .py(px(5.0))
                        .rounded(px(4.0))
                        .bg(pal.surface_alt)
                        .text_xs()
                        .text_color(pal.text)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.open_or_create_dm(uid);
                            cx.notify();
                        }))
                        .child(format!("{dot}{} (@{})", u.display_name, u.username)),
                );
            }
            sidebar = sidebar.child(dm_box);
        }

        for (idx, chat) in self.chats.iter().enumerate() {
            let cid = chat.id;
            let active = self.selected_chat_id == Some(cid);
            let title = chat
                .name
                .clone()
                .unwrap_or_else(|| format!("DM {}", &cid.to_string()[..6]));
            let badge = if chat.governance_mode == "communist" {
                " [Vote]"
            } else if chat.kind == "group" {
                " [Owner]"
            } else {
                ""
            };
            let call_dot = if chat.active_call_id.is_some() {
                " [LIVE]"
            } else {
                ""
            };
            sidebar = sidebar.child(
                div()
                    .id(("chat-item", idx))
                    .px(px(10.0))
                    .py(px(8.0))
                    .rounded(px(6.0))
                    .bg(if active { pal.accent } else { pal.surface })
                    .text_color(if active { pal.accent_text } else { pal.text })
                    .text_sm()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.selected_chat_id = Some(cid);
                        this.tab = ScreenTab::Chats;
                        this.show_owner_leave_prompt = false;
                        this.refresh_selected_chat();
                        cx.notify();
                    }))
                    .child(format!("{title}{badge}{call_dot}")),
            );
        }

        // Create group mini-form at bottom of sidebar
        sidebar = sidebar.child(
            div()
                .mt_auto()
                .p(px(8.0))
                .rounded(px(8.0))
                .bg(pal.surface)
                .border_1()
                .border_color(pal.border)
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(self.render_input_box(
                    "input-group-name",
                    self.i18n.t(14).to_string(),
                    &self.new_group_name,
                    false,
                    ActiveField::GroupName,
                    pal,
                    cx,
                ))
                .child(
                    div()
                        .flex()
                        .gap(px(4.0))
                        .child(
                            div()
                                .id("btn-gov-owner")
                                .px(px(6.0))
                                .py(px(4.0))
                                .rounded(px(4.0))
                                .bg(if self.new_group_mode == "owner" {
                                    pal.accent
                                } else {
                                    pal.surface_alt
                                })
                                .text_color(if self.new_group_mode == "owner" {
                                    pal.accent_text
                                } else {
                                    pal.text
                                })
                                .text_xs()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.new_group_mode = "owner".to_string();
                                    cx.notify();
                                }))
                                .child("Owner"),
                        )
                        .child(
                            div()
                                .id("btn-gov-communist")
                                .px(px(6.0))
                                .py(px(4.0))
                                .rounded(px(4.0))
                                .bg(if self.new_group_mode == "communist" {
                                    pal.accent
                                } else {
                                    pal.surface_alt
                                })
                                .text_color(if self.new_group_mode == "communist" {
                                    pal.accent_text
                                } else {
                                    pal.text
                                })
                                .text_xs()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.new_group_mode = "communist".to_string();
                                    cx.notify();
                                }))
                                .child("Communist"),
                        )
                        .child(
                            div()
                                .id("btn-create-group")
                                .ml_auto()
                                .px(px(8.0))
                                .py(px(4.0))
                                .rounded(px(4.0))
                                .bg(pal.success)
                                .text_color(pal.accent_text)
                                .text_xs()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.create_new_group();
                                    cx.notify();
                                }))
                                .child("+"),
                        ),
                ),
        );

        let main_pane = match self.tab {
            ScreenTab::Chats => self
                .render_chat_pane(selected_chat, pal, cx)
                .into_any_element(),
            ScreenTab::Bots => self.render_bots_pane(pal, cx).into_any_element(),
            ScreenTab::Settings => self.render_settings_pane(pal, cx).into_any_element(),
        };

        div()
            .size_full()
            .flex()
            .child(sidebar)
            .child(div().flex_1().h_full().p(px(14.0)).child(main_pane))
    }

    fn render_chat_pane(
        &self,
        selected: Option<&ChatSummary>,
        pal: Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let mut root = div().size_full().flex().flex_col().gap(px(10.0));

        if let Some(err) = &self.error_banner {
            root = root.child(
                div()
                    .p(px(8.0))
                    .rounded(px(6.0))
                    .border_1()
                    .border_color(pal.danger)
                    .text_color(pal.danger)
                    .text_xs()
                    .child(err.clone()),
            );
        }

        if let Some(ring) = &self.incoming_call {
            let cid = ring.chat_id;
            root = root.child(
                div()
                    .p(px(10.0))
                    .rounded(px(8.0))
                    .bg(pal.success)
                    .text_color(pal.accent_text)
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(format!("Incoming call from {}", ring.caller_name))
                    .child(
                        div()
                            .flex()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .id("btn-accept-ring")
                                    .px(px(10.0))
                                    .py(px(4.0))
                                    .rounded(px(5.0))
                                    .bg(pal.bg)
                                    .text_color(pal.text)
                                    .text_xs()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.selected_chat_id = Some(cid);
                                        this.refresh_selected_chat();
                                        this.start_or_join_call();
                                        cx.notify();
                                    }))
                                    .child(self.i18n.t(20).to_string()),
                            )
                            .child(
                                div()
                                    .id("btn-dismiss-ring")
                                    .px(px(8.0))
                                    .py(px(4.0))
                                    .rounded(px(5.0))
                                    .bg(pal.danger)
                                    .text_color(pal.accent_text)
                                    .text_xs()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.incoming_call = None;
                                        cx.notify();
                                    }))
                                    .child("×"),
                            ),
                    ),
            );
        }

        // Call & Screen Share Control Bar
        let mut call_bar = div()
            .p(px(10.0))
            .rounded(px(8.0))
            .bg(pal.surface)
            .border_1()
            .border_color(pal.border)
            .flex()
            .items_center()
            .gap(px(8.0));

        if self.active_call.is_some() {
            call_bar = call_bar
                .child(
                    div()
                        .id("btn-leave-call")
                        .px(px(10.0))
                        .py(px(6.0))
                        .rounded(px(6.0))
                        .bg(pal.danger)
                        .text_color(pal.accent_text)
                        .text_xs()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.leave_active_call();
                            cx.notify();
                        }))
                        .child(self.i18n.t(21).to_string()),
                )
                .child(
                    div()
                        .id("btn-toggle-mic")
                        .px(px(10.0))
                        .py(px(6.0))
                        .rounded(px(6.0))
                        .bg(if self.call_snapshot.mic_enabled {
                            pal.success
                        } else {
                            pal.surface_alt
                        })
                        .text_color(if self.call_snapshot.mic_enabled {
                            pal.accent_text
                        } else {
                            pal.text
                        })
                        .text_xs()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.toggle_mic();
                            cx.notify();
                        }))
                        .child(self.i18n.t(25).to_string()),
                )
                .child(
                    div()
                        .id("btn-toggle-cam")
                        .px(px(10.0))
                        .py(px(6.0))
                        .rounded(px(6.0))
                        .bg(if self.call_snapshot.cam_enabled {
                            pal.accent
                        } else {
                            pal.surface_alt
                        })
                        .text_color(if self.call_snapshot.cam_enabled {
                            pal.accent_text
                        } else {
                            pal.text
                        })
                        .text_xs()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.toggle_cam();
                            cx.notify();
                        }))
                        .child(self.i18n.t(24).to_string()),
                )
                .child(
                    div()
                        .id("btn-toggle-screen")
                        .px(px(10.0))
                        .py(px(6.0))
                        .rounded(px(6.0))
                        .bg(if self.call_snapshot.screen_sharing {
                            pal.accent
                        } else {
                            pal.surface_alt
                        })
                        .text_color(if self.call_snapshot.screen_sharing {
                            pal.accent_text
                        } else {
                            pal.text
                        })
                        .text_xs()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.toggle_screen_share();
                            cx.notify();
                        }))
                        .child(if self.call_snapshot.screen_sharing {
                            self.i18n.t(23).to_string()
                        } else {
                            self.i18n.t(22).to_string()
                        }),
                );
        } else {
            call_bar = call_bar.child(
                div()
                    .id("btn-start-call")
                    .px(px(10.0))
                    .py(px(6.0))
                    .rounded(px(6.0))
                    .bg(pal.success)
                    .text_color(pal.accent_text)
                    .text_xs()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.start_or_join_call();
                        cx.notify();
                    }))
                    .child(self.i18n.t(19).to_string()),
            );
        }

        for (preset, label_id) in [
            (ScreenQualityPreset::Low, 27u32),
            (ScreenQualityPreset::Medium, 28u32),
            (ScreenQualityPreset::High, 29u32),
            (ScreenQualityPreset::Original, 30u32),
        ] {
            let active = self.screen_preset == preset;
            call_bar = call_bar.child(
                div()
                    .id(("preset", label_id as usize))
                    .px(px(8.0))
                    .py(px(5.0))
                    .rounded(px(5.0))
                    .bg(if active { pal.accent } else { pal.surface_alt })
                    .text_color(if active { pal.accent_text } else { pal.text })
                    .text_xs()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.set_screen_preset(preset);
                        cx.notify();
                    }))
                    .child(self.i18n.t(label_id).to_string()),
            );
        }

        if let Some(chat) = selected
            && chat.kind == "group"
        {
            let is_owner = self
                .session
                .as_ref()
                .map(|s| chat.owner_id == Some(s.user.id))
                .unwrap_or(false);
            call_bar = call_bar.child(
                div()
                    .id("btn-leave-group")
                    .ml_auto()
                    .px(px(8.0))
                    .py(px(5.0))
                    .rounded(px(5.0))
                    .bg(pal.surface_alt)
                    .border_1()
                    .border_color(pal.danger)
                    .text_color(pal.danger)
                    .text_xs()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if is_owner {
                            this.show_owner_leave_prompt = true;
                        } else {
                            this.trigger_leave_group(None, None);
                        }
                        cx.notify();
                    }))
                    .child(self.i18n.t(40).to_string()),
            );
        }

        root = root.child(call_bar);

        // Live GPU Video & Screen-Share Stage
        if self.active_call.is_some() {
            let mut stage = div()
                .p(px(10.0))
                .rounded(px(10.0))
                .bg(pal.surface)
                .border_1()
                .border_color(pal.accent)
                .flex()
                .flex_col()
                .gap(px(8.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .text_xs()
                        .text_color(pal.muted)
                        .child(format!(
                            "{} | Participants: {} | Preset: {}",
                            self.call_snapshot.status_text,
                            self.call_snapshot.participants.len() + 1,
                            self.screen_preset.id()
                        ))
                        .child(if self.call_snapshot.e2ee_active {
                            "E2EE: AES-GCM"
                        } else {
                            "DTLS-SRTP"
                        }),
                );

            if let Some(call_err) = &self.call_snapshot.error_text {
                stage = stage.child(
                    div()
                        .text_xs()
                        .text_color(pal.danger)
                        .child(call_err.clone()),
                );
            }

            if !self.video_tiles.is_empty() {
                let mut tiles_vec: Vec<&RenderedVideoTile> = self.video_tiles.values().collect();
                tiles_vec.sort_by(|a, b| b.is_screen.cmp(&a.is_screen).then(a.id.cmp(&b.id)));

                let mut grid = div().flex().flex_wrap().gap(px(8.0));
                for tile in tiles_vec {
                    let tile_h = if tile.is_screen { px(320.0) } else { px(180.0) };
                    let tile_w = if tile.is_screen { px(580.0) } else { px(280.0) };
                    grid = grid.child(
                        div()
                            .w(tile_w)
                            .rounded(px(8.0))
                            .bg(pal.bg)
                            .border_1()
                            .border_color(pal.border)
                            .p(px(6.0))
                            .flex()
                            .flex_col()
                            .gap(px(4.0))
                            .child(
                                img(tile.image.clone())
                                    .w_full()
                                    .h(tile_h)
                                    .object_fit(ObjectFit::Contain),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(pal.muted)
                                    .child(tile.label.clone()),
                            ),
                    );
                }
                stage = stage.child(grid);
            }

            root = root.child(stage);
        }

        // Owner leave decision modal
        if self.show_owner_leave_prompt
            && let Some(chat) = selected
        {
            let me_id = self.session.as_ref().map(|s| s.user.id);
            let mut modal = div()
                .p(px(12.0))
                .rounded(px(8.0))
                .bg(pal.surface_alt)
                .border_1()
                .border_color(pal.danger)
                .flex()
                .flex_col()
                .gap(px(8.0))
                .child(
                    div()
                        .text_sm()
                        .text_color(pal.text)
                        .child(self.i18n.t(41).to_string()),
                );

            for (idx, member) in chat.members.iter().enumerate() {
                if Some(member.user_id) == me_id || !member.eligible_owner_successor {
                    continue;
                }
                let target_id = member.user_id;
                modal = modal.child(
                    div()
                        .id(("successor", idx))
                        .px(px(10.0))
                        .py(px(6.0))
                        .rounded(px(6.0))
                        .bg(pal.accent)
                        .text_color(pal.accent_text)
                        .text_xs()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.trigger_leave_group(Some("transfer"), Some(target_id));
                            cx.notify();
                        }))
                        .child(format!("Transfer -> {}", member.display_name)),
                );
            }

            modal = modal.child(
                div()
                    .id("btn-convert-communist")
                    .px(px(10.0))
                    .py(px(6.0))
                    .rounded(px(6.0))
                    .bg(pal.surface)
                    .border_1()
                    .border_color(pal.border)
                    .text_color(pal.text)
                    .text_xs()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.trigger_leave_group(Some("convert_communist"), None);
                        cx.notify();
                    }))
                    .child(self.i18n.t(42).to_string()),
            );
            root = root.child(modal);
        }

        // Communist votes panel
        if let Some(chat) = selected
            && chat.governance_mode == "communist"
        {
            let mut vpanel = div()
                .p(px(10.0))
                .rounded(px(8.0))
                .bg(pal.surface)
                .border_1()
                .border_color(pal.border)
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(
                    div()
                        .text_xs()
                        .text_color(pal.muted)
                        .child(self.i18n.t(34).to_string()),
                )
                .child(self.render_input_box(
                    "input-vote-name",
                    self.i18n.t(35).to_string(),
                    &self.vote_name_draft,
                    false,
                    ActiveField::VoteNameDraft,
                    pal,
                    cx,
                ));

            for (vidx, vote) in self.votes.iter().filter(|v| v.status == "open").enumerate() {
                let vid = vote.id;
                let mut row = div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .text_xs()
                    .text_color(pal.text)
                    .child(format!(
                        "[{}] yes {}/{}",
                        vote.kind, vote.yes_votes, vote.required_yes
                    ));
                if vote.kind == "change_name" || vote.kind == "change_avatar" {
                    for (oidx, opt) in vote.options.iter().enumerate() {
                        let oid = opt.id;
                        row = row.child(
                            div()
                                .id(("vote-opt", vidx * 100 + oidx))
                                .px(px(6.0))
                                .py(px(3.0))
                                .rounded(px(4.0))
                                .bg(pal.badge_bg)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.cast_vote_option(vid, oid);
                                    cx.notify();
                                }))
                                .child(format!("{} ({})", opt.label, opt.votes)),
                        );
                    }
                } else {
                    row = row
                        .child(
                            div()
                                .id(("vote-yes", vidx))
                                .px(px(6.0))
                                .py(px(3.0))
                                .rounded(px(4.0))
                                .bg(pal.success)
                                .text_color(pal.accent_text)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.cast_vote_binary(vid, true);
                                    cx.notify();
                                }))
                                .child(self.i18n.t(38).to_string()),
                        )
                        .child(
                            div()
                                .id(("vote-no", vidx))
                                .px(px(6.0))
                                .py(px(3.0))
                                .rounded(px(4.0))
                                .bg(pal.danger)
                                .text_color(pal.accent_text)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.cast_vote_binary(vid, false);
                                    cx.notify();
                                }))
                                .child(self.i18n.t(39).to_string()),
                        );
                }
                vpanel = vpanel.child(row);
            }
            root = root.child(vpanel);
        }

        // Messages list with attachments & interactive bot buttons
        let mut feed = div()
            .flex_1()
            .p(px(10.0))
            .rounded(px(8.0))
            .bg(pal.surface)
            .border_1()
            .border_color(pal.border)
            .flex()
            .flex_col()
            .gap(px(8.0));

        for (midx, msg) in self.messages.iter().enumerate() {
            let sender = msg
                .sender_name
                .clone()
                .unwrap_or_else(|| "Member".to_string());
            let mut mbox = div()
                .p(px(8.0))
                .rounded(px(6.0))
                .bg(pal.surface_alt)
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(div().text_xs().text_color(pal.muted).child(sender))
                .child(
                    div()
                        .text_sm()
                        .text_color(pal.text)
                        .child(msg.content.clone()),
                );

            if !msg.attachments.is_empty() {
                let mut arow = div().flex().gap(px(6.0));
                for att in &msg.attachments {
                    arow = arow.child(
                        div()
                            .px(px(6.0))
                            .py(px(3.0))
                            .rounded(px(4.0))
                            .bg(pal.badge_bg)
                            .text_xs()
                            .text_color(pal.text)
                            .child(format!("{} ({} B)", att.filename, att.size_bytes)),
                    );
                }
                mbox = mbox.child(arow);
            }

            if !msg.buttons.is_empty() {
                let mut brow = div().flex().gap(px(6.0));
                for (bidx, btn) in msg.buttons.iter().enumerate() {
                    let mid = msg.id;
                    let aid = btn.id.clone();
                    let bg = match btn.style.as_str() {
                        "primary" => pal.accent,
                        "danger" => pal.danger,
                        _ => pal.surface,
                    };
                    let fg = if btn.style == "primary" || btn.style == "danger" {
                        pal.accent_text
                    } else {
                        pal.text
                    };
                    brow = brow.child(
                        div()
                            .id(("msg-btn", midx * 32 + bidx))
                            .px(px(10.0))
                            .py(px(5.0))
                            .rounded(px(5.0))
                            .bg(bg)
                            .border_1()
                            .border_color(pal.border)
                            .text_color(fg)
                            .text_xs()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.click_bot_button(mid, &aid);
                                cx.notify();
                            }))
                            .child(btn.label.clone()),
                    );
                }
                mbox = mbox.child(brow);
            }
            feed = feed.child(mbox);
        }

        root = root.child(feed).child(
            div()
                .flex()
                .items_end()
                .gap(px(8.0))
                .child(
                    div()
                        .id("btn-attach-file")
                        .px(px(12.0))
                        .py(px(9.0))
                        .rounded(px(6.0))
                        .bg(pal.surface_alt)
                        .border_1()
                        .border_color(pal.border)
                        .text_color(pal.text)
                        .text_sm()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.attach_and_send_file();
                            cx.notify();
                        }))
                        .child(self.i18n.t(33).to_string()),
                )
                .child(div().flex_1().child(self.render_input_box(
                    "input-message",
                    self.i18n.t(31).to_string(),
                    &self.message_draft,
                    false,
                    ActiveField::MessageDraft,
                    pal,
                    cx,
                )))
                .child(
                    div()
                        .id("btn-send-msg")
                        .px(px(14.0))
                        .py(px(9.0))
                        .rounded(px(6.0))
                        .bg(pal.accent)
                        .text_color(pal.accent_text)
                        .text_sm()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.send_current_message();
                            cx.notify();
                        }))
                        .child(self.i18n.t(32).to_string()),
                ),
        );

        root
    }

    fn render_bots_pane(&self, pal: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let mut root = div()
            .size_full()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .child(
                div()
                    .text_lg()
                    .text_color(pal.text)
                    .child(self.i18n.t(17).to_string()),
            )
            .child(self.render_input_box(
                "input-bot-name",
                self.i18n.t(43).to_string(),
                &self.new_bot_name,
                false,
                ActiveField::BotName,
                pal,
                cx,
            ))
            .child(self.render_input_box(
                "input-bot-webhook",
                "n8n Outbound Webhook URL".to_string(),
                &self.new_bot_webhook,
                false,
                ActiveField::BotWebhookUrl,
                pal,
                cx,
            ))
            .child(
                div()
                    .id("btn-create-bot")
                    .w(px(160.0))
                    .px(px(12.0))
                    .py(px(8.0))
                    .rounded(px(6.0))
                    .bg(pal.accent)
                    .text_color(pal.accent_text)
                    .text_sm()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.create_new_bot();
                        cx.notify();
                    }))
                    .child(self.i18n.t(43).to_string()),
            );

        if let Some(secret_note) = &self.last_bot_secret_notice {
            let copy_val = secret_note.clone();
            root = root.child(
                div()
                    .id("copy-bot-secret")
                    .p(px(10.0))
                    .rounded(px(6.0))
                    .bg(pal.badge_bg)
                    .text_xs()
                    .text_color(pal.text)
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(copy_val.clone()));
                    }))
                    .child(secret_note.clone()),
            );
        }

        for (idx, bot) in self.bots.iter().enumerate() {
            let bid = bot.id;
            root = root.child(
                div()
                    .p(px(10.0))
                    .rounded(px(8.0))
                    .bg(pal.surface)
                    .border_1()
                    .border_color(pal.border)
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .child(div().text_sm().text_color(pal.text).child(bot.name.clone()))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(pal.muted)
                                    .child(bot.webhook_path.clone()),
                            ),
                    )
                    .child(
                        div()
                            .id(("bot-reroll", idx))
                            .px(px(10.0))
                            .py(px(5.0))
                            .rounded(px(6.0))
                            .bg(pal.surface_alt)
                            .border_1()
                            .border_color(pal.border)
                            .text_xs()
                            .text_color(pal.text)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.reroll_bot_token(bid);
                                cx.notify();
                            }))
                            .child(self.i18n.t(44).to_string()),
                    ),
            );
        }

        root
    }

    fn render_settings_pane(&self, pal: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(
                div()
                    .text_lg()
                    .text_color(pal.text)
                    .child(self.i18n.t(18).to_string()),
            )
            .child(
                div()
                    .p(px(12.0))
                    .rounded(px(8.0))
                    .bg(pal.surface)
                    .border_1()
                    .border_color(pal.border)
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .child(
                        div()
                            .text_xs()
                            .text_color(pal.muted)
                            .child(self.i18n.t(46).to_string()),
                    )
                    .child(
                        div()
                            .flex()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .id("lang-auto")
                                    .px(px(10.0))
                                    .py(px(6.0))
                                    .rounded(px(6.0))
                                    .bg(if self.config.language == LanguagePref::Auto {
                                        pal.accent
                                    } else {
                                        pal.surface_alt
                                    })
                                    .text_color(if self.config.language == LanguagePref::Auto {
                                        pal.accent_text
                                    } else {
                                        pal.text
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.set_language(LanguagePref::Auto);
                                        cx.notify();
                                    }))
                                    .child(self.i18n.t(48).to_string()),
                            )
                            .child(
                                div()
                                    .id("lang-en")
                                    .px(px(10.0))
                                    .py(px(6.0))
                                    .rounded(px(6.0))
                                    .bg(if self.config.language == LanguagePref::En {
                                        pal.accent
                                    } else {
                                        pal.surface_alt
                                    })
                                    .text_color(if self.config.language == LanguagePref::En {
                                        pal.accent_text
                                    } else {
                                        pal.text
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.set_language(LanguagePref::En);
                                        cx.notify();
                                    }))
                                    .child("English"),
                            )
                            .child(
                                div()
                                    .id("lang-ru")
                                    .px(px(10.0))
                                    .py(px(6.0))
                                    .rounded(px(6.0))
                                    .bg(if self.config.language == LanguagePref::Ru {
                                        pal.accent
                                    } else {
                                        pal.surface_alt
                                    })
                                    .text_color(if self.config.language == LanguagePref::Ru {
                                        pal.accent_text
                                    } else {
                                        pal.text
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.set_language(LanguagePref::Ru);
                                        cx.notify();
                                    }))
                                    .child("Русский"),
                            ),
                    ),
            )
            .child(
                div()
                    .p(px(12.0))
                    .rounded(px(8.0))
                    .bg(pal.surface)
                    .border_1()
                    .border_color(pal.border)
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .child(
                        div()
                            .text_xs()
                            .text_color(pal.muted)
                            .child(self.i18n.t(47).to_string()),
                    )
                    .child(
                        div()
                            .flex()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .id("theme-system")
                                    .px(px(10.0))
                                    .py(px(6.0))
                                    .rounded(px(6.0))
                                    .bg(if self.config.theme == ThemePref::System {
                                        pal.accent
                                    } else {
                                        pal.surface_alt
                                    })
                                    .text_color(if self.config.theme == ThemePref::System {
                                        pal.accent_text
                                    } else {
                                        pal.text
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.set_theme(ThemePref::System);
                                        cx.notify();
                                    }))
                                    .child(self.i18n.t(48).to_string()),
                            )
                            .child(
                                div()
                                    .id("theme-light")
                                    .px(px(10.0))
                                    .py(px(6.0))
                                    .rounded(px(6.0))
                                    .bg(if self.config.theme == ThemePref::Light {
                                        pal.accent
                                    } else {
                                        pal.surface_alt
                                    })
                                    .text_color(if self.config.theme == ThemePref::Light {
                                        pal.accent_text
                                    } else {
                                        pal.text
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.set_theme(ThemePref::Light);
                                        cx.notify();
                                    }))
                                    .child(self.i18n.t(49).to_string()),
                            )
                            .child(
                                div()
                                    .id("theme-dark")
                                    .px(px(10.0))
                                    .py(px(6.0))
                                    .rounded(px(6.0))
                                    .bg(if self.config.theme == ThemePref::Dark {
                                        pal.accent
                                    } else {
                                        pal.surface_alt
                                    })
                                    .text_color(if self.config.theme == ThemePref::Dark {
                                        pal.accent_text
                                    } else {
                                        pal.text
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.set_theme(ThemePref::Dark);
                                        cx.notify();
                                    }))
                                    .child(self.i18n.t(50).to_string()),
                            ),
                    ),
            )
            .child(
                div()
                    .p(px(12.0))
                    .rounded(px(8.0))
                    .bg(pal.surface)
                    .border_1()
                    .border_color(pal.border)
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .child(div().text_sm().text_color(pal.text).child(format!(
                        "{}: {:?} / {:?} / {}",
                        self.i18n.t(52),
                        self.media.display,
                        self.media.gpu_vendor,
                        self.media.preferred_encoder.label()
                    )))
                    .child(
                        div()
                            .flex()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .id("toggle-studio-audio")
                                    .px(px(10.0))
                                    .py(px(6.0))
                                    .rounded(px(6.0))
                                    .bg(if self.config.studio_audio {
                                        pal.accent
                                    } else {
                                        pal.surface_alt
                                    })
                                    .text_color(if self.config.studio_audio {
                                        pal.accent_text
                                    } else {
                                        pal.text
                                    })
                                    .text_xs()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.config.studio_audio = !this.config.studio_audio;
                                        this.audio.bitrate_kbps =
                                            if this.config.studio_audio { 510 } else { 128 };
                                        let _ = this.config.save();
                                        cx.notify();
                                    }))
                                    .child(self.i18n.t(57).to_string()),
                            )
                            .child(
                                div()
                                    .id("toggle-noise-suppression")
                                    .px(px(10.0))
                                    .py(px(6.0))
                                    .rounded(px(6.0))
                                    .bg(if self.config.noise_suppression {
                                        pal.accent
                                    } else {
                                        pal.surface_alt
                                    })
                                    .text_color(if self.config.noise_suppression {
                                        pal.accent_text
                                    } else {
                                        pal.text
                                    })
                                    .text_xs()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.config.noise_suppression =
                                            !this.config.noise_suppression;
                                        this.audio.noise_suppression =
                                            this.config.noise_suppression;
                                        let _ = this.config.save();
                                        cx.notify();
                                    }))
                                    .child(self.i18n.t(56).to_string()),
                            )
                            .child(
                                div()
                                    .id("btn-upload-avatar")
                                    .px(px(10.0))
                                    .py(px(6.0))
                                    .rounded(px(6.0))
                                    .bg(pal.surface_alt)
                                    .border_1()
                                    .border_color(pal.border)
                                    .text_color(pal.text)
                                    .text_xs()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.upload_user_avatar();
                                        cx.notify();
                                    }))
                                    .child("Avatar"),
                            ),
                    ),
            )
            .child(
                div()
                    .id("btn-sign-out")
                    .w(px(140.0))
                    .px(px(12.0))
                    .py(px(8.0))
                    .rounded(px(6.0))
                    .bg(pal.danger)
                    .text_color(pal.accent_text)
                    .text_sm()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.sign_out();
                        cx.notify();
                    }))
                    .child(self.i18n.t(51).to_string()),
            )
    }
}

impl Focusable for SeikaApp {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl EntityInputHandler for SeikaApp {
    fn text_for_range(
        &mut self,
        _range: Range<usize>,
        _adjusted_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        None
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let len = self
            .active_input_mut()
            .map(|s| s.encode_utf16().count())
            .unwrap_or(0);
        Some(UTF16Selection {
            range: len..len,
            reversed: false,
        })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        None
    }

    fn unmark_text(&mut self, _window: &mut Window, _cx: &mut Context<Self>) {}

    fn replace_text_in_range(
        &mut self,
        _range: Option<Range<usize>>,
        text: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let cleaned = text.trim_end_matches(['\r', '\n']);
        if !cleaned.is_empty() {
            self.insert_text_at_cursor(cleaned);
            cx.notify();
        }
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        _range: Option<Range<usize>>,
        new_text: &str,
        _new_selected_range: Option<Range<usize>>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let cleaned = new_text.trim_end_matches(['\r', '\n']);
        if !cleaned.is_empty() {
            self.insert_text_at_cursor(cleaned);
            cx.notify();
        }
    }

    fn bounds_for_range(
        &mut self,
        _range_utf16: Range<usize>,
        element_bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        Some(element_bounds)
    }

    fn character_index_for_point(
        &mut self,
        _point: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }

    fn accepts_text_input(&self, _window: &mut Window, _cx: &mut Context<Self>) -> bool {
        self.active_field != ActiveField::None
    }
}

impl Render for SeikaApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Release GPU textures for replaced video frames to keep VRAM usage flat
        for old in self.retired_images.drain(..) {
            let _ = window.drop_image(old);
        }

        let system_dark = matches!(
            window.appearance(),
            gpui::WindowAppearance::Dark | gpui::WindowAppearance::VibrantDark
        );
        let pal = Palette::resolve(self.config.theme, system_dark);

        let body = if self.session.is_some() {
            self.render_workspace(pal, cx).into_any_element()
        } else {
            self.render_auth_view(pal, cx).into_any_element()
        };

        let view = cx.entity();
        let focus_handle = self.focus_handle.clone();

        div()
            .size_full()
            .bg(pal.bg)
            .text_color(pal.text)
            .track_focus(&self.focus_handle)
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                this.handle_mouse_move(event, cx);
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, event: &MouseUpEvent, _, _| {
                    this.handle_mouse_up(event);
                }),
            )
            .on_key_down(cx.listener(|this, event, _, cx| {
                this.handle_key_down(event, cx);
            }))
            .child(
                canvas(
                    |_, _, _| {},
                    move |bounds, _, window, cx| {
                        window.handle_input(
                            &focus_handle,
                            ElementInputHandler::new(bounds, view),
                            cx,
                        );
                    },
                )
                .absolute()
                .size_0(),
            )
            .child(body)
    }
}

fn build_qr_render_image(uri: &str) -> Option<Arc<RenderImage>> {
    let code = qrcode::QrCode::new(uri.as_bytes()).ok()?;
    let width = code.width();
    let quiet = 4usize;
    let total = width + quiet * 2;
    let scale = (220 / total).max(4);
    let img_side = (total * scale) as u32;
    let colors = code.to_colors();

    let mut bgra = vec![255u8; (img_side as usize) * (img_side as usize) * 4];
    for my in 0..width {
        for mx in 0..width {
            if matches!(colors[my * width + mx], qrcode::Color::Dark) {
                let x0 = (mx + quiet) * scale;
                let y0 = (my + quiet) * scale;
                for dy in 0..scale {
                    let row = (y0 + dy) * (img_side as usize);
                    for dx in 0..scale {
                        let idx = (row + x0 + dx) * 4;
                        bgra[idx] = 0;
                        bgra[idx + 1] = 0;
                        bgra[idx + 2] = 0;
                        bgra[idx + 3] = 255;
                    }
                }
            }
        }
    }

    let rgba = RgbaImage::from_raw(img_side, img_side, bgra)?;
    Some(Arc::new(RenderImage::new(smallvec![Frame::new(rgba)])))
}

fn build_png_render_image(png_bytes: &[u8]) -> Option<Arc<RenderImage>> {
    let img = image::load_from_memory_with_format(png_bytes, image::ImageFormat::Png).ok()?;
    let rgba = img.to_rgba8();
    let (w, h) = rgba.dimensions();
    let mut bgra = rgba.into_raw();
    for px in bgra.as_chunks_mut::<4>().0 {
        px.swap(0, 2);
    }
    let frame_img = RgbaImage::from_raw(w, h, bgra)?;
    Some(Arc::new(RenderImage::new(smallvec![Frame::new(frame_img)])))
}

fn char_to_byte_idx(s: &str, char_idx: usize) -> usize {
    s.char_indices()
        .nth(char_idx)
        .map(|(i, _)| i)
        .unwrap_or(s.len())
}

fn prev_word_boundary(s: &str, cur: usize) -> usize {
    let chars: Vec<char> = s.chars().collect();
    let mut i = cur.min(chars.len());
    while i > 0 && !chars[i - 1].is_alphanumeric() {
        i -= 1;
    }
    while i > 0 && chars[i - 1].is_alphanumeric() {
        i -= 1;
    }
    i
}

fn next_word_boundary(s: &str, cur: usize) -> usize {
    let chars: Vec<char> = s.chars().collect();
    let mut i = cur.min(chars.len());
    while i < chars.len() && chars[i].is_alphanumeric() {
        i += 1;
    }
    while i < chars.len() && !chars[i].is_alphanumeric() {
        i += 1;
    }
    i
}
