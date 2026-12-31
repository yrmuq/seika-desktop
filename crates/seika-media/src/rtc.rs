use std::collections::HashMap;
use std::sync::atomic::{AtomicU16, Ordering};
use std::sync::{Arc, Mutex};

type StreamLevel = Arc<AtomicU16>;

#[derive(Clone, Default)]
pub struct StreamVolumes(Arc<Mutex<HashMap<String, StreamLevel>>>);

impl StreamVolumes {
    fn level(&self, sender: &str) -> StreamLevel {
        let mut levels = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(level) = levels.get(sender) {
            return level.clone();
        }
        let level = Arc::new(AtomicU16::new(100));
        levels.insert(sender.into(), level.clone());
        level
    }

    pub fn get(&self, sender: &str) -> u16 {
        self.level(sender).load(Ordering::Relaxed)
    }

    pub fn set(&self, sender: &str, percent: u16) {
        self.level(sender)
            .store(percent.min(200), Ordering::Relaxed);
    }
}

use crate::ScreenQualityPreset;
#[derive(Default)]
pub struct VoicePosition {
    pub paused: bool,
    pub seek: Option<u32>,
    pub elapsed_ms: u32,
    pub speed: u8,
}
#[derive(Clone, Copy)]
pub struct VoiceShape {
    pub peaks: [u8; 40],
    pub duration_ms: u32,
}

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
    pub target_fps: u32,
    pub capture_audio: bool,
    pub audio_target: ScreenAudioTarget,
}

#[cfg(any(feature = "livekit-rtc", test))]
#[derive(Debug, PartialEq)]
enum AudioRoute {
    System,
    Stream(String),
    Process(u32),
}

#[cfg(any(feature = "livekit-rtc", test))]
impl ScreenShareRequest {
    fn audio_route(
        &self,
        detected_title: Option<&str>,
        apps: impl FnOnce() -> Vec<AudioAppInfo>,
    ) -> Option<AudioRoute> {
        let process = |pid: u32| (pid > 0).then_some(AudioRoute::Process(pid));
        let stream = |serial: &str| {
            (!serial.is_empty() && serial.len() < 64).then(|| AudioRoute::Stream(serial.to_owned()))
        };
        match &self.audio_target {
            ScreenAudioTarget::System => Some(AudioRoute::System),
            ScreenAudioTarget::App { pid, serial, .. } => match serial {
                Some(id) => stream(id),
                None => process((*pid)?),
            },
            ScreenAudioTarget::Auto if self.mode == ScreenShareMode::Screen => {
                Some(AudioRoute::System)
            }
            ScreenAudioTarget::Auto => {
                if let Some(pid) = self.source_pid {
                    return process(pid);
                }
                let title = detected_title.or(self.source_title.as_deref())?.trim();
                if title.is_empty() {
                    return None;
                }
                let mut matches = apps().into_iter().filter(|app| {
                    [&app.app_name, &app.binary, &app.media_name]
                        .iter()
                        .any(|label| label.eq_ignore_ascii_case(title))
                });
                let app = matches.next()?;
                if matches.next().is_some() {
                    return None;
                }
                stream(&app.serial).or_else(|| process(app.pid))
            }
        }
    }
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

impl VideoTileFrame {
    /// Move the pixels to the renderer exactly once. Keep the track present between frames.
    pub fn take_pending(&mut self) -> Option<Self> {
        if self.bgra.is_empty() {
            return None;
        }
        let bgra = std::mem::take(&mut self.bgra);
        Some(Self {
            bgra,
            ..self.clone()
        })
    }
}

#[derive(Clone, Copy, Debug)]
pub struct VoiceLevel {
    pub measured: std::time::Instant,
    pub rms: f32,
}

#[cfg(any(feature = "livekit-rtc", test))]
fn mic_rms(samples: &[i16]) -> f32 {
    let sum: f32 = samples
        .iter()
        .map(|&s| {
            let v = f32::from(s) / 32768.;
            v * v
        })
        .sum();
    (sum / samples.len().max(1) as f32).sqrt()
}

// Keep brief syllables between UI updates without locking the snapshot for every packet.
#[cfg(any(feature = "livekit-rtc", test))]
#[derive(Default)]
struct VoiceMeter {
    peak: f32,
    frames: u8,
}

#[cfg(any(feature = "livekit-rtc", test))]
impl VoiceMeter {
    fn sample(&mut self, rms: f32, started: bool) -> Option<VoiceLevel> {
        self.peak = if started { rms } else { self.peak.max(rms) };
        self.frames += 1;
        if !started && self.frames < 3 {
            return None;
        }
        let rms = std::mem::take(self).peak;
        Some(VoiceLevel {
            measured: std::time::Instant::now(),
            rms,
        })
    }
}

#[derive(Debug, Clone)]
pub struct CallParticipantInfo {
    pub identity: String,
    pub name: String,
    pub has_audio: bool,
    pub has_video: bool,
    pub has_screen: bool,
    pub is_speaking: bool,
    pub voice_level: Option<VoiceLevel>,
    pub mic_muted: bool,
    pub output_muted: bool,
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
    pub active_fps: u32,
    pub local_speaking: bool,
    pub local_voice_level: Option<VoiceLevel>,
    pub hidden_screen_senders: Vec<String>,
    pub remote_stop_screen_requested: bool,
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
            active_fps: 120,
            local_speaking: false,
            local_voice_level: None,
            hidden_screen_senders: Vec::new(),
            remote_stop_screen_requested: false,
            status_text: "Idle".to_string(),
            error_text: None,
        }
    }
}

pub type SharedVideoFrames = Arc<Mutex<HashMap<String, VideoTileFrame>>>;

#[derive(Debug, PartialEq, Eq)]
pub enum CallConnectError {
    InvalidKey,
    Connection,
    Audio,
}

#[cfg(test)]
mod frame_tests {
    use super::*;

    #[test]
    fn voice_meter_preserves_brief_peaks_and_resets_on_start() {
        assert_eq!(mic_rms(&[0; 960]), 0.);
        assert_eq!(mic_rms(&[-16384, 16384]), 0.5);
        let mut meter = VoiceMeter::default();
        assert_eq!(meter.sample(0.1, true).unwrap().rms, 0.1);
        assert!(meter.sample(0.4, false).is_none());
        assert!(meter.sample(0.2, false).is_none());
        assert_eq!(meter.sample(0.0, false).unwrap().rms, 0.4);
        assert!(meter.sample(0.8, false).is_none());
        assert_eq!(meter.sample(0.1, true).unwrap().rms, 0.1);
    }

    #[test]
    fn audio_selection_never_broadens_without_consent() {
        let mut req = ScreenShareRequest {
            mode: ScreenShareMode::Window,
            source_id: None,
            source_title: None,
            source_pid: None,
            preset: ScreenQualityPreset::High,
            target_fps: 60,
            capture_audio: true,
            audio_target: ScreenAudioTarget::Auto,
        };
        let player = AudioAppInfo {
            node_id: 1,
            serial: "123".into(),
            pid: 7,
            app_name: "Player".into(),
            binary: String::new(),
            media_name: String::new(),
        };
        assert_eq!(req.audio_route(None, || panic!()), None);
        assert_eq!(
            req.audio_route(Some("Player Plus"), || vec![player.clone()]),
            None
        );
        assert_eq!(
            req.audio_route(Some("Player"), || vec![player.clone(), player.clone()]),
            None
        );
        assert_eq!(
            req.audio_route(Some("Player"), || vec![player]),
            Some(AudioRoute::Stream("123".into()))
        );
        req.source_pid = Some(42);
        assert_eq!(
            req.audio_route(Some("Player"), || panic!()),
            Some(AudioRoute::Process(42))
        );
        req.audio_target = ScreenAudioTarget::App {
            pid: Some(7),
            serial: Some("55".into()),
            app_name: Some("Player".into()),
        };
        assert_eq!(
            req.audio_route(None, || panic!()),
            Some(AudioRoute::Stream("55".into()))
        );
        req.audio_target = ScreenAudioTarget::System;
        assert_eq!(req.audio_route(None, || panic!()), Some(AudioRoute::System));
    }

    #[test]
    fn taking_a_frame_keeps_the_track_without_copying_pixels() {
        let mut track = VideoTileFrame {
            id: "alice:screen".into(),
            label: "Alice".into(),
            is_screen: true,
            width: 1,
            height: 1,
            bgra: vec![0, 0, 0, 255],
            seq: 42,
        };
        let pixels = track.bgra.as_ptr();
        let frame = track.take_pending().unwrap();
        assert_eq!(frame.bgra.as_ptr(), pixels);
        assert_eq!(track.id, frame.id);
        assert!(track.take_pending().is_none());
        track.bgra = vec![1, 2, 3, 255];
        track.seq += 1;
        assert_eq!(track.take_pending().unwrap().seq, 43);
    }
}

#[cfg(any(feature = "livekit-rtc", test))]
#[path = "pacing.rs"]
mod pacing;

