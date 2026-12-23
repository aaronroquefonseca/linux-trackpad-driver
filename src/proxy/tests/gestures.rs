//! Five-finger gestures from report to wire: no host devices required.
use super::*;

const TAP: u16 = 183; // KEY_F13
const PINCH_IN: u16 = 184; // KEY_F14
const PINCH_OUT: u16 = 185; // KEY_F15
const SUPER: u16 = 125;

fn gesture_cfg() -> Config {
    let mut cfg = Config::default();
    cfg.gesture.tap_5 = "f13".into();
    cfg.gesture.pinch_in_5 = "f14".into();
    cfg.gesture.pinch_out_5 = "f15".into();
    cfg
}

/// Four fingertips and a thumb, on average 32 mm from their center at
/// `scale` 1, shifted by `dx` millimeters.
fn hand(scale: f64, dx: f64) -> Vec<FingerContact> {
    [
        (-26.0, 14.0),
        (-6.0, 14.0),
        (14.0, 14.0),
        (34.0, 14.0),
        (-16.0, -56.0),
    ]
    .iter()
    .zip(1..)
    .map(|(&(x, y), id)| {
        finger(
            id,
            15,
            ((x * scale + dx) * f64::from(POSITION_RES_X)) as i32,
            (y * scale * f64::from(POSITION_RES_Y)) as i32,
        )
    })
    .collect()
}

fn pressed(mut fingers: Vec<FingerContact>, pressure: u8) -> Vec<FingerContact> {
    fingers[1].pressure = pressure;
    fingers
}

struct Rig {
    sinks: TestSinks,
    haptic: Arc<FakeHaptic>,
    px: DualTestProxy,
    cfg: Config,
    t0: std::time::Instant,
}

impl Rig {
    /// Attached, with nothing touching the pad yet.
    fn new(cfg: Config) -> Self {
        cfg.validate().unwrap();
        let sinks = TestSinks::new();
        let haptic = Arc::new(FakeHaptic::new());
        let px = drive_ready_proxy(&sinks, &haptic, vec![]);
        let mut rig = Self {
            sinks,
            haptic,
            px,
            cfg,
            t0: std::time::Instant::now(),
        };
        rig.report(0, vec![]);
        rig
    }

    /// One report `ms` after the start; earlier idle deadlines run first.
    fn report(&mut self, ms: u64, fingers: Vec<FingerContact>) {
        let now = ms_after(self.t0, ms);
        while let Some(due) = self.px.next_deadline().filter(|&due| due < now) {
            self.px.handle_frame_at(&self.cfg, due).unwrap();
        }
        self.px
            .replace_source(ScriptSource::new(vec![Ok(Some(frame(fingers, 0)))]));
        self.px.handle_frame_at(&self.cfg, now).unwrap();
    }

    fn idle(&mut self, ms: u64) {
        self.px
            .handle_frame_at(&self.cfg, ms_after(self.t0, ms))
            .unwrap();
    }

    fn settle(&mut self) {
        while let Some(due) = self.px.next_deadline() {
            self.px.handle_frame_at(&self.cfg, due).unwrap();
        }
    }

    /// Completed presses of the tap, pinch-in and pinch-out keys.
    fn fired(&mut self) -> [usize; 3] {
        self.settle();
        [TAP, PINCH_IN, PINCH_OUT].map(|code| {
            let values = key_values(&self.sinks.extras, code);
            assert_eq!(values, [1, 0].repeat(values.len() / 2), "key {code}");
            values.len() / 2
        })
    }

    fn tool(&self, code: u16) -> Option<i32> {
        key_values(&self.sinks.pointer, code).last().copied()
    }

    fn assert_nothing_touching(&self) {
        assert!(self.px.contact_slots.iter().all(Option::is_none));
        assert_eq!(self.tool(BTN_TOUCH), Some(0));
    }
}

/// Fired counts after one touch sequence and a full liftoff.
fn outcome(cfg: Config, steps: &[(u64, Vec<FingerContact>)]) -> [usize; 3] {
    let mut rig = Rig::new(cfg);
    for (ms, fingers) in steps {
        rig.report(*ms, fingers.clone());
    }
    let fired = rig.fired();
    if steps.last().is_some_and(|(_, fingers)| fingers.is_empty()) {
        rig.assert_nothing_touching();
    }
    fired
}

