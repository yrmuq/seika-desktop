use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use crate::ScreenQualityPreset;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScreenShareMode {
    Screen,
    Window,
}

#[derive(Debug, Clone)]
pub struct CaptureSourceInfo {
    pub id: u64,
    pub title: String,
    pub mode: ScreenShareMode,
    pub pid: Option<u32>,
}

#[derive(Debug, Clone)]
pub struct AudioAppInfo {
    pub node_id: u32,
    pub serial: String,
    pub pid: u32,
    pub app_name: String,
    pub binary: String,
    pub media_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScreenAudioTarget {
    /// Capture all desktop audio except Seika itself.
    System,
    /// Capture audio only from a specific app / window.
    App {
        pid: Option<u32>,
        serial: Option<String>,
        app_name: Option<String>,
    },
    /// Automatic: Screen -> System; Window -> match window PID or PipeWire title.
    Auto,
}

#[derive(Debug, Clone)]
pub struct ScreenShareRequest {
    pub mode: ScreenShareMode,
    pub source_id: Option<u64>,
    pub source_title: Option<String>,
    pub source_pid: Option<u32>,
    pub preset: ScreenQualityPreset,
    pub capture_audio: bool,
    pub audio_target: ScreenAudioTarget,
}

#[derive(Debug, Clone)]
pub struct VideoTileFrame {
    pub id: String,
    pub label: String,
    pub is_screen: bool,
    pub width: u32,
    pub height: u32,
    /// BGRA8 pixel buffer matching GPUI `RenderImage` native pixel layout.
    pub bgra: Vec<u8>,
    pub seq: u64,
}

#[derive(Debug, Clone)]
pub struct CallParticipantInfo {
    pub identity: String,
    pub name: String,
    pub has_audio: bool,
    pub has_video: bool,
    pub has_screen: bool,
}

#[derive(Debug, Clone)]
pub struct CallSnapshot {
    pub connected: bool,
    pub room_name: String,
    pub e2ee_active: bool,
    pub participants: Vec<CallParticipantInfo>,
    pub mic_enabled: bool,
    pub cam_enabled: bool,
    pub screen_sharing: bool,
    pub screen_audio_enabled: bool,
    pub screen_mode: ScreenShareMode,
    pub active_preset: ScreenQualityPreset,
    pub status_text: String,
    pub error_text: Option<String>,
}

impl Default for CallSnapshot {
    fn default() -> Self {
        Self {
            connected: false,
            room_name: String::new(),
            e2ee_active: false,
            participants: Vec::new(),
            mic_enabled: true,
            cam_enabled: false,
            screen_sharing: false,
            screen_audio_enabled: false,
            screen_mode: ScreenShareMode::Screen,
            active_preset: ScreenQualityPreset::High,
            status_text: "Idle".to_string(),
            error_text: None,
        }
    }
}

pub type SharedVideoFrames = Arc<Mutex<HashMap<String, VideoTileFrame>>>;

#[cfg(feature = "livekit-rtc")]
mod live {
    use std::borrow::Cow;
    use std::collections::{HashMap, VecDeque};
    use std::process::Command;
    use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, Ordering};
    use std::sync::{Arc, Condvar, Mutex};
    use std::time::{Duration, Instant};

    use ashpd::desktop::PersistMode;
    use ashpd::desktop::screencast::{
        CursorMode, OpenPipeWireRemoteOptions, Screencast, SelectSourcesOptions, SourceType,
        StartCastOptions,
    };
    use base64::Engine;
    use base64::engine::general_purpose::STANDARD;
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    use futures_util::StreamExt;
    use livekit::e2ee::key_provider::{KeyProvider, KeyProviderOptions};
    use livekit::e2ee::{E2eeOptions, EncryptionType};
    use livekit::options::{
        AudioEncoding, DegradationPreference, FecProtection, TrackPublishOptions, VideoCodec,
        VideoEncoderBackend, VideoEncoding,
    };
    use livekit::prelude::*;
    use livekit::webrtc::audio_source::native::NativeAudioSource;
    use livekit::webrtc::audio_stream::native::NativeAudioStream;
    use livekit::webrtc::desktop_capturer::{
        DesktopCaptureSourceType, DesktopCapturer, DesktopCapturerOptions,
    };
    use livekit::webrtc::native::yuv_helper;
    use livekit::webrtc::prelude::{
        AudioFrame, AudioSourceOptions, I420Buffer, RtcAudioSource, RtcVideoSource, VideoBuffer,
        VideoFrame, VideoResolution, VideoRotation,
    };
    use livekit::webrtc::video_frame::{EncodedFrameType, EncodedVideoCodec, EncodedVideoFrame};
    use livekit::webrtc::video_source::native::NativeVideoSource;
    use livekit::webrtc::video_stream::native::NativeVideoStream;
    use tokio::sync::oneshot;
    use tokio::task::JoinHandle;
    use v4l::buffer::Type as V4lBufType;
    use v4l::io::traits::CaptureStream;
    use v4l::prelude::MmapStream;
    use v4l::video::Capture;
    use v4l::{Device as V4lDevice, FourCC};

    use super::{
        AudioAppInfo, CallParticipantInfo, CallSnapshot, CaptureSourceInfo, ScreenAudioTarget,
        ScreenShareMode, ScreenShareRequest, SharedVideoFrames, VideoTileFrame,
    };
    use crate::audio_dsp::{StudioVoiceLeveler, mic_trim_gain, playback_gain, soft_limit};
    #[cfg(target_os = "linux")]
    use crate::gst_hw_enc::{HwCodec, HwEncoderCandidate, HwEncoderSession};
    use crate::pipewire::{self, PwAudioStream, PwMicStream, PwPlayoutStream, PwVideoStream};
    use crate::{AudioSettings, DisplayBackend, ScreenQualityPreset, detect_display_backend};

    const AUDIO_SAMPLE_RATE: u32 = 48_000;
    const AUDIO_CHANNELS: u32 = 2;
    const STUDIO_OPUS_BITRATE_BPS: u64 = 510_000;
    const JITTER_PREFILL_FRAMES: usize = 1_440; // 30 ms stereo prefill at 48 kHz
    const MAX_TRACK_FRAMES: usize = 4_800; // 100 ms max cap (keeps latency < 40 ms)

    static FRAME_SEQ: AtomicU64 = AtomicU64::new(1);

    struct AudioTrackBuffer {
        frames: VecDeque<[i16; 2]>,
        primed: bool,
        last_frame: [f32; 2],
        underrun_frames: u32,
    }

    impl AudioTrackBuffer {
        fn new() -> Self {
            Self {
                frames: VecDeque::with_capacity(MAX_TRACK_FRAMES),
                primed: false,
                last_frame: [0.0, 0.0],
                underrun_frames: 0,
            }
        }
    }

    type SharedAudioMixer = Arc<Mutex<HashMap<String, AudioTrackBuffer>>>;
    type RemoteTaskMap = Arc<Mutex<HashMap<String, tokio::task::AbortHandle>>>;

    fn pop_mixed_frame(tracks: &mut HashMap<String, AudioTrackBuffer>, vol_gain: f32) -> [f32; 2] {
        let mut sum_l = 0.0f32;
        let mut sum_r = 0.0f32;
        for tb in tracks.values_mut() {
            if !tb.primed {
                continue;
            }
            if let Some([l, r]) = tb.frames.pop_front() {
                let fl = f32::from(l) / 32768.0;
                let fr = f32::from(r) / 32768.0;
                tb.last_frame = [fl, fr];
                tb.underrun_frames = 0;
                sum_l += fl;
                sum_r += fr;
            } else {
                // Smooth exponential decay on brief jitter underruns (zero clicks/pops)
                tb.last_frame[0] *= 0.94;
                tb.last_frame[1] *= 0.94;
                tb.underrun_frames = tb.underrun_frames.saturating_add(1);
                if tb.underrun_frames > 480 {
                    tb.primed = false;
                    tb.last_frame = [0.0, 0.0];
                }
                sum_l += tb.last_frame[0];
                sum_r += tb.last_frame[1];
            }
        }
        [soft_limit(sum_l * vol_gain), soft_limit(sum_r * vol_gain)]
    }

    struct PlayoutHandle {
        pw: Option<PwPlayoutStream>,
        cpal_thread: Option<std::thread::JoinHandle<()>>,
    }

    impl PlayoutHandle {
        async fn shutdown(mut self) {
            drop(self.pw.take());
            if let Some(th) = self.cpal_thread.take() {
                let _ = tokio::task::spawn_blocking(move || {
                    let _ = th.join();
                })
                .await;
            }
        }
    }

    struct StopHandle {
        stop: Arc<AtomicBool>,
        wake_slot: Option<FrameSlot>,
        track_sid: Option<TrackSid>,
        task: Option<JoinHandle<()>>,
        thread: Option<std::thread::JoinHandle<()>>,
        aux_thread: Option<std::thread::JoinHandle<()>>,
        pw_video: Option<PwVideoStream>,
        pw_audio: Option<PwAudioStream>,
        pw_mic: Option<PwMicStream>,
        portal_close: Option<oneshot::Sender<()>>,
    }

    impl StopHandle {
        async fn shutdown(mut self, room: &Room) {
            self.stop.store(true, Ordering::Relaxed);
            if let Some(slot) = self.wake_slot.take() {
                slot.1.notify_all();
            }
            // Stop PipeWire loops first so callbacks cannot fire into aborted tasks.
            drop(self.pw_video.take());
            drop(self.pw_audio.take());
            drop(self.pw_mic.take());
            if let Some(close_tx) = self.portal_close.take() {
                let _ = close_tx.send(());
            }
            if let Some(task) = self.task.take() {
                task.abort();
                let _ = task.await;
            }
            if let Some(th) = self.thread.take() {
                let _ = tokio::task::spawn_blocking(move || {
                    let _ = th.join();
                })
                .await;
            }
            if let Some(th) = self.aux_thread.take() {
                let _ = tokio::task::spawn_blocking(move || {
                    let _ = th.join();
                })
                .await;
            }
            if let Some(sid) = self.track_sid.take() {
                let _ = room.local_participant().unpublish_track(&sid).await;
            }
        }
    }

