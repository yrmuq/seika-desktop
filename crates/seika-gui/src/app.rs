use crate::metrics::{Metric, Metrics};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU16, Ordering};
use std::time::{Duration, Instant, SystemTime};

use gpui::prelude::FluentBuilder;
use gpui::{
    App, AppContext, Bounds, ClipboardItem, Context, ElementInputHandler, EntityInputHandler,
    FocusHandle, Focusable, Hsla, InteractiveElement, IntoElement, KeyDownEvent, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, ObjectFit, ParentElement, Pixels, Point, Render,
    RenderImage, ScrollHandle, ShapedLine, SharedString, StatefulInteractiveElement, Styled,
    StyledImage, TextAlign, TextRun, UTF16Selection, Window, canvas, div, fill, img, point, px,
    size,
};
use image::{Frame, RgbaImage};
use seika_core::client::SeikaClient;
use seika_core::config::{AppConfig, ConfigState, LanguagePref, ThemePref};
use seika_core::i18n::Localizer;
use seika_core::models::{
    AuthChallenge, AuthSession, BotInfo, CallJoinInfo, ChatMessage, ChatSummary, GroupVote,
    ServerMeta, UserInfo, WsEvent,
};
use seika_media::rtc::{
    AudioAppInfo, CallConnectError, CallSnapshot, CaptureSourceInfo, LiveCallSession,
    ScreenAudioTarget, ScreenShareMode, ScreenShareRequest, SharedVideoFrames, list_audio_apps,
    list_capture_sources,
};
use seika_media::sound_cues::{self, Cue, RingtoneHandle};
use seika_media::{AudioSettings, DisplayBackend, ScreenQualityPreset, detect_display_backend};
use smallvec::smallvec;
use tokio::runtime::Handle;
use tokio::sync::mpsc::UnboundedReceiver;
use tokio::sync::oneshot::{self, error::TryRecvError};
use uuid::Uuid;

