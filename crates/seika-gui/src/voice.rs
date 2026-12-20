use super::chat::File;
use super::*;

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

impl SeikaApp {
    pub(crate) fn press_voice(&mut self) {
        if cfg!(feature = "livekit-rtc") && !self.busy() && !self.chat.voice.recording() {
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
    #[cfg(feature = "livekit-rtc")]
    pub(crate) fn play_voice(&mut self, file: File) {
        let key = file.details(&self.chat.dir).0;
        let active = self.chat.voice.playing(&key);
        self.chat.voice = State::default();
        if active {
            return;
        }
        let Some(client) = self.client.clone() else {
            return;
        };
        let path = file.path(&self.chat.dir);
        let (tx, rx) = oneshot::channel();
        let state = &mut self.chat.voice;
        state.playback = Some((key, rx));
        state.started = Some(Instant::now());
        let stop = state.stop.clone();
        self.rt.spawn(async move {
            let result = async {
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
                let bytes = tokio::fs::read(path).await?;
                if stop.load(Ordering::Relaxed) {
                    return Ok(());
                }
                seika_media::rtc::voice::play(bytes, stop).await
            }
            .await;
            let _ = tx.send(result);
        });
    }
    #[cfg(not(feature = "livekit-rtc"))]
    pub(crate) fn play_voice(&mut self, _: File) {}
    pub(super) fn tick_voice(&mut self) -> bool {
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
                Err(TryRecvError::Empty) => return true,
                Ok(Ok(())) => {}
                _ => self.error_banner = Some(format!("[SEIKA-DESK-5011] {}", self.i18n.t(317))),
            }
            state.playback = None;
            return true;
        }
        let Some(rx) = &mut state.capture else {
            return false;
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
