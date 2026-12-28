use nnnoiseless::DenoiseState;

/// Exact 10 ms frame length at 48 kHz required by RNNoise (`nnnoiseless`).
pub const RNNOISE_FRAME_SIZE: usize = DenoiseState::FRAME_SIZE;

/// Transparent studio soft-knee limiter: 100% linear up to `0.85`, smoothly saturates up to `1.0`
/// so vocal peaks and multi-speaker sums never suffer harsh digital clipping.
#[inline]
pub fn soft_limit(x: f32) -> f32 {
    const KNEE: f32 = 0.85;
    let ax = x.abs();
    if ax <= KNEE {
        x
    } else {
        let excess = (ax - KNEE) / (1.0 - KNEE);
        let shaped = KNEE + (1.0 - KNEE) * excess.tanh();
        shaped.copysign(x)
    }
}

/// Converts user microphone volume percentage (`0..=200`) into a clean trim multiplier on top
/// of the automatic voice leveler:
/// - `0%` -> `0.0` (muted)
/// - `100%` -> `1.0` (nominal broadcast level, ~`-13 dBFS` RMS)
/// - `200%` -> `2.5` (`+8 dB` extra boost)
#[inline]
pub fn mic_trim_gain(percent: u8) -> f32 {
    let p = f32::from(percent.min(200));
    if p <= 100.0 {
        p / 100.0
    } else {
        1.0 + 1.5 * ((p - 100.0) / 100.0)
    }
}

/// Converts call playback volume percentage (`0..=200`) into linear gain:
/// - `0%` -> `0.0`
/// - `100%` -> `1.0`
/// - `200%` -> `2.0` (`+6 dB`)
#[inline]
pub fn playback_gain(percent: u16) -> f32 {
    f32::from(percent.min(200)) / 100.0
}

#[cfg(any(feature = "livekit-rtc", test))]
pub(crate) fn apply_share_volume(samples: &mut [i16], percent: u16) {
    match percent {
        0 => samples.fill(0),
        100 => {}
        _ => {
            let gain = playback_gain(percent);
            for sample in samples {
                let value = f32::from(*sample) * gain;
                *sample = if gain > 1. {
                    (soft_limit(value / 32768.) * 32768.).round() as i16
                } else {
                    value.round() as i16
                };
            }
        }
    }
}

/// Neural RNNoise denoiser (`nnnoiseless`) + impulsive mouse-click / keyboard-clack suppressor.
///
/// Runs on 48 kHz 10 ms (`480`-sample) stereo frames BEFORE `StudioVoiceLeveler` so steady fan,
/// AC, and room hum are removed prior to auto-gain boost instead of being amplified.
pub struct StudioNoiseSuppressor {
    dry_frame: [[f32; 2]; RNNOISE_FRAME_SIZE],
    state_l: Box<DenoiseState<'static>>,
    state_r: Box<DenoiseState<'static>>,
    in_l: [f32; RNNOISE_FRAME_SIZE],
    in_r: [f32; RNNOISE_FRAME_SIZE],
    out_l: [f32; RNNOISE_FRAME_SIZE],
    out_r: [f32; RNNOISE_FRAME_SIZE],
    /// Smoothed neural VAD probability (`0.0..=1.0`).
    vad_smooth: f32,
    /// Remaining 10 ms frames of speech hangover so trailing syllables aren't clipped.
    speech_hold_blocks: u8,
    /// Smoothed residual gate gain for high NS / click suppression modes.
    gate_gain: f32,
    /// Low-pass state (~2.2 kHz) for isolating high-frequency click/keyboard transients.
    hf_lp_l: f32,
    hf_lp_r: f32,
    /// Slow envelope of normal high-frequency speech energy.
    hf_slow_env: f32,
}

impl Default for StudioNoiseSuppressor {
    fn default() -> Self {
        Self::new()
    }
}

