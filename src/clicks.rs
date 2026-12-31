//! Pressure state machine + click mapping + haptic decision + uinput mapping.
//!
//! Pure logic for the `uinput-proxy` task. No I/O, no evdev/uinput handles:
//! transport lives in [`crate::proxy`]. Reimplemented from
//! `docs/ARCHITECTURE.md` (click state machine) and `docs/RESEARCH.md` §6
//! (uinput contract); no reference code copied.
//!
//! # Contract
//!
//! - Per-finger pressure vs `sensitivity` (press) / `max(1, sensitivity -
//!   margin)` (release hysteresis, old floor 1). Thresholds operate on the
//!   RAW pressure byte
//!   (Apple nominal 0..=253, arbitrary units, `res == 0`). A click of several
//!   fingers ends when the strongest of them lets go, and holds one more
//!   `margin` while they press as hard together as when it began: pressure
//!   moving between them is not a release.
//! - Touch presence is the device flag OR pressure past
//!   [`TOUCH_PRESSURE_FLOOR`] (10, old-service parity): light touches
//!   drive cursor slots without latching clicks.
//! - Old-service debounce on the timed path ([`ClickMachine::update_at`]):
//!   press swallowed within [`PRESS_DEBOUNCE_MS`] (50 ms) of the last
//!   release, release held within [`RELEASE_DEBOUNCE_MS`] (30 ms) of the
//!   press edge — uniformly, whether or not the force level is latched
//!   (BT framing: a single noisy sub-release frame inside the window must
//!   not end an intentional hold). Observed releases finish on idle polls
//!   once the window expires; idle time alone never releases a
//!   still-pressed contact.
//! - Finger-count at the press edge selects `click_1..=click_5` via the
//!   existing [`crate::config::parse_click_action`].
//! - Force second level: `force_offset > 0` arms force press at
//!   `sensitivity + force_offset` (`u16`, up to 510 — never overflows; a
//!   threshold above 255 simply never fires since pressure is a `u8`).
//!   Finger-count at the force edge selects `force_1..=force_5` with the same
//!   latch semantics as the first level. `force_offset = 0` disables the
//!   force level entirely (no behavior change).
//! - Force release hysteresis mirrors the first level: force releases at
//!   `max(release + 1, sensitivity + force_offset - margin)` (old
//!   `release + 1` floor, so the force level always drops strictly above
//!   the first level). Since the force press sits above the first press by
//!   `force_offset`, the floor preserves ordering: force release > first
//!   release, so the force level always drops at or before the first level.
//!   With several fingers it also holds while they press as hard together as
//!   when it began: pressure moving between them is not a release.
//! - Coexistence ordering: first and force latches are independent and can
//!   both be held. Edges fire in press order (first then force), staged
//!   across frames old-exact: a deep jump from idle latches first this
//!   frame, force follows on the next frame while held deep; reporters
//!   surface the force edge (it supersedes while held past threshold).
//!   Pressure falling below the force release returns to the first-level hold; falling below the first-level
//!   release (`sensitivity - margin`) releases all.
//! - Force haptic: [`crate::config::Config::effective_force_haptic`] (explicit
//!   `force_haptic` override, else standard `haptic`; `Some(0)` is silent);
//!   waveform from `force_quiet_click`. Each edge fires its own pulse on
//!   its own frame, so a deep stab feels like staged arrival (first snap,
//!   then the force snap a report later).
//! - Reporters surface [`FrameOutcome::primary`]: force while held past
//!   threshold, except a force `none` never supersedes (it emits nothing).
//! - `click_N`/`force_N` parse before any latch bit mutates: a bad action
//!   leaves state untouched for retry instead of half-latching.
//! - Haptic: `haptic == 0` = silent ([`should_emit_haptic`]); otherwise the
//!   proxy sends the host-click report (`0x21 0x01`, see [`crate::init`])
//!   with strength/quiet carried for logging. Strength byte mapping is
//!   unverified on hardware (proprietary `0x53` actuator per RESEARCH §2).
//! - uinput mapping: every down contact emits the old-service normalized
//!   values (pressure 60, major/minor 800 — raw bytes are arbitrary units
//!   the classifier drops); orientation emits `-(raw)` per the kernel
//!   `hid-magicmouse` negation; physical `clicks` byte contributes
//!   `BTN = clicks & 1` (bits 6..7 are timestamp, not buttons) OR-ed into
//!   the click state.
//! - Slide third status (`slide_1..=slide_5`, default `none` = unmapped):
//!   fires/holds while N fingers touch with every pressure at/below the
//!   release threshold. Releases on liftoff, on count change (re-selects
//!   when the new count maps an action, else releases silently), or on a
//!   press-edge handoff. Handoff rule: the slide latch drops when a
//!   first/force edge fires; the proxy releases slide keys first UNLESS
//!   the slide and press actions carry identical key sets — then the hold
//!   continues with no release/re-press. Slide never pulses: touching is
//!   silent, so `slide_* = empty` is keys-nothing + haptic-nothing
//!   (valid-but-silent — prefer `none`; old configs keep working).
//!   `none` never latches, never pulses (default = current behavior).
//! - Finger-count spoofing (`[spoof.slide]` / `[spoof.click]` /
//!   `[spoof.force]` sparse tables, omitted = passthrough default): the
//!   uinput touch stream (slots, `BTN_TOOL_*`) reports the spoofed count
//!   via [`spoof_contacts`] (real centroid, requested contacts on a tiny
//!   fixed pattern: pair ±18 x, 3+ on a 24-unit ring from straight up).
//!   Action selection keeps the real count (default, recommended) unless
//!   `[spoof] actions_follow_spoof = true` (then selection uses the
//!   spoofed count too, and the edge's `finger_count` reports it).
//! - Level-transition mode (`transition_mode` or the selected binding's
//!   override in `force.transitions`): `"cut"`
//!   (default) releases ALL level-1/slide keys first (with
//!   SYN) then presses the force combo fresh — shared codes show
//!   up+SYN+down; `"continuous"` holds level-1 keys while force keys join
//!   (shared codes down once, up once). The machine latches identically either way; the mode
//!   only changes the proxy's wire sequence on the force edge. The proxy
//!   coalesces a staged same-press force edge (deep stab: the machine
//!   deferred it one frame) into a continuous join even in cut mode, so one
//!   deep physical press never emits down/up/down.
//! - Combination semantics: slide hands off to press (same-action =
//!   seamless, else release-then-press, one SYN); spoof reshapes the wire
//!   under whichever status latch holds (force > first > slide > idle
//!   slide-map); cut releases slide + level-1 wire keys before the force
//!   press. All three compose: e.g. a spoofed 2→3 slide can hand off to a
//!   real-count click that a force edge then cuts into a fresh combo.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use anyhow::Result;

use crate::apple_parse::FingerContact;
use crate::config::{ActionKind, ClickAction, Config};

/// Touch-presence pressure floor (old-service parity): a contact counts as
/// down when the device flag says so OR its pressure exceeds 10. Below the
/// click threshold this still drives cursor slots; at/above `sensitivity`
/// it also latches clicks (old `max_pressure` semantics, per-finger here).
pub const TOUCH_PRESSURE_FLOOR: u8 = 10;

/// The longest a click is kept back. It mostly ends much sooner: when the press
/// slows down. A finger waits for the click it does not feel and presses on, but
/// slower with each report, while that of a force click still gets faster.
const DIRECT_LIMIT: Duration = Duration::from_millis(120);
/// After a longer silence than this, the reports before it say nothing about
/// the press that begins now. Low polling rates come close to it.
const SILENCE: Duration = Duration::from_millis(60);
/// Between two reports, for a finger that landed too lately to measure it.
const REPORT_MS: f64 = 10.;
/// The next press this soon after a click is the second of a double click.
const DOUBLE_CLICK: Duration = Duration::from_millis(400);

/// Press debounce: a fresh press within 50 ms of the last release is
/// swallowed (old-service `last_release_time + 50ms` gate).
pub const PRESS_DEBOUNCE_MS: u64 = 50;
/// Release debounce: a release within 30 ms of the press edge is held
/// (old-service `last_press_time + 30ms` gate).
pub const RELEASE_DEBOUNCE_MS: u64 = 30;

/// Whether a decoded contact counts as touching (device flag or pressure).
pub fn touch_present(f: &FingerContact) -> bool {
    f.contact || f.pressure > TOUCH_PRESSURE_FLOOR
}

/// Negate raw orientation for `ABS_MT_ORIENTATION` (kernel parity).
pub fn negate_orientation(raw: i8) -> i8 {
    raw.wrapping_neg()
}

/// Whether haptic feedback fires (`haptic == 0` = silent).
pub fn should_emit_haptic(haptic: u16) -> bool {
    haptic > 0
}

/// Press threshold = `sensitivity` (1..=255).
pub fn press_threshold(cfg: &Config) -> u8 {
    cfg.click.sensitivity.clamp(1, 255) as u8
}

/// Release threshold = `max(1, sensitivity - margin)` (old floor 1: a
/// zero release would hold at pressure 0 and CH-stick the latch; BT
/// single-byte flaps around 0..5 must never pin it).
pub fn release_threshold(cfg: &Config) -> u8 {
    let s = cfg.click.sensitivity.clamp(1, 255);
    let m = cfg.click.margin.min(255);
    s.saturating_sub(m).max(1) as u8
}

/// Spoof pattern geometry (device units; density is 48/44 units/mm, so
/// both are sub-millimeter): a requested pair splits ±`SPOOF_PAIR_DX` on
/// x; 3+ contacts sit evenly on a `SPOOF_RING_RADIUS` circle starting at
/// straight up (-90°), exactly like drafting positions around the real
/// centroid. Fixed (not configurable): keeps the wire shape predictable
/// for tests and downstream classifiers.
pub const SPOOF_PAIR_DX: i32 = 18;
pub const SPOOF_RING_RADIUS: i32 = 24;

/// Position range and density (units/mm) of one pad axis.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AxisRange {
    pub min: i32,
    pub max: i32,
    pub resolution: i32,
}

/// Coordinate space of the pad behind the proxy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PadGeometry {
    pub x: AxisRange,
    pub y: AxisRange,
    /// Moving at least this far per report, in x or in y, shows in every
    /// report. The kernel leaves out those of a non-Apple pad that change
    /// nothing.
    pub steady_step: (i32, i32),
}

impl PadGeometry {
    pub const APPLE: Self = Self {
        x: AxisRange {
            min: crate::proxy::POSITION_MIN_X,
            max: crate::proxy::POSITION_MAX_X,
            resolution: crate::proxy::POSITION_RES_X,
        },
        y: AxisRange {
            min: crate::proxy::POSITION_MIN_Y,
            max: crate::proxy::POSITION_MAX_Y,
            resolution: crate::proxy::POSITION_RES_Y,
        },
        steady_step: (1, 1),
    };

    /// Convert a spoof pattern distance from Apple units, keeping its physical
    /// size and never collapsing two contacts onto one point.
    fn pattern(&self, dx: i32, dy: i32) -> (f64, f64) {
        let scale = |d: i32, own: AxisRange, apple: AxisRange| {
            (f64::from(d) * f64::from(own.resolution) / f64::from(apple.resolution)).max(1.0)
        };
        (
            scale(dx, self.x, Self::APPLE.x),
            scale(dy, self.y, Self::APPLE.y),
        )
    }
}

/// First synthetic contact id. Physical ids are 4-bit (`0..=15`), so
/// synthetic contacts never share a slot or motion history with a real one.
pub const SPOOF_ID_BASE: u8 = 0x10;

/// Build the virtual contact list for a spoofed count: keeps the real
/// centroid (mean of touching x/y), projects the requested number of
/// contacts on the fixed small pattern around it ([`SPOOF_PAIR_DX`] /
/// [`SPOOF_RING_RADIUS`]), copying size/orientation/pressure from the
/// first touching contact, `contact = true` and fixed ids
/// `SPOOF_ID_BASE + i` (pattern point `i` keeps its id, so assignments
/// never swap). Touch continuity across a spoof change is the proxy's job.
///
/// Identity fast path: when the requested count equals the real touching
/// count the input slice is returned unchanged (ids and positions
/// preserved — no synthetic jitter). Empty input (or `virtual_n == 0`)
/// yields no contacts.
pub fn spoof_contacts(
    real: &[FingerContact],
    virtual_n: u8,
    pad: &PadGeometry,
) -> Vec<FingerContact> {
    let touching: Vec<&FingerContact> = real.iter().filter(|f| touch_present(f)).collect();
    let want = virtual_n.clamp(1, 5) as usize;
    if touching.is_empty() || virtual_n == 0 {
        return Vec::new();
    }
    if touching.len() == want {
        return real.to_vec();
    }
    let cx = touching.iter().map(|f| i64::from(f.x)).sum::<i64>() / touching.len() as i64;
    let cy = touching.iter().map(|f| i64::from(f.y)).sum::<i64>() / touching.len() as i64;
    let template = *touching[0];
    let mut pts = Vec::with_capacity(want);
    if want == 1 {
        pts.push((cx, cy));
    } else if want == 2 {
        let dx = pad.pattern(SPOOF_PAIR_DX, 0).0.round() as i64;
        pts.push((cx - dx, cy));
        pts.push((cx + dx, cy));
    } else {
        let (radius_x, radius_y) = pad.pattern(SPOOF_RING_RADIUS, SPOOF_RING_RADIUS);
        for k in 0..want {
            let ang =
                -std::f64::consts::FRAC_PI_2 + 2.0 * std::f64::consts::PI * k as f64 / want as f64;
            let dx = (radius_x * ang.cos()).round() as i64;
            let dy = (radius_y * ang.sin()).round() as i64;
            pts.push((cx + dx, cy + dy));
        }
    }
    pts.into_iter()
        .enumerate()
        .map(|(i, (x, y))| FingerContact {
            id: SPOOF_ID_BASE + i as u8,
            x: x.clamp(i64::from(pad.x.min), i64::from(pad.x.max)) as i32,
            y: y.clamp(i64::from(pad.y.min), i64::from(pad.y.max)) as i32,
            contact: true,
            ..template
        })
        .collect()
}

