use super::chat::File;
use super::*;
use seika_media::rtc::{VoicePosition, VoiceShape};
use std::sync::Mutex;
type Clip = Arc<[u8]>;
type Prepared = std::io::Result<(VoiceShape, Clip)>;
#[derive(Default)]
pub(crate) struct Waves {
    pending: RefCell<HashMap<String, oneshot::Receiver<Prepared>>>,
    pub visible: Rc<RefCell<HashMap<String, File>>>,
    pub shapes: HashMap<String, Option<VoiceShape>>,
    clips: HashMap<String, Clip>,
    pub dragging: Option<(f32, f32, u32)>,
}
impl Waves {
    fn poll(&mut self) -> bool {
        let mut dirty = false;
        self.pending.get_mut().retain(|id, rx| {
            match rx.try_recv() {
                Err(TryRecvError::Empty) => return true,
                Ok(Ok((shape, data))) => {
                    if self.clips.values().map(|b| b.len()).sum::<usize>() + data.len()
                        > 32 * 1024 * 1024
                    {
                        self.clips.clear();
                    }
                    self.shapes.insert(id.clone(), Some(shape));
                    self.clips.insert(id.clone(), data);
                }
                _ => {
                    self.shapes.insert(id.clone(), None);
                }
            }
            dirty = true;
            false
        });
        dirty
    }
}
pub fn key(file: &File) -> String {
    match file {
        File::Remote(att) => format!("remote-{}", att.id),
        File::Voice(id) => id.to_string(),
        File::Local(path) => path.to_string_lossy().to_string(),
        File::Pasted(id, _) => id.to_string(),
    }
}
#[cfg(feature = "livekit-rtc")]
async fn read_clip(
    file: File,
    path: Option<PathBuf>,
    client: SeikaClient,
) -> std::io::Result<Clip> {
    let temp;
    let path = if let File::Remote(att) = file {
        if !(1..=32 * 1024 * 1024).contains(&att.size_bytes) {
            return Err(std::io::ErrorKind::InvalidData.into());
        }
        temp = tempfile::tempdir()?;
        let target = temp.path().join("message.ogg");
        client
            .download_file(att.id, att.size_bytes, &target)
            .await
            .map_err(|_| std::io::ErrorKind::InvalidData)?;
        target
    } else {
        path.ok_or(std::io::ErrorKind::NotFound)?
    };
    if tokio::fs::metadata(&path).await?.len() > 32 * 1024 * 1024 {
        return Err(std::io::ErrorKind::InvalidData.into());
    }
    Ok(tokio::fs::read(path).await?.into())
}

pub fn is_voice(name: &str) -> bool {
    name.starts_with("voice-") && name.ends_with(".ogg")
}

#[derive(Default)]
pub(crate) struct State {
    press: Option<Instant>,
    capture: Option<oneshot::Receiver<std::io::Result<Vec<u8>>>>,
    playback: Option<(String, oneshot::Receiver<std::io::Result<()>>)>,
    started: Option<Instant>,
    stop: Arc<AtomicBool>,
    held: bool,
    pub control: Arc<Mutex<VoicePosition>>,
}
impl Drop for State {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}
impl State {
    pub fn recording(&self) -> bool {
        self.capture.is_some()
    }
    pub fn playing(&self, name: &str) -> bool {
        self.playback.as_ref().is_some_and(|(key, _)| key == name)
    }
    pub fn timer(&self) -> String {
        let n = self.started.map_or(0, |t| t.elapsed().as_secs());
        format!("{}:{:02}", n / 60, n % 60)
    }
    pub fn consume_click(&mut self) -> bool {
        std::mem::take(&mut self.held)
    }
}

fn empty_composer(draft: &super::chat::Draft, text: &str) -> bool {
    draft.edit.is_none()
        && text.trim().is_empty()
        && draft.files.is_empty()
        && draft.shares.is_empty()
}

impl SeikaApp {
    pub(crate) fn can_record_voice(&self) -> bool {
        cfg!(feature = "livekit-rtc")
            && self.selected_chat_id.is_some()
            && !self.busy()
            && !self.chat.voice.recording()
            && empty_composer(&self.chat.draft, &self.message_draft)
    }

    pub(crate) fn press_voice(&mut self) {
        self.chat.voice.press = None;
        if self.can_record_voice() {
            self.chat.voice.press = Some(Instant::now());
            self.chat.voice.held = false;
        }
    }
    pub(super) fn release_voice(&mut self) {
        self.chat.voice.press = None;
        if self.chat.voice.recording() {
            self.chat.voice.stop.store(true, Ordering::Relaxed);
        }
    }