impl StudioNoiseSuppressor {
    pub fn new() -> Self {
        Self {
            dry_frame: [[0.0; 2]; RNNOISE_FRAME_SIZE],
            state_l: DenoiseState::new(),
            state_r: DenoiseState::new(),
            in_l: [0.0; RNNOISE_FRAME_SIZE],
            in_r: [0.0; RNNOISE_FRAME_SIZE],
            out_l: [0.0; RNNOISE_FRAME_SIZE],
            out_r: [0.0; RNNOISE_FRAME_SIZE],
            vad_smooth: 0.0,
            speech_hold_blocks: 0,
            gate_gain: 1.0,
            hf_lp_l: 0.0,
            hf_lp_r: 0.0,
            hf_slow_env: 0.01,
        }
    }

    /// Processes one 10 ms (`480`-frame) stereo slice in place.
    ///
    /// - `ns_level`: 0 to 100 percent.
    /// - `click_suppression`: suppresses impulsive mouse clicks & mechanical keyboard strokes
    ///   using RNNoise neural VAD + high-frequency transient clamping.
    ///
    /// Returns the neural VAD probability (`0.0..=1.0`) for the frame (or `1.0` when bypassed).
    pub fn process_frame_in_place(
        &mut self,
        frames: &mut [[f32; 2]; RNNOISE_FRAME_SIZE],
        ns_level: u8,
        click_suppression: u8,
    ) -> f32 {
        let level = ns_level.min(100);
        let clicks = f32::from(click_suppression.min(100)) / 100.;
        if level == 0 && clicks == 0. {
            self.dry_frame = *frames;
            self.gate_gain = 1.0;
            return 1.0;
        }

        // Check whether L and R are identical (mono mic / rescued XLR) to avoid redundant neural pass.
        let mut is_mono = true;
        for (i, &[l, r]) in frames.iter().enumerate() {
            self.in_l[i] = l * 32768.0;
            self.in_r[i] = r * 32768.0;
            if (l - r).abs() > 1e-6 {
                is_mono = false;
            }
        }

        let vad_l = self.state_l.process_frame(&mut self.out_l, &self.in_l);
        let vad = if is_mono {
            self.out_r.copy_from_slice(&self.out_l);
            vad_l
        } else {
            let vad_r = self.state_r.process_frame(&mut self.out_r, &self.in_r);
            vad_l.max(vad_r)
        };

        // Scale VAD threshold and wet blend with NS strength (matches PipeWire RNNoise plugin
        // tuning: steady fan/room hum often scores 0.2..0.6 VAD while human speech hits 0.85..0.99).
        let wet = f32::from(level) / 100.;
        let vad_thresh = 0.38 + 0.44 * wet;

        // Smooth VAD with fast attack, smooth release; keep 180 ms speech hold so words never cut.
        let vad_coeff = if vad > self.vad_smooth { 0.65 } else { 0.22 };
        self.vad_smooth += (vad - self.vad_smooth) * vad_coeff;
        if vad >= vad_thresh || self.vad_smooth >= vad_thresh {
            self.speech_hold_blocks = 18; // 180 ms hangover
        } else {
            self.speech_hold_blocks = self.speech_hold_blocks.saturating_sub(1);
        }
        let speech_active = self.speech_hold_blocks > 0;

        // Wet/dry blend by NS strength level (0%..100%).

        // RNNoise synthesis returns the previous 10 ms block.
        let aligned = std::mem::replace(&mut self.dry_frame, *frames);
        let dry = 1.0 - wet;

        // Residual floor attenuation during non-speech for NS and/or click suppression.
        let target_gate = if speech_active {
            1.0f32
        } else {
            let ns_floor = (1.0 - wet).powf(1.5).max(0.005);
            ns_floor.min(1. - clicks * 0.975)
        };

        // High-pass coefficient (~2.2 kHz at 48 kHz) for click transient isolation.
        const LP_ALPHA: f32 = 0.25;

        for (i, frame) in frames.iter_mut().enumerate() {
            let [left, right] = if level == 0 { *frame } else { aligned[i] };
            let mut l = left * dry + (self.out_l[i] / 32768.0) * wet;
            let mut r = right * dry + (self.out_r[i] / 32768.0) * wet;

            if clicks > 0. {
                // Limit the innovation before updating the filters so a click cannot raise its own threshold.
                let hf_l = l - self.hf_lp_l;
                let hf_r = r - self.hf_lp_r;
                let hf_mag = hf_l.abs().max(hf_r.abs());
                let threshold =
                    (self.hf_slow_env * if speech_active { 3.0 } else { 2.0 }).max(0.012);
                let ratio = 1. - clicks * (1. - threshold / hf_mag.max(threshold));
                l = self.hf_lp_l + hf_l * ratio;
                r = self.hf_lp_r + hf_r * ratio;
                self.hf_lp_l += (l - self.hf_lp_l) * LP_ALPHA;
                self.hf_lp_r += (r - self.hf_lp_r) * LP_ALPHA;
                self.hf_slow_env += (hf_mag.min(threshold) - self.hf_slow_env) * 0.002;
            }

            // Per-sample smooth gate transition (~4 ms attack, ~60 ms release -> zero clicks).
            let g_coeff = if target_gate > self.gate_gain {
                0.006
            } else {
                0.0004
            };
            self.gate_gain += (target_gate - self.gate_gain) * g_coeff;

            frame[0] = l * self.gate_gain;
            frame[1] = r * self.gate_gain;
        }

        vad
    }
}

