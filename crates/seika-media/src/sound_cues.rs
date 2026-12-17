//! Lightweight synthesized call audio cues and incoming ringtone
//! played via native PipeWire (`PwPlayoutStream`) with automatic `cpal` fallback.

#[cfg(feature = "livekit-rtc")]
mod imp {
    use std::f32::consts::TAU;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;

    use cpal::traits::{DeviceTrait, StreamTrait};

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
                            let v = ringtone_sample(idx) * super::gain();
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
                let Some(dev) = crate::devices::fallback(&host, false) else {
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
                            let v = ringtone_sample(idx) * super::gain();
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

    /// Keep device startup off the UI thread.
    pub fn play(cue: super::Cue) {
        if super::gain() == 0. {
            return;
        }
        std::thread::spawn(move || {
            let done = Arc::new(AtomicBool::new(false));
            if pipewire::is_available() {
                let mut idx: u64 = 0;
                let done_cb = done.clone();
                if let Ok(pw) = PwPlayoutStream::start(move |out: &mut [f32], max_frames: u32| {
                    let frames = max_frames as usize;
                    for i in 0..frames {
                        let s = match super::sample(cue, idx) {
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
            let Some(dev) = crate::devices::fallback(&host, false) else {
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
                        let s = match super::sample(cue, idx) {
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

    pub fn play(_: super::Cue) {}
}

pub use imp::{RingtoneHandle, play};

use std::sync::atomic::{AtomicU8, Ordering};
static VOLUME: AtomicU8 = AtomicU8::new(50);
pub fn set_volume(volume: u8) {
    VOLUME.store(volume.min(100), Ordering::Relaxed);
}
#[derive(Clone, Copy, Debug)]
pub enum Cue {
    Call,
    Hangup,
    Mute,
    Unmute,
    Share,
    StopShare,
    Camera,
    StopCamera,
    Joined,
    Left,
}
pub fn play_leave_chime() {
    play(Cue::Left);
}
#[cfg(feature = "livekit-rtc")]
fn gain() -> f32 {
    f32::from(VOLUME.load(Ordering::Relaxed)) / 100.
}
#[cfg(feature = "livekit-rtc")]
fn sample(cue: Cue, index: u64) -> Option<f32> {
    use Cue::*;
    let (notes, length): (&[f32], f32) = match cue {
        Call => (&[440., 659.25], 0.27),
        Hangup => (&[493.88, 329.63], 0.28),
        Mute => (&[294.], 0.12),
        Unmute => (&[587.33], 0.14),
        Share => (&[392., 493.88, 659.25], 0.34),
        StopShare => (&[659.25, 493.88, 392.], 0.32),
        Camera => (&[698.46, 880.], 0.16),
        StopCamera => (&[622.25, 466.16], 0.17),
        Joined => (&[392., 523.25], 0.25),
        Left => (&[523.25, 392.], 0.33),
    };
    let t = index as f32 / 48000.;
    if t >= length {
        return None;
    }
    let span = length / (1. + (notes.len() - 1) as f32 * 0.55);
    let mut value = 0.;
    for (i, freq) in notes.iter().enumerate() {
        let dt = t - i as f32 * span * 0.55;
        if dt >= 0. && dt < span {
            let phase = std::f32::consts::TAU * freq * dt;
            let env = (dt / 0.006).min(1.) * (-4. * dt / span).exp() * ((span - dt) / 0.01).min(1.);
            value += (phase.sin() + 0.16 * (phase * 2.).sin()) * env;
        }
    }
    Some(value * 0.28 * gain())
}

#[cfg(all(test, feature = "livekit-rtc"))]
#[test]
fn cues_are_distinct_short_and_bounded() {
    use Cue::*;
    let mut signals = std::collections::HashSet::new();
    for cue in [
        Call, Hangup, Mute, Unmute, Share, StopShare, Camera, StopCamera, Joined, Left,
    ] {
        let signal: Vec<_> = (0..19200).map_while(|i| sample(cue, i)).collect();
        assert!(signal.len() < 19200 && signal.iter().any(|s| s.abs() > 0.02));
        assert!(signal.iter().all(|s| s.abs() < 1.));
        assert!(signals.insert(signal.iter().map(|s| s.to_bits()).collect::<Vec<_>>()));
    }
}
