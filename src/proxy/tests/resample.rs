use super::*;

#[test]
fn resampling_keeps_actions_on_reports_and_finishes_before_lift() {
    let sinks = TestSinks::new();
    let haptic = Arc::new(FakeHaptic::new());
    let touch = |x, pressure| Ok(Some(frame(vec![finger(1, pressure, x, 0)], 0)));
    let mut px = drive_ready_proxy(
        &sinks,
        &haptic,
        vec![
            touch(100, 10),
            touch(110, 10),
            Ok(None),
            touch(120, 100),
            touch(130, 100),
            Ok(Some(frame(vec![], 0))),
        ],
    );
    let mut cfg = Config::default();
    cfg.pointer.output_rate_hz = Some(250);
    cfg.pointer.speed = 200;
    let t0 = std::time::Instant::now();
    px.handle_frame_at(&cfg, t0).unwrap();
    assert!(sinks.pointer.has(EV_ABS, ABS_MT_POSITION_X, 100));
    assert!(px.next_deadline().is_none());

    px.handle_frame_at(&cfg, ms_after(t0, 10)).unwrap();
    assert!(!sinks.pointer.has(EV_ABS, ABS_MT_POSITION_X, 120));
    assert_eq!(px.next_deadline(), Some(ms_after(t0, 12)));
    let mark = wire_events(&sinks.pointer).len();
    let (edge, activity) = px.pump_step_at(&cfg, ms_after(t0, 16));
    assert!(edge.unwrap().is_none());
    assert_eq!(activity, PumpActivity::Deadline);
    assert_eq!(
        &wire_events(&sinks.pointer)[mark..],
        &[
            (EV_ABS, ABS_MT_SLOT, 0),
            (EV_ABS, ABS_MT_POSITION_X, 112),
            (EV_ABS, ABS_MT_POSITION_Y, 0),
            (EV_ABS, ABS_X, 112),
            (EV_ABS, ABS_Y, 0),
            (EV_SYN, SYN_REPORT, 0),
        ]
    );
    assert!(haptic.calls.lock().unwrap().is_empty());

    let edge = px.handle_frame_at(&cfg, ms_after(t0, 20)).unwrap();
    assert!(edge.is_some());
    // The press lands where the cursor is shown, without a jump to 140.
    assert!(sinks.pointer.has(EV_ABS, ABS_MT_POSITION_X, 120));
    assert!(!sinks.pointer.has(EV_ABS, ABS_MT_POSITION_X, 140));
    assert!(sinks.pointer.has(EV_KEY, BTN_LEFT, 1));
    assert_eq!(haptic.calls.lock().unwrap().len(), 1);
    px.handle_frame_at(&cfg, ms_after(t0, 30)).unwrap();
    assert!(!sinks.pointer.has(EV_ABS, ABS_MT_POSITION_X, 160));

    let mark = wire_events(&sinks.pointer).len();
    px.handle_frame_at(&cfg, ms_after(t0, 33)).unwrap();
    let events = wire_events(&sinks.pointer);
    assert_eq!(events[mark + 1], (EV_ABS, ABS_MT_POSITION_X, 160));
    assert_eq!(events[mark + 5], (EV_SYN, SYN_REPORT, 0));
    assert_eq!(events[mark + 7], (EV_ABS, ABS_MT_TRACKING_ID, -1));
    assert!(px.motion.is_none());
}

#[test]
fn a_release_between_reports_keeps_the_motion_running() {
    let sinks = TestSinks::new();
    let haptic = Arc::new(FakeHaptic::new());
    let mut px = drive_ready_proxy(&sinks, &haptic, vec![]);
    let mut cfg = Config::default();
    cfg.pointer.output_rate_hz = Some(250);
    let t0 = std::time::Instant::now();
    let left_up = || sinks.pointer.has(EV_KEY, BTN_LEFT, 0);
    let mut shown = 100;
    // Reports every 12 ms, ticks in between. A one-report press is held for
    // the 30 ms release debounce, so it ends on its deadline.
    for ms in 0..200 {
        let pressure = if ms == 24 { 100 } else { 10 };
        let x = 100 + ms as i32 * 10;
        px.replace_source(ScriptSource::new(vec![Ok(
            (ms % 12 == 0).then(|| frame(vec![finger(1, pressure, x, 0)], 0))
        )]));
        let released = left_up();
        let mark = wire_events(&sinks.pointer).len();
        px.handle_frame_at(&cfg, ms_after(t0, ms)).unwrap();
        for (_, x) in slot_xs(&wire_events(&sinks.pointer)[mark..]) {
            assert!((0..=50).contains(&(x - shown)), "{ms} ms: {shown} -> {x}");
            shown = x;
        }
        if !released && left_up() {
            assert_ne!(ms % 12, 0, "{ms} ms: ended on a report");
            assert!(px.motion.is_some());
        }
    }
    assert!(left_up() && shown > 1_900, "{shown}");
}