    pub fn list_capture_sources(mode: ScreenShareMode) -> Vec<CaptureSourceInfo> {
        if detect_display_backend() == DisplayBackend::Wayland {
            return Vec::new();
        }
        let source_type = match mode {
            ScreenShareMode::Screen => DesktopCaptureSourceType::Screen,
            ScreenShareMode::Window => DesktopCaptureSourceType::Window,
        };
        let mut dc_opts = DesktopCapturerOptions::new(source_type);
        dc_opts.set_include_cursor(true);
        let Some(capturer) = DesktopCapturer::new(dc_opts) else {
            return Vec::new();
        };

        capturer
            .get_source_list()
            .into_iter()
            .enumerate()
            .map(|(idx, src)| {
                let id = src.id();
                let raw_title = src.title();
                let title = if raw_title.trim().is_empty() {
                    match mode {
                        ScreenShareMode::Screen => format!("Display {}", idx + 1),
                        ScreenShareMode::Window => format!("Window {id}"),
                    }
                } else {
                    raw_title
                };
                let pid = if mode == ScreenShareMode::Window {
                    query_x11_window_pid(id)
                } else {
                    None
                };
                CaptureSourceInfo {
                    id,
                    title,
                    mode,
                    pid,
                }
            })
            .collect()
    }

    pub fn list_audio_apps() -> Vec<AudioAppInfo> {
        pipewire::list_audio_apps()
    }

    fn query_x11_window_pid(window_id: u64) -> Option<u32> {
        let out = Command::new("xprop")
            .args(["-id", &window_id.to_string(), "_NET_WM_PID"])
            .output()
            .ok()?;
        if !out.status.success() {
            return None;
        }
        let text = String::from_utf8_lossy(&out.stdout);
        let rhs = text.split('=').nth(1)?.trim();
        rhs.parse::<u32>().ok().filter(|&pid| pid > 0)
    }

    pub struct LiveCallSession {
        room: Arc<Room>,
        room_events_task: JoinHandle<()>,
        audio_stop: Arc<AtomicBool>,
        mic_enabled: Arc<AtomicBool>,
        mic_gain_x100: Arc<AtomicU32>,
        call_volume_x100: Arc<AtomicU32>,
        ns_level: Arc<AtomicU8>,
        audio_settings: AudioSettings,
        mic_handle: Option<StopHandle>,
        cam_handle: Option<StopHandle>,
        screen_handle: Option<StopHandle>,
        screen_audio_handle: Option<StopHandle>,
        active_screen_preset: Arc<Mutex<ScreenQualityPreset>>,
        frames: SharedVideoFrames,
        snapshot: Arc<Mutex<CallSnapshot>>,
        playout: Option<PlayoutHandle>,
    }

    impl LiveCallSession {
        pub async fn connect(
            livekit_url: &str,
            livekit_token: &str,
            e2ee_key_b64: &str,
            room_name: &str,
            audio_settings: AudioSettings,
            initial_preset: ScreenQualityPreset,
        ) -> Result<Self, String> {
            let _ = livekit::webrtc::enable_zero_playout_delay();

            let mut options = RoomOptions::default();
            options.auto_subscribe = true;
            options.adaptive_stream = false;
            options.dynacast = true;

            let e2ee_active = if !e2ee_key_b64.trim().is_empty()
                && let Ok(key_bytes) = STANDARD.decode(e2ee_key_b64.trim())
                && !key_bytes.is_empty()
            {
                options.encryption = Some(E2eeOptions {
                    encryption_type: EncryptionType::Gcm,
                    key_provider: KeyProvider::with_shared_key(
                        KeyProviderOptions::default(),
                        key_bytes,
                    ),
                });
                true
            } else {
                false
            };

            let (room, mut events) = Room::connect(livekit_url, livekit_token, options)
                .await
                .map_err(|e| format!("LiveKit connect failed: {e}"))?;
            let room = Arc::new(room);

            let frames: SharedVideoFrames = Arc::new(Mutex::new(HashMap::new()));
            let snapshot = Arc::new(Mutex::new(CallSnapshot {
                connected: true,
                room_name: room_name.to_string(),
                e2ee_active,
                participants: Vec::new(),
                mic_enabled: true,
                cam_enabled: false,
                screen_sharing: false,
                screen_audio_enabled: false,
                screen_mode: ScreenShareMode::Screen,
                active_preset: initial_preset,
                status_text: if e2ee_active {
                    "Connected (E2EE active)".to_string()
                } else {
                    "Connected".to_string()
                },
                error_text: None,
            }));

            let audio_stop = Arc::new(AtomicBool::new(false));
            let call_volume_x100 = Arc::new(AtomicU32::new(u32::from(
                audio_settings.call_volume_percent.min(250),
            )));
            let mixer_tracks: SharedAudioMixer = Arc::new(Mutex::new(HashMap::new()));
            let remote_audio_tasks: RemoteTaskMap = Arc::new(Mutex::new(HashMap::new()));

            let playout = start_audio_playout(
                mixer_tracks.clone(),
                call_volume_x100.clone(),
                audio_stop.clone(),
            );

            let ev_frames = frames.clone();
            let ev_snapshot = snapshot.clone();
            let ev_mixer = mixer_tracks.clone();
            let ev_audio_tasks = remote_audio_tasks.clone();
            let ev_audio_stop = audio_stop.clone();

            let room_events_task = tokio::spawn(async move {
                while let Some(event) = events.recv().await {
                    match event {
                        RoomEvent::ParticipantConnected(p) => {
                            let id = p.identity().0.clone();
                            let name = if p.name().is_empty() {
                                id.clone()
                            } else {
                                p.name()
                            };
                            if let Ok(mut s) = ev_snapshot.lock()
                                && !s.participants.iter().any(|x| x.identity == id)
                            {
                                s.participants.push(CallParticipantInfo {
                                    identity: id,
                                    name,
                                    has_audio: false,
                                    has_video: false,
                                    has_screen: false,
                                });
                            }
                        }
                        RoomEvent::ParticipantDisconnected(p) => {
                            let id = p.identity().0.clone();
                            let prefix = format!("{id}:");
                            if let Ok(mut s) = ev_snapshot.lock() {
                                s.participants.retain(|x| x.identity != id);
                            }
                            if let Ok(mut f) = ev_frames.lock() {
                                f.retain(|k, _| !k.starts_with(&prefix));
                            }
                            if let Ok(mut tasks) = ev_audio_tasks.lock() {
                                tasks.retain(|k, handle| {
                                    if k.starts_with(&prefix) {
                                        handle.abort();
                                        false
                                    } else {
                                        true
                                    }
                                });
                            }
                            if let Ok(mut m) = ev_mixer.lock() {
                                m.retain(|k, _| !k.starts_with(&prefix));
                            }
                        }
                        RoomEvent::TrackSubscribed {
                            track,
                            publication,
                            participant,
                        } => {
                            let pid = participant.identity().0.clone();
                            let pname = if participant.name().is_empty() {
                                pid.clone()
                            } else {
                                participant.name()
                            };
                            let source = publication.source();
                            match track {
                                RemoteTrack::Audio(audio_track) => {
                                    let track_key = format!("{pid}:{}", publication.sid());
                                    if let Ok(mut s) = ev_snapshot.lock() {
                                        if let Some(entry) =
                                            s.participants.iter_mut().find(|x| x.identity == pid)
                                        {
                                            entry.has_audio = true;
                                        } else {
                                            s.participants.push(CallParticipantInfo {
                                                identity: pid.clone(),
                                                name: pname,
                                                has_audio: true,
                                                has_video: false,
                                                has_screen: false,
                                            });
                                        }
                                    }
                                    let mut stream = NativeAudioStream::new(
                                        audio_track.rtc_track(),
                                        AUDIO_SAMPLE_RATE as i32,
                                        AUDIO_CHANNELS as i32,
                                    );
                                    let mixer = ev_mixer.clone();
                                    let stop_flag = ev_audio_stop.clone();
                                    let key_for_task = track_key.clone();
                                    let tasks_ref = ev_audio_tasks.clone();
                                    let join_handle = tokio::spawn(async move {
                                        while let Some(frame) = stream.next().await {
                                            if stop_flag.load(Ordering::Relaxed) {
                                                break;
                                            }
                                            if let Ok(mut map) = mixer.lock() {
                                                let tb = map
                                                    .entry(key_for_task.clone())
                                                    .or_insert_with(AudioTrackBuffer::new);
                                                for &pair in frame.data.as_chunks::<2>().0 {
                                                    if tb.frames.len() >= MAX_TRACK_FRAMES {
                                                        tb.frames.pop_front();
                                                    }
                                                    tb.frames.push_back(pair);
                                                }
                                                if !tb.primed
                                                    && tb.frames.len() >= JITTER_PREFILL_FRAMES
                                                {
                                                    tb.primed = true;
                                                }
                                            }
                                        }
                                        if let Ok(mut map) = mixer.lock() {
                                            map.remove(&key_for_task);
                                        }
                                        if let Ok(mut tasks) = tasks_ref.lock() {
                                            tasks.remove(&key_for_task);
                                        }
                                    });
                                    if let Ok(mut tasks) = ev_audio_tasks.lock()
                                        && let Some(prev) =
                                            tasks.insert(track_key, join_handle.abort_handle())
                                    {
                                        prev.abort();
                                    }
                                }
                                RemoteTrack::Video(video_track) => {
                                    let is_screen = matches!(source, TrackSource::Screenshare);
                                    if let Ok(mut s) = ev_snapshot.lock() {
                                        if let Some(entry) =
                                            s.participants.iter_mut().find(|x| x.identity == pid)
                                        {
                                            if is_screen {
                                                entry.has_screen = true;
                                            } else {
                                                entry.has_video = true;
                                            }
                                        } else {
                                            s.participants.push(CallParticipantInfo {
                                                identity: pid.clone(),
                                                name: pname.clone(),
                                                has_audio: false,
                                                has_video: !is_screen,
                                                has_screen: is_screen,
                                            });
                                        }
                                    }
                                    let key = format!(
                                        "{pid}:{}",
                                        if is_screen { "screen" } else { "cam" }
                                    );
                                    let label = if is_screen {
                                        format!("{pname} (Screen)")
                                    } else {
                                        pname
                                    };
                                    let mut stream =
                                        NativeVideoStream::new(video_track.rtc_track());
                                    let frames_ref = ev_frames.clone();
                                    tokio::spawn(async move {
                                        while let Some(frame) = stream.next().await {
                                            let i420 = frame.buffer.to_i420();
                                            let w = i420.width();
                                            let h = i420.height();
                                            if w == 0 || h == 0 {
                                                continue;
                                            }
                                            let (y, u, v) = i420.data();
                                            let (sy, su, sv) = i420.strides();
                                            let mut bgra = vec![0u8; (w * h * 4) as usize];
                                            yuv_helper::i420_to_argb(
                                                y,
                                                sy,
                                                u,
                                                su,
                                                v,
                                                sv,
                                                &mut bgra,
                                                w * 4,
                                                w as i32,
                                                h as i32,
                                            );
                                            let seq = FRAME_SEQ.fetch_add(1, Ordering::Relaxed);
                                            if let Ok(mut map) = frames_ref.lock() {
                                                map.insert(
                                                    key.clone(),
                                                    VideoTileFrame {
                                                        id: key.clone(),
                                                        label: label.clone(),
                                                        is_screen,
                                                        width: w,
                                                        height: h,
                                                        bgra,
                                                        seq,
                                                    },
                                                );
                                            }
                                        }
                                        if let Ok(mut map) = frames_ref.lock() {
                                            map.remove(&key);
                                        }
                                    });
                                }
                            }
                        }
                        RoomEvent::TrackUnsubscribed {
                            publication,
                            participant,
                            ..
                        } => {
                            let pid = participant.identity().0.clone();
                            let source = publication.source();
                            let audio_key = format!("{pid}:{}", publication.sid());
                            if let Ok(mut tasks) = ev_audio_tasks.lock()
                                && let Some(handle) = tasks.remove(&audio_key)
                            {
                                handle.abort();
                            }
                            if let Ok(mut m) = ev_mixer.lock() {
                                m.remove(&audio_key);
                            }
                            if let Ok(mut f) = ev_frames.lock() {
                                if matches!(source, TrackSource::Screenshare) {
                                    f.remove(&format!("{pid}:screen"));
                                } else if matches!(source, TrackSource::Camera) {
                                    f.remove(&format!("{pid}:cam"));
                                }
                            }
                            if let Ok(mut s) = ev_snapshot.lock()
                                && let Some(entry) =
                                    s.participants.iter_mut().find(|x| x.identity == pid)
                            {
                                match source {
                                    TrackSource::Screenshare => entry.has_screen = false,
                                    TrackSource::Camera => entry.has_video = false,
                                    TrackSource::Microphone => entry.has_audio = false,
                                    _ => {}
                                }
                            }
                        }
                        RoomEvent::Disconnected { .. } => {
                            if let Ok(mut s) = ev_snapshot.lock() {
                                s.connected = false;
                                s.status_text = "Disconnected".to_string();
                            }
                            break;
                        }
                        _ => {}
                    }
                }
            });

            // Populate already-present participants
            for (_, p) in room.remote_participants() {
                let id = p.identity().0.clone();
                let name = if p.name().is_empty() {
                    id.clone()
                } else {
                    p.name()
                };
                if let Ok(mut s) = snapshot.lock()
                    && !s.participants.iter().any(|x| x.identity == id)
                {
                    s.participants.push(CallParticipantInfo {
                        identity: id,
                        name,
                        has_audio: false,
                        has_video: false,
                        has_screen: false,
                    });
                }
            }

            let mic_enabled = Arc::new(AtomicBool::new(true));
            let mic_gain_x100 = Arc::new(AtomicU32::new(u32::from(
                audio_settings.mic_volume_percent.min(200),
            )));
            let ns_level = Arc::new(AtomicU8::new(audio_settings.noise_suppression_level.min(4)));
            let mic_handle = match start_mic_publisher(
                room.clone(),
                audio_settings.clone(),
                mic_enabled.clone(),
                mic_gain_x100.clone(),
                ns_level.clone(),
            )
            .await
            {
                Ok(h) => Some(h),
                Err(err) => {
                    if let Ok(mut s) = snapshot.lock() {
                        s.error_text = Some(err);
                    }
                    None
                }
            };

            Ok(Self {
                room,
                room_events_task,
                audio_stop,
                mic_enabled,
                mic_gain_x100,
                call_volume_x100,
                ns_level,
                audio_settings,
                mic_handle,
                cam_handle: None,
                screen_handle: None,
                screen_audio_handle: None,
                active_screen_preset: Arc::new(Mutex::new(initial_preset)),
                frames,
                snapshot,
                playout: Some(playout),
            })
        }

