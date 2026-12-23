//! Five-finger tap and pinch recognition.
//!
//! Pure logic like [`crate::clicks`]: no I/O, no wire state. The proxy feeds
//! every report, presses the bound action when a gesture is returned, and asks
//! [`GestureTracker::is_quiet`] how to present the touch meanwhile.
//!
//! One touch sequence (first finger down until all fingers are up) yields at
//! most one gesture. It becomes a candidate when a fifth finger lands, and ends
//! as a gesture or as an ordinary touch. Nothing here runs on a timer: limits
//! are checked against the clock of the next report, so idle time alone never
//! fires a gesture or creates an edge.
//!
//! All distances use raw report positions, so pointer `speed` has no effect.
//! Pinch, swipe and tap limits were checked against 89 recorded touches of one
//! hand on a Bluetooth Magic Trackpad 2.

use std::time::{Duration, Instant};

use crate::apple_parse::FingerContact;
use crate::clicks::{touch_present, PadGeometry};
use crate::config::{Config, Gesture};

const FINGERS: usize = 5;
/// First to fifth finger. About 27 reports at 110 Hz: room for an uneven hand,
/// short enough that adding fingers to an ongoing touch is not a gesture.
const LANDING_WINDOW: Duration = Duration::from_millis(250);
/// First to last lifting finger. Also bridges a contact that drops out for a
/// few reports. Longer means the remaining fingers started something else.
const LIFT_WINDOW: Duration = Duration::from_millis(150);
/// Fifth finger to reaching the pinch distance. Allows a pause before a slow
/// pinch; afterwards five resting fingers are an ordinary touch again.
const PINCH_WINDOW: Duration = Duration::from_millis(1000);
/// Movement of any one finger that rules out a tap. Larger than the few
/// millimeters a contact shifts while a fingertip rolls down and off.
const TAP_MOVE_MM: f64 = 5.0;
/// Movement shared by all fingers that means swipe or drag. Kept small because
/// it is the travel a five-finger `slide_5` drag or swipe loses at its start.
const SWIPE_MM: f64 = 3.0;
/// How far the center may travel per millimeter of spread change in a pinch.
/// Recorded pinches reached 1.4; a swipe with a lagging thumb, 2.5.
const PINCH_DRIFT: f64 = 2.0;

#[derive(Debug)]
enum State {
    /// Wait until all fingers are up. `owned`: a recognized gesture keeps the
    /// rest of its touch; otherwise it is an ordinary touch.
    Spent {
        owned: bool,
    },
    Idle,
    Landing {
        since: Instant,
    },
    Candidate(Candidate),
}

#[derive(Debug)]
struct Candidate {
    landed_at: Instant,
    /// The five contacts as they were when the last one landed.
    start: Vec<FingerContact>,
    lifting_since: Option<Instant>,
    /// No finger has moved further than [`TAP_MOVE_MM`].
    still: bool,
}

#[derive(Debug)]
pub struct GestureTracker {
    state: State,
}

impl Default for GestureTracker {
    /// Fingers may already rest on the pad when a session starts, so the
    /// first touch is not a gesture until a liftoff has been seen.
    fn default() -> Self {
        Self {
            state: State::Spent { owned: false },
        }
    }
}

impl GestureTracker {
    /// Feed one report. Returns a bound gesture at most once per touch.
    pub fn update(
        &mut self,
        fingers: &[FingerContact],
        pad: &PadGeometry,
        cfg: &Config,
        now: Instant,
    ) -> Option<Gesture> {
        if !Gesture::ALL.iter().any(|&g| cfg.gesture_bound(g)) {
            return None;
        }
        let touching: Vec<FingerContact> = fingers.iter().copied().filter(touch_present).collect();
        if touching.is_empty() {
            let ended = std::mem::replace(&mut self.state, State::Idle);
            return match ended {
                State::Candidate(c) if c.may_tap(cfg, now) => Some(Gesture::Tap),
                _ => None,
            };
        }
        if matches!(self.state, State::Idle) {
            self.state = State::Landing { since: now };
        }
        match &mut self.state {
            State::Landing { since } => {
                if touching.len() > FINGERS
                    || now.saturating_duration_since(*since) > LANDING_WINDOW
                {
                    self.cancel();
                } else if touching.len() == FINGERS {
                    self.state = State::Candidate(Candidate {
                        landed_at: now,
                        start: touching,
                        lifting_since: None,
                        still: true,
                    });
                }
                None
            }
            State::Candidate(candidate) => match candidate.advance(&touching, pad, cfg, now) {
                Progress::Undecided => None,
                Progress::Ordinary => {
                    self.cancel();
                    None
                }
                Progress::Pinch(gesture) => {
                    self.state = State::Spent { owned: true };
                    Some(gesture)
                }
            },
            State::Idle | State::Spent { .. } => None,
        }
    }

