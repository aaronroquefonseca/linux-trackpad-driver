//! Delayed, position-anchored interpolation inspired by Infinality's amt-raw.
//! See docs/CONFIG.md for the design reference and the virtual touchpad scope.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

type Position = (i32, i32);
/// One position per virtual touch slot; unused slots stay at the origin.
pub(super) type Positions = [Position; 16];

const CADENCE_WINDOW: usize = 8;
// Cover the usable USB range down to 16 Hz. Treat longer gaps as a new run.
const MAX_SAMPLE_GAP: Duration = Duration::from_millis(75);
// Bluetooth can deliver two samples in one read. Keep their positions, but
// ignore sub-ms arrival intervals for delay and velocity estimation.
const MIN_CADENCE_INTERVAL: Duration = Duration::from_millis(1);
const MAX_SAMPLES: usize = 64;

/// How often the trackpad really reports while a finger moves. Bluetooth has
/// no configured rate to rely on.
#[derive(Default)]
pub(super) struct ReportRate {
    window: Option<(Instant, u32)>,
    last: Option<Instant>,
    hz: Option<f64>,
}

impl ReportRate {
    // Averaging over a window evens out reports that arrive in bursts.
    const WINDOW: u32 = 16;

    pub(super) fn observe(&mut self, at: Instant, moved: bool) {
        let gap = self.last.replace(at).map(|last| at - last);
        // A resting finger may report less often: only time real motion.
        if !moved || gap.is_none_or(|gap| gap > MAX_SAMPLE_GAP) {
            self.window = Some((at, 0));
        } else if let Some((start, intervals)) = &mut self.window {
            *intervals += 1;
            if *intervals == Self::WINDOW {
                self.hz = Some(f64::from(Self::WINDOW) / (at - *start).as_secs_f64());
                self.window = Some((at, 0));
            }
        }
    }

    pub(super) fn hz(&self) -> Option<f64> {
        self.hz
    }
}

/// `"auto"`: twice the display rate when the display outpaces the trackpad,
/// since output cannot be locked to the display's frames. Otherwise off.
/// `current` stays unless the rates clearly say otherwise: the measured one
/// varies a little, and may be about the same as the display's.
pub(super) fn auto_rate_hz(display_hz: u32, report_hz: f64, current: Option<u32>) -> u32 {
    let doubled = (display_hz * 2).min(crate::config::MAX_OUTPUT_RATE_HZ);
    let margin = if current == Some(doubled) { 1.0 } else { 1.05 };
    if f64::from(display_hz) > report_hz * margin {
        doubled
    } else {
        0
    }
}

#[derive(Clone, Copy)]
struct Sample {
    at: Instant,
    positions: Positions,
}

/// One run of motion by an unchanging set of contacts. All of them share one
/// clock, so scrolls and gestures keep their finger spacing.
pub(super) struct MotionResampler {
    /// Slot that also drives the single-touch axes.
    pub(super) primary: usize,
    period: Duration,
    next_tick: Instant,
    samples: VecDeque<Sample>,
    intervals: VecDeque<Duration>,
    delay: Duration,
    presented: Instant,
    motion_until: Instant,
    emitted: Positions,
    /// The source sends nothing while no finger moves (evdev), so a gap is a
    /// rest and not a late report.
    silent_at_rest: bool,
}

impl MotionResampler {
    pub(super) fn new(
        primary: usize,
        rate_hz: u32,
        at: Instant,
        positions: Positions,
        silent_at_rest: bool,
    ) -> Self {
        let period = Duration::from_nanos(1_000_000_000 / u64::from(rate_hz));
        Self {
            primary,
            period,
            next_tick: at + period,
            samples: VecDeque::from([Sample { at, positions }]),
            intervals: VecDeque::with_capacity(CADENCE_WINDOW),
            delay: Duration::ZERO,
            presented: at,
            motion_until: at,
            emitted: positions,
            silent_at_rest,
        }
    }