use crate::APP_ICON_PNG;
use crate::theme::{
    CustomColors, Palette, format_hex_rgb, hsv_to_rgb_u32, parse_hex_rgb, rgb_u32_to_hsv,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum ActiveField {
    Number(Metric),
    None,
    ServerUrl,
    Username,
    Password,
    InviteCode,
    TotpCode,
    ChatSearch,
    MessageSearch,
    DirectorySearch,
    GroupMemberSearch,
    EmojiSearch,
    MessageDraft,
    GroupName,
    VoteNameDraft,
    BotUsername,
    BotName,
    BotEditName,
    BotEditUsername,
    ProfileDisplayName,
    ProfileUsername,
    ColorAccentHex,
    ColorBubbleOutHex,
    ColorBubbleInHex,
    ColorAttachmentHex,
    ColorPickerHex,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum InlineEditField {
    ProfileName,
    ProfileUsername,
    BotName,
    BotUsername,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ConfirmAction {
    SignOut,
    DeleteBot,
    RerollBotToken,
    OpenLocalFile(local_files::FileRequest),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SettingsTab {
    General,
    Sound,
    Camera,
    Notifications,
    Dev,
    Themes,
    About,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ColorTarget {
    Accent,
    BubbleOut,
    BubbleIn,
    Attachment,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ColorDragMode {
    Sv,
    Hue,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ActiveModal {
    NewDm,
    NewGroup,
    GroupInfo,
    Bots,
    BotProfile,
    AddAccount,
    Settings,
    Profile,
    PeerProfile,
    ScreenShare,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SettingsDropdown {
    Language,
    Corner,
    NotificationPreview,
    MessageSound,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum SliderKind {
    CueVolume,
    MessageSoundVolume,
    Camera(usize),
    NoiseSuppression,
    Clicks,
    Delay,
    MicVolume,
    CallVolume,
    StreamVolume(Uuid),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CallPopover {
    Resolution,
    Fps,
    Volume,
    StreamVolume(Uuid),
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

pub(crate) struct RenderedVideoTile {
    pub(crate) id: String,
    pub(crate) label: String,
    pub(crate) is_screen: bool,
    pub(crate) seq: u64,
    pub(crate) image: Arc<RenderImage>,
}

pub(crate) struct IncomingCallAlert {
    pub(crate) call_id: Uuid,
    pub(crate) chat_id: Uuid,
    pub(crate) caller_name: String,
}

enum AuthTaskResult {
    Challenge {
        client: SeikaClient,
        meta: Option<ServerMeta>,
        challenge: AuthChallenge,
    },
    Restored {
        client: SeikaClient,
        result: seika_core::errors::ClientResult<AuthSession>,
    },
    Session {
        client: SeikaClient,
        session: AuthSession,
    },
    Err {
        code: &'static str,
        message: String,
    },
}

enum CallConnectResult {
    Connected {
        call: Box<CallJoinInfo>,
        session: Box<LiveCallSession>,
        mic_failed: bool,
    },
    Err {
        code: &'static str,
        message: u32,
        expected: Option<Uuid>,
    },
}

#[path = "accounts.rs"]
mod accounts;
#[path = "activity.rs"]
pub(crate) mod activity;
#[path = "auth_ui.rs"]
mod auth_ui;
#[path = "chat.rs"]
pub(crate) mod chat;
#[path = "composer.rs"]
mod composer;
#[path = "local_files.rs"]
pub(crate) mod local_files;
#[path = "voice.rs"]
pub(crate) mod voice;
#[derive(Default)]
pub(crate) struct CallUi {
    pub stage_height: Rc<std::cell::Cell<f32>>,
    pub stage_resized: bool,
    pub joined: Option<Instant>,
    pub panel_focused: bool,
    pub speaker: Option<String>,
    wave: call_window::VoiceWave,
    pub voice_before_mute: Option<u16>,
    pub streams_before_mute: HashMap<String, u16>,
    pub pending: Option<Uuid>,
    expected: Option<Uuid>,
    pub failed: Option<(Uuid, Uuid)>,
    pub connection: Option<Uuid>,
    ping: Option<Instant>,
    ended: Option<oneshot::Receiver<bool>>,
    pub absent: bool,
    pub first_minutes: bool,
    pub answered: bool,
    pub rings: HashMap<Uuid, Instant>,
    requests: Vec<oneshot::Receiver<bool>>,
}
#[path = "call_window.rs"]
pub(crate) mod call_window;
#[path = "hardware.rs"]
pub(crate) mod hardware;
#[path = "motion.rs"]
pub(crate) mod motion;
#[path = "preferences.rs"]
mod preferences;
#[path = "titlebar.rs"]
pub(crate) mod titlebar;
#[path = "window_input.rs"]
mod window_input;
type Completion = Box<dyn FnOnce(&mut SeikaApp) + Send>;

#[derive(Clone, Copy)]
pub(crate) struct SidebarDrag {
    grip: Pixels,
    pub top: Option<(usize, Pixels)>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum List {
    Chats,
    Users,
    Bots,
}

enum Snapshot {
    Chats(Vec<ChatSummary>),
    Users(Vec<UserInfo>),
    Bots(Vec<BotInfo>),
}

#[derive(Default)]
struct ListSync {
    pending: HashSet<List>,
    queued: HashSet<List>,
    failed: HashMap<List, Instant>,
    notice: Option<String>,
    changed: HashSet<Uuid>,
}

impl ListSync {
    fn begin(&mut self, list: List) -> bool {
        if self.pending.insert(list) {
            true
        } else {
            self.queued.insert(list);
            false
        }
    }

    fn touch(&mut self, id: Uuid) {
        if self.pending.contains(&List::Chats) {
            self.changed.insert(id);
            self.queued.insert(List::Chats);
        }
    }

    fn retry_due(&self, list: List, now: Instant) -> bool {
        !self.pending.contains(&list) && self.failed.get(&list).is_some_and(|at| now >= *at)
    }

    fn finish(&mut self, list: List, success: bool, now: Instant) -> bool {
        self.pending.remove(&list);
        let again = self.queued.remove(&list);
        if success {
            self.failed.remove(&list);
            again
        } else {
            self.failed.insert(list, now + Duration::from_secs(5));
            if list == List::Chats {
                self.changed.clear();
            }
            false
        }
    }

    fn reconcile(&mut self, current: &[ChatSummary], incoming: &mut Vec<ChatSummary>) {
        if self.changed.is_empty() {
            return;
        }
        // Keep only locally newer rows until the already queued request catches up.
        incoming.retain(|c| !self.changed.contains(&c.id));
        incoming.extend(
            current
                .iter()
                .filter(|c| self.changed.contains(&c.id))
                .cloned(),
        );
        self.changed.clear();
    }
}

pub struct SeikaApp {
    pub(crate) window_width: f32,
    pub(crate) window_height: f32,
    pub(crate) editing_profile: bool,
    pub(crate) frame: titlebar::WindowFrame,
    background_jobs: Vec<oneshot::Receiver<Completion>>,
    pending_actions: HashSet<(&'static str, Uuid)>,
    lists: ListSync,
    refreshing: Option<accounts::Pending>,
    config_retry: Option<Instant>,
    history_generation: u64,
    pub(crate) navigation: u64,
    pub(crate) modal_generation: u64,
    pub(crate) directory_generation: u64,
    history_cancel: Option<oneshot::Sender<()>>,
    votes_generation: u64,
    pub(crate) fold: motion::FoldUi,
    pub(crate) menus: motion::Menus,
    pub(crate) prefs: preferences::Preferences,
    pub(crate) modal_motion: preferences::PopupMotion,
    pub(crate) backdrop: gpui::Entity<crate::workspace::ChatBackdrop>,
    blink_start: Instant,
    blink_visible: bool,
    blink_field: ActiveField,
    pub(crate) hardware: hardware::Hardware,
    pub(crate) phone: CallUi,
    pub(crate) activity: activity::Activity,
    pub(crate) metrics: Metrics,
    pub(crate) numbers: HashMap<Metric, String>,
    pub(crate) mic_test: Option<seika_media::rtc::MicTest>,
    pub(crate) logo_clicks: u8,
    pub(crate) logo_last: Instant,
    pub(crate) dev_invalid: bool,

    pub(crate) rt: Handle,
    pub(crate) focus_handle: FocusHandle,
    pub(crate) config: AppConfig,
    pub(crate) i18n: Localizer,
    legacy_chats: HashMap<Uuid, String>,
    pub(crate) audio: AudioSettings,
    requested_volume: Arc<AtomicU16>,
    pub(crate) stream_volumes: seika_media::rtc::StreamVolumes,
    pub(crate) screen_preset: ScreenQualityPreset,
    pub(crate) screen_fps: u32,
    pub(crate) active_field: ActiveField,
    input_selections: HashMap<ActiveField, FieldSelection>,
    pub(crate) dragging_field: Option<ActiveField>,
    input_geometries: Rc<RefCell<HashMap<ActiveField, InputGeometry>>>,
    pub(crate) dragging_slider: Option<SliderKind>,
    pub(crate) slider_bounds: Rc<RefCell<HashMap<SliderKind, Bounds<Pixels>>>>,
    pub(crate) sidebar_width: f32,
    pub(crate) sidebar_drag: Option<SidebarDrag>,
    pub(crate) call_stage_height: f32,
    pub(crate) resizing_call_stage: bool,
    call_stage_resize_start_y: f32,
    call_stage_resize_start_h: f32,
    pub(crate) app_icon_image: Option<Arc<RenderImage>>,
    pub(crate) my_avatar_image: Option<AvatarImage>,
    pub(crate) bot_avatars: HashMap<Uuid, AvatarImage>,

    // Auth & connection state
    auth_step: AuthStep,
    server_url_input: String,
    username_input: String,
    password_input: String,
    password_visible: bool,
    auth_background: RefCell<Option<auth_ui::AuthBackground>>,
    invite_input: String,
    registration_gender: Option<&'static str>,
    totp_input: String,
    server_meta: Option<ServerMeta>,
    challenge: Option<AuthChallenge>,
    totp_qr_image: Option<Arc<RenderImage>>,
    pub(crate) session: Option<AuthSession>,
    pub(crate) client: Option<SeikaClient>,
    pub(crate) idle: HashMap<(String, Uuid), accounts::Idle>,
    ws_rx: Option<UnboundedReceiver<WsEvent>>,
    downloads: HashMap<Uuid, oneshot::Receiver<seika_core::errors::ClientResult<()>>>,
    pending_auth_rx: Option<oneshot::Receiver<AuthTaskResult>>,
    pending_call_rx: Option<oneshot::Receiver<CallConnectResult>>,
    renewal: accounts::Renewal,
    pending_sign_out: Vec<oneshot::Receiver<bool>>,
    pub(crate) status_banner: Option<String>,
    pub(crate) error_banner: Option<String>,

    // Main workspace state
    pub(crate) active_modal: Option<ActiveModal>,
    pub(crate) search_open: bool,
    pub(crate) settings_tab: SettingsTab,
    pub(crate) accent_hex_input: String,
    pub(crate) bubble_out_hex_input: String,
    pub(crate) bubble_in_hex_input: String,
    pub(crate) attachment_hex_input: String,
    pub(crate) material: crate::material::MaterialState,
    pub(crate) last_system_dark: bool,
    pub(crate) color_picker_target: Option<ColorTarget>,
    pub(crate) color_picker_h: f32,
    pub(crate) color_picker_s: f32,
    pub(crate) color_picker_v: f32,
    pub(crate) color_picker_hex_input: String,
    pub(crate) color_picker_sv_image: Option<Arc<RenderImage>>,
    pub(crate) color_picker_hue_image: Option<Arc<RenderImage>>,
    pub(crate) color_picker_sv_bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
    pub(crate) color_picker_hue_bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
    pub(crate) dragging_color: Option<ColorDragMode>,
    pub(crate) chat_search: String,
    pub(crate) main_window: gpui::AnyWindowHandle,
    pub(crate) main_window_active: bool,
    pub(crate) collapse_groups: bool,
    pub(crate) collapse_people: bool,
    pub(crate) collapse_bots: bool,
    pub(crate) call_fullscreen: bool,
    pub(crate) messages_scroll_handle: ScrollHandle,
    pub(crate) users: Vec<UserInfo>,
    pub(crate) chats: Vec<ChatSummary>,
    pub(crate) selected_chat_id: Option<Uuid>,
    pub(crate) messages: Vec<ChatMessage>,
    pub(crate) votes: Vec<GroupVote>,
    pub(crate) bots: Vec<BotInfo>,
    pub(crate) incoming_call: Option<IncomingCallAlert>,
    pub(crate) missed_calls: HashSet<Uuid>,
    ringtone: Option<RingtoneHandle>,
    solo_call_since: Option<Instant>,
    pub(crate) pip_open: Arc<AtomicBool>,
    pip_close_req: Arc<AtomicBool>,
    previous_screens: HashSet<String>,
    pip_was_open: bool,
    display_bounds: Option<gpui::Bounds<Pixels>>,
    pub(crate) stop_hold: Option<(String, Instant)>,
    stop_result: Option<oneshot::Receiver<bool>>,

    // Drafts & modals
    pub(crate) chat: chat::ChatUi,
    pub(crate) message_draft: String,
    pub(crate) new_group_name: String,
    pub(crate) new_group_mode: String,
    pub(crate) vote_name_draft: String,
    bot_pulse: Option<Instant>,
    pub(crate) new_bot_username: String,
    pub(crate) new_bot_name: String,
    pub(crate) new_bot_avatar_path: Option<PathBuf>,
    pub(crate) new_bot_avatar_preview: Option<AvatarImage>,
    pub(crate) last_created_bot_webhook: Option<String>,
    pub(crate) profile_bot: Option<BotInfo>,
    pub(crate) bot_edit_name: String,
    pub(crate) bot_edit_username: String,
    pub(crate) bot_profile_token_notice: Option<String>,
    pub(crate) profile_name_draft: String,
    pub(crate) profile_username_draft: String,
    pub(crate) editing_inline: Option<InlineEditField>,
    pub(crate) inline_info_open: bool,
    pub(crate) avatar_hovered: bool,
    pub(crate) pending_confirm: Option<ConfirmAction>,
    pub(crate) confirm_motion: preferences::PopupMotion,
    confirm_accepted: bool,
    pub(crate) photo_motion: preferences::PopupMotion,
    pub(crate) last_created_bot_token: Option<String>,
    pub(crate) show_owner_leave_prompt: bool,

    // Live WebRTC call & GPU video rendering state
    pub(crate) active_call: Option<CallJoinInfo>,
    pub(crate) live_session: Option<Arc<tokio::sync::Mutex<Option<LiveCallSession>>>>,
    mic_control: Option<Box<dyn Fn(bool) + Send + Sync>>,
    call_snapshot_shared: Option<Arc<std::sync::Mutex<CallSnapshot>>>,
    call_frames_shared: Option<SharedVideoFrames>,
    pub(crate) call_snapshot: CallSnapshot,
    rendered_tiles: HashSet<String>,
    pub(crate) video_tiles: HashMap<String, RenderedVideoTile>,
    pub(crate) rich: crate::rich::Rich,
    pub(crate) previews: crate::preview::Previews,
    hidden_cleanup: Option<gpui::Task<()>>,
    pub(crate) retired_images: Vec<Arc<RenderImage>>,

    // Screen share picker & async capture state
    pub(crate) screen_share_mode: ScreenShareMode,
    pub(crate) screen_share_audio: bool,
    pub(crate) screen_audio_target: ScreenAudioTarget,
    pub(crate) screen_sources: Vec<CaptureSourceInfo>,
    pub(crate) selected_screen_source_id: Option<u64>,
    pub(crate) audio_apps: Vec<AudioAppInfo>,
    pub(crate) pending_screen_rx: Option<oneshot::Receiver<Result<(), String>>>,
    pending_sources_rx: Option<oneshot::Receiver<(Vec<CaptureSourceInfo>, Vec<AudioAppInfo>)>>,
}

fn share_changes(old: &CallSnapshot, new: &CallSnapshot) -> (bool, bool) {
    if !new.connected {
        return (false, false);
    }
    let added = |a: &CallSnapshot, b: &CallSnapshot| {
        (a.screen_sharing && !b.screen_sharing)
            || a.participants.iter().any(|p| {
                p.has_screen
                    && !b
                        .participants
                        .iter()
                        .any(|q| q.identity == p.identity && q.has_screen)
            })
    };
    (added(new, old), added(old, new))
}

fn new_remote_share(
    previous: &mut HashSet<String>,
    tiles: &HashMap<String, RenderedVideoTile>,
) -> bool {
    previous.retain(|id| tiles.get(id).is_some_and(|tile| tile.is_screen));
    let mut started = false;
    for tile in tiles
        .values()
        .filter(|tile| tile.is_screen && !tile.id.starts_with("local:"))
    {
        if !previous.contains(&tile.id) {
            previous.insert(tile.id.clone());
            started = true;
        }
    }
    started
}

impl SeikaApp {
    pub fn new(
        rt: Handle,
        frame: titlebar::WindowFrame,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus_handle = cx.focus_handle();
        window.focus(&focus_handle, cx);
        cx.observe_window_activation(window, |app, window, cx| {
            app.main_window_active = window.is_window_active();
            app.schedule_hidden_cleanup(window, cx);
            if !app.main_window_active {
                app.finish_sidebar_drag();
            }
            cx.notify();
        })
        .detach();
        cx.observe_window_visibility(window, |app, _, window, cx| {
            app.schedule_hidden_cleanup(window, cx);
        })
        .detach();
        cx.observe_window_appearance(window, |app, window, cx| {
            if app.config.theme == ThemePref::System {
                app.refresh_theme_inputs(matches!(
                    window.appearance(),
                    gpui::WindowAppearance::Dark | gpui::WindowAppearance::VibrantDark
                ));
                cx.notify();
            }
        })
        .detach();
        let mut config = AppConfig::load();
        sound_cues::set_volume(config.cue_volume);
        seika_media::devices::select(true, &config.input_device);
        seika_media::devices::select(false, &config.output_device);
        let i18n = Localizer::load(config.language);
        let screen_preset = ScreenQualityPreset::from_id(&config.screen_preset);
        let screen_fps = match config.screen_fps {
            30 | 60 | 120 | 144 => config.screen_fps,
            _ => 120,
        };
        config.screen_fps = screen_fps;
        let (ns_level, click_percent) = config.suppression_percentages();
        config.test_delay = config.test_delay.min(3000);
        config.pip_corner = config.pip_corner.min(3);
        config.pip_width = config.pip_width.clamp(200, 7680);
        config.pip_height = config.pip_height.clamp(120, 4320);
        let metrics = Metrics::load(&Metrics::path());
        let dev_invalid = metrics.is_err();
        let metrics = metrics.unwrap_or_default();
        config.noise_suppression = ns_level > 0;
        config.audio_bitrate_kbps = 510;
        config.studio_audio = true;
        let mic_vol = config.mic_volume.min(200);
        config.mic_volume = mic_vol;
        let call_vol = config.call_volume.min(200);
        config.call_volume = call_vol;
        let sidebar_width = config.sidebar_width.clamp(220.0, 520.0);
        config.sidebar_width = sidebar_width;
        let call_stage_height = config.call_stage_height.clamp(180.0, 720.0);
        config.call_stage_height = call_stage_height;
        let audio = AudioSettings {
            bitrate_kbps: 510,
            noise_suppression: ns_level > 0,
            noise_suppression_level: ns_level,
            click_suppression: click_percent,
            mic_volume_percent: mic_vol,
            call_volume_percent: call_vol,
            ..AudioSettings::default()
        };
        let server_url_input = config.server_url.clone();
        let username_input = config.saved_username.clone();
        let app_icon_image = build_png_render_image(APP_ICON_PNG);

        // Periodic foreground tick for live WebSocket events and up to 120 FPS video tile updates
        cx.spawn(async move |this, cx| {
            loop {
                let (in_call, has_video) = this
                    .read_with(cx, |app, _| {
                        (
                            app.live_session.is_some()
                                || app.prefs.repeat.is_some()
                                || app.hardware.testing
                                || app.hardware.editing,
                            !app.video_tiles.is_empty()
                                || app.call_snapshot.screen_sharing
                                || app.call_snapshot.cam_enabled,
                        )
                    })
                    .unwrap_or((false, false));
                let delay = if has_video {
                    Duration::from_millis(8)
                } else if in_call {
                    Duration::from_millis(16)
                } else {
                    Duration::from_millis(100)
                };
                cx.background_executor().timer(delay).await;
                let ok = this.update(cx, |app, cx| {
                    if app.poll_live_state(cx)
                        | app.poll_screens(cx)
                        | app.tick_chat()
                        | app.tick_accounts()
                        | app.tick_voice()
                        | app.tick_activity()
                        | app.tick_caret()
                        | app.repeat_metric()
                        | app.tick_call_ui()
                        | app.tick_hardware()
                    {
                        cx.notify();
                    }
                });
                if ok.is_err() {
                    break;
                }
            }
        })
        .detach();

        // A system close and our title-bar button both remove the main window.
        let main_window = window.window_handle().window_id();
        let owner = cx.weak_entity();
        cx.on_window_closed(move |cx, closed| {
            if closed != main_window {
                return;
            }
            if let Ok(mut tasks) = owner.update(cx, |app, _| app.disconnect_call(false)) {
                cx.on_app_quit(move |_| {
                    let tasks = std::mem::take(&mut tasks);
                    async move {
                        for task in tasks {
                            let _ = task.await;
                        }
                    }
                })
                .detach();
            }
            cx.quit();
        })
        .detach();
        cx.on_release(|app, _| app.save_chat()).detach();
        let saved_material_seed = config.material_seed.as_deref().and_then(parse_hex_rgb);
        let legacy_chats =
            chat::legacy_owners(&AppConfig::config_path().with_file_name("chats"), &config);
        let app_init = Self {
            legacy_chats: legacy_chats.unwrap_or_else(|_| {
                tracing::warn!("[SEIKA-DESK-5017] Could not assign legacy drafts");
                HashMap::new()
            }),
            window_width: window.viewport_size().width.into(),
            window_height: window.viewport_size().height.into(),
            editing_profile: false,
            frame,
            fold: motion::FoldUi::default(),
            menus: Default::default(),
            phone: Default::default(),
            activity: Default::default(),
            hardware: Default::default(),
            prefs: Default::default(),
            modal_motion: Default::default(),
            backdrop: {
                let owner = cx.weak_entity();
                cx.new(|_| crate::workspace::ChatBackdrop(owner))
            },
            blink_start: Instant::now(),
            blink_visible: true,
            blink_field: ActiveField::None,
            metrics,
            dev_invalid,
            numbers: HashMap::new(),
            mic_test: None,
            logo_clicks: 0,
            logo_last: Instant::now(),
            rt,
            focus_handle,
            config,
            i18n,
            audio,
            screen_preset,
            screen_fps,
            active_field: ActiveField::None,
            input_selections: HashMap::new(),
            dragging_field: None,
            input_geometries: Rc::new(RefCell::new(HashMap::new())),
            dragging_slider: None,
            slider_bounds: Rc::new(RefCell::new(HashMap::new())),
            sidebar_width,
            sidebar_drag: None,
            call_stage_height,
            resizing_call_stage: false,
            call_stage_resize_start_y: 0.0,
            call_stage_resize_start_h: call_stage_height,
            app_icon_image,
            my_avatar_image: None,
            bot_avatars: HashMap::new(),
            auth_step: AuthStep::Choose,
            server_url_input,
            username_input,
            password_input: String::new(),
            password_visible: false,
            auth_background: RefCell::default(),
            invite_input: String::new(),
            registration_gender: None,
            totp_input: String::new(),
            server_meta: None,
            challenge: None,
            totp_qr_image: None,
            session: None,
            client: None,
            ws_rx: None,
            idle: HashMap::new(),
            downloads: HashMap::new(),
            pending_auth_rx: None,
            background_jobs: Vec::new(),
            pending_actions: HashSet::new(),
            lists: ListSync::default(),
            refreshing: None,
            config_retry: None,
            history_generation: 0,
            navigation: 0,
            modal_generation: 0,
            directory_generation: 0,
            history_cancel: None,
            votes_generation: 0,
            pending_call_rx: None,
            renewal: accounts::Renewal::default(),
            pending_sign_out: Vec::new(),
            status_banner: None,
            error_banner: None,
            active_modal: None,
            search_open: false,
            settings_tab: SettingsTab::General,
            accent_hex_input: String::new(),
            bubble_out_hex_input: String::new(),
            bubble_in_hex_input: String::new(),
            attachment_hex_input: String::new(),
            material: crate::material::MaterialState::with_saved_seed(saved_material_seed),
            last_system_dark: true,
            color_picker_target: None,
            color_picker_h: 210.0,
            color_picker_s: 0.6,
            color_picker_v: 0.75,
            color_picker_hex_input: String::new(),
            color_picker_sv_image: None,
            color_picker_hue_image: None,
            color_picker_sv_bounds: Rc::new(RefCell::new(None)),
            color_picker_hue_bounds: Rc::new(RefCell::new(None)),
            dragging_color: None,
            chat_search: String::new(),
            main_window: window.window_handle(),
            main_window_active: window.is_window_active(),
            collapse_groups: false,
            collapse_people: false,
            collapse_bots: false,
            call_fullscreen: false,
            messages_scroll_handle: ScrollHandle::new(),
            users: Vec::new(),
            chats: Vec::new(),
            selected_chat_id: None,
            messages: Vec::new(),
            votes: Vec::new(),
            bots: Vec::new(),
            incoming_call: None,
            missed_calls: HashSet::new(),
            ringtone: None,
            solo_call_since: None,
            pip_open: Arc::new(AtomicBool::new(false)),
            previous_screens: HashSet::new(),
            pip_was_open: false,
            display_bounds: None,
            stop_hold: None,
            stop_result: None,
            pip_close_req: Arc::new(AtomicBool::new(false)),
            chat: Default::default(),
            message_draft: String::new(),
            new_group_name: String::new(),
            new_group_mode: "owner".to_string(),
            vote_name_draft: String::new(),
            bot_pulse: None,
            new_bot_username: String::new(),
            new_bot_name: String::new(),
            new_bot_avatar_path: None,
            new_bot_avatar_preview: None,
            last_created_bot_webhook: None,
            profile_bot: None,
            bot_edit_name: String::new(),
            bot_edit_username: String::new(),
            bot_profile_token_notice: None,
            profile_name_draft: String::new(),
            profile_username_draft: String::new(),
            editing_inline: None,
            inline_info_open: false,
            avatar_hovered: false,
            pending_confirm: None,
            confirm_motion: Default::default(),
            photo_motion: Default::default(),
            confirm_accepted: false,
            last_created_bot_token: None,
            show_owner_leave_prompt: false,
            active_call: None,
            live_session: None,
            mic_control: None,
            stream_volumes: Default::default(),
            requested_volume: Arc::new(AtomicU16::new(call_vol)),
            call_snapshot_shared: None,
            call_frames_shared: None,
            call_snapshot: CallSnapshot::default(),
            rendered_tiles: HashSet::new(),
            video_tiles: HashMap::new(),
            rich: Default::default(),
            previews: Default::default(),
            hidden_cleanup: None,
            retired_images: Vec::new(),
            screen_share_mode: ScreenShareMode::Screen,
            screen_share_audio: true,
            screen_audio_target: ScreenAudioTarget::Auto,
            screen_sources: Vec::new(),
            selected_screen_source_id: None,
            audio_apps: Vec::new(),
            pending_screen_rx: None,
            pending_sources_rx: None,
        };
        let mut app = app_init;
        app.error_banner = app.config_warning();
        app.try_restore_session();
        app
    }

    fn config_warning(&self) -> Option<String> {
        match self.config.state {
            ConfigState::Normal => None,
            ConfigState::Recovered => Some(format!("[SEIKA-DESK-5016] {}", self.i18n.t(472))),
            ConfigState::Blocked => Some(format!("[SEIKA-DESK-5001] {}", self.i18n.t(474))),
        }
    }

    fn schedule_hidden_cleanup(&mut self, window: &Window, cx: &mut Context<Self>) {
        // Some Wayland compositors report focus loss without reporting suspension.
        if window.is_visible() && window.is_window_active() {
            self.hidden_cleanup = None;
        } else if self.hidden_cleanup.is_none() {
            self.hidden_cleanup = Some(cx.spawn_in(window, async move |owner, cx| {
                cx.background_executor()
                    .timer(Duration::from_secs(30))
                    .await;
                let Ok(images) = owner.read_with(cx, |app, _| app.previews.cold_textures()) else {
                    return;
                };
                // Yield between small batches so restoring the window can cancel the rest.
                for batch in images.chunks(4) {
                    let result = cx.update(|window, _| {
                        if window.is_visible() && window.is_window_active() {
                            return false;
                        }
                        for image in batch {
                            let _ = window.drop_image(image.clone());
                        }
                        true
                    });
                    if !matches!(result, Ok(true)) {
                        break;
                    }
                    cx.background_executor()
                        .timer(Duration::from_millis(8))
                        .await;
                }
            }));
        }
    }

    fn try_restore_session(&mut self) {
        if self.pending_auth_rx.is_some() || self.session.is_some() || self.challenge.is_some() {
            return;
        }
        let Some(rtok) = self
            .config
            .refresh_token
            .clone()
            .filter(|s| !s.trim().is_empty())
        else {
            return;
        };
        if self.config.server_url.trim().is_empty() {
            return;
        }
        if let Ok(client) = SeikaClient::new(&self.config.server_url) {
            self.restore_session(client, rtok, self.config.active_user, true);
        }
    }

    fn restore_session(
        &mut self,
        client: SeikaClient,
        token: String,
        expected: Option<Uuid>,
        automatic: bool,
    ) {
        let (tx, rx) = oneshot::channel();
        self.pending_auth_rx = Some(rx);
        let unexpected_account = self.i18n.t(467).to_owned();
        self.rt.spawn(async move {
            let result = client.refresh(&token).await.and_then(|session| {
                if expected.is_some_and(|id| id != session.user.id) {
                    return Err(seika_core::errors::ClientError::new(
                        "SEIKA-DESK-1002",
                        unexpected_account,
                    ));
                }
                Ok(session)
            });
            let result = if automatic {
                AuthTaskResult::Restored { client, result }
            } else {
                match result {
                    Ok(session) => AuthTaskResult::Session { client, session },
                    Err(e) => AuthTaskResult::Err {
                        code: e.code,
                        message: e.message,
                    },
                }
            };
            let _ = tx.send(result);
        });
    }

    fn persist_session(&mut self) {
        if self.config.state == ConfigState::Blocked {
            self.error_banner = self.config_warning();
            return;
        }
        if let Err(e) = self.config.save() {
            self.config_retry = Some(Instant::now() + Duration::from_secs(3));
            self.error_banner = Some(e.to_string());
        } else {
            self.config_retry = None
        }
    }

    pub(crate) fn background<F, G>(&mut self, work: F)
    where
        F: std::future::Future<Output = G> + Send + 'static,
        G: FnOnce(&mut Self) + Send + 'static,
    {
        let (mut tx, rx) = oneshot::channel::<Completion>();
        self.background_jobs.push(rx);
        self.rt.spawn(async move {
            tokio::select! {
                _=tx.closed()=>{},
                result=work=>{let _=tx.send(Box::new(result));}
            }
        });
    }

    pub(crate) fn request<T: Send + 'static>(
        &mut self,
        key: (&'static str, Uuid),
        work: impl std::future::Future<Output = seika_core::errors::ClientResult<T>> + Send + 'static,
        apply: impl FnOnce(&mut Self, T) + Send + 'static,
    ) {
        self.request_with_keys(vec![key], work, apply);
    }

    pub(crate) fn request_with_keys<T: Send + 'static>(
        &mut self,
        keys: Vec<(&'static str, Uuid)>,
        work: impl std::future::Future<Output = seika_core::errors::ClientResult<T>> + Send + 'static,
        apply: impl FnOnce(&mut Self, T) + Send + 'static,
    ) {
        if keys.iter().any(|key| self.pending_actions.contains(key)) {
            return;
        }
        for &key in &keys {
            if key.0 == "remove-chat" {
                self.chat.pending.remove(&key.1);
            }
            self.pending_actions.insert(key);
        }
        self.background(async move {
            let result = work.await;
            move |app: &mut Self| {
                for key in keys {
                    app.pending_actions.remove(&key);
                }
                match result {
                    Ok(value) => apply(app, value),
                    Err(e) => {
                        app.error_banner = Some(
                            app.i18n
                                .t_fmt(58, &[("code", e.code), ("message", &e.message)]),
                        )
                    }
                }
            }
        });
    }

    fn poll_background(&mut self) -> bool {
        for list in [List::Users, List::Chats, List::Bots] {
            if self.lists.retry_due(list, Instant::now()) {
                self.refresh_list(list);
            }
        }
        if self.config_retry.is_some_and(|at| Instant::now() >= at) {
            self.persist_session()
        }
        let mut changed = false;
        for mut job in std::mem::take(&mut self.background_jobs) {
            match job.try_recv() {
                Ok(apply) => {
                    apply(self);
                    changed = true;
                }
                Err(TryRecvError::Empty) => self.background_jobs.push(job),
                Err(TryRecvError::Closed) => {}
            }
        }
        changed
    }

    fn poll_renewal(&mut self) -> bool {
        let now = SystemTime::now();
        if self.renewal.expired(now) {
            self.ws_rx = None;
        }
        if let Some(rx) = &mut self.refreshing {
            let result = match rx.try_recv() {
                Err(TryRecvError::Empty) => return false,
                Err(TryRecvError::Closed) => Err(seika_core::errors::ClientError::new(
                    "SEIKA-DESK-1007",
                    "Session refresh interrupted",
                )),
                Ok(result) => result,
            };
            self.refreshing = None;
            match result {
                Ok(session)
                    if self
                        .session
                        .as_ref()
                        .is_some_and(|s| s.user.id == session.user.id) =>
                {
                    let Some(client) = self.client.as_mut() else {
                        return false;
                    };
                    client.set_access_token(Some(session.access_token.clone()));
                    self.ws_rx = client.spawn_websocket(&self.rt).ok();
                    self.config.refresh_token = Some(session.refresh_token.clone());
                    self.persist_session();
                    self.renewal = accounts::Renewal::granted(session.expires_in, now);
                    self.session = Some(session);
                    if self
                        .error_banner
                        .as_deref()
                        .is_some_and(|e| e.starts_with("[SEIKA-DESK-1007]"))
                    {
                        self.error_banner = None;
                    }
                }
                Ok(_) => {
                    self.renewal.failed(false, now);
                    self.error_banner = Some(format!("[SEIKA-DESK-1002] {}", self.i18n.t(467)));
                }
                Err(e) => self.renewal_failed(e),
            }
            return true;
        }
        if self.renewal.due(now)
            && let (Some(client), Some(token)) =
                (self.client.clone(), self.config.refresh_token.clone())
        {
            let (tx, rx) = oneshot::channel();
            self.refreshing = Some(rx);
            self.rt.spawn(async move {
                let _ = tx.send(client.refresh(&token).await);
            });
        }
        false
    }

    fn renewal_failed(&mut self, e: seika_core::errors::ClientError) {
        let transient = e.code == "SEIKA-DESK-1007";
        self.renewal.failed(transient, SystemTime::now());
        self.error_banner = Some(if transient {
            format!("[{}] {}", e.code, self.i18n.t(473))
        } else {
            e.to_string()
        });
    }

    fn poll_live_state(&mut self, cx: &mut Context<Self>) -> bool {
        let mut changed = self.previews.poll(&mut self.retired_images)
            | self.rich.poll()
            | self.poll_background();
        let dark = self.effective_dark(self.last_system_dark);
        let (mat_changed, uploaded_seed) =
            self.material
                .poll(self.config.uses_material_you(), dark, &self.rt);
        if let Some(seed) = uploaded_seed {
            self.config.material_seed = Some(format_hex_rgb(seed));
            let _ = self.config.save();
        }
        changed |= mat_changed;
        if let Some(start) = self.bot_pulse {
            changed = true;
            if start.elapsed().as_millis() >= 750 {
                self.bot_pulse = None;
            }
        }
        let now = chrono::Utc::now().timestamp();
        let mut mute_expired = false;
        for chat in &mut self.chats {
            if chat.muted_until > 0 && chat.muted_until <= now {
                chat.muted_until = 0;
                mute_expired = true;
                changed = true;
            }
        }
        if mute_expired {
            self.sync_taskbar_badge();
        }

        if self.mic_test.is_some() && (self.settings_tab != SettingsTab::Sound || !self.prefs.open)
        {
            self.mic_test = None;
        }
        if self.mic_test.as_ref().is_some_and(|t| t.failed()) {
            self.mic_test = None;
            self.error_banner = Some(format!("[SEIKA-DESK-4005] {}", self.i18n.t(144)));
            changed = true;
        }
        self.downloads.retain(|_, rx| {
            let code = match rx.try_recv() {
                Err(TryRecvError::Empty) => return true,
                Ok(Ok(())) => None,
                Ok(Err(e)) => Some(e.code),
                Err(TryRecvError::Closed) => Some("SEIKA-DESK-2004"),
            };
            if let Some(code) = code {
                let key = match code {
                    "SEIKA-DESK-2005" => 127,
                    "SEIKA-DESK-2006" => 128,
                    _ => 126,
                };
                self.error_banner = Some(
                    self.i18n
                        .t_fmt(58, &[("code", code), ("message", self.i18n.t(key))]),
                );
            }
            changed = true;
            false
        });

        let mut sign_out_failed = false;
        self.pending_sign_out.retain_mut(|rx| match rx.try_recv() {
            Err(TryRecvError::Empty) => true,
            Ok(true) => false,
            _ => {
                sign_out_failed = true;
                false
            }
        });
        if sign_out_failed {
            self.error_banner = Some(format!("[SEIKA-DESK-1006] {}", self.i18n.t(471)));
            changed = true;
        }
        if self.session.is_none()
            && self.auth_step == AuthStep::Choose
            && self.pending_auth_rx.is_none()
            && self.renewal.due(SystemTime::now())
        {
            self.try_restore_session();
            changed = true;
        }

        // -2. Poll non-blocking auth / TOTP task
        if let Some(rx) = self.pending_auth_rx.as_mut() {
            match rx.try_recv() {
                Ok(res) => {
                    self.pending_auth_rx = None;
                    changed = true;
                    match res {
                        AuthTaskResult::Challenge {
                            client,
                            meta,
                            challenge,
                        } => {
                            if let Some(form) = &mut self.prefs.adding {
                                form.client = Some(client);
                                form.meta = meta;
                            } else {
                                self.client = Some(client);
                                if meta.is_some() {
                                    self.server_meta = meta;
                                }
                            }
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
                            self.set_auth_error(None);
                        }
                        AuthTaskResult::Session { client, session } => {
                            self.authenticated(client, session);
                        }
                        AuthTaskResult::Restored { client, result } => match result {
                            Ok(session) => {
                                self.config.refresh_token = None;
                                self.authenticated(client, session);
                            }
                            Err(e) => {
                                if e.code != "SEIKA-DESK-1007" {
                                    self.auth_step = AuthStep::Login;
                                }
                                self.renewal_failed(e);
                            }
                        },
                        AuthTaskResult::Err { code, message } => {
                            if self.challenge.is_none() && self.session.is_none() {
                                self.auth_step = AuthStep::Login;
                            }
                            self.set_auth_error(Some(
                                self.i18n
                                    .t_fmt(58, &[("code", code), ("message", &message)]),
                            ));
                        }
                    }
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Closed) => {
                    self.pending_auth_rx = None;
                    changed = true;
                }
            }
        }

        // -1. Poll non-blocking LiveKit call connection
        if let Some(rx) = self.pending_call_rx.as_mut() {
            match rx.try_recv() {
                Ok(res) => {
                    self.pending_call_rx = None;
                    changed = true;
                    match res {
                        CallConnectResult::Connected {
                            call,
                            session,
                            mic_failed,
                        } => {
                            let session = *session;
                            self.call_snapshot = session.snapshot();
                            self.stream_volumes = session.stream_volumes.clone();
                            self.call_snapshot_shared = Some(session.shared_snapshot());
                            self.mic_control = Some(Box::new(session.mic_control()));
                            self.call_frames_shared = Some(session.shared_frames());
                            let session_arc = Arc::new(tokio::sync::Mutex::new(Some(session)));
                            let fps = self.screen_fps;
                            let init_arc = session_arc.clone();
                            self.rt.spawn(async move {
                                let mut guard = init_arc.lock().await;
                                if let Some(s) = guard.as_mut() {
                                    s.set_screen_fps_live(fps);
                                }
                            });
                            self.live_session = Some(session_arc);
                            self.missed_calls.remove(&call.chat_id);
                            if let Some(chat) = self.chats.iter_mut().find(|c| c.id == call.chat_id)
                            {
                                chat.active_call_id = Some(call.call_id);
                            }
                            self.phone.pending = None;
                            self.phone.ping = Some(Instant::now());
                            self.active_call = Some(*call);
                            self.phone.joined = Some(Instant::now());
                            self.open_call_window(cx);
                            self.load_group_faces();
                            self.incoming_call = None;
                            self.ringtone = None;
                            self.solo_call_since = None;
                            self.error_banner = mic_failed
                                .then(|| format!("[SEIKA-DESK-4004] {}", self.i18n.t(277)));
                            self.status_banner = Some(self.i18n.t(124).to_string());
                            self.sync_taskbar_badge();
                        }
                        CallConnectResult::Err {
                            code,
                            message,
                            expected,
                        } => {
                            self.phone.failed = self.phone.pending.take().zip(expected);
                            if code == "SEIKA-SRV-5004" {
                                self.phone.failed = None;
                                self.refresh_workspace();
                            }
                            self.error_banner =
                                Some(self.i18n.t_fmt(
                                    58,
                                    &[("code", code), ("message", self.i18n.t(message))],
                                ));
                        }
                    }
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Closed) => {
                    self.pending_call_rx = None;
                    self.phone.failed = self.phone.pending.take().zip(self.phone.expected);
                    self.error_banner = Some(format!("[SEIKA-DESK-4001] {}", self.i18n.t(280)));
                    changed = true;
                }
            }
        }

        // -0.5. Poll async screen/audio source discovery & screen-share start result
        if let Some(rx) = self.pending_sources_rx.as_mut() {
            match rx.try_recv() {
                Ok((sources, apps)) => {
                    self.pending_sources_rx = None;
                    self.screen_sources = sources;
                    self.selected_screen_source_id = match self.screen_sources.as_slice() {
                        [s] if s.mode == ScreenShareMode::Screen => Some(s.id),
                        _ => None,
                    };
                    self.audio_apps = apps;
                    changed = true;
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Closed) => {
                    self.pending_sources_rx = None;
                    changed = true;
                }
            }
        }
        if let Some(rx) = self.pending_screen_rx.as_mut() {
            match rx.try_recv() {
                Ok(res) => {
                    self.pending_screen_rx = None;
                    if let Err(e) = res
                        && !e.to_ascii_lowercase().contains("cancel")
                    {
                        self.error_banner = Some(format!("[SEIKA-DESK-4002] {}", self.i18n.t(476)));
                    } else if self.call_snapshot_shared.as_ref().is_some_and(|shared| {
                        shared
                            .lock()
                            .is_ok_and(|s| s.screen_sharing && s.error_text.is_some())
                    }) {
                        self.error_banner = Some(format!("[SEIKA-DESK-4014] {}", self.i18n.t(475)));
                    }
                    changed = true;
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Closed) => {
                    self.pending_screen_rx = None;
                    changed = true;
                }
            }
        }

        // 0. Keep access token fresh during long sessions
        if self.session.is_some() {
            changed |= self.poll_renewal();
        }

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

        // 2. Refresh live LiveKit snapshot and video/screen frames (lock-free from async tasks)
        let mut remote_stop_requested = false;
        if let Some(snap_arc) = &self.call_snapshot_shared {
            let snap = snap_arc.lock().map(|s| s.clone()).unwrap_or_default();
            if snap.cam_enabled != self.call_snapshot.cam_enabled {
                sound_cues::play(if snap.cam_enabled {
                    Cue::Camera
                } else {
                    Cue::StopCamera
                });
            }
            let (started, stopped) = share_changes(&self.call_snapshot, &snap);
            if stopped {
                sound_cues::play(Cue::StopShare);
            }
            if started {
                sound_cues::play(Cue::Share);
            }
            self.phone.update_speaker(&snap);
            if snap.participants.len() > self.call_snapshot.participants.len() {
                sound_cues::play(Cue::Joined);
            }
            let speaking_changed = snap.local_speaking != self.call_snapshot.local_speaking
                || snap.participants.len() != self.call_snapshot.participants.len()
                || snap
                    .participants
                    .iter()
                    .zip(self.call_snapshot.participants.iter())
                    .any(|(a, b)| {
                        a.identity != b.identity
                            || a.is_speaking != b.is_speaking
                            || a.mic_muted != b.mic_muted
                            || a.output_muted != b.output_muted
                            || a.has_screen != b.has_screen
                            || a.has_video != b.has_video
                    });
            if snap.connected != self.call_snapshot.connected
                || speaking_changed
                || snap.status_text != self.call_snapshot.status_text
                || snap.error_text != self.call_snapshot.error_text
                || snap.screen_sharing != self.call_snapshot.screen_sharing
                || snap.screen_audio_enabled != self.call_snapshot.screen_audio_enabled
                || snap.cam_enabled != self.call_snapshot.cam_enabled
                || snap.mic_enabled != self.call_snapshot.mic_enabled
                || snap.active_preset != self.call_snapshot.active_preset
                || snap.active_fps != self.call_snapshot.active_fps
                || snap.hidden_screen_senders != self.call_snapshot.hidden_screen_senders
            {
                changed = true;
            }
            if snap.remote_stop_screen_requested {
                remote_stop_requested = true;
            }
            self.call_snapshot = snap;
        }
        if self.live_session.is_some() && !self.call_snapshot.connected {
            let failed = self.active_call.as_ref().map(|c| (c.chat_id, c.call_id));
            self.leave_active_call();
            self.phone.failed = failed;
            self.error_banner = Some(format!("[SEIKA-DESK-4010] {}", self.i18n.t(282)));
            return true;
        }
        if remote_stop_requested {
            if let Some(snap_arc) = &self.call_snapshot_shared
                && let Ok(mut s) = snap_arc.lock()
            {
                s.remote_stop_screen_requested = false;
            }
            self.call_snapshot.remote_stop_screen_requested = false;
            if self.in_direct_call() {
                self.stop_screen_sharing_now();
            }
            changed = true;
        }

        // 2.5. Auto-end call if left alone for 30 minutes (mirrors server 30-min rejoin window)
        if self.active_call.is_some() && self.call_snapshot.connected {
            if self.call_snapshot.participants.is_empty() {
                let since = *self.solo_call_since.get_or_insert_with(Instant::now);
                if since.elapsed() >= Duration::from_secs(30 * 60) {
                    self.leave_active_call();
                    changed = true;
                }
            } else {
                self.solo_call_since = None;
            }
        } else {
            self.solo_call_since = None;
        }
        if let Some(frames_arc) = &self.call_frames_shared {
            let (active_ids, latest) = {
                let Ok(mut frames) = frames_arc.try_lock() else {
                    return changed;
                };
                let ids: HashSet<_> = frames.keys().cloned().collect();
                let latest: Vec<_> = frames
                    .values_mut()
                    .filter_map(|f| f.take_pending())
                    .collect();
                (ids, latest)
            };
            let stale_keys: Vec<String> = self
                .video_tiles
                .keys()
                .filter(|k| !active_ids.contains(*k))
                .cloned()
                .collect();
            for key in stale_keys {
                if let Some(old) = self.video_tiles.remove(&key) {
                    if self.rendered_tiles.remove(&old.id) {
                        self.retired_images.push(old.image);
                    }
                    changed = true;
                }
            }

            for frame in latest {
                if let Some(rgba) = RgbaImage::from_raw(frame.width, frame.height, frame.bgra) {
                    let render_img = Arc::new(RenderImage::new(smallvec![Frame::new(rgba)]));
                    let show = !frame.is_screen
                        || !self.pip_open.load(Ordering::Relaxed)
                        || !self.video_tiles.contains_key(&frame.id);
                    if let Some(old) = self.video_tiles.insert(
                        frame.id.clone(),
                        RenderedVideoTile {
                            id: frame.id,
                            label: frame.label,
                            is_screen: frame.is_screen,
                            seq: frame.seq,
                            image: render_img,
                        },
                    ) && self.rendered_tiles.remove(&old.id)
                    {
                        self.retired_images.push(old.image);
                    }
                    changed |= show;
                }
            }
        }

        changed
    }

    fn apply_ws_event(&mut self, ev: WsEvent) {
        if (ev.event_type.starts_with("message.")
            || ev.event_type.starts_with("call.")
            || ev.event_type == "chat.read")
            && let Some(chat) = ev.payload["chat_id"]
                .as_str()
                .and_then(|s| Uuid::parse_str(s).ok())
            && self.chats.iter().any(|c| c.id == chat)
        {
            self.lists.touch(chat);
        }
        match ev.event_type.as_str() {
            "sync.required" => self.refresh_workspace(),
            "chat.preferences" => {
                let ids: Vec<Uuid> =
                    serde_json::from_value(ev.payload["chat_ids"].clone()).unwrap_or_default();
                if ev.payload["action"] == "delete" {
                    for id in &ids {
                        self.forget_chat(*id);
                    }
                    self.chats.retain(|c| !ids.contains(&c.id));
                }
                if ev.payload["action"] == "mute"
                    && let Some(seconds) = ev.payload["seconds"].as_i64()
                {
                    self.apply_mute(&ids, seconds);
                } else {
                    self.sync_taskbar_badge();
                }
                self.refresh_chat_list();
            }
            "profile.updated" => {
                if let (Some(session), Some(value)) =
                    (self.session.as_mut(), ev.payload["gender"].as_str())
                {
                    session.user.gender = Some(value.to_owned());
                }
            }
            "presence.changed" => {
                let Some(id) = ev.payload["user_id"]
                    .as_str()
                    .and_then(|v| Uuid::parse_str(v).ok())
                else {
                    return;
                };
                let seen = ev.payload["last_seen_at"]
                    .as_str()
                    .and_then(|t| t.parse().ok());
                let Some(online) = ev.payload["online"].as_bool() else {
                    return;
                };
                for chat in self
                    .chats
                    .iter_mut()
                    .filter(|chat| chat.kind == "direct" && !chat.is_bot_dm)
                {
                    if let Some(peer) = chat.members.iter_mut().find(|peer| peer.user_id == id) {
                        peer.online = online;
                        peer.last_seen_at = seen;
                        peer.last_seen_form =
                            ev.payload["last_seen_form"].as_str().map(str::to_owned);
                    }
                }
            }
            "chat.read" | "chat.typing" => self.activity_event(ev),
            "message.created" | "message.updated" if ev.payload["call_history"].is_object() => {
                if let Ok(msg) = serde_json::from_value::<ChatMessage>(ev.payload) {
                    self.apply_call_message(msg);
                }
            }
            "message.created" => {
                let priority = ev.payload["priority"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned();
                let collapse = ev.payload["collapse"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned();
                let bypass = priority == "critical" && ev.payload["bypass_mute"] == true;
                if let Ok(msg) = serde_json::from_value::<ChatMessage>(ev.payload) {
                    let my_id = self.session.as_ref().map(|s| s.user.id);
                    let preview = chat::summary(&msg, &self.i18n)
                        .chars()
                        .take(80)
                        .collect::<String>();
                    let is_mine = msg.sender_user_id.is_some() && msg.sender_user_id == my_id;
                    let is_open = self.selected_chat_id == Some(msg.chat_id);
                    let is_muted = priority == "silent"
                        || !bypass
                            && self
                                .chats
                                .iter()
                                .find(|c| c.id == msg.chat_id)
                                .is_some_and(ChatSummary::muted);

                    if let Some(chat) = self.chats.iter_mut().find(|c| c.id == msg.chat_id) {
                        chat.last_call_history = None;
                        chat.last_message_preview = Some(preview);
                        chat.last_message_at = Some(msg.created_at);
                        chat.last_message_from_bot = msg.sender_bot_id.is_some();
                        chat.last_message_is_mine = is_mine;
                        if !is_mine {
                            chat.unread_count += 1;
                        }
                    } else {
                        self.refresh_workspace();
                    }

                    if is_open {
                        self.chat.record_change(&msg, true);
                        if !self.messages.iter().any(|m| m.id == msg.id) {
                            self.messages.push(msg.clone());
                            if !self.chat.away {
                                self.follow_bottom();
                            }
                        }
                        if let Some(user) = msg.sender_user_id {
                            self.activity.typing.remove(&(msg.chat_id, user));
                        }
                    }
                    if self.config.message_sound_enabled && !is_mine && !is_muted {
                        sound_cues::play_message_sound(
                            self.config.message_sound,
                            self.config.message_sound_volume,
                        );
                    }
                    if self.config.notifications_enabled
                        && !is_mine
                        && !is_muted
                        && !(self.main_window_active && is_open)
                    {
                        self.notify_incoming_message(&msg, &priority, &collapse);
                    }
                    self.sync_taskbar_badge();
                }
            }
            "message.updated" => {
                if let Ok(msg) = serde_json::from_value::<ChatMessage>(ev.payload) {
                    self.update_message(msg);
                }
            }
            "message.deleted" => {
                if let (Ok(chat), Ok(id)) = (
                    serde_json::from_value(ev.payload["chat_id"].clone()),
                    serde_json::from_value(ev.payload["id"].clone()),
                ) {
                    self.remove_message(chat, id);
                }
            }
            "call.stop_screen" => {
                if let Some(call) = &self.active_call
                    && ev.payload["call_id"] == call.call_id.to_string()
                    && ev.payload["chat_id"] == call.chat_id.to_string()
                    && self
                        .chats
                        .iter()
                        .any(|c| c.id == call.chat_id && c.kind == "direct")
                    && self.call_snapshot.screen_sharing
                {
                    self.stop_screen_sharing_now();
                }
            }
            "chat.created" | "chat.updated" | "chat.member_joined" | "chat.member_left" => {
                if ev.payload.get("avatar_url").is_some()
                    && let Some(chat) = ev.payload["chat_id"]
                        .as_str()
                        .and_then(|id| Uuid::parse_str(id).ok())
                {
                    self.invalidate_group_avatar(chat);
                }
                self.refresh_workspace();
            }
            "vote.created" | "vote.updated" | "vote.resolved" => {
                self.refresh_selected_chat();
            }
            "call.ringing" | "call.participant_joined" => {
                if let Some(cid_str) = ev.payload.get("chat_id").and_then(|v| v.as_str())
                    && let Ok(chat_id) = Uuid::parse_str(cid_str)
                {
                    if let Some(chat) = self.chats.iter_mut().find(|c| c.id == chat_id)
                        && let Some(id) = ev.payload["call_id"]
                            .as_str()
                            .and_then(|v| Uuid::parse_str(v).ok())
                    {
                        chat.active_call_id = Some(id);
                    }
                    if ev.event_type == "call.participant_joined" {
                        return;
                    }
                    let already_in_chat_call = self
                        .active_call
                        .as_ref()
                        .map(|c| c.chat_id == chat_id)
                        .unwrap_or(false);
                    if !already_in_chat_call && self.phone.pending != Some(chat_id) {
                        let caller_name = ev
                            .payload
                            .get("caller_name")
                            .and_then(|v| v.as_str())
                            .unwrap_or("Someone")
                            .to_string();
                        let Ok(call_id) = serde_json::from_value(ev.payload["call_id"].clone())
                        else {
                            return;
                        };
                        self.incoming_call = Some(IncomingCallAlert {
                            call_id,
                            chat_id,
                            caller_name,
                        });
                        if self.ringtone.is_none() || ev.payload["repeat"] == true {
                            self.ringtone = Some(RingtoneHandle::start());
                        }
                        self.sync_taskbar_badge();
                    }
                }
            }
            "call.answered" => {
                if self
                    .incoming_call
                    .as_ref()
                    .is_some_and(|inc| ev.payload["call_id"] == inc.call_id.to_string())
                {
                    self.dismiss_incoming_call();
                }
            }
            "call.ended" => {
                if let Some(cid_str) = ev.payload.get("chat_id").and_then(|v| v.as_str())
                    && let Ok(cid) = Uuid::parse_str(cid_str)
                {
                    let ended = ev.payload["call_id"]
                        .as_str()
                        .and_then(|v| Uuid::parse_str(v).ok());
                    if let Some(chat) = self.chats.iter_mut().find(|c| c.id == cid)
                        && (ended.is_none() || chat.active_call_id == ended)
                    {
                        chat.active_call_id = None;
                    }
                    if self
                        .incoming_call
                        .as_ref()
                        .is_some_and(|a| a.chat_id == cid && ended.is_none_or(|id| id == a.call_id))
                    {
                        self.incoming_call = None;
                        self.ringtone = None;
                        self.missed_calls.insert(cid);
                        self.sync_taskbar_badge();
                    }
                    if self.phone.failed.is_some_and(|(chat, call)| {
                        chat == cid && ended.is_none_or(|id| id == call)
                    }) {
                        self.phone.failed = None;
                    }
                    if self
                        .active_call
                        .as_ref()
                        .is_some_and(|c| c.chat_id == cid && ended.is_none_or(|id| id == c.call_id))
                        || (self.phone.pending == Some(cid)
                            && self.phone.expected.is_some()
                            && self.phone.expected == ended)
                    {
                        self.leave_active_call();
                    }
                }
            }
            _ => {}
        }
    }

    pub(crate) fn apply_mute(&mut self, ids: &[Uuid], seconds: i64) {
        let until = if seconds > 0 {
            chrono::Utc::now().timestamp().saturating_add(seconds)
        } else {
            seconds
        };
        for chat in &mut self.chats {
            if ids.contains(&chat.id) {
                chat.muted_until = until;
                self.lists.touch(chat.id);
            }
        }
        if seconds != 0
            && self
                .incoming_call
                .as_ref()
                .is_some_and(|c| ids.contains(&c.chat_id))
        {
            self.dismiss_incoming_call();
        } else {
            self.sync_taskbar_badge();
        }
    }

    pub(crate) fn sync_taskbar_badge(&self) {
        let unread_msgs = crate::kde_badge::unread(&self.chats, chrono::Utc::now().timestamp());
        let total = unread_msgs + (self.missed_calls.len() as i64);
        let urgent = self.incoming_call.is_some();
        crate::kde_badge::update_taskbar_badge(total, urgent);
    }

    pub(crate) fn dismiss_incoming_call(&mut self) {
        self.incoming_call = None;
        self.ringtone = None;
        self.sync_taskbar_badge();
    }

    pub(crate) fn set_language(&mut self, pref: LanguagePref) {
        self.config.language = pref;
        self.i18n = Localizer::load(pref);
        let _ = self.config.save();
    }

    pub(crate) fn effective_dark(&self, system_dark: bool) -> bool {
        self.config.theme.is_dark(system_dark)
    }

    pub(crate) fn resolve_palette(&self, system_dark: bool) -> Palette {
        let material_seed = if self.config.uses_material_you() {
            Some(
                self.material
                    .active_seed
                    .or_else(|| self.config.material_seed.as_deref().and_then(parse_hex_rgb))
                    .unwrap_or(crate::material::DEFAULT_SEED),
            )
        } else {
            None
        };
        Palette::resolve(
            self.config.theme,
            system_dark,
            CustomColors {
                accent: self.config.accent_color.as_deref(),
                bubble_out: self.config.bubble_out_color.as_deref(),
                bubble_in: self.config.bubble_in_color.as_deref(),
                attachment: self.config.attachment_color.as_deref(),
                material_seed,
            },
        )
    }

    pub(crate) fn reset_colors(&mut self) {
        self.config.accent_color = None;
        self.config.bubble_out_color = None;
        self.config.bubble_in_color = None;
        self.config.attachment_color = None;
        self.active_field = ActiveField::None;
        self.color_picker_target = None;
        self.dragging_color = None;
        self.refresh_theme_inputs(self.last_system_dark);
        if self.config.save().is_err() {
            self.error_banner = Some(format!("[SEIKA-DESK-5003] {}", self.i18n.t(149)));
        }
    }

    pub(crate) fn set_theme(&mut self, pref: ThemePref, system_dark: bool) {
        self.config.theme = pref;
        let _ = self.config.save();
        if self.config.uses_material_you() {
            self.material.invalidate_probe();
        }
        self.active_field = ActiveField::None;
        self.color_picker_target = None;
        self.refresh_theme_inputs(system_dark);
    }

    pub(crate) fn set_preview_lines(&mut self, lines: u8) {
        self.config.preview_lines = lines.clamp(1, 4);
        let _ = self.config.save();
    }

    pub(crate) fn set_notification_preview(&mut self, mode: u8) {
        self.config.notification_preview = mode.min(2);
        let _ = self.config.save();
    }

    pub(crate) fn set_message_sound(&mut self, id: u8) {
        let max_idx = (sound_cues::MESSAGE_SOUND_COUNT - 1) as u8;
        self.config.message_sound = id.min(max_idx);
        let _ = self.config.save();
    }

    fn notify_incoming_message(&self, msg: &ChatMessage, priority: &str, collapse: &str) {
        let sender = msg
            .sender_name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(seika_core::APP_NAME);
        let msg_title = msg
            .title
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let (summary, body) = match self.config.notification_preview {
            0 => {
                let summary = match msg_title {
                    Some(t) => format!("{sender}: {t}"),
                    None => sender.to_string(),
                };
                let plain =
                    crate::rich::plain_preview(&msg.body, self.i18n.t(151), self.i18n.t(375));
                let body = if !plain.trim().is_empty() {
                    plain
                } else if let Some(t) = msg_title {
                    t.to_string()
                } else if !msg.attachments.is_empty() {
                    self.i18n.t(366).to_string()
                } else {
                    self.i18n.t(376).to_string()
                };
                (summary, body)
            }
            1 => (sender.to_string(), self.i18n.t(376).to_string()),
            _ => (
                seika_core::APP_NAME.to_string(),
                self.i18n.t(376).to_string(),
            ),
        };
        let key = (!collapse.is_empty()).then(|| {
            format!(
                "{}:{}:{}:{collapse}",
                self.config.server_url,
                msg.chat_id,
                msg.sender_bot_id.unwrap_or_default()
            )
        });
        crate::notifications::send(&summary, &body, priority, key);
    }

    pub(crate) fn toggle_material_you(&mut self, on: bool) {
        self.config.material_you = on;
        if on {
            self.color_picker_target = None;
            self.material.invalidate_probe();
            let dark = self.effective_dark(self.last_system_dark);
            let _ = self.material.poll(true, dark, &self.rt);
        } else {
            self.refresh_theme_inputs(self.last_system_dark);
        }
        let _ = self.config.save();
    }

    pub(crate) fn pick_material_wallpaper(&mut self) {
        self.material.start_upload(&self.rt);
    }

    fn refresh_theme_inputs(&mut self, system_dark: bool) {
        let pal = self.resolve_palette(system_dark);
        if self.active_field != ActiveField::ColorAccentHex {
            self.accent_hex_input = format_hex_rgb(pal.accent_hex);
        }
        if self.active_field != ActiveField::ColorBubbleOutHex {
            self.bubble_out_hex_input = format_hex_rgb(pal.bubble_out_hex);
        }
        if self.active_field != ActiveField::ColorBubbleInHex {
            self.bubble_in_hex_input = format_hex_rgb(pal.bubble_in_hex);
        }
        if self.active_field != ActiveField::ColorAttachmentHex {
            self.attachment_hex_input = format_hex_rgb(pal.attachment_hex);
        }
    }

    pub(crate) fn set_screen_preset(&mut self, preset: ScreenQualityPreset) {
        self.screen_preset = preset;
        self.config.screen_preset = preset.id().to_string();
        let _ = self.config.save();
        if let Some(session_arc) = self.live_session.clone() {
            self.rt.spawn(async move {
                let mut guard = session_arc.lock().await;
                if let Some(session) = guard.as_mut() {
                    session.set_screen_preset_live(preset);
                }
            });
        }
    }

    pub(crate) fn set_screen_fps(&mut self, fps: u32) {
        let valid = match fps {
            30 | 60 | 120 | 144 => fps,
            _ => 120,
        };
        self.screen_fps = valid;
        self.config.screen_fps = valid;
        let _ = self.config.save();
        if let Some(session_arc) = self.live_session.clone() {
            self.rt.spawn(async move {
                let mut guard = session_arc.lock().await;
                if let Some(session) = guard.as_mut() {
                    session.set_screen_fps_live(valid);
                }
            });
        }
    }

    pub(crate) fn set_click_suppression(&mut self, enabled: u8) {
        self.config.click_suppression = enabled > 0;
        self.config.click_percent = Some(enabled);
        self.audio.click_suppression = enabled;
        if let Some(session_arc) = self.live_session.clone() {
            self.rt.spawn(async move {
                let mut guard = session_arc.lock().await;
                if let Some(session) = guard.as_mut() {
                    session.set_click_suppression(enabled);
                }
            });
        }
    }

    pub(crate) fn in_direct_call(&self) -> bool {
        self.active_call.as_ref().is_some_and(|call| {
            self.chats
                .iter()
                .any(|c| c.id == call.chat_id && c.kind == "direct")
        })
    }

    pub(crate) fn stop_target(&self) -> Option<&str> {
        if !self.in_direct_call() {
            return None;
        }
        self.video_tiles
            .values()
            .find(|t| t.is_screen && !t.id.starts_with("local:"))
            .and_then(|t| t.id.strip_suffix(":screen"))
    }

    pub(crate) fn set_call_expanded(&mut self, expanded: bool) {
        self.call_fullscreen = expanded;
        self.menus.call.close();
    }

    pub(crate) fn expanded_chat(&self) -> bool {
        self.call_fullscreen
            && self
                .active_call
                .as_ref()
                .is_some_and(|call| Some(call.chat_id) == self.selected_chat_id)
    }

    fn poll_screens(&mut self, cx: &mut Context<Self>) -> bool {
        let mut dirty = false;
        if let Some(rx) = self.stop_result.as_mut()
            && let Ok(ok) = rx.try_recv()
        {
            self.stop_result = None;
            if !ok {
                self.error_banner = Some(format!("[SEIKA-DESK-4006] {}", self.i18n.t(150)));
                dirty = true;
            }
        }
        if let Some((id, since)) = &self.stop_hold {
            dirty = true;
            if self.stop_target() != Some(id.as_str()) {
                self.stop_hold = None;
            } else if since.elapsed() >= Duration::from_millis(1500) {
                self.leave_active_call();
            }
        }
        if let Some(CallPopover::StreamVolume(id)) = self.menus.call.active()
            && !self.video_tiles.contains_key(&format!("{id}:screen"))
        {
            self.menus.call.close();
            self.dragging_slider = None;
            self.slider_bounds
                .borrow_mut()
                .remove(&SliderKind::StreamVolume(id));
            dirty = true;
        }
        let open = self.pip_open.load(Ordering::Relaxed);
        if self.pip_was_open != open {
            self.pip_was_open = open;
            dirty = true;
        }
        let started = new_remote_share(&mut self.previous_screens, &self.video_tiles);
        if started && !open {
            if self.config.auto_pip {
                self.toggle_pip_window(cx);
            } else if !self.call_fullscreen {
                self.set_call_expanded(true);
            }
            dirty = true;
        }
        dirty
    }

    pub(crate) fn stop_or_hide_remote_screen(&mut self, sender_identity: String) {
        if let Some(session_arc) = self.live_session.clone() {
            let (tx, rx) = oneshot::channel();
            self.stop_result = Some(rx);
            let direct = self.in_direct_call();
            let fallback = self
                .client
                .clone()
                .zip(self.active_call.as_ref().map(|c| (c.chat_id, c.call_id)))
                .zip(Uuid::parse_str(&sender_identity).ok());
            let frames = self.call_frames_shared.clone();
            self.rt.spawn(async move {
                let sent = tokio::time::timeout(Duration::from_secs(2), async {
                    let mut guard = session_arc.lock().await;
                    if let Some(session) = guard.as_mut() {
                        session
                            .stop_or_hide_remote_screen(&sender_identity, direct)
                            .await
                            .is_ok()
                    } else {
                        false
                    }
                })
                .await
                .unwrap_or(false);
                if !direct {
                    let _ = tx.send(sent);
                    return;
                }
                let key = format!("{sender_identity}:screen");
                let still_visible = || {
                    frames
                        .as_ref()
                        .and_then(|f| f.lock().ok())
                        .is_some_and(|f| f.contains_key(&key))
                };
                for tick in 0..40 {
                    if tx.is_closed() {
                        return;
                    }
                    if !still_visible() {
                        let _ = tx.send(true);
                        return;
                    }
                    if tick == if sent { 7 } else { 0 }
                        && let Some(((client, (chat, call)), user)) = &fallback
                    {
                        let _ = client.stop_screen(*chat, *call, *user).await;
                    }
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
                let _ = tx.send(!still_visible());
            });
        }
    }

    pub(crate) fn resume_remote_screen(&mut self, sender_identity: String) {
        if let Some(session_arc) = self.live_session.clone() {
            self.rt.spawn(async move {
                let mut guard = session_arc.lock().await;
                if let Some(session) = guard.as_mut() {
                    session.resume_remote_screen(&sender_identity);
                }
            });
        }
    }

    pub(crate) fn toggle_pip_window(&mut self, cx: &mut Context<Self>) {
        if self.pip_open.load(Ordering::Relaxed) {
            self.pip_close_req.store(true, Ordering::Relaxed);
        } else if let Some(connection) = self.phone.connection {
            crate::pip::open_pip_window(
                self,
                connection,
                self.pip_close_req.clone(),
                self.display_bounds,
                cx,
            );
        }
    }

    pub(crate) fn start_call_stage_resize(&mut self, mouse_y: Pixels) {
        self.resizing_call_stage = true;
        self.call_stage_resize_start_y = mouse_y.into();
        let visible = self.phone.stage_height.get();
        self.call_stage_resize_start_h = if visible > 0. {
            visible
        } else {
            self.call_stage_height
        };
        self.dragging_field = None;
        self.dragging_slider = None;
        self.menus.call.close();
    }

    pub(crate) fn set_voice_level(&mut self, percent: u16) {
        self.phone.voice_before_mute = None;
        self.config.call_volume = percent.min(200);
        self.apply_call_volume(self.config.call_volume);
    }

    pub(crate) fn set_stream_level(&mut self, sender: &str, percent: u16) {
        self.phone.streams_before_mute.remove(sender);
        self.stream_volumes.set(sender, percent);
    }

    pub(crate) fn apply_call_volume(&mut self, percent: u16) {
        let clamped = percent.min(200);
        self.audio.call_volume_percent = clamped;
        if let Some(session_arc) = self.live_session.clone() {
            // Slider updates can acquire the session lock out of order.
            let latest = self.requested_volume.clone();
            latest.store(clamped, Ordering::Release);
            self.rt.spawn(async move {
                let mut guard = session_arc.lock().await;
                if let Some(session) = guard.as_mut() {
                    session.set_call_volume(latest.load(Ordering::Acquire));
                }
            });
        }
    }

    pub(crate) fn set_noise_suppression_level(&mut self, level: u8) {
        let clamped = level.min(100);
        self.config.noise_percent = Some(clamped);
        self.config.noise_suppression_level = (clamped + 12) / 25;
        self.config.noise_suppression = clamped > 0;
        self.audio.noise_suppression_level = clamped;
        self.audio.noise_suppression = clamped > 0;
        if let Some(session_arc) = self.live_session.clone() {
            self.rt.spawn(async move {
                let mut guard = session_arc.lock().await;
                if let Some(session) = guard.as_mut() {
                    session.set_noise_suppression_level(clamped);
                }
            });
        }
    }

    pub(crate) fn set_mic_volume(&mut self, percent: u8) {
        let clamped = percent.min(200);
        self.config.mic_volume = clamped;
        self.audio.mic_volume_percent = clamped;
        if let Some(session_arc) = self.live_session.clone() {
            self.rt.spawn(async move {
                let mut guard = session_arc.lock().await;
                if let Some(session) = guard.as_mut() {
                    session.set_mic_volume(clamped);
                }
            });
        }
    }

    pub(crate) fn update_slider_from_pos(&mut self, kind: SliderKind, pos: Point<Pixels>) {
        let bounds = self.slider_bounds.borrow().get(&kind).copied();
        let Some(b) = bounds else {
            return;
        };
        let t = if matches!(kind, SliderKind::CallVolume | SliderKind::StreamVolume(_))
            && !self.phone.panel_focused
        {
            1. - (pos.y - b.origin.y) / b.size.height.max(gpui::px(1.))
        } else {
            (pos.x - b.origin.x) / b.size.width.max(gpui::px(1.))
        }
        .clamp(0., 1.);
        match kind {
            SliderKind::CueVolume => {
                self.config.cue_volume = (t * 100.).round() as u8;
                sound_cues::set_volume(self.config.cue_volume);
            }
            SliderKind::MessageSoundVolume => {
                self.config.message_sound_volume = (t * 100.).round() as u8;
            }
            SliderKind::Camera(i) => {
                self.hardware.settings.levels[i] = if i == 5 {
                    (t * 100.).round() as i16
                } else {
                    (t * 200. - 100.).round() as i16
                };
                self.adjust_camera(false);
            }
            SliderKind::NoiseSuppression => {
                self.set_noise_suppression_level((t * 100.).round() as u8)
            }
            SliderKind::Clicks => self.set_click_suppression((t * 100.).round() as u8),
            SliderKind::MicVolume => self.set_mic_volume((t * 200.).round() as u8),
            SliderKind::CallVolume => self.set_voice_level((t * 200.).round() as u16),
            SliderKind::StreamVolume(id) => {
                self.set_stream_level(&id.to_string(), (t * 200.).round() as u16)
            }
            SliderKind::Delay => self.config.test_delay = (t * 300.).round() as u16 * 10,
        }
        if let Some(test) = &self.mic_test {
            test.update(&self.audio, self.config.test_delay);
        }
    }

    pub(crate) fn handle_slider_mouse_down(
        &mut self,
        kind: SliderKind,
        ev: &MouseDownEvent,
        cx: &mut Context<Self>,
    ) {
        self.dragging_slider = Some(kind);
        self.dragging_field = None;
        self.menus.settings.close();
        self.update_slider_from_pos(kind, ev.position);
        cx.stop_propagation();
        cx.notify();
    }

    pub(crate) fn open_settings_modal(&mut self, pal: Palette) {
        self.logo_clicks = 0;
        self.active_field = ActiveField::None;
        self.reset_numbers();
        self.menus.create.close();
        self.menus.settings.close();
        self.color_picker_target = None;
        self.dragging_color = None;
        self.accent_hex_input = format_hex_rgb(pal.accent_hex);
        self.bubble_out_hex_input = format_hex_rgb(pal.bubble_out_hex);
        self.bubble_in_hex_input = format_hex_rgb(pal.bubble_in_hex);
        self.attachment_hex_input = format_hex_rgb(pal.attachment_hex);
    }

    pub(crate) fn open_color_picker(&mut self, target: ColorTarget, current_hex: u32) {
        let (h, s, v) = rgb_u32_to_hsv(current_hex);
        self.color_picker_target = Some(target);
        self.prefs.color_motion.open();
        self.color_picker_h = h;
        self.color_picker_s = s;
        self.color_picker_v = v;
        self.color_picker_hex_input = format_hex_rgb(current_hex);
        self.menus.settings.close();
        self.rebuild_color_picker_sv_image();
        if self.color_picker_hue_image.is_none() {
            self.color_picker_hue_image = build_hue_bar_image();
        }
    }

    pub(crate) fn close_color_picker(&mut self) {
        self.prefs.color_motion.close();
        self.dragging_color = None;
        if self.active_field == ActiveField::ColorPickerHex {
            self.active_field = ActiveField::None;
        }
        let _ = self.config.save();
    }

    fn rebuild_color_picker_sv_image(&mut self) {
        if let Some(img) = build_sv_picker_image(self.color_picker_h)
            && let Some(old) = self.color_picker_sv_image.replace(img)
        {
            self.retired_images.push(old);
        }
    }

    fn apply_color_target(&mut self, target: ColorTarget, hex: Option<u32>, save: bool) {
        let formatted = hex.map(format_hex_rgb);
        match target {
            ColorTarget::Accent => {
                self.config.accent_color = formatted.clone();
                if let Some(s) = formatted {
                    self.accent_hex_input = s;
                }
            }
            ColorTarget::BubbleOut => {
                self.config.bubble_out_color = formatted.clone();
                if let Some(s) = formatted {
                    self.bubble_out_hex_input = s;
                }
            }
            ColorTarget::BubbleIn => {
                self.config.bubble_in_color = formatted.clone();
                if let Some(s) = formatted {
                    self.bubble_in_hex_input = s;
                }
            }
            ColorTarget::Attachment => {
                self.config.attachment_color = formatted.clone();
                if let Some(s) = formatted {
                    self.attachment_hex_input = s;
                }
            }
        }
        if save {
            let _ = self.config.save();
        }
    }

    pub(crate) fn update_color_from_sv(&mut self, pos: Point<Pixels>) {
        let bounds = *self.color_picker_sv_bounds.borrow();
        let Some(b) = bounds else {
            return;
        };
        let w: f32 = b.size.width.into();
        let h: f32 = b.size.height.into();
        if w <= 1.0 || h <= 1.0 {
            return;
        }
        let ox: f32 = b.origin.x.into();
        let oy: f32 = b.origin.y.into();
        let mx: f32 = pos.x.into();
        let my: f32 = pos.y.into();
        self.color_picker_s = ((mx - ox) / w).clamp(0.0, 1.0);
        self.color_picker_v = (1.0 - (my - oy) / h).clamp(0.0, 1.0);
        let hex = hsv_to_rgb_u32(
            self.color_picker_h,
            self.color_picker_s,
            self.color_picker_v,
        );
        self.color_picker_hex_input = format_hex_rgb(hex);
        if let Some(target) = self.color_picker_target {
            self.apply_color_target(target, Some(hex), false);
        }
    }

    pub(crate) fn update_color_from_hue(&mut self, x: Pixels) {
        let bounds = *self.color_picker_hue_bounds.borrow();
        let Some(b) = bounds else {
            return;
        };
        let w: f32 = b.size.width.into();
        if w <= 1.0 {
            return;
        }
        let ox: f32 = b.origin.x.into();
        let mx: f32 = x.into();
        let new_h = (((mx - ox) / w).clamp(0.0, 1.0)) * 359.99;
        if (new_h - self.color_picker_h).abs() > 0.2 {
            self.color_picker_h = new_h;
            self.rebuild_color_picker_sv_image();
        }
        let hex = hsv_to_rgb_u32(
            self.color_picker_h,
            self.color_picker_s,
            self.color_picker_v,
        );
        self.color_picker_hex_input = format_hex_rgb(hex);
        if let Some(target) = self.color_picker_target {
            self.apply_color_target(target, Some(hex), false);
        }
    }

    pub(crate) fn handle_color_sv_down(&mut self, ev: &MouseDownEvent, cx: &mut Context<Self>) {
        self.dragging_color = Some(ColorDragMode::Sv);
        self.dragging_field = None;
        self.dragging_slider = None;
        self.update_color_from_sv(ev.position);
        cx.notify();
    }

    pub(crate) fn handle_color_hue_down(&mut self, ev: &MouseDownEvent, cx: &mut Context<Self>) {
        self.dragging_color = Some(ColorDragMode::Hue);
        self.dragging_field = None;
        self.dragging_slider = None;
        self.update_color_from_hue(ev.position.x);
        cx.notify();
    }

    pub(crate) fn reset_numbers(&mut self) {
        self.active_field = ActiveField::None;
        for &key in Metric::ALL {
            let value = match key {
                Metric::PipWidth => self.config.pip_width,
                Metric::PipHeight => self.config.pip_height,
                _ => self.metrics.get(key) as u16,
            };
            self.numbers.insert(key, value.to_string());
        }
    }

    fn sync_active_field(&mut self) {
        if self.active_field == ActiveField::MessageDraft {
            self.draft_changed();
        }
        match self.active_field {
            ActiveField::MessageSearch => self.reset_message_scroll(),
            ActiveField::EmojiSearch => self.fold.emoji_scroll.set_offset(point(px(0.), px(0.))),
            ActiveField::Number(key) => {
                let Some(v) = self.numbers.get(&key).and_then(|v| v.parse::<u16>().ok()) else {
                    return;
                };
                let (_, _, min, max, _) = key.spec();
                if !(min..=max).contains(&v) {
                    return;
                }
                let saved = match key {
                    Metric::PipWidth => {
                        self.config.pip_width = v;
                        self.config.save().is_ok()
                    }
                    Metric::PipHeight => {
                        self.config.pip_height = v;
                        self.config.save().is_ok()
                    }
                    _ => {
                        let mut next = self.metrics;
                        next.set(key, v);
                        if !self.dev_invalid && next.save(&Metrics::path()).is_ok() {
                            self.metrics = next;
                            true
                        } else {
                            false
                        }
                    }
                };
                if !saved {
                    self.error_banner = Some(format!("[SEIKA-DESK-5003] {}", self.i18n.t(149)));
                }
            }
            ActiveField::ColorAccentHex => {
                let raw = self.accent_hex_input.trim().to_string();
                if raw.is_empty() {
                    self.config.accent_color = None;
                    let _ = self.config.save();
                } else if let Some(hex) = parse_hex_rgb(&raw) {
                    self.config.accent_color = Some(format_hex_rgb(hex));
                    let _ = self.config.save();
                }
            }
            ActiveField::ColorBubbleOutHex => {
                let raw = self.bubble_out_hex_input.trim().to_string();
                if raw.is_empty() {
                    self.config.bubble_out_color = None;
                    let _ = self.config.save();
                } else if let Some(hex) = parse_hex_rgb(&raw) {
                    self.config.bubble_out_color = Some(format_hex_rgb(hex));
                    let _ = self.config.save();
                }
            }
            ActiveField::ColorBubbleInHex => {
                let raw = self.bubble_in_hex_input.trim().to_string();
                if raw.is_empty() {
                    self.config.bubble_in_color = None;
                    let _ = self.config.save();
                } else if let Some(hex) = parse_hex_rgb(&raw) {
                    self.config.bubble_in_color = Some(format_hex_rgb(hex));
                    let _ = self.config.save();
                }
            }
            ActiveField::ColorAttachmentHex => {
                let raw = self.attachment_hex_input.trim().to_string();
                if raw.is_empty() {
                    self.config.attachment_color = None;
                    let _ = self.config.save();
                } else if let Some(hex) = parse_hex_rgb(&raw) {
                    self.config.attachment_color = Some(format_hex_rgb(hex));
                    let _ = self.config.save();
                }
            }
            ActiveField::ColorPickerHex => {
                if let Some(hex) = parse_hex_rgb(&self.color_picker_hex_input) {
                    let (h, s, v) = rgb_u32_to_hsv(hex);
                    let hue_changed = (h - self.color_picker_h).abs() > 0.2;
                    self.color_picker_h = h;
                    self.color_picker_s = s;
                    self.color_picker_v = v;
                    if hue_changed {
                        self.rebuild_color_picker_sv_image();
                    }
                    if let Some(target) = self.color_picker_target {
                        self.apply_color_target(target, Some(hex), true);
                    }
                }
            }
            _ => {}
        }
    }

    pub(crate) fn open_external_url(&self, url: &str) {
        let _ = std::process::Command::new("xdg-open").arg(url).spawn();
    }

    fn reset_caret(&mut self) {
        self.blink_visible = true;
        self.blink_start = Instant::now();
        self.blink_field = self.active_field;
    }
    fn tick_caret(&mut self) -> bool {
        if self.blink_field != self.active_field {
            self.reset_caret();
            return true;
        }
        if self.active_field == ActiveField::None {
            return false;
        }
        if self.blink_start.elapsed() >= Duration::from_millis(500) {
            self.blink_start = Instant::now();
            self.blink_visible = !self.blink_visible;
            return true;
        }
        false
    }

    pub(crate) fn chat_unobstructed(&self) -> bool {
        self.fold.dialog.is_none()
            && self.active_modal.is_none()
            && self.prefs.adding.is_none()
            && self.pending_confirm.is_none()
    }

    fn can_auto_focus_composer(&self) -> bool {
        self.session.is_some()
            && !self.prefs.focused
            && self.chat_unobstructed()
            && self.selected_chat_id.is_some()
            && !self.search_open
            && self.menus.create.active().is_none()
    }

    fn ensure_composer_focused_for_typing(&mut self) {
        if self.active_field == ActiveField::None && self.can_auto_focus_composer() {
            self.select_field_end(ActiveField::MessageDraft);
        }
    }

    fn handle_key_down(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        if self.prefs.closing()
            || self.photo_motion.closing()
            || self.prefs.color_motion.closing()
            || (self.modal_motion.closing()
                || self.confirm_motion.closing()
                || self.fold.dialog_motion.closing())
                && !self.prefs.focused
        {
            cx.stop_propagation();
            return;
        }
        if matches!(self.pending_confirm, Some(ConfirmAction::OpenLocalFile(_))) {
            if event.keystroke.key == "escape" {
                self.finish_confirmation(false);
                cx.notify();
            }
            cx.stop_propagation();
            return;
        }
        if event.keystroke.key == "escape" && self.chat.voice.recording() {
            self.chat.voice = Default::default();
            cx.notify();
            return;
        }
        self.reset_caret();
        let key = event.keystroke.key.as_str();
        let ctrl = event.keystroke.modifiers.control || event.keystroke.modifiers.platform;
        let shift = event.keystroke.modifiers.shift;

        if self.chat.gallery.is_some() && !self.prefs.focused {
            match key {
                "escape" => self.photo_motion.close(),
                "left" => self.next_photo(false),
                "right" => self.next_photo(true),
                _ => {}
            }
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if key == "escape" {
            let closed = if self.prefs.focused {
                self.menus.settings.close() | self.menus.devices.close()
            } else {
                self.menus.message.close()
                    | self.menus.devices.close()
                    | self.menus.audio.close()
                    | self.menus.sharing.close()
                    | self.menus.call.close()
            };
            if closed {
                cx.notify();
                cx.stop_propagation();
                return;
            }
        }
        if ctrl
            && matches!(key, "k" | "л")
            && self.session.is_some()
            && self.chat_unobstructed()
            && !self.prefs.focused
            && self.fold.selected_chats.is_empty()
            && !self.expanded_chat()
        {
            self.open_chat_search();
            cx.stop_propagation();
            cx.notify();
            return;
        }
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
            self.paste(cx);
            cx.notify();
            cx.stop_propagation();
            return;
        }
        if ctrl && (key == "c" || key == "с") {
            if let Some(copied) = self
                .chat
                .selected()
                .or_else(|| self.selected_or_all_copyable())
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
            self.sync_active_field();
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
                self.sync_active_field();
                cx.notify();
            }
            cx.stop_propagation();
            return;
        }

        if self.draft_navigation(key, ctrl, shift) {
            cx.notify();
            cx.stop_propagation();
            return;
        }
        match key {
            "enter"
                if shift
                    && (self.active_field == ActiveField::MessageDraft
                        || self.active_field == ActiveField::None
                            && self.can_auto_focus_composer()) =>
            {
                self.ensure_composer_focused_for_typing();
                self.insert_text_at_cursor("\n");
                cx.notify();
                cx.stop_propagation();
            }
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
                if self.active_field == ActiveField::None && !self.message_draft.is_empty() {
                    self.ensure_composer_focused_for_typing();
                }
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
                    ActiveField::BotName => ActiveField::BotUsername,
                    ActiveField::BotUsername => ActiveField::BotName,
                    ActiveField::BotEditName => ActiveField::BotEditUsername,
                    ActiveField::BotEditUsername => ActiveField::BotEditName,
                    other => other,
                };
                self.select_field_end(next);
                cx.notify();
                cx.stop_propagation();
            }
            "escape" => {
                if self.prefs.focused {
                    if self.color_picker_target.is_some() {
                        self.close_color_picker();
                    } else {
                        self.exit_settings_page();
                    }
                } else if self.menus.chat.active().is_some() {
                    self.menus.close_chat();
                } else if self.active_modal.is_none()
                    && self.fold.dialog.is_none()
                    && (self.chat.draft.edit.is_some() || self.chat.draft.reply.is_some())
                {
                    self.cancel_context();
                } else if self.pending_confirm.is_some() {
                    self.finish_confirmation(false);
                } else if self.editing_inline.is_some() {
                    self.cancel_inline_edit();
                } else if self.color_picker_target.is_some() {
                    self.close_color_picker();
                } else if self.active_modal.is_some() {
                    self.close_modal();
                } else if self.fold.right_create.is_some() {
                    self.back_to_directory();
                } else if self.fold.dialog.is_some() {
                    self.close_directory();
                } else if self.menus.attachments.active().is_some() {
                    self.menus.attachments.close();
                } else if self.menus.emoji.active().is_some() {
                    self.menus.emoji.close();
                    if self.active_field == ActiveField::EmojiSearch {
                        self.select_field_end(ActiveField::MessageDraft);
                    }
                } else if self.menus.multi_mute.active().is_some() {
                    self.menus.multi_mute.close();
                } else if !self.fold.selected_chats.is_empty() {
                    self.fold.selected_chats.clear();
                } else if self.fold.message_search_open {
                    self.close_message_search();
                } else if self.search_open {
                    self.fold.search_pull.reset();
                    self.close_chat_search();
                } else {
                    self.active_field = ActiveField::None;
                    self.dragging_field = None;
                    self.dragging_slider = None;
                    self.finish_sidebar_drag();
                    self.resizing_call_stage = false;
                    self.menus.create.close();
                    self.close_modal();
                }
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
                    ActiveField::BotName => self.select_field_end(ActiveField::BotUsername),
                    ActiveField::BotUsername => self.create_new_bot(),
                    ActiveField::BotEditName
                    | ActiveField::BotEditUsername
                    | ActiveField::ProfileDisplayName
                    | ActiveField::ProfileUsername => self.commit_inline_edit(),
                    ActiveField::ColorPickerHex => self.close_color_picker(),
                    ActiveField::None
                        if self.can_auto_focus_composer()
                            && (!self.message_draft.trim().is_empty()
                                || !self.chat.draft.files.is_empty()
                                || !self.chat.draft.shares.is_empty()) =>
                    {
                        self.send_current_message();
                    }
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
            ActiveField::ChatSearch => Some(&self.chat_search),
            ActiveField::MessageSearch => Some(&self.fold.message_search),
            ActiveField::DirectorySearch => Some(&self.fold.directory_search),
            ActiveField::GroupMemberSearch => Some(&self.fold.group_member_search),
            ActiveField::EmojiSearch => Some(&self.fold.emoji_search),
            ActiveField::MessageDraft => Some(&self.message_draft),
            ActiveField::GroupName => Some(&self.new_group_name),
            ActiveField::VoteNameDraft => Some(&self.vote_name_draft),
            ActiveField::BotUsername => Some(&self.new_bot_username),
            ActiveField::BotName => Some(&self.new_bot_name),
            ActiveField::BotEditName => Some(&self.bot_edit_name),
            ActiveField::BotEditUsername => Some(&self.bot_edit_username),
            ActiveField::ProfileDisplayName => Some(&self.profile_name_draft),
            ActiveField::ProfileUsername => Some(&self.profile_username_draft),
            ActiveField::ColorAccentHex => Some(&self.accent_hex_input),
            ActiveField::ColorBubbleOutHex => Some(&self.bubble_out_hex_input),
            ActiveField::ColorBubbleInHex => Some(&self.bubble_in_hex_input),
            ActiveField::ColorAttachmentHex => Some(&self.attachment_hex_input),
            ActiveField::ColorPickerHex => Some(&self.color_picker_hex_input),
            ActiveField::Number(key) => self.numbers.get(&key).map(String::as_str),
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

    pub(crate) fn select_field_end(&mut self, field: ActiveField) {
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
        let text = composer::clean_input(self.active_field, text);
        self.chat.clear_selection();
        if matches!(self.active_field, ActiveField::Number(_))
            && (!text.bytes().all(|c| c.is_ascii_digit()) || text.len() > 4)
        {
            return;
        }
        if text.is_empty() {
            return;
        }
        let field = self.active_field;
        self.delete_selected_range();
        let cur = self.field_selection(field).cursor;
        let added = text.chars().count();
        if let Some(target) = self.active_input_mut() {
            let byte_idx = char_to_byte_idx(target, cur);
            target.insert_str(byte_idx, &text);
            self.input_selections
                .insert(field, FieldSelection::caret(cur + added));
        }
        self.sync_active_field();
    }

    fn backspace_at_cursor(&mut self, by_word: bool) {
        if self.delete_selected_range() {
            self.sync_active_field();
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
        self.sync_active_field();
    }

    fn delete_at_cursor(&mut self) {
        if self.delete_selected_range() {
            self.sync_active_field();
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
        self.sync_active_field();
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

    fn char_index_at(&self, field: ActiveField, point: Point<Pixels>) -> usize {
        if field == ActiveField::MessageDraft {
            return self.draft_hit(point);
        }
        if let Some(geom) = self.input_geometries.borrow().get(&field) {
            let local_x = (point.x - geom.text_origin_x + geom.scroll_x).max(px(0.0));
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
        self.reset_caret();
        let same_field = self.active_field == field;
        if field == ActiveField::ChatSearch && !self.search_open {
            self.open_chat_search();
        }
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
            let pos = self.char_index_at(field, ev.position);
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

    pub(crate) fn start_sidebar_drag(&mut self, x: Pixels) {
        let scroll = &self.messages_scroll_handle;
        let top = (scroll.max_offset().y + scroll.offset().y > px(3.))
            .then(|| self.chat.feed.borrow().top(scroll))
            .flatten();
        self.sidebar_drag = Some(SidebarDrag {
            grip: x - px(self.sidebar_width),
            top,
        });
        self.fold.messages_bounce.reset();
    }

    fn finish_sidebar_drag(&mut self) {
        if self.sidebar_drag.take().is_none() {
            return;
        }
        let _ = self.config.save();
    }

    fn handle_mouse_move(&mut self, ev: &MouseMoveEvent, cx: &mut Context<Self>) {
        if self.chat.waves.dragging.is_some() && ev.pressed_button == Some(MouseButton::Left) {
            self.seek_voice(ev.position.x);
            cx.notify();
            return;
        }
        if self.drag_photo(ev) {
            cx.notify();
            return;
        }
        if self.chat.selection.dragging {
            if ev.pressed_button == Some(MouseButton::Left) {
                self.chat.drag_text(ev.position);
            } else {
                self.chat.selection.dragging = false;
            }
            cx.notify();
            return;
        }
        if self.drag_crop(ev) {
            cx.notify();
            return;
        }
        if let Some(mode) = self.dragging_color {
            if ev.pressed_button != Some(MouseButton::Left) {
                self.dragging_color = None;
                let _ = self.config.save();
                return;
            }
            match mode {
                ColorDragMode::Sv => self.update_color_from_sv(ev.position),
                ColorDragMode::Hue => self.update_color_from_hue(ev.position.x),
            }
            cx.notify();
            return;
        }
        if let Some(drag) = self.sidebar_drag {
            if ev.pressed_button != Some(MouseButton::Left) {
                self.finish_sidebar_drag();
                cx.notify();
                return;
            }
            let x: f32 = (ev.position.x - drag.grip).into();
            if x.round() != self.sidebar_width {
                let width = self.config.resize_sidebar(x, self.window_width);
                if width == self.sidebar_width {
                    return;
                }
                self.sidebar_width = width;
                cx.notify();
            }
            return;
        }
        if self.resizing_call_stage {
            if ev.pressed_button != Some(MouseButton::Left) {
                self.resizing_call_stage = false;
                let _ = self.config.save();
                return;
            }
            let y: f32 = ev.position.y.into();
            let delta = y - self.call_stage_resize_start_y;
            let clamped = (self.call_stage_resize_start_h + delta).clamp(180.0, 720.0);
            if (clamped - self.call_stage_height).abs() > 0.5 {
                self.phone.stage_resized = true;
                self.call_stage_height = clamped;
                self.config.call_stage_height = clamped;
                cx.notify();
            }
            return;
        }
        if let Some(slider) = self.dragging_slider {
            if ev.pressed_button != Some(MouseButton::Left) {
                self.dragging_slider = None;
                let _ = self.config.save();
                return;
            }
            self.update_slider_from_pos(slider, ev.position);
            cx.notify();
            return;
        }
        let Some(field) = self.dragging_field else {
            return;
        };
        if ev.pressed_button != Some(MouseButton::Left) {
            self.dragging_field = None;
            return;
        }
        let pos = self.char_index_at(field, ev.position);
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

    fn handle_mouse_up(&mut self, ev: &MouseUpEvent, cx: &mut Context<Self>) {
        if ev.button == MouseButton::Left {
            self.chat.waves.dragging = None;
            if self.prefs.resizing {
                self.prefs.resizing = false;
                let _ = self.config.save();
            }
            self.release_voice();
            cx.notify();
        }
        self.chat.selection.dragging = false;
        if let Some(g) = self.chat.gallery.as_mut() {
            g.drag = None;
        }
        self.prefs.drag = None;
        self.prefs.repeat = None;
        self.end_crop();
        self.dragging_field = None;
        if self.dragging_color.take().is_some() {
            let _ = self.config.save();
        }
        if let Some(slider) = self.dragging_slider.take() {
            self.update_slider_from_pos(slider, ev.position);
            if slider == SliderKind::MessageSoundVolume {
                sound_cues::play_message_sound(
                    self.config.message_sound,
                    self.config.message_sound_volume,
                );
            }
            cx.notify();
            let _ = self.config.save();
        }
        self.finish_sidebar_drag();
        if self.resizing_call_stage {
            self.resizing_call_stage = false;
            let _ = self.config.save();
        }
    }

    fn active_input_ref(&self) -> Option<&str> {
        match self.active_field {
            ActiveField::ServerUrl => Some(&self.server_url_input),
            ActiveField::Username => Some(&self.username_input),
            ActiveField::Password => None,
            ActiveField::InviteCode => Some(&self.invite_input),
            ActiveField::TotpCode => Some(&self.totp_input),
            ActiveField::ChatSearch => Some(&self.chat_search),
            ActiveField::MessageSearch => Some(&self.fold.message_search),
            ActiveField::DirectorySearch => Some(&self.fold.directory_search),
            ActiveField::GroupMemberSearch => Some(&self.fold.group_member_search),
            ActiveField::EmojiSearch => Some(&self.fold.emoji_search),
            ActiveField::MessageDraft => Some(&self.message_draft),
            ActiveField::GroupName => Some(&self.new_group_name),
            ActiveField::VoteNameDraft => Some(&self.vote_name_draft),
            ActiveField::BotUsername => Some(&self.new_bot_username),
            ActiveField::BotName => Some(&self.new_bot_name),
            ActiveField::BotEditName => Some(&self.bot_edit_name),
            ActiveField::BotEditUsername => Some(&self.bot_edit_username),
            ActiveField::ProfileDisplayName => Some(&self.profile_name_draft),
            ActiveField::ProfileUsername => Some(&self.profile_username_draft),
            ActiveField::ColorAccentHex => Some(&self.accent_hex_input),
            ActiveField::ColorBubbleOutHex => Some(&self.bubble_out_hex_input),
            ActiveField::ColorBubbleInHex => Some(&self.bubble_in_hex_input),
            ActiveField::ColorAttachmentHex => Some(&self.attachment_hex_input),
            ActiveField::ColorPickerHex => Some(&self.color_picker_hex_input),
            ActiveField::Number(key) => self.numbers.get(&key).map(String::as_str),
            ActiveField::None => None,
        }
    }

    fn active_input_mut(&mut self) -> Option<&mut String> {
        if self.active_field == ActiveField::MessageDraft && self.busy() {
            return None;
        }
        match self.active_field {
            ActiveField::ServerUrl => Some(&mut self.server_url_input),
            ActiveField::Username => Some(&mut self.username_input),
            ActiveField::Password => Some(&mut self.password_input),
            ActiveField::InviteCode => Some(&mut self.invite_input),
            ActiveField::TotpCode => Some(&mut self.totp_input),
            ActiveField::ChatSearch => Some(&mut self.chat_search),
            ActiveField::MessageSearch => Some(&mut self.fold.message_search),
            ActiveField::DirectorySearch => Some(&mut self.fold.directory_search),
            ActiveField::GroupMemberSearch => Some(&mut self.fold.group_member_search),
            ActiveField::EmojiSearch => Some(&mut self.fold.emoji_search),
            ActiveField::MessageDraft => Some(&mut self.message_draft),
            ActiveField::GroupName => Some(&mut self.new_group_name),
            ActiveField::VoteNameDraft => Some(&mut self.vote_name_draft),
            ActiveField::BotUsername => Some(&mut self.new_bot_username),
            ActiveField::BotName => Some(&mut self.new_bot_name),
            ActiveField::BotEditName => Some(&mut self.bot_edit_name),
            ActiveField::BotEditUsername => Some(&mut self.bot_edit_username),
            ActiveField::ProfileDisplayName => Some(&mut self.profile_name_draft),
            ActiveField::ProfileUsername => Some(&mut self.profile_username_draft),
            ActiveField::ColorAccentHex => Some(&mut self.accent_hex_input),
            ActiveField::ColorBubbleOutHex => Some(&mut self.bubble_out_hex_input),
            ActiveField::ColorBubbleInHex => Some(&mut self.bubble_in_hex_input),
            ActiveField::ColorAttachmentHex => Some(&mut self.attachment_hex_input),
            ActiveField::ColorPickerHex => Some(&mut self.color_picker_hex_input),
            ActiveField::Number(key) => self.numbers.get_mut(&key),
            ActiveField::None => None,
        }
    }

    fn submit_auth(&mut self) {
        self.password_visible = false;
        if self.pending_auth_rx.is_some() {
            return;
        }
        self.set_auth_error(None);
        let Ok(url_trimmed) = seika_core::client::normalize_server_url(&self.server_url_input)
        else {
            self.set_auth_error(Some(self.i18n.t_fmt(
                58,
                &[("code", "SEIKA-DESK-1001"), ("message", self.i18n.t(468))],
            )));
            return;
        };
        if self.session.is_none() {
            self.renewal = accounts::Renewal::default();
        }

        let username = self.username_input.trim().to_string();
        let password = self.password_input.clone();
        let invite = self.invite_input.trim().to_string();
        let step = self.auth_step;
        let gender = self.registration_gender;
        if step == AuthStep::Register && gender.is_none() {
            self.set_auth_error(Some(self.i18n.t_fmt(
                58,
                &[("code", "SEIKA-DESK-1005"), ("message", self.i18n.t(328))],
            )));
            return;
        }
        let existing_client = self
            .client
            .as_ref()
            .filter(|client| self.prefs.adding.is_none() && client.base_url() == url_trimmed)
            .cloned();

        let (tx, rx) = oneshot::channel();
        self.pending_auth_rx = Some(rx);
        self.rt.spawn(async move {
            let (client, meta) = match existing_client {
                Some(c) => (c, None),
                None => match SeikaClient::new(&url_trimmed) {
                    Ok(c) => match c.fetch_meta().await {
                        Ok(m) => (c, Some(m)),
                        Err(e) => {
                            let _ = tx.send(AuthTaskResult::Err {
                                code: e.code,
                                message: e.message,
                            });
                            return;
                        }
                    },
                    Err(e) => {
                        let _ = tx.send(AuthTaskResult::Err {
                            code: e.code,
                            message: e.message,
                        });
                        return;
                    }
                },
            };

            let res = match step {
                AuthStep::Register => {
                    client
                        .register(
                            &username,
                            Some(&username),
                            &password,
                            if invite.is_empty() {
                                None
                            } else {
                                Some(invite.as_str())
                            },
                            gender.expect("registration validated"),
                        )
                        .await
                }
                AuthStep::Login | AuthStep::Choose => client.login(&username, &password).await,
            };

            let msg = match res {
                Ok(challenge) => AuthTaskResult::Challenge {
                    client,
                    meta,
                    challenge,
                },
                Err(e) => AuthTaskResult::Err {
                    code: e.code,
                    message: e.message,
                },
            };
            let _ = tx.send(msg);
        });
    }

    fn submit_totp(&mut self) {
        if self.pending_auth_rx.is_some() {
            return;
        }
        let client = match &self.prefs.adding {
            Some(form) => form.client.clone(),
            None => self.client.clone(),
        };
        let Some(client) = client else {
            return;
        };
        let Some(ch) = self.challenge.clone() else {
            return;
        };
        let code = self.totp_input.trim().to_string();
        self.set_auth_error(None);
        let (tx, rx) = oneshot::channel();
        self.pending_auth_rx = Some(rx);
        self.rt.spawn(async move {
            let msg = match client.verify_totp(&ch.challenge_token, &code).await {
                Ok(session) => AuthTaskResult::Session { client, session },
                Err(e) => AuthTaskResult::Err {
                    code: e.code,
                    message: e.message,
                },
            };
            let _ = tx.send(msg);
        });
    }

    pub(crate) fn refresh_workspace(&mut self) {
        self.refresh_list(List::Users);
        self.refresh_list(List::Chats);
        self.refresh_list(List::Bots);
        if self.my_avatar_image.is_none() {
            self.load_my_avatar();
        }
        self.refresh_selected_chat();
    }

    fn refresh_chat_list(&mut self) {
        self.refresh_list(List::Chats);
    }

    fn refresh_list(&mut self, list: List) {
        let Some(client) = self.client.clone() else {
            return;
        };
        if !self.lists.begin(list) {
            return;
        }
        self.background(async move {
            let result = match list {
                List::Users => client.list_users("").await.map(Snapshot::Users),
                List::Chats => client.list_chats().await.map(Snapshot::Chats),
                List::Bots => client.list_bots().await.map(Snapshot::Bots),
            };
            move |app: &mut Self| {
                let again = app.lists.finish(list, result.is_ok(), Instant::now());
                match result {
                    Ok(Snapshot::Chats(mut chats)) => {
                        app.lists.reconcile(&app.chats, &mut chats);
                        app.replace_chats(chats);
                        app.sync_taskbar_badge();
                    }
                    Ok(Snapshot::Users(users)) => app.users = users,
                    Ok(Snapshot::Bots(bots)) => {
                        app.bots = bots;
                        app.load_missing_bot_avatars();
                    }
                    Err(err) => {
                        let label = match list {
                            List::Users => 65,
                            List::Bots => 17,
                            List::Chats => 406,
                        };
                        let notice =
                            format!("[{}] {} · {}", err.code, app.i18n.t(label), app.i18n.t(469));
                        app.lists.notice = Some(notice.clone());
                        app.error_banner = Some(notice);
                    }
                }
                if app.lists.failed.is_empty() && app.lists.notice.take() == app.error_banner {
                    app.error_banner = None;
                }
                if again {
                    app.refresh_list(list);
                }
            }
        });
    }

    pub(crate) fn select_chat(&mut self, chat_id: Uuid) {
        self.navigation += 1;
        if self.selected_chat_id != Some(chat_id) && !self.save_before_switch() {
            return;
        }
        if self.fold.dialog.is_some() {
            self.close_directory();
        }
        self.menus.attachments.clear();
        self.menus.emoji.clear();
        self.fold.emoji_search.clear();
        self.menus.chat.clear();
        self.menus.mute.clear();
        self.close_message_search();
        self.fold.msg_search_reveal.snap(0.0);
        self.fold.messages_bounce.reset();
        if let Some(chat) = self
            .chats
            .iter_mut()
            .find(|c| c.id == chat_id && c.manual_unread)
            && let Some(client) = self.client.clone()
        {
            chat.manual_unread = false;
            self.lists.touch(chat_id);
            self.background(async move {
                let result = client.clear_unread_marker(chat_id).await;
                move |app: &mut Self| {
                    if result.is_err() {
                        app.refresh_chat_list()
                    }
                }
            });
        }
        self.error_banner = None;
        if self.selected_chat_id != Some(chat_id) {
            self.open_chat_state(chat_id);
            self.messages.clear();
            self.votes.clear();
            self.rich.trim(512);
            self.previews.trim(96, &mut self.retired_images);
            self.fold.trigger_chat_slide();
        }
        self.menus.devices.close();
        self.hardware.hold = None;
        self.selected_chat_id = Some(chat_id);
        self.missed_calls.remove(&chat_id);
        if self.active_modal.is_some() {
            self.finish_modal();
        }
        self.menus.create.close();
        self.menus.settings.close();
        self.menus.call.close();
        self.show_owner_leave_prompt = false;
        self.activity.read = None;
        self.refresh_selected_chat();
        // Keep the composer ready for keyboard input without showing a caret on entry.
        self.active_field = ActiveField::None;
        self.sync_taskbar_badge();
    }

    pub(crate) fn refresh_selected_chat(&mut self) {
        let (Some(client), Some(chat_id)) = (self.client.clone(), self.selected_chat_id) else {
            return;
        };
        self.reload_messages(&client, chat_id);
        self.votes_generation += 1;
        let generation = self.votes_generation;
        self.background(async move {
            let result = client.list_votes(chat_id).await;
            move |app: &mut Self| {
                if app.votes_generation == generation
                    && app.selected_chat_id == Some(chat_id)
                    && let Ok(votes) = result
                {
                    app.votes = votes;
                }
            }
        });
    }

    pub(crate) fn downloading(&self, id: Uuid) -> bool {
        self.downloads.contains_key(&id)
    }

    pub(crate) fn save_attachment(&mut self, att: &seika_core::models::MessageAttachment) {
        let Some(client) = self.client.clone() else {
            return;
        };
        let id = att.id;
        if self.downloading(id) {
            return;
        }
        let filename = std::path::Path::new(&att.filename)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("file.bin")
            .to_owned();
        let size = att.size_bytes;
        let (tx, rx) = oneshot::channel();
        self.downloads.insert(id, rx);
        self.rt.spawn(async move {
            let mut tx = tx;
            let path = tokio::select! {
                _ = tx.closed() => return,
                path = rfd::AsyncFileDialog::new().set_file_name(filename).save_file() => path
            };
            let result = if let Some(file) = path {
                tokio::select! {
                    _ = tx.closed() => return,
                    result = client.download_file(id, size, file.path()) => result,
                }
            } else {
                Ok(())
            };
            let _ = tx.send(result);
        });
    }

    pub(crate) fn insert_emoji(&mut self, glyph: &str) {
        if self.busy() {
            return;
        }
        if self.active_field != ActiveField::MessageDraft {
            self.select_field_end(ActiveField::MessageDraft);
        }
        self.insert_text_at_cursor(glyph);
        self.reset_caret();
    }

    pub(crate) fn cache_scope(&self) -> String {
        let user = self.session.as_ref().map(|s| s.user.id).unwrap_or_default();
        format!("{}/{user}", crate::cache::hash_key(&self.config.server_url))
    }

    fn pick_avatar(&mut self, apply: impl FnOnce(&mut Self, PathBuf) + Send + 'static) {
        let modal = self.active_modal;
        let nav = self.navigation;
        let generation = self.modal_generation;
        let label = self.i18n.t(479).to_owned();
        self.background(async move {
            let file = rfd::AsyncFileDialog::new()
                .add_filter(label, &["png", "jpg", "jpeg", "webp"])
                .pick_file()
                .await;
            move |app: &mut Self| {
                if app.active_modal == modal
                    && app.navigation == nav
                    && app.modal_generation == generation
                    && let Some(file) = file
                {
                    apply(app, file.path().to_owned());
                }
            }
        });
    }

    pub(crate) fn load_my_avatar(&mut self) {
        let (Some(client), Some(session)) = (self.client.clone(), self.session.as_ref()) else {
            return;
        };
        if session.user.avatar_url.is_none() {
            return;
        }
        let uid = session.user.id;
        let cache_key = format!("{}/user-{uid}", self.cache_scope());
        self.background(async move {
            let bytes = crate::cache::read_fresh(
                "avatars",
                &cache_key,
                crate::cache::AVATAR_MAX_BYTES,
                crate::cache::AVATAR_TTL,
            );
            let bytes = if bytes.is_some() {
                bytes
            } else {
                match client.fetch_user_avatar(uid).await {
                    Ok(fresh) => {
                        crate::cache::write("avatars", &cache_key, &fresh);
                        Some(fresh)
                    }
                    Err(_) => {
                        crate::cache::read("avatars", &cache_key, crate::cache::AVATAR_MAX_BYTES)
                    }
                }
            };
            let image = prepare_avatar(bytes, None).await;
            move |app: &mut Self| {
                if let Some(img) = image
                    && let Some(old) = app.my_avatar_image.replace(img)
                {
                    old.retire(&mut app.retired_images);
                }
            }
        });
    }

    pub(crate) fn open_user_profile_modal(&mut self) {
        self.editing_profile = false;
        self.menus.create.close();
        self.menus.settings.close();
        self.editing_inline = None;
        self.inline_info_open = false;
        self.avatar_hovered = false;
        self.pending_confirm = None;
        if let Some(sess) = &self.session {
            self.profile_name_draft = sess.user.display_name.clone();
            self.profile_username_draft = sess.user.username.clone();
        }
        self.show_modal(ActiveModal::Profile);
    }

    pub(crate) fn inline_field_validation_hint(
        &self,
        field: InlineEditField,
    ) -> Option<&'static str> {
        match field {
            InlineEditField::ProfileName => {
                let t = self.profile_name_draft.trim();
                if t.is_empty() || t.chars().count() > 64 {
                    Some("1–64")
                } else {
                    None
                }
            }
            InlineEditField::ProfileUsername => {
                let t = self.profile_username_draft.trim();
                if t.len() < 3
                    || t.len() > 32
                    || !t
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_' || b == b'.')
                {
                    Some("3–32: a-z, 0-9, -, _, .")
                } else {
                    None
                }
            }
            InlineEditField::BotName => {
                let t = self.bot_edit_name.trim();
                if t.is_empty() || t.chars().count() > 64 {
                    Some("1–64")
                } else {
                    None
                }
            }
            InlineEditField::BotUsername => {
                let t = self.bot_edit_username.trim();
                if t.len() < 2
                    || t.len() > 32
                    || !t
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
                {
                    Some("2–32: a-z, 0-9, -, _")
                } else {
                    None
                }
            }
        }
    }

    pub(crate) fn start_inline_edit(&mut self, field: InlineEditField) {
        if self.editing_inline.is_some() {
            self.cancel_inline_edit();
        }
        if let Some(sess) = &self.session {
            self.profile_name_draft = sess.user.display_name.clone();
            self.profile_username_draft = sess.user.username.clone();
        }
        if let Some(bot) = &self.profile_bot {
            self.bot_edit_name = bot.name.clone();
            self.bot_edit_username = bot.username.clone();
        }
        self.editing_inline = Some(field);
        self.inline_info_open = false;
        let af = match field {
            InlineEditField::ProfileName => ActiveField::ProfileDisplayName,
            InlineEditField::ProfileUsername => ActiveField::ProfileUsername,
            InlineEditField::BotName => ActiveField::BotEditName,
            InlineEditField::BotUsername => ActiveField::BotEditUsername,
        };
        self.select_field_end(af);
    }

    pub(crate) fn cancel_inline_edit(&mut self) {
        if let Some(sess) = &self.session {
            self.profile_name_draft = sess.user.display_name.clone();
            self.profile_username_draft = sess.user.username.clone();
        }
        if let Some(bot) = &self.profile_bot {
            self.bot_edit_name = bot.name.clone();
            self.bot_edit_username = bot.username.clone();
        }
        self.editing_inline = None;
        self.inline_info_open = false;
        self.active_field = ActiveField::None;
    }

    pub(crate) fn commit_inline_edit(&mut self) {
        let Some(field) = self.editing_inline else {
            return;
        };
        if self.inline_field_validation_hint(field).is_some() {
            self.inline_info_open = true;
            return;
        }
        let Some(client) = self.client.clone() else {
            return;
        };
        let text = self.inline_text(field).trim().to_owned();
        match field {
            InlineEditField::ProfileName | InlineEditField::ProfileUsername => {
                self.request(
                    ("edit-profile", Uuid::nil()),
                    async move {
                        let updated = if field == InlineEditField::ProfileName {
                            client.update_me(Some(&text), None, None).await?
                        } else {
                            client.update_me(None, Some(&text), None).await?
                        };
                        Ok((updated, text))
                    },
                    move |app, (updated, text)| {
                        if field == InlineEditField::ProfileUsername {
                            app.config.saved_username = updated.username.clone();
                            app.persist_session();
                        }
                        if let Some(session) = app.session.as_mut() {
                            session.user = updated;
                        }
                        app.finish_inline_edit(field, &text);
                        app.refresh_workspace();
                    },
                );
            }
            InlineEditField::BotName | InlineEditField::BotUsername => {
                let Some(id) = self.profile_bot.as_ref().map(|b| b.id) else {
                    return;
                };
                self.request(
                    ("edit-bot", id),
                    async move {
                        let updated = if field == InlineEditField::BotName {
                            client.update_bot(id, None, Some(&text), None).await?
                        } else {
                            client.update_bot(id, Some(&text), None, None).await?
                        };
                        Ok((updated, text))
                    },
                    move |app, (updated, text)| {
                        if app.profile_bot.as_ref().is_some_and(|bot| bot.id == id) {
                            app.profile_bot = Some(updated);
                            app.finish_inline_edit(field, &text);
                        }
                        app.refresh_workspace();
                    },
                );
            }
        }
    }

    fn inline_text(&self, field: InlineEditField) -> &str {
        match field {
            InlineEditField::ProfileName => &self.profile_name_draft,
            InlineEditField::ProfileUsername => &self.profile_username_draft,
            InlineEditField::BotName => &self.bot_edit_name,
            InlineEditField::BotUsername => &self.bot_edit_username,
        }
    }

    fn finish_inline_edit(&mut self, field: InlineEditField, text: &str) {
        if self.editing_inline == Some(field) && self.inline_text(field).trim() == text {
            self.cancel_inline_edit();
        }
    }

    pub(crate) fn ask_confirmation(&mut self, action: ConfirmAction) {
        self.pending_confirm = Some(action);
        self.confirm_accepted = false;
        self.confirm_motion.open();
    }

    pub(crate) fn finish_confirmation(&mut self, accept: bool) {
        if !self.confirm_motion.closing() {
            self.confirm_accepted = accept;
            self.confirm_motion.close();
        }
    }

    fn execute_pending_confirm(&mut self) {
        let Some(action) = self.pending_confirm.take() else {
            return;
        };
        match action {
            ConfirmAction::SignOut => self.sign_out(),
            ConfirmAction::DeleteBot => self.delete_profile_bot(),
            ConfirmAction::RerollBotToken => self.reroll_profile_bot_token(),
            ConfirmAction::OpenLocalFile(request) => self.approve_local_file(request),
        }
    }

    pub(crate) fn upload_user_avatar(&mut self) {
        self.pick_avatar(|app, path| {
            let (Some(client), Some(session)) = (app.client.clone(), app.session.as_ref()) else {
                return;
            };
            let key = format!("{}/user-{}", app.cache_scope(), session.user.id);
            app.request(
                ("avatar", Uuid::nil()),
                async move {
                    let val = client.upload_my_avatar(&path).await?;
                    Ok((
                        val,
                        prepare_avatar(tokio::fs::read(path).await.ok(), Some(key)).await,
                    ))
                },
                |app, (val, image)| {
                    if let Some(sess) = app.session.as_mut()
                        && let Some(url) = val.get("avatar_url").and_then(|v| v.as_str())
                    {
                        sess.user.avatar_url = Some(url.to_string());
                    }
                    if let Some(img) = image {
                        if let Some(old) = app.my_avatar_image.replace(img) {
                            old.retire(&mut app.retired_images);
                        }
                    } else {
                        app.load_my_avatar();
                    }
                },
            );
        });
    }

    pub(crate) fn open_or_create_dm(&mut self, peer_user_id: Uuid) {
        let Some(client) = self.client.clone() else {
            return;
        };
        self.navigation += 1;
        let nav = self.navigation;
        self.background(async move {
            let result = client.create_direct_chat(peer_user_id).await;
            move |app: &mut Self| {
                if app.navigation != nav {
                    return;
                }
                match result {
                    Ok(chat) => {
                        let id = chat.id;
                        if !app.chats.iter().any(|c| c.id == id) {
                            app.lists.touch(id);
                            app.chats.insert(0, chat);
                            app.refresh_chat_list();
                        }
                        app.select_chat(id);
                    }
                    Err(e) => {
                        app.error_banner = Some(
                            app.i18n
                                .t_fmt(58, &[("code", e.code), ("message", &e.message)]),
                        );
                    }
                }
            }
        });
    }

    pub(crate) fn create_new_group(&mut self) {
        let Some(client) = self.client.clone() else {
            return;
        };
        let name = self.new_group_name.trim().to_string();
        if name.is_empty() {
            return;
        }
        let members = self.fold.new_group_members.clone();
        let bots = self.fold.new_group_bots.clone();
        let private = self.fold.new_group_private;
        let mode = self.new_group_mode.clone();
        let nav = self.navigation;
        self.request(
            ("create-group", Uuid::nil()),
            async move {
                let chat = client
                    .create_group(&name, &mode, &members, &bots, private)
                    .await?;
                Ok((chat, name, mode, members, bots))
            },
            move |app, (chat, name, mode, members, bots)| {
                let id = chat.id;
                app.lists.touch(id);
                if !app.chats.iter().any(|c| c.id == id) {
                    app.chats.insert(0, chat);
                }
                if app.navigation == nav
                    && app.new_group_name.trim() == name
                    && app.new_group_mode == mode
                    && app.fold.new_group_members == members
                    && app.fold.new_group_bots == bots
                    && app.fold.new_group_private == private
                {
                    app.new_group_name.clear();
                    app.fold.new_group_members.clear();
                    app.fold.new_group_bots.clear();
                    app.fold.group_member_search.clear();
                    app.fold.new_group_private = true;
                    app.select_chat(id);
                }
                app.refresh_workspace();
            },
        );
    }

    pub(crate) fn add_member_to_selected_group(&mut self, user_id: Uuid) {
        let (Some(client), Some(chat_id)) = (self.client.clone(), self.selected_chat_id) else {
            return;
        };
        self.request(
            ("add_member", user_id),
            async move { client.add_member(chat_id, user_id).await },
            |app, _| app.refresh_workspace(),
        );
    }

    pub(crate) fn add_bot_to_selected_group(&mut self, bot_id: Uuid) {
        let (Some(client), Some(chat_id)) = (self.client.clone(), self.selected_chat_id) else {
            return;
        };
        self.request(
            ("add_bot", bot_id),
            async move { client.add_bot(chat_id, bot_id).await },
            |app, _| app.refresh_workspace(),
        );
    }

    pub(crate) fn propose_group_name_vote(&mut self) {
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
        self.request(
            ("name-vote", chat_id),
            async move {
                match open_name_vote {
                    Some(vid) => client.add_vote_name_option(vid, &name).await,
                    None => client.create_name_vote(chat_id, &name).await,
                }?;
                Ok(name)
            },
            move |app, name| {
                if app.selected_chat_id == Some(chat_id) {
                    if app.vote_name_draft.trim() == name {
                        app.vote_name_draft.clear();
                    }
                    app.refresh_selected_chat();
                }
            },
        );
    }

    pub(crate) fn cast_vote_binary(&mut self, vote_id: Uuid, approve: bool) {
        let Some(client) = self.client.clone() else {
            return;
        };
        self.request(
            ("cast_binary_vote", vote_id),
            async move { client.cast_binary_vote(vote_id, approve).await },
            |app, _| app.refresh_workspace(),
        );
    }

    pub(crate) fn cast_vote_option(&mut self, vote_id: Uuid, option_id: Uuid) {
        let Some(client) = self.client.clone() else {
            return;
        };
        self.request(
            ("cast_option_vote", vote_id),
            async move { client.cast_option_vote(vote_id, option_id).await },
            |app, _| app.refresh_workspace(),
        );
    }

    pub(crate) fn trigger_leave_group(&mut self, action: Option<&str>, successor: Option<Uuid>) {
        let (Some(client), Some(chat_id)) = (self.client.clone(), self.selected_chat_id) else {
            return;
        };
        let action = action.map(str::to_owned);
        self.request(
            ("remove-chat", chat_id),
            async move {
                client
                    .leave_group(chat_id, action.as_deref(), successor)
                    .await
            },
            move |app, _| {
                app.forget_chat(chat_id);
                app.chats.retain(|c| c.id != chat_id);
                app.refresh_workspace();
            },
        );
    }

    pub(crate) fn bot_key_pending(&self) -> bool {
        self.pending_actions
            .iter()
            .any(|(name, _)| matches!(*name, "rotate-bot" | "create-bot"))
    }

    pub(crate) fn show_modal(&mut self, modal: ActiveModal) {
        if self.bot_key_pending() {
            return;
        }
        self.modal_generation += 1;
        self.active_field = ActiveField::None;
        self.modal_motion.open();
        self.active_modal = Some(modal);
    }

    pub(crate) fn close_modal(&mut self) {
        if self.bot_key_pending() {
            return;
        }
        self.modal_generation += 1;
        if self.active_modal.is_some() {
            self.modal_motion.close();
        }
    }

    fn finish_modal(&mut self) {
        if self.bot_key_pending() {
            return;
        }
        self.modal_generation += 1;
        self.modal_motion = Default::default();
        self.confirm_motion = Default::default();
        self.confirm_accepted = false;
        self.menus.devices.close();
        self.hardware.hold = None;

        if matches!(
            self.active_field,
            ActiveField::Number(_)
                | ActiveField::BotEditName
                | ActiveField::BotEditUsername
                | ActiveField::BotUsername
                | ActiveField::BotName
                | ActiveField::ProfileDisplayName
                | ActiveField::ProfileUsername
                | ActiveField::GroupName
                | ActiveField::VoteNameDraft
        ) {
            self.active_field = ActiveField::None;
        }
        self.active_modal = None;
        self.menus.settings.close();
        self.menus.audio.close();
        self.menus.sharing.close();
        self.color_picker_target = None;
        self.dragging_color = None;
        self.editing_inline = None;
        self.inline_info_open = false;
        self.avatar_hovered = false;
        self.pending_confirm = None;
        self.show_owner_leave_prompt = false;
        self.last_created_bot_token = None;
        self.last_created_bot_webhook = None;
        self.bot_profile_token_notice = None;
        self.new_bot_avatar_path = None;
        if let Some(old) = self.new_bot_avatar_preview.take() {
            old.retire(&mut self.retired_images);
        }
    }

    pub(crate) fn open_create_bot_modal(&mut self) {
        if self.bot_key_pending() {
            return;
        }
        self.menus.create.close();
        self.menus.settings.close();
        self.last_created_bot_token = None;
        self.last_created_bot_webhook = None;
        self.new_bot_name.clear();
        self.bot_pulse = None;
        self.new_bot_username.clear();
        self.new_bot_avatar_path = None;
        if let Some(old) = self.new_bot_avatar_preview.take() {
            old.retire(&mut self.retired_images);
        }
        self.show_modal(ActiveModal::Bots);
        self.select_field_end(ActiveField::BotName);
    }

    pub(crate) fn pick_new_bot_avatar(&mut self) {
        self.pick_avatar(|app, path| {
            let generation = app.modal_generation;
            app.new_bot_avatar_path = Some(path.clone());
            app.background(async move {
                let image = prepare_avatar(tokio::fs::read(&path).await.ok(), None).await;
                move |app: &mut Self| {
                    if app.modal_generation != generation
                        || app.new_bot_avatar_path.as_ref() != Some(&path)
                    {
                        return;
                    }
                    if let Some(old) = app.new_bot_avatar_preview.take() {
                        old.retire(&mut app.retired_images);
                    }
                    if image.is_none() {
                        app.new_bot_avatar_path = None;
                        app.error_banner = Some(format!("[SEIKA-DESK-5008] {}", app.i18n.t(300)));
                    }
                    app.new_bot_avatar_preview = image;
                }
            });
        });
    }

    pub(crate) fn load_missing_bot_avatars(&mut self) {
        let Some(client) = self.client.clone() else {
            return;
        };
        let mut to_fetch: Vec<Uuid> = Vec::new();
        for c in &self.chats {
            for b in &c.bots {
                if b.avatar_url.is_some()
                    && !self.bot_avatars.contains_key(&b.bot_id)
                    && !to_fetch.contains(&b.bot_id)
                {
                    to_fetch.push(b.bot_id);
                }
            }
        }
        for b in &self.bots {
            if b.avatar_url.is_some()
                && !self.bot_avatars.contains_key(&b.id)
                && !to_fetch.contains(&b.id)
            {
                to_fetch.push(b.id);
            }
        }
        if let Some(b) = &self.profile_bot
            && b.avatar_url.is_some()
            && !self.bot_avatars.contains_key(&b.id)
            && !to_fetch.contains(&b.id)
        {
            to_fetch.push(b.id);
        }
        for bid in to_fetch {
            let client = client.clone();
            let cache_key = format!("{}/bot-{bid}", self.cache_scope());
            self.background(async move {
                let bytes = crate::cache::read_fresh(
                    "avatars",
                    &cache_key,
                    crate::cache::AVATAR_MAX_BYTES,
                    crate::cache::AVATAR_TTL,
                );
                let bytes = if bytes.is_some() {
                    bytes
                } else {
                    match client.fetch_bot_avatar(bid).await {
                        Ok(fresh) => {
                            crate::cache::write("avatars", &cache_key, &fresh);
                            Some(fresh)
                        }
                        Err(_) => crate::cache::read(
                            "avatars",
                            &cache_key,
                            crate::cache::AVATAR_MAX_BYTES,
                        ),
                    }
                };
                let image = prepare_avatar(bytes, None).await;
                move |app: &mut Self| {
                    if let Some(img) = image {
                        app.bot_avatars.insert(bid, img);
                    }
                }
            });
        }
    }

    pub(crate) fn open_bot_profile(&mut self, bot_id: Uuid) {
        if self.bot_key_pending() {
            return;
        }
        let Some(client) = self.client.clone() else {
            return;
        };
        self.menus.create.close();
        self.menus.settings.close();
        self.editing_inline = None;
        self.inline_info_open = false;
        self.avatar_hovered = false;
        self.pending_confirm = None;
        self.bot_profile_token_notice = None;
        self.error_banner = None;

        self.navigation += 1;
        let nav = self.navigation;
        let modal = self.active_modal;
        let cached = self.bots.iter().find(|b| b.id == bot_id).cloned();
        self.background(async move {
            let info = client.get_bot(bot_id).await;
            move |app: &mut Self| {
                if app.navigation != nav || app.active_modal != modal || app.bot_key_pending() {
                    return;
                }
                let bot = match info {
                    Ok(bot) => bot,
                    Err(e) => {
                        if let Some(bot) = cached {
                            bot
                        } else {
                            app.error_banner = Some(e.to_string());
                            return;
                        }
                    }
                };
                app.bot_edit_name = bot.name.clone();
                app.bot_edit_username = bot.username.clone();
                app.profile_bot = Some(bot);
                app.show_modal(ActiveModal::BotProfile);
                app.load_missing_bot_avatars();
            }
        });
    }

    pub(crate) fn upload_profile_bot_avatar(&mut self) {
        let (Some(client), Some(bot)) = (self.client.clone(), self.profile_bot.clone()) else {
            return;
        };
        self.pick_avatar(move |app, path| {
            if app.profile_bot.as_ref().map(|b| b.id) != Some(bot.id) {
                return;
            }
            let key = format!("{}/bot-{}", app.cache_scope(), bot.id);
            app.request(
                ("avatar", bot.id),
                async move {
                    let val = client.upload_bot_avatar(bot.id, &path).await?;
                    Ok((
                        val,
                        prepare_avatar(tokio::fs::read(path).await.ok(), Some(key)).await,
                    ))
                },
                move |app, (val, image)| {
                    if let Some(pb) = app.profile_bot.as_mut().filter(|b| b.id == bot.id)
                        && let Some(url) = val.get("avatar_url").and_then(|v| v.as_str())
                    {
                        pb.avatar_url = Some(url.to_string());
                    }
                    if let Some(img) = image
                        && let Some(old) = app.bot_avatars.insert(bot.id, img)
                    {
                        old.retire(&mut app.retired_images);
                    }
                    app.refresh_workspace();
                },
            );
        });
    }

    pub(crate) fn reroll_profile_bot_token(&mut self) {
        if self.active_modal != Some(ActiveModal::BotProfile)
            || self.modal_motion.closing()
            || self.bot_key_pending()
        {
            return;
        }
        self.navigation += 1;
        let (Some(client), Some(bot)) = (self.client.clone(), self.profile_bot.clone()) else {
            return;
        };
        if self.pending_actions.contains(&("delete-bot", bot.id)) {
            return;
        }
        self.request(
            ("rotate-bot", bot.id),
            async move { client.reroll_bot_token(bot.id).await },
            move |app, val| {
                if let Some(tok) = val.get("api_token").and_then(|v| v.as_str())
                    && let Some(pb) = app.profile_bot.as_mut().filter(|b| b.id == bot.id)
                {
                    pb.token_prefix = val
                        .get("token_prefix")
                        .and_then(|v| v.as_str())
                        .map(ToString::to_string)
                        .unwrap_or_else(|| tok.chars().take(11).collect());
                    if app.active_modal == Some(ActiveModal::BotProfile) {
                        app.bot_profile_token_notice = Some(tok.to_string());
                    }
                }
                app.refresh_workspace();
            },
        );
    }

    pub(crate) fn delete_profile_bot(&mut self) {
        if self.bot_key_pending() {
            return;
        }
        let (Some(client), Some(bot)) = (self.client.clone(), self.profile_bot.clone()) else {
            return;
        };
        self.request(
            ("delete-bot", bot.id),
            async move { client.delete_bot(bot.id).await },
            move |app, _| {
                crate::cache::remove("avatars", &format!("{}/bot-{}", app.cache_scope(), bot.id));
                if let Some(old) = app.bot_avatars.remove(&bot.id) {
                    old.retire(&mut app.retired_images);
                }
                if app.profile_bot.as_ref().is_some_and(|b| b.id == bot.id) {
                    app.profile_bot = None;
                    if app.active_modal == Some(ActiveModal::BotProfile) {
                        app.close_modal();
                    }
                }
                app.refresh_workspace();
            },
        );
    }

    pub(crate) fn create_new_bot(&mut self) {
        if self.bot_key_pending() {
            return;
        }
        let Some(client) = self.client.clone() else {
            return;
        };
        self.last_created_bot_token = None;
        self.last_created_bot_webhook = None;
        let username = self.new_bot_username.trim().to_string();
        let name = self.new_bot_name.trim().to_string();
        self.bot_pulse = None;
        if username.is_empty() || name.is_empty() {
            self.error_banner = None;
            self.bot_pulse = Some(Instant::now());
            return;
        }
        let private = self.fold.new_bot_private;
        let scope = self.cache_scope();
        let path = self.new_bot_avatar_path.clone();
        self.request(
            ("create-bot", Uuid::nil()),
            async move {
                let mut bot = client.create_bot(&username, &name, private).await?;
                let mut upload_error = None;
                if let Some(p) = &path {
                    match client.upload_bot_avatar(bot.id, p).await {
                        Ok(_) => {
                            bot.avatar_url = Some(format!("/api/v1/bots/{}/avatar", bot.id));
                            if let Ok(bytes) = tokio::fs::read(p).await {
                                crate::cache::write(
                                    "avatars",
                                    &format!("{scope}/bot-{}", bot.id),
                                    &bytes,
                                );
                            }
                        }
                        Err(e) => upload_error = Some(e),
                    }
                }
                Ok((bot, username, name, path, upload_error))
            },
            |app, (mut bot, username, name, path, upload_error)| {
                app.last_created_bot_token = bot.api_token.take();
                app.last_created_bot_webhook =
                    Some(format!("{}{}", app.config.server_url, bot.webhook_path));
                if app.new_bot_name.trim() == name
                    && app.new_bot_username.trim() == username
                    && app.new_bot_avatar_path == path
                {
                    app.new_bot_avatar_path = None;
                    if let Some(preview) = app.new_bot_avatar_preview.take() {
                        if upload_error.is_some() {
                            preview.retire(&mut app.retired_images);
                        } else if let Some(old) = app.bot_avatars.insert(bot.id, preview) {
                            old.retire(&mut app.retired_images);
                        }
                    }
                    app.bot_pulse = None;
                    app.new_bot_username.clear();
                    app.new_bot_name.clear();
                }
                if let Some(e) = upload_error {
                    app.error_banner = Some(e.to_string());
                }
                app.bots.retain(|b| b.id != bot.id);
                app.bots.insert(0, bot);
                app.refresh_workspace();
            },
        );
    }

    fn load_group_faces(&mut self) {
        if let Some(chat) = self.active_call.as_ref().and_then(|call| {
            self.chats
                .iter()
                .find(|c| c.id == call.chat_id && c.kind == "group")
        }) {
            self.load_faces(
                chat.members
                    .iter()
                    .filter(|m| m.avatar_url.is_some())
                    .map(|m| m.user_id)
                    .collect(),
            );
        }
    }

    pub(crate) fn absent_members<'a>(
        &self,
        chat: &'a ChatSummary,
    ) -> Vec<&'a seika_core::models::ChatMember> {
        let me = self.session.as_ref().map(|s| s.user.id);
        chat.members
            .iter()
            .filter(|m| {
                Some(m.user_id) != me
                    && !self
                        .call_snapshot
                        .participants
                        .iter()
                        .any(|p| p.identity == m.user_id.to_string())
            })
            .collect()
    }
    fn tick_call_ui(&mut self) -> bool {
        if let Some(rx) = &mut self.phone.ended {
            match rx.try_recv() {
                Ok(true) => {
                    self.leave_active_call();
                    self.refresh_workspace();
                    return true;
                }
                Err(TryRecvError::Empty) => {}
                _ => self.phone.ended = None,
            }
        }
        let Some(call) = self.active_call.as_ref() else {
            return false;
        };
        let now = Instant::now();
        let initial = call.started_at.is_some_and(|start| {
            chrono::Utc::now()
                .signed_duration_since(start)
                .num_seconds()
                < 300
        });
        let mut dirty = self.phone.first_minutes != initial;
        self.phone.first_minutes = initial;
        self.phone.answered |= !self.call_snapshot.participants.is_empty();
        let before = self.phone.rings.len();
        self.phone.rings.retain(|_, t| t.elapsed().as_secs() < 10);
        dirty |= before != self.phone.rings.len();
        if self.phone.absent
            && self
                .chats
                .iter()
                .find(|c| c.id == call.chat_id)
                .is_none_or(|c| self.absent_members(c).is_empty())
        {
            self.phone.absent = false;
            dirty = true;
        }
        if self.phone.ended.is_none()
            && self.phone.ping.is_none_or(|p| p.elapsed().as_secs() >= 25)
            && let (Some(client), Some(conn)) = (self.client.clone(), self.phone.connection)
        {
            self.phone.ping = Some(now);
            let chat = call.chat_id;
            let (tx, rx) = oneshot::channel();
            self.phone.ended = Some(rx);
            self.rt.spawn(async move {
                let ended = client
                    .connected(chat, conn)
                    .await
                    .is_err_and(|e| e.code == "SEIKA-SRV-5004");
                let _ = tx.send(ended);
            });
        }
        self.phone.requests.retain_mut(|rx| match rx.try_recv() {
            Err(TryRecvError::Empty) => true,
            Ok(true) => false,
            _ => {
                self.error_banner = Some(format!("[SEIKA-DESK-4008] {}", self.i18n.t(255)));
                dirty = true;
                false
            }
        });
        dirty
    }

    pub(crate) fn ring_again(&mut self, user: Uuid) {
        if self.phone.rings.contains_key(&user) {
            return;
        }
        if let (Some(client), Some(call)) = (self.client.clone(), self.active_call.as_ref()) {
            let (chat, id) = (call.chat_id, call.call_id);
            self.phone.rings.insert(user, Instant::now());
            let (tx, rx) = oneshot::channel();
            self.phone.requests.push(rx);
            sound_cues::play(Cue::Call);
            self.rt.spawn(async move {
                let _ = tx.send(client.ring(chat, id, user).await.is_ok());
            });
        }
    }

    pub(crate) fn is_connecting_call(&self) -> bool {
        self.pending_call_rx.is_some()
    }

    pub(crate) fn join_call(&mut self, expected: Option<Uuid>) {
        if self.pending_call_rx.is_some() {
            return;
        }
        let (Some(client), Some(chat_id)) = (self.client.clone(), self.selected_chat_id) else {
            return;
        };
        self.error_banner = None;
        self.ringtone = None;
        self.incoming_call = None;
        self.missed_calls.remove(&chat_id);
        self.sync_taskbar_badge();
        if self.live_session.is_some() {
            self.leave_active_call();
        }
        let audio = self.audio.clone();
        let preset = self.screen_preset;
        let (mut tx, rx) = oneshot::channel();
        let connection = Uuid::now_v7();
        self.phone = CallUi {
            pending: Some(chat_id),
            expected,
            connection: Some(connection),
            ..Default::default()
        };
        self.pending_call_rx = Some(rx);
        sound_cues::play(Cue::Call);
        self.rt.spawn(async move {
            let mut retry_call = expected;
            let timeout = ("SEIKA-DESK-4001", 256);
            let disconnected = ("SEIKA-DESK-4010", 282);
            let ended = ("SEIKA-SRV-5004", 405);
            let result = async {
                let call = client
                    .start_or_join_call(chat_id, connection, expected)
                    .await
                    .map_err(|e| if e.code == ended.0 { ended } else { ("SEIKA-DESK-4001", 280) })?;
                retry_call = Some(call.call_id);
                let deadline = tokio::time::Instant::now() + Duration::from_secs(25);
                let connect = LiveCallSession::connect(
                    &call.livekit_url,
                    &call.livekit_token,
                    &call.e2ee_key_b64,
                    &call.room_name,
                    audio,
                    preset,
                );
                let mut session = tokio::select! {
                    biased;
                    _ = tx.closed() => return Err(disconnected),
                    result = tokio::time::timeout_at(deadline, connect) => result
                        .map_err(|_| timeout)?
                        .map_err(|err| match err {
                            CallConnectError::InvalidKey => ("SEIKA-DESK-4012", 404),
                            CallConnectError::Connection => ("SEIKA-DESK-4001", 280),
                            CallConnectError::Audio => ("SEIKA-DESK-4004", 277),
                        })?,
                };
                // Keep ownership of the room and playout while publishing the microphone.
                let setup = tokio::select! {
                    biased;
                    _ = tx.closed() => Err(disconnected),
                    result = async {
                        let mic_failed = tokio::time::timeout_at(deadline, session.switch_audio(true))
                            .await.map_err(|_| timeout)?.is_err();
                        if !session.snapshot().connected {
                            return Err(disconnected);
                        }
                        client.connected(chat_id, connection).await
                            .map_err(|e| if e.code == ended.0 { ended } else { ("SEIKA-DESK-4011", 403) })?;
                        Ok(mic_failed)
                    } => result,
                };
                let mic_failed = match setup {
                    Ok(failed) if session.snapshot().connected => failed,
                    other => {
                        session.disconnect().await;
                        return Err(other.err().unwrap_or(disconnected));
                    }
                };
                Ok(CallConnectResult::Connected {
                    call: Box::new(call),
                    session: Box::new(session),
                    mic_failed,
                })
            }
            .await;
            match result {
                Ok(call) => {
                    if let Err(CallConnectResult::Connected { session, .. }) = tx.send(call) {
                        session.disconnect().await;
                        let _ = client.leave_call(chat_id, connection).await;
                    }
                }
                Err((code, message)) => {
                    let _ = tx.send(CallConnectResult::Err {
                        code,
                        message,
                        expected: retry_call,
                    });
                    let _ = client.leave_call(chat_id, connection).await;
                }
            }
        });
    }

    pub(crate) fn leave_active_call(&mut self) {
        self.disconnect_call(true);
    }

    fn disconnect_call(&mut self, play_sound: bool) -> Vec<tokio::task::JoinHandle<()>> {
        let mut tasks = Vec::new();
        self.menus.devices.close();
        self.hardware.hold = None;
        if play_sound && (self.active_call.is_some() || self.phone.pending.is_some()) {
            sound_cues::play(Cue::Hangup);
        }
        let connection = self.phone.connection;
        let chat = self
            .active_call
            .take()
            .map(|c| c.chat_id)
            .or(self.phone.pending);
        if self.phone.voice_before_mute.is_some() {
            self.audio.call_volume_percent = self.config.call_volume;
        }
        self.phone = Default::default();
        self.stop_hold = None;
        self.rendered_tiles.clear();
        self.stop_result = None;
        self.previous_screens.clear();
        self.stream_volumes = Default::default();
        self.slider_bounds
            .borrow_mut()
            .retain(|kind, _| !matches!(kind, SliderKind::StreamVolume(_)));
        if let Some(mut pending) = self.pending_call_rx.take() {
            pending.close();
            if let Ok(CallConnectResult::Connected { session, .. }) = pending.try_recv() {
                tasks.push(self.rt.spawn(session.disconnect()));
            }
        }
        self.hardware.camera_rx = None;
        self.cancel_audio_switch();
        if let Some(set_mic) = self.mic_control.take() {
            set_mic(false);
        }
        self.pending_sources_rx = None;
        self.pending_screen_rx = None;
        self.call_snapshot_shared = None;
        self.call_frames_shared = None;
        self.solo_call_since = None;
        self.menus.call.close();
        self.call_fullscreen = false;
        self.pip_close_req.store(true, Ordering::Relaxed);
        self.pip_close_req = Arc::new(AtomicBool::new(false));
        self.pip_open = Arc::new(AtomicBool::new(false));
        if let Some(session_arc) = self.live_session.take() {
            tasks.push(self.rt.spawn(async move {
                let mut guard = session_arc.lock().await;
                if let Some(session) = guard.take() {
                    session.disconnect().await;
                }
            }));
        }
        for (_, tile) in self.video_tiles.drain() {
            self.retired_images.push(tile.image);
        }
        self.call_snapshot = CallSnapshot::default();
        if self.active_modal == Some(ActiveModal::ScreenShare) {
            self.close_modal();
        }
        if let (Some(client), Some(chat), Some(connection)) =
            (self.client.clone(), chat, connection)
        {
            tasks.push(self.rt.spawn(async move {
                let _ = client.leave_call(chat, connection).await;
            }));
        }
        tasks
    }

    pub(crate) fn toggle_mic(&mut self) {
        if let Some(set_mic) = &self.mic_control {
            let next = !self.call_snapshot.mic_enabled;
            set_mic(next);
            self.call_snapshot.mic_enabled = next;
            sound_cues::play(if next { Cue::Unmute } else { Cue::Mute });
        }
    }

    pub(crate) fn toggle_cam(&mut self) {
        if let Some(session_arc) = self.live_session.clone() {
            let next = !self.call_snapshot.cam_enabled;
            let (tx, rx) = oneshot::channel();
            self.hardware.camera_rx = Some(rx);
            self.rt.spawn(async move {
                let mut guard = session_arc.lock().await;
                let res = if let Some(session) = guard.as_mut() {
                    session.set_cam_enabled(next).await
                } else {
                    Ok(())
                };
                let _ = tx.send(res);
            });
        }
    }

    pub(crate) fn is_wayland_session(&self) -> bool {
        detect_display_backend() == DisplayBackend::Wayland
    }

    pub(crate) fn open_screen_share_modal(&mut self) {
        self.menus.create.close();
        self.menus.audio.close();
        self.menus.call.close();
        self.menus.sharing.close();
        self.show_modal(ActiveModal::ScreenShare);
        self.refresh_screen_share_sources();
    }

    pub(crate) fn set_screen_share_mode(&mut self, mode: ScreenShareMode) {
        if self.screen_share_mode != mode {
            self.screen_share_mode = mode;
            self.menus.audio.close();
            self.refresh_screen_share_sources();
        }
    }

    pub(crate) fn refresh_screen_share_sources(&mut self) {
        let mode = self.screen_share_mode;
        self.selected_screen_source_id = None;
        self.screen_sources.clear();
        self.audio_apps.clear();
        self.screen_audio_target = ScreenAudioTarget::Auto;
        let (tx, rx) = oneshot::channel();
        self.pending_sources_rx = Some(rx);
        self.rt.spawn_blocking(move || {
            let sources = list_capture_sources(mode);
            let apps = list_audio_apps();
            let _ = tx.send((sources, apps));
        });
    }

    pub(crate) fn can_start_screen_share(&self) -> bool {
        self.pending_screen_rx.is_none()
            && (self.is_wayland_session()
                || (self.pending_sources_rx.is_none()
                    && self.screen_sources.iter().any(|source| {
                        source.mode == self.screen_share_mode
                            && Some(source.id) == self.selected_screen_source_id
                    })))
    }

    pub(crate) fn confirm_start_screen_share(&mut self) {
        if !self.can_start_screen_share() {
            return;
        }
        let Some(session_arc) = self.live_session.clone() else {
            return;
        };
        let selected_source = self
            .selected_screen_source_id
            .and_then(|id| self.screen_sources.iter().find(|s| s.id == id))
            .cloned();
        let req = ScreenShareRequest {
            mode: self.screen_share_mode,
            source_id: selected_source.as_ref().map(|s| s.id),
            source_title: selected_source.as_ref().map(|s| s.title.clone()),
            source_pid: selected_source.as_ref().and_then(|s| s.pid),
            preset: self.screen_preset,
            target_fps: self.screen_fps,
            capture_audio: self.screen_share_audio,
            audio_target: if self.screen_share_mode == ScreenShareMode::Screen {
                ScreenAudioTarget::System
            } else {
                self.screen_audio_target.clone()
            },
        };
        self.close_modal();
        let (mut tx, rx) = oneshot::channel();
        self.pending_screen_rx = Some(rx);
        self.rt.spawn(async move {
            // The system picker may stay open indefinitely. Keep the call accessible.
            let prepared = tokio::select! {
                biased;
                _ = tx.closed() => return,
                result = req.prepare() => match result {
                    Ok(prepared) => prepared,
                    Err(e) => {
                        let _ = tx.send(Err(e));
                        return;
                    }
                },
            };
            let mut guard = session_arc.lock().await;
            if tx.is_closed() {
                return;
            }
            let res = if let Some(session) = guard.as_mut() {
                session.start_screen_sharing(prepared, tx.closed()).await
            } else {
                Err("Call session ended".to_string())
            };
            let _ = tx.send(res);
        });
    }

    pub(crate) fn stop_screen_sharing_now(&mut self) {
        self.pending_screen_rx = None;
        if let Some(session_arc) = self.live_session.clone() {
            self.menus.call.close();
            self.rt.spawn(async move {
                let mut guard = session_arc.lock().await;
                if let Some(session) = guard.as_mut() {
                    session.stop_screen_sharing().await;
                }
            });
        }
    }

    pub(crate) fn toggle_screen_share(&mut self) {
        if self.live_session.is_none() {
            return;
        }
        if self.call_snapshot.screen_sharing || self.pending_screen_rx.is_some() {
            self.stop_screen_sharing_now();
        } else {
            self.open_screen_share_modal();
        }
    }

    pub(crate) fn sign_out(&mut self) {
        if self.bot_key_pending() {
            return;
        }
        if self.save_before_switch() {
            self.detach(true);
        }
    }
    fn detach(&mut self, revoke: bool) {
        if revoke && let Some(session) = &self.session {
            self.config.file_button_grants.retain(|grant| {
                grant.user != session.user.id || grant.server != self.config.server_url
            });
        }
        self.chat.pending.clear();
        self.background_jobs.clear();
        self.pending_actions.clear();
        self.history_cancel = None;
        self.lists = ListSync::default();
        let refreshing = self.refreshing.take();
        self.leave_active_call();
        self.pending_auth_rx = None;
        if revoke
            && let (Some(client), Some(rtok)) =
                (self.client.clone(), self.config.refresh_token.clone())
        {
            let (tx, rx) = oneshot::channel();
            self.pending_sign_out.push(rx);
            let expected = self.session.as_ref().map(|session| session.user.id);
            self.rt.spawn(async move {
                // A concurrent renewal may have already invalidated the previous token.
                let mut rtok = rtok;
                let mut certain = true;
                if let Some(pending) = refreshing {
                    match pending.await {
                        Ok(Ok(session)) if Some(session.user.id) == expected => {
                            rtok = session.refresh_token
                        }
                        _ => certain = false,
                    }
                }
                let _ = tx.send(client.logout(&rtok).await.is_ok() && certain);
            });
        }
        self.dismiss_settings();
        let running = self.fold.anim_loop_running;
        self.fold = motion::FoldUi::default();
        self.menus = Default::default();
        self.fold.anim_loop_running = running;
        self.session = None;
        self.renewal = accounts::Renewal::default();
        self.challenge = None;
        self.finish_modal();
        self.menus.create.close();
        self.search_open = false;
        self.dragging_slider = None;
        self.sidebar_drag = None;
        self.resizing_call_stage = false;
        self.menus.call.close();
        self.ringtone = None;
        self.incoming_call = None;
        self.missed_calls.clear();
        self.profile_bot = None;
        self.profile_name_draft.clear();
        self.profile_username_draft.clear();
        self.call_fullscreen = false;
        self.auth_step = AuthStep::Choose;
        self.password_visible = false;
        self.active_field = ActiveField::None;
        if let Some(old) = self.totp_qr_image.take() {
            self.retired_images.push(old);
        }
        if let Some(old) = self.my_avatar_image.take() {
            old.retire(&mut self.retired_images);
        }
        for (_, old) in self.bot_avatars.drain() {
            old.retire(&mut self.retired_images);
        }
        self.ws_rx = None;
        for (_, old) in self
            .activity
            .avatars
            .drain()
            .chain(self.activity.group_avatars.drain())
        {
            old.retire(&mut self.retired_images);
        }
        self.activity = Default::default();
        self.close_photo();
        self.chat = Default::default();
        self.message_draft.clear();
        self.selected_chat_id = None;
        self.chats.clear();
        self.rich = Default::default();
        self.previews.clear(&mut self.retired_images);
        self.messages.clear();
        self.votes.clear();
        self.bots.clear();
        self.users.clear();
        self.config.refresh_token = None;
        self.config.active_user = None;
        self.client = None;
        self.chat_search.clear();
        self.downloads.clear();
        self.pending_call_rx = None;
        self.password_input.clear();
        self.totp_input.clear();
        self.error_banner = None;
        if revoke {
            self.persist_session();
        }
        self.sync_taskbar_badge();
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn render_input_box(
        &self,
        id: &'static str,
        label: String,
        value: &str,
        masked: bool,
        field: ActiveField,
        pal: Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        self.render_input_box_validated(id, label, None, value, masked, field, pal, cx)
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn render_input_box_validated(
        &self,
        id: &'static str,
        label: String,
        inline_error: Option<&str>,
        value: &str,
        masked: bool,
        field: ActiveField,
        pal: Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let mut label_row = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .child(
                div()
                    .text_size(px(pal.metrics.get(Metric::Field)))
                    .text_color(pal.muted)
                    .child(label),
            );
        if let Some(err) = inline_error {
            label_row = label_row.child(
                div()
                    .text_size(px(pal.metrics.get(Metric::Hint)))
                    .text_color(pal.danger)
                    .child(err.to_string()),
            );
        }
        div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(label_row)
            .child(self.render_compact_input(id, "", value, masked, field, pal, cx))
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn render_compact_input(
        &self,
        id: &'static str,
        placeholder: &str,
        value: &str,
        masked: bool,
        field: ActiveField,
        pal: Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        self.render_compact_input_styled(id, placeholder, value, masked, field, false, pal, cx)
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn render_borderless_input(
        &self,
        id: &'static str,
        placeholder: &str,
        value: &str,
        field: ActiveField,
        pal: Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        self.render_compact_input_styled(id, placeholder, value, false, field, true, pal, cx)
    }

    #[allow(clippy::too_many_arguments)]
    fn render_compact_input_styled(
        &self,
        id: &'static str,
        placeholder: &str,
        value: &str,
        masked: bool,
        field: ActiveField,
        borderless: bool,
        pal: Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let active = self.active_field == field;
        let caret = active && self.blink_visible;
        let font_size = px(match field {
            ActiveField::ColorAccentHex
            | ActiveField::ColorBubbleOutHex
            | ActiveField::ColorBubbleInHex
            | ActiveField::ColorAttachmentHex => 13.,
            _ => pal.metrics.get(Metric::Input),
        });
        let line_height = px(22.).max(font_size * 1.45);
        let is_empty = value.is_empty();
        let shown: SharedString = if masked {
            "•".repeat(value.chars().count()).into()
        } else {
            value.to_string().into()
        };
        let placeholder_str: SharedString = placeholder.to_string().into();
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
        let text_color = if let ActiveField::Number(k) = field
            && !matches!(k, Metric::PipWidth | Metric::PipHeight)
            && self.metrics.get(k) as u16 != k.spec().1
        {
            pal.accent
        } else {
            pal.text
        };
        let muted_color = pal.muted;
        let accent_color = pal.accent;

        let mut box_el = div()
            .id(id)
            .w_full()
            .min_h(px(if borderless { 32. } else { 46. }))
            .px(px(if borderless { 0. } else { 14. }))
            .py(px(if borderless { 0. } else { 9. }))
            .rounded(px(14.0))
            .when(!borderless, |d| d.bg(pal.surface_alt))
            .cursor_text()
            .overflow_hidden()
            .flex()
            .items_center()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                    this.chat.clear_selection();
                    this.handle_input_mouse_down(field, ev, window, cx);
                    cx.stop_propagation();
                }),
            );

        if !borderless {
            let mut border = if active { pal.accent } else { pal.border };
            if matches!(field, ActiveField::BotName | ActiveField::BotUsername)
                && value.trim().is_empty()
                && let Some(since) = self.bot_pulse
            {
                let t = (since.elapsed().as_secs_f32() / 0.75).min(1.0);
                let amount = (t * std::f32::consts::TAU).sin().powi(2);
                border.r += (pal.danger.r - border.r) * amount;
                border.g += (pal.danger.g - border.g) * amount;
                border.b += (pal.danger.b - border.b) * amount;
            }
            box_el = box_el.border_2().border_color(border);
        }

        box_el.child(
            canvas(
                |_, _, _| {},
                move |bounds, _, window, cx| {
                    let style = window.text_style();
                    let run = TextRun {
                        len: shown.len(),
                        font: style.font(),
                        color: text_color.into(),
                        background_color: None,
                        underline: None,
                        strikethrough: None,
                    };
                    let line =
                        window
                            .text_system()
                            .shape_line(shown.clone(), font_size, &[run], None);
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
                    let text_y = bounds.origin.y + (bounds.size.height - line_height) * 0.5;
                    if is_empty && !placeholder_str.is_empty() {
                        let ph_run = TextRun {
                            len: placeholder_str.len(),
                            font: style.font(),
                            color: muted_color.into(),
                            background_color: None,
                            underline: None,
                            strikethrough: None,
                        };
                        let ph_line = window.text_system().shape_line(
                            placeholder_str.clone(),
                            font_size,
                            &[ph_run],
                            None,
                        );
                        let _ = ph_line.paint(
                            point(bounds.origin.x, text_y),
                            line_height,
                            TextAlign::Left,
                            None,
                            window,
                            cx,
                        );
                    }
                    if active && sel_start_byte < sel_end_byte {
                        let x0 = (bounds.origin.x - scroll_x + line.x_for_index(sel_start_byte))
                            .max(bounds.origin.x);
                        let x1 = (bounds.origin.x - scroll_x + line.x_for_index(sel_end_byte))
                            .min(bounds.origin.x + bounds.size.width);
                        if x1 > x0 {
                            let mut sel_bg: Hsla = accent_color.into();
                            sel_bg.a = 0.35;
                            let sel_bounds = Bounds::new(
                                point(x0, bounds.origin.y + px(1.0)),
                                size(x1 - x0, (bounds.size.height - px(2.0)).max(px(16.0))),
                            );
                            window.paint_quad(fill(sel_bounds, sel_bg));
                        }
                    }
                    let origin = point(bounds.origin.x - scroll_x, text_y);
                    let _ = line.paint(origin, line_height, TextAlign::Left, None, window, cx);
                    if caret && window.is_window_active() && !sel.has_selection() {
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
            .h(line_height),
        )
    }

    pub(crate) fn gender_picker(
        &self,
        registering: bool,
        pal: Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let selected = if registering {
            self.registration_gender
        } else {
            self.session.as_ref().and_then(|s| s.user.gender.as_deref())
        };
        let mut choices = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(8.))
            .child(self.i18n.t(324).to_owned());
        for (value, label) in [("male", 325), ("female", 326), ("other", 327)] {
            let active = selected == Some(value);
            choices = choices.child(
                div()
                    .id(value)
                    .rounded(px(9.))
                    .px(px(10.))
                    .py(px(8.))
                    .bg(if active { pal.accent } else { pal.surface_alt })
                    .text_color(if active { pal.accent_text } else { pal.text })
                    .cursor_pointer()
                    .on_click(cx.listener(move |app, _, _, cx| {
                        if registering {
                            app.registration_gender = Some(value);
                            app.set_auth_error(None);
                        } else if !active && let Some(client) = app.client.clone() {
                            app.request(
                                ("gender", Uuid::nil()),
                                async move { client.update_me(None, None, Some(value)).await },
                                |app, updated| {
                                    if let Some(session) = app.session.as_mut() {
                                        session.user.gender = updated.gender;
                                    }
                                },
                            );
                        }
                        cx.notify();
                    }))
                    .child(self.i18n.t(label).to_owned()),
            );
        }
        choices
            .text_size(px(pal.metrics.get(Metric::Setting)))
            .flex_shrink_0()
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
        if self.chat.gallery.is_some() && !self.prefs.focused {
            return;
        }
        self.reset_caret();
        if !text.is_empty() {
            self.ensure_composer_focused_for_typing();
            self.insert_text_at_cursor(text);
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
        if self.chat.gallery.is_some() && !self.prefs.focused {
            return;
        }
        self.reset_caret();
        if !new_text.is_empty() {
            self.ensure_composer_focused_for_typing();
            self.insert_text_at_cursor(new_text);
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
        self.active_field != ActiveField::None || self.can_auto_focus_composer()
    }
}

impl SeikaApp {
    pub(crate) fn any_animating(&self) -> bool {
        let moving_chat = (self.chat.restore || self.chat.animating)
            && !self.messages.is_empty()
            && !self.expanded_chat()
            && !self.blur_chat()
            && self.fold.message_search.trim().is_empty();
        self.fold.animating()
            || self.menus.animating()
            || self.prefs.popup.animating()
            || self.modal_motion.animating()
            || self.confirm_motion.animating()
            || self.photo_motion.animating()
            || self.prefs.color_motion.animating()
            || moving_chat
            || self.rich.has_pending()
            || self.bot_pulse.is_some()
    }

    fn step_animations(&mut self, cx: &mut Context<Self>) -> bool {
        let scrolling = self.fold.messages_bounce.scrolling();
        let mut dirty = self
            .fold
            .step_all(&self.messages_scroll_handle, &mut self.menus);
        if self.prefs.popup.animating() {
            if self.prefs.popup.finished_closing() {
                self.remove_settings_window(cx);
                let adding = self.prefs.adding.take();
                self.dismiss_settings();
                if let Some(form) = adding {
                    self.reset_account_form();
                    if let Some((client, session)) = form.verified {
                        self.finish_switch(client, session, form.meta);
                    }
                }
            }
            dirty = true;
        }
        if self.confirm_motion.animating() {
            if self.confirm_motion.finished_closing() {
                if std::mem::take(&mut self.confirm_accepted) {
                    self.execute_pending_confirm();
                } else {
                    self.pending_confirm = None;
                }
            }
            dirty = true;
        }
        if self.photo_motion.animating() {
            if self.photo_motion.finished_closing() {
                self.close_photo();
            }
            dirty = true;
        }
        if self.prefs.color_motion.animating() {
            if self.prefs.color_motion.finished_closing() {
                self.color_picker_target = None;
            }
            dirty = true;
        }
        if self.modal_motion.animating() {
            if self.modal_motion.finished_closing() {
                self.finish_modal();
            }
            dirty = true;
        }
        if self.rich.has_pending() && self.rich.poll() {
            dirty = true;
        }
        if self.chat.animating || self.chat.restore || scrolling {
            dirty |= self.tick_chat();
        }
        if let Some(start) = self.bot_pulse {
            dirty = true;
            if start.elapsed().as_millis() >= 750 {
                self.bot_pulse = None;
            }
        }
        dirty
    }

    pub(crate) fn ensure_anim_loop(&mut self, cx: &mut Context<Self>) {
        if self.fold.anim_loop_running || !self.any_animating() {
            return;
        }
        self.fold.anim_loop_running = true;
        self.fold.mark_anim_start();
        cx.spawn(async move |this, cx| {
            let step = Duration::from_millis(8);
            loop {
                cx.background_executor().timer(step).await;
                let keep_going = this
                    .update(cx, |app, cx| {
                        let dirty = app.step_animations(cx);
                        let still_active = app.any_animating();
                        if !still_active {
                            app.fold.anim_loop_running = false;
                        }
                        if dirty || still_active {
                            cx.notify();
                        }
                        still_active
                    })
                    .unwrap_or(false);
                if !keep_going {
                    break;
                }
            }
        })
        .detach();
    }
}

impl Render for SeikaApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.main_window_active = window.is_window_active();
        let inset = self.frame.prepare(window, cx);
        self.window_height = (window.viewport_size().height - inset * 2.).into();
        self.window_width = (window.viewport_size().width - inset * 2.)
            .max(px(0.))
            .into();
        self.sidebar_width = self.config.sidebar_for_window(self.window_width);
        self.last_system_dark = matches!(
            window.appearance(),
            gpui::WindowAppearance::Dark | gpui::WindowAppearance::VibrantDark
        );
        if self.any_animating() && !self.fold.anim_loop_running {
            self.ensure_anim_loop(cx);
        }
        if window.is_window_active() && self.chat_unobstructed() && !self.expanded_chat() {
            self.read_visible();
        }
        self.display_bounds = window.display(cx).map(|d| d.visible_bounds());
        if !(window.is_window_active() || self.prefs.focused)
            || self.active_field != ActiveField::Password
        {
            self.password_visible = false;
        }
        if !window.is_window_active() {
            self.frame.end_drag();
            if !self.phone.panel_focused {
                self.hardware.hold = None;
                self.stop_hold = None;
            }
        }
        // Keep track of images already drawn here until replaced, even after moving to PiP.
        let pip = self.pip_open.load(Ordering::Relaxed);
        self.rendered_tiles.extend(
            self.video_tiles
                .values()
                .filter(|t| !pip || !t.is_screen)
                .map(|t| t.id.clone()),
        );
        // Release GPU textures for replaced video frames to keep VRAM usage flat
        for old in self.retired_images.drain(..) {
            let _ = window.drop_image(old);
        }

        self.previews.begin_frame();
        self.surface(window, false, cx)
    }
}
impl SeikaApp {
    fn surface(
        &self,
        window: &mut Window,
        settings: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let system_dark = matches!(
            window.appearance(),
            gpui::WindowAppearance::Dark | gpui::WindowAppearance::VibrantDark
        );
        let pal = self.resolve_palette(system_dark);

        let mut pal = pal;
        pal.metrics = self.metrics;
        pal.window_radius = if settings {
            0.
        } else {
            titlebar::window_radius(window)
        };
        let body = if settings {
            self.render_modal_overlay(
                if self.prefs.adding.is_some() {
                    ActiveModal::AddAccount
                } else {
                    ActiveModal::Settings
                },
                pal,
                cx,
            )
            .into_any_element()
        } else if self.session.is_some() {
            self.render_workspace(pal, window, cx).into_any_element()
        } else {
            self.render_auth_view(pal, window, cx).into_any_element()
        };

        let view = cx.entity();
        let focus_handle = self.focus_handle.clone();
        let inset = window.client_inset().unwrap_or(px(0.));
        let drag = cx.listener(move |app, ev: &MouseMoveEvent, window, cx| {
            if app.prefs.resizing {
                if ev.pressed_button == Some(MouseButton::Left) {
                    app.resize_preferences((ev.position.x - inset).into());
                    cx.notify();
                } else {
                    app.prefs.resizing = false;
                }
                return;
            }
            if !settings && app.frame.dragging() {
                return;
            }
            if app.prefs.drag.is_some() {
                app.move_settings(ev, window, cx);
                return;
            }
            app.handle_mouse_move(ev, cx)
        });
        let release = cx.listener(|app, ev: &MouseUpEvent, _, cx| {
            app.handle_mouse_up(ev, cx);
        });

        let root = div()
            .relative()
            .size_full()
            .text_color(pal.text)
            .font(gpui::Font {
                fallbacks: Some(gpui::FontFallbacks::from_fonts(vec![
                    crate::emoji::FONT.into(),
                ])),
                ..gpui::font("Inter")
            })
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(move |this, event, _, cx| {
                if !settings && this.prefs.adding.is_some() {
                    this.focus_preferences(cx);
                    cx.stop_propagation();
                    return;
                }
                this.prefs.focused = settings;
                this.handle_key_down(event, cx);
            }))
            .child(
                canvas(
                    |_, _, _| {},
                    move |bounds, _, window, cx| {
                        // Modal cards and call popovers occlude the root hitbox during a drag.
                        window.on_mouse_event(move |ev: &MouseMoveEvent, phase, window, cx| {
                            if phase == gpui::DispatchPhase::Capture {
                                drag(ev, window, cx);
                            }
                        });
                        window.on_mouse_event(move |ev: &MouseUpEvent, phase, window, cx| {
                            if phase == gpui::DispatchPhase::Capture
                                && ev.button == MouseButton::Left
                            {
                                release(ev, window, cx);
                            }
                        });
                        window.handle_input(
                            &focus_handle,
                            ElementInputHandler::new(bounds, view),
                            cx,
                        );
                    },
                )
                .absolute()
                .size_0(),
            );
        if settings {
            root.child(body)
        } else {
            self.frame.wrap(root, body, self, pal, window)
        }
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

#[derive(Clone)]
pub(crate) struct AvatarImage {
    pub(crate) small: Arc<RenderImage>,
    pub(crate) large: Arc<RenderImage>,
}

impl AvatarImage {
    pub(crate) fn for_size(&self, logical_px: f32) -> Arc<RenderImage> {
        if logical_px > 52.0 {
            self.large.clone()
        } else {
            self.small.clone()
        }
    }

    pub(crate) fn retire(self, retired: &mut Vec<Arc<RenderImage>>) {
        retired.push(self.small);
        retired.push(self.large);
    }
}

fn render_square_avatar(img: &image::DynamicImage, max_side: u32) -> Option<Arc<RenderImage>> {
    let (src_w, src_h) = (img.width(), img.height());
    let side = src_w.min(src_h);
    if side == 0 {
        return None;
    }
    let cropped = if src_w != src_h {
        img.crop_imm((src_w - side) / 2, (src_h - side) / 2, side, side)
    } else {
        img.clone()
    };
    let resized = if side > max_side {
        cropped.resize_exact(max_side, max_side, image::imageops::FilterType::Lanczos3)
    } else {
        cropped
    };
    let rgba = resized.to_rgba8();
    let (w, h) = rgba.dimensions();
    let mut bgra = rgba.into_raw();
    for px in bgra.as_chunks_mut::<4>().0 {
        px.swap(0, 2);
    }
    let frame_img = RgbaImage::from_raw(w, h, bgra)?;
    Some(Arc::new(RenderImage::new(smallvec![Frame::new(frame_img)])))
}

async fn prepare_avatar(bytes: Option<Vec<u8>>, cache_key: Option<String>) -> Option<AvatarImage> {
    let bytes = bytes?;
    tokio::task::spawn_blocking(move || {
        let avatar = build_avatar_image(&bytes)?;
        if let Some(key) = cache_key {
            crate::cache::write("avatars", &key, &bytes);
        }
        Some(avatar)
    })
    .await
    .ok()?
}

pub(crate) fn build_avatar_image(bytes: &[u8]) -> Option<AvatarImage> {
    let img = image::load_from_memory(bytes).ok()?;
    let small = render_square_avatar(&img, 84)?;
    let large = render_square_avatar(&img, 168)?;
    Some(AvatarImage { small, large })
}

fn build_sv_picker_image(hue: f32) -> Option<Arc<RenderImage>> {
    let w = 256u32;
    let h = 180u32;
    let mut bgra = vec![0u8; (w as usize) * (h as usize) * 4];
    for y in 0..h {
        let v = 1.0 - (y as f32) / ((h - 1) as f32);
        let row = (y as usize) * (w as usize);
        for x in 0..w {
            let s = (x as f32) / ((w - 1) as f32);
            let hex = hsv_to_rgb_u32(hue, s, v);
            let idx = (row + x as usize) * 4;
            bgra[idx] = (hex & 0xff) as u8;
            bgra[idx + 1] = ((hex >> 8) & 0xff) as u8;
            bgra[idx + 2] = ((hex >> 16) & 0xff) as u8;
            bgra[idx + 3] = 255;
        }
    }
    let frame_img = RgbaImage::from_raw(w, h, bgra)?;
    Some(Arc::new(RenderImage::new(smallvec![Frame::new(frame_img)])))
}

fn build_hue_bar_image() -> Option<Arc<RenderImage>> {
    let w = 256u32;
    let h = 16u32;
    let mut bgra = vec![0u8; (w as usize) * (h as usize) * 4];
    for x in 0..w {
        let hue = (x as f32) / ((w - 1) as f32) * 359.99;
        let hex = hsv_to_rgb_u32(hue, 1.0, 1.0);
        let b = (hex & 0xff) as u8;
        let g = ((hex >> 8) & 0xff) as u8;
        let r = ((hex >> 16) & 0xff) as u8;
        for y in 0..h {
            let idx = ((y as usize) * (w as usize) + x as usize) * 4;
            bgra[idx] = b;
            bgra[idx + 1] = g;
            bgra[idx + 2] = r;
            bgra[idx + 3] = 255;
        }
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

#[cfg(test)]
mod list_tests {
    use super::*;

    #[test]
    fn only_the_failed_list_retries_and_requests_do_not_overlap() {
        let now = Instant::now();
        let mut sync = ListSync::default();
        assert!(sync.begin(List::Users));
        assert!(sync.begin(List::Chats));
        assert!(!sync.begin(List::Chats));
        assert!(!sync.finish(List::Chats, false, now));
        assert!(!sync.finish(List::Users, true, now));
        assert!(!sync.retry_due(List::Chats, now));
        let later = now + Duration::from_secs(6);
        assert!(!sync.retry_due(List::Users, later));
        assert!(sync.retry_due(List::Chats, later));
        assert!(sync.begin(List::Chats));
        assert!(!sync.retry_due(List::Chats, later));
        assert!(!sync.finish(List::Chats, true, later));
        assert!(!sync.retry_due(List::Chats, later));
    }

    #[test]
    fn an_old_snapshot_cannot_undo_new_messages_or_restore_removed_chats() {
        let row = || {
            serde_json::from_value::<ChatSummary>(serde_json::json!({
                "id": Uuid::now_v7(), "kind": "direct", "governance_mode": "owner"
            }))
            .unwrap()
        };
        let mut changed = row();
        let removed = row();
        let other = row();
        let mut stale = vec![changed.clone(), removed.clone(), other.clone()];
        let mut sync = ListSync::default();
        assert!(sync.begin(List::Chats));
        changed.unread_count = 1;
        changed.last_message_preview = Some("new".into());
        sync.touch(changed.id);
        sync.touch(removed.id);
        assert!(sync.finish(List::Chats, true, Instant::now()));
        sync.reconcile(std::slice::from_ref(&changed), &mut stale);
        assert_eq!(stale.len(), 2);
        assert_eq!(stale[0].id, other.id);
        assert_eq!(stale[1].id, changed.id);
        assert_eq!(stale[1].unread_count, 1);
        assert_eq!(stale[1].last_message_preview.as_deref(), Some("new"));
    }
}

#[cfg(test)]
mod screen_tests {
    use super::*;

    fn tile(id: &str, is_screen: bool) -> RenderedVideoTile {
        RenderedVideoTile {
            id: id.into(),
            label: String::new(),
            is_screen,
            seq: 1,
            image: Arc::new(RenderImage::new(smallvec![Frame::new(RgbaImage::new(
                1, 1
            ))])),
        }
    }

    #[test]
    fn share_opens_once_per_start_even_if_the_viewer_collapses_it() {
        let mut seen = HashSet::new();
        let mut tiles = HashMap::from([("a:camera".to_owned(), tile("a:camera", false))]);
        assert!(!new_remote_share(&mut seen, &tiles));
        tiles.insert("a:screen".into(), tile("a:screen", true));
        assert!(new_remote_share(&mut seen, &tiles));
        tiles.get_mut("a:screen").unwrap().seq += 1;
        assert!(!new_remote_share(&mut seen, &tiles));
        tiles.clear();
        assert!(!new_remote_share(&mut seen, &tiles));
        tiles.insert("a:screen".into(), tile("a:screen", true));
        assert!(new_remote_share(&mut seen, &tiles));
    }

    #[test]
    fn local_preview_never_expands_the_call_or_opens_pip_but_an_incoming_share_does() {
        let mut seen = HashSet::new();
        let mut tiles = HashMap::from([("local:screen".to_owned(), tile("local:screen", true))]);
        assert!(!new_remote_share(&mut seen, &tiles));
        tiles.get_mut("local:screen").unwrap().seq += 1;
        assert!(!new_remote_share(&mut seen, &tiles));
        tiles.insert("b:screen".into(), tile("b:screen", true));
        assert!(new_remote_share(&mut seen, &tiles));
        assert!(!new_remote_share(&mut seen, &tiles));
        tiles.insert("c:screen".into(), tile("c:screen", true));
        tiles.insert("d:screen".into(), tile("d:screen", true));
        assert!(new_remote_share(&mut seen, &tiles));
        assert!(!new_remote_share(&mut seen, &tiles));
    }
}

#[cfg(test)]
mod avatar_tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn build_avatar_image_crops_and_downscales_cleanly() {
        let src = RgbaImage::from_pixel(400, 240, image::Rgba([20, 80, 220, 255]));
        let mut png = Vec::new();
        image::DynamicImage::ImageRgba8(src)
            .write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        let avatar = build_avatar_image(&png).expect("avatar image");
        assert_eq!(
            avatar.small.size(0),
            gpui::size(gpui::DevicePixels(84), gpui::DevicePixels(84))
        );
        assert_eq!(
            avatar.large.size(0),
            gpui::size(gpui::DevicePixels(168), gpui::DevicePixels(168))
        );
        assert!(Arc::ptr_eq(&avatar.for_size(42.0), &avatar.small));
        assert!(Arc::ptr_eq(&avatar.for_size(80.0), &avatar.large));
    }
}