    /// Give the current touch back to clicks, slides and the compositor.
    pub fn cancel(&mut self) {
        if matches!(self.state, State::Landing { .. } | State::Candidate(_)) {
            self.state = State::Spent { owned: false };
        }
    }

    /// Five fingers landed and could still be a gesture.
    pub fn is_candidate(&self) -> bool {
        matches!(self.state, State::Candidate(_))
    }

    /// A recognized gesture owns the touch until all fingers are up.
    pub fn owns_touch(&self) -> bool {
        matches!(self.state, State::Spent { owned: true })
    }

    /// The compositor should see the real contacts resting still.
    pub fn is_quiet(&self) -> bool {
        self.is_candidate() || self.owns_touch()
    }
}

enum Progress {
    Undecided,
    Ordinary,
    Pinch(Gesture),
}

impl Candidate {
    fn may_tap(&self, cfg: &Config, now: Instant) -> bool {
        let limit = Duration::from_millis(u64::from(cfg.gesture.tap_time_ms));
        cfg.gesture_bound(Gesture::Tap)
            && self.still
            && !self.lift_expired(now)
            && now.saturating_duration_since(self.landed_at) <= limit
    }

    fn lift_expired(&self, now: Instant) -> bool {
        self.lifting_since
            .is_some_and(|since| now.saturating_duration_since(since) > LIFT_WINDOW)
    }

    fn may_pinch(&self, cfg: &Config, now: Instant) -> bool {
        (cfg.gesture_bound(Gesture::PinchIn) || cfg.gesture_bound(Gesture::PinchOut))
            && now.saturating_duration_since(self.landed_at) <= PINCH_WINDOW
    }

    fn advance(
        &mut self,
        touching: &[FingerContact],
        pad: &PadGeometry,
        cfg: &Config,
        now: Instant,
    ) -> Progress {
        let mut moved = Vec::with_capacity(FINGERS);
        for f in touching {
            // A contact that was not among the five is a new finger.
            let Some(start) = self.start.iter().find(|s| s.id == f.id) else {
                return Progress::Ordinary;
            };
            let (from, to) = (position_mm(start, pad), position_mm(f, pad));
            moved.push((to.0 - from.0, to.1 - from.1));
        }
        self.still &= moved.iter().all(|m| m.0.hypot(m.1) <= TAP_MOVE_MM);
        if touching.len() < FINGERS {
            self.lifting_since.get_or_insert(now);
            if self.lift_expired(now) {
                return Progress::Ordinary;
            }
        } else {
            self.lifting_since = None;
            if self.may_pinch(cfg, now) {
                let change = spread_mm(touching, pad) - spread_mm(&self.start, pad);
                if change.abs() >= f64::from(cfg.gesture.pinch_distance_mm) {
                    let gesture = if change < 0.0 {
                        Gesture::PinchIn
                    } else {
                        Gesture::PinchOut
                    };
                    let (x, y) = mean(&moved);
                    let swiped = x.hypot(y) > PINCH_DRIFT * change.abs();
                    return if cfg.gesture_bound(gesture) && !swiped {
                        Progress::Pinch(gesture)
                    } else {
                        Progress::Ordinary
                    };
                }
            }
            if moved_together(&moved) {
                return Progress::Ordinary;
            }
        }
        if !(self.may_tap(cfg, now) || self.may_pinch(cfg, now)) {
            return Progress::Ordinary;
        }
        Progress::Undecided
    }
}

fn position_mm(f: &FingerContact, pad: &PadGeometry) -> (f64, f64) {
    (
        f64::from(f.x) / f64::from(pad.x.resolution),
        f64::from(f.y) / f64::from(pad.y.resolution),
    )
}

fn mean(points: &[(f64, f64)]) -> (f64, f64) {
    let n = points.len() as f64;
    let sum = points
        .iter()
        .fold((0.0, 0.0), |sum, p| (sum.0 + p.0, sum.1 + p.1));
    (sum.0 / n, sum.1 / n)
}

/// Average distance of the contacts from their common center.
fn spread_mm(fingers: &[FingerContact], pad: &PadGeometry) -> f64 {
    let points: Vec<(f64, f64)> = fingers.iter().map(|f| position_mm(f, pad)).collect();
    let center = mean(&points);
    points
        .iter()
        .map(|p| (p.0 - center.0).hypot(p.1 - center.1))
        .sum::<f64>()
        / points.len() as f64
}

/// Every finger went at least [`SWIPE_MM`] in the average direction. Needs all
/// five: the last ones up move alike in a rolling lift. The center alone cannot
/// tell: it also travels in a pinch against a resting thumb.
fn moved_together(moved: &[(f64, f64)]) -> bool {
    let (x, y) = mean(moved);
    let length = x.hypot(y);
    length > 0.0
        && moved
            .iter()
            .all(|m| (m.0 * x + m.1 * y) / length >= SWIPE_MM)
}
