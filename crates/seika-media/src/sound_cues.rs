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
    fn play_samples<F>(mut render: F)
    where
        F: FnMut(u64) -> Option<f32> + Send + 'static,
    {
        std::thread::spawn(move || {
            let done = Arc::new(AtomicBool::new(false));
            if pipewire::is_available() {
                let mut idx: u64 = 0;
                let done_cb = done.clone();
                if let Ok(pw) = PwPlayoutStream::start(move |out: &mut [f32], max_frames: u32| {
                    let frames = max_frames as usize;
                    for i in 0..frames {
                        let s = match render(idx) {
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
                    for _ in 0..24 {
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
                        let s = match render(idx) {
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
                for _ in 0..24 {
                    if done.load(Ordering::Relaxed) {
                        std::thread::sleep(Duration::from_millis(60));
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(30));
                }
            }
        });
    }

    pub fn play(cue: super::Cue) {
        if super::gain() == 0. {
            return;
        }
        play_samples(move |idx| super::sample(cue, idx));
    }

    pub fn play_message_sound(id: u8, volume: u8) {
        let clamped_vol = volume.min(100);
        if clamped_vol == 0 {
            return;
        }
        let sound = id.min((super::MESSAGE_SOUND_COUNT - 1) as u8);
        play_samples(move |idx| super::message_sound_sample(sound, idx, clamped_vol));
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

    pub fn play_message_sound(_: u8, _: u8) {}
}

pub use imp::{RingtoneHandle, play, play_message_sound};

pub const MESSAGE_SOUND_COUNT: usize = 10;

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

#[cfg(feature = "livekit-rtc")]
fn tone(dt: f32, dur: f32, freq: f32, harm2: f32, harm3: f32, decay: f32) -> f32 {
    if dt < 0. || dt >= dur {
        return 0.;
    }
    let env = (dt / 0.005).min(1.) * (-decay * dt / dur).exp() * ((dur - dt) / 0.01).min(1.);
    let phase = std::f32::consts::TAU * freq * dt;
    (phase.sin() + harm2 * (phase * 2.).sin() + harm3 * (phase * 3.).sin()) * env
}

#[cfg(feature = "livekit-rtc")]
fn sweep(dt: f32, dur: f32, f0: f32, f1: f32, decay: f32) -> f32 {
    if dt < 0. || dt >= dur {
        return 0.;
    }
    let env = (dt / 0.004).min(1.) * (-decay * dt / dur).exp() * ((dur - dt) / 0.008).min(1.);
    let phase = std::f32::consts::TAU * (f0 * dt + 0.5 * (f1 - f0) * dt * dt / dur);
    phase.sin() * env
}

#[cfg(feature = "livekit-rtc")]
fn message_sound_sample(id: u8, index: u64, volume: u8) -> Option<f32> {
    let t = index as f32 / 48_000.;
    let vol = f32::from(volume.min(100)) / 100.;
    let (raw, length) = match id {
        // 0: Drop — soft rising droplet
        0 => (sweep(t, 0.16, 587.33, 880., 5.0) * 0.34, 0.16),
        // 1: Chime — shimmering bell ping
        1 => (
            (tone(t, 0.36, 1046.5, 0.28, 0.10, 5.5) + tone(t, 0.30, 3139.5, 0., 0., 8.0) * 0.12)
                * 0.28,
            0.36,
        ),
        // 2: Pop — crisp bubble pop
        2 => (sweep(t, 0.11, 320., 760., 6.0) * 0.36, 0.11),
        // 3: Note — warm marimba tone
        3 => (tone(t, 0.22, 523.25, 0.30, 0.08, 6.0) * 0.32, 0.22),
        // 4: Duo — ascending two-note ping
        4 => (
            (tone(t, 0.16, 659.25, 0.14, 0., 4.5) + tone(t - 0.09, 0.22, 987.77, 0.14, 0., 5.0))
                * 0.28,
            0.31,
        ),
        // 5: Glass — delicate high tap
        5 => (tone(t, 0.24, 1318.51, 0.18, 0.05, 7.0) * 0.28, 0.24),
        // 6: Pulse — double soft blip
        6 => (
            (tone(t, 0.08, 698.46, 0.08, 0., 4.0) + tone(t - 0.12, 0.09, 698.46, 0.08, 0., 4.5))
                * 0.30,
            0.21,
        ),
        // 7: Breeze — gentle descending pair
        7 => (
            (tone(t, 0.19, 880., 0.10, 0., 4.2) + tone(t - 0.11, 0.23, 659.25, 0.10, 0., 4.8))
                * 0.28,
            0.34,
        ),
        // 8: Chord — fast triad arpeggio
        8 => (
            (tone(t, 0.28, 523.25, 0.12, 0., 5.0)
                + tone(t - 0.05, 0.27, 659.25, 0.12, 0., 5.2)
                + tone(t - 0.10, 0.26, 783.99, 0.12, 0., 5.4))
                * 0.22,
            0.36,
        ),
        // 9: Echo — warm ping with quiet repeat
        _ => (
            (tone(t, 0.20, 783.99, 0.16, 0., 5.8)
                + tone(t - 0.15, 0.26, 783.99, 0.10, 0., 6.0) * 0.45)
                * 0.30,
            0.41,
        ),
    };
    if t >= length {
        return None;
    }
    Some((raw * vol).clamp(-0.9, 0.9))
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

#[cfg(all(test, feature = "livekit-rtc"))]
#[test]
fn message_sounds_are_distinct_short_and_bounded() {
    let mut signals = std::collections::HashSet::new();
    for id in 0..MESSAGE_SOUND_COUNT as u8 {
        let signal: Vec<_> = (0..24_000)
            .map_while(|i| message_sound_sample(id, i, 100))
            .collect();
        assert!(
            !signal.is_empty() && signal.len() < 24_000,
            "sound {id} length"
        );
        assert!(signal.iter().any(|s| s.abs() > 0.02), "sound {id} silent");
        assert!(signal.iter().all(|s| s.abs() < 1.), "sound {id} clipped");
        assert!(
            signals.insert(signal.iter().map(|s| s.to_bits()).collect::<Vec<_>>()),
            "sound {id} duplicate"
        );
    }
}