    pub(crate) fn shape(&self, file: &File) -> Option<VoiceShape> {
        let id = key(file);
        if let Some(shape) = self.chat.waves.shapes.get(&id) {
            return *shape;
        }
        #[cfg(feature = "livekit-rtc")]
        {
            let mut queue = self.chat.waves.pending.borrow_mut();
            if queue.len() >= 2 || queue.contains_key(&id) {
                return None;
            }
            let client = self.client.clone()?;
            let file = file.clone();
            let path = file.path(&self.chat.dir);
            let (tx, rx) = oneshot::channel();
            queue.insert(id, rx);
            self.rt.spawn(async move {
                let result = async {
                    let bytes = read_clip(file, path, client).await?;
                    if tx.is_closed() {
                        return Err(std::io::ErrorKind::Interrupted.into());
                    }
                    tokio::task::spawn_blocking(move || {
                        seika_media::rtc::voice::waveform(bytes.clone()).map(|shape| (shape, bytes))
                    })
                    .await
                    .map_err(std::io::Error::other)?
                }
                .await;
                let _ = tx.send(result);
            });
        }
        None
    }
    #[cfg(feature = "livekit-rtc")]
    pub(crate) fn play_voice(&mut self, file: File) {
        let key = key(&file);
        if self.chat.voice.playing(&key) {
            let mut c = self.chat.voice.control.lock().unwrap();
            c.paused = !c.paused;
            return;
        }
        let Some(client) = self.client.clone() else {
            return;
        };
        let path = file.path(&self.chat.dir);
        let clip = self.chat.waves.clips.get(&key).cloned();
        let speed = self.chat.voice.control.lock().unwrap().speed;
        self.chat.voice = State::default();
        let (tx, rx) = oneshot::channel();
        let state = &mut self.chat.voice;
        state.playback = Some((key, rx));
        let stop = state.stop.clone();
        let control = state.control.clone();
        control.lock().unwrap().speed = speed;
        self.rt.spawn(async move {
            let result = async {
                let data = match clip {
                    Some(bytes) => bytes,
                    None => read_clip(file, path, client).await?,
                };
                if stop.load(Ordering::Relaxed) {
                    return Ok(());
                }
                seika_media::rtc::voice::play(data, stop, control).await
            }
            .await;
            let _ = tx.send(result);
        });
    }
    pub(crate) fn seek_voice(&mut self, x: Pixels) {
        if let Some((left, width, duration)) = self.chat.waves.dragging {
            let ms =
                (((f32::from(x) - left) / width.max(1.)).clamp(0., 1.) * duration as f32) as u32;
            let mut control = self.chat.voice.control.lock().unwrap();
            control.elapsed_ms = ms;
            control.seek = Some(ms);
        }
    }
    #[cfg(not(feature = "livekit-rtc"))]
    pub(crate) fn play_voice(&mut self, _: File) {}
    pub(super) fn tick_voice(&mut self) -> bool {
        let updated = self.chat.waves.poll();
        let visible = std::mem::take(&mut *self.chat.waves.visible.borrow_mut());
        for file in visible.values() {
            self.shape(file);
        }
        #[cfg(feature = "livekit-rtc")]
        if self.chat.voice.press.is_some() && !self.can_record_voice() {
            self.chat.voice.press = None;
        }
        #[cfg(feature = "livekit-rtc")]
        if self
            .chat
            .voice
            .press
            .is_some_and(|t| t.elapsed() >= Duration::from_millis(350))
        {
            self.chat.voice = State::default();
            let state = &mut self.chat.voice;
            state.held = true;
            let (tx, rx) = oneshot::channel();
            state.capture = Some(rx);
            state.started = Some(Instant::now());
            let stop = state.stop.clone();
            let audio = self.audio.clone();
            self.rt.spawn(async move {
                let _ = tx.send(seika_media::rtc::voice::record(audio, stop).await);
            });
        }
        let state = &mut self.chat.voice;
        if let Some((_, rx)) = &mut state.playback {
            match rx.try_recv() {
                Err(TryRecvError::Empty) => {
                    return updated || !state.control.lock().unwrap().paused;
                }
                Ok(Ok(())) => {}
                _ => self.error_banner = Some(format!("[SEIKA-DESK-5011] {}", self.i18n.t(317))),
            }
            state.playback = None;
            return true;
        }
        let Some(rx) = &mut state.capture else {
            return updated;
        };
        let bytes = match rx.try_recv() {
            Err(TryRecvError::Empty) => return true,
            Ok(Ok(v)) => Some(v),
            _ => None,
        };
        state.capture = None;
        if let Some(bytes) = bytes {
            let file = File::Voice(Uuid::now_v7());
            let path = file.path(&self.chat.dir).unwrap();
            if std::fs::create_dir_all(&self.chat.dir)
                .and_then(|_| std::fs::write(path, bytes))
                .is_ok()
            {
                self.chat.draft.files.push(file);
                self.save_chat();
                return true;
            }
        }
        self.error_banner = Some(format!("[SEIKA-DESK-5010] {}", self.i18n.t(316)));
        true
    }
}

#[cfg(test)]
mod recording_tests {
    use super::*;
    #[test]
    fn only_a_blank_non_editing_composer_can_arm_the_mic() {
        let mut draft = super::super::chat::Draft::default();
        assert!(empty_composer(&draft, ""));
        assert!(!empty_composer(&draft, "текст"));
        draft.edit = Some(Uuid::nil());
        assert!(!empty_composer(&draft, ""));
        draft.edit = None;
        draft.files.push(File::Voice(Uuid::nil()));
        assert!(!empty_composer(&draft, ""));
    }
}