    /// Returns false when the caller should emit directly and start a new run.
    pub(super) fn observe(&mut self, at: Instant, positions: Positions) -> bool {
        let last = *self.samples.back().expect("motion has an anchor");
        let mut interval = at.saturating_duration_since(last.at);
        if interval.is_zero() || interval > MAX_SAMPLE_GAP || self.samples.len() >= MAX_SAMPLES - 1
        {
            return false;
        }
        let usual = self.usual_interval();
        if let Some(usual) = usual.filter(|&usual| self.silent_at_rest && interval > usual * 2) {
            // Still until one report ago, or the rest would become slow
            // motion and its length a delay.
            self.samples.push_back(Sample {
                at: at - usual,
                positions: last.positions,
            });
            interval = usual;
        }
        if interval >= MIN_CADENCE_INTERVAL {
            if self.intervals.len() == CADENCE_WINDOW {
                self.intervals.pop_front();
            }
            self.intervals.push_back(interval);
        }
        if self.deadline().is_none() {
            // Nothing is moving, so an old late report's delay can go at once.
            self.delay = Duration::ZERO;
        }
        if positions != last.positions {
            self.motion_until = at;
        }
        self.samples.push_back(Sample { at, positions });
        // Retain a predecessor for velocity estimation. Stationary reports
        // still update cadence, without accumulating an unbounded history.
        let cutoff = at.checked_sub(MAX_SAMPLE_GAP).unwrap_or(self.presented);
        self.prune(self.presented.max(cutoff));
        true
    }

    fn usual_interval(&self) -> Option<Duration> {
        let mut intervals: Vec<Duration> = self.intervals.iter().copied().collect();
        intervals.sort_unstable();
        intervals.get(intervals.len() / 2).copied()
    }

    pub(super) fn deadline(&self) -> Option<Instant> {
        (self.presented < self.motion_until).then_some(self.next_tick)
    }

    /// Slots whose position changed at the tick due by `now`, if any.
    pub(super) fn advance(&mut self, now: Instant) -> Vec<(usize, Position)> {
        let Some(next) = self.deadline().filter(|&next| next <= now) else {
            return Vec::new();
        };
        // Keep the original phase and service at most one tick per wake.
        let remainder = (now - next).as_nanos() % self.period.as_nanos();
        let tick = now - Duration::from_nanos(remainder as u64);
        self.next_tick = tick + self.period;

        let longest = self.intervals.iter().copied().max().unwrap_or(self.period);
        // Shrink gradually: dropping a late report's delay in one tick would
        // jump the pointer ahead, and libinput discards such jumps.
        self.delay = longest.max(self.delay.saturating_sub(self.period / 4));
        let last = self.samples.back().expect("motion has an anchor");
        let target = tick
            .checked_sub(self.delay)
            .unwrap_or(self.presented)
            .clamp(self.presented, last.at);
        self.presented = target;
        self.prune(target);

        let mut segment = self.samples.iter();
        let mut start = segment.next().expect("motion has an anchor");
        let mut previous = None;
        for end in segment {
            if target <= end.at {
                let positions = interpolate(previous, start, end, target);
                return self.update_emitted(positions);
            }
            previous = Some(start);
            start = end;
        }
        let positions = start.positions;
        self.update_emitted(positions)
    }

    /// Slots still short of their last measured position.
    pub(super) fn finish(mut self) -> Vec<(usize, Position)> {
        let last = self.samples.back().expect("motion has an anchor").positions;
        self.update_emitted(last)
    }

