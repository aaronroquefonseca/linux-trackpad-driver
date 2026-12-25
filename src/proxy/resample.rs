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

/// `"auto"`: twice the display rate, since output cannot be locked to the
/// display's frames. The trackpad's own rate does not matter: unless it is a
/// multiple of the display's, frames get uneven shares of its reports, and
/// slow motion can bring fewer reports than the pad's usual rate.
pub(super) fn auto_rate_hz(display_hz: u32) -> u32 {
    (display_hz * 2).min(crate::config::MAX_OUTPUT_RATE_HZ)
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
            // The last position has been reached. Go on from there at normal
            // speed: after a late report, catching up at once would be a jump.
            self.delay = interval;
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

    /// How far behind the reports to stay, so that the next one is there in time.
    fn usual_wait(&self) -> Duration {
        let intervals = self.intervals.iter();
        let wait = if self.silent_at_rest {
            // Its reports skip measurements without movement: be ready for that.
            intervals.max().copied()
        } else {
            // Even reports: one late one should not slow the next eight down.
            let count = self.intervals.len() as u32;
            intervals.sum::<Duration>().checked_div(count)
        };
        wait.unwrap_or(self.period)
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

        let usual = self.usual_wait();
        // Shrink gradually: dropping a late report's delay in one tick would
        // jump the pointer ahead, and libinput discards such jumps.
        self.delay = usual.max(self.delay.saturating_sub(self.period / 4));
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
    let point = |(x, y): Position| (f64::from(x), f64::from(y));
    std::array::from_fn(|slot| {
        let (from, to) = (point(start.positions[slot]), point(end.positions[slot]));
        let delta = (to.0 - from.0, to.1 - from.1);
        let bend = previous.map(|sample| {
            let earlier = point(sample.positions[slot]);
            let ratio = span.as_secs_f64() / (start.at - sample.at).as_secs_f64();
            let prior = ((from.0 - earlier.0) * ratio, (from.1 - earlier.1) * ratio);
            // Integral of constant acceleration, with a correction of zero at
            // both endpoints.
            let part = ratio / (1.0 + ratio);
            let bend = ((delta.0 - prior.0) * part, (delta.1 - prior.1) * part);
            // Linear on a reversal or a sudden stop. Judged for both axes
            // together: in a circle, one of them often turns around.
            let goes_on = prior.0 * delta.0 + prior.1 * delta.1 > 0.0;
            (goes_on && bend.0.hypot(bend.1) <= delta.0.hypot(delta.1)).then_some(bend)
        });
        let bend = bend.flatten().unwrap_or_default();
        let at = |from: f64, delta: f64, bend: f64| {
            (from + delta * fraction + bend * fraction * (fraction - 1.0)).round() as i32
        };
        (at(from.0, delta.0, bend.0), at(from.1, delta.1, bend.1))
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
        assert_eq!(motion.advance(at(40)), [(0, (200, 0))]);
        assert_eq!(motion.advance(at(60)), [(0, (380, 0))]);
    }

    #[test]
    fn curve_matches_endpoints_and_only_reversals_are_linear() {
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
            slot0(12, 5),
            "more than a right angle"
        );
        assert_eq!(interpolate(previous, &start, &end, end.at), slot0(20, 0));
        // One axis turns around, the finger does not: up a little more first.
        let end = sample(20, 20, 8);
        assert_eq!(
            interpolate(previous, &start, &end, sample(15, 0, 0).at),
            slot0(11, 11)
        );
        assert_eq!(interpolate(previous, &start, &end, end.at), slot0(20, 8));
    }

    #[test]
    fn a_circle_stays_round_at_a_low_report_rate() {
        // 40 reports per second, two turns per second.
        let radius = 2000.0;
        let start = Instant::now();
        let on_circle = |report: u64| {
            let angle = report as f64 / 20.0 * std::f64::consts::TAU;
            slot0(
                (radius * angle.cos()).round() as i32,
                (radius * angle.sin()).round() as i32,
            )
        };
        let mut motion = MotionResampler::new(0, 120, start, on_circle(0), false);
        for report in 1..=60 {
            let at = start + Duration::from_millis(report * 25);
            while let Some(due) = motion.deadline().filter(|&due| due < at) {
                for (_, (x, y)) in motion.advance(due) {
                    let off = (f64::from(x).hypot(f64::from(y)) - radius).abs();
                    // The first piece has no earlier direction to follow.
                    assert!(report < 4 || off < 4.0, "{off} at {x}, {y}");
                }
            }
            assert!(motion.observe(at, on_circle(report)));
        }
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
    fn auto_moves_evenly_when_the_trackpad_is_faster_than_the_display() {
        assert_eq!(auto_rate_hz(360), 500);
        // 100 reports per second on a 60 Hz display: frames would show one
        // report or two.
        let start = Instant::now();
        let mut motion = MotionResampler::new(0, auto_rate_hz(60), start, slot0(0, 0), false);
        let mut ticks = Vec::new();
        for report in 1..=50 {
            let at = start + Duration::from_millis(report * 10);
            while let Some(due) = motion.deadline().filter(|&due| due < at) {
                ticks.extend(motion.advance(due).iter().map(|(_, (x, _))| *x));
            }
            assert!(motion.observe(at, slot0(report as i32 * 60, 0)));
        }
        // 6000 units per second is 100 per frame of two ticks.
        for frame in ticks[4..].windows(3).step_by(2) {
            assert!((99..=101).contains(&(frame[2] - frame[0])), "{ticks:?}");
        }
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

    /// How old the shown positions of a recorded motion are, in ms: the mean,
    /// and the standard deviation, which is how uneven the motion looks.
    ///
    /// Recorded from one USB-C trackpad while a finger drew circles. The first
    /// line is the time between its measurements in µs, the others are when a
    /// report arrived in µs, x and y.
    fn delay_of(recording: &str) -> (f64, f64) {
        let (interval, reports) = recording.split_once('\n').unwrap();
        let interval: i64 = interval.parse().unwrap();
        let reports: Vec<(i64, Position)> = reports
            .lines()
            .map(|line| {
                let mut values = line.split(' ').map(|value| value.parse::<i32>().unwrap());
                let mut next = || values.next().unwrap();
                (i64::from(next()), (next(), next()))
            })
            .collect();
        // Measured evenly, then late by varying amounts. How long the fastest
        // one took is unknown, so it counts as no time.
        let first = (0i64..)
            .zip(&reports)
            .map(|(n, (arrived, _))| arrived - n * interval)
            .min()
            .unwrap();
        // When the finger was closest to a shown position.
        let measured_at = |now: i64, (x, y): Position| {
            let mut best = (f64::MAX, 0.0);
            for (n, pair) in (0i64..).zip(reports.windows(2)) {
                let start = first + n * interval;
                if start > now || start < now - 80_000 {
                    continue;
                }
                let (from, to) = (pair[0].1, pair[1].1);
                let (dx, dy) = (f64::from(to.0 - from.0), f64::from(to.1 - from.1));
                let (px, py) = (f64::from(x - from.0), f64::from(y - from.1));
                let length = (dx * dx + dy * dy).max(1.0);
                let part = ((px * dx + py * dy) / length).clamp(0.0, 1.0);
                let off = (px - dx * part).hypot(py - dy * part);
                if off < best.0 {
                    best = (off, start as f64 + part * interval as f64);
                }
            }
            best.1
        };

        let begin = Instant::now();
        let at = |us: i64| begin + Duration::from_micros(us as u64);
        let (_, (x, y)) = reports[0];
        let mut motion = MotionResampler::new(0, auto_rate_hz(60), begin, slot0(x, y), false);
        let mut delays = Vec::new();
        for &(arrived, (x, y)) in &reports[1..] {
            while let Some(due) = motion.deadline().filter(|&due| due < at(arrived)) {
                let now = (due - begin).as_micros() as i64;
                for (_, shown) in motion.advance(due) {
                    // The start has no usual delay yet.
                    if now > 200_000 {
                        delays.push((now as f64 - measured_at(now, shown)) / 1000.0);
                    }
                }
            }
            assert!(motion.observe(at(arrived), slot0(x, y)));
        }
        assert!(delays.len() > 300, "{}", delays.len());
        let mean = delays.iter().sum::<f64>() / delays.len() as f64;
        let variance = delays.iter().map(|d| (d - mean).powi(2)).sum::<f64>();
        (mean, (variance / delays.len() as f64).sqrt())
    }

    /// Lower the limits when an improvement allows it. Raise them only for a
    /// reason worth slower or less even motion.
    #[test]
    fn recorded_circles_stay_prompt_and_even() {
        for (name, recording, most_delay, most_uneven) in [
            (
                "Bluetooth",
                include_str!("tests/circles_bluetooth.txt"),
                12.7,
                0.75,
            ),
            ("USB", include_str!("tests/circles_usb.txt"), 9.8, 0.45),
        ] {
            let (delay, uneven) = delay_of(recording);
            assert!(
                delay <= most_delay && uneven <= most_uneven,
                "{name}: {delay:.2} ms behind (at most {most_delay}), \
                 uneven by {uneven:.2} ms (at most {most_uneven})"
            );
        }
    }
}
