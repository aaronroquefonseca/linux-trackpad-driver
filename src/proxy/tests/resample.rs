use super::*;

#[test]
fn resampling_only_changes_single_finger_coordinates_and_finishes_before_lift() {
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
    cfg.pointer.output_rate_hz = 250;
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
    assert!(sinks.pointer.has(EV_ABS, ABS_MT_POSITION_X, 140));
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
fn resampling_passes_multitouch_and_spoofed_positions_through() {
    for spoof in [false, true] {
        let sinks = TestSinks::new();
        let haptic = Arc::new(FakeHaptic::new());
        let contacts = |x| {
            let mut fingers = vec![finger(1, 10, x, 0)];
            if !spoof {
                fingers.push(finger(2, 10, x + 20, 0));
            }
            Ok(Some(frame(fingers, 0)))
        };
        let mut px = drive_ready_proxy(&sinks, &haptic, vec![contacts(100), contacts(110)]);
        let mut cfg = Config::default();
        cfg.pointer.output_rate_hz = 240;
        if spoof {
            cfg.spoof.slide.insert(1, 2);
        }
        let t0 = std::time::Instant::now();
        px.handle_frame_at(&cfg, t0).unwrap();
        let mark = wire_events(&sinks.pointer).len();
        px.handle_frame_at(&cfg, ms_after(t0, 10)).unwrap();
        let wire = wire_events(&sinks.pointer);
        assert_eq!(
            wire[mark..]
                .iter()
                .filter(|e| e.1 == ABS_MT_POSITION_X)
                .count(),
            2
        );
        assert!(px.next_deadline().is_none());
    }
}