        pub fn snapshot(&self) -> CallSnapshot {
            self.snapshot.lock().map(|s| s.clone()).unwrap_or_default()
        }

        pub fn shared_snapshot(&self) -> Arc<Mutex<CallSnapshot>> {
            self.snapshot.clone()
        }

        pub fn shared_frames(&self) -> SharedVideoFrames {
            self.frames.clone()
        }

        pub fn latest_frames(&self) -> Vec<VideoTileFrame> {
            self.frames
                .lock()
                .map(|m| {
                    let mut list: Vec<VideoTileFrame> = m.values().cloned().collect();
                    list.sort_by(|a, b| b.is_screen.cmp(&a.is_screen).then(a.id.cmp(&b.id)));
                    list
                })
                .unwrap_or_default()
        }

        pub fn set_mic_enabled(&self, enabled: bool) {
            self.mic_enabled.store(enabled, Ordering::Relaxed);
            if let Ok(mut s) = self.snapshot.lock() {
                s.mic_enabled = enabled;
            }
        }

        pub fn set_mic_volume(&mut self, percent: u8) {
            let clamped = percent.min(200);
            self.audio_settings.mic_volume_percent = clamped;
            self.mic_gain_x100
                .store(u32::from(clamped), Ordering::Relaxed);
        }

        pub fn set_call_volume(&mut self, percent: u16) {
            let clamped = percent.min(250);
            self.audio_settings.call_volume_percent = clamped;
            self.call_volume_x100
                .store(u32::from(clamped), Ordering::Relaxed);
        }

        pub fn set_noise_suppression_level(&mut self, level: u8) {
            let clamped = level.min(4);
            self.audio_settings.noise_suppression_level = clamped;
            self.audio_settings.noise_suppression = clamped > 0;
            self.ns_level.store(clamped, Ordering::Relaxed);
        }

        pub fn set_screen_preset_live(&mut self, preset: ScreenQualityPreset) {
            if let Ok(mut p) = self.active_screen_preset.lock() {
                *p = preset;
            }
            if let Ok(mut s) = self.snapshot.lock() {
                s.active_preset = preset;
            }
        }

        pub async fn set_cam_enabled(&mut self, enabled: bool) -> Result<(), String> {
            if !enabled {
                if let Some(h) = self.cam_handle.take() {
                    h.shutdown(&self.room).await;
                }
                if let Ok(mut f) = self.frames.lock() {
                    f.remove("local:cam");
                }
                if let Ok(mut s) = self.snapshot.lock() {
                    s.cam_enabled = false;
                }
                return Ok(());
            }

            if self.cam_handle.is_some() {
                return Ok(());
            }

            let handle = start_webcam_publisher(self.room.clone(), self.frames.clone()).await?;
            self.cam_handle = Some(handle);
            if let Ok(mut s) = self.snapshot.lock() {
                s.cam_enabled = true;
                s.error_text = None;
            }
            Ok(())
        }

        pub async fn stop_screen_sharing(&mut self) {
            if let Some(h) = self.screen_audio_handle.take() {
                h.shutdown(&self.room).await;
            }
            if let Some(h) = self.screen_handle.take() {
                h.shutdown(&self.room).await;
            }
            if let Ok(mut f) = self.frames.lock() {
                f.remove("local:screen");
            }
            if let Ok(mut s) = self.snapshot.lock() {
                s.screen_sharing = false;
                s.screen_audio_enabled = false;
            }
        }

        pub async fn start_screen_sharing(
            &mut self,
            req: ScreenShareRequest,
        ) -> Result<(), String> {
            self.stop_screen_sharing().await;
            if let Ok(mut p) = self.active_screen_preset.lock() {
                *p = req.preset;
            }

            let (video_handle, detected_title) = start_screen_publisher(
                self.room.clone(),
                self.frames.clone(),
                &req,
                self.active_screen_preset.clone(),
            )
            .await?;

            let mut audio_active = false;
            let mut audio_warning: Option<String> = None;
            if req.capture_audio {
                match start_screen_audio_publisher(
                    self.room.clone(),
                    &req,
                    detected_title.as_deref(),
                )
                .await
                {
                    Ok(ah) => {
                        self.screen_audio_handle = Some(ah);
                        audio_active = true;
                    }
                    Err(e) => {
                        tracing::warn!(error = %e, "screen audio capture unavailable");
                        audio_warning = Some(e);
                    }
                }
            }

            self.screen_handle = Some(video_handle);
            if let Ok(mut s) = self.snapshot.lock() {
                s.screen_sharing = true;
                s.screen_audio_enabled = audio_active;
                s.screen_mode = req.mode;
                s.active_preset = req.preset;
                s.error_text = audio_warning;
            }
            Ok(())
        }

        pub async fn disconnect(mut self) {
            if let Some(h) = self.screen_audio_handle.take() {
                h.shutdown(&self.room).await;
            }
            if let Some(h) = self.screen_handle.take() {
                h.shutdown(&self.room).await;
            }
            if let Some(h) = self.cam_handle.take() {
                h.shutdown(&self.room).await;
            }
            if let Some(h) = self.mic_handle.take() {
                h.shutdown(&self.room).await;
            }
            self.audio_stop.store(true, Ordering::Relaxed);
            self.room_events_task.abort();
            let _ = self.room.close().await;
            if let Some(playout) = self.playout.take() {
                playout.shutdown().await;
            }
        }
    }