#[test]
fn staggered_tap_fires_once_silently_and_without_motion() {
    let mut rig = Rig::new(gesture_cfg());
    let five = hand(1.0, 0.0);
    for n in 1..=5 {
        rig.report(100 + n as u64 * 20, five[..n].to_vec());
    }
    let mark = wire_events(&rig.sinks.pointer).len();
    let nudged = hand(1.0, 1.0);
    rig.report(260, nudged.clone());
    assert_eq!(rig.tool(BTN_TOOL_QUINTTAP), Some(1));
    // Lift order differs from landing order.
    rig.report(280, nudged[2..].to_vec());
    rig.report(300, nudged[4..].to_vec());
    let positions = |events: &[(u16, u16, i32)]| {
        events
            .iter()
            .filter(|e| e.1 == ABS_MT_POSITION_X)
            .map(|e| e.2)
            .collect::<std::collections::HashSet<_>>()
    };
    let landed: std::collections::HashSet<i32> = five.iter().map(|f| f.x).collect();
    assert_eq!(
        positions(&wire_events(&rig.sinks.pointer)[mark..]),
        landed,
        "contacts rest where they landed"
    );
    assert!(
        key_downs(&rig.sinks.extras).is_empty(),
        "not before liftoff"
    );
    rig.report(320, vec![]);
    assert_eq!(key_values(&rig.sinks.extras, TAP), vec![1]);
    rig.idle(349);
    assert_eq!(key_values(&rig.sinks.extras, TAP), vec![1]);
    rig.idle(350);
    assert_eq!(rig.fired(), [1, 0, 0]);
    assert_no_haptics(&rig.haptic);
    rig.assert_nothing_touching();
    // The next touch is a new gesture.
    rig.report(500, five);
    rig.report(560, vec![]);
    assert_eq!(rig.fired(), [2, 0, 0]);
}

#[test]
fn pinch_fires_once_and_owns_the_touch_until_liftoff() {
    for (from, to, expected) in [(1.0, 0.5, [0, 1, 0]), (0.5, 1.0, [0, 0, 1])] {
        let mut cfg = gesture_cfg();
        cfg.click.click_5 = "right".into();
        cfg.slide.slide_5 = "alt".into();
        cfg.slide.slide_2 = "alt".into();
        let mut rig = Rig::new(cfg);
        for step in 0..=10 {
            let scale = from + (to - from) * f64::from(step) / 10.0;
            rig.report(100 + step as u64 * 20, hand(scale, 0.0));
        }
        // Reversing, squeezing and leaving fingers behind start nothing else.
        rig.report(400, hand(from, 0.0));
        rig.report(420, pressed(hand(to, 0.0), 200));
        rig.report(1500, hand(to, 20.0)[..2].to_vec());
        rig.report(1520, hand(to, 30.0)[..2].to_vec());
        rig.report(1540, vec![]);
        assert_eq!(rig.fired(), expected);
        let starts = hand(from, 0.0);
        assert!(wire_events(&rig.sinks.pointer)
            .iter()
            .filter(|e| e.1 == ABS_MT_POSITION_X)
            .all(|e| starts.iter().any(|f| f.x == e.2)));
        assert!(!rig.sinks.pointer.has(EV_KEY, BTN_RIGHT, 1));
        assert!(!rig.sinks.extras.has(EV_KEY, 56, 1));
        assert_no_haptics(&rig.haptic);
        rig.assert_nothing_touching();
        // Ordinary input is back.
        rig.report(1700, pressed(hand(1.0, 0.0), 100));
        assert!(rig.sinks.pointer.has(EV_KEY, BTN_RIGHT, 1));
    }
}

#[test]
fn pinch_against_a_resting_thumb_is_not_a_swipe() {
    let start = hand(1.0, 0.0);
    let pull = |t: f64| {
        let mut fingers = start.clone();
        for f in &mut fingers[..4] {
            f.x = (f64::from(f.x) * (1.0 - t / 2.0)) as i32;
            f.y -= (40.0 * t * f64::from(POSITION_RES_Y)) as i32;
        }
        fingers
    };
    let mut steps: Vec<_> = (0..=10)
        .map(|i| (100 + i * 20, pull(i as f64 / 10.0)))
        .collect();
    steps.push((400, vec![]));
    assert_eq!(outcome(gesture_cfg(), &steps), [0, 1, 0]);
    // Nor when the thumb drops out and only the moving fingers are left.
    steps[2].1.truncate(4);
    assert_eq!(outcome(gesture_cfg(), &steps), [0, 1, 0]);
}

