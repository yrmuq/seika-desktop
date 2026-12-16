//! Lightweight synthesized call audio cues (incoming ringtone + participant-left chime)
//! played via native PipeWire (`PwPlayoutStream`) with automatic `cpal` fallback.

#[cfg(feature = "livekit-rtc")]
mod imp {
    use std::f32::consts::TAU;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;

    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

    use crate::pipewire::{self, PwPlayoutStream};

    const SAMPLE_RATE: f32 = 48_000.0;

    /// Generates one stereo sample of a soft, pleasant melodic incoming-call ringtone
    /// (2.8 s cycle: gentle 3-note chime arpeggio followed by 1.9 s pause).
    fn ringtone_sample(sample_idx: u64) -> f32 {
        let cycle_len = (SAMPLE_RATE * 2.8) as u64;
        let pos = (sample_idx % cycle_len) as f32 / SAMPLE_RATE;

        // Three soft marimba-like notes: C5 (523.25 Hz), E5 (659.25 Hz), G5 (783.99 Hz)
        let notes: [(f32, f32, f32); 3] = [
            (0.00, 0.24, 523.25),
            (0.22, 0.24, 659.25),
            (0.44, 0.42, 783.99),
        ];

        let mut acc = 0.0f32;
        for (start, dur, freq) in notes {
            if pos >= start && pos < start + dur {
                let t = pos - start;
                let attack = (t / 0.012).min(1.0);
                let decay = (-t * 7.5).exp();
                let env = attack * decay;
                let tone = (TAU * freq * t).sin() + 0.22 * (TAU * freq * 2.0 * t).sin();
                acc += tone * env * 0.22;
            }
        }
        acc.clamp(-0.6, 0.6)
    }

    /// Generates one stereo sample of a crisp 360 ms descending 2-note "participant left" chime.
    fn leave_chime_sample(sample_idx: u64) -> Option<f32> {
        let total = (SAMPLE_RATE * 0.36) as u64;
        if sample_idx >= total {
            return None;
        }
        let pos = sample_idx as f32 / SAMPLE_RATE;
        let mut acc = 0.0f32;
        for (start, dur, freq) in [(0.00f32, 0.16f32, 523.25f32), (0.12, 0.24, 392.00)] {
            if pos >= start && pos < start + dur {
                let t = pos - start;
                let attack = (t / 0.008).min(1.0);
                let decay = (-t * 11.0).exp();
                let tone = (TAU * freq * t).sin() + 0.18 * (TAU * freq * 2.0 * t).sin();
                acc += tone * attack * decay * 0.24;
            }
        }
        Some(acc.clamp(-0.6, 0.6))
    }

    pub struct RingtoneHandle {
        stop: Arc<AtomicBool>,
        pw: Option<PwPlayoutStream>,
        cpal_thread: Option<std::thread::JoinHandle<()>>,
    }

    impl RingtoneHandle {
        pub fn start() -> Self {
            let stop = Arc::new(AtomicBool::new(false));
            if pipewire::is_available() {
                let mut idx: u64 = 0;
                let stop_cb = stop.clone();
                if let Ok(pw) = PwPlayoutStream::start(move |out: &mut [f32], max_frames: u32| {
                    let frames = max_frames as usize;
                    let stopped = stop_cb.load(Ordering::Relaxed);
                    for i in 0..frames {
                        let s = if stopped {
                            0.0
                        } else {
                            let v = ringtone_sample(idx);
                            idx = idx.wrapping_add(1);
                            v
                        };
                        let base = i * 2;
                        if base + 1 < out.len() {
                            out[base] = s;
                            out[base + 1] = s;
                        }
                    }
                    max_frames
                }) {
                    return Self {
                        stop,
                        pw: Some(pw),
                        cpal_thread: None,
                    };
                }
            }

            let th_stop = stop.clone();
            let th = std::thread::spawn(move || {
                let host = cpal::default_host();
                let Some(dev) = host.default_output_device() else {
                    return;
                };
                let cfg = cpal::StreamConfig {
                    channels: 2,
                    sample_rate: 48_000,
                    buffer_size: cpal::BufferSize::Default,
                };
                let mut idx: u64 = 0;
                let Ok(stream) = dev.build_output_stream(
                    cfg,
                    move |data: &mut [f32], _| {
                        for pair in data.as_chunks_mut::<2>().0 {
                            let v = ringtone_sample(idx);
                            idx = idx.wrapping_add(1);
                            pair[0] = v;
                            pair[1] = v;
                        }
                    },
                    |_| {},
                    None,
                ) else {
                    return;
                };
                if stream.play().is_err() {
                    return;
                }
                while !th_stop.load(Ordering::Relaxed) {
                    std::thread::sleep(Duration::from_millis(40));
                }
            });

            Self {
                stop,
                pw: None,
                cpal_thread: Some(th),
            }
        }
    }

    impl Drop for RingtoneHandle {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Relaxed);
            drop(self.pw.take());
            if let Some(th) = self.cpal_thread.take() {
                let _ = th.join();
            }
        }
    }

    /// Plays a brief descending chime on a background thread when a peer leaves a call.
    pub fn play_leave_chime() {
        std::thread::spawn(|| {
            let done = Arc::new(AtomicBool::new(false));
            if pipewire::is_available() {
                let mut idx: u64 = 0;
                let done_cb = done.clone();
                if let Ok(pw) = PwPlayoutStream::start(move |out: &mut [f32], max_frames: u32| {
                    let frames = max_frames as usize;
                    for i in 0..frames {
                        let s = match leave_chime_sample(idx) {
                            Some(v) => {
                                idx += 1;
                                v
                            }
                            None => {
                                done_cb.store(true, Ordering::Relaxed);
                                0.0
                            }
                        };
                        let base = i * 2;
                        if base + 1 < out.len() {
                            out[base] = s;
                            out[base + 1] = s;
                        }
                    }
                    max_frames
                }) {
                    for _ in 0..20 {
                        if done.load(Ordering::Relaxed) {
                            std::thread::sleep(Duration::from_millis(60));
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(30));
                    }
                    drop(pw);
                    return;
                }
            }

            let host = cpal::default_host();
            let Some(dev) = host.default_output_device() else {
                return;
            };
            let cfg = cpal::StreamConfig {
                channels: 2,
                sample_rate: 48_000,
                buffer_size: cpal::BufferSize::Default,
            };
            let mut idx: u64 = 0;
            let done_cb = done.clone();
            let Ok(stream) = dev.build_output_stream(
                cfg,
                move |data: &mut [f32], _| {
                    for pair in data.as_chunks_mut::<2>().0 {
                        let s = match leave_chime_sample(idx) {
                            Some(v) => {
                                idx += 1;
                                v
                            }
                            None => {
                                done_cb.store(true, Ordering::Relaxed);
                                0.0
                            }
                        };
                        pair[0] = s;
                        pair[1] = s;
                    }
                },
                |_| {},
                None,
            ) else {
                return;
            };
            if stream.play().is_ok() {
                std::thread::sleep(Duration::from_millis(450));
            }
        });
    }
}

#[cfg(not(feature = "livekit-rtc"))]
mod imp {
    pub struct RingtoneHandle;

    impl RingtoneHandle {
        pub fn start() -> Self {
            Self
        }
    }

    pub fn play_leave_chime() {}
}

pub use imp::{RingtoneHandle, play_leave_chime};
