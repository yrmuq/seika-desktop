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

/// Converts call playback volume percentage (`0..=250`) into linear gain:
/// - `0%` -> `0.0`
/// - `100%` -> `1.0`
/// - `250%` -> `2.5` (`+8 dB`)
#[inline]
pub fn playback_gain(percent: u16) -> f32 {
    f32::from(percent.min(250)) / 100.0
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
            0.25 // 250 ms smooth upward ride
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
        // Establish normal speech level at 0.10 RMS -> ~2.2x gain.
        for _ in 0..200 {
            lvl.update_block(0.10, 0.20, 480);
        }
        let speech_gain = lvl.current_gain();
        // Now 3 seconds of room hum below -48 dBFS (0.001 RMS).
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
        // Sudden loud shout (0.6 RMS, 0.9 peak)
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
    fn mic_trim_and_playback_gain_curves() {
        assert_eq!(mic_trim_gain(0), 0.0);
        assert!((mic_trim_gain(100) - 1.0).abs() < 1e-6);
        assert!((mic_trim_gain(200) - 2.5).abs() < 1e-6);
        assert_eq!(playback_gain(0), 0.0);
        assert!((playback_gain(100) - 1.0).abs() < 1e-6);
        assert!((playback_gain(250) - 2.5).abs() < 1e-6);
    }
}