    fn update_emitted(&mut self, positions: Positions) -> Vec<(usize, Position)> {
        let before = std::mem::replace(&mut self.emitted, positions);
        (0..positions.len())
            .filter(|&slot| positions[slot] != before[slot])
            .map(|slot| (slot, positions[slot]))
            .collect()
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

fn interpolate(
    previous: Option<&Sample>,
    start: &Sample,
    end: &Sample,
    target: Instant,
) -> Positions {
    let span = end.at - start.at;
    let fraction =
        ((target.saturating_duration_since(start.at)).as_secs_f64() / span.as_secs_f64()).min(1.0);
    let previous = previous.filter(|sample| {
        span >= MIN_CADENCE_INTERVAL && start.at - sample.at >= MIN_CADENCE_INTERVAL
    });
    let axis = |from: i32, to: i32, earlier: Option<i32>| {
        let delta = f64::from(to - from);
        let linear = f64::from(from) + delta * fraction;
        let Some((previous, earlier)) = previous.zip(earlier) else {
            return linear.round() as i32;
        };
        let prior_delta = f64::from(from - earlier);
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
    std::array::from_fn(|slot| {
        let (from, to) = (start.positions[slot], end.positions[slot]);
        let earlier = previous.map(|sample| sample.positions[slot]);
        (
            axis(from.0, to.0, earlier.map(|p| p.0)),
            axis(from.1, to.1, earlier.map(|p| p.1)),
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn slot0(x: i32, y: i32) -> Positions {
        let mut positions = Positions::default();
        positions[0] = (x, y);
        positions
    }

    #[test]
    fn late_wake_skips_ticks_and_drains_to_the_measured_endpoint() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut motion = MotionResampler::new(0, 250, start, slot0(0, 0), false);
        assert!(motion.observe(at(10), slot0(100, -100)));
        assert_eq!(motion.advance(at(13)), [(0, (20, -20))]);
        assert_eq!(motion.deadline(), Some(at(16)));
        assert_eq!(motion.advance(at(19)), [(0, (60, -60))]);
        assert!(motion.advance(at(19)).is_empty());
        assert_eq!(motion.advance(at(20)), [(0, (100, -100))]);
        assert_eq!(motion.deadline(), None);
        // Host reports can continue once the fingertip stops moving.
        for ms in (30..2000).step_by(10) {
            assert!(motion.observe(at(ms), slot0(100, -100)));
            assert_eq!(motion.deadline(), None);
        }
        assert!(!motion.observe(at(2100), slot0(101, -100)));
    }

    #[test]
    fn delay_growth_cannot_move_presentation_backward() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut motion = MotionResampler::new(0, 250, start, slot0(0, 0), false);
        motion.observe(at(8), slot0(80, 0));
        motion.observe(at(16), slot0(160, 0));
        assert_eq!(motion.advance(at(20)), [(0, (120, 0))]);
        assert_eq!(motion.advance(at(24)), [(0, (160, 0))]);
        motion.observe(at(38), slot0(380, 0));
        assert!(motion.advance(at(38)).is_empty());
        assert_eq!(motion.advance(at(40)), [(0, (180, 0))]);
        assert_eq!(motion.advance(at(60)), [(0, (380, 0))]);
    }

    #[test]
    fn curve_matches_endpoints_and_reversals_interpolate_linearly() {
        let at = Instant::now();
        let sample = |ms, x, y| Sample {
            at: at + Duration::from_millis(ms),
            positions: slot0(x, y),
        };
        let before = sample(0, 0, 0);
        let previous = Some(&before);
        let start = sample(10, 4, 10);
        let end = sample(20, 20, 0);
        assert_eq!(interpolate(previous, &start, &end, start.at), slot0(4, 10));
        assert_eq!(
            interpolate(previous, &start, &end, sample(15, 0, 0).at),
            slot0(11, 5)
        );
        assert_eq!(interpolate(previous, &start, &end, end.at), slot0(20, 0));
    }

    #[test]
    fn report_rate_averages_bursts_and_ignores_rests_and_gaps() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut rate = ReportRate::default();
        // Bluetooth pairs: two reports per 20 ms are 100 Hz, not 1000.
        for pair in 0..9 {
            rate.observe(at(pair * 20), true);
            rate.observe(at(pair * 20 + 1), true);
        }
        let hz = rate.hz().unwrap();
        assert!((hz - 100.0).abs() < 1.0, "{hz}");
        // Neither a resting finger nor a pause between touches is a rate.
        for tick in 0..40 {
            rate.observe(at(200 + tick * 50), false);
        }
        for tick in 0..40 {
            rate.observe(at(3000 + tick * 100), true);
        }
        assert_eq!(rate.hz(), Some(hz));
    }

    #[test]
    fn auto_doubles_a_display_faster_than_the_trackpad() {
        assert_eq!(auto_rate_hz(60, 90.0, None), 0);
        assert_eq!(auto_rate_hz(110, 110.0, None), 0);
        assert_eq!(auto_rate_hz(120, 110.0, None), 240);
        assert_eq!(auto_rate_hz(144, 90.0, None), 288);
        assert_eq!(auto_rate_hz(360, 90.0, None), 500);
        // A trackpad slower than a 60 Hz display.
        assert_eq!(auto_rate_hz(60, 40.0, None), 120);
    }

    #[test]
    fn auto_does_not_flip_when_the_measured_rate_varies() {
        // Both at 90 Hz, then a 100 Hz display.
        let mut now = None;
        for report in [89.7, 87.0, 93.0, 86.0, 90.4] {
            now = Some(auto_rate_hz(90, report, now));
            assert_eq!(now, Some(0), "{report}");
        }
        for report in [90.0, 97.0, 87.0, 96.0] {
            now = Some(auto_rate_hz(100, report, now));
            assert_eq!(now, Some(200), "{report}");
        }
        assert_eq!(auto_rate_hz(90, 88.0, now), 0, "for another display");
    }

    #[test]
    fn recovering_from_a_late_report_never_jumps_ahead() {
        // Constant speed at 100 Hz with one 30 ms gap.
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut motion = MotionResampler::new(0, 250, start, slot0(0, 0), false);
        let mut shown = 0;
        for ms in 1..=400 {
            if ms % 10 == 0 && ms != 100 && ms != 110 {
                assert!(motion.observe(at(ms), slot0(ms as i32 * 100, 0)));
            }
            for (_, (x, _)) in motion.advance(at(ms)) {
                // A 4 ms tick is 400 units; catching up may run 25% faster.
                assert!((0..=501).contains(&(x - shown)), "{shown} -> {x}");
                shown = x;
            }
        }
        assert_eq!(shown, 39_000, "back to one report behind");
    }

    #[test]
    fn a_silent_rest_is_not_a_late_report() {
        // 100 Hz motion, silence from 100 to 160 ms, then motion again.
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let run = |silent_at_rest| {
            let mut motion = MotionResampler::new(0, 250, start, slot0(0, 0), silent_at_rest);
            let mut shown = 0;
            let mut worst = 0;
            for ms in 1u64..=300 {
                let x = ms.min(100).max(ms.saturating_sub(60)) as i32 * 100;
                if ms % 10 == 0 && !(110..=160).contains(&ms) {
                    assert!(motion.observe(at(ms), slot0(x, 0)));
                }
                for (_, (x, _)) in motion.advance(at(ms)) {
                    shown = x;
                }
                if ms > 180 {
                    worst = worst.max(x - shown);
                }
            }
            worst
        };
        // Units are 100 per ms of motion: one report, one tick and rounding.
        assert!(run(true) <= 1500, "{}", run(true));
        assert!(run(false) > 3000, "{}", run(false));
    }

    #[test]
    fn a_rest_clears_the_delay_of_a_late_report() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut motion = MotionResampler::new(0, 250, start, slot0(0, 0), false);
        // Move with one 60 ms gap, rest from 100 ms, move again after 300 ms.
        let x = |ms: u64| ms.min(100).max(ms.saturating_sub(200)) as i32;
        let mut restarted = None;
        for ms in 1..=340 {
            if ms % 10 == 0 && !(30..80).contains(&ms) {
                assert!(motion.observe(at(ms), slot0(x(ms) * 100, 0)));
            }
            if !motion.advance(at(ms)).is_empty() && ms > 300 {
                restarted = restarted.or(Some(ms));
            }
        }
        // One 10 ms report behind, plus at most two ticks.
        assert!(restarted.is_some_and(|ms| ms <= 318), "{restarted:?}");
    }
}