/// Which pressure level fired a [`ClickEvent`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ClickLevel {
    /// Standard level (`click_N`, `haptic`, `quiet_click`).
    #[default]
    First,
    /// Second level (`force_N`, `effective_force_haptic()`, `force_quiet_click`).
    Force,
    /// Touch-but-not-pressed (`slide_N`): never pulses (touch is silent —
    /// only click/force buzz). Keys still flow.
    Slide,
}

/// A fired click: which fingers caused it and what to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClickEvent {
    /// Finger count at the press edge (1..=5, clamped).
    pub finger_count: u8,
    /// Parsed `click_N` / `force_N` action.
    pub action: ClickAction,
    /// Haptic strength to emit (0 = silent, decided by caller too).
    pub haptic: u16,
    /// Soft waveform flag.
    pub quiet: bool,
    /// Which level fired.
    pub level: ClickLevel,
}

impl ClickEvent {
    /// True when no keys/buttons should be emitted.
    pub fn is_none(&self) -> bool {
        matches!(self.action.kind, ActionKind::None)
    }
    /// True when haptic fires but no keys/buttons are sent.
    pub fn is_empty(&self) -> bool {
        matches!(self.action.kind, ActionKind::Empty)
    }
    /// True for the second (force) level.
    pub fn is_force(&self) -> bool {
        matches!(self.level, ClickLevel::Force)
    }
    /// True for the touch-but-not-pressed (slide) level.
    pub fn is_slide(&self) -> bool {
        matches!(self.level, ClickLevel::Slide)
    }
}

/// Per-frame press edges, in press order (first then force, staged across
/// frames old-exact: a frame carries at most one fresh edge from idle).
///
/// Reporters surface `force` (it supersedes while held past threshold)
/// while holding both key sets. `slide` fires only when neither press level edges
/// (see [`ClickMachine`] handoff): reporters surface it when no press edge
/// fired.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FrameOutcome {
    /// Fresh first-level press edge, if any.
    pub first: Option<ClickEvent>,
    /// Fresh force-level press edge, if any.
    pub force: Option<ClickEvent>,
    /// Fresh slide-level edge, if any (touch-but-not-pressed onset or
    /// finger-count re-select while sliding).
    pub slide: Option<ClickEvent>,
    /// A click is kept back from this frame on. See [`Direct`].
    pub keeps_back: bool,
}

/// A press that began so quickly that it may be meant as a force click only.
#[derive(Debug)]
enum Direct {
    /// The click it is if it goes no deeper.
    Waiting { since: Instant, click: ClickEvent },
    /// It became a force click. No click until all fingers let go.
    Force,
}

impl FrameOutcome {
    /// Superseding edge for reporters: force while held past threshold,
    /// except a force `none` never supersedes (it emits nothing); else the
    /// first-level edge; else the slide edge.
    pub fn primary(&self) -> Option<ClickEvent> {
        match &self.force {
            Some(f) if !f.is_none() => self.force.clone(),
            _ => match &self.first {
                Some(_) => self.first.clone(),
                None => self.slide.clone(),
            },
        }
    }
    /// True when no level fired this frame.
    pub fn is_empty(&self) -> bool {
        self.first.is_none() && self.force.is_none() && self.slide.is_none()
    }
}

/// Per-finger + global click state.
///
/// Tracks one pressed bit per tracking id. A press edge on ANY finger while
/// the global click is idle captures `finger_count` (contacting fingers in
/// that frame, clamped 1..=5) and resolves `click_N`. Release happens when
/// every pressed finger falls to/below the release threshold (or lifts).
/// Physical button (`clicks & 1`) is folded in by the caller via
/// [`ClickMachine::physical_button`].
///
/// Slide level: while idle (no first/force latch) with N fingers touching
/// at/below the release threshold, `slide_N` latches instead of clicks.
/// Count changes re-select (old releases, new fires); liftoff releases; a
/// press edge hands off (the proxy releases slide keys first unless the
/// slide and press actions are identical — then the hold continues with no
/// wire flutter). A slide `none` (the default) never latches and never
/// emits: zero behavior change unless the user opts in. Entry requires all
/// touching pressures at/below release; once held it sticks (no flap on
/// noisy slides) until lift/press/count-change. Slide edges are
/// undebounced; a debounce-swallowed press neither fires nor hands off
/// (the slide holds until the retried press lands).
#[derive(Debug, Default)]
pub struct ClickMachine {
    pressed: std::collections::HashMap<u8, bool>,
    active: Option<ClickEvent>,
    force_pressed: std::collections::HashMap<u8, bool>,
    force_active: Option<ClickEvent>,
    slide_active: Option<ClickEvent>,
    /// Real touching count (clamped 1..=5) the slide latch selected on.
    /// Compared against the real count (not the spoof-aware select count)
    /// so an `[spoof] actions_follow_spoof` remap never re-fires every frame.
    slide_real: Option<u8>,
    /// Set by the proxy per frame while five fingers may still be a gesture or
    /// a non-Apple pad's own button is down: a held slide ends and none starts. Presses are unaffected.
    pub(crate) slides_paused: bool,
    last_press_at: Option<Instant>,
    last_release_at: Option<Instant>,
    /// Last frame clock that still held any force bit. A bit-less frame
    /// inside [`RELEASE_DEBOUNCE_MS`] of this stamp keeps the force latch
    /// (hold hysteresis: pressure noise must not end an intentional hold).
    last_force_hold_at: Option<Instant>,
    /// True while the live first-level latch originated from a deep stab
    /// frame that also crossed the force threshold (the force edge was
    /// deferred by old-exact staging, so it arrives on the next frame).
    /// The proxy coalesces that staged force edge into a continuous join
    /// instead of a cut-up: both edges belong to ONE physical press
    /// (BT framing). Cleared when either latch releases, on disarm, and
    /// on reset — a later re-deepening after an ease-off is a new force
    /// intention and still cuts.
    staged_same_press: bool,
    /// Fingers touching at the first-level press edge, and their pressure
    /// together.
    press_group: (Vec<u8>, u16),
    /// How hard the fingers of that click pressed together when one of them
    /// began the force level. They hold it while they press as hard.
    force_together: u16,
    direct: Option<Direct>,
    /// The hardest pressure of the last few reports.
    recent: VecDeque<(Instant, u8)>,
}

impl ClickMachine {
    pub fn new() -> Self {
        Self::default()
    }

    /// Currently latched first-level click, if any.
    pub fn active(&self) -> Option<&ClickEvent> {
        self.active.as_ref()
    }

    /// Currently latched force-level click, if any.
    pub fn force_active(&self) -> Option<&ClickEvent> {
        self.force_active.as_ref()
    }

    /// Currently latched slide-level action, if any.
    pub fn slide_active(&self) -> Option<&ClickEvent> {
        self.slide_active.as_ref()
    }

    /// True while the live first latch came from a deep stab whose force
    /// edge was staged to the next frame: the staged force edge belongs to
    /// the same physical press, so the proxy joins it continuously instead
    /// of emitting a cut-up (BT triple-click fix).
    pub fn staged_same_press(&self) -> bool {
        self.staged_same_press
    }

    /// Whether tracking id `id` is currently pressed (first level).
    pub fn finger_pressed(&self, id: u8) -> bool {
        self.pressed.get(&id).copied().unwrap_or(false)
    }

    /// Whether tracking id `id` is currently past the force threshold.
    pub fn finger_force_pressed(&self, id: u8) -> bool {
        self.force_pressed.get(&id).copied().unwrap_or(false)
    }

    /// Whether finger `id` is one of several that made the click that is held.
    /// Each of them can hold it, so it ends when the strongest lets go, not
    /// when the one that began it does.
    fn in_press_group(&self, id: u8) -> bool {
        let ids = &self.press_group.0;
        let is_held = self.active.is_some() || self.direct.is_some();
        is_held && ids.len() > 1 && ids.contains(&id)
    }

    /// How much harder the hardest finger pressed with each of the last three
    /// reports, the newest first, and the time between two of them in ms. That
    /// is an average: over Bluetooth some arrive late and the next right after,
    /// but the trackpad measures at a steady pace.
    fn steps(&self, hardest: u8, now: Instant) -> ([f64; 3], f64) {
        let mut next = now;
        let recent = self.recent.iter().rev().take_while(|(at, _)| {
            let silence = next.saturating_duration_since(*at);
            next = *at;
            silence <= SILENCE
        });
        let recent: Vec<_> = recent.take(3).collect();
        // It did not touch before those.
        let pressure = |i: usize| recent.get(i).map_or(0., |(_, p)| f64::from(*p));
        let steps = [
            f64::from(hardest) - pressure(0),
            pressure(0) - pressure(1),
            pressure(1) - pressure(2),
        ];
        let span = recent
            .get(2)
            .map(|(at, _)| (now - *at).as_secs_f64() * 1000. / 3.);
        (steps, span.unwrap_or(REPORT_MS))
    }

    /// How hard the fingers of a click of several press together. 0 for one.
    fn together(&self, fingers: &[FingerContact]) -> u16 {
        let group = fingers
            .iter()
            .filter(|f| touch_present(f) && self.in_press_group(f.id));
        group.map(|f| u16::from(f.pressure)).sum()
    }

    /// Pressure at or below which a finger lets go of the first level. While
    /// the fingers of a click together press as hard as when it began, pressure
    /// only moves between them: letting go there would click again with the
    /// next finger. One more margin of room, so resting fingers never hold it.
    fn let_go_at(&self, fingers: &[FingerContact], cfg: &Config) -> u8 {
        let release = release_threshold(cfg);
        let together = self.together(fingers);
        if together == 0 || together < self.press_group.1 {
            return release;
        }
        let margin = cfg.click.margin.min(255) as u8;
        release.saturating_sub(margin).max(1)
    }

    /// Force-level arming threshold (`sensitivity + force_offset`, `u16` so
    /// `255 + offset` never overflows; thresholds above 255 simply never
    /// fire). Clamps mirror [`press_threshold`] (`1..=255`) and
    /// [`release_threshold`] (`margin` capped at 255). `None` when
    /// `force_offset == 0` (force disabled entirely). Single source is
    /// [`crate::config::force_threshold_value`], shared with
    /// [`crate::init::usb_applicability_warnings`].
    pub fn force_threshold(cfg: &Config) -> Option<u16> {
        crate::config::force_threshold_value(cfg.click.sensitivity, cfg.force.force_offset)
    }

    /// Force release point: `max(release + 1, sensitivity + force_offset -
    /// margin)` (old `release + 1` floor: the force level always drops
    /// strictly above the first level, so a single noisy byte flapping in
    /// the 5-wide margin band can never invert the ordering). `None` when
    /// disabled.
    pub fn force_release_threshold(cfg: &Config) -> Option<u16> {
        Self::force_threshold(cfg).map(|press| {
            let raw = press.saturating_sub(cfg.click.margin.min(255));
            let first_release = u16::from(release_threshold(cfg));
            raw.max(first_release.saturating_add(1))
        })
    }

    /// Physical button bit from the raw `clicks` byte (`clicks & 1`).
    pub fn physical_button(clicks: u8) -> bool {
        clicks & 1 == 1
    }

    /// Feed one decoded frame. Returns fresh press edges (including
    /// `none`/`empty` so the caller can decide haptic), in press order:
    /// `first` then `force`. Steady-state/released frames yield `None`s.
    /// `click_N`/`force_N` are parsed BEFORE any latch bit mutates, so a
    /// parse error returns `Err` with state untouched (caller logs + drops
    /// the frame, never aborts; the next frame retries the edge instead of
    /// swallowing a half-latched click).
    ///
    /// Timeless core: no debounce is applied and no timestamps are
    /// recorded. Unit tests use this; the production proxy path uses
    /// [`ClickMachine::update_at`] so the old-service 50 ms press / 30 ms
    /// release debounce applies on hardware.
    ///
    /// Force fires only when `force_offset > 0` and some finger's pressure
    /// (`u16`-compared, no overflow) reaches `sensitivity + force_offset`;
    /// finger-count is captured at the force edge like the first level.
    /// Old-exact staging: a deep jump from idle latches the first level
    /// this frame and force follows on the next frame while held deep
    /// (the old service makes one transition per report: Released admits
    /// Pressed only). An already-latched first level takes the force edge
    /// immediately.
    /// Releases use hysteresis: force drops when no force bit remains (every
    /// deep finger fell to/below `sensitivity + force_offset - margin` or
    /// lifted) while the first-level hold continues; the first level drops
    /// when nothing remains above `sensitivity - margin`.
    ///
    /// If `force_offset` returns to 0 mid-hold the force latch + bits clear
    /// on that frame (the proxy sees the `force_active` transition and
    /// releases force-held keys, retaining codes the first level still
    /// holds). No re-attach needed.
    ///
    /// `_clicks` (raw `report[1]`) is intentionally unused here: the physical
    /// button bit (`clicks & 1`) is folded in by the proxy via
    /// [`ClickMachine::physical_button`], keeping pressure latching and the
    /// hardware button on separate, testable paths.
    pub fn update(
        &mut self,
        fingers: &[FingerContact],
        _clicks: u8,
        cfg: &Config,
    ) -> Result<FrameOutcome> {
        self.update_inner(fingers, cfg, None)
    }

    /// Timed feed: [`ClickMachine::update`] plus the old-service press /
    /// release debounce. A press within [`PRESS_DEBOUNCE_MS`] of the last
    /// release is swallowed (bits reverted so the next frame retries); a
    /// release within [`RELEASE_DEBOUNCE_MS`] of the press edge holds the
    /// latch uniformly (including while force is latched, so a single
    /// noisy BT sub-release frame rides out). The force level is otherwise
    /// undebounced (old parity: time gates only guard the Released↔Pressed
    /// transitions), except a suppressed first-level press also suppresses
    /// the same-frame force edge (old `Released` admits no `ForcePressed`
    /// directly). Likewise a same-frame force edge behind a fresh
    /// first-level edge defers one frame (old-exact staging, no time gate
    /// involved).
    pub fn update_at(
        &mut self,
        fingers: &[FingerContact],
        _clicks: u8,
        cfg: &Config,
        now: Instant,
    ) -> Result<FrameOutcome> {
        self.update_inner(fingers, cfg, Some(now))
    }