#[test]
fn swipe_with_a_lagging_thumb_is_not_a_pinch() {
    // Recorded on hardware, in millimeters: the spread grows by 4.8, but the
    // center moves 11.9.
    let place = |mm: [(i32, i32); 5]| -> Vec<FingerContact> {
        mm.iter()
            .zip(1..)
            .map(|(&(x, y), id)| finger(id, 15, x * POSITION_RES_X, y * POSITION_RES_Y))
            .collect()
    };
    let start = place([(29, 3), (12, -8), (-27, -11), (-44, 37), (-3, -19)]);
    let end = place([(40, -3), (24, -20), (-21, -21), (-43, 34), (7, -32)]);
    let steps = [(100, start), (210, end), (240, vec![])];
    assert_eq!(outcome(gesture_cfg(), &steps), [0; 3]);
}

#[test]
fn a_contact_dropping_out_briefly_does_not_end_the_gesture() {
    let five = hand(1.0, 0.0);
    let tap = [
        (100, five.clone()),
        (120, five[1..].to_vec()),
        (140, five.clone()),
        (200, vec![]),
    ];
    assert_eq!(outcome(gesture_cfg(), &tap), [1, 0, 0]);
    let pinch = [
        (100, five),
        (150, hand(0.9, 0.0)[1..].to_vec()),
        (200, hand(0.6, 0.0)),
        (250, vec![]),
    ];
    assert_eq!(outcome(gesture_cfg(), &pinch), [0, 1, 0]);
}

#[test]
fn the_last_finger_may_roll_off_a_tap() {
    let five = hand(1.0, 0.0);
    let steps = |mm| {
        let last = hand(1.0, mm)[4..].to_vec();
        [(100, five.clone()), (120, last), (140, vec![])]
    };
    assert_eq!(outcome(gesture_cfg(), &steps(4.5)), [1, 0, 0]);
    assert_eq!(outcome(gesture_cfg(), &steps(5.5)), [0; 3]);
}

#[test]
fn near_misses_fire_nothing() {
    let five = || hand(1.0, 0.0);
    let mut six = five();
    six.push(finger(6, 15, 0, 0));
    let mut replaced = five();
    replaced[0].id = 9;
    let mut one_moved = five();
    one_moved[0].x += 6 * POSITION_RES_X;
    for (what, steps) in [
        (
            "four fingers",
            vec![(100, five()[1..].to_vec()), (200, vec![])],
        ),
        ("six at once", vec![(100, six.clone()), (200, vec![])]),
        (
            "sixth finger later",
            vec![(100, five()), (120, six), (200, vec![])],
        ),
        (
            "slow landing",
            vec![(100, five()[..1].to_vec()), (351, five()), (400, vec![])],
        ),
        ("held too long", vec![(100, five()), (401, vec![])]),
        (
            "slow lift",
            vec![
                (100, five()),
                (110, five()[1..].to_vec()),
                (261, five()[1..].to_vec()),
                (270, vec![]),
            ],
        ),
        (
            "slow lift without a report in between",
            vec![(100, five()), (110, five()[1..].to_vec()), (261, vec![])],
        ),
        (
            "finger lifted and another landed",
            vec![(100, five()), (120, replaced), (200, vec![])],
        ),
        (
            "one finger moved",
            vec![
                (100, five()),
                (120, one_moved),
                (140, five()),
                (200, vec![]),
            ],
        ),
        (
            "swipe",
            vec![
                (100, five()),
                (150, hand(1.0, 4.0)),
                (200, hand(1.0, 30.0)),
                (250, vec![]),
            ],
        ),
        (
            "pinch just short of 4 mm",
            vec![(100, five()), (200, hand(0.88, 0.0)), (250, vec![])],
        ),
        (
            "pinch reached too late",
            vec![(100, five()), (1101, hand(0.5, 0.0)), (1200, vec![])],
        ),
    ] {
        assert_eq!(outcome(gesture_cfg(), &steps), [0; 3], "{what}");
    }
    // The limits themselves still count.
    let at_limit = [(100, five()[..1].to_vec()), (350, five()), (650, vec![])];
    assert_eq!(outcome(gesture_cfg(), &at_limit), [1, 0, 0]);
    let pinch = [(100, five()), (1100, hand(0.87, 0.0)), (1200, vec![])];
    assert_eq!(outcome(gesture_cfg(), &pinch), [0, 1, 0]);
}