/// Transparent studio voice auto-leveler (broadcast RMS normalizer + DC-blocking HPF).
///
/// Designed for raw Linux microphones (PipeWire/ALSA) that commonly peak around `-30..-22 dBFS`:
/// - Removes sub-20 Hz DC offset from USB interfaces without coloring voice timbre.
/// - Tracks active speech RMS only above `-48 dBFS` (`0.004`) so background room noise during
///   pauses is NEVER pumped up.
/// - Smoothly applies up to `+21.6 dB` (`12.0x`) makeup gain so normal speech lands at a loud,
///   full `-13 dBFS` RMS (`~0.22`), comparable to Mattermost/Discord AGC2, with fast downward
///   slew on shouts and transparent soft-knee limiting.
#[derive(Debug, Clone)]
pub struct StudioVoiceLeveler {
    dc_prev_in: [f32; 2],
    dc_prev_out: [f32; 2],
    speech_rms: f32,
    current_gain: f32,
    sample_rate: f32,
}

impl StudioVoiceLeveler {
    const TARGET_RMS: f32 = 0.22; // ~ -13.1 dBFS broadcast voice target
    const SPEECH_FLOOR: f32 = 0.004; // ~ -48 dBFS (ignore silence / room hum)
    const MIN_GAIN: f32 = 1.0;
    const MAX_GAIN: f32 = 12.0; // +21.6 dB automatic boost for quiet mics

    pub fn new(sample_rate_hz: u32) -> Self {
        Self {
            dc_prev_in: [0.0, 0.0],
            dc_prev_out: [0.0, 0.0],
            // Start with gentle 3.0x (+9.5 dB) initial estimate so the very first syllable
            // isn't whisper-quiet while still avoiding sudden jumps on loud mics.
            speech_rms: Self::TARGET_RMS / 3.0,
            current_gain: 3.0,
            sample_rate: (sample_rate_hz.max(8_000)) as f32,
        }
    }

    /// Removes DC offset (~20 Hz 1-pole high-pass) from a single stereo sample pair.
    #[inline]
    pub fn dc_block(&mut self, l: f32, r: f32) -> [f32; 2] {
        // alpha = 1 / (1 + 2*pi*20/fs) ≈ 0.9974 at 48 kHz
        let alpha = 1.0 / (1.0 + (2.0 * std::f32::consts::PI * 20.0) / self.sample_rate);
        let out_l = l - self.dc_prev_in[0] + alpha * self.dc_prev_out[0];
        let out_r = r - self.dc_prev_in[1] + alpha * self.dc_prev_out[1];
        self.dc_prev_in = [l, r];
        self.dc_prev_out = [out_l, out_r];
        [out_l, out_r]
    }