    fn start_audio_playout(
        mixer: SharedAudioMixer,
        call_volume_x100: Arc<AtomicU32>,
        stop: Arc<AtomicBool>,
    ) -> PlayoutHandle {
        if pipewire::is_available() {
            let pw_mixer = mixer.clone();
            let pw_vol = call_volume_x100.clone();
            match PwPlayoutStream::start(move |out: &mut [f32], max_frames: u32| -> u32 {
                let frames = max_frames as usize;
                let Ok(mut tracks) = pw_mixer.lock() else {
                    let end = (frames * 2).min(out.len());
                    out[..end].fill(0.0);
                    return max_frames;
                };
                let vol = playback_gain(pw_vol.load(Ordering::Relaxed) as u16);
                for i in 0..frames {
                    let [l, r] = pop_mixed_frame(&mut tracks, vol);
                    let base = i * 2;
                    if base + 1 < out.len() {
                        out[base] = l;
                        out[base + 1] = r;
                    }
                }
                max_frames
            }) {
                Ok(pw_stream) => {
                    tracing::info!("audio playout backend: native PipeWire (48 kHz stereo)");
                    return PlayoutHandle {
                        pw: Some(pw_stream),
                        cpal_thread: None,
                    };
                }
                Err(err) => {
                    tracing::info!(
                        error = %err,
                        "native PipeWire playout unavailable; falling back to cpal"
                    );
                }
            }
        }

        let th = std::thread::spawn(move || {
            let host = cpal::default_host();
            let Some(device) = host.default_output_device() else {
                tracing::warn!("no default audio output device found");
                return;
            };

            let native_cfg = cpal::StreamConfig {
                channels: AUDIO_CHANNELS as u16,
                sample_rate: AUDIO_SAMPLE_RATE,
                buffer_size: cpal::BufferSize::Default,
            };

            let build_for = |cfg: cpal::StreamConfig| {
                let out_channels = usize::from(cfg.channels).max(1);
                let out_rate = cfg.sample_rate;
                let ratio = f64::from(AUDIO_SAMPLE_RATE) / f64::from(out_rate.max(1));
                let mixer_cb = mixer.clone();
                let vol_cb = call_volume_x100.clone();
                let mut phase: f64 = 0.0;
                let mut cur_frame: [f32; 2] = [0.0, 0.0];
                let mut next_frame: [f32; 2] = [0.0, 0.0];

                device.build_output_stream(
                    cfg,
                    move |data: &mut [f32], _| {
                        let Ok(mut tracks) = mixer_cb.lock() else {
                            data.fill(0.0);
                            return;
                        };
                        let vol = playback_gain(vol_cb.load(Ordering::Relaxed) as u16);
                        let frames_out = data.len() / out_channels;
                        if out_rate == AUDIO_SAMPLE_RATE {
                            for i in 0..frames_out {
                                let [l, r] = pop_mixed_frame(&mut tracks, vol);
                                let base = i * out_channels;
                                if out_channels == 1 {
                                    data[base] = (l + r) * 0.5;
                                } else {
                                    data[base] = l;
                                    data[base + 1] = r;
                                    data[base + 2..base + out_channels].fill(0.0);
                                }
                            }
                        } else {
                            for i in 0..frames_out {
                                while phase >= 1.0 {
                                    phase -= 1.0;
                                    cur_frame = next_frame;
                                    next_frame = pop_mixed_frame(&mut tracks, vol);
                                }
                                let t = phase as f32;
                                let l = cur_frame[0] + (next_frame[0] - cur_frame[0]) * t;
                                let r = cur_frame[1] + (next_frame[1] - cur_frame[1]) * t;
                                phase += ratio;
                                let base = i * out_channels;
                                if out_channels == 1 {
                                    data[base] = (l + r) * 0.5;
                                } else {
                                    data[base] = l;
                                    data[base + 1] = r;
                                    data[base + 2..base + out_channels].fill(0.0);
                                }
                            }
                        }
                    },
                    |err| tracing::warn!(error = %err, "audio playout stream error"),
                    None,
                )
            };

            let stream = build_for(native_cfg).or_else(|_| {
                let fallback = device
                    .default_output_config()
                    .map_err(|e| format!("default output config failed: {e}"))?;
                build_for(fallback.into()).map_err(|e| format!("output stream failed: {e}"))
            });

            let Ok(stream) = stream else {
                tracing::warn!("failed to open audio output stream");
                return;
            };
            if stream.play().is_err() {
                return;
            }
            tracing::info!("audio playout backend: cpal");
            while !stop.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(50));
            }
            drop(stream);
        });

        PlayoutHandle {
            pw: None,
            cpal_thread: Some(th),
        }
    }

    struct MicDspProcessor {
        leveler: StudioVoiceLeveler,
        chunk_samples: usize,
        accum: Vec<i16>,
        phase: f64,
        prev_lr: [f32; 2],
        rms_l: f32,
        rms_r: f32,
        gate_env: f32,
    }

    impl MicDspProcessor {
        fn new() -> Self {
            let chunk_samples = (AUDIO_SAMPLE_RATE / 100) as usize * (AUDIO_CHANNELS as usize);
            Self {
                leveler: StudioVoiceLeveler::new(AUDIO_SAMPLE_RATE),
                chunk_samples,
                accum: Vec::with_capacity(chunk_samples * 2),
                phase: 0.0,
                prev_lr: [0.0, 0.0],
                rms_l: 0.0,
                rms_r: 0.0,
                gate_env: 1.0,
            }
        }

        #[allow(clippy::too_many_arguments)]
        fn process_interleaved(
            &mut self,
            data: &[f32],
            in_channels: usize,
            in_rate: u32,
            muted: bool,
            mic_vol_pct: u8,
            ns: u8,
            tx_cb: &tokio::sync::mpsc::Sender<Vec<i16>>,
        ) {
            let in_channels = in_channels.max(1);
            let in_rate = in_rate.max(1);
            let frames_in = data.len() / in_channels;
            if frames_in == 0 {
                return;
            }

            // First pass: extract stereo frames (with mono XLR ch1/ch2 rescue) & DC-block,
            // measuring true pre-gain RMS and peak for the studio auto-leveler.
            let mut sum_sq = 0.0f32;
            let mut peak = 0.0f32;
            let mut extracted: Vec<[f32; 2]> = Vec::with_capacity(frames_in);

            for i in 0..frames_in {
                let base = i * in_channels;
                let raw_lr = if in_channels == 1 {
                    let s = data.get(base).copied().unwrap_or(0.0);
                    [s, s]
                } else {
                    let l = data.get(base).copied().unwrap_or(0.0);
                    let r = data.get(base + 1).copied().unwrap_or(0.0);
                    self.rms_l = self.rms_l * 0.995 + l.abs() * 0.005;
                    self.rms_r = self.rms_r * 0.995 + r.abs() * 0.005;
                    if self.rms_r < self.rms_l * 0.15 {
                        [l, l]
                    } else if self.rms_l < self.rms_r * 0.15 {
                        [r, r]
                    } else {
                        [l, r]
                    }
                };
                let lr = self.leveler.dc_block(raw_lr[0], raw_lr[1]);
                let energy = 0.5 * (lr[0] * lr[0] + lr[1] * lr[1]);
                sum_sq += energy;
                peak = peak.max(lr[0].abs()).max(lr[1].abs());
                extracted.push(lr);
            }

            let block_rms = (sum_sq / (frames_in as f32)).sqrt();
            let auto_gain = if muted {
                self.leveler.current_gain()
            } else {
                self.leveler.update_block(block_rms, peak, frames_in)
            };
            let trim = mic_trim_gain(mic_vol_pct);
            let target_gain = if muted { 0.0 } else { auto_gain * trim };

            let gate_target = if muted {
                0.0f32
            } else if ns == 0 {
                1.0f32
            } else {
                let threshold = match ns {
                    1 => 0.003f32,
                    2 => 0.007,
                    3 => 0.014,
                    _ => 0.024,
                };
                if block_rms < threshold { 0.12 } else { 1.0 }
            };

            let push_one =
                |accum: &mut Vec<i16>, gate_env: &mut f32, chunk_samples: usize, lr: [f32; 2]| {
                    let coeff = if gate_target > *gate_env {
                        0.015
                    } else {
                        0.001
                    };
                    *gate_env += (gate_target - *gate_env) * coeff;
                    let scale = target_gain * *gate_env;
                    let l = soft_limit(lr[0] * scale);
                    let r = soft_limit(lr[1] * scale);
                    accum.push((l * 32767.0) as i16);
                    accum.push((r * 32767.0) as i16);
                    if accum.len() >= chunk_samples {
                        let packet: Vec<i16> = accum.drain(..chunk_samples).collect();
                        let _ = tx_cb.try_send(packet);
                    }
                };

            if in_rate == AUDIO_SAMPLE_RATE {
                for &lr in &extracted {
                    push_one(&mut self.accum, &mut self.gate_env, self.chunk_samples, lr);
                }
            } else {
                let ratio = f64::from(in_rate) / f64::from(AUDIO_SAMPLE_RATE);
                let max_pos = frames_in as f64;
                while self.phase < max_pos {
                    let idx = self.phase.floor() as isize;
                    let frac = (self.phase - (idx as f64)) as f32;
                    let s0 = if idx <= 0 {
                        self.prev_lr
                    } else {
                        extracted[(idx - 1) as usize]
                    };
                    let s1 = extracted[(idx.max(0) as usize).min(frames_in - 1)];
                    let lr = [
                        s0[0] + (s1[0] - s0[0]) * frac,
                        s0[1] + (s1[1] - s0[1]) * frac,
                    ];
                    push_one(&mut self.accum, &mut self.gate_env, self.chunk_samples, lr);
                    self.phase += ratio;
                }
                self.prev_lr = extracted[frames_in - 1];
                self.phase -= max_pos;
            }
        }
    }

    async fn start_mic_publisher(
        room: Arc<Room>,
        settings: AudioSettings,
        mic_enabled: Arc<AtomicBool>,
        mic_gain_x100: Arc<AtomicU32>,
        ns_level: Arc<AtomicU8>,
    ) -> Result<StopHandle, String> {
        let ns_on = settings.noise_suppression || settings.noise_suppression_level > 0;
        // Disable blind WebRTC AEC/AGC (playout runs natively outside WebRTC APM).
        // StudioVoiceLeveler handles transparent broadcast leveling; NS runs only if enabled.
        let src_opts = AudioSourceOptions {
            echo_cancellation: false,
            auto_gain_control: false,
            noise_suppression: ns_on,
        };

        // 48 kHz STEREO + queue_size_ms = 0, locked to maximum studio Opus 510 kbps.
        let source = NativeAudioSource::new(src_opts, AUDIO_SAMPLE_RATE, AUDIO_CHANNELS, 0);
        let track = LocalAudioTrack::create_audio_track(
            "microphone",
            RtcAudioSource::Native(source.clone()),
        );

        let publish_opts = TrackPublishOptions {
            source: TrackSource::Microphone,
            audio_encoding: Some(AudioEncoding {
                max_bitrate: STUDIO_OPUS_BITRATE_BPS,
            }),
            dtx: false,
            red: false,
            ..Default::default()
        };

        let pub_res = room
            .local_participant()
            .publish_track(LocalTrack::Audio(track.clone()), publish_opts)
            .await
            .map_err(|e| format!("failed to publish microphone: {e}"))?;

        let stop = Arc::new(AtomicBool::new(false));
        let (tx, mut rx) = tokio::sync::mpsc::channel::<Vec<i16>>(64);

        let mut pw_mic_handle: Option<PwMicStream> = None;
        let mut cpal_thread: Option<std::thread::JoinHandle<()>> = None;

        if pipewire::is_available() {
            let pw_mic_on = mic_enabled.clone();
            let pw_gain = mic_gain_x100.clone();
            let pw_ns = ns_level.clone();
            let pw_tx = tx.clone();
            let mut dsp = MicDspProcessor::new();

            match PwMicStream::start(move |samples: &[f32], _frames: u32, channels: u32| {
                let muted = !pw_mic_on.load(Ordering::Relaxed);
                let vol = pw_gain.load(Ordering::Relaxed) as u8;
                let ns = pw_ns.load(Ordering::Relaxed);
                dsp.process_interleaved(
                    samples,
                    channels as usize,
                    AUDIO_SAMPLE_RATE,
                    muted,
                    vol,
                    ns,
                    &pw_tx,
                );
            }) {
                Ok(stream) => {
                    tracing::info!(
                        "microphone backend: native PipeWire (48 kHz stereo, 510 kbps Opus, studio auto-leveler)"
                    );
                    pw_mic_handle = Some(stream);
                }
                Err(err) => {
                    tracing::info!(
                        error = %err,
                        "native PipeWire microphone unavailable; falling back to cpal"
                    );
                }
            }
        }

        if pw_mic_handle.is_none() {
            let thread_stop = stop.clone();
            let thread_mic_on = mic_enabled.clone();
            let thread_gain = mic_gain_x100.clone();
            let thread_ns = ns_level.clone();
            let thread_tx = tx.clone();

            cpal_thread = Some(std::thread::spawn(move || {
                let host = cpal::default_host();
                let Some(device) = host.default_input_device() else {
                    return;
                };

                let candidates: Vec<cpal::StreamConfig> = {
                    let mut v = vec![
                        cpal::StreamConfig {
                            channels: 1,
                            sample_rate: AUDIO_SAMPLE_RATE,
                            buffer_size: cpal::BufferSize::Default,
                        },
                        cpal::StreamConfig {
                            channels: 2,
                            sample_rate: AUDIO_SAMPLE_RATE,
                            buffer_size: cpal::BufferSize::Default,
                        },
                    ];
                    if let Ok(def) = device.default_input_config() {
                        v.push(def.into());
                    }
                    v
                };

                let mut opened_stream = None;
                for cfg in candidates {
                    let in_channels = usize::from(cfg.channels).max(1);
                    let in_rate = cfg.sample_rate.max(1);

                    let stop_on_muted = thread_mic_on.clone();
                    let gain_ref = thread_gain.clone();
                    let ns_ref = thread_ns.clone();
                    let tx_cb = thread_tx.clone();
                    let mut dsp = MicDspProcessor::new();

                    if let Ok(stream) = device.build_input_stream(
                        cfg,
                        move |data: &[f32], _| {
                            let muted = !stop_on_muted.load(Ordering::Relaxed);
                            let vol = gain_ref.load(Ordering::Relaxed) as u8;
                            let ns = ns_ref.load(Ordering::Relaxed);
                            dsp.process_interleaved(
                                data,
                                in_channels,
                                in_rate,
                                muted,
                                vol,
                                ns,
                                &tx_cb,
                            );
                        },
                        |err| tracing::warn!(error = %err, "mic input stream error"),
                        None,
                    ) && stream.play().is_ok()
                    {
                        tracing::info!(
                            channels = in_channels,
                            rate = in_rate,
                            "microphone backend: cpal (510 kbps Opus, studio auto-leveler)"
                        );
                        opened_stream = Some(stream);
                        break;
                    }
                }

                let Some(stream) = opened_stream else {
                    tracing::warn!("failed to open any microphone input stream");
                    return;
                };
                while !thread_stop.load(Ordering::Relaxed) {
                    std::thread::sleep(Duration::from_millis(50));
                }
                drop(stream);
            }));
        }

        let task_stop = stop.clone();
        let task = tokio::spawn(async move {
            let samples_per_channel = AUDIO_SAMPLE_RATE / 100;
            while let Some(pcm) = rx.recv().await {
                if task_stop.load(Ordering::Relaxed) {
                    break;
                }
                let frame = AudioFrame {
                    data: Cow::Owned(pcm),
                    sample_rate: AUDIO_SAMPLE_RATE,
                    num_channels: AUDIO_CHANNELS,
                    samples_per_channel,
                };
                let _ = source.capture_frame(&frame).await;
            }
        });

        Ok(StopHandle {
            stop,
            wake_slot: None,
            track_sid: Some(pub_res.sid()),
            task: Some(task),
            thread: cpal_thread,
            aux_thread: None,
            pw_video: None,
            pw_audio: None,
            pw_mic: pw_mic_handle,
            portal_close: None,
        })
    }

    async fn start_screen_audio_publisher(
        room: Arc<Room>,
        req: &ScreenShareRequest,
        detected_video_title: Option<&str>,
    ) -> Result<StopHandle, String> {
        if !pipewire::is_available() {
            return Err("PipeWire audio capture unavailable".to_string());
        }

        let src_opts = AudioSourceOptions {
            echo_cancellation: false,
            auto_gain_control: false,
            noise_suppression: false,
        };
        let source = NativeAudioSource::new(src_opts, AUDIO_SAMPLE_RATE, AUDIO_CHANNELS, 0);
        let track = LocalAudioTrack::create_audio_track(
            "screen-audio",
            RtcAudioSource::Native(source.clone()),
        );

        let chunk_samples = (AUDIO_SAMPLE_RATE / 100) as usize * (AUDIO_CHANNELS as usize);
        let (tx, mut rx) = tokio::sync::mpsc::channel::<Vec<i16>>(64);
        let mut accum: Vec<i16> = Vec::with_capacity(chunk_samples * 2);

        let audio_cb = move |samples: &[f32], _frames: u32, _channels: u32| {
            for &s in samples {
                accum.push((s.clamp(-1.0, 1.0) * 32767.0) as i16);
                if accum.len() >= chunk_samples {
                    let packet: Vec<i16> = accum.drain(..chunk_samples).collect();
                    let _ = tx.try_send(packet);
                }
            }
        };

        let pw_audio = match (&req.mode, &req.audio_target) {
            (_, ScreenAudioTarget::System) | (ScreenShareMode::Screen, ScreenAudioTarget::Auto) => {
                PwAudioStream::start_system_excluding_self(audio_cb)?
            }
            (
                _,
                ScreenAudioTarget::App {
                    pid,
                    serial,
                    app_name,
                },
            ) => PwAudioStream::start_app(*pid, serial.as_deref(), app_name.as_deref(), audio_cb)?,
            (ScreenShareMode::Window, ScreenAudioTarget::Auto) => {
                let candidate_title = detected_video_title
                    .filter(|s| !s.trim().is_empty())
                    .or(req.source_title.as_deref());
                if req.source_pid.is_some() || candidate_title.is_some() {
                    PwAudioStream::start_app(req.source_pid, None, candidate_title, audio_cb)?
                } else {
                    // Wayland portal hid the window title/PID; fall back to system audio (excl. Seika)
                    // rather than silent capture.
                    PwAudioStream::start_system_excluding_self(audio_cb)?
                }
            }
        };

        let publish_opts = TrackPublishOptions {
            source: TrackSource::ScreenshareAudio,
            audio_encoding: Some(AudioEncoding {
                max_bitrate: 320_000,
            }),
            dtx: false,
            red: false,
            ..Default::default()
        };

        let pub_res = room
            .local_participant()
            .publish_track(LocalTrack::Audio(track), publish_opts)
            .await
            .map_err(|e| format!("failed to publish screen audio: {e}"))?;

        let stop = Arc::new(AtomicBool::new(false));
        let task_stop = stop.clone();
        let task = tokio::spawn(async move {
            let samples_per_channel = AUDIO_SAMPLE_RATE / 100;
            while let Some(pcm) = rx.recv().await {
                if task_stop.load(Ordering::Relaxed) {
                    break;
                }
                let frame = AudioFrame {
                    data: Cow::Owned(pcm),
                    sample_rate: AUDIO_SAMPLE_RATE,
                    num_channels: AUDIO_CHANNELS,
                    samples_per_channel,
                };
                let _ = source.capture_frame(&frame).await;
            }
        });

        Ok(StopHandle {
            stop,
            wake_slot: None,
            track_sid: Some(pub_res.sid()),
            task: Some(task),
            thread: None,
            aux_thread: None,
            pw_video: None,
            pw_audio: Some(pw_audio),
            pw_mic: None,
            portal_close: None,
        })
    }

    fn compute_target_dims(src_w: u32, src_h: u32, preset: ScreenQualityPreset) -> (u32, u32) {
        let spec = preset.spec();
        match (spec.width, spec.height) {
            (Some(tw), Some(th)) if src_w > tw || src_h > th => {
                let scale =
                    (f64::from(tw) / f64::from(src_w)).min(f64::from(th) / f64::from(src_h));
                let dw = (((f64::from(src_w) * scale) as u32) & !1).max(64);
                let dh = (((f64::from(src_h) * scale) as u32) & !1).max(64);
                (dw, dh)
            }
            _ => ((src_w & !1).max(64), (src_h & !1).max(64)),
        }
    }

    fn preset_min_bitrate_kbps(preset: ScreenQualityPreset) -> u32 {
        match preset {
            ScreenQualityPreset::Low => 1_000,
            ScreenQualityPreset::Medium => 3_000,
            ScreenQualityPreset::High => 6_000,
            ScreenQualityPreset::Original => 10_000,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn update_local_screen_preview(
        w: u32,
        h: u32,
        stride: u32,
        data: &[u8],
        frames_for_cb: &SharedVideoFrames,
        preset: ScreenQualityPreset,
        encoder_tag: &str,
        last_preview: &mut Instant,
    ) {
        // Update local preview at ~30 FPS downscaled to max 1280x720 so 4K 120 FPS capture never
        // burns GPU texture upload bandwidth on the local preview tile.
        if last_preview.elapsed() < Duration::from_millis(33) {
            return;
        }
        *last_preview = Instant::now();
        let (pw, ph) = if w > 1280 || h > 720 {
            let scale = (1280.0 / f64::from(w)).min(720.0 / f64::from(h));
            (
                ((f64::from(w) * scale) as u32).max(2),
                ((f64::from(h) * scale) as u32).max(2),
            )
        } else {
            (w, h)
        };
        let mut bgra = vec![0u8; (pw as usize) * (ph as usize) * 4];
        let stride_usize = stride as usize;
        for py in 0..(ph as usize) {
            let sy = (py * (h as usize)) / (ph as usize);
            let src_row = sy * stride_usize;
            let dst_row = py * (pw as usize) * 4;
            for px in 0..(pw as usize) {
                let sx = (px * (w as usize)) / (pw as usize);
                let si = src_row + sx * 4;
                let di = dst_row + px * 4;
                if si + 3 < data.len() {
                    bgra[di] = data[si];
                    bgra[di + 1] = data[si + 1];
                    bgra[di + 2] = data[si + 2];
                    bgra[di + 3] = 255;
                }
            }
        }
        let seq = FRAME_SEQ.fetch_add(1, Ordering::Relaxed);
        if let Ok(mut map) = frames_for_cb.lock() {
            map.insert(
                "local:screen".to_string(),
                VideoTileFrame {
                    id: "local:screen".to_string(),
                    label: format!("You (Screen · {} · {encoder_tag})", preset.id()),
                    is_screen: true,
                    width: pw,
                    height: ph,
                    bgra,
                    seq,
                },
            );
        }
    }

    struct RawCapturedFrame {
        width: u32,
        height: u32,
        stride: u32,
        bgra: Vec<u8>,
        timestamp_us: i64,
    }

    type FrameSlot = Arc<(Mutex<Option<RawCapturedFrame>>, Condvar)>;

    #[derive(Clone)]
    enum ScreenFrameSink {
        #[cfg(target_os = "linux")]
        PreEncoded {
            slot: FrameSlot,
            tag: &'static str,
        },
        Vp9Software {
            source: NativeVideoSource,
        },
    }

    impl ScreenFrameSink {
        fn encoder_tag(&self) -> &'static str {
            match self {
                #[cfg(target_os = "linux")]
                Self::PreEncoded { tag, .. } => tag,
                Self::Vp9Software { .. } => "VP9",
            }
        }

        #[allow(clippy::too_many_arguments)]
        fn push_bgra(
            &self,
            w: u32,
            h: u32,
            stride: u32,
            data: &[u8],
            frames_for_cb: &SharedVideoFrames,
            active_preset: &Arc<Mutex<ScreenQualityPreset>>,
            capture_started: Instant,
            last_sent: &mut Instant,
            last_preview: &mut Instant,
        ) {
            if w < 2 || h < 2 || stride < w * 4 {
                return;
            }
            let preset = active_preset
                .lock()
                .map(|p| *p)
                .unwrap_or(ScreenQualityPreset::High);
            let spec = preset.spec();

            update_local_screen_preview(
                w,
                h,
                stride,
                data,
                frames_for_cb,
                preset,
                self.encoder_tag(),
                last_preview,
            );

            // Respect preset FPS ceiling (e.g. 30 / 60 / 120 FPS; Original sends up to 144 FPS).
            if let Some(max_fps) = spec.fps {
                let min_interval = Duration::from_micros(1_000_000 / u64::from(max_fps.max(15)));
                if last_sent.elapsed() + Duration::from_micros(500) < min_interval {
                    return;
                }
            }
            *last_sent = Instant::now();

            let ts_us = capture_started.elapsed().as_micros() as i64;
            match self {
                #[cfg(target_os = "linux")]
                Self::PreEncoded { slot, .. } => {
                    let row_bytes = (w as usize) * 4;
                    let total = row_bytes * (h as usize);
                    let stride_usize = stride as usize;
                    if data.len() < stride_usize * (h as usize) {
                        return;
                    }
                    let packed = if stride_usize == row_bytes {
                        data[..total].to_vec()
                    } else {
                        let mut buf = vec![0u8; total];
                        for y in 0..(h as usize) {
                            let s = y * stride_usize;
                            let d = y * row_bytes;
                            buf[d..d + row_bytes].copy_from_slice(&data[s..s + row_bytes]);
                        }
                        buf
                    };
                    let (lock, cv) = &**slot;
                    if let Ok(mut guard) = lock.lock() {
                        *guard = Some(RawCapturedFrame {
                            width: w,
                            height: h,
                            stride: w * 4,
                            bgra: packed,
                            timestamp_us: ts_us,
                        });
                        cv.notify_one();
                    }
                }
                Self::Vp9Software { source } => {
                    let mut i420 = I420Buffer::new(w, h);
                    let (sy, su, sv) = i420.strides();
                    let (dy, du, dv) = i420.data_mut();
                    yuv_helper::argb_to_i420(
                        data, stride, dy, sy, du, su, dv, sv, w as i32, h as i32,
                    );

                    let (dw, dh) = compute_target_dims(w, h, preset);
                    let final_buf = if dw < w || dh < h {
                        i420.scale(dw as i32, dh as i32)
                    } else {
                        i420
                    };

                    source.capture_frame(&VideoFrame {
                        rotation: VideoRotation::VideoRotation0,
                        timestamp_us: ts_us,
                        frame_metadata: None,
                        buffer: final_buf,
                    });
                }
            }
        }
    }

    struct PublishedScreenTrack {
        track_sid: TrackSid,
        sink: ScreenFrameSink,
        stop: Arc<AtomicBool>,
        wake_slot: Option<FrameSlot>,
        enc_thread: Option<std::thread::JoinHandle<()>>,
    }

    #[cfg(target_os = "linux")]
    fn spawn_hw_encoder_worker(
        cand: HwEncoderCandidate,
        source: NativeVideoSource,
        slot: FrameSlot,
        active_preset: Arc<Mutex<ScreenQualityPreset>>,
        stop: Arc<AtomicBool>,
    ) -> std::thread::JoinHandle<()> {
        let enc_codec = match cand.codec {
            HwCodec::Av1 => EncodedVideoCodec::AV1,
            HwCodec::H264 => EncodedVideoCodec::H264,
        };

        std::thread::Builder::new()
            .name("seika-screen-hwenc".to_string())
            .spawn(move || {
                let mut session: Option<HwEncoderSession> = None;
                let mut last_rc_update = Instant::now() - Duration::from_secs(1);

                loop {
                    let raw = {
                        let (lock, cv) = &*slot;
                        let Ok(mut guard) = lock.lock() else {
                            break;
                        };
                        while guard.is_none() && !stop.load(Ordering::Relaxed) {
                            match cv.wait_timeout(guard, Duration::from_millis(100)) {
                                Ok((g, _)) => guard = g,
                                Err(_) => return,
                            }
                        }
                        if stop.load(Ordering::Relaxed) {
                            break;
                        }
                        guard.take()
                    };

                    let Some(frame) = raw else {
                        continue;
                    };

                    let preset = active_preset
                        .lock()
                        .map(|p| *p)
                        .unwrap_or(ScreenQualityPreset::High);
                    let spec = preset.spec();
                    let target_fps = spec.fps.unwrap_or(120).clamp(15, 144);
                    let (dst_w, dst_h) = compute_target_dims(frame.width, frame.height, preset);

                    let need_reopen = match &session {
                        None => true,
                        Some(s) => {
                            s.src_dims() != (frame.width, frame.height)
                                || s.dst_dims() != (dst_w, dst_h)
                                || s.fps() != target_fps
                        }
                    };

                    if need_reopen {
                        drop(session.take());
                        session = HwEncoderSession::open_candidate(
                            cand,
                            frame.width,
                            frame.height,
                            dst_w,
                            dst_h,
                            target_fps,
                            spec.bitrate_kbps,
                        );
                        if session.is_none() {
                            tracing::warn!(
                                encoder = cand.element,
                                src_w = frame.width,
                                src_h = frame.height,
                                dst_w,
                                dst_h,
                                "failed to reopen hardware GPU encoder pipeline"
                            );
                            continue;
                        }
                        let _ = source.take_keyframe_request();
                    }

                    let Some(sess) = session.as_mut() else {
                        continue;
                    };

                    if source.take_keyframe_request() {
                        sess.force_keyframe();
                    }

                    if let Some(rc) = source.take_rate_control_request() {
                        let floor = preset_min_bitrate_kbps(preset);
                        let target_kbps =
                            ((rc.target_bitrate_bps / 1000) as u32).clamp(floor, spec.bitrate_kbps);
                        let cur = sess.bitrate_kbps();
                        if last_rc_update.elapsed() >= Duration::from_millis(500)
                            && target_kbps.abs_diff(cur).saturating_mul(10) >= cur
                        {
                            sess.set_bitrate_kbps(target_kbps);
                            last_rc_update = Instant::now();
                        }
                    }

                    let packets = sess.encode_bgrx(&frame.bgra, frame.stride, false);
                    for pkt in packets {
                        let frame_type = if pkt.is_keyframe {
                            EncodedFrameType::Key
                        } else {
                            EncodedFrameType::Delta
                        };
                        let encoded = EncodedVideoFrame {
                            codec: enc_codec,
                            payload: &pkt.data,
                            timestamp_us: frame.timestamp_us,
                            frame_type,
                            resolution: VideoResolution {
                                width: dst_w,
                                height: dst_h,
                            },
                            frame_metadata: None,
                        };
                        let _ = source.capture_encoded_frame(&encoded);
                    }
                }
            })
            .expect("failed to spawn screen encoder thread")
    }

    async fn publish_screen_track(
        room: &Arc<Room>,
        init_w: u32,
        init_h: u32,
        initial_preset: ScreenQualityPreset,
        active_preset: Arc<Mutex<ScreenQualityPreset>>,
    ) -> Result<PublishedScreenTrack, String> {
        let spec = initial_preset.spec();
        let target_fps = spec.fps.unwrap_or(120).clamp(15, 144);
        let (probe_w, probe_h) = compute_target_dims(init_w, init_h, initial_preset);

        #[cfg(target_os = "linux")]
        let hw_cand = {
            let bitrate = spec.bitrate_kbps;
            tokio::task::spawn_blocking(move || {
                HwEncoderSession::probe_best(probe_w, probe_h, target_fps, bitrate)
            })
            .await
            .ok()
            .flatten()
        };

        #[cfg(target_os = "linux")]
        if let Some(cand) = hw_cand {
            let source = NativeVideoSource::new_encoded(VideoResolution {
                width: probe_w,
                height: probe_h,
            });
            let track = LocalVideoTrack::create_video_track(
                "screen-share",
                RtcVideoSource::Native(source.clone()),
            );
            let lk_codec = match cand.codec {
                HwCodec::Av1 => VideoCodec::AV1,
                HwCodec::H264 => VideoCodec::H264,
            };
            let publish_opts = TrackPublishOptions {
                source: TrackSource::Screenshare,
                video_codec: lk_codec,
                video_encoder: VideoEncoderBackend::PreEncoded,
                simulcast: false,
                fec: FecProtection::adaptive(),
                video_encoding: Some(VideoEncoding {
                    max_bitrate: u64::from(spec.bitrate_kbps) * 1000,
                    max_framerate: f64::from(target_fps),
                }),
                degradation_preference: Some(DegradationPreference::MaintainFramerateAndResolution),
                ..Default::default()
            };

            let pub_res = room
                .local_participant()
                .publish_track(LocalTrack::Video(track), publish_opts)
                .await
                .map_err(|e| format!("failed to publish GPU screen track: {e}"))?;

            let stop = Arc::new(AtomicBool::new(false));
            let slot: FrameSlot = Arc::new((Mutex::new(None), Condvar::new()));
            let enc_thread =
                spawn_hw_encoder_worker(cand, source, slot.clone(), active_preset, stop.clone());

            let tag: &'static str = match cand.codec {
                HwCodec::Av1 => "GPU AV1",
                HwCodec::H264 => "GPU H.264",
            };
            tracing::info!(
                encoder = cand.element,
                codec = cand.codec.name(),
                "screen share published using hardware GPU PreEncoded passthrough"
            );

            return Ok(PublishedScreenTrack {
                track_sid: pub_res.sid(),
                sink: ScreenFrameSink::PreEncoded {
                    slot: slot.clone(),
                    tag,
                },
                stop,
                wake_slot: Some(slot),
                enc_thread: Some(enc_thread),
            });
        }

        // Automatic fallback: multi-threaded libvpx VP9 (screen-content tuned, instant SetRates,
        // adaptive FEC — never uses webrtc-sys's broken VA-API H.264 wrapper).
        tracing::info!(
            "no verified hardware GPU encoder found; using multi-threaded VP9 screen encoder"
        );
        let source = NativeVideoSource::new(
            VideoResolution {
                width: probe_w,
                height: probe_h,
            },
            true,
        );
        let track = LocalVideoTrack::create_video_track(
            "screen-share",
            RtcVideoSource::Native(source.clone()),
        );
        let publish_opts = TrackPublishOptions {
            source: TrackSource::Screenshare,
            video_codec: VideoCodec::VP9,
            video_encoder: VideoEncoderBackend::Software,
            simulcast: false,
            fec: FecProtection::adaptive(),
            video_encoding: Some(VideoEncoding {
                max_bitrate: u64::from(spec.bitrate_kbps) * 1000,
                max_framerate: f64::from(target_fps),
            }),
            degradation_preference: Some(DegradationPreference::MaintainFramerateAndResolution),
            ..Default::default()
        };

        let pub_res = room
            .local_participant()
            .publish_track(LocalTrack::Video(track), publish_opts)
            .await
            .map_err(|e| format!("failed to publish VP9 screen track: {e}"))?;

        Ok(PublishedScreenTrack {
            track_sid: pub_res.sid(),
            sink: ScreenFrameSink::Vp9Software { source },
            stop: Arc::new(AtomicBool::new(false)),
            wake_slot: None,
            enc_thread: None,
        })
    }

    async fn start_screen_publisher(
        room: Arc<Room>,
        frames: SharedVideoFrames,
        req: &ScreenShareRequest,
        active_preset: Arc<Mutex<ScreenQualityPreset>>,
    ) -> Result<(StopHandle, Option<String>), String> {
        let display = detect_display_backend();
        if display == DisplayBackend::Wayland {
            return start_wayland_screen_publisher(room, frames, req, active_preset).await;
        }
        let handle = start_x11_screen_publisher(room, frames, req, active_preset).await?;
        Ok((handle, req.source_title.clone()))
    }

    async fn start_wayland_screen_publisher(
        room: Arc<Room>,
        frames: SharedVideoFrames,
        req: &ScreenShareRequest,
        active_preset: Arc<Mutex<ScreenQualityPreset>>,
    ) -> Result<(StopHandle, Option<String>), String> {
        if !pipewire::is_available() {
            return Err(
                "PipeWire (libpipewire-0.3.so.0) is required for Wayland screen sharing"
                    .to_string(),
            );
        }

        // 1. Open XDG Desktop Portal ScreenCast session and let the user pick monitor/window
        // BEFORE publishing any LiveKit track (so cancelling leaves the room clean).
        let proxy = Screencast::new()
            .await
            .map_err(|e| format!("XDG ScreenCast portal unavailable: {e}"))?;
        let session = proxy
            .create_session(Default::default())
            .await
            .map_err(|e| format!("Failed to create portal session: {e}"))?;

        let portal_sources = match req.mode {
            ScreenShareMode::Screen => SourceType::MONITOR,
            ScreenShareMode::Window => SourceType::WINDOW,
        };
        proxy
            .select_sources(
                &session,
                SelectSourcesOptions::default()
                    .set_cursor_mode(CursorMode::EMBEDDED)
                    .set_sources(portal_sources)
                    .set_multiple(false)
                    .set_persist_mode(PersistMode::DoNot),
            )
            .await
            .map_err(|e| format!("Portal select_sources failed: {e}"))?
            .response()
            .map_err(|e| format!("Portal select_sources rejected: {e}"))?;

        let start_resp = proxy
            .start(&session, None, StartCastOptions::default())
            .await
            .map_err(|e| format!("Portal start failed: {e}"))?
            .response()
            .map_err(|e| format!("Screen share cancelled: {e}"))?;

        let Some(pw_stream_info) = start_resp.streams().first() else {
            let _ = session.close().await;
            return Err("No screen or window was selected".to_string());
        };
        let node_id = pw_stream_info.pipe_wire_node_id();
        let (init_w, init_h) = pw_stream_info
            .size()
            .map(|(w, h)| (w.max(320) as u32, h.max(240) as u32))
            .unwrap_or_else(|| {
                let s = req.preset.spec();
                (s.width.unwrap_or(1920), s.height.unwrap_or(1080))
            });

        let pw_fd = proxy
            .open_pipe_wire_remote(&session, OpenPipeWireRemoteOptions::default())
            .await
            .map_err(|e| format!("Failed to open PipeWire remote fd: {e}"))?;

        let spec = req.preset.spec();
        let target_fps = spec.fps.unwrap_or(120).clamp(15, 144);

        let published =
            match publish_screen_track(&room, init_w, init_h, req.preset, active_preset.clone())
                .await
            {
                Ok(p) => p,
                Err(e) => {
                    let _ = session.close().await;
                    return Err(e);
                }
            };

        let sink_for_cb = published.sink.clone();
        let frames_for_cb = frames.clone();
        let preset_for_cb = active_preset.clone();
        let capture_started = Instant::now();
        let mut last_sent = Instant::now() - Duration::from_secs(1);
        let mut last_preview = Instant::now() - Duration::from_secs(1);

        let pw_video =
            match PwVideoStream::start(pw_fd, node_id, target_fps, move |w, h, stride, bgra| {
                sink_for_cb.push_bgra(
                    w,
                    h,
                    stride,
                    bgra,
                    &frames_for_cb,
                    &preset_for_cb,
                    capture_started,
                    &mut last_sent,
                    &mut last_preview,
                );
            }) {
                Ok(v) => v,
                Err(e) => {
                    published.stop.store(true, Ordering::Relaxed);
                    if let Some(slot) = &published.wake_slot {
                        slot.1.notify_all();
                    }
                    if let Some(th) = published.enc_thread {
                        let _ = tokio::task::spawn_blocking(move || {
                            let _ = th.join();
                        })
                        .await;
                    }
                    let _ = room
                        .local_participant()
                        .unpublish_track(&published.track_sid)
                        .await;
                    let _ = session.close().await;
                    return Err(e);
                }
            };

        // Brief wait so PipeWire registry can report the window title (for auto per-window audio).
        if req.mode == ScreenShareMode::Window {
            tokio::time::sleep(Duration::from_millis(120)).await;
        }
        let detected_title = pw_video.node_title();

        // Keep the XDG Desktop Portal session alive until `portal_close` fires on shutdown.
        let (close_tx, close_rx) = oneshot::channel::<()>();
        tokio::spawn(async move {
            let _ = close_rx.await;
            let _ = session.close().await;
        });

        Ok((
            StopHandle {
                stop: published.stop,
                wake_slot: published.wake_slot,
                track_sid: Some(published.track_sid),
                task: None,
                thread: published.enc_thread,
                aux_thread: None,
                pw_video: Some(pw_video),
                pw_audio: None,
                pw_mic: None,
                portal_close: Some(close_tx),
            },
            detected_title,
        ))
    }

    async fn start_x11_screen_publisher(
        room: Arc<Room>,
        frames: SharedVideoFrames,
        req: &ScreenShareRequest,
        active_preset: Arc<Mutex<ScreenQualityPreset>>,
    ) -> Result<StopHandle, String> {
        let spec = req.preset.spec();
        let target_fps = spec.fps.unwrap_or(120).clamp(15, 144);
        let init_w = spec.width.unwrap_or(1920);
        let init_h = spec.height.unwrap_or(1080);

        let published =
            publish_screen_track(&room, init_w, init_h, req.preset, active_preset.clone()).await?;

        let stop = published.stop.clone();
        let thread_stop = stop.clone();
        let (init_tx, init_rx) = oneshot::channel::<Result<(), String>>();
        let mode = req.mode;
        let wanted_id = req.source_id;
        let sink_for_cb = published.sink.clone();

        let cap_thread = std::thread::spawn(move || {
            let source_type = match mode {
                ScreenShareMode::Screen => DesktopCaptureSourceType::Screen,
                ScreenShareMode::Window => DesktopCaptureSourceType::Window,
            };
            let mut dc_opts = DesktopCapturerOptions::new(source_type);
            dc_opts.set_include_cursor(true);
            let Some(mut capturer) = DesktopCapturer::new(dc_opts) else {
                let _ = init_tx.send(Err(
                    "DesktopCapturer unavailable on this session".to_string()
                ));
                return;
            };

            let sources = capturer.get_source_list();
            let selected_source = if let Some(target_id) = wanted_id {
                sources.into_iter().find(|s| s.id() == target_id)
            } else {
                sources.into_iter().next()
            };

            let frames_for_cb = frames.clone();
            let preset_for_cb = active_preset.clone();
            let capture_started = Instant::now();
            let mut last_sent = Instant::now() - Duration::from_secs(1);
            let mut last_preview = Instant::now() - Duration::from_secs(1);

            capturer.start_capture(selected_source, move |res| {
                let Ok(frame) = res else {
                    return;
                };
                let w = frame.width();
                let h = frame.height();
                if w <= 0 || h <= 0 {
                    return;
                }
                sink_for_cb.push_bgra(
                    w as u32,
                    h as u32,
                    frame.stride(),
                    frame.data(),
                    &frames_for_cb,
                    &preset_for_cb,
                    capture_started,
                    &mut last_sent,
                    &mut last_preview,
                );
            });

            let _ = init_tx.send(Ok(()));
            let frame_interval = Duration::from_micros(1_000_000 / u64::from(target_fps));
            while !thread_stop.load(Ordering::Relaxed) {
                let tick_start = Instant::now();
                capturer.capture_frame();
                if let Some(wait) = frame_interval.checked_sub(tick_start.elapsed()) {
                    std::thread::sleep(wait);
                }
            }
        });

        match init_rx.await {
            Ok(Ok(())) => Ok(StopHandle {
                stop,
                wake_slot: published.wake_slot,
                track_sid: Some(published.track_sid),
                task: None,
                thread: Some(cap_thread),
                aux_thread: published.enc_thread,
                pw_video: None,
                pw_audio: None,
                pw_mic: None,
                portal_close: None,
            }),
            Ok(Err(e)) => {
                stop.store(true, Ordering::Relaxed);
                if let Some(slot) = &published.wake_slot {
                    slot.1.notify_all();
                }
                if let Some(th) = published.enc_thread {
                    let _ = tokio::task::spawn_blocking(move || {
                        let _ = th.join();
                    })
                    .await;
                }
                let _ = room
                    .local_participant()
                    .unpublish_track(&published.track_sid)
                    .await;
                Err(e)
            }
            Err(_) => {
                stop.store(true, Ordering::Relaxed);
                if let Some(slot) = &published.wake_slot {
                    slot.1.notify_all();
                }
                if let Some(th) = published.enc_thread {
                    let _ = tokio::task::spawn_blocking(move || {
                        let _ = th.join();
                    })
                    .await;
                }
                let _ = room
                    .local_participant()
                    .unpublish_track(&published.track_sid)
                    .await;
                Err("Screen capture thread exited unexpectedly".to_string())
            }
        }
    }

    async fn start_webcam_publisher(
        room: Arc<Room>,
        frames: SharedVideoFrames,
    ) -> Result<StopHandle, String> {
        let source = NativeVideoSource::new(
            VideoResolution {
                width: 1280,
                height: 720,
            },
            false,
        );
        let track =
            LocalVideoTrack::create_video_track("webcam", RtcVideoSource::Native(source.clone()));

        let publish_opts = TrackPublishOptions {
            source: TrackSource::Camera,
            video_codec: VideoCodec::VP9,
            video_encoder: VideoEncoderBackend::Software,
            simulcast: false,
            fec: FecProtection::adaptive(),
            video_encoding: Some(VideoEncoding {
                max_bitrate: 4_000_000,
                max_framerate: 60.0,
            }),
            degradation_preference: Some(DegradationPreference::MaintainFramerateAndResolution),
            ..Default::default()
        };

        let pub_res = room
            .local_participant()
            .publish_track(LocalTrack::Video(track), publish_opts)
            .await
            .map_err(|e| format!("failed to publish webcam track: {e}"))?;

        let stop = Arc::new(AtomicBool::new(false));
        let thread_stop = stop.clone();
        let (init_tx, init_rx) = oneshot::channel::<Result<(), String>>();

        let thread = std::thread::spawn(move || {
            let mut opened = None;
            for idx in 0..8usize {
                if let Ok(dev) = V4lDevice::new(idx)
                    && let Ok(caps) = dev.query_caps()
                    && caps
                        .capabilities
                        .contains(v4l::capability::Flags::VIDEO_CAPTURE)
                {
                    opened = Some(dev);
                    break;
                }
            }
            let Some(dev) = opened else {
                let _ = init_tx.send(Err("No V4L2 webcam found at /dev/video0..7".to_string()));
                return;
            };

            let mut fmt = match dev.format() {
                Ok(f) => f,
                Err(e) => {
                    let _ = init_tx.send(Err(format!("Failed to query webcam format: {e}")));
                    return;
                }
            };
            fmt.width = 1280;
            fmt.height = 720;
            fmt.fourcc = FourCC::new(b"MJPG");
            let fmt = match dev.set_format(&fmt) {
                Ok(f) => f,
                Err(_) => {
                    fmt.fourcc = FourCC::new(b"YUYV");
                    match dev.set_format(&fmt) {
                        Ok(f) => f,
                        Err(e) => {
                            let _ = init_tx.send(Err(format!("Failed to set webcam format: {e}")));
                            return;
                        }
                    }
                }
            };

            let mut stream = match MmapStream::with_buffers(&dev, V4lBufType::VideoCapture, 4) {
                Ok(s) => s,
                Err(e) => {
                    let _ = init_tx.send(Err(format!("Failed to start webcam stream: {e}")));
                    return;
                }
            };

            let _ = init_tx.send(Ok(()));
            let w = fmt.width;
            let h = fmt.height;
            let is_mjpg = fmt.fourcc == FourCC::new(b"MJPG");
            let cam_started = Instant::now();

            while !thread_stop.load(Ordering::Relaxed) {
                let Ok((buf, _meta)) = stream.next() else {
                    std::thread::sleep(Duration::from_millis(10));
                    continue;
                };
                let bgra_opt: Option<(u32, u32, Vec<u8>)> = if is_mjpg {
                    image::load_from_memory_with_format(buf, image::ImageFormat::Jpeg)
                        .ok()
                        .map(|img| {
                            let rgba = img.to_rgba8();
                            let (iw, ih) = rgba.dimensions();
                            let mut bgra = rgba.into_raw();
                            for px in bgra.as_chunks_mut::<4>().0 {
                                px.swap(0, 2);
                            }
                            (iw, ih, bgra)
                        })
                } else {
                    Some((w, h, yuyv_to_bgra(buf, w, h)))
                };

                let Some((fw, fh, bgra)) = bgra_opt else {
                    continue;
                };
                if fw == 0 || fh == 0 || bgra.len() < (fw * fh * 4) as usize {
                    continue;
                }

                let mut i420 = I420Buffer::new(fw, fh);
                let (sy, su, sv) = i420.strides();
                let (dy, du, dv) = i420.data_mut();
                yuv_helper::argb_to_i420(
                    &bgra,
                    fw * 4,
                    dy,
                    sy,
                    du,
                    su,
                    dv,
                    sv,
                    fw as i32,
                    fh as i32,
                );
                source.capture_frame(&VideoFrame {
                    rotation: VideoRotation::VideoRotation0,
                    timestamp_us: cam_started.elapsed().as_micros() as i64,
                    frame_metadata: None,
                    buffer: i420,
                });

                let seq = FRAME_SEQ.fetch_add(1, Ordering::Relaxed);
                if let Ok(mut map) = frames.lock() {
                    map.insert(
                        "local:cam".to_string(),
                        VideoTileFrame {
                            id: "local:cam".to_string(),
                            label: "You (Camera)".to_string(),
                            is_screen: false,
                            width: fw,
                            height: fh,
                            bgra,
                            seq,
                        },
                    );
                }
            }
        });

        match init_rx.await {
            Ok(Ok(())) => Ok(StopHandle {
                stop,
                wake_slot: None,
                track_sid: Some(pub_res.sid()),
                task: None,
                thread: Some(thread),
                aux_thread: None,
                pw_video: None,
                pw_audio: None,
                pw_mic: None,
                portal_close: None,
            }),
            Ok(Err(e)) => {
                let _ = room
                    .local_participant()
                    .unpublish_track(&pub_res.sid())
                    .await;
                Err(e)
            }
            Err(_) => {
                let _ = room
                    .local_participant()
                    .unpublish_track(&pub_res.sid())
                    .await;
                Err("Webcam capture thread exited unexpectedly".to_string())
            }
        }
    }

    fn yuyv_to_bgra(yuyv: &[u8], width: u32, height: u32) -> Vec<u8> {
        let pixels = (width as usize) * (height as usize);
        let mut out = vec![0u8; pixels * 4];
        let pairs = (pixels / 2).min(yuyv.len() / 4);
        for i in 0..pairs {
            let y0 = i32::from(yuyv[i * 4]);
            let u = i32::from(yuyv[i * 4 + 1]) - 128;
            let y1 = i32::from(yuyv[i * 4 + 2]);
            let v = i32::from(yuyv[i * 4 + 3]) - 128;

            for (offset, y) in [(0usize, y0), (4usize, y1)] {
                let c = y - 16;
                let r = ((298 * c + 409 * v + 128) >> 8).clamp(0, 255) as u8;
                let g = ((298 * c - 100 * u - 208 * v + 128) >> 8).clamp(0, 255) as u8;
                let b = ((298 * c + 516 * u + 128) >> 8).clamp(0, 255) as u8;
                let idx = i * 8 + offset;
                out[idx] = b;
                out[idx + 1] = g;
                out[idx + 2] = r;
                out[idx + 3] = 255;
            }
        }
        out
    }
}