#[test]
fn limits_follow_the_config_and_unbound_gestures_stay_ordinary_touches() {
    let pinch = [(100, hand(1.0, 0.0)), (200, hand(0.8, 0.0)), (250, vec![])];
    assert_eq!(outcome(gesture_cfg(), &pinch), [0, 1, 0]);
    let mut cfg = gesture_cfg();
    cfg.gesture.pinch_distance_mm = 7;
    assert_eq!(outcome(cfg, &pinch), [0; 3]);
    let tap = [(100, hand(1.0, 0.0)), (550, vec![])];
    let mut cfg = gesture_cfg();
    cfg.gesture.tap_time_ms = 500;
    assert_eq!(outcome(cfg, &tap), [1, 0, 0]);

    for only_tap in [false, true] {
        let mut cfg = Config::default();
        if only_tap {
            cfg.gesture.tap_5 = "f13".into();
        }
        let mut rig = Rig::new(cfg);
        rig.report(100, hand(1.0, 0.0));
        rig.report(200, hand(0.5, 0.0));
        rig.report(220, hand(0.4, 0.0));
        let last = hand(0.4, 0.0)[0].x - hand(0.5, 0.0)[0].x;
        let xs: Vec<i32> = wire_events(&rig.sinks.pointer)
            .iter()
            .filter(|e| e.1 == ABS_MT_POSITION_X)
            .map(|e| e.2)
            .collect();
        assert_eq!(xs[10] - xs[5], last, "motion reaches the compositor");
        rig.report(240, vec![]);
        assert_eq!(rig.fired(), [0; 3]);
    }
}

#[test]
fn a_mapped_press_wins_and_a_press_mapped_to_none_does_not() {
    let steps = |pressure| {
        vec![
            (100, hand(1.0, 0.0)),
            (140, pressed(hand(1.0, 0.0), pressure)),
            (200, hand(1.0, 0.0)),
            (240, vec![]),
        ]
    };
    assert_eq!(outcome(gesture_cfg(), &steps(100)), [1, 0, 0]);
    // The force level alone can be mapped.
    let mut cfg = gesture_cfg();
    cfg.force.force_offset = 100;
    cfg.force.force_5 = "f20".into();
    assert_eq!(outcome(cfg.clone(), &steps(100)), [1, 0, 0]);
    let mut deep = steps(200);
    deep.insert(2, (160, pressed(hand(1.0, 0.0), 200)));
    assert_eq!(outcome(cfg, &deep), [0; 3]);

    for action in ["right", "empty"] {
        let mut cfg = gesture_cfg();
        cfg.click.click_5 = action.into();
        cfg.spoof.click.insert(5, 2);
        let mut rig = Rig::new(cfg);
        for (ms, fingers) in &steps(100)[..2] {
            rig.report(*ms, fingers.clone());
        }
        // The spoofed count is on the wire together with the button.
        assert_eq!(rig.tool(BTN_TOOL_DOUBLETAP), Some(1));
        rig.report(160, pressed(hand(0.5, 0.0), 100));
        rig.report(200, vec![]);
        assert_eq!(rig.fired(), [0; 3]);
        let expected = if action == "right" {
            vec![1, 0]
        } else {
            vec![]
        };
        assert_eq!(key_values(&rig.sinks.pointer, BTN_RIGHT), expected);
        assert_eq!(rig.haptic.calls.lock().unwrap().len(), 1);
    }

    // Pressing before the fifth finger lands counts too.
    let mut rig = Rig::new(gesture_cfg());
    rig.report(100, pressed(hand(1.0, 0.0)[..3].to_vec(), 100));
    rig.report(120, hand(1.0, 0.0));
    rig.report(200, vec![]);
    assert_eq!(rig.fired(), [0; 3]);
    assert_eq!(key_values(&rig.sinks.pointer, BTN_MIDDLE), vec![1, 0]);
}