    /// Updates the auto-gain tracker for a block of `block_frames` stereo samples with the
    /// measured pre-gain RMS and peak amplitude, returning the smooth gain to apply.
    pub fn update_block(&mut self, block_rms: f32, block_peak: f32, block_frames: usize) -> f32 {
        let dt_sec = (block_frames.max(1) as f32) / self.sample_rate;

        if block_rms >= Self::SPEECH_FLOOR {
            // Track speech loudness: faster when voice gets louder (~80 ms), smooth when quieter (~400 ms).
            let tau = if block_rms > self.speech_rms {
                0.08
            } else {
                0.40
            };
            let coeff = 1.0 - (-dt_sec / tau).exp();
            self.speech_rms += (block_rms - self.speech_rms) * coeff;
        }

        let mut desired = (Self::TARGET_RMS / self.speech_rms.max(Self::SPEECH_FLOOR))
            .clamp(Self::MIN_GAIN, Self::MAX_GAIN);

        // Peak safety ceiling: if this block would slam past 0.88 even before soft_limit,
        // pull desired gain down quickly so loud laughs/shouts stay clean.
        if block_peak > 0.001 && block_peak * desired > 0.88 {
            desired = (0.88 / block_peak).clamp(0.5, desired);
        }

        let slew_tau = if desired < self.current_gain {
            0.025 // 25 ms fast pull-down on loud spikes
        } else {
            0.25 // 200 ms smooth upward ride
        };
        let slew_coeff = 1.0 - (-dt_sec / slew_tau).exp();
        self.current_gain += (desired - self.current_gain) * slew_coeff;
        self.current_gain
    }

    pub fn current_gain(&self) -> f32 {
        self.current_gain
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn screen_audio_respects_mute_unity_and_boost_without_wrapping() {
        let input = [i16::MIN, -600, 0, 800, i16::MAX];
        let mut audio = input;
        apply_share_volume(&mut audio, 100);
        assert_eq!(audio, input);
        apply_share_volume(&mut audio, 50);
        assert_eq!(audio, [-16384, -300, 0, 400, 16384]);
        audio = input;
        apply_share_volume(&mut audio, 200);
        assert_eq!(&audio[1..4], &[-1200, 0, 1600]);
        assert!(audio[0] < -30000 && audio[4] > 30000);
        apply_share_volume(&mut audio, 0);
        assert_eq!(audio, [0; 5]);
    }

    #[test]
    fn quiet_mic_is_boosted_to_broadcast_level() {
        let mut lvl = StudioVoiceLeveler::new(48_000);
        // Simulate a quiet -30 dBFS Linux mic (RMS = 0.03) speaking for 2 seconds in 10ms blocks.
        let mut gain = 1.0;
        for _ in 0..200 {
            gain = lvl.update_block(0.03, 0.06, 480);
        }
        let out_rms = 0.03 * gain;
        assert!(
            (0.18..=0.26).contains(&out_rms),
            "expected broadcast RMS ~0.22, got {out_rms} (gain={gain})"
        );
    }

    #[test]
    fn silence_does_not_pump_background_noise() {
        let mut lvl = StudioVoiceLeveler::new(48_000);
        for _ in 0..200 {
            lvl.update_block(0.10, 0.20, 480);
        }
        let speech_gain = lvl.current_gain();
        for _ in 0..300 {
            lvl.update_block(0.001, 0.002, 480);
        }
        let after_silence_gain = lvl.current_gain();
        assert!(
            (after_silence_gain - speech_gain).abs() < 0.25,
            "silence pumped gain from {speech_gain} to {after_silence_gain}"
        );
    }

    #[test]
    fn loud_shout_pulls_gain_down_and_never_clips() {
        let mut lvl = StudioVoiceLeveler::new(48_000);
        for _ in 0..100 {
            lvl.update_block(0.03, 0.06, 480);
        }
        assert!(lvl.current_gain() > 5.0);
        let mut gain = lvl.current_gain();
        for _ in 0..15 {
            gain = lvl.update_block(0.6, 0.9, 480);
        }
        assert!(
            gain < 1.5,
            "expected rapid attenuation on shout, got {gain}"
        );
        assert!(soft_limit(0.9 * gain).abs() <= 1.0);
    }

    #[test]
    fn rnnoise_suppresses_steady_background_noise() {
        let mut ns = StudioNoiseSuppressor::new();
        // Deterministic pseudo-random stationary white/fan noise at -24 dBFS (~0.06 RMS).
        let mut seed = 0x1234_5678u32;
        let mut next_noise = || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let u = ((seed >> 8) as f32) / 16777216.0;
            (u * 2.0 - 1.0) * 0.10
        };

        let mut in_rms = 0.0f32;
        let mut out_rms = 0.0f32;
        for blk in 0..80 {
            let mut buf = [[0.0f32; 2]; RNNOISE_FRAME_SIZE];
            for sample in &mut buf {
                let s = next_noise();
                *sample = [s, s];
            }
            if blk == 79 {
                in_rms = (buf.iter().map(|s| s[0] * s[0]).sum::<f32>() / 480.0).sqrt();
            }
            ns.process_frame_in_place(&mut buf, 100, 0);
            if blk == 79 {
                out_rms = (buf.iter().map(|s| s[0] * s[0]).sum::<f32>() / 480.0).sqrt();
            }
        }
        assert!(
            out_rms < in_rms * 0.15,
            "expected strong stationary noise reduction: in={in_rms}, out={out_rms}"
        );
    }