    fn update_inner(
        &mut self,
        fingers: &[FingerContact],
        cfg: &Config,
        now: Option<Instant>,
    ) -> Result<FrameOutcome> {
        let press = press_threshold(cfg);
        let release = release_threshold(cfg);
        let let_go = self.let_go_at(fingers, cfg);
        // A quick press need not go as deep.
        let direct = cfg.force.direct_offset.min(cfg.force.force_offset);
        let direct = u16::from(press) + direct.max(1);
        let is_direct = self.direct.is_some();
        let force_press = Self::force_threshold(cfg).map(|p| if is_direct { direct } else { p });
        let force_release = Self::force_release_threshold(cfg).map(|p| match is_direct {
            true => direct
                .saturating_sub(cfg.click.margin.min(255))
                .max(u16::from(release) + 1),
            false => p,
        });
        let armed = force_press.is_some();

        // Phase 1 (read-only): decide per-finger bit writes. Nothing mutates
        // here so a parse failure below leaves state untouched.
        // Presence is the device flag OR pressure past the touch floor
        // (old `is_down || pressure > 10`): light touches drive slots
        // without latching clicks.
        let mut first_write = Vec::new();
        let mut newly_pressed = Vec::new();
        for f in fingers {
            if !touch_present(f) {
                first_write.push((f.id, false));
                continue;
            }
            if self.finger_pressed(f.id) || self.in_press_group(f.id) {
                first_write.push((f.id, f.pressure > let_go));
            } else if f.pressure >= press {
                first_write.push((f.id, true));
                newly_pressed.push(f.id);
            }
        }
        // Force level: same shape, u16 compare so `sensitivity + offset`
        // above 255 simply never fires.
        let mut force_write = Vec::new();
        let mut newly_force = Vec::new();
        let together = self.together(fingers);
        let force_holds = self.force_active.is_some() && together >= self.force_together;
        if let (Some(fp), Some(fr)) = (force_press, force_release) {
            for f in fingers {
                if !touch_present(f) {
                    force_write.push((f.id, false));
                    continue;
                }
                // Any of them, so the one that began it may lift.
                if force_holds && self.in_press_group(f.id) {
                    force_write.push((f.id, true));
                    continue;
                }
                let p = u16::from(f.pressure);
                let was = self.finger_force_pressed(f.id);
                if was {
                    if p <= fr {
                        force_write.push((f.id, false));
                    }
                } else if p >= fp {
                    force_write.push((f.id, true));
                    newly_force.push(f.id);
                }
            }
        }

        // Phase 2: parse before mutating. `n` is the real touching count
        // of the edge frame, clamped 1..=5; each level selects on its
        // spoof-aware count (`[spoof] actions_follow_spoof` swaps
        // real→virtual, default real — zero behavior change unless opted in).
        let contacting = fingers.iter().filter(|f| touch_present(f)).count();
        let n = (contacting.clamp(1, 5)) as u8;
        let mut first_select = cfg.select_count("click", n);
        let force_select = cfg.select_count("force", n);
        let slide_select = cfg.select_count("slide", n);
        let mut first_action = if self.active.is_none() && !newly_pressed.is_empty() {
            Some(cfg.click_action(first_select)?)
        } else {
            None
        };
        let force_action = if armed && self.force_active.is_none() && !newly_force.is_empty() {
            Some(cfg.force_action(force_select)?)
        } else {
            None
        };
        // Slide entry/re-select: idle, no press edge this frame, someone
        // touching, and not already holding this count. Initial entry
        // needs every touching pressure at/below release (the hysteresis
        // band is a dead zone: no slide, no press); a held slide sticks
        // without re-parsing so noisy slides never flap. Re-select (count
        // change while a slide holds) skips the entry predicate: a new
        // finger landing in the band re-selects instead of keeping a stale
        // action (a press edge still hands off — band only, never a press).
        let idle_no_edge = self.active.is_none()
            && self.force_active.is_none()
            && first_action.is_none()
            && force_action.is_none()
            && contacting > 0
            && self.slide_real != Some(n);
        let slide_entry = self.slide_active.is_none()
            && fingers
                .iter()
                .filter(|f| touch_present(f))
                .all(|f| f.pressure <= release);
        let slide_wanted = !self.slides_paused
            && cfg.any_slide_mapped()
            && idle_no_edge
            && (self.slide_active.is_some() || slide_entry);
        let slide_action = if slide_wanted {
            Some(cfg.slide_action(slide_select)?)
        } else {
            None
        };

        // Debounce gates (timed path only; `None` = timeless unit-test
        // core, never gated). Press: within 50 ms of the last release the
        // edge is swallowed and the fresh bits reverted so the next frame
        // retries instead of half-latching. Release: within 30 ms of the
        // press edge the latch holds.
        let press_suppressed = first_action.is_some()
            && now.is_some_and(|t| {
                self.last_release_at.is_some_and(|r| {
                    t.saturating_duration_since(r).as_millis() < u128::from(PRESS_DEBOUNCE_MS)
                })
            });

        let hardest = fingers.iter().filter(|f| touch_present(f));
        let hardest = hardest.map(|f| f.pressure).max().unwrap_or(0);
        let lets_go = hardest <= release;
        let mut out = FrameOutcome::default();
        let mut is_late = false;
        let has_force = force_action
            .as_ref()
            .is_some_and(|action| !matches!(action.kind, ActionKind::None));
        match self.direct.take() {
            Some(Direct::Force) if hardest <= let_go => self.last_release_at = now,
            Some(Direct::Waiting { .. }) if has_force => {
                self.direct = Some(Direct::Force);
            }
            Some(Direct::Waiting { since, click }) => {
                let waited = now.map_or(DIRECT_LIMIT, |t| t.saturating_duration_since(since));
                let slows = now.is_some_and(|t| {
                    let ([step, before, _], _) = self.steps(hardest, t);
                    step < before
                });
                // The number of fingers changed to one without a force action.
                let is_none = !newly_force.is_empty();
                is_late = lets_go || slows || is_none || waited >= DIRECT_LIMIT;
                if is_late {
                    first_select = click.finger_count;
                    first_action = Some(click.action);
                } else {
                    self.direct = Some(Direct::Waiting { since, click });
                }
            }
            None if !press_suppressed && cfg.force.direct_rise > 0 && armed => {
                let force = cfg.force_action(force_select)?.kind;
                let has_force = !matches!(force, ActionKind::None);
                if let (Some(action), Some(since)) = (&first_action, now) {
                    let clicked = self.last_press_at.map(|at| since - at);
                    let ([step, a, b], span) = self.steps(hardest, since);
                    // Per 100 ms, as trackpads report at different rates.
                    let faster = (step - (a + b) / 2.) * 100. / span;
                    // A click rises evenly, a force click ever faster.
                    let rise = faster / 2. + f64::from(hardest - press);
                    if has_force
                        && clicked.is_none_or(|ago| ago >= DOUBLE_CLICK)
                        && rise >= f64::from(cfg.force.direct_rise)
                    {
                        let click = first_event(first_select, action.clone(), cfg);
                        self.direct = Some(Direct::Waiting { since, click });
                        self.press_group = group_of(fingers);
                        out.keeps_back = true;
                    }
                }
            }
            state => self.direct = state,
        }
        let keeps_back = self.direct.is_some();
        if keeps_back {
            first_action = None;
        }
        if let Some(at) = now.filter(|_| cfg.force.direct_rise > 0) {
            self.recent.push_back((at, hardest));
            if self.recent.len() > 3 {
                self.recent.pop_front();
            }
        }

        // Phase 3: commit bit writes.
        for (id, bit) in first_write {
            self.pressed.insert(id, bit);
        }
        for (id, bit) in force_write {
            self.force_pressed.insert(id, bit);
        }
        if keeps_back {
            // As if it did not press yet. Nor force on the first frame: the
            // next one tells.
            for id in newly_pressed.iter() {
                self.pressed.insert(*id, false);
            }
            for id in newly_force.iter().filter(|_| out.keeps_back) {
                self.force_pressed.insert(*id, false);
            }
        }
        if is_late {
            for f in fingers {
                self.pressed.insert(f.id, f.pressure > release);
                self.force_pressed.insert(f.id, false);
            }
        }
        if press_suppressed {
            // Revert the fresh bits: the swallowed press retries next frame
            // (a committed `true` bit would never re-edge). The same-frame
            // force edge is swallowed too (old `Released` admits no direct
            // `ForcePressed`).
            for id in newly_pressed.iter().chain(newly_force.iter()) {
                self.pressed.insert(*id, false);
                self.force_pressed.insert(*id, false);
            }
        }
        // Old-exact staging: the old service makes one transition per
        // report, so Released admits Pressed only — a deep stab lands the
        // first level this frame and force follows on the next report.
        // When this frame fires the first-level edge from idle, defer a
        // same-frame force edge: revert its fresh bits so the next frame
        // re-edges (identical to staged arrival). An already-latched
        // first level still takes the force edge immediately.
        let force_action = force_action.filter(|_| !out.keeps_back && !is_late);
        let first_fired = first_action.is_some() && !press_suppressed;
        let force_deferred = first_fired && force_action.is_some();
        if force_deferred {
            for id in newly_force.iter() {
                self.force_pressed.insert(*id, false);
            }
            // BT tuning aid: a deep first frame already peaks past the
            // force threshold, so reporters see the force edge staged one
            // frame later (never same-frame). Log the peak vs threshold
            // at debug so BT threshold hunts need no reproducer.
            if let Some(fp) = force_press {
                let peak = fingers
                    .iter()
                    .filter(|f| touch_present(f))
                    .map(|f| u16::from(f.pressure))
                    .max()
                    .unwrap_or(0);
                log::debug!(
                    "clicks: deep stab stages force one frame later (peak {peak} >= force {fp}); first holds"
                );
            }
            // Mark the staged same-press pair: the deferred force edge on
            // the next frame belongs to this physical press, so the proxy
            // coalesces it instead of cutting the hold it just emitted.
            self.staged_same_press = true;
        }
        // Evict ids absent from this frame (a lifted finger reports no
        // block): without this a lifted finger's bit stays set and holds
        // the latch while a remaining finger moves lightly (stale hold →
        // stuck button across motion). Old-service parity: release follows
        // the current frame's max pressure, so an absent finger can never
        // hold it. An empty frame evicts every bit (full liftoff).
        {
            let present: std::collections::HashSet<u8> = fingers.iter().map(|f| f.id).collect();
            for (id, bit) in self.pressed.iter_mut() {
                if !present.contains(id) {
                    *bit = false;
                }
            }
            for (id, bit) in self.force_pressed.iter_mut() {
                if !present.contains(id) {
                    *bit = false;
                }
            }
        }
        if !armed {
            // Disarmed mid-hold: drop the force latch + bits outright.
            self.force_active = None;
            self.staged_same_press = false;
            for v in self.force_pressed.values_mut() {
                *v = false;
            }
        }
        // Hold anchor AFTER every bit mutation above (commits, suppress and
        // staging reverts, eviction, disarm): only a frame that truly still
        // holds force refreshes the hysteresis window.
        if self.force_pressed.values().any(|&p| p) {
            if let Some(t) = now {
                self.last_force_hold_at = Some(t);
            }
        }

        self.release_unpressed(now);

        // Slide releases: liftoff clears outright; a press edge that
        // actually fires hands off (the proxy releases slide keys first
        // unless the slide and press actions are identical — then the hold
        // continues with no wire flutter). A debounce-swallowed press
        // hands off nothing: the slide holds until the retried press lands.
        let press_fired = (first_action.is_some() || force_action.is_some()) && !press_suppressed;
        if contacting == 0 || press_fired || self.slides_paused {
            self.slide_active = None;
            self.slide_real = None;
        }

        // Press edge: first newly-pressed finger while idle latches.
        if let Some(action) = first_action {
            if press_suppressed {
                // Swallowed: no latch, no edge; the reverted bits retry.
            } else {
                let ev = first_event(first_select, action, cfg);
                // `none` still latches (swallows the gesture); caller emits
                // nothing and no haptic for it.
                self.active = Some(ev.clone());
                self.press_group = group_of(fingers);
                out.first = Some(ev);
                if let Some(t) = now {
                    self.last_press_at = Some(t);
                }
            }
        }
        // Force edge: same latch shape, disabled entirely when offset is 0.
        if let Some(action) = force_action {
            if press_suppressed || force_deferred {
                // Swallowed with the first-level press (see above), or
                // deferred a frame for old-exact staging (bits reverted
                // above, so the next frame re-edges while held deep).
            } else {
                let ev = ClickEvent {
                    finger_count: force_select,
                    action,
                    haptic: cfg.effective_force_haptic(),
                    quiet: cfg.haptics.force_quiet_click,
                    level: ClickLevel::Force,
                };
                self.force_active = Some(ev.clone());
                // Not theirs to hold if a finger that landed later began it.
                let is_theirs = newly_force.iter().any(|id| self.in_press_group(*id));
                self.force_together = if is_theirs { together } else { u16::MAX };
                out.force = Some(ev);
            }
        }
        // Slide edge: unlike `none` clicks (which latch to swallow), a
        // slide `none` — the default — latches nothing and emits nothing
        // (zero behavior change unless opted in). A re-select onto an
        // unmapped count remembers the count silently (`slide_real` set,
        // latch empty) so later frames hold without re-parsing; the proxy
        // sees the `slide_active` transition and releases keys.
        if let Some(action) = slide_action {
            if matches!(action.kind, ActionKind::None) {
                self.slide_active = None;
                self.slide_real = Some(n);
            } else {
                let ev = ClickEvent {
                    finger_count: slide_select,
                    action,
                    haptic: cfg.haptics.haptic,
                    quiet: cfg.haptics.quiet_click,
                    level: ClickLevel::Slide,
                };
                self.slide_active = Some(ev.clone());
                self.slide_real = Some(n);
                out.slide = Some(ev);
            }
        }
        Ok(out)
    }

    /// Advance only releases already observed by the last successful frame.
    /// Pressure bits are never changed here: idle time cannot release an
    /// ongoing hold, retry a suppressed press, or create force/slide edges.
    /// Returns whether a pressure latch ended, so the proxy can emit key-ups
    /// before servicing any pending key-down deadlines.
    pub(crate) fn advance_releases_at(&mut self, now: Instant) -> bool {
        let was_first = self.active.is_some();
        let was_force = self.force_active.is_some();
        self.release_unpressed(Some(now));
        (was_first && self.active.is_none()) || (was_force && self.force_active.is_none())
    }

