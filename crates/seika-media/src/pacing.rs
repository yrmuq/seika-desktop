//! Schedule from capture time, independent of preview work and encoder latency.
use std::time::{Duration, Instant};

#[derive(Default)]
pub(super) struct FramePacer {
    next: Option<Instant>,
    fps: u32,
}

impl FramePacer {
    pub(super) fn accept(&mut self, now: Instant, fps: u32) -> bool {
        let step = Duration::from_secs_f64(1. / f64::from(fps));
        let due = self.next.filter(|_| self.fps == fps).unwrap_or(now);
        // Keep small timing errors from dropping every other capture at the target rate.
        if now + step / 4 < due {
            return false;
        }
        self.fps = fps;
        // Never repay a long pause with a burst of closely spaced frames.
        self.next = Some(if now > due + step / 2 { now } else { due } + step);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stays_in_phase_and_never_queues_missed_frames() {
        let start = Instant::now();
        for fps in [30, 60, 120, 144] {
            let mut pacer = FramePacer::default();
            let step = Duration::from_secs_f64(1. / f64::from(fps));
            for i in 0..300 {
                let t = start + step * i + Duration::from_micros(if i % 2 == 0 { 900 } else { 0 });
                assert!(pacer.accept(t, fps));
                assert!(!pacer.accept(t + step / 4, fps));
            }
            let resume = start + Duration::from_secs(30);
            assert!(pacer.accept(resume, fps));
            assert!(!pacer.accept(resume + step / 4, fps));
        }
    }

    #[test]
    fn respects_the_selected_rate_and_resets_after_a_change() {
        let mut pacer = FramePacer::default();
        let start = Instant::now();
        let count = (0..144)
            .filter(|&i| pacer.accept(start + Duration::from_secs_f64(f64::from(i) / 144.), 60))
            .count();
        assert_eq!(count, 60);
        assert!(pacer.accept(start + Duration::from_secs(1), 144));
    }
}