#[test]
fn slide_and_its_spoof_wait_until_the_touch_is_no_gesture() {
    let mut cfg = five_slide_cfg();
    cfg.slide.slide_3 = "alt".into();
    cfg.gesture = gesture_cfg().gesture;
    // Tap: neither the slide nor the spoofed single contact shows up.
    let mut rig = Rig::new(cfg.clone());
    rig.report(100, hand(1.0, 0.0)[..3].to_vec());
    rig.report(120, hand(1.0, 0.0));
    assert_eq!(
        key_values(&rig.sinks.extras, 56),
        vec![1, 0],
        "slide_3 ended"
    );
    assert_eq!(rig.tool(BTN_TOOL_QUINTTAP), Some(1));
    rig.report(180, hand(1.0, 0.0)[..3].to_vec());
    rig.report(200, vec![]);
    assert_eq!(rig.fired(), [1, 0, 0]);
    assert_eq!(key_values(&rig.sinks.extras, 56), vec![1, 0]);
    assert!(!rig.sinks.extras.has(EV_KEY, SUPER, 1));
    assert!(!rig.sinks.pointer.has(EV_KEY, BTN_TOOL_FINGER, 1));

    // Drag: slide and spoof start once all fingers moved 3 mm together, and
    // the pointer continues from where the touch began.
    let mut rig = Rig::new(cfg.clone());
    rig.report(100, hand(1.0, 0.0));
    rig.report(120, hand(1.0, 2.9));
    assert!(key_downs(&rig.sinks.extras).is_empty());
    rig.report(140, hand(1.0, 3.1));
    assert!(rig.sinks.extras.has(EV_KEY, SUPER, 1));
    assert_eq!(rig.tool(BTN_TOOL_FINGER), Some(1));
    assert_eq!(rig.tool(BTN_TOOL_QUINTTAP), Some(0));
    rig.report(200, hand(1.0, 20.0));
    assert!(rig.sinks.pointer.has(EV_KEY, BTN_LEFT, 1));
    rig.report(220, vec![]);
    assert_eq!(rig.fired(), [0; 3]);
    assert_eq!(key_values(&rig.sinks.extras, SUPER), vec![1, 0]);
    assert_eq!(rig.tool(BTN_LEFT), Some(0));

    // Resting: the slide starts with the first report after the limit, never
    // from idle time alone.
    let mut rig = Rig::new(cfg);
    rig.report(100, hand(1.0, 0.0));
    assert!(
        rig.px.next_deadline().is_none(),
        "a candidate needs no timer"
    );
    rig.idle(3000);
    assert!(key_downs(&rig.sinks.extras).is_empty());
    rig.report(3010, hand(1.0, 0.0));
    assert!(rig.sinks.extras.has(EV_KEY, SUPER, 1));
    rig.report(3100, vec![]);
    assert_eq!(rig.fired(), [0; 3]);
    rig.assert_nothing_touching();
}

#[test]
fn liftoff_reported_after_a_long_silence_is_no_tap() {
    let mut rig = Rig::new(gesture_cfg());
    rig.report(100, hand(1.0, 0.0));
    rig.idle(200);
    rig.report(5000, vec![]);
    assert_eq!(rig.fired(), [0; 3]);
}

#[test]
fn mixed_action_keeps_the_modifier_gap_and_a_new_click_waits_for_it() {
    for (stagger_ms, gap) in [(None, 50), (Some(120), 120), (Some(0), 0)] {
        let mut cfg = Config::default();
        cfg.gesture.tap_5 = crate::config::ActionBinding {
            action: "super+left".into(),
            stagger_ms,
        };
        let mut rig = Rig::new(cfg);
        rig.report(100, hand(1.0, 0.0));
        rig.report(200, vec![]);
        assert_eq!(key_values(&rig.sinks.extras, SUPER), vec![1]);
        if gap > 0 {
            rig.idle(200 + gap - 1);
            assert!(!rig.sinks.pointer.has(EV_KEY, BTN_LEFT, 1), "gap {gap}");
            rig.idle(200 + gap);
        }
        assert_eq!(key_values(&rig.sinks.pointer, BTN_LEFT), vec![1]);
        // An ordinary click right away is delayed, not mixed in or lost.
        let mut click = vec![finger(1, 100, 0, 0)];
        rig.report(200 + gap + 29, click.clone());
        assert_eq!(key_values(&rig.sinks.pointer, BTN_LEFT), vec![1]);
        assert_eq!(key_values(&rig.sinks.extras, SUPER), vec![1]);
        click[0].x += 5;
        rig.report(200 + gap + 60, click);
        assert_eq!(key_values(&rig.sinks.extras, SUPER), vec![1, 0]);
        assert_eq!(key_values(&rig.sinks.pointer, BTN_LEFT), vec![1, 0, 1]);
        rig.report(200 + gap + 200, vec![]);
        rig.settle();
        assert_eq!(key_values(&rig.sinks.pointer, BTN_LEFT), vec![1, 0, 1, 0]);
    }
}