/// `(slot, x)` pairs of one wire segment, in order.
fn slot_xs(events: &[(u16, u16, i32)]) -> Vec<(i32, i32)> {
    let mut slot = 0;
    let mut xs = Vec::new();
    for &(_, code, value) in events {
        match code {
            ABS_MT_SLOT => slot = value,
            ABS_MT_POSITION_X => xs.push((slot, value)),
            _ => {}
        }
    }
    xs
}

#[test]
fn resampling_moves_all_fingers_together() {
    // A two-finger scroll, then one finger remapped to two virtual touches.
    for spoof in [false, true] {
        let sinks = TestSinks::new();
        let haptic = Arc::new(FakeHaptic::new());
        let contacts = |x| {
            let mut fingers = vec![finger(1, 10, x, 0)];
            if !spoof {
                fingers.push(finger(2, 10, x + 200, 0));
            }
            Ok(Some(frame(fingers, 0)))
        };
        let mut px = drive_ready_proxy(
            &sinks,
            &haptic,
            vec![
                contacts(100),
                contacts(110),
                Ok(None),
                Ok(Some(frame(vec![finger(1, 10, 120, 0)], 0))),
            ],
        );
        let mut cfg = Config::default();
        cfg.pointer.output_rate_hz = Some(250);
        if spoof {
            cfg.spoof.slide.insert(1, 2);
        }
        let t0 = std::time::Instant::now();
        px.handle_frame_at(&cfg, t0).unwrap();
        let start = slot_xs(&wire_events(&sinks.pointer));
        assert_eq!(start.len(), 2, "spoof {spoof}");
        let moved = |by| start.iter().map(|&(s, x)| (s, x + by)).collect::<Vec<_>>();

        // The report itself moves nothing; the tick moves both by the same.
        let mark = wire_events(&sinks.pointer).len();
        px.handle_frame_at(&cfg, ms_after(t0, 10)).unwrap();
        assert!(slot_xs(&wire_events(&sinks.pointer)[mark..]).is_empty());
        let mark = wire_events(&sinks.pointer).len();
        px.handle_frame_at(&cfg, ms_after(t0, 16)).unwrap();
        let tick = wire_events(&sinks.pointer)[mark..].to_vec();
        assert_eq!(slot_xs(&tick), moved(6));
        assert_eq!(
            tick.iter()
                .filter(|e| (e.0, e.1) == (EV_ABS, ABS_X))
                .count(),
            1
        );
        assert_eq!(tick.iter().filter(|e| e.0 == EV_SYN).count(), 1);

        if !spoof {
            // Lifting one finger first lands both on their measured spot.
            let mark = wire_events(&sinks.pointer).len();
            px.handle_frame_at(&cfg, ms_after(t0, 20)).unwrap();
            let lift = wire_events(&sinks.pointer)[mark..].to_vec();
            let synced = lift.iter().position(|e| e.0 == EV_SYN).unwrap();
            assert_eq!(slot_xs(&lift[..synced]), moved(10));
            assert!(!lift[..synced].iter().any(|e| e.1 == ABS_MT_TRACKING_ID));
            assert!(lift[synced..].contains(&(EV_ABS, ABS_MT_TRACKING_ID, -1)));
            assert_eq!(slot_xs(&lift[synced..]), [(0, 120)]);
        }
    }
}

#[test]
fn automatic_rate_follows_a_display_faster_than_the_trackpad() {
    for (display_hz, tick_us) in [
        (Some(144), Some(1_000_000 / 288)),
        (Some(60), None),
        (None, None),
    ] {
        let sinks = TestSinks::new();
        let haptic = Arc::new(FakeHaptic::new());
        let reports = (0..20)
            .map(|n| Ok(Some(frame(vec![finger(1, 10, 100 + n * 10, 0)], 0))))
            .collect();
        let mut px = drive_ready_proxy(&sinks, &haptic, reports);
        let display = Arc::new(crate::display::DisplayRate::default());
        display.set(display_hz);
        px.set_display(Arc::clone(&display));
        let cfg = Config::default();
        let t0 = std::time::Instant::now();
        for n in 0..17 {
            // Off until the trackpad's own rate has been measured.
            assert!(px.motion.is_none(), "report {n}");
            px.handle_frame_at(&cfg, ms_after(t0, n * 10)).unwrap();
        }
        assert!(display.take_request(), "a new touch asks for the rate");
        px.handle_frame_at(&cfg, ms_after(t0, 170)).unwrap();
        assert!(!display.take_request(), "once per touch");
        let next = px.next_deadline().map(|at| at - ms_after(t0, 160));
        // Late ticks keep the phase, so compare modulo the tick length.
        assert_eq!(next.is_some(), tick_us.is_some(), "{display_hz:?}");
        if let (Some(next), Some(tick)) = (next, tick_us) {
            let ticks = next.as_micros() as f64 / tick as f64;
            assert!((ticks - ticks.round()).abs() < 0.01, "{ticks}");
        }
        px.teardown_session("test");
        assert_eq!(px.rates_hz(), (None, None));
    }
}
