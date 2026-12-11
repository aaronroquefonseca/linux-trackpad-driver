//! Delayed, position-anchored interpolation inspired by Infinality's amt-raw.
//! See docs/CONFIG.md for the design reference and the virtual touchpad scope.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

type Position = (i32, i32);

const CADENCE_WINDOW: usize = 8;
// Cover the usable USB range down to 16 Hz. Treat longer gaps as a new run.
const MAX_SAMPLE_GAP: Duration = Duration::from_millis(75);
// Bluetooth can deliver two samples in one read. Keep their positions, but
// ignore sub-ms arrival intervals for delay and velocity estimation.
const MIN_CADENCE_INTERVAL: Duration = Duration::from_millis(1);
const MAX_SAMPLES: usize = 64;

#[derive(Clone, Copy)]
struct Sample {
    at: Instant,
    position: Position,
}

pub(super) struct MotionResampler {
    pub(super) slot: usize,
    period: Duration,
    next_tick: Instant,
    samples: VecDeque<Sample>,
    intervals: VecDeque<Duration>,
    presented: Instant,
    motion_until: Instant,
    emitted: Position,
}

impl MotionResampler {
    pub(super) fn new(slot: usize, rate_hz: u32, at: Instant, position: Position) -> Self {
        let period = Duration::from_nanos(1_000_000_000 / u64::from(rate_hz));
        Self {
            slot,
            period,
            next_tick: at + period,
            samples: VecDeque::from([Sample { at, position }]),
            intervals: VecDeque::with_capacity(CADENCE_WINDOW),
            presented: at,
            motion_until: at,
            emitted: position,
        }
    }

    /// Returns false when the caller should emit directly and start a new run.
    pub(super) fn observe(&mut self, at: Instant, position: Position) -> bool {
        let last = *self.samples.back().expect("motion has an anchor");
        let interval = at.saturating_duration_since(last.at);
        if interval.is_zero() || interval > MAX_SAMPLE_GAP || self.samples.len() == MAX_SAMPLES {
            return false;
        }
        if interval >= MIN_CADENCE_INTERVAL {
            if self.intervals.len() == CADENCE_WINDOW {
                self.intervals.pop_front();
            }
            self.intervals.push_back(interval);
        }
        if position != last.position {
            self.motion_until = at;
        }
        self.samples.push_back(Sample { at, position });
        // Retain a predecessor for velocity estimation. Stationary reports
        // still update cadence, without accumulating an unbounded history.
        let cutoff = at.checked_sub(MAX_SAMPLE_GAP).unwrap_or(self.presented);
        self.prune(self.presented.max(cutoff));
        true
    }

    pub(super) fn deadline(&self) -> Option<Instant> {
        (self.presented < self.motion_until).then_some(self.next_tick)
    }

    pub(super) fn advance(&mut self, now: Instant) -> Option<Position> {
        let next = self.deadline().filter(|&next| next <= now)?;
        // Keep the original phase and service at most one tick per wake.
        let remainder = (now - next).as_nanos() % self.period.as_nanos();
        let tick = now - Duration::from_nanos(remainder as u64);
        self.next_tick = tick + self.period;

        let delay = self.intervals.iter().copied().max().unwrap_or(self.period);
        let last = self.samples.back().expect("motion has an anchor");
        let target = tick
            .checked_sub(delay)
            .unwrap_or(self.presented)
            .clamp(self.presented, last.at);
        self.presented = target;
        self.prune(target);

        let mut segment = self.samples.iter().copied();
        let mut start = segment.next().expect("motion has an anchor");
        let mut previous = None;
        for end in segment {
            if target <= end.at {
                let position = interpolate(previous, start, end, target);
                return self.update_emitted(position);
            }
            previous = Some(start);
            start = end;
        }
        self.update_emitted(start.position)
    }

    pub(super) fn finish(self) -> Option<Position> {
        let position = self.samples.back()?.position;
        (position != self.emitted).then_some(position)
    }