#[test]
fn teardown_mid_gesture_leaves_nothing_behind() {
    let mut cfg = gesture_cfg();
    cfg.gesture.tap_5 = "super+left".into();
    // Candidate, modifier down, button down, and an owned pinch.
    let lift = (200, vec![]);
    for (steps, idle) in [
        (vec![(100, hand(1.0, 0.0))], 120),
        (vec![(100, hand(1.0, 0.0)), lift.clone()], 210),
        (vec![(100, hand(1.0, 0.0)), lift], 255),
        (vec![(100, hand(1.0, 0.0)), (150, hand(0.5, 0.0))], 160),
    ] {
        let mut rig = Rig::new(cfg.clone());
        for (ms, fingers) in steps {
            rig.report(ms, fingers);
        }
        rig.idle(idle);
        rig.px.set_pump_ready(false);
        for (sink, code) in [
            (&rig.sinks.extras, SUPER),
            (&rig.sinks.extras, PINCH_IN),
            (&rig.sinks.pointer, BTN_LEFT),
            (&rig.sinks.pointer, BTN_TOUCH),
        ] {
            assert_ne!(key_values(sink, code).last(), Some(&1), "{code} at {idle}");
        }
        rig.assert_nothing_touching();
        assert!(rig.px.next_deadline().is_none());

        // Fingers still resting when the session comes back are no gesture.
        let before = key_downs(&rig.sinks.extras).len();
        rig.px.set_pump_ready(true);
        rig.px.attach(&usb_ready("/dev/hidraw1"));
        rig.report(300, hand(1.0, 0.0));
        rig.report(320, hand(0.5, 0.0));
        rig.report(340, vec![]);
        rig.settle();
        assert_eq!(key_downs(&rig.sinks.extras).len(), before);
        rig.report(500, hand(1.0, 0.0));
        rig.report(550, vec![]);
        rig.settle();
        assert_eq!(key_downs(&rig.sinks.extras).len(), before + 1);
    }
}

#[test]
fn smoothed_output_rests_while_undecided_and_resumes_without_a_jump() {
    let mut cfg = gesture_cfg();
    cfg.pointer.output_rate_hz = Some(330);
    let mut rig = Rig::new(cfg);
    let first_finger_x = |events: &[(u16, u16, i32)]| {
        let mut slot = 0;
        let mut xs = Vec::new();
        for &(ty, code, value) in events {
            match (ty, code) {
                (EV_ABS, ABS_MT_SLOT) => slot = value,
                (EV_ABS, ABS_MT_POSITION_X) if slot == 0 => xs.push(value),
                _ => {}
            }
        }
        xs
    };
    // Five fingers drag 1 mm per report: a swipe once all moved 3 mm.
    for step in 0..=12 {
        rig.report(100 + step * 10, hand(1.0, step as f64));
        if step == 2 {
            rig.idle(125);
            let xs = first_finger_x(&wire_events(&rig.sinks.pointer));
            assert!(xs.iter().all(|x| x == &xs[0]), "undecided: {xs:?}");
        }
    }
    rig.settle();
    let xs = first_finger_x(&wire_events(&rig.sinks.pointer));
    let mm = POSITION_RES_X;
    assert!(
        xs.windows(2).all(|w| (0..mm / 2).contains(&(w[1] - w[0]))),
        "a 3 ms tick moves about 0.3 mm: {xs:?}"
    );
    // Only the travel that decided it was a swipe is lost.
    let travelled = xs[xs.len() - 1] - xs[0];
    assert!((8 * mm..=10 * mm).contains(&travelled), "{travelled}");
    assert_eq!(rig.fired(), [0, 0, 0]);
}