#[cfg(not(feature = "livekit-rtc"))]
mod stub {
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};

    use super::{
        AudioAppInfo, CallSnapshot, CaptureSourceInfo, ScreenShareMode, ScreenShareRequest,
        SharedVideoFrames, VideoTileFrame,
    };
    use crate::{AudioSettings, ScreenQualityPreset};

    pub fn list_capture_sources(_mode: ScreenShareMode) -> Vec<CaptureSourceInfo> {
        Vec::new()
    }

    pub fn list_audio_apps() -> Vec<AudioAppInfo> {
        Vec::new()
    }

    pub struct LiveCallSession {
        snapshot: Arc<Mutex<CallSnapshot>>,
        frames: SharedVideoFrames,
    }

    impl LiveCallSession {
        pub async fn connect(
            _livekit_url: &str,
            _livekit_token: &str,
            _e2ee_key_b64: &str,
            room_name: &str,
            _audio_settings: AudioSettings,
            initial_preset: ScreenQualityPreset,
        ) -> Result<Self, String> {
            Ok(Self {
                snapshot: Arc::new(Mutex::new(CallSnapshot {
                    connected: true,
                    room_name: room_name.to_string(),
                    e2ee_active: true,
                    active_preset: initial_preset,
                    status_text: "Connected (stub build without livekit-rtc)".to_string(),
                    ..CallSnapshot::default()
                })),
                frames: Arc::new(Mutex::new(HashMap::new())),
            })
        }

        pub fn snapshot(&self) -> CallSnapshot {
            self.snapshot.lock().map(|s| s.clone()).unwrap_or_default()
        }

        pub fn shared_snapshot(&self) -> Arc<Mutex<CallSnapshot>> {
            self.snapshot.clone()
        }

        pub fn shared_frames(&self) -> SharedVideoFrames {
            self.frames.clone()
        }

        pub fn latest_frames(&self) -> Vec<VideoTileFrame> {
            Vec::new()
        }

        pub fn set_mic_enabled(&self, _enabled: bool) {}

        pub fn set_mic_volume(&mut self, _percent: u8) {}

        pub fn set_call_volume(&mut self, _percent: u16) {}

        pub fn set_noise_suppression_level(&mut self, _level: u8) {}

        pub fn set_screen_preset_live(&mut self, preset: ScreenQualityPreset) {
            if let Ok(mut s) = self.snapshot.lock() {
                s.active_preset = preset;
            }
        }

        pub async fn set_cam_enabled(&mut self, enabled: bool) -> Result<(), String> {
            if let Ok(mut s) = self.snapshot.lock() {
                s.cam_enabled = enabled;
            }
            Ok(())
        }

        pub async fn stop_screen_sharing(&mut self) {
            if let Ok(mut s) = self.snapshot.lock() {
                s.screen_sharing = false;
                s.screen_audio_enabled = false;
            }
        }

        pub async fn start_screen_sharing(
            &mut self,
            req: ScreenShareRequest,
        ) -> Result<(), String> {
            if let Ok(mut s) = self.snapshot.lock() {
                s.screen_sharing = true;
                s.screen_audio_enabled = req.capture_audio;
                s.screen_mode = req.mode;
                s.active_preset = req.preset;
            }
            Ok(())
        }

        pub async fn disconnect(self) {}
    }
}

#[cfg(feature = "livekit-rtc")]
pub use live::{LiveCallSession, list_audio_apps, list_capture_sources};
#[cfg(not(feature = "livekit-rtc"))]
pub use stub::{LiveCallSession, list_audio_apps, list_capture_sources};