    fn update_emitted(&mut self, position: Position) -> Option<Position> {
        (std::mem::replace(&mut self.emitted, position) != position).then_some(position)
    }

    fn prune(&mut self, cutoff: Instant) {
        while self
            .samples
            .get(2)
            .is_some_and(|sample| sample.at <= cutoff)
        {
            self.samples.pop_front();
        }
    }
}

fn interpolate(previous: Option<Sample>, start: Sample, end: Sample, target: Instant) -> Position {
    let span = end.at - start.at;
    let fraction =
        ((target.saturating_duration_since(start.at)).as_secs_f64() / span.as_secs_f64()).min(1.0);
    let previous = previous.filter(|sample| {
        span >= MIN_CADENCE_INTERVAL && start.at - sample.at >= MIN_CADENCE_INTERVAL
    });
    let axis = |from: i32, to: i32, earlier: fn(Position) -> i32| {
        let delta = f64::from(to - from);
        let linear = f64::from(from) + delta * fraction;
        let Some(previous) = previous else {
            return linear.round() as i32;
        };
        let prior_delta = f64::from(from - earlier(previous.position));
        let time_ratio = span.as_secs_f64() / (start.at - previous.at).as_secs_f64();
        // Integral of constant acceleration, with a correction of zero at
        // both endpoints. Fall back to linear if a tangent would reverse.
        let correction = (delta - prior_delta * time_ratio) * time_ratio / (1.0 + time_ratio);
        let position = if prior_delta * delta > 0.0 && correction.abs() <= delta.abs() {
            linear + correction * fraction * (fraction - 1.0)
        } else {
            linear
        };
        position.round() as i32
    };
    (
        axis(start.position.0, end.position.0, |p| p.0),
        axis(start.position.1, end.position.1, |p| p.1),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn late_wake_skips_ticks_and_drains_to_the_measured_endpoint() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut motion = MotionResampler::new(0, 250, start, (0, 0));
        assert!(motion.observe(at(10), (100, -100)));
        assert_eq!(motion.advance(at(13)), Some((20, -20)));
        assert_eq!(motion.deadline(), Some(at(16)));
        assert_eq!(motion.advance(at(19)), Some((60, -60)));
        assert_eq!(motion.advance(at(19)), None);
        assert_eq!(motion.advance(at(20)), Some((100, -100)));
        assert_eq!(motion.deadline(), None);
        // Host reports can continue once the fingertip stops moving.
        for ms in (30..2000).step_by(10) {
            assert!(motion.observe(at(ms), (100, -100)));
            assert_eq!(motion.deadline(), None);
        }
        assert!(!motion.observe(at(2100), (101, -100)));
    }

    #[test]
    fn delay_growth_cannot_move_presentation_backward() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut motion = MotionResampler::new(0, 250, start, (0, 0));
        motion.observe(at(8), (80, 0));
        motion.observe(at(16), (160, 0));
        assert_eq!(motion.advance(at(20)), Some((120, 0)));
        assert_eq!(motion.advance(at(24)), Some((160, 0)));
        motion.observe(at(38), (380, 0));
        assert_eq!(motion.advance(at(38)), None);
        assert_eq!(motion.advance(at(40)), Some((180, 0)));
        assert_eq!(motion.advance(at(60)), Some((380, 0)));
    }

    #[test]
    fn curve_matches_endpoints_and_reversals_interpolate_linearly() {
        let at = Instant::now();
        let sample = |ms, x, y| Sample {
            at: at + Duration::from_millis(ms),
            position: (x, y),
        };
        let previous = Some(sample(0, 0, 0));
        let start = sample(10, 4, 10);
        let end = sample(20, 20, 0);
        assert_eq!(interpolate(previous, start, end, start.at), (4, 10));
        assert_eq!(
            interpolate(previous, start, end, sample(15, 0, 0).at),
            (11, 5)
        );
        assert_eq!(interpolate(previous, start, end, end.at), (20, 0));
    }
}