#[cfg(feature = "livekit-rtc")]
mod live {
    use super::pacing::FramePacer;
    use std::borrow::Cow;
    use std::collections::{HashMap, VecDeque};
    use std::process::Command;
    use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, Ordering};
    use std::sync::{Arc, Condvar, Mutex};
    use std::time::{Duration, Instant};

    use super::{
        AudioAppInfo, AudioRoute, CallParticipantInfo, CallSnapshot, CaptureSourceInfo,
        ScreenShareMode, ScreenShareRequest, SharedVideoFrames, VideoTileFrame,
    };
    use crate::audio_dsp::{
        RNNOISE_FRAME_SIZE, StudioNoiseSuppressor, StudioVoiceLeveler, mic_trim_gain,
        playback_gain, soft_limit,
    };
    #[cfg(target_os = "linux")]
    use crate::gst_hw_enc::{HwCodec, HwEncoderCandidate, HwEncoderSession};
    use crate::pipewire::{self, PwAudioStream, PwMicStream, PwPlayoutStream, PwVideoStream};
    use crate::{AudioSettings, DisplayBackend, ScreenQualityPreset, detect_display_backend};
    use ashpd::desktop::PersistMode;
    use ashpd::desktop::screencast::{
        CursorMode, OpenPipeWireRemoteOptions, Screencast, SelectSourcesOptions, SourceType,
        StartCastOptions,
    };
    use base64::Engine;
    use base64::engine::general_purpose::STANDARD;
    use cpal::traits::{DeviceTrait, StreamTrait};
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
        CaptureError, DesktopCaptureSourceType, DesktopCapturer, DesktopCapturerOptions,
    };
    use livekit::webrtc::native::yuv_helper;
    use livekit::webrtc::prelude::{
        AudioFrame, AudioSourceOptions, I420Buffer, RtcAudioSource, RtcVideoSource, VideoBuffer,
        VideoFrame, VideoResolution, VideoRotation,
    };
    use livekit::webrtc::video_frame::{EncodedFrameType, EncodedVideoCodec, EncodedVideoFrame};
    use livekit::webrtc::video_source::native::NativeVideoSource;
    use livekit::webrtc::video_stream::native::NativeVideoStream;
    use tokio::sync::{oneshot, watch};
    use tokio::task::JoinHandle;

    const AUDIO_SAMPLE_RATE: u32 = 48_000;
    const AUDIO_CHANNELS: u32 = 2;
    const STUDIO_OPUS_BITRATE_BPS: u64 = 510_000;
    const JITTER_PREFILL_FRAMES: usize = 1_440; // 30 ms stereo prefill at 48 kHz
    const MAX_TRACK_FRAMES: usize = 4_800; // 100 ms max cap (keeps latency < 40 ms)

    static FRAME_SEQ: AtomicU64 = AtomicU64::new(1);

    struct AudioTrackBuffer {
        stream_level: Option<super::StreamLevel>,
        frames: VecDeque<[i16; 2]>,
        primed: bool,
        last_frame: [f32; 2],
        underrun_frames: u32,
    }

    impl AudioTrackBuffer {
        fn new() -> Self {
            Self {
                stream_level: None,
                frames: VecDeque::with_capacity(MAX_TRACK_FRAMES),
                primed: false,
                last_frame: [0.0, 0.0],
                underrun_frames: 0,
            }
        }

        fn push(&mut self, frames: impl Iterator<Item = [i16; 2]>) {
            for pair in frames {
                if self.frames.len() >= MAX_TRACK_FRAMES {
                    self.frames.pop_front();
                }
                self.frames.push_back(pair);
            }
            self.primed |= self.frames.len() >= JITTER_PREFILL_FRAMES;
        }
    }

    type SharedAudioMixer = Arc<Mutex<HashMap<String, AudioTrackBuffer>>>;
    type RemoteTaskMap = Arc<Mutex<HashMap<String, tokio::task::AbortHandle>>>;

    fn receive_screen_audio(
        decoders: &mut HashMap<String, opus::Decoder>,
        mixer: &SharedAudioMixer,
        levels: &super::StreamVolumes,
        id: &str,
        packet: &[u8],
    ) {
        if !(1..=1275).contains(&packet.len()) {
            return;
        }
        let decoder = match decoders.entry(id.to_owned()) {
            std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
            std::collections::hash_map::Entry::Vacant(e) => {
                let Ok(decoder) = opus::Decoder::new(AUDIO_SAMPLE_RATE, opus::Channels::Mono)
                else {
                    return;
                };
                e.insert(decoder)
            }
        };
        let mut pcm = [0; 960];
        if let Ok(960) = decoder.decode(packet, &mut pcm, false)
            && let Ok(mut tracks) = mixer.lock()
        {
            let buffer = tracks
                .entry(format!("{id}:mobile-audio"))
                .or_insert_with(|| AudioTrackBuffer {
                    stream_level: Some(levels.level(id)),
                    ..AudioTrackBuffer::new()
                });
            buffer.push(pcm.into_iter().map(|sample| [sample, sample]));
        }
    }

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
            } else {
                // Smooth exponential decay on brief jitter underruns (zero clicks/pops)
                tb.last_frame[0] *= 0.94;
                tb.last_frame[1] *= 0.94;
                tb.underrun_frames = tb.underrun_frames.saturating_add(1);
                if tb.underrun_frames > 480 {
                    tb.primed = false;
                    tb.last_frame = [0.0, 0.0];
                }
            }
            let gain = tb.stream_level.as_ref().map_or(vol_gain, |level| {
                playback_gain(level.load(Ordering::Relaxed))
            });
            sum_l += tb.last_frame[0] * gain;
            sum_r += tb.last_frame[1] * gain;
        }
        [soft_limit(sum_l), soft_limit(sum_r)]
    }

    struct AudioDevice<T> {
        pipewire: Option<T>,
        close: Option<oneshot::Sender<()>>,
        worker: Option<std::thread::JoinHandle<()>>,
    }

    impl<T> AudioDevice<T> {
        async fn pipewire(stream: T, ready: oneshot::Receiver<()>) -> Result<Self, String> {
            await_audio_ready(ready).await?;
            Ok(Self {
                pipewire: Some(stream),
                close: None,
                worker: None,
            })
        }

        async fn cpal(
            open: impl FnOnce() -> Option<(cpal::Stream, oneshot::Receiver<()>)> + Send + 'static,
        ) -> Result<Self, String> {
            let (started, ready) = oneshot::channel();
            let (close, wait) = oneshot::channel();
            let worker = std::thread::Builder::new()
                .name("seika-audio".into())
                .spawn(move || {
                    if let Some((_stream, first_frame)) = open()
                        && started.send(first_frame).is_ok()
                    {
                        let _ = wait.blocking_recv();
                    }
                })
                .map_err(|error| error.to_string())?;
            let first_frame = await_audio_ready(ready).await?;
            await_audio_ready(first_frame).await?;
            Ok(Self {
                pipewire: None,
                close: Some(close),
                worker: Some(worker),
            })
        }

        async fn shutdown(self) {
            drop(self.pipewire);
            drop(self.close);
            if let Some(worker) = self.worker {
                let _ = tokio::task::spawn_blocking(move || worker.join()).await;
            }
        }
    }

    async fn await_audio_ready<T>(ready: oneshot::Receiver<T>) -> Result<T, String> {
        tokio::time::timeout(Duration::from_secs(4), ready)
            .await
            .map_err(|_| "Audio device startup timed out")?
            .map_err(|_| "Audio device could not start".to_string())
    }

    struct MicTrack {
        track: StopHandle,
        input: AudioDevice<PwMicStream>,
        feed: tokio::sync::mpsc::Sender<Vec<i16>>,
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

    #[derive(Default)]
    struct VideoTasks(HashMap<String, (TrackSid, JoinHandle<()>)>);
    impl VideoTasks {
        async fn stop(&mut self, key: &str) {
            if let Some((_, task)) = self.0.remove(key) {
                task.abort();
                let _ = task.await;
            }
        }
    }
    impl Drop for VideoTasks {
        fn drop(&mut self) {
            for (_, task) in self.0.values() {
                task.abort();
            }
        }
    }

    struct ActiveShare {
        end: watch::Sender<bool>,
        cleanup: JoinHandle<()>,
    }

    impl Drop for ActiveShare {
        fn drop(&mut self) {
            self.end.send_replace(true);
        }
    }

    pub struct PreparedShare {
        request: ScreenShareRequest,
        end: watch::Sender<bool>,
        portal: Option<PortalSource>,
    }

    struct PortalSource {
        fd: std::os::fd::OwnedFd,
        node_id: u32,
        size: (u32, u32),
        close: oneshot::Sender<()>,
    }

    impl ScreenShareRequest {
        pub async fn prepare(self) -> Result<PreparedShare, String> {
            let end = watch::Sender::new(false);
            let portal = if detect_display_backend() == DisplayBackend::Wayland {
                Some(select_portal_source(&self, end.clone()).await?)
            } else {
                if self.source_id.is_none() {
                    return Err("Missing capture source".into());
                }
                None
            };
            Ok(PreparedShare {
                request: self,
                end,
                portal,
            })
        }
    }

    pub struct LiveCallSession {
        pub stream_volumes: super::StreamVolumes,
        room: Arc<Room>,
        room_events_task: JoinHandle<()>,
        indicators: tokio::sync::watch::Sender<[bool; 2]>,
        mixer: SharedAudioMixer,
        audio_stop: Arc<AtomicBool>,
        mic_enabled: Arc<AtomicBool>,
        mic_gain_x100: Arc<AtomicU32>,
        call_volume_x100: Arc<AtomicU32>,
        ns_level: Arc<AtomicU8>,
        click_suppression: Arc<AtomicU8>,
        local_speaking: Arc<AtomicBool>,
        audio_settings: AudioSettings,
        mic_handle: Option<MicTrack>,
        cam_handle: Option<StopHandle>,
        share: Option<ActiveShare>,
        active_screen_preset: Arc<Mutex<ScreenQualityPreset>>,
        active_screen_fps: Arc<AtomicU32>,
        frames: SharedVideoFrames,
        snapshot: Arc<Mutex<CallSnapshot>>,
        playout: Option<AudioDevice<PwPlayoutStream>>,
    }

    fn call_key(encoded: &str) -> Result<Vec<u8>, super::CallConnectError> {
        STANDARD
            .decode(encoded.trim())
            .ok()
            .filter(|key| key.len() == 32)
            .ok_or(super::CallConnectError::InvalidKey)
    }

    impl LiveCallSession {
        pub async fn connect(
            livekit_url: &str,
            livekit_token: &str,
            e2ee_key_b64: &str,
            room_name: &str,
            audio_settings: AudioSettings,
            initial_preset: ScreenQualityPreset,
        ) -> Result<Self, super::CallConnectError> {
            let key = call_key(e2ee_key_b64)?;
            let _ = livekit::webrtc::enable_zero_playout_delay();

            let mut options = RoomOptions::default();
            options.auto_subscribe = true;
            options.adaptive_stream = false;
            options.dynacast = true;

            options.encryption = Some(E2eeOptions {
                encryption_type: EncryptionType::Gcm,
                key_provider: KeyProvider::with_shared_key(KeyProviderOptions::default(), key),
            });

            let (room, mut events) = Room::connect(livekit_url, livekit_token, options)
                .await
                .map_err(|_| super::CallConnectError::Connection)?;
            let room = Arc::new(room);

            let initial_fps = initial_preset.spec().fps.unwrap_or(120).clamp(30, 144);
            let frames: SharedVideoFrames = Arc::new(Mutex::new(HashMap::new()));
            let snapshot = Arc::new(Mutex::new(CallSnapshot {
                connected: true,
                room_name: room_name.to_string(),
                e2ee_active: true,
                participants: Vec::new(),
                mic_enabled: true,
                cam_enabled: false,
                screen_sharing: false,
                screen_audio_enabled: false,
                screen_mode: ScreenShareMode::Screen,
                active_preset: initial_preset,
                active_fps: initial_fps,
                local_speaking: false,
                local_voice_level: None,
                hidden_screen_senders: Vec::new(),
                remote_stop_screen_requested: false,
                status_text: "Connected".to_string(),
                error_text: None,
            }));

            let audio_stop = Arc::new(AtomicBool::new(false));
            let call_volume_x100 = Arc::new(AtomicU32::new(u32::from(
                audio_settings.call_volume_percent.min(200),
            )));
            let mixer_tracks: SharedAudioMixer = Arc::new(Mutex::new(HashMap::new()));
            let remote_audio_tasks: RemoteTaskMap = Arc::new(Mutex::new(HashMap::new()));

            let playout =
                match start_audio_playout(mixer_tracks.clone(), call_volume_x100.clone()).await {
                    Ok(playout) => playout,
                    Err(_) => {
                        let _ = room.close().await;
                        return Err(super::CallConnectError::Audio);
                    }
                };

            let ev_frames = frames.clone();
            let ev_snapshot = snapshot.clone();
            let ev_mixer = mixer_tracks.clone();
            let stream_volumes = super::StreamVolumes::default();
            let ev_volumes = stream_volumes.clone();
            let ev_audio_tasks = remote_audio_tasks.clone();
            let ev_audio_stop = audio_stop.clone();

            // Announce only the two mute flags. Never expose the user's volume level.
            let (indicators, mut updates) =
                tokio::sync::watch::channel([false, audio_settings.call_volume_percent == 0]);
            let relay = indicators.clone();
            let status_room = Arc::downgrade(&room);
            tokio::spawn(async move {
                loop {
                    let [mic, output] = *updates.borrow_and_update();
                    let Some(room) = status_room.upgrade() else {
                        break;
                    };
                    let packet = DataPacket {
                        payload: vec![mic.into(), output.into()],
                        topic: Some("seika-audio".into()),
                        reliable: true,
                        destination_identities: vec![],
                    };
                    let _ = room.local_participant().publish_data(packet).await;
                    drop(room);
                    tokio::select! {
                        result=updates.changed()=>if result.is_err(){break;},
                        _=tokio::time::sleep(Duration::from_secs(15))=>{}
                    }
                }
            });
            let room_events_task = tokio::spawn(async move {
                let mut videos = VideoTasks::default();
                let mut screen_decoders = HashMap::new();
                while let Some(event) = events.recv().await {
                    let unpublished = matches!(&event, RoomEvent::TrackUnpublished { .. });
                    match event {
                        RoomEvent::Reconnected => relay.send_modify(|_| {}),
                        RoomEvent::ParticipantConnected(p) => {
                            relay.send_modify(|_| {});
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
                                    is_speaking: false,
                                    voice_level: None,
                                    mic_muted: false,
                                    output_muted: false,
                                });
                            }
                        }
                        RoomEvent::ParticipantDisconnected(p) => {
                            let id = p.identity().0.clone();
                            let prefix = format!("{id}:");
                            videos.stop(&format!("{id}:screen")).await;
                            videos.stop(&format!("{id}:cam")).await;
                            if let Ok(mut s) = ev_snapshot.lock() {
                                s.participants.retain(|x| x.identity != id);
                                s.hidden_screen_senders.retain(|x| x != &id);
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
                                screen_decoders.remove(&id);
                            }
                            crate::sound_cues::play_leave_chime();
                        }
                        RoomEvent::DataReceived {
                            payload,
                            topic,
                            participant: Some(sender),
                            ..
                        } => {
                            if topic.as_deref() == Some("seika-screen-opus-v1") {
                                let id = sender.identity().0;
                                if sender.is_encrypted()
                                    && ev_snapshot.lock().is_ok_and(|s| {
                                        !s.hidden_screen_senders.contains(&id)
                                            && s.participants
                                                .iter()
                                                .any(|p| p.identity == id && p.has_screen)
                                    })
                                    && !sender
                                        .track_publications()
                                        .values()
                                        .any(|p| p.source() == TrackSource::ScreenshareAudio)
                                {
                                    receive_screen_audio(
                                        &mut screen_decoders,
                                        &ev_mixer,
                                        &ev_volumes,
                                        &id,
                                        &payload,
                                    );
                                }
                                continue;
                            }
                            if topic.as_deref() == Some("seika-audio")
                                && let [mic @ 0..=1, output @ 0..=1] = payload.as_slice()
                                && let Ok(mut s) = ev_snapshot.lock()
                                && let Some(peer) = s
                                    .participants
                                    .iter_mut()
                                    .find(|p| p.identity == sender.identity().0)
                            {
                                peer.mic_muted = *mic != 0;
                                peer.output_muted = *output != 0;
                            }
                            if topic.as_deref() == Some("seika-ctrl")
                                && payload.as_slice() == b"seika:stop_screen"
                                && let Ok(mut s) = ev_snapshot.lock()
                                && let [peer] = s.participants.as_slice()
                                && peer.identity == sender.identity().0
                                && s.screen_sharing
                            {
                                s.remote_stop_screen_requested = true;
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
                                    let is_mic_track = matches!(source, TrackSource::Microphone);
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
                                                is_speaking: false,
                                                voice_level: None,
                                                mic_muted: false,
                                                output_muted: false,
                                            });
                                        }
                                    }
                                    let mut stream = NativeAudioStream::new(
                                        audio_track.rtc_track(),
                                        AUDIO_SAMPLE_RATE as i32,
                                        AUDIO_CHANNELS as i32,
                                    );
                                    let stream_level = (source == TrackSource::ScreenshareAudio)
                                        .then(|| ev_volumes.level(&pid));
                                    let mixer = ev_mixer.clone();
                                    let stop_flag = ev_audio_stop.clone();
                                    let key_for_task = track_key.clone();
                                    let tasks_ref = ev_audio_tasks.clone();
                                    let snap_ref = ev_snapshot.clone();
                                    let pid_for_task = pid.clone();
                                    let join_handle = tokio::spawn(async move {
                                        let mut speak_hold: u8 = 0;
                                        let mut was_speaking = false;
                                        let mut meter = super::VoiceMeter::default();
                                        while let Some(frame) = stream.next().await {
                                            if stop_flag.load(Ordering::Relaxed) {
                                                break;
                                            }
                                            if is_mic_track && !frame.data.is_empty() {
                                                let rms = super::mic_rms(&frame.data);
                                                if rms > 0.016 {
                                                    speak_hold = 25;
                                                } else {
                                                    speak_hold = speak_hold.saturating_sub(1);
                                                }
                                                let speaking = speak_hold > 0;
                                                let level = if speaking {
                                                    meter.sample(rms, !was_speaking)
                                                } else {
                                                    None
                                                };
                                                if speaking != was_speaking || level.is_some() {
                                                    was_speaking = speaking;
                                                    if let Ok(mut s) = snap_ref.lock()
                                                        && let Some(entry) = s
                                                            .participants
                                                            .iter_mut()
                                                            .find(|x| x.identity == pid_for_task)
                                                    {
                                                        entry.is_speaking = speaking;
                                                        entry.voice_level = level;
                                                    }
                                                }
                                            }
                                            if let Ok(mut map) = mixer.lock() {
                                                let tb = map
                                                    .entry(key_for_task.clone())
                                                    .or_insert_with(|| AudioTrackBuffer {
                                                        stream_level: stream_level.clone(),
                                                        ..AudioTrackBuffer::new()
                                                    });
                                                tb.push(
                                                    frame.data.as_chunks::<2>().0.iter().copied(),
                                                );
                                            }
                                        }
                                        if was_speaking
                                            && let Ok(mut s) = snap_ref.lock()
                                            && let Some(entry) = s
                                                .participants
                                                .iter_mut()
                                                .find(|x| x.identity == pid_for_task)
                                        {
                                            entry.is_speaking = false;
                                            entry.voice_level = None;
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
                                                is_speaking: false,
                                                voice_level: None,
                                                mic_muted: false,
                                                output_muted: false,
                                            });
                                        }
                                    }
                                    let key = format!(
                                        "{pid}:{}",
                                        if is_screen { "screen" } else { "cam" }
                                    );
                                    let mut stream =
                                        NativeVideoStream::new(video_track.rtc_track());
                                    let frames_ref = ev_frames.clone();
                                    let video_key = key.clone();
                                    videos.stop(&key).await;
                                    let worker = tokio::spawn(async move {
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
                                                        label: pname.clone(),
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
                                    videos.0.insert(video_key, (publication.sid(), worker));
                                }
                            }
                        }
                        RoomEvent::TrackUnsubscribed {
                            publication,
                            participant,
                            ..
                        }
                        | RoomEvent::TrackUnpublished {
                            publication,
                            participant,
                        } => {
                            let pid = participant.identity().0.clone();
                            let source = publication.source();
                            if matches!(source, TrackSource::Screenshare | TrackSource::Camera) {
                                let key = format!(
                                    "{pid}:{}",
                                    if source == TrackSource::Screenshare {
                                        "screen"
                                    } else {
                                        "cam"
                                    }
                                );
                                if videos
                                    .0
                                    .get(&key)
                                    .is_some_and(|(sid, _)| sid != &publication.sid())
                                {
                                    continue;
                                }
                                // A final decoded frame must not recreate a removed screen or PiP.
                                videos.stop(&key).await;
                            }
                            let audio_key = format!("{pid}:{}", publication.sid());
                            if let Ok(mut tasks) = ev_audio_tasks.lock()
                                && let Some(handle) = tasks.remove(&audio_key)
                            {
                                handle.abort();
                            }
                            if let Ok(mut m) = ev_mixer.lock() {
                                m.remove(&audio_key);
                                if source == TrackSource::Screenshare {
                                    screen_decoders.remove(&pid);
                                    m.remove(&format!("{pid}:mobile-audio"));
                                }
                            }
                            if let Ok(mut f) = ev_frames.lock() {
                                if matches!(source, TrackSource::Screenshare) {
                                    f.remove(&format!("{pid}:screen"));
                                } else if matches!(source, TrackSource::Camera) {
                                    f.remove(&format!("{pid}:cam"));
                                }
                            }
                            let Ok(mut s) = ev_snapshot.lock() else {
                                continue;
                            };
                            // Hiding a group share only unsubscribes this viewer.
                            if source == TrackSource::Screenshare {
                                if !unpublished {
                                    continue;
                                }
                                s.hidden_screen_senders.retain(|id| id != &pid);
                            }
                            if let Some(entry) =
                                s.participants.iter_mut().find(|x| x.identity == pid)
                            {
                                match source {
                                    TrackSource::Screenshare => entry.has_screen = false,
                                    TrackSource::Camera => entry.has_video = false,
                                    TrackSource::Microphone => {
                                        entry.has_audio = false;
                                        entry.is_speaking = false;
                                        entry.voice_level = None;
                                    }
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
                        is_speaking: false,
                        voice_level: None,
                        mic_muted: false,
                        output_muted: false,
                    });
                }
            }

            let mic_enabled = Arc::new(AtomicBool::new(true));
            let mic_gain_x100 = Arc::new(AtomicU32::new(u32::from(
                audio_settings.mic_volume_percent.min(200),
            )));
            let ns_level = Arc::new(AtomicU8::new(
                audio_settings.noise_suppression_level.min(100),
            ));
            let click_suppression = Arc::new(AtomicU8::new(audio_settings.click_suppression));
            let local_speaking = Arc::new(AtomicBool::new(false));
            let active_screen_fps = Arc::new(AtomicU32::new(initial_fps));
            Ok(Self {
                room,
                room_events_task,
                indicators,
                stream_volumes,
                mixer: mixer_tracks,
                audio_stop,
                mic_enabled,
                mic_gain_x100,
                call_volume_x100,
                ns_level,
                click_suppression,
                local_speaking,
                audio_settings,
                mic_handle: None,
                cam_handle: None,
                share: None,
                active_screen_preset: Arc::new(Mutex::new(initial_preset)),
                active_screen_fps,
                frames,
                snapshot,
                playout: Some(playout),
            })
        }

        pub fn snapshot(&self) -> CallSnapshot {
            let mut snap = self.snapshot.lock().map(|s| s.clone()).unwrap_or_default();
            snap.local_speaking = self.local_speaking.load(Ordering::Relaxed);
            snap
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
                    let mut list: Vec<VideoTileFrame> = m
                        .values()
                        .filter(|frame| !frame.bgra.is_empty())
                        .cloned()
                        .collect();
                    list.sort_by(|a, b| b.is_screen.cmp(&a.is_screen).then(a.id.cmp(&b.id)));
                    list
                })
                .unwrap_or_default()
        }

        pub fn mic_control(&self) -> impl Fn(bool) + Send + Sync + 'static {
            let mic = self.mic_enabled.clone();
            let indicators = self.indicators.clone();
            let snapshot = self.snapshot.clone();
            move |enabled| {
                mic.store(enabled, Ordering::Release);
                indicators.send_modify(|state| state[0] = !enabled);
                if let Ok(mut s) = snapshot.lock() {
                    s.mic_enabled = enabled;
                }
            }
        }

        pub fn set_mic_volume(&mut self, percent: u8) {
            let clamped = percent.min(200);
            self.audio_settings.mic_volume_percent = clamped;
            self.mic_gain_x100
                .store(u32::from(clamped), Ordering::Relaxed);
        }

        pub fn set_call_volume(&mut self, percent: u16) {
            let clamped = percent.min(200);
            if (self.audio_settings.call_volume_percent == 0) != (clamped == 0) {
                self.indicators.send_modify(|state| state[1] = clamped == 0);
            }
            self.audio_settings.call_volume_percent = clamped;
            self.call_volume_x100
                .store(u32::from(clamped), Ordering::Relaxed);
        }

        pub fn set_noise_suppression_level(&mut self, level: u8) {
            let clamped = level.min(100);
            self.audio_settings.noise_suppression_level = clamped;
            self.audio_settings.noise_suppression = clamped > 0;
            self.ns_level.store(clamped, Ordering::Relaxed);
        }

        pub fn set_click_suppression(&mut self, enabled: u8) {
            self.audio_settings.click_suppression = enabled;
            self.click_suppression.store(enabled, Ordering::Relaxed);
        }

        pub fn set_screen_preset_live(&mut self, preset: ScreenQualityPreset) {
            if let Ok(mut p) = self.active_screen_preset.lock() {
                *p = preset;
            }
            if let Ok(mut s) = self.snapshot.lock() {
                s.active_preset = preset;
            }
        }

        pub fn set_screen_fps_live(&mut self, fps: u32) {
            let clamped = fps.clamp(30, 144);
            self.active_screen_fps.store(clamped, Ordering::Relaxed);
            if let Ok(mut s) = self.snapshot.lock() {
                s.active_fps = clamped;
            }
        }

        pub fn clear_remote_stop_screen_request(&self) {
            if let Ok(mut s) = self.snapshot.lock() {
                s.remote_stop_screen_requested = false;
            }
        }

        /// Stops or hides a remote participant's screen share:
        /// - In a direct call, sends a reliable control packet asking
        ///   the sharer to stop their screen share too.
        /// - In a group call, unsubscribes locally for this viewer only (can be resumed anytime).
        pub async fn stop_or_hide_remote_screen(
            &mut self,
            sender_identity: &str,
            direct: bool,
        ) -> Result<bool, String> {
            if direct {
                let packet = DataPacket {
                    payload: b"seika:stop_screen".to_vec(),
                    topic: Some("seika-ctrl".to_string()),
                    reliable: true,
                    destination_identities: vec![ParticipantIdentity(sender_identity.to_string())],
                };
                self.room
                    .local_participant()
                    .publish_data(packet)
                    .await
                    .map_err(|e| format!("failed to send stop_screen request: {e}"))?;
                return Ok(true);
            }

            for (_, participant) in self.room.remote_participants() {
                if participant.identity().0 == sender_identity {
                    for publication in participant.track_publications().values() {
                        if matches!(
                            publication.source(),
                            TrackSource::Screenshare | TrackSource::ScreenshareAudio
                        ) {
                            publication.set_subscribed(false);
                        }
                    }
                }
            }
            if let Ok(mut f) = self.frames.lock() {
                f.remove(&format!("{sender_identity}:screen"));
            }
            if let Ok(mut s) = self.snapshot.lock()
                && !s
                    .hidden_screen_senders
                    .iter()
                    .any(|id| id == sender_identity)
            {
                s.hidden_screen_senders.push(sender_identity.to_string());
            }
            Ok(false)
        }

        pub fn resume_remote_screen(&mut self, sender_identity: &str) {
            for (_, participant) in self.room.remote_participants() {
                if participant.identity().0 == sender_identity {
                    for publication in participant.track_publications().values() {
                        if matches!(
                            publication.source(),
                            TrackSource::Screenshare | TrackSource::ScreenshareAudio
                        ) {
                            publication.set_subscribed(true);
                        }
                    }
                }
            }
            if let Ok(mut s) = self.snapshot.lock() {
                s.hidden_screen_senders.retain(|id| id != sender_identity);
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
            if let Some(mut share) = self.share.take() {
                share.end.send_replace(true);
                let _ = (&mut share.cleanup).await;
            }
        }

        pub async fn start_screen_sharing(
            &mut self,
            prepared: PreparedShare,
            cancelled: impl Future<Output = ()>,
        ) -> Result<(), String> {
            let end = prepared.end.clone();
            let startup = self.publish_share(prepared);
            tokio::pin!(startup);
            tokio::select! {
                biased;
                _ = cancelled => {
                    // Finish any pending publication so its resources can be released.
                    end.send_replace(true);
                    let _ = startup.await;
                    Err("Screen share cancelled".into())
                },
                result = &mut startup => result,
            }
        }

        async fn publish_share(&mut self, prepared: PreparedShare) -> Result<(), String> {
            self.stop_screen_sharing().await;
            let PreparedShare {
                request: req,
                end,
                portal,
            } = prepared;
            if *end.borrow() {
                return Err("Screen share cancelled".into());
            }
            let target_fps = req.target_fps.clamp(30, 144);
            if let Ok(mut p) = self.active_screen_preset.lock() {
                *p = req.preset;
            }
            self.active_screen_fps.store(target_fps, Ordering::Relaxed);

            let (video, title) = if let Some(source) = portal {
                start_wayland_screen_publisher(
                    self.room.clone(),
                    self.frames.clone(),
                    &req,
                    self.active_screen_preset.clone(),
                    self.active_screen_fps.clone(),
                    source,
                    end.clone(),
                )
                .await?
            } else {
                let video = start_x11_screen_publisher(
                    self.room.clone(),
                    self.frames.clone(),
                    &req,
                    self.active_screen_preset.clone(),
                    self.active_screen_fps.clone(),
                    end.clone(),
                )
                .await?;
                (video, req.source_title.clone())
            };
            if let Ok(mut s) = self.snapshot.lock() {
                s.screen_sharing = true;
                s.screen_mode = req.mode;
                s.active_preset = req.preset;
                s.active_fps = target_fps;
                s.error_text = None;
            }

            let mut audio = None;
            if req.capture_audio && !*end.borrow() {
                self.stream_volumes.set("local", 100);
                let result = start_screen_audio_publisher(
                    self.room.clone(),
                    self.stream_volumes.level("local"),
                    &req,
                    title.as_deref(),
                    end.subscribe(),
                )
                .await;
                match result {
                    Ok(handle) => audio = Some(handle),
                    Err(error) => {
                        tracing::warn!(%error, "screen audio capture unavailable");
                        if let Ok(mut s) = self.snapshot.lock() {
                            s.error_text = Some(error);
                        }
                    }
                }
            }
            if let Ok(mut s) = self.snapshot.lock() {
                s.screen_audio_enabled = audio.is_some() && !*end.borrow();
            }

            // OS, capture and call controls all terminate this same pair of tracks.
            let room = self.room.clone();
            let frames = self.frames.clone();
            let snapshot = self.snapshot.clone();
            let mut ended = end.subscribe();
            let cleanup = tokio::spawn(async move {
                let _ = ended.wait_for(|done| *done).await;
                if let Ok(mut s) = snapshot.lock() {
                    s.screen_sharing = false;
                    s.screen_audio_enabled = false;
                    s.remote_stop_screen_requested = false;
                }
                let stop_audio = async {
                    if let Some(audio) = audio {
                        audio.shutdown(&room).await;
                    }
                };
                tokio::join!(video.shutdown(&room), stop_audio);
                if let Ok(mut f) = frames.lock() {
                    f.remove("local:screen");
                }
            });
            self.share = Some(ActiveShare { end, cleanup });
            Ok(())
        }

        pub async fn switch_audio(&mut self, input: bool) -> Result<(), String> {
            if input {
                if let Some(mic) = &mut self.mic_handle {
                    let next = start_capture(
                        self.mic_enabled.clone(),
                        self.mic_gain_x100.clone(),
                        self.ns_level.clone(),
                        self.click_suppression.clone(),
                        self.local_speaking.clone(),
                        mic.feed.clone(),
                    )
                    .await?;
                    std::mem::replace(&mut mic.input, next).shutdown().await;
                    return Ok(());
                }
                self.mic_handle = Some(
                    start_mic_publisher(
                        self.room.clone(),
                        self.mic_enabled.clone(),
                        self.mic_gain_x100.clone(),
                        self.ns_level.clone(),
                        self.click_suppression.clone(),
                        self.local_speaking.clone(),
                        self.snapshot.clone(),
                    )
                    .await?,
                );
            } else {
                let next =
                    start_audio_playout(self.mixer.clone(), self.call_volume_x100.clone()).await?;
                if let Some(output) = self.playout.replace(next) {
                    output.shutdown().await;
                }
            }
            Ok(())
        }
        pub async fn disconnect(mut self) {
            self.mic_enabled.store(false, Ordering::Release);
            self.stop_screen_sharing().await;
            if let Some(h) = self.cam_handle.take() {
                h.shutdown(&self.room).await;
            }
            if let Some(h) = self.mic_handle.take() {
                h.input.shutdown().await;
                h.track.shutdown(&self.room).await;
            }
            self.audio_stop.store(true, Ordering::Relaxed);
            self.room_events_task.abort();
            let _ = self.room.close().await;
            if let Some(playout) = self.playout.take() {
                playout.shutdown().await;
            }
        }
    }

    async fn start_audio_playout(
        mixer: SharedAudioMixer,
        call_volume_x100: Arc<AtomicU32>,
    ) -> Result<AudioDevice<PwPlayoutStream>, String> {
        if pipewire::is_available() && !crate::devices::uses_alsa(false) {
            let (started, ready) = oneshot::channel();
            let mut first = Some(started);
            let pw_mixer = mixer.clone();
            let pw_vol = call_volume_x100.clone();
            match PwPlayoutStream::start(move |out: &mut [f32], max_frames: u32| -> u32 {
                if let Some(tx) = first.take() {
                    let _ = tx.send(());
                }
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
                    if let Ok(device) = AudioDevice::pipewire(pw_stream, ready).await {
                        return Ok(device);
                    }
                }
                Err(err) => {
                    tracing::info!(
                        error = %err,
                        "native PipeWire playout unavailable; falling back to cpal"
                    );
                }
            }
        }

        AudioDevice::cpal(move || {
            let host = cpal::default_host();
            let Some(device) = crate::devices::fallback(&host, false) else {
                tracing::warn!("no default audio output device found");
                return None;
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
                let (started, ready) = oneshot::channel();
                let mut first = Some(started);

                device
                    .build_output_stream(
                        cfg,
                        move |data: &mut [f32], _| {
                            if let Some(tx) = first.take() {
                                let _ = tx.send(());
                            }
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
                    .map(|stream| (stream, ready))
            };

            let stream = build_for(native_cfg).or_else(|_| {
                let fallback = device
                    .default_output_config()
                    .map_err(|e| format!("default output config failed: {e}"))?;
                build_for(fallback.into()).map_err(|e| format!("output stream failed: {e}"))
            });

            let (stream, ready) = stream.ok()?;
            stream.play().ok()?;
            tracing::info!("audio playout backend: cpal");
            Some((stream, ready))
        })
        .await
    }

    struct MicDspProcessor {
        denoiser: StudioNoiseSuppressor,
        leveler: StudioVoiceLeveler,
        frame_buf: Vec<[f32; 2]>,
        phase: f64,
        prev_lr: [f32; 2],
        rms_l: f32,
        rms_r: f32,
        speak_hold: u8,
        speaking: bool,
    }

    impl MicDspProcessor {
        fn new() -> Self {
            Self {
                denoiser: StudioNoiseSuppressor::new(),
                leveler: StudioVoiceLeveler::new(AUDIO_SAMPLE_RATE),
                frame_buf: Vec::with_capacity(RNNOISE_FRAME_SIZE * 4),
                phase: 0.0,
                prev_lr: [0.0, 0.0],
                rms_l: 0.0,
                rms_r: 0.0,
                speak_hold: 0,
                speaking: false,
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
            click_suppression: u8,
            local_speaking: &AtomicBool,
            tx_cb: &tokio::sync::mpsc::Sender<Vec<i16>>,
        ) {
            let in_channels = in_channels.max(1);
            let in_rate = in_rate.max(1);
            let frames_in = data.len() / in_channels;
            if frames_in == 0 {
                return;
            }

            // Stage 1: Extract stereo frames (with mono XLR ch1/ch2 rescue) & remove DC offset.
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
                extracted.push(self.leveler.dc_block(raw_lr[0], raw_lr[1]));
            }

            // Stage 2: Resample to 48 kHz if needed and append to RNNoise 10 ms framing buffer.
            if in_rate == AUDIO_SAMPLE_RATE {
                self.frame_buf.extend_from_slice(&extracted);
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
                    self.frame_buf.push([
                        s0[0] + (s1[0] - s0[0]) * frac,
                        s0[1] + (s1[1] - s0[1]) * frac,
                    ]);
                    self.phase += ratio;
                }
                self.prev_lr = extracted[frames_in - 1];
                self.phase -= max_pos;
            }

            let trim = mic_trim_gain(mic_vol_pct);

            // Stage 3: Process exact 10 ms (480-sample) frames:
            //   RNNoise + Click Suppressor -> StudioVoiceLeveler -> soft_limit -> 48 kHz i16 packet.
            while self.frame_buf.len() >= RNNOISE_FRAME_SIZE {
                let mut block = [[0.0f32; 2]; RNNOISE_FRAME_SIZE];
                for (dst, src) in block
                    .iter_mut()
                    .zip(self.frame_buf.drain(..RNNOISE_FRAME_SIZE))
                {
                    *dst = src;
                }

                if muted {
                    self.speak_hold = 0;
                    if self.speaking {
                        self.speaking = false;
                        local_speaking.store(false, Ordering::Relaxed);
                    }
                    let _ = tx_cb.try_send(vec![0i16; RNNOISE_FRAME_SIZE * 2]);
                    continue;
                }

                let vad = self
                    .denoiser
                    .process_frame_in_place(&mut block, ns, click_suppression);

                let mut sum_sq = 0.0f32;
                let mut peak = 0.0f32;
                for &[l, r] in &block {
                    sum_sq += 0.5 * (l * l + r * r);
                    peak = peak.max(l.abs()).max(r.abs());
                }
                let block_rms = (sum_sq / (RNNOISE_FRAME_SIZE as f32)).sqrt();
                let auto_gain = self
                    .leveler
                    .update_block(block_rms, peak, RNNOISE_FRAME_SIZE);
                let scale = auto_gain * trim;

                let voice_present = block_rms * scale > 0.027
                    && ((ns == 0 && click_suppression == 0) || vad >= 0.40 || block_rms > 0.015);
                if voice_present {
                    self.speak_hold = 25;
                } else {
                    self.speak_hold = self.speak_hold.saturating_sub(1);
                }
                let now_speaking = self.speak_hold > 0;
                if now_speaking != self.speaking {
                    self.speaking = now_speaking;
                    local_speaking.store(now_speaking, Ordering::Relaxed);
                }

                let mut packet = Vec::with_capacity(RNNOISE_FRAME_SIZE * 2);
                for &[l, r] in &block {
                    packet.push((soft_limit(l * scale) * 32767.0) as i16);
                    packet.push((soft_limit(r * scale) * 32767.0) as i16);
                }
                let _ = tx_cb.try_send(packet);
            }
        }
    }

    async fn start_capture(
        mic_enabled: Arc<AtomicBool>,
        mic_gain_x100: Arc<AtomicU32>,
        ns_level: Arc<AtomicU8>,
        click_suppression: Arc<AtomicU8>,
        local_speaking: Arc<AtomicBool>,
        tx: tokio::sync::mpsc::Sender<Vec<i16>>,
    ) -> Result<AudioDevice<PwMicStream>, String> {
        if pipewire::is_available() && !crate::devices::uses_alsa(true) {
            let (started, ready) = oneshot::channel();
            let mut first = Some(started);
            let pw_mic_on = mic_enabled.clone();
            let pw_gain = mic_gain_x100.clone();
            let pw_ns = ns_level.clone();
            let pw_click = click_suppression.clone();
            let pw_speak = local_speaking.clone();
            let pw_tx = tx.clone();
            let mut dsp = MicDspProcessor::new();

            match PwMicStream::start(move |samples: &[f32], _frames: u32, channels: u32| {
                if let Some(tx) = first.take() {
                    let _ = tx.send(());
                }
                let muted = !pw_mic_on.load(Ordering::Acquire);
                let vol = pw_gain.load(Ordering::Relaxed) as u8;
                let ns = pw_ns.load(Ordering::Relaxed);
                let click = pw_click.load(Ordering::Relaxed);
                dsp.process_interleaved(
                    samples,
                    channels as usize,
                    AUDIO_SAMPLE_RATE,
                    muted,
                    vol,
                    ns,
                    click,
                    &pw_speak,
                    &pw_tx,
                );
            }) {
                Ok(stream) => {
                    tracing::info!(
                        "microphone backend: native PipeWire (48 kHz stereo, 510 kbps Opus, RNNoise + studio leveler)"
                    );
                    if let Ok(device) = AudioDevice::pipewire(stream, ready).await {
                        return Ok(device);
                    }
                }
                Err(err) => {
                    tracing::info!(
                        error = %err,
                        "native PipeWire microphone unavailable; falling back to cpal"
                    );
                }
            }
        }

        AudioDevice::cpal(move || {
            let host = cpal::default_host();
            let device = crate::devices::fallback(&host, true)?;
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

                let stop_on_muted = mic_enabled.clone();
                let gain_ref = mic_gain_x100.clone();
                let ns_ref = ns_level.clone();
                let click_ref = click_suppression.clone();
                let speak_ref = local_speaking.clone();
                let tx_cb = tx.clone();
                let mut dsp = MicDspProcessor::new();
                let (started, ready) = oneshot::channel();
                let mut first = Some(started);

                if let Ok(stream) = device.build_input_stream(
                    cfg,
                    move |data: &[f32], _| {
                        if let Some(tx) = first.take() {
                            let _ = tx.send(());
                        }
                        let muted = !stop_on_muted.load(Ordering::Acquire);
                        let vol = gain_ref.load(Ordering::Relaxed) as u8;
                        let ns = ns_ref.load(Ordering::Relaxed);
                        let click = click_ref.load(Ordering::Relaxed);
                        dsp.process_interleaved(
                            data,
                            in_channels,
                            in_rate,
                            muted,
                            vol,
                            ns,
                            click,
                            &speak_ref,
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
                        "microphone backend: cpal (510 kbps Opus, RNNoise + studio leveler)"
                    );
                    opened_stream = Some((stream, ready));
                    break;
                }
            }

            opened_stream
        })
        .await
    }

    pub mod voice {
        include!("voice.rs");
    }
    pub struct MicTest {
        stop: Arc<AtomicBool>,
        gain: Arc<AtomicU32>,
        noise: Arc<AtomicU8>,
        clicks: Arc<AtomicU8>,
        delay: Arc<AtomicU32>,
        task: tokio::task::JoinHandle<()>,
    }

    impl MicTest {
        pub fn start(audio: &AudioSettings, delay: u16) -> Self {
            let stop = Arc::new(AtomicBool::new(false));
            let gain = Arc::new(AtomicU32::new(u32::from(audio.mic_volume_percent)));
            let noise = Arc::new(AtomicU8::new(audio.noise_suppression_level));
            let clicks = Arc::new(AtomicU8::new(audio.click_suppression));
            let delay = Arc::new(AtomicU32::new(u32::from(delay)));
            let (tx, mut rx) = tokio::sync::mpsc::channel(16);
            let input = start_capture(
                Arc::new(AtomicBool::new(true)),
                gain.clone(),
                noise.clone(),
                clicks.clone(),
                Arc::new(AtomicBool::new(false)),
                tx,
            );
            let mixer = Arc::new(Mutex::new(HashMap::new()));
            let output = start_audio_playout(mixer.clone(), Arc::new(AtomicU32::new(100)));
            let lag = delay.clone();
            let stopped = stop.clone();
            let task = tokio::spawn(async move {
                let (Ok(mic), Ok(output)) = tokio::join!(input, output) else {
                    return;
                };
                let mut queue = VecDeque::new();
                while let Ok(Some(packet)) =
                    tokio::time::timeout(Duration::from_secs(3), rx.recv()).await
                {
                    if stopped.load(Ordering::Relaxed)
                        || output.worker.as_ref().is_some_and(|t| t.is_finished())
                    {
                        break;
                    }
                    queue.push_back(packet);
                    let blocks = lag.load(Ordering::Relaxed).min(3000) as usize / 10;
                    if queue.len() <= blocks {
                        continue;
                    }
                    queue.drain(..queue.len() - blocks - 1);
                    if let Some(pcm) = queue.pop_front()
                        && let Ok(mut tracks) = mixer.lock()
                    {
                        let track = tracks
                            .entry(String::new())
                            .or_insert_with(AudioTrackBuffer::new);
                        track.frames.extend(pcm.as_chunks::<2>().0.iter().copied());
                        while track.frames.len() > MAX_TRACK_FRAMES {
                            track.frames.pop_front();
                        }
                        track.primed = true;
                    }
                }
                stopped.store(true, Ordering::Relaxed);
                mic.shutdown().await;
                output.shutdown().await;
            });
            Self {
                stop,
                gain,
                noise,
                clicks,
                delay,
                task,
            }
        }
        pub fn update(&self, audio: &AudioSettings, delay: u16) {
            self.gain
                .store(u32::from(audio.mic_volume_percent), Ordering::Relaxed);
            self.noise
                .store(audio.noise_suppression_level, Ordering::Relaxed);
            self.clicks
                .store(audio.click_suppression, Ordering::Relaxed);
            self.delay.store(u32::from(delay), Ordering::Relaxed);
        }
        pub fn failed(&self) -> bool {
            self.task.is_finished()
        }
    }
    impl Drop for MicTest {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Relaxed);
            self.task.abort();
        }
    }

    async fn start_mic_publisher(
        room: Arc<Room>,
        mic_enabled: Arc<AtomicBool>,
        mic_gain_x100: Arc<AtomicU32>,
        ns_level: Arc<AtomicU8>,
        click_suppression: Arc<AtomicU8>,
        local_speaking: Arc<AtomicBool>,
        snapshot: Arc<Mutex<CallSnapshot>>,
    ) -> Result<MicTrack, String> {
        // Disable WebRTC APM completely: playout runs natively outside WebRTC APM, and our
        // 48 kHz RNNoise + click suppressor + StudioVoiceLeveler DSP runs cleanly pre-Opus.
        let src_opts = AudioSourceOptions {
            echo_cancellation: false,
            auto_gain_control: false,
            noise_suppression: false,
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

        let stop = Arc::new(AtomicBool::new(false));
        let (feed, mut rx) = tokio::sync::mpsc::channel::<Vec<i16>>(64);
        let input = start_capture(
            mic_enabled.clone(),
            mic_gain_x100,
            ns_level,
            click_suppression,
            local_speaking.clone(),
            feed.clone(),
        )
        .await?;

        let pub_res = room
            .local_participant()
            .publish_track(LocalTrack::Audio(track), publish_opts)
            .await
            .map_err(|e| format!("failed to publish microphone: {e}"))?;
        // Never publish samples collected before the track was ready.
        while rx.try_recv().is_ok() {}
        let task_stop = stop.clone();
        let task_speak = local_speaking;
        let task = tokio::spawn(async move {
            let samples_per_channel = AUDIO_SAMPLE_RATE / 100;
            let mut last_speak = false;
            let mut meter = super::VoiceMeter::default();
            while let Some(mut pcm) = rx.recv().await {
                if task_stop.load(Ordering::Relaxed) {
                    break;
                }
                let unmuted = mic_enabled.load(Ordering::Acquire);
                if !unmuted {
                    pcm.fill(0);
                }
                let cur_speak = unmuted && task_speak.load(Ordering::Relaxed);
                let level = if cur_speak {
                    meter.sample(super::mic_rms(&pcm), !last_speak)
                } else {
                    None
                };
                if cur_speak != last_speak || level.is_some() {
                    last_speak = cur_speak;
                    if let Ok(mut s) = snapshot.lock() {
                        s.local_speaking = cur_speak;
                        s.local_voice_level = level;
                    }
                }
                let frame = AudioFrame {
                    data: Cow::Owned(pcm),
                    sample_rate: AUDIO_SAMPLE_RATE,
                    num_channels: AUDIO_CHANNELS,
                    samples_per_channel,
                };
                let _ = source.capture_frame(&frame).await;
            }
            if let Ok(mut s) = snapshot.lock() {
                s.local_speaking = false;
                s.local_voice_level = None;
            }
        });

        Ok(MicTrack {
            input,
            feed,
            track: StopHandle {
                stop,
                wake_slot: None,
                track_sid: Some(pub_res.sid()),
                task: Some(task),
                thread: None,
                aux_thread: None,
                pw_video: None,
                pw_audio: None,
                portal_close: None,
            },
        })
    }

    async fn start_screen_audio_publisher(
        room: Arc<Room>,
        level: super::StreamLevel,
        req: &ScreenShareRequest,
        detected_video_title: Option<&str>,
        ended: watch::Receiver<bool>,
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

        let capture_ended = ended.clone();
        let audio_cb = move |samples: &[f32], _frames: u32, _channels: u32| {
            if *capture_ended.borrow() {
                return;
            }
            for &s in samples {
                accum.push((s.clamp(-1.0, 1.0) * 32767.0) as i16);
                if accum.len() >= chunk_samples {
                    let packet: Vec<i16> = accum.drain(..chunk_samples).collect();
                    let _ = tx.try_send(packet);
                }
            }
        };

        let route = req
            .audio_route(detected_video_title, list_audio_apps)
            .ok_or("Unable to isolate window audio")?;
        if *ended.borrow() {
            return Err("Screen share cancelled".into());
        }
        let pw_audio = match route {
            AudioRoute::System => PwAudioStream::start_system_excluding_self(audio_cb)?,
            AudioRoute::Stream(serial) => PwAudioStream::start_app(None, Some(&serial), audio_cb)?,
            AudioRoute::Process(pid) => PwAudioStream::start_app(Some(pid), None, audio_cb)?,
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
            while let Some(mut pcm) = rx.recv().await {
                if task_stop.load(Ordering::Relaxed) || *ended.borrow() {
                    break;
                }
                crate::audio_dsp::apply_share_volume(&mut pcm, level.load(Ordering::Relaxed));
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
        captured_at: Instant,
        last_preview: &mut FramePacer,
    ) {
        // Update local preview at ~30 FPS downscaled to max 1280x720 so 4K 120 FPS capture never
        // burns GPU texture upload bandwidth on the local preview tile.
        if !last_preview.accept(captured_at, 30) {
            return;
        }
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
                    label: String::new(),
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
        captured_at: Instant,
    }

    type FrameSlot = Arc<(Mutex<Option<RawCapturedFrame>>, Condvar)>;

    #[derive(Clone)]
    enum ScreenFrameSink {
        #[cfg(target_os = "linux")]
        PreEncoded {
            slot: FrameSlot,
        },
        Vp9Software {
            source: NativeVideoSource,
        },
    }

    impl ScreenFrameSink {
        #[allow(clippy::too_many_arguments)]
        fn push_bgra(
            &self,
            w: u32,
            h: u32,
            stride: u32,
            data: &[u8],
            frames_for_cb: &SharedVideoFrames,
            active_preset: &Arc<Mutex<ScreenQualityPreset>>,
            active_fps: &Arc<AtomicU32>,
            last_sent: &mut FramePacer,
            last_preview: &mut FramePacer,
        ) {
            let captured_at = Instant::now();
            let fps = active_fps.load(Ordering::Relaxed).clamp(30, 144);
            if w < 2
                || h < 2
                || stride < w.saturating_mul(4)
                || data.len() < stride as usize * h as usize
                || !last_sent.accept(captured_at, fps)
            {
                return;
            }
            update_local_screen_preview(
                w,
                h,
                stride,
                data,
                frames_for_cb,
                captured_at,
                last_preview,
            );

            match self {
                #[cfg(target_os = "linux")]
                Self::PreEncoded { slot } => {
                    let row_bytes = (w as usize) * 4;
                    let total = row_bytes * (h as usize);
                    let stride_usize = stride as usize;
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
                            captured_at,
                        });
                        cv.notify_one();
                    }
                }
                Self::Vp9Software { source } => {
                    let preset = active_preset
                        .lock()
                        .map(|p| *p)
                        .unwrap_or(ScreenQualityPreset::High);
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
                        // Use the same clock as the LiveKit raw source startup frames.
                        timestamp_us: 0,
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
        active_fps: Arc<AtomicU32>,
        stop: Arc<AtomicBool>,
    ) -> std::thread::JoinHandle<()> {
        let enc_codec = match cand.codec {
            HwCodec::Av1 => EncodedVideoCodec::AV1,
            HwCodec::H264 => EncodedVideoCodec::H264,
        };

        std::thread::Builder::new()
            .name("seika-screen-hwenc".to_string())
            .spawn(move || {
                let worker_started = Instant::now();
                let mut session: Option<HwEncoderSession> = None;
                let mut last_frame: Option<RawCapturedFrame> = None;
                let mut last_rc_update = Instant::now() - Duration::from_secs(1);
                let mut last_sent_ts_us: i64 = 0;
                let mut kf_pending = false;
                let mut kf_miss_frames: u32 = 0;
                let mut last_encoded = Instant::now();
                let mut logged_streaming = false;

                loop {
                    let incoming = {
                        let (lock, cv) = &*slot;
                        let Ok(mut guard) = lock.lock() else {
                            break;
                        };
                        if guard.is_none() && !stop.load(Ordering::Relaxed) {
                            match cv.wait_timeout(guard, Duration::from_millis(80)) {
                                Ok((g, _)) => guard = g,
                                Err(_) => return,
                            }
                        }
                        if stop.load(Ordering::Relaxed) {
                            break;
                        }
                        guard.take()
                    };

                    if source.take_keyframe_request() {
                        kf_pending = true;
                    }

                    // Refresh static Wayland desktops so WebRTC can forward late keyframe requests.
                    let frame_ts_us = if let Some(f) = incoming {
                        let ts = f
                            .captured_at
                            .saturating_duration_since(worker_started)
                            .as_micros() as i64;
                        last_frame = Some(f);
                        Some(ts)
                    } else if kf_pending || last_encoded.elapsed() >= Duration::from_secs(1) {
                        last_frame
                            .as_ref()
                            .map(|_| worker_started.elapsed().as_micros() as i64)
                    } else {
                        None
                    };

                    let (Some(frame), Some(raw_ts_us)) = (last_frame.as_ref(), frame_ts_us) else {
                        continue;
                    };

                    let preset = active_preset
                        .lock()
                        .map(|p| *p)
                        .unwrap_or(ScreenQualityPreset::High);
                    let spec = preset.spec();
                    let target_fps = active_fps.load(Ordering::Relaxed).clamp(30, 144);
                    let (dst_w, dst_h) = compute_target_dims(frame.width, frame.height, preset);

                    // If a keyframe was requested and the GPU driver ignored GstForceKeyUnit for
                    // 2 consecutive frames, reopen the pipeline to guarantee a fresh IDR/Keyframe.
                    let force_reopen_for_kf = kf_pending && kf_miss_frames >= 2;
                    let need_reopen = force_reopen_for_kf
                        || match &session {
                            None => true,
                            Some(s) => {
                                s.src_dims() != (frame.width, frame.height)
                                    || s.dst_dims() != (dst_w, dst_h)
                                    || s.fps() != target_fps
                            }
                        };

                    let mut just_opened = false;
                    if need_reopen {
                        if force_reopen_for_kf {
                            tracing::info!(
                                encoder = cand.element,
                                "reopening GPU encoder pipeline to guarantee requested keyframe"
                            );
                        }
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
                        just_opened = true;
                        kf_miss_frames = 0;
                    }

                    let Some(sess) = session.as_mut() else {
                        continue;
                    };

                    if kf_pending && !just_opened {
                        let sent = sess.force_keyframe();
                        if !sent {
                            kf_miss_frames = 2;
                        }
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

                    let packets = sess.encode_bgrx(&frame.bgra, frame.stride, just_opened);
                    let mut saw_keyframe = false;
                    for pkt in packets {
                        // Ensure strictly monotonic timestamps (+2 ms minimum step) so WebRTC's
                        // VideoStreamEncoder never drops frames as duplicate NTP timestamps.
                        let ts_us = raw_ts_us.max(last_sent_ts_us + 2_000);
                        last_sent_ts_us = ts_us;

                        if pkt.is_keyframe {
                            saw_keyframe = true;
                        }
                        let frame_type = if pkt.is_keyframe {
                            EncodedFrameType::Key
                        } else {
                            EncodedFrameType::Delta
                        };
                        let encoded = EncodedVideoFrame {
                            codec: enc_codec,
                            payload: &pkt.data,
                            timestamp_us: ts_us,
                            frame_type,
                            resolution: VideoResolution {
                                width: dst_w,
                                height: dst_h,
                            },
                            frame_metadata: None,
                        };
                        if !source.capture_encoded_frame(&encoded) {
                            kf_pending = true;
                            saw_keyframe = false;
                            continue;
                        }
                        last_encoded = Instant::now();
                        if !logged_streaming && pkt.is_keyframe {
                            logged_streaming = true;
                            tracing::info!(
                                encoder = cand.element,
                                codec = cand.codec.name(),
                                width = dst_w,
                                height = dst_h,
                                keyframe_bytes = pkt.data.len(),
                                "GPU screen keyframe submitted to WebRTC"
                            );
                        }
                    }

                    if kf_pending {
                        if saw_keyframe {
                            kf_pending = false;
                            kf_miss_frames = 0;
                        } else {
                            kf_miss_frames = kf_miss_frames.saturating_add(1);
                        }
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
        active_fps: Arc<AtomicU32>,
    ) -> Result<PublishedScreenTrack, String> {
        let spec = initial_preset.spec();
        let target_fps = active_fps.load(Ordering::Relaxed).clamp(30, 144);
        let (probe_w, probe_h) = compute_target_dims(init_w, init_h, initial_preset);

        #[cfg(target_os = "linux")]
        let hw_cand = {
            let bitrate = spec.bitrate_kbps;
            let encrypted = room.e2ee_manager().encryption_type() != EncryptionType::None;
            tokio::task::spawn_blocking(move || {
                HwEncoderSession::probe_best(probe_w, probe_h, target_fps, bitrate, encrypted)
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
                    max_framerate: 144.0,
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
            let enc_thread = spawn_hw_encoder_worker(
                cand,
                source,
                slot.clone(),
                active_preset,
                active_fps,
                stop.clone(),
            );

            tracing::info!(
                encoder = cand.element,
                codec = cand.codec.name(),
                "screen share published using hardware GPU PreEncoded passthrough"
            );

            return Ok(PublishedScreenTrack {
                track_sid: pub_res.sid(),
                sink: ScreenFrameSink::PreEncoded { slot: slot.clone() },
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
                max_framerate: 144.0,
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

    async fn select_portal_source(
        req: &ScreenShareRequest,
        end: watch::Sender<bool>,
    ) -> Result<PortalSource, String> {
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

        let session = Arc::new(session);
        let monitor = session.clone();
        let (close, close_rx) = oneshot::channel::<()>();
        let (ready, ready_rx) = oneshot::channel::<()>();
        tokio::spawn(async move {
            if let Ok(closed) = monitor.receive_closed().await {
                tokio::pin!(closed);
                let _ = ready.send(());
                tokio::select! {
                    _ = close_rx => {},
                    _ = closed.next() => {
                        end.send_replace(true);
                        return;
                    }
                }
            }
            let _ = monitor.close().await;
        });
        ready_rx
            .await
            .map_err(|_| "Cannot monitor portal lifetime")?;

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

        Ok(PortalSource {
            fd: pw_fd,
            node_id,
            size: (init_w, init_h),
            close,
        })
    }

    async fn first_frame_ready(
        first: oneshot::Receiver<()>,
        mut ended: watch::Receiver<bool>,
    ) -> bool {
        tokio::select! {
            biased;
            _ = ended.wait_for(|done| *done) => false,
            first = tokio::time::timeout(Duration::from_secs(8), first) => matches!(first, Ok(Ok(()))),
        }
    }

    async fn wait_for_video(
        room: &Room,
        frames: &SharedVideoFrames,
        handle: StopHandle,
        first: oneshot::Receiver<()>,
        ended: watch::Receiver<bool>,
    ) -> Result<StopHandle, String> {
        if first_frame_ready(first, ended).await {
            Ok(handle)
        } else {
            handle.shutdown(room).await;
            if let Ok(mut f) = frames.lock() {
                f.remove("local:screen");
            }
            Err("Screen capture ended before its first frame".into())
        }
    }

    async fn start_wayland_screen_publisher(
        room: Arc<Room>,
        frames: SharedVideoFrames,
        req: &ScreenShareRequest,
        active_preset: Arc<Mutex<ScreenQualityPreset>>,
        active_fps: Arc<AtomicU32>,
        source: PortalSource,
        end: watch::Sender<bool>,
    ) -> Result<(StopHandle, Option<String>), String> {
        let published = publish_screen_track(
            &room,
            source.size.0,
            source.size.1,
            req.preset,
            active_preset.clone(),
            active_fps.clone(),
        )
        .await?;

        let sink_for_cb = published.sink.clone();
        let frames_for_cb = frames.clone();
        let preset_for_cb = active_preset.clone();
        let fps_for_cb = active_fps.clone();
        let mut last_sent = FramePacer::default();
        let mut last_preview = FramePacer::default();

        // Request up to 144 FPS from PipeWire so live FPS changes (30/60/120/144) take effect
        // immediately without reopening the XDG Desktop Portal session.
        let (first_tx, first_rx) = oneshot::channel();
        let mut first = Some(first_tx);
        let ended = end.subscribe();
        let mut handle = StopHandle {
            stop: published.stop,
            wake_slot: published.wake_slot,
            track_sid: Some(published.track_sid),
            task: None,
            thread: published.enc_thread,
            aux_thread: None,
            pw_video: None,
            pw_audio: None,
            portal_close: Some(source.close),
        };
        let stream =
            PwVideoStream::start(source.fd, source.node_id, 144, move |w, h, stride, bgra| {
                if bgra.is_empty() {
                    end.send_replace(true);
                    return;
                }
                if *end.borrow() {
                    return;
                }
                if let Some(tx) = first.take() {
                    let _ = tx.send(());
                }
                sink_for_cb.push_bgra(
                    w,
                    h,
                    stride,
                    bgra,
                    &frames_for_cb,
                    &preset_for_cb,
                    &fps_for_cb,
                    &mut last_sent,
                    &mut last_preview,
                );
            });
        match stream {
            Ok(stream) => handle.pw_video = Some(stream),
            Err(error) => {
                handle.shutdown(&room).await;
                return Err(error);
            }
        }
        let handle = wait_for_video(&room, &frames, handle, first_rx, ended).await?;
        let title = handle.pw_video.as_ref().and_then(PwVideoStream::node_title);
        Ok((handle, title))
    }

    async fn start_x11_screen_publisher(
        room: Arc<Room>,
        frames: SharedVideoFrames,
        req: &ScreenShareRequest,
        active_preset: Arc<Mutex<ScreenQualityPreset>>,
        active_fps: Arc<AtomicU32>,
        end: watch::Sender<bool>,
    ) -> Result<StopHandle, String> {
        let wanted_id = req.source_id.ok_or("Missing X11 capture source")?;
        let wanted_pid = req.source_pid;
        let spec = req.preset.spec();
        let init_w = spec.width.unwrap_or(1920);
        let init_h = spec.height.unwrap_or(1080);

        let published = publish_screen_track(
            &room,
            init_w,
            init_h,
            req.preset,
            active_preset.clone(),
            active_fps.clone(),
        )
        .await?;

        let stop = published.stop.clone();
        let thread_stop = stop.clone();
        let (init_tx, init_rx) = oneshot::channel();
        let mode = req.mode;
        let frames_for_cb = frames.clone();
        let ended = end.subscribe();
        let sink_for_cb = published.sink.clone();
        let loop_fps = active_fps.clone();

        let cap_thread = std::thread::spawn(move || {
            let source_type = match mode {
                ScreenShareMode::Screen => DesktopCaptureSourceType::Screen,
                ScreenShareMode::Window => DesktopCaptureSourceType::Window,
            };
            let mut dc_opts = DesktopCapturerOptions::new(source_type);
            dc_opts.set_include_cursor(true);
            let Some(mut capturer) = DesktopCapturer::new(dc_opts) else {
                return;
            };
            let Some(source) = capturer
                .get_source_list()
                .into_iter()
                .find(|s| s.id() == wanted_id)
            else {
                return;
            };
            if mode == ScreenShareMode::Window
                && wanted_pid.is_some()
                && query_x11_window_pid(wanted_id) != wanted_pid
            {
                return;
            }

            let preset_for_cb = active_preset.clone();
            let fps_for_cb = active_fps.clone();
            let mut last_sent = FramePacer::default();
            let mut last_preview = FramePacer::default();

            let mut first = Some(init_tx);
            let mut last_good_frame = Instant::now();
            let lost = end.clone();
            capturer.start_capture(Some(source), move |res| {
                let frame = match res {
                    Ok(frame) if !*lost.borrow() => frame,
                    Err(CaptureError::Temporary)
                        if last_good_frame.elapsed() < Duration::from_secs(2) =>
                    {
                        return;
                    }
                    _ => {
                        lost.send_replace(true);
                        return;
                    }
                };
                let w = frame.width();
                let h = frame.height();
                if w <= 0 || h <= 0 {
                    if last_good_frame.elapsed() >= Duration::from_secs(2) {
                        lost.send_replace(true);
                    }
                    return;
                }
                last_good_frame = Instant::now();
                if let Some(tx) = first.take() {
                    let _ = tx.send(());
                }
                sink_for_cb.push_bgra(
                    w as u32,
                    h as u32,
                    frame.stride(),
                    frame.data(),
                    &frames_for_cb,
                    &preset_for_cb,
                    &fps_for_cb,
                    &mut last_sent,
                    &mut last_preview,
                );
            });

            while !thread_stop.load(Ordering::Relaxed) && !*end.borrow() {
                let cur_fps = loop_fps.load(Ordering::Relaxed).clamp(30, 144);
                let frame_interval = Duration::from_micros(1_000_000 / u64::from(cur_fps));
                let tick_start = Instant::now();
                capturer.capture_frame();
                if let Some(wait) = frame_interval.checked_sub(tick_start.elapsed()) {
                    std::thread::sleep(wait);
                }
            }
        });

        let handle = StopHandle {
            stop,
            wake_slot: published.wake_slot,
            track_sid: Some(published.track_sid),
            task: None,
            thread: Some(cap_thread),
            aux_thread: published.enc_thread,
            pw_video: None,
            pw_audio: None,
            portal_close: None,
        };
        wait_for_video(&room, &frames, handle, init_rx, ended).await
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
            let camera = crate::camera::subscribe();
            let cam_started = Instant::now();
            let mut ready = Some(init_tx);
            let mut last = 0;
            while !thread_stop.load(Ordering::Relaxed) {
                let next = camera.latest.lock().unwrap().clone();
                if ready.is_some() && cam_started.elapsed() > Duration::from_secs(4) {
                    let _ = ready.take().unwrap().send(Err("Camera unavailable".into()));
                    break;
                }
                let Some(view) = next.filter(|v| v.seq != last) else {
                    std::thread::sleep(Duration::from_millis(8));
                    continue;
                };
                if let Some(tx) = ready.take() {
                    let _ = tx.send(Ok(()));
                }
                last = view.seq;
                let (fw, fh, bgra) = (
                    view.output.width,
                    view.output.height,
                    view.output.pixels.clone(),
                );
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
    #[cfg(test)]
    mod tests {
        use super::*;

        #[tokio::test]
        async fn audio_startup_does_not_report_success_for_a_missing_device() {
            let failed = AudioDevice::<PwMicStream>::cpal(|| None).await;
            assert!(failed.is_err());
            let (tx, rx) = oneshot::channel();
            drop(tx);
            assert!(AudioDevice::pipewire((), rx).await.is_err());
            let (tx, rx) = oneshot::channel();
            tx.send(()).unwrap();
            assert!(AudioDevice::pipewire((), rx).await.is_ok());
        }

        #[tokio::test]
        async fn video_start_requires_a_frame_and_a_live_source() {
            let end = watch::Sender::new(false);
            let (frame, ready) = oneshot::channel();
            drop(frame);
            assert!(!first_frame_ready(ready, end.subscribe()).await);
            let (frame, ready) = oneshot::channel();
            frame.send(()).unwrap();
            assert!(first_frame_ready(ready, end.subscribe()).await);
            let (frame, ready) = oneshot::channel();
            frame.send(()).unwrap();
            end.send_replace(true);
            assert!(!first_frame_ready(ready, end.subscribe()).await);
        }

        #[test]
        fn call_key_requires_exactly_32_decoded_bytes() {
            for bad in [
                String::new(),
                "???".to_owned(),
                STANDARD.encode([1; 31]),
                STANDARD.encode([1; 33]),
            ] {
                assert_eq!(
                    call_key(&bad),
                    Err(super::super::CallConnectError::InvalidKey)
                );
            }
            assert_eq!(call_key(&STANDARD.encode([1; 32])).unwrap(), [1; 32]);
        }

        #[test]
        fn voice_and_each_share_have_independent_levels_even_during_underrun() {
            let levels = super::super::StreamVolumes::default();
            let mut tracks = HashMap::new();
            for (name, frame, stream) in [
                ("voice", [4096, 0], false),
                ("first", [0, 4096], true),
                ("second", [0, 2048], true),
            ] {
                let mut track = AudioTrackBuffer::new();
                track.stream_level = stream.then(|| levels.level(name));
                track.primed = true;
                track.frames.extend([frame; 3]);
                tracks.insert(name.to_string(), track);
            }
            assert_eq!(pop_mixed_frame(&mut tracks, 1.), [0.125, 0.1875]);
            levels.set("first", 0);
            levels.set("second", 250);
            assert_eq!(levels.get("second"), 200);
            assert_eq!(pop_mixed_frame(&mut tracks, 2.), [0.25, 0.125]);
            levels.set("first", 200);
            assert_eq!(pop_mixed_frame(&mut tracks, 0.), [0., 0.375]);
            levels.set("first", 0);
            levels.set("second", 0);
            assert_eq!(pop_mixed_frame(&mut tracks, 1.), [0.125 * 0.94, 0.]);
        }

        #[test]
        fn android_opus_uses_screen_level_and_bounded_stereo_playout() {
            let mixer = SharedAudioMixer::default();
            let mut decoders = HashMap::new();
            let levels = super::super::StreamVolumes::default();
            let mut encoder = opus::Encoder::new(
                AUDIO_SAMPLE_RATE,
                opus::Channels::Mono,
                opus::Application::Audio,
            )
            .unwrap();
            let wave: Vec<i16> = (0..960)
                .map(|i| if i % 96 < 48 { 4096 } else { -4096 })
                .collect();
            for invalid in [vec![], vec![0; 1276]] {
                receive_screen_audio(&mut decoders, &mixer, &levels, "a", &invalid);
            }
            assert!(decoders.is_empty());
            for _ in 0..8 {
                let packet = encoder.encode_vec(&wave, 1275).unwrap();
                receive_screen_audio(&mut decoders, &mixer, &levels, "a", &packet);
            }
            let mut tracks = mixer.lock().unwrap();
            assert_eq!(tracks["a:mobile-audio"].frames.len(), MAX_TRACK_FRAMES);
            levels.set("a", 0);
            assert_eq!(pop_mixed_frame(&mut tracks, 1.), [0., 0.]);
            levels.set("a", 100);
            assert!((0..960).any(|_| {
                let [left, right] = pop_mixed_frame(&mut tracks, 0.);
                left == right && left.abs() > 0.05
            }));
        }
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

    impl ScreenShareRequest {
        pub async fn prepare(self) -> Result<Self, String> {
            Ok(self)
        }
    }

    pub struct MicTest;
    impl MicTest {
        pub fn start(_: &AudioSettings, _: u16) -> Self {
            Self
        }
        pub fn update(&self, _: &AudioSettings, _: u16) {}
        pub fn failed(&self) -> bool {
            true
        }
    }
    pub fn list_capture_sources(_mode: ScreenShareMode) -> Vec<CaptureSourceInfo> {
        Vec::new()
    }

    pub fn list_audio_apps() -> Vec<AudioAppInfo> {
        Vec::new()
    }

    pub struct LiveCallSession {
        pub stream_volumes: super::StreamVolumes,
        snapshot: Arc<Mutex<CallSnapshot>>,
        frames: SharedVideoFrames,
    }

    impl LiveCallSession {
        pub async fn switch_audio(&mut self, _input: bool) -> Result<(), String> {
            Ok(())
        }
        pub async fn connect(
            _livekit_url: &str,
            _livekit_token: &str,
            _e2ee_key_b64: &str,
            room_name: &str,
            _audio_settings: AudioSettings,
            initial_preset: ScreenQualityPreset,
        ) -> Result<Self, super::CallConnectError> {
            Ok(Self {
                snapshot: Arc::new(Mutex::new(CallSnapshot {
                    connected: true,
                    room_name: room_name.to_string(),
                    e2ee_active: true,
                    active_preset: initial_preset,
                    status_text: "Connected".to_string(),
                    ..CallSnapshot::default()
                })),
                stream_volumes: Default::default(),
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

        pub fn mic_control(&self) -> impl Fn(bool) + Send + Sync + 'static {
            let snapshot = self.snapshot.clone();
            move |enabled| {
                if let Ok(mut s) = snapshot.lock() {
                    s.mic_enabled = enabled;
                }
            }
        }

        pub fn set_mic_volume(&mut self, _percent: u8) {}

        pub fn set_call_volume(&mut self, _percent: u16) {}

        pub fn set_noise_suppression_level(&mut self, _level: u8) {}

        pub fn set_click_suppression(&mut self, _enabled: u8) {}

        pub fn set_screen_preset_live(&mut self, preset: ScreenQualityPreset) {
            if let Ok(mut s) = self.snapshot.lock() {
                s.active_preset = preset;
            }
        }

        pub fn set_screen_fps_live(&mut self, fps: u32) {
            if let Ok(mut s) = self.snapshot.lock() {
                s.active_fps = fps.clamp(30, 144);
            }
        }

        pub fn clear_remote_stop_screen_request(&self) {
            if let Ok(mut s) = self.snapshot.lock() {
                s.remote_stop_screen_requested = false;
            }
        }

        pub async fn stop_or_hide_remote_screen(
            &mut self,
            sender_identity: &str,
            _direct: bool,
        ) -> Result<bool, String> {
            if let Ok(mut s) = self.snapshot.lock()
                && !s
                    .hidden_screen_senders
                    .iter()
                    .any(|id| id == sender_identity)
            {
                s.hidden_screen_senders.push(sender_identity.to_string());
            }
            Ok(false)
        }

        pub fn resume_remote_screen(&mut self, sender_identity: &str) {
            if let Ok(mut s) = self.snapshot.lock() {
                s.hidden_screen_senders.retain(|id| id != sender_identity);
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
            _cancelled: impl Future<Output = ()>,
        ) -> Result<(), String> {
            if let Ok(mut s) = self.snapshot.lock() {
                s.screen_sharing = true;
                s.screen_audio_enabled = req.capture_audio;
                s.screen_mode = req.mode;
                s.active_preset = req.preset;
                s.active_fps = req.target_fps.clamp(30, 144);
            }
            Ok(())
        }

        pub async fn disconnect(self) {}
    }
}

#[cfg(feature = "livekit-rtc")]
pub use live::{LiveCallSession, MicTest, list_audio_apps, list_capture_sources};
#[cfg(not(feature = "livekit-rtc"))]
pub use stub::{LiveCallSession, MicTest, list_audio_apps, list_capture_sources};

#[cfg(feature = "livekit-rtc")]
pub use live::voice;