    /// Earliest idle instant at which [`ClickMachine::advance_releases_at`]
    /// could end a latch. `None` means idle time cannot release anything:
    /// either no latch holds, or pressed bits still hold it (needs a new
    /// report, not a timer). The pump waits until this deadline instead of
    /// polling continuously; firing at the deadline preserves the 30 ms
    /// release-hold behavior exactly.
    pub(crate) fn next_release_deadline(&self) -> Option<Instant> {
        let mut best: Option<Instant> = None;
        let mut consider = |d: Instant| {
            best = Some(best.map_or(d, |b: Instant| b.min(d)));
        };
        // First level: latched with no remaining bits. Holds inside the
        // 30 ms window anchored at the press edge — uniformly, including
        // while the force level is latched (BT framing: same hold as the
        // release path in [`ClickMachine::release_unpressed`]).
        if self.active.is_some() && !self.pressed.values().any(|&p| p) {
            if let Some(p) = self.last_press_at {
                consider(p + std::time::Duration::from_millis(RELEASE_DEBOUNCE_MS));
            } else {
                consider(Instant::now());
            }
        }
        // Force level: latched with no remaining force bits. Holds inside
        // the same 30 ms window anchored at the last held frame.
        if self.force_active.is_some() && !self.force_pressed.values().any(|&p| p) {
            if let Some(h) = self.last_force_hold_at {
                consider(h + std::time::Duration::from_millis(RELEASE_DEBOUNCE_MS));
            } else {
                consider(Instant::now());
            }
        }
        best
    }

    fn release_unpressed(&mut self, now: Option<Instant>) {
        // Release latches with no remaining bits (force first so a full
        // release clears both; first-level release implies force is gone too
        // since force release > first release). The first level holds
        // inside the release debounce window uniformly — including while
        // the force level is latched (BT framing: a single noisy
        // sub-release frame inside the window must not end an intentional
        // hold and re-press as a phantom second click). The force level
        // holds inside the same window anchored at its last held frame
        // instead (DEVIATION: old drops it undebounced — a single noisy
        // frame then ends an intentional hold and its emitted keys, e.g.
        // super in a drag chord, flap; clean liftoff still releases
        // outright).
        let force_hold_debounced = self.force_active.is_some()
            && !self.force_pressed.values().any(|&p| p)
            && now.is_some_and(|t| {
                self.last_force_hold_at.is_some_and(|h| {
                    t.saturating_duration_since(h).as_millis() < u128::from(RELEASE_DEBOUNCE_MS)
                })
            });
        if self.force_active.is_some()
            && !self.force_pressed.values().any(|&p| p)
            && !force_hold_debounced
        {
            self.force_active = None;
            // The staged pair is over: a later re-deepening is a new force
            // intention and still cuts.
            self.staged_same_press = false;
        }
        let release_debounced = self.active.is_some()
            && now.is_some_and(|t| {
                self.last_press_at.is_some_and(|p| {
                    t.saturating_duration_since(p).as_millis() < u128::from(RELEASE_DEBOUNCE_MS)
                })
            });
        if self.active.is_some() && !self.pressed.values().any(|&p| p) && !release_debounced {
            self.active = None;
            self.force_active = None;
            self.staged_same_press = false;
            for v in self.force_pressed.values_mut() {
                *v = false;
            }
            if let Some(t) = now {
                self.last_release_at = Some(t);
            }
        }
    }

    /// End a staged press cancelled by the proxy on genuine liftoff.
    /// Its wire hold is gone, so the release-hold debounce must not retain
    /// a latch that would swallow the next contact's edge. Keep the normal
    /// press debounce measured from this release (or the prior release if
    /// update already ended the press); detach's reset alone would lose it.
    pub(crate) fn cancel_pending_press_at(&mut self, now: Instant) {
        let released_at = if self.active.is_some() {
            Some(now)
        } else {
            self.last_release_at
        };
        self.reset();
        self.last_release_at = released_at;
    }

    /// Latch reset (detach path): clears both levels and debounce clocks
    /// so a re-attach starts undebounced.
    pub fn reset(&mut self) {
        self.pressed.clear();
        self.active = None;
        self.force_pressed.clear();
        self.force_active = None;
        self.slide_active = None;
        self.slide_real = None;
        self.last_press_at = None;
        self.last_release_at = None;
        self.last_force_hold_at = None;
        self.staged_same_press = false;
        self.direct = None;
    }
}

fn first_event(finger_count: u8, action: ClickAction, cfg: &Config) -> ClickEvent {
    ClickEvent {
        finger_count,
        action,
        haptic: cfg.haptics.haptic,
        quiet: cfg.haptics.quiet_click,
        level: ClickLevel::First,
    }
}