    #[test]
    fn click_suppressor_attenuates_sharp_impulse_during_silence() {
        let mut ns = StudioNoiseSuppressor::new();
        // Warm up with 400 ms silence
        for _ in 0..40 {
            let mut quiet = [[0.0005f32; 2]; RNNOISE_FRAME_SIZE];
            ns.process_frame_in_place(&mut quiet, 0, 100);
        }
        // Inject a sharp 3 ms mouse click spike at 0.70 amplitude
        let mut click_buf = [[0.0f32; 2]; RNNOISE_FRAME_SIZE];
        for (i, sample) in click_buf.iter_mut().enumerate().take(120) {
            let v = if i % 2 == 0 { 0.70 } else { -0.70 };
            *sample = [v, v];
        }
        ns.process_frame_in_place(&mut click_buf, 0, 100);
        let peak_after = click_buf.iter().map(|s| s[0].abs()).fold(0.0f32, f32::max);
        assert!(
            peak_after < 0.08,
            "expected mouse click impulse to be heavily attenuated, got peak={peak_after}"
        );
    }

    #[test]
    fn quarter_strength_blends_the_same_audio_block() {
        let mut ns = StudioNoiseSuppressor::new();
        ns.speech_hold_blocks = 18;
        let mut first = [[0.1; 2]; RNNOISE_FRAME_SIZE];
        ns.process_frame_in_place(&mut first, 25, 0);
        let mut next = [[-0.1; 2]; RNNOISE_FRAME_SIZE];
        ns.process_frame_in_place(&mut next, 25, 0);
        for (frame, wet) in next.iter().zip(ns.out_l) {
            assert!((frame[0] - (0.075 + wet / 32768.0 * 0.25)).abs() < 1e-6);
        }
    }

    #[test]
    fn attenuates_clicks_over_voiced_audio_without_muting_the_tone() {
        let mut ns = StudioNoiseSuppressor::new();
        let tone =
            std::array::from_fn(|i| [0.12 * (std::f32::consts::TAU * i as f32 / 240.0).sin(); 2]);
        for _ in 0..10 {
            let mut frame = tone;
            ns.speech_hold_blocks = 18;
            ns.process_frame_in_place(&mut frame, 0, 100);
        }
        let mut frame = tone;
        for (i, sample) in frame[160..240].iter_mut().enumerate() {
            *sample = [sample[0] + if i % 2 == 0 { 0.5 } else { -0.5 }; 2];
        }
        ns.process_frame_in_place(&mut frame, 0, 100);
        assert!(frame[160..240].iter().all(|s| s[0].abs() < 0.22));
        assert!(
            frame[280..]
                .iter()
                .zip(&tone[280..])
                .all(|(a, b)| (a[0] - b[0]).abs() < 0.005)
        );
    }

    #[test]
    fn mic_trim_and_playback_gain_curves() {
        assert_eq!(mic_trim_gain(0), 0.0);
        assert!((mic_trim_gain(100) - 1.0).abs() < 1e-6);
        assert!((mic_trim_gain(200) - 2.5).abs() < 1e-6);
        assert_eq!(playback_gain(0), 0.0);
        assert!((playback_gain(100) - 1.0).abs() < 1e-6);
        assert!((playback_gain(200) - 2.0).abs() < 1e-6);
    }
}