/// The fingers that touch, and their pressure together.
fn group_of(fingers: &[FingerContact]) -> (Vec<u8>, u16) {
    let group = fingers.iter().filter(|f| touch_present(f));
    group.fold((Vec::new(), 0), |(mut ids, sum), f| {
        ids.push(f.id);
        (ids, sum + u16::from(f.pressure))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apple_parse::FingerContact;

    fn finger(id: u8, pressure: u8) -> FingerContact {
        FingerContact {
            id,
            x: 0,
            y: 0,
            size: 10,
            orientation: 2,
            touch_major: 8,
            touch_minor: 6,
            pressure,
            contact: true,
        }
    }

    fn lifted(id: u8) -> FingerContact {
        FingerContact {
            contact: false,
            ..finger(id, 0)
        }
    }

    #[test]
    fn hysteresis_press_release_edges() {
        let cfg = Config {
            click: crate::config::ClickConfig {
                sensitivity: 64,
                margin: 5,
                ..Config::default().click
            },
            ..Config::default()
        };
        assert_eq!(press_threshold(&cfg), 64);
        assert_eq!(release_threshold(&cfg), 59);
        let mut m = ClickMachine::new();
        // Below press: nothing.
        assert!(m.update(&[finger(1, 63)], 0, &cfg).unwrap().is_empty());
        assert!(m.active().is_none());
        // At press: fires.
        let ev = m.update(&[finger(1, 64)], 0, &cfg).unwrap().first.unwrap();
        assert_eq!(ev.finger_count, 1);
        // Still pressed at 60 (above release 59): no re-fire.
        assert!(m.update(&[finger(1, 60)], 0, &cfg).unwrap().is_empty());
        assert!(m.active().is_some());
        // At release threshold: drops.
        assert!(m.update(&[finger(1, 59)], 0, &cfg).unwrap().is_empty());
        assert!(m.active().is_none());
    }

    #[test]
    fn release_floors_at_one() {
        // Old floor 1: `sensitivity - margin` saturating at 0 would hold
        // at pressure 0 and CH-stick the latch; BT bytes flap around 0..5.
        let cfg = Config {
            click: crate::config::ClickConfig {
                sensitivity: 3,
                margin: 10,
                ..Config::default().click
            },
            ..Config::default()
        };
        assert_eq!(release_threshold(&cfg), 1);
    }

    #[test]
    fn finger_count_selects_action() {
        let cfg = Config {
            click: crate::config::ClickConfig {
                click_1: "left".into(),
                click_2: "right".into(),
                click_3: "middle".into(),
                ..Config::default().click
            },
            ..Config::default()
        };
        let mut m = ClickMachine::new();
        let fingers = vec![finger(1, 100), finger(2, 100)];
        let ev = m.update(&fingers, 0, &cfg).unwrap().first.unwrap();
        assert_eq!(ev.finger_count, 2);
        assert_eq!(ev.action.kind, ActionKind::Keys(vec!["right".to_string()]));
    }

    #[test]
    fn none_latches_but_marks_is_none() {
        let cfg = Config {
            click: crate::config::ClickConfig {
                click_1: "none".into(),
                ..Config::default().click
            },
            ..Config::default()
        };
        let mut m = ClickMachine::new();
        let ev = m.update(&[finger(1, 200)], 0, &cfg).unwrap().first.unwrap();
        assert!(ev.is_none());
        assert!(!ev.is_empty());
        assert!(m.active().is_some());
    }

    #[test]
    fn empty_marks_haptic_only() {
        let cfg = Config {
            click: crate::config::ClickConfig {
                click_1: "empty".into(),
                ..Config::default().click
            },
            haptics: crate::config::HapticsConfig {
                haptic: 7,
                ..Config::default().haptics
            },
            ..Config::default()
        };
        let mut m = ClickMachine::new();
        let ev = m.update(&[finger(1, 200)], 0, &cfg).unwrap().first.unwrap();
        assert!(ev.is_empty());
        assert!(!ev.is_none());
        assert!(should_emit_haptic(ev.haptic));
    }

    #[test]
    fn silent_haptic_when_zero() {
        assert!(!should_emit_haptic(0));
        assert!(should_emit_haptic(1));
    }

    #[test]
    fn negation_mapping() {
        assert_eq!(negate_orientation(3), -3);
        assert_eq!(negate_orientation(-4), 4);
    }

    #[test]
    fn physical_button_masks_bit0_only() {
        // Bits 6..7 are timestamp, not buttons.
        assert!(ClickMachine::physical_button(0x01));
        assert!(ClickMachine::physical_button(0xC1));
        assert!(!ClickMachine::physical_button(0xC0));
        assert!(!ClickMachine::physical_button(0x00));
    }

    #[test]
    fn liftoff_releases_global_click() {
        let cfg = Config::default();
        let mut m = ClickMachine::new();
        m.update(&[finger(1, 200)], 0, &cfg).unwrap();
        assert!(m.active().is_some());
        m.update(&[lifted(1)], 0, &cfg).unwrap();
        // Contact=false clears the bit but the latch releases when no bits set.
        m.update(&[], 0, &cfg).unwrap();
        assert!(m.active().is_none());
    }

    #[test]
    fn second_finger_mid_latch_does_not_refire() {
        let cfg = Config {
            click: crate::config::ClickConfig {
                click_1: "left".into(),
                click_2: "right".into(),
                ..Config::default().click
            },
            ..Config::default()
        };
        let mut m = ClickMachine::new();
        let ev = m.update(&[finger(1, 200)], 0, &cfg).unwrap().first.unwrap();
        assert_eq!(ev.finger_count, 1);
        // 2nd finger presses while latched: no edge, latch keeps count 1.
        assert!(m
            .update(&[finger(1, 200), finger(2, 200)], 0, &cfg)
            .unwrap()
            .is_empty());
        assert_eq!(m.active().unwrap().finger_count, 1);
    }

    #[test]
    fn margin_zero_releases_at_threshold() {
        let cfg = Config {
            click: crate::config::ClickConfig {
                sensitivity: 64,
                margin: 0,
                ..Config::default().click
            },
            ..Config::default()
        };
        assert_eq!(release_threshold(&cfg), 64);
        let mut m = ClickMachine::new();
        m.update(&[finger(1, 200)], 0, &cfg).unwrap();
        assert!(m.active().is_some());
        // At exactly the threshold with margin 0 the finger lets go.
        m.update(&[finger(1, 64)], 0, &cfg).unwrap();
        assert!(m.active().is_none());
    }

    #[test]
    fn force_arming_and_disabled() {
        let off = Config {
            click: crate::config::ClickConfig {
                sensitivity: 64,
                ..Config::default().click
            },
            force: crate::config::ForceConfig {
                force_offset: 20,
                ..Config::default().force
            },
            ..Config::default()
        };
        assert_eq!(ClickMachine::force_threshold(&off), Some(84));
        assert_eq!(ClickMachine::force_release_threshold(&off), Some(79));
        assert_eq!(ClickMachine::force_threshold(&Config::default()), None);
        assert_eq!(
            ClickMachine::force_release_threshold(&Config::default()),
            None
        );
        // Disabled: deep pressure fires first level only, never force.
        let mut m = ClickMachine::new();
        let out = m.update(&[finger(1, 250)], 0, &Config::default()).unwrap();
        assert!(out.first.is_some());
        assert!(out.force.is_none());
        assert!(m.force_active().is_none());
    }

    #[test]
    fn force_edge_and_finger_map() {
        let cfg = Config {
            click: crate::config::ClickConfig {
                sensitivity: 64,
                margin: 5,
                click_1: "left".into(),
                click_2: "right".into(),
                ..Config::default().click
            },
            force: crate::config::ForceConfig {
                force_offset: 20,
                force_1: "forward".into(),
                force_2: "ctrl+c".into(),
                ..Config::default().force
            },
            ..Config::default()
        };
        let mut m = ClickMachine::new();
        // Medium press: first level only.
        let out = m.update(&[finger(1, 70)], 0, &cfg).unwrap();
        assert!(out.first.is_some());
        assert!(out.force.is_none());
        // Deepen with a 2nd finger: force edge captures count 2.
        let out = m
            .update(&[finger(1, 100), finger(2, 100)], 0, &cfg)
            .unwrap();
        assert!(out.first.is_none());
        let fev = out.force.unwrap();
        assert!(fev.is_force());
        assert_eq!(fev.finger_count, 2);
        assert_eq!(
            fev.action.kind,
            ActionKind::Keys(vec!["ctrl".to_string(), "c".to_string()])
        );
        // 3rd finger mid-force-latch does not refire.
        let out = m
            .update(&[finger(1, 100), finger(2, 100), finger(3, 100)], 0, &cfg)
            .unwrap();
        assert!(out.is_empty());
        assert_eq!(m.force_active().unwrap().finger_count, 2);
    }

    #[test]
    fn force_haptic_override_and_fallback() {
        // Fallback: no override -> standard haptic; quiet follows force flag.
        let cfg = Config {
            click: crate::config::ClickConfig {
                sensitivity: 64,
                margin: 5,
                ..Config::default().click
            },
            haptics: crate::config::HapticsConfig {
                haptic: 5,
                quiet_click: false,
                force_quiet_click: true,
                ..Config::default().haptics
            },
            force: crate::config::ForceConfig {
                force_offset: 20,
                force_1: "forward".into(),
                ..Config::default().force
            },
            ..Config::default()
        };
        let mut m = ClickMachine::new();
        m.update(&[finger(1, 70)], 0, &cfg).unwrap();
        let out = m.update(&[finger(1, 100)], 0, &cfg).unwrap();
        let fev = out.force.unwrap();
        assert_eq!(fev.haptic, 5);
        assert!(fev.quiet);
        // Override wins.
        let mut cfg = cfg;
        cfg.haptics.force_haptic = Some(9);
        cfg.haptics.force_quiet_click = false;
        let mut m = ClickMachine::new();
        m.update(&[finger(1, 70)], 0, &cfg).unwrap();
        let out = m.update(&[finger(1, 100)], 0, &cfg).unwrap();
        let fev = out.force.unwrap();
        assert_eq!(fev.haptic, 9);
        assert!(!fev.quiet);
    }

    #[test]
    fn force_hysteresis_returns_to_first_hold() {
        let cfg = Config {
            click: crate::config::ClickConfig {
                sensitivity: 64,
                margin: 5,
                ..Config::default().click
            },
            force: crate::config::ForceConfig {
                force_offset: 20,
                ..Config::default().force
            },
            ..Config::default()
        };
        // Release point: 64 + 20 - 5 = 79.
        assert_eq!(ClickMachine::force_release_threshold(&cfg), Some(79));
        let mut m = ClickMachine::new();
        m.update(&[finger(1, 70)], 0, &cfg).unwrap();
        let out = m.update(&[finger(1, 100)], 0, &cfg).unwrap();
        assert!(out.force.is_some());
        // Hold above release: no refire, both latched.
        assert!(m.update(&[finger(1, 80)], 0, &cfg).unwrap().is_empty());
        assert!(m.force_active().is_some());
        assert!(m.active().is_some());
        // At release point: force drops, first holds (80 -> 79 boundary).
        assert!(m.update(&[finger(1, 79)], 0, &cfg).unwrap().is_empty());
        assert!(m.force_active().is_none());
        assert!(m.active().is_some());
        // Below first release (59): all drop.
        assert!(m.update(&[finger(1, 59)], 0, &cfg).unwrap().is_empty());
        assert!(m.active().is_none());
        assert!(m.force_active().is_none());
    }

    #[test]
    fn force_stages_behind_first_edge() {
        // Old-exact: a deep jump from idle latches first this frame; force
        // follows on the next frame while held deep (Released admits
        // Pressed only). Reporters see first, then force supersedes.
        let cfg = Config {
            click: crate::config::ClickConfig {
                sensitivity: 64,
                margin: 5,
                ..Config::default().click
            },
            force: crate::config::ForceConfig {
                force_offset: 20,
                force_1: "forward".into(),
                ..Config::default().force
            },
            ..Config::default()
        };
        let mut m = ClickMachine::new();
        let out = m.update(&[finger(1, 250)], 0, &cfg).unwrap();
        assert!(out.first.is_some());
        assert!(out.force.is_none());
        assert!(!out.primary().unwrap().is_force());
        assert!(m.active().is_some());
        assert!(m.force_active().is_none());
        let out = m.update(&[finger(1, 250)], 0, &cfg).unwrap();
        assert!(out.first.is_none());
        assert!(out.force.is_some());
        let primary = out.primary().unwrap();
        assert!(primary.is_force());
        assert!(m.active().is_some());
        assert!(m.force_active().is_some());
    }

    #[test]
    fn staged_flag_marks_deep_stab_only() {
        // The proxy coalesces only a staged same-press pair: a deep stab
        // from idle (force deferred one frame) sets the flag; a light
        // hold that deepens later never does. Easing off the force level
        // clears it, so a later re-deepening cuts again.
        let cfg = Config {
            click: crate::config::ClickConfig {
                sensitivity: 64,
                margin: 5,
                ..Config::default().click
            },
            force: crate::config::ForceConfig {
                force_offset: 20,
                force_1: "forward".into(),
                ..Config::default().force
            },
            ..Config::default()
        };
        // Deep stab: flag set on the first frame, still set after the
        // staged force edge lands.
        let mut m = ClickMachine::new();
        m.update(&[finger(1, 250)], 0, &cfg).unwrap();
        assert!(m.staged_same_press());
        m.update(&[finger(1, 250)], 0, &cfg).unwrap();
        assert!(m.force_active().is_some());
        assert!(m.staged_same_press());
        // Ease below the force release: flag clears with the force latch.
        m.update(&[finger(1, 70)], 0, &cfg).unwrap();
        assert!(m.force_active().is_none());
        assert!(!m.staged_same_press());
        assert!(m.active().is_some());
        // Re-deepening the same hold is a new force intention: no flag.
        m.update(&[finger(1, 100)], 0, &cfg).unwrap();
        assert!(m.force_active().is_some());
        assert!(!m.staged_same_press());
        // Two-step press from idle: light first, deep later — never staged.
        let mut m = ClickMachine::new();
        m.update(&[finger(1, 70)], 0, &cfg).unwrap();
        assert!(!m.staged_same_press());
        m.update(&[finger(1, 100)], 0, &cfg).unwrap();
        assert!(m.force_active().is_some());
        assert!(!m.staged_same_press());
    }

    #[test]
    fn force_no_overflow_at_max_sensitivity() {
        let cfg = Config {
            click: crate::config::ClickConfig {
                sensitivity: 255,
                margin: 5,
                ..Config::default().click
            },
            force: crate::config::ForceConfig {
                force_offset: 255,
                force_1: "forward".into(),
                ..Config::default().force
            },
            ..Config::default()
        };
        // 255 + 255 = 510 in u16: representable, but unreachable by a u8.
        assert_eq!(ClickMachine::force_threshold(&cfg), Some(510));
        assert_eq!(ClickMachine::force_release_threshold(&cfg), Some(505));
        let mut m = ClickMachine::new();
        let out = m.update(&[finger(1, 255)], 0, &cfg).unwrap();
        assert!(out.first.is_some());
        assert!(out.force.is_none());
        assert!(m.force_active().is_none());
    }

    #[test]
    fn primary_skips_force_none() {
        let cfg = Config {
            click: crate::config::ClickConfig {
                sensitivity: 64,
                margin: 5,
                click_1: "left".into(),
                ..Config::default().click
            },
            force: crate::config::ForceConfig {
                force_offset: 20,
                force_1: "none".into(),
                ..Config::default().force
            },
            ..Config::default()
        };
        let mut m = ClickMachine::new();
        // Staged: first edge frame one, force `none` frame two.
        let out = m.update(&[finger(1, 250)], 0, &cfg).unwrap();
        assert!(out.first.is_some());
        assert!(out.force.is_none());
        let out = m.update(&[finger(1, 250)], 0, &cfg).unwrap();
        assert!(out.first.is_none());
        let force = out.force.as_ref().unwrap();
        assert!(force.is_force() && force.is_none());
        // Force still latches (swallows), but reporters see nothing new:
        // the force `none` emits no keys/haptic and the first edge already
        // reported on its own frame.
        assert!(m.force_active().is_some());
        assert!(out.primary().is_none());
    }

    #[test]
    fn force_disarm_mid_hold_clears_latch() {
        let armed = Config {
            click: crate::config::ClickConfig {
                sensitivity: 64,
                margin: 5,
                ..Config::default().click
            },
            force: crate::config::ForceConfig {
                force_offset: 20,
                force_1: "forward".into(),
                ..Config::default().force
            },
            ..Config::default()
        };
        let mut m = ClickMachine::new();
        m.update(&[finger(1, 70)], 0, &armed).unwrap();
        assert!(m
            .update(&[finger(1, 100)], 0, &armed)
            .unwrap()
            .force
            .is_some());
        // Offset back to 0 mid-hold: force drops, first holds, no re-attach.
        let mut off = armed;
        off.force.force_offset = 0;
        let out = m.update(&[finger(1, 100)], 0, &off).unwrap();
        assert!(out.is_empty());
        assert!(m.force_active().is_none());
        assert!(!m.finger_force_pressed(1));
        assert!(m.active().is_some());
    }

    #[test]
    fn six_finger_clamp_both_levels() {
        let cfg = Config {
            click: crate::config::ClickConfig {
                sensitivity: 64,
                margin: 5,
                ..Config::default().click
            },
            force: crate::config::ForceConfig {
                force_offset: 20,
                ..Config::default().force
            },
            ..Config::default()
        };
        let mut m = ClickMachine::new();
        let fingers: Vec<FingerContact> = (1..=6).map(|id| finger(id, 250)).collect();
        // Staged: frame one latches first (count 5), frame two force.
        let out = m.update(&fingers, 0, &cfg).unwrap();
        assert_eq!(out.first.as_ref().unwrap().finger_count, 5);
        assert!(out.force.is_none());
        let out = m.update(&fingers, 0, &cfg).unwrap();
        assert_eq!(out.force.as_ref().unwrap().finger_count, 5);
    }

    #[test]
    fn force_margin_zero_mirrors_first() {
        let cfg = Config {
            click: crate::config::ClickConfig {
                sensitivity: 64,
                margin: 0,
                ..Config::default().click
            },
            force: crate::config::ForceConfig {
                force_offset: 20,
                force_1: "forward".into(),
                ..Config::default().force
            },
            ..Config::default()
        };
        // margin 0: force release == force press (84).
        assert_eq!(ClickMachine::force_release_threshold(&cfg), Some(84));
        let mut m = ClickMachine::new();
        m.update(&[finger(1, 70)], 0, &cfg).unwrap();
        assert!(m
            .update(&[finger(1, 100)], 0, &cfg)
            .unwrap()
            .force
            .is_some());
        // Exactly at the threshold the force finger lets go; first holds.
        let out = m.update(&[finger(1, 84)], 0, &cfg).unwrap();
        assert!(out.is_empty());
        assert!(m.force_active().is_none());
        assert!(m.active().is_some());
    }

    #[test]
    fn force_threshold_clamp_symmetry() {
        // Unvalidated extremes clamp exactly like press/release_threshold,
        // then take the old floors (release >= 1, force release >= release+1).
        let cfg = Config {
            click: crate::config::ClickConfig {
                sensitivity: 0,
                margin: 300,
                ..Config::default().click
            },
            force: crate::config::ForceConfig {
                force_offset: 300,
                ..Config::default().force
            },
            ..Config::default()
        };
        assert_eq!(press_threshold(&cfg), 1);
        assert_eq!(release_threshold(&cfg), 1);
        assert_eq!(ClickMachine::force_threshold(&cfg), Some(1 + 255));
        assert_eq!(ClickMachine::force_release_threshold(&cfg), Some(2));
    }

    #[test]
    fn partial_finger_lift_releases_force_holds_first() {
        let cfg = Config {
            click: crate::config::ClickConfig {
                sensitivity: 64,
                margin: 5,
                ..Config::default().click
            },
            force: crate::config::ForceConfig {
                force_offset: 20,
                force_1: "forward".into(),
                force_2: "forward".into(),
                ..Config::default().force
            },
            ..Config::default()
        };
        let mut m = ClickMachine::new();
        // A deep + B medium: first latches frame one (count 2), force
        // follows frame two while A stays deep (old-exact staging).
        let out = m.update(&[finger(1, 100), finger(2, 70)], 0, &cfg).unwrap();
        assert!(out.first.is_some() && out.force.is_none());
        let out = m.update(&[finger(1, 100), finger(2, 70)], 0, &cfg).unwrap();
        assert!(out.first.is_none() && out.force.is_some());
        // A lifts, B stays medium: force drops (no deep finger left), first
        // holds on B.
        let out = m.update(&[lifted(1), finger(2, 70)], 0, &cfg).unwrap();
        assert!(out.is_empty());
        assert!(m.force_active().is_none());
        assert!(m.active().is_some());
    }

    #[test]
    fn parse_error_leaves_state_untouched() {
        let bad = Config {
            click: crate::config::ClickConfig {
                click_1: "bogus-key".into(),
                ..Config::default().click
            },
            ..Config::default()
        };
        let mut m = ClickMachine::new();
        assert!(m.update(&[finger(1, 200)], 0, &bad).is_err());
        assert!(m.active().is_none());
        assert!(!m.finger_pressed(1));
        // Retry with a fixed config fires on the same pressure.
        let out = m.update(&[finger(1, 200)], 0, &Config::default()).unwrap();
        assert!(out.first.is_some());
    }

    fn at(base: Instant, ms: u64) -> Instant {
        base + std::time::Duration::from_millis(ms)
    }

    /// Owner's tune (6 months on old driver): sensitivity 30, haptic 2
    /// quiet, force_offset 130, force_haptic 1. Margin/defaults otherwise.
    fn owner_cfg() -> Config {
        Config {
            click: crate::config::ClickConfig {
                sensitivity: 30,
                margin: 5,
                ..Config::default().click
            },
            haptics: crate::config::HapticsConfig {
                haptic: 2,
                quiet_click: true,
                force_haptic: Some(1),
                force_quiet_click: false,
                single_release_haptic: false,
                ..Default::default()
            },
            force: crate::config::ForceConfig {
                force_offset: 130,
                force_1: "forward".into(),
                ..Config::default().force
            },
            ..Config::default()
        }
    }

    #[test]
    fn owner_tune_thresholds_match_old() {
        // Old: force press at 30 + 130 = 160, force release at 160 - 5.
        let cfg = owner_cfg();
        assert_eq!(press_threshold(&cfg), 30);
        assert_eq!(release_threshold(&cfg), 25);
        assert_eq!(ClickMachine::force_threshold(&cfg), Some(160));
        assert_eq!(ClickMachine::force_release_threshold(&cfg), Some(155));
    }

    #[test]
    fn owner_tune_staged_edges_carry_old_haptic_bytes() {
        // Staged arrival: medium press latches first (intensity 2, quiet),
        // deepening past 160 latches force (intensity 1, loud).
        let cfg = owner_cfg();
        let mut m = ClickMachine::new();
        let out = m.update(&[finger(1, 50)], 0, &cfg).unwrap();
        let first = out.first.unwrap();
        assert!(!first.is_force());
        assert_eq!(first.haptic, 2);
        assert!(first.quiet);
        assert!(out.force.is_none());
        let out = m.update(&[finger(1, 200)], 0, &cfg).unwrap();
        assert!(out.first.is_none());
        let force = out.force.unwrap();
        assert!(force.is_force());
        assert_eq!(force.haptic, 1);
        assert!(!force.quiet);
    }

    #[test]
    fn owner_tune_deep_jump_stages_force_one_frame_later() {
        // Old-exact: Released admits Pressed only (one transition per
        // report), so a deep stab latches first this frame and force
        // follows on the next report — never both on the same frame.
        let cfg = owner_cfg();
        let mut m = ClickMachine::new();
        let out = m.update(&[finger(1, 200)], 0, &cfg).unwrap();
        assert!(out.first.is_some());
        assert!(
            out.force.is_none(),
            "old stages force a frame later, no same-frame double edge"
        );
        assert!(m.force_active().is_none());
        assert_eq!(out.primary().unwrap().level, ClickLevel::First);
        // Still deep next frame: force edge arrives with old-exact bytes.
        let out = m.update(&[finger(1, 200)], 0, &cfg).unwrap();
        assert!(out.first.is_none());
        assert!(out.primary().unwrap().is_force());
        let force = out.force.unwrap();
        assert!(force.is_force());
        assert_eq!(force.haptic, 1);
        assert!(!force.quiet);
    }

    #[test]
    fn owner_tune_force_release_returns_to_first_hold() {
        // 100 < 155 (force release) but > 25 (first release): force drops,
        // first holds. 10 drops all.
        let cfg = owner_cfg();
        let mut m = ClickMachine::new();
        m.update(&[finger(1, 50)], 0, &cfg).unwrap();
        m.update(&[finger(1, 200)], 0, &cfg).unwrap();
        assert!(m.force_active().is_some());
        assert!(m.update(&[finger(1, 100)], 0, &cfg).unwrap().is_empty());
        assert!(m.force_active().is_none());
        assert!(m.active().is_some());
        assert!(m.update(&[finger(1, 10)], 0, &cfg).unwrap().is_empty());
        assert!(m.active().is_none());
        assert!(m.force_active().is_none());
    }

    #[test]
    fn force_hold_hysteresis_survives_dip_then_liftoff_releases() {
        // Tune 30/130/5: press 30, force 190, force-release 155. A dip to
        // 150 (noise just under release, still firmly pressed) holds the
        // latch inside the 30 ms hold window; past the window it drops;
        // liftoff always drops. (Old parity dropped undebounced.)
        let cfg = Config {
            click: crate::config::ClickConfig {
                sensitivity: 30,
                margin: 5,
                ..Config::default().click
            },
            force: crate::config::ForceConfig {
                force_offset: 130,
                ..Config::default().force
            },
            ..Config::default()
        };
        let mut m = ClickMachine::new();
        let t0 = Instant::now();
        assert!(m
            .update_at(&[finger(1, 40)], 0, &cfg, at(t0, 0))
            .unwrap()
            .first
            .is_some());
        // Deep stab: first already latched, force edges immediately.
        let t1 = at(t0, 60);
        assert!(m
            .update_at(&[finger(1, 200)], 0, &cfg, t1)
            .unwrap()
            .force
            .is_some());
        let t2 = at(t1, 60);
        assert!(m
            .update_at(&[finger(1, 200)], 0, &cfg, t2)
            .unwrap()
            .is_empty());
        assert!(m.force_active().is_some());
        // Dip 10 ms after the last held frame: no edge, latch holds.
        let t3 = at(t2, 10);
        assert!(m
            .update_at(&[finger(1, 150)], 0, &cfg, t3)
            .unwrap()
            .is_empty());
        assert!(m.force_active().is_some(), "dip holds the latch");
        // Back deep, then a dip 40 ms after the last held frame: drops.
        let t4 = at(t3, 10);
        assert!(m
            .update_at(&[finger(1, 200)], 0, &cfg, t4)
            .unwrap()
            .is_empty());
        let t5 = at(t4, 40);
        assert!(m
            .update_at(&[finger(1, 150)], 0, &cfg, t5)
            .unwrap()
            .is_empty());
        assert!(m.force_active().is_none(), "window expiry drops");
        // Latch re-edges on the next deep frame (not stuck released).
        let t6 = at(t5, 60);
        assert!(m
            .update_at(&[finger(1, 200)], 0, &cfg, t6)
            .unwrap()
            .force
            .is_some());
        // Clean liftoff releases everything.
        assert!(m.update_at(&[], 0, &cfg, at(t6, 60)).unwrap().is_empty());
        assert!(m.force_active().is_none());
        assert!(m.active().is_none());
    }

    #[test]
    fn press_debounce_swallows_fast_repress_then_retries() {
        // Old 50 ms press gate: release at T, re-press at T+20 swallowed
        // (bits reverted, no latch), re-press at T+60 fires.
        let cfg = Config::default();
        let mut m = ClickMachine::new();
        let t0 = Instant::now();
        assert!(m
            .update_at(&[finger(1, 200)], 0, &cfg, at(t0, 0))
            .unwrap()
            .first
            .is_some());
        assert!(m
            .update_at(&[finger(1, 0)], 0, &cfg, at(t0, 100))
            .unwrap()
            .is_empty());
        assert!(m.active().is_none());
        // 20 ms after release: swallowed, latch stays idle, bits reverted.
        let out = m
            .update_at(&[finger(1, 200)], 0, &cfg, at(t0, 120))
            .unwrap();
        assert!(out.is_empty());
        assert!(m.active().is_none());
        assert!(!m.finger_pressed(1));
        // 60 ms after release: fires.
        let out = m
            .update_at(&[finger(1, 200)], 0, &cfg, at(t0, 160))
            .unwrap();
        assert!(out.first.is_some());
    }

    #[test]
    fn release_debounce_holds_quick_tap_then_drops() {
        // Old 30 ms release gate: press at T, pressure drop at T+10 holds
        // the latch; drop at T+40 releases.
        let cfg = Config::default();
        let mut m = ClickMachine::new();
        let t0 = Instant::now();
        assert!(m
            .update_at(&[finger(1, 200)], 0, &cfg, at(t0, 0))
            .unwrap()
            .first
            .is_some());
        assert!(m
            .update_at(&[finger(1, 10)], 0, &cfg, at(t0, 10))
            .unwrap()
            .is_empty());
        assert!(m.active().is_some(), "quick release must hold the latch");
        assert!(m
            .update_at(&[finger(1, 10)], 0, &cfg, at(t0, 40))
            .unwrap()
            .is_empty());
        assert!(m.active().is_none());
    }

    #[test]
    fn force_held_release_holds_release_debounce() {
        // BT framing: a release inside 30 ms of the press edge holds the
        // latch even while force is latched, so a single noisy sub-release
        // frame rides out instead of re-pressing as a phantom second click.
        // (Old released ForcePressed immediately with no 30 ms hold.)
        let cfg = Config {
            click: crate::config::ClickConfig {
                sensitivity: 64,
                margin: 5,
                ..Config::default().click
            },
            force: crate::config::ForceConfig {
                force_offset: 20,
                force_1: "forward".into(),
                ..Config::default().force
            },
            ..Config::default()
        };
        let mut m = ClickMachine::new();
        let t0 = Instant::now();
        assert!(m
            .update_at(&[finger(1, 70)], 0, &cfg, at(t0, 0))
            .unwrap()
            .first
            .is_some());
        assert!(m
            .update_at(&[finger(1, 100)], 0, &cfg, at(t0, 10))
            .unwrap()
            .force
            .is_some());
        // Full liftoff 20 ms after the press edge: held, not dropped.
        assert!(m.update_at(&[], 0, &cfg, at(t0, 20)).unwrap().is_empty());
        assert!(
            m.active().is_some(),
            "force-held release inside the window must hold the latch"
        );
        assert!(m.force_active().is_some());
        // Past the window it drops.
        assert!(m.update_at(&[], 0, &cfg, at(t0, 60)).unwrap().is_empty());
        assert!(m.active().is_none());
        assert!(m.force_active().is_none());
    }

    #[test]
    fn force_release_floors_above_first_release() {
        // Old `release + 1` floor: force release is always strictly above
        // the first release, so one noisy byte in the margin band can never
        // invert the drop order — even when the raw subtraction collides.
        let cfg = Config {
            click: crate::config::ClickConfig {
                sensitivity: 30,
                margin: 5,
                ..Config::default().click
            },
            force: crate::config::ForceConfig {
                force_offset: 1,
                ..Config::default().force
            },
            ..Config::default()
        };
        let release = release_threshold(&cfg);
        let force_release = ClickMachine::force_release_threshold(&cfg).unwrap();
        assert_eq!(release, 25);
        assert_eq!(ClickMachine::force_threshold(&cfg), Some(31));
        assert_eq!(force_release, 26);
        assert!(force_release > u16::from(release));
        // Extreme: raw subtraction saturates to 0, floor still holds.
        let extreme = Config {
            click: crate::config::ClickConfig {
                sensitivity: 1,
                margin: 255,
                ..Config::default().click
            },
            force: crate::config::ForceConfig {
                force_offset: 1,
                ..Config::default().force
            },
            ..Config::default()
        };
        assert_eq!(release_threshold(&extreme), 1);
        assert_eq!(
            ClickMachine::force_release_threshold(&extreme),
            Some(u16::from(release_threshold(&extreme)) + 1)
        );
    }

    #[test]
    fn bt_single_frame_dip_with_force_latched_holds() {
        // BT cadence: press at T, staged force at T+9ms, one noisy
        // sub-release frame at T+18ms (pressure below BOTH releases),
        // deep again at T+27ms. The dip frame must hold both latches —
        // no release, no re-press — and the hold must still drop cleanly
        // past the window.
        let cfg = Config {
            click: crate::config::ClickConfig {
                sensitivity: 64,
                margin: 5,
                ..Config::default().click
            },
            force: crate::config::ForceConfig {
                force_offset: 20,
                force_1: "forward".into(),
                ..Config::default().force
            },
            ..Config::default()
        };
        // release 59, force press 84, force release 79.
        assert_eq!(release_threshold(&cfg), 59);
        assert_eq!(ClickMachine::force_release_threshold(&cfg), Some(79));
        let mut m = ClickMachine::new();
        let t0 = Instant::now();
        assert!(m
            .update_at(&[finger(1, 70)], 0, &cfg, at(t0, 0))
            .unwrap()
            .first
            .is_some());
        assert!(m
            .update_at(&[finger(1, 100)], 0, &cfg, at(t0, 9))
            .unwrap()
            .force
            .is_some());
        // Single noisy dip below both releases, inside the window: holds.
        assert!(m
            .update_at(&[finger(1, 10)], 0, &cfg, at(t0, 18))
            .unwrap()
            .is_empty());
        assert!(m.active().is_some(), "dip must not release first");
        assert!(m.force_active().is_some(), "dip must not release force");
        // Deep again keeps the hold; past the window a dip drops.
        assert!(m
            .update_at(&[finger(1, 100)], 0, &cfg, at(t0, 27))
            .unwrap()
            .is_empty());
        assert!(m.force_active().is_some());
        assert!(m
            .update_at(&[finger(1, 10)], 0, &cfg, at(t0, 200))
            .unwrap()
            .is_empty());
        assert!(m.active().is_none());
        assert!(m.force_active().is_none());
    }

    #[test]
    fn force_explicit_zero_haptic_stays_silent() {
        // Explicit `force_haptic = Some(0)` is silent (no fallback buzz):
        // the force edge carries 0 and the proxy owes no release up-pulse.
        let cfg = Config {
            click: crate::config::ClickConfig {
                sensitivity: 64,
                margin: 5,
                ..Config::default().click
            },
            haptics: crate::config::HapticsConfig {
                haptic: 5,
                ..Config::default().haptics
            },
            force: crate::config::ForceConfig {
                force_offset: 20,
                force_1: "forward".into(),
                ..Config::default().force
            },
            ..Config::default()
        };
        let mut silent = cfg;
        silent.haptics.force_haptic = Some(0);
        let mut m = ClickMachine::new();
        m.update(&[finger(1, 70)], 0, &silent).unwrap();
        let force = m
            .update(&[finger(1, 100)], 0, &silent)
            .unwrap()
            .force
            .unwrap();
        assert!(force.is_force());
        assert_eq!(force.haptic, 0);
        assert!(!should_emit_haptic(force.haptic));
    }

    #[test]
    fn timeless_update_ignores_debounce_clocks() {
        // The timeless core never gates: rapid press/release via update()
        // behaves exactly as before (existing hysteresis tests rely on it).
        let cfg = Config::default();
        let mut m = ClickMachine::new();
        let t0 = Instant::now();
        assert!(m
            .update_at(&[finger(1, 200)], 0, &cfg, t0)
            .unwrap()
            .first
            .is_some());
        // Timeless release drops immediately even inside the window.
        assert!(m.update(&[finger(1, 10)], 0, &cfg).unwrap().is_empty());
        assert!(m.active().is_none());
        // Timeless press fires immediately even inside the window.
        assert!(m
            .update(&[finger(1, 200)], 0, &cfg)
            .unwrap()
            .first
            .is_some());
    }

    #[test]
    fn touch_floor_drives_presence_below_click_threshold() {
        // contact=false but pressure 20 (> 10): present for slots and
        // finger-count, still below the click threshold (no latch).
        let cfg = Config::default();
        let hover = FingerContact {
            contact: false,
            ..finger(1, 20)
        };
        assert!(touch_present(&hover));
        let mut m = ClickMachine::new();
        assert!(m.update(&[hover], 0, &cfg).unwrap().is_empty());
        assert!(m.active().is_none());
        // contact=false but pressure past sensitivity: old max_pressure
        // parity — the click still latches.
        let deep = FingerContact {
            contact: false,
            ..finger(1, 200)
        };
        let ev = m.update(&[deep], 0, &cfg).unwrap().first.unwrap();
        assert_eq!(ev.finger_count, 1);
    }

    #[test]
    fn absent_finger_does_not_hold_latch() {
        // Old-service parity: release follows the CURRENT frame's max
        // pressure, so a finger that lifted (absent from the frame) must
        // not hold the latch while the remaining finger moves lightly.
        // Stale-bit hold = BTN stuck down across motion = ghostty drag.
        let cfg = Config {
            click: crate::config::ClickConfig {
                click_2: "right".into(),
                ..Config::default().click
            },
            ..Config::default()
        };
        let mut m = ClickMachine::new();
        let ev = m
            .update(&[finger(1, 200), finger(2, 200)], 0, &cfg)
            .unwrap()
            .first
            .unwrap();
        assert_eq!(ev.finger_count, 2);
        // Finger 2 lifts (omitted, as the device reports it); finger 1
        // stays, light and moving (pressure 10 <= release 59).
        assert!(m.update(&[finger(1, 10)], 0, &cfg).unwrap().is_empty());
        assert!(
            m.active().is_none(),
            "lifted finger holds stale latch (old: max_pressure 10 < 59 releases)"
        );
    }

    #[test]
    fn force_parse_error_does_not_swallow_first_edge() {
        let bad = Config {
            click: crate::config::ClickConfig {
                sensitivity: 64,
                margin: 5,
                ..Config::default().click
            },
            force: crate::config::ForceConfig {
                force_offset: 20,
                force_1: "bogus-key".into(),
                ..Config::default().force
            },
            ..Config::default()
        };
        let mut m = ClickMachine::new();
        assert!(m.update(&[finger(1, 250)], 0, &bad).is_err());
        // Neither level latched: the good first edge is retried, not lost.
        assert!(m.active().is_none());
        assert!(m.force_active().is_none());
        let mut good = bad;
        good.force.force_1 = "forward".into();
        // Staged retry: frame one latches first only, frame two force.
        let out = m.update(&[finger(1, 250)], 0, &good).unwrap();
        assert!(out.first.is_some() && out.force.is_none());
        let out = m.update(&[finger(1, 250)], 0, &good).unwrap();
        assert!(out.first.is_none() && out.force.is_some());
    }

    fn light(id: u8, pressure: u8) -> FingerContact {
        finger(id, pressure)
    }

    #[test]
    fn slide_default_none_never_latches() {
        // Default slide_N = none: light touches move the cursor (slots)
        // with zero latch state — current behavior exactly.
        let cfg = Config::default();
        let mut m = ClickMachine::new();
        let out = m.update(&[light(1, 20)], 0, &cfg).unwrap();
        assert!(out.is_empty());
        assert!(m.slide_active().is_none());
        let out = m.update(&[light(1, 20), light(2, 20)], 0, &cfg).unwrap();
        assert!(out.is_empty());
        assert!(m.slide_active().is_none());
    }

    #[test]
    fn slide_fires_holds_releases() {
        let cfg = Config {
            slide: crate::config::SlideConfig {
                slide_1: "left".into(),
                ..Config::default().slide
            },
            ..Config::default()
        };
        let mut m = ClickMachine::new();
        let out = m.update(&[light(1, 20)], 0, &cfg).unwrap();
        assert!(out.first.is_none() && out.force.is_none());
        let sev = out.slide.unwrap();
        assert!(sev.is_slide());
        assert_eq!(sev.finger_count, 1);
        assert_eq!(sev.haptic, cfg.haptics.haptic);
        // Steady slide: holds, no re-fire.
        assert!(m.update(&[light(1, 25)], 0, &cfg).unwrap().is_empty());
        assert!(m.slide_active().is_some());
        // Liftoff releases.
        assert!(m.update(&[], 0, &cfg).unwrap().is_empty());
        assert!(m.slide_active().is_none());
    }

    #[test]
    fn slide_entry_needs_below_release_band_is_dead() {
        // sensitivity 64 / margin 5: release 59, press 64.
        let cfg = Config {
            click: crate::config::ClickConfig {
                sensitivity: 64,
                margin: 5,
                ..Config::default().click
            },
            slide: crate::config::SlideConfig {
                slide_1: "left".into(),
                ..Config::default().slide
            },
            ..Config::default()
        };
        let mut m = ClickMachine::new();
        // Hysteresis band (62): neither slide nor press.
        assert!(m.update(&[light(1, 62)], 0, &cfg).unwrap().is_empty());
        assert!(m.slide_active().is_none());
        assert!(m.active().is_none());
        // At release (59): slide fires.
        assert!(m.update(&[light(1, 59)], 0, &cfg).unwrap().slide.is_some());
        // Press edge hands off: click fires, slide drops.
        let mut m = ClickMachine::new();
        m.update(&[light(1, 20)], 0, &cfg).unwrap();
        assert!(m.slide_active().is_some());
        let out = m.update(&[light(1, 200)], 0, &cfg).unwrap();
        assert!(out.first.is_some());
        assert!(out.slide.is_none());
        assert!(m.slide_active().is_none());
        assert!(m.active().is_some());
    }

    #[test]
    fn slide_count_change_reselects() {
        let cfg = Config {
            slide: crate::config::SlideConfig {
                slide_1: "left".into(),
                slide_2: "right".into(),
                ..Config::default().slide
            },
            ..Config::default()
        };
        let mut m = ClickMachine::new();
        assert!(m.update(&[light(1, 20)], 0, &cfg).unwrap().slide.is_some());
        // Second finger down light: re-select fires slide_2.
        let out = m.update(&[light(1, 20), light(2, 20)], 0, &cfg).unwrap();
        let sev = out.slide.unwrap();
        assert_eq!(sev.finger_count, 2);
        assert_eq!(sev.action.kind, ActionKind::Keys(vec!["right".to_string()]));
        // Re-select onto an unmapped count releases silently and remembers
        // the count: later same-count frames hold without re-parsing.
        let cfg = Config {
            slide: crate::config::SlideConfig {
                slide_1: "left".into(),
                ..Config::default().slide
            },
            ..Config::default()
        };
        let mut m = ClickMachine::new();
        m.update(&[light(1, 20)], 0, &cfg).unwrap();
        let out = m.update(&[light(1, 20), light(2, 20)], 0, &cfg).unwrap();
        assert!(out.is_empty());
        assert!(m.slide_active().is_none());
        let out = m.update(&[light(1, 20), light(2, 20)], 0, &cfg).unwrap();
        assert!(out.is_empty(), "remembered unmapped count never re-fires");
        assert!(m.slide_active().is_none());
    }

    #[test]
    fn slide_reselect_skips_band_predicate() {
        // sensitivity 64 / margin 5: band is 60..=63. A held slide whose
        // new finger lands in the band re-selects (no stale action); the
        // band still blocks *initial* entry (dead zone, no press either).
        let cfg = Config {
            click: crate::config::ClickConfig {
                sensitivity: 64,
                margin: 5,
                ..Config::default().click
            },
            slide: crate::config::SlideConfig {
                slide_1: "left".into(),
                slide_2: "right".into(),
                ..Config::default().slide
            },
            ..Config::default()
        };
        let mut m = ClickMachine::new();
        m.update(&[light(1, 20)], 0, &cfg).unwrap();
        let out = m.update(&[light(1, 20), light(2, 62)], 0, &cfg).unwrap();
        let sev = out
            .slide
            .expect("band finger must re-select, not hold stale");
        assert_eq!(sev.finger_count, 2);
        // Fresh entry with a band finger: neither slide nor press.
        let mut m = ClickMachine::new();
        assert!(m.update(&[light(1, 62)], 0, &cfg).unwrap().is_empty());
        assert!(m.slide_active().is_none());
        assert!(m.active().is_none());
    }

    #[test]
    fn slide_none_holds_until_press_then_fires_next_frame() {
        // Click releases under still-touching light fingers: the release
        // frame drops the latch, the NEXT light frame selects slide.
        let cfg = Config {
            slide: crate::config::SlideConfig {
                slide_1: "left".into(),
                ..Config::default().slide
            },
            ..Config::default()
        };
        let mut m = ClickMachine::new();
        m.update(&[finger(1, 200)], 0, &cfg).unwrap();
        let out = m.update(&[light(1, 20)], 0, &cfg).unwrap();
        assert!(m.active().is_none());
        assert!(out.slide.is_none(), "slide arms on the following frame");
        let out = m.update(&[light(1, 20)], 0, &cfg).unwrap();
        assert!(out.slide.is_some());
    }

    #[test]
    fn slide_parse_error_leaves_state_untouched() {
        let bad = Config {
            slide: crate::config::SlideConfig {
                slide_1: "bogus-key".into(),
                ..Config::default().slide
            },
            ..Config::default()
        };
        let mut m = ClickMachine::new();
        assert!(m.update(&[light(1, 20)], 0, &bad).is_err());
        assert!(m.slide_active().is_none());
        let out = m.update(&[light(1, 20)], 0, &Config::default()).unwrap();
        assert!(out.is_empty(), "slide none latches nothing on retry");
    }

    #[test]
    fn slide_empty_is_haptic_only() {
        let cfg = Config {
            haptics: crate::config::HapticsConfig {
                haptic: 7,
                ..Config::default().haptics
            },
            slide: crate::config::SlideConfig {
                slide_1: "empty".into(),
                ..Config::default().slide
            },
            ..Config::default()
        };
        let mut m = ClickMachine::new();
        let sev = m.update(&[light(1, 20)], 0, &cfg).unwrap().slide.unwrap();
        assert!(sev.is_empty());
        assert!(should_emit_haptic(sev.haptic));
    }

    #[test]
    fn slide_primary_fallback() {
        // A lone slide edge is what reporters see; a press edge wins.
        let cfg = Config {
            slide: crate::config::SlideConfig {
                slide_1: "left".into(),
                ..Config::default().slide
            },
            ..Config::default()
        };
        let mut m = ClickMachine::new();
        let out = m.update(&[light(1, 20)], 0, &cfg).unwrap();
        assert!(out.primary().unwrap().is_slide());
    }

    #[test]
    fn spoof_actions_follow_spoof_switches_action_lookup() {
        let mut click = std::collections::BTreeMap::new();
        click.insert(2u8, 3u16);
        let base = Config {
            spoof: crate::config::SpoofConfig {
                click,
                ..Default::default()
            },
            click: crate::config::ClickConfig {
                click_2: "right".into(),
                click_3: "middle".into(),
                ..Config::default().click
            },
            ..Config::default()
        };
        // Default: selection uses the real count (2 → right), even though
        // the wire reports 3.
        let mut m = ClickMachine::new();
        let ev = m
            .update(&[finger(1, 200), finger(2, 200)], 0, &base)
            .unwrap()
            .first
            .unwrap();
        assert_eq!(ev.finger_count, 2);
        assert_eq!(ev.action.kind, ActionKind::Keys(vec!["right".to_string()]));
        // Opt-in: selection uses the spoofed count (3 → middle).
        let mut cfg = base.clone();
        cfg.spoof.actions_follow_spoof = true;
        let mut m = ClickMachine::new();
        let ev = m
            .update(&[finger(1, 200), finger(2, 200)], 0, &cfg)
            .unwrap()
            .first
            .unwrap();
        assert_eq!(ev.finger_count, 3);
        assert_eq!(ev.action.kind, ActionKind::Keys(vec!["middle".to_string()]));
    }

    #[test]
    fn spoof_actions_follow_spoof_slide_uses_virtual_count() {
        let mut slide = std::collections::BTreeMap::new();
        slide.insert(1u8, 3u16);
        let cfg = Config {
            spoof: crate::config::SpoofConfig {
                slide,
                actions_follow_spoof: true,
                ..Default::default()
            },
            slide: crate::config::SlideConfig {
                slide_1: "left".into(),
                slide_3: "middle".into(),
                ..Config::default().slide
            },
            ..Config::default()
        };
        let mut m = ClickMachine::new();
        // One real finger spoofs to 3: slide_3 fires, reported count 3.
        let sev = m.update(&[light(1, 20)], 0, &cfg).unwrap().slide.unwrap();
        assert_eq!(sev.finger_count, 3);
        assert_eq!(
            sev.action.kind,
            ActionKind::Keys(vec!["middle".to_string()])
        );
        // …and the hold sticks on the real count (no per-frame re-fire).
        assert!(m.update(&[light(1, 20)], 0, &cfg).unwrap().is_empty());
        assert!(m.slide_active().is_some());
    }

    #[test]
    fn spoof_contacts_identity_on_equal_count() {
        let real = vec![finger(7, 200), finger(3, 200)];
        let out = spoof_contacts(&real, 2, &PadGeometry::APPLE);
        assert_eq!(out, real, "equal counts preserve ids/positions");
    }

    #[test]
    fn spoof_contacts_empty_and_zero() {
        assert!(spoof_contacts(&[], 3, &PadGeometry::APPLE).is_empty());
        assert!(spoof_contacts(&[finger(1, 200)], 0, &PadGeometry::APPLE).is_empty());
    }

    #[test]
    fn spoof_contacts_pair_splits_on_centroid() {
        let mut a = finger(1, 200);
        a.x = 1000;
        a.y = 500;
        let out = spoof_contacts(&[a], 2, &PadGeometry::APPLE);
        assert_eq!(out.len(), 2);
        let cx = (out[0].x as i64 + out[1].x as i64) / 2;
        let cy = (out[0].y as i64 + out[1].y as i64) / 2;
        assert_eq!((cx, cy), (1000, 500));
        assert_eq!(out[1].x - out[0].x, 2 * SPOOF_PAIR_DX);
        assert_eq!(out[0].y, out[1].y);
        assert!(out.iter().all(|f| f.contact));
        assert_eq!(out[0].id, SPOOF_ID_BASE);
        assert_eq!(out[1].id, SPOOF_ID_BASE + 1);
    }

    #[test]
    fn spoof_contacts_ring_centroid_and_spacing() {
        let mut a = finger(1, 200);
        a.x = 0;
        a.y = 0;
        for want in [3u8, 4, 5] {
            let out = spoof_contacts(&[a], want, &PadGeometry::APPLE);
            assert_eq!(out.len(), want as usize);
            let cx = out.iter().map(|f| i64::from(f.x)).sum::<i64>() / want as i64;
            let cy = out.iter().map(|f| i64::from(f.y)).sum::<i64>() / want as i64;
            // Even ring around the centroid: mean ≈ center (±1 rounding).
            assert!(
                (cx, cy).0.abs() <= 1 && (cy).abs() <= 1,
                "want {want}: ({cx},{cy})"
            );
            for f in &out {
                let dx = f.x as i64;
                let dy = f.y as i64;
                let r = ((dx * dx + dy * dy) as f64).sqrt().round() as i64;
                assert_eq!(r, i64::from(SPOOF_RING_RADIUS), "want {want}");
            }
        }
        // Single: exactly the centroid.
        let out = spoof_contacts(&[a], 1, &PadGeometry::APPLE);
        assert_eq!((out[0].x, out[0].y), (0, 0));
    }

    #[test]
    fn spoof_contacts_clamp_to_axes() {
        let mut a = finger(1, 200);
        let pad = PadGeometry::APPLE;
        a.x = pad.x.max;
        a.y = pad.y.max;
        let out = spoof_contacts(&[a], 3, &PadGeometry::APPLE);
        for f in &out {
            assert!((pad.x.min..=pad.x.max).contains(&f.x));
            assert!((pad.y.min..=pad.y.max).contains(&f.y));
        }
    }

    /// Clicks and force clicks started when three fingers with these pressures,
    /// 10 ms apart, press one Magic Trackpad with the default settings and
    /// `force_offset`.
    fn started_from(pressures: &[[u8; 3]], force_offset: u16) -> (usize, usize) {
        let mut cfg = Config::default();
        cfg.force.force_offset = force_offset;
        let mut machine = ClickMachine::new();
        let t0 = Instant::now();
        let mut started = (0, 0);
        for (i, p) in pressures.iter().enumerate() {
            // 0 is a finger that is not there.
            let there = (1..).zip(p).filter(|(_, p)| **p > 0);
            let fingers: Vec<_> = there.map(|(id, p)| finger(id, *p)).collect();
            let now = t0 + Duration::from_millis(10 * i as u64);
            let out = machine.update_at(&fingers, 0, &cfg, now).unwrap();
            started.0 += usize::from(out.first.is_some());
            started.1 += usize::from(out.force.is_some());
        }
        started
    }

    fn clicks_from(pressures: &[[u8; 3]]) -> usize {
        started_from(pressures, 0).0
    }

    #[test]
    fn pressure_moving_between_fingers_is_one_force_click() {
        // Recorded: one press that was three force clicks.
        #[rustfmt::skip]
        let press = [
            [32, 14, 4], [60, 27, 1], [112, 42, 8], [159, 69, 16], [163, 72, 17], [160, 81, 20],
            [142, 120, 11], [139, 137, 10], [142, 137, 12], [159, 123, 18], [162, 115, 22],
            [160, 126, 22], [149, 152, 8], [149, 158, 7], [151, 158, 13], [173, 136, 21],
            [190, 86, 27], [161, 71, 25],
        ];
        let end = [[143, 56, 24], [107, 26, 27], [26, 3, 3], [6, 1, 1]];
        assert_eq!(started_from(&[&press[..], &end].concat(), 130), (1, 1));
        // Easing off and pressing harder again is a second one, as before.
        let eased = [[120, 60, 20]; 3];
        let twice = [&press[..], &eased, &press[3..], &end].concat();
        assert_eq!(started_from(&twice, 130), (1, 2));
        // The other fingers cannot hold it once they press less together.
        let (hard, less) = ([170, 5, 5], [150, 20, 5]);
        let one = [&[[40, 5, 5], hard][..], &[less; 5], &[hard, [6, 1, 1]]].concat();
        assert_eq!(started_from(&one, 130), (1, 2));
        // The finger that began it lifts, and the others take over.
        let taken = [
            &[[40; 3], [160, 40, 40]][..],
            &[[0, 120, 120]; 5],
            &[[0, 160, 120]],
        ];
        assert_eq!(started_from(&taken.concat(), 130), (1, 1));
        // A finger that landed after the click force clicks by itself.
        let late = [
            &[[45, 45, 0], [45, 45, 170]][..],
            &[[45, 45, 60]; 5],
            &[[45, 45, 170]],
        ];
        assert_eq!(started_from(&late.concat(), 130), (1, 2));
    }

    /// What starts, and at which report, when one finger presses like this with
    /// 10 ms between reports.
    fn starts(cfg: &Config, pressures: &[u8]) -> Vec<(usize, ClickLevel)> {
        let mut machine = ClickMachine::new();
        let t0 = Instant::now();
        let mut starts = vec![];
        for (i, &pressure) in pressures.iter().enumerate() {
            let now = t0 + Duration::from_millis(10 * i as u64);
            let fingers = [finger(1, pressure)];
            let out = machine.update_at(&fingers, 0, cfg, now).unwrap();
            starts.extend(out.first.into_iter().chain(out.force).map(|e| (i, e.level)));
        }
        starts
    }

    #[test]
    fn a_quick_press_can_go_straight_to_the_force_click() {
        use ClickLevel::{First, Force};
        let mut cfg = Config::default();
        cfg.force.force_offset = 130;
        cfg.force.force_1 = "back".into();
        let quick = [12, 16, 32, 60, 110, 165, 200, 100, 60, 28, 32, 20, 5];
        assert_eq!(starts(&cfg, &quick), [(2, First), (5, Force)], "off");
        cfg.force.direct_rise = 10;
        // The click does not come back while it ends either.
        // And it need not go as deep.
        assert_eq!(starts(&cfg, &quick), [(4, Force)]);
        let less = [12, 16, 32, 55, 82, 90, 90, 90, 74, 40, 20, 5];
        assert_eq!(starts(&cfg, &less), [(4, Force)]);
        // The next press is a new one, and this one rises evenly.
        let even = [5, 14, 23, 32, 41, 90, 165, 200, 20];
        let both = [&quick[..], &[5; 5], &even].concat();
        assert_eq!(starts(&cfg, &both), [(4, Force), (21, First), (24, Force)]);
        // The second click of two comes at once, however quick.
        let second = [&[20, 25, 31, 34, 20, 5, 5, 5][..], &quick].concat();
        assert_eq!(
            starts(&cfg, &second),
            [(2, First), (10, First), (13, Force)]
        );
        let third = [&second[..9], &[5; 40], &quick].concat();
        assert_eq!(starts(&cfg, &third), [(2, First), (53, Force)]);
        // Two of them without letting go.
        let twice = [&quick[..7], &[60; 5], &quick[4..]].concat();
        assert_eq!(starts(&cfg, &twice), [(4, Force), (12, Force)]);
        // All at once.
        assert_eq!(starts(&cfg, &[0, 0, 200, 200, 200, 5]), [(3, Force)]);

        // It slows down, or it is only a tap.
        let light = [&[12, 16, 32, 40][..], &[42; 6], &[5]].concat();
        assert_eq!(starts(&cfg, &light), [(3, First)]);
        assert_eq!(starts(&cfg, &[12, 16, 32, 20, 5, 5]), [(3, First)]);
        // Recorded over Bluetooth, a click and a force click. The finger presses
        // on as it does not feel the click yet, but no longer faster.
        let click = [12, 13, 16, 22, 31, 42, 52, 59, 63, 64, 62, 62, 40, 5];
        assert_eq!(starts(&cfg, &click), [(6, First)]);
        let force = [14, 15, 18, 23, 31, 44, 63, 89, 122, 133, 60, 5];
        assert_eq!(starts(&cfg, &force), [(7, Force)]);
        // It takes too long.
        cfg.force.direct_offset = 130;
        let steady: Vec<u8> = (0..16).map(|i| 30 + 7 * i).collect();
        let steady = [&[21, 22, 23][..], &steady, &[5]].concat();
        assert_eq!(starts(&cfg, &steady), [(15, First)]);

        // Nothing to wait for.
        cfg.force.force_1 = "none".into();
        assert_eq!(starts(&cfg, &light), [(2, First)]);
    }

    #[test]
    fn a_direct_force_click_with_several_fingers_keeps_its_action() {
        let mut cfg = Config::default();
        cfg.force.force_offset = 130;
        cfg.force.direct_offset = 20;
        cfg.force.direct_rise = 10;
        let run = |cfg: &Config, press: &[[u8; 3]]| {
            let mut machine = ClickMachine::new();
            let t0 = Instant::now();
            let mut starts = vec![];
            for (i, p) in press.iter().enumerate() {
                let there = (1..).zip(p).filter(|(_, p)| **p > 0);
                let fingers: Vec<_> = there.map(|(id, p)| finger(id, *p)).collect();
                let now = t0 + Duration::from_millis(10 * i as u64);
                let out = machine.update_at(&fingers, 0, cfg, now).unwrap();
                let all = out.first.into_iter().chain(out.force);
                starts.extend(all.map(|e| (i, e.level, e.finger_count)));
            }
            (starts, machine.force_active().is_some())
        };
        // The pressure moves between the fingers: still the same force click.
        cfg.force.force_3 = "back".into();
        let begin = [[12, 11, 11], [16, 11, 11], [35, 11, 11], [50, 11, 11]];
        let moved = [&begin[..], &[[24, 24, 24]; 8]].concat();
        let force = vec![(3, ClickLevel::Force, 3)];
        assert_eq!(run(&cfg, &moved), (force.clone(), true));
        let lifted = [&moved[..], &[[4, 4, 4]; 5]].concat();
        assert_eq!(run(&cfg, &lifted), (force, false));
        // Another finger lands and that many have no force action: a click.
        cfg.force.force_1 = "back".into();
        let lands = [[12, 0, 0], [16, 0, 0], [35, 0, 0], [52, 11, 0], [60, 12, 0]];
        let click = vec![(3, ClickLevel::First, 1)];
        assert_eq!(run(&cfg, &lands), (click, false));
    }

    #[test]
    fn a_direct_force_click_works_at_low_polling_rates() {
        let mut cfg = Config::default();
        cfg.force.force_offset = 130;
        cfg.force.force_1 = "back".into();
        cfg.force.direct_rise = 15;
        // 100, 50 and 25 Hz: the same press seen less often.
        let presses: [(u64, &[u8]); 3] = [
            (10, &[14, 16, 20, 32, 48, 80, 100]),
            (20, &[12, 16, 20, 32, 48, 80, 100]),
            (40, &[8, 10, 14, 45, 90, 120]),
        ];
        for (ms, press) in presses {
            let mut machine = ClickMachine::new();
            let t0 = Instant::now();
            let mut first = None;
            for (i, &pressure) in press.iter().enumerate() {
                let now = t0 + Duration::from_millis(ms * i as u64);
                let fingers = [finger(1, pressure)];
                let out = machine.update_at(&fingers, 0, &cfg, now).unwrap();
                first = first.or(out.first.or(out.force).map(|e| e.level));
            }
            assert_eq!(first, Some(ClickLevel::Force), "{ms} ms");
        }
    }

    #[test]
    fn two_reports_together_do_not_end_a_direct_force_click() {
        let mut cfg = Config::default();
        cfg.force.force_offset = 130;
        cfg.force.force_1 = "back".into();
        cfg.force.direct_rise = 10;
        let mut machine = ClickMachine::new();
        let t0 = Instant::now();
        let mut starts = vec![];
        // One comes late, just before the next.
        let late = [
            (0, 13),
            (11, 16),
            (22, 20),
            (33, 31),
            (54, 44),
            (55, 60),
            (66, 82),
        ];
        for (ms, pressure) in late {
            let now = t0 + Duration::from_millis(ms);
            let fingers = [finger(1, pressure)];
            let out = machine.update_at(&fingers, 0, &cfg, now).unwrap();
            starts.extend(
                out.first
                    .into_iter()
                    .chain(out.force)
                    .map(|e| (ms, e.level)),
            );
        }
        assert_eq!(starts, [(66, ClickLevel::Force)]);
    }

    #[test]
    fn a_finger_that_lands_is_not_a_quick_press() {
        let mut cfg = Config::default();
        cfg.force.force_offset = 130;
        cfg.force.force_2 = "back".into();
        cfg.force.direct_rise = 10;
        let mut machine = ClickMachine::new();
        let t0 = Instant::now();
        for (i, (one, two)) in [(26, 0), (28, 0), (31, 20)].into_iter().enumerate() {
            let fingers = [finger(1, one), finger(2, two)];
            let now = t0 + Duration::from_millis(10 * i as u64);
            let out = machine.update_at(&fingers, 0, &cfg, now).unwrap();
            assert_eq!(out.first.is_some(), i == 2);
        }
    }

    #[test]
    fn a_direct_force_click_moves_between_fingers_too() {
        let mut cfg = Config::default();
        cfg.force.force_offset = 130;
        cfg.force.force_3 = "back".into();
        cfg.force.direct_rise = 10;
        #[rustfmt::skip]
        let press = [
            [12, 5, 5], [16, 9, 8], [36, 20, 11], [80, 40, 15], [163, 72, 17], [142, 120, 11],
            [139, 137, 10], [142, 137, 12], [140, 140, 12], [141, 142, 12], [173, 136, 21],
            [20, 9, 5],
        ];
        let mut machine = ClickMachine::new();
        let t0 = Instant::now();
        let mut started = vec![];
        for (i, p) in press.iter().enumerate() {
            let fingers = [finger(1, p[0]), finger(2, p[1]), finger(3, p[2])];
            let now = t0 + Duration::from_millis(10 * i as u64);
            let out = machine.update_at(&fingers, 0, &cfg, now).unwrap();
            assert!(out.first.is_none());
            started.extend(out.force.map(|e| (i, e.finger_count)));
        }
        assert_eq!(started, [(3, 3)]);
    }

    #[test]
    fn pressure_moving_between_fingers_is_one_click() {
        // Recorded: two clicks that came out double, as another finger took over.
        #[rustfmt::skip]
        let first = [
            [30, 17, 16], [27, 20, 17], [24, 24, 17], [23, 27, 17], [22, 30, 18], [22, 32, 20],
            [22, 32, 21], [23, 32, 23], [24, 33, 24], [25, 34, 25], [27, 34, 27], [5, 5, 5],
        ];
        #[rustfmt::skip]
        let second = [
            [11, 11, 30], [12, 12, 29], [15, 14, 24], [18, 14, 25], [21, 14, 25], [24, 15, 25],
            [26, 16, 26], [29, 16, 24], [30, 17, 28], [28, 18, 37], [26, 23, 41], [5, 5, 5],
        ];
        assert_eq!(clicks_from(&first), 1);
        assert_eq!(clicks_from(&second), 1);
        // The other finger never reaches the click pressure itself, and they
        // press a bit less together.
        let weaker = [
            [30, 20, 5],
            [30, 22, 5],
            [31, 24, 5],
            [27, 27, 5],
            [24, 28, 1],
        ];
        let back = [[24, 28, 1], [31, 24, 5], [5, 5, 5]];
        assert_eq!(
            clicks_from(&[&weaker[..], &[[24, 28, 1]; 6], &back[..]].concat()),
            1
        );
        // Two clicks on purpose: together they press less in between.
        let again = [
            [30, 0, 21],
            [32, 0, 29],
            [30, 0, 25],
            [28, 0, 20],
            [18, 0, 13],
        ];
        let twice = [&again[..], &[[9, 0, 7]; 6], &again[..]].concat();
        assert_eq!(clicks_from(&twice), 2);
        // Fingers at rest do not hold it, even if they press more together.
        let rest = [&[[31, 1, 1]; 5][..], &[[20, 20, 20]; 6], &[[31, 1, 1]; 5]].concat();
        assert_eq!(clicks_from(&rest), 2);
    }
}
