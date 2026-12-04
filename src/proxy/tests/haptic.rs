//! Haptic path regressions: actuator bytes, async queue, endpoints and disposal.
use super::*;

#[test]
fn vibration_report_pins_actuator_bytes() {
    // Old-service mapping: pressure = press threshold, intensity =
    // click strength (decoupled — never the strength echoed as
    // pressure). Amplitude/pattern carry the quiet waveform.
    assert_eq!(
        vibration_report(64, 5, false),
        [0xF2, 0x53, 0x01, 64, 0x78, 0x02, 5, 0x24, 0x30, 0x06, 0x01, 0x06, 0x18, 0x48, 0x12]
    );
    assert_eq!(
        vibration_report(64, 9, true),
        [0xF2, 0x53, 0x01, 64, 0xFF, 0x02, 9, 0x24, 0x30, 0x06, 0x01, 0x00, 0x18, 0x48, 0x12]
    );
}

#[test]
fn haptic_without_node_is_log_only_ok() {
    let h = RealHaptic::new();
    assert!(h.click_feedback(64, 5, false).is_ok());
}

#[test]
fn haptic_nak_runs_write_fallback_with_exact_bytes() {
    // A regular file stands in for the hidraw node: the strict
    // feature ioctl NAKs (ENOTTY — and a strict send must NOT
    // swallow it), so the plain-write fallback runs and lands the
    // exact payload bytes. USB strips the leading 0xF2; BT sends
    // the full 15 B report.
    let dir = tempfile::tempdir().unwrap();
    let usb = dir.path().join("haptic-usb");
    let bt = dir.path().join("haptic-bt");
    std::fs::write(&usb, []).unwrap();
    std::fs::write(&bt, []).unwrap();
    let h = RealHaptic::new();
    h.set_node(usb.to_str().unwrap());
    h.set_bluetooth(false);
    assert!(h.click_feedback(64, 5, false).is_ok());
    assert_eq!(
        std::fs::read(&usb).unwrap(),
        &vibration_report(64, 5, false)[1..]
    );
    h.set_node(bt.to_str().unwrap());
    h.set_bluetooth(true);
    assert!(h.click_feedback(64, 9, true).is_ok());
    assert_eq!(std::fs::read(&bt).unwrap(), &vibration_report(64, 9, true));
    // The up-pulse rides the same transport: USB strips F2, BT keeps it.
    h.set_node(usb.to_str().unwrap());
    h.set_bluetooth(false);
    assert!(h.release_feedback(64, false).is_ok());
    assert_eq!(
        std::fs::read(&usb).unwrap(),
        &vibration_up_report(64, false)[1..]
    );
}

#[test]
fn haptic_down_up_pair_matches_old_service_bytes() {
    // Hardware-proven regression (owner MT2 USB-C 2026-10-15): the
    // actuator needs the old-service down+up pair — DOWN at
    // pressure=sensitivity with intensity=haptic, UP at
    // pressure=sensitivity*3/5 with intensity 0 (both edges). A
    // down-only stream leaves the click feel dead.
    let sinks = TestSinks::new();
    let haptic = Arc::new(FakeHaptic::new());
    let frames = vec![
        Ok(Some(frame(vec![finger(1, 200, 0, 0)], 0))),
        Ok(Some(frame(vec![finger(1, 10, 0, 0)], 0))),
    ];
    let mut px = drive_ready_proxy(&sinks, &haptic, frames);
    let cfg = Config {
        click: crate::config::ClickConfig {
            sensitivity: 64,
            ..Config::default().click
        },
        haptics: crate::config::HapticsConfig {
            haptic: 5,
            quiet_click: false,
            ..Config::default().haptics
        },
        ..Config::default()
    };
    let t0 = std::time::Instant::now();
    px.handle_frame_at(&cfg, spaced_at(t0, 0)).unwrap();
    assert_eq!(haptic.calls.lock().unwrap().as_slice(), &[(64, 5, false)]);
    px.handle_frame_at(&cfg, spaced_at(t0, 1)).unwrap();
    assert_eq!(haptic.releases.lock().unwrap().as_slice(), &[(64, false)]);
    // Byte-exact pair on the wire (15 B template, USB strips F2).
    assert_eq!(
        vibration_report(64, 5, false),
        [0xF2, 0x53, 0x01, 64, 0x78, 0x02, 5, 0x24, 0x30, 0x06, 0x01, 0x06, 0x18, 0x48, 0x12]
    );
    assert_eq!(up_pressure(64), 38);
    assert_eq!(
        vibration_up_report(64, false),
        [0xF2, 0x53, 0x01, 38, 0x78, 0x02, 0, 0x24, 0x30, 0x06, 0x01, 0x06, 0x18, 0x48, 0x12]
    );
    assert_eq!(
        vibration_up_report(64, true),
        [0xF2, 0x53, 0x01, 38, 0xFF, 0x02, 0, 0x24, 0x30, 0x06, 0x01, 0x00, 0x18, 0x48, 0x12]
    );
}

#[test]
fn async_haptic_preserves_down_up_order() {
    // FIFO: the worker must fire pulses in enqueue order so down/up
    // pairs stay paired even though the pump never waits. (Teardown
    // retires the session, then drains post-retire with a bounded
    // join, so drain completion is awaited BEFORE drop.)
    let rec = Arc::new(FakeHaptic::new());
    let ah = AsyncHaptic::new(SharedHaptic(Arc::clone(&rec)));
    ah.click_feedback(64, 5, false).unwrap();
    ah.release_feedback(64, false).unwrap();
    ah.click_feedback(64, 5, true).unwrap();
    ah.release_feedback(64, true).unwrap();
    let t0 = std::time::Instant::now();
    while rec.calls.lock().unwrap().len() < 2 || rec.releases.lock().unwrap().len() < 2 {
        assert!(
            t0.elapsed() < std::time::Duration::from_secs(5),
            "haptic worker never drained the queue"
        );
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    assert_eq!(
        rec.calls.lock().unwrap().as_slice(),
        &[(64, 5, false), (64, 5, true)]
    );
    assert_eq!(
        rec.releases.lock().unwrap().as_slice(),
        &[(64, false), (64, true)]
    );
    drop(ah); // retire + bounded join
}

#[test]
fn async_haptic_enqueue_never_waits() {
    // Even with the worker stuck inside a 10 ms round-trip, enqueueing
    // four pulses must return ~instantly (a synchronous sender would
    // cost 40 ms here).
    let calls = Arc::new(Mutex::new(Vec::new()));
    let releases = Arc::new(Mutex::new(Vec::new()));
    let ah = AsyncHaptic::new(SlowHaptic {
        calls: Arc::clone(&calls),
        releases: Arc::clone(&releases),
    });
    let t0 = std::time::Instant::now();
    ah.click_feedback(64, 5, false).unwrap();
    ah.click_feedback(64, 5, false).unwrap();
    ah.release_feedback(64, false).unwrap();
    ah.release_feedback(64, false).unwrap();
    assert!(
        t0.elapsed() < std::time::Duration::from_millis(5),
        "enqueue blocked on actuator I/O: {:?}",
        t0.elapsed()
    );
    // Await the drain before drop (teardown retires; it must not be
    // relied on to execute queued work).
    let t0 = std::time::Instant::now();
    while calls.lock().unwrap().len() < 2 || releases.lock().unwrap().len() < 2 {
        assert!(
            t0.elapsed() < std::time::Duration::from_secs(5),
            "haptic worker never drained the queue"
        );
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    drop(ah); // retire (empty) + bounded join
    assert_eq!(calls.lock().unwrap().len(), 2);
    assert_eq!(releases.lock().unwrap().len(), 2);
}

#[test]
fn haptic_backlog_retires_across_sessions() {
    // Reconnect with a queued backlog: the retire purges queued pulses
    // and bumps the generation, so stale work never fires — in
    // particular never on the newly selected node. The pulse already
    // inside the firmware send at detach completes against its own
    // (old) snapshot; it is never redirected.
    let gate = GateHaptic::new_closed();
    let ah = AsyncHaptic::new(gate.clone());
    ah.retarget("/dev/hidraw-old", false);
    ah.click_feedback(64, 5, false).unwrap();
    gate.wait_entered(1); // worker holds the first pulse inside the gate
    for _ in 0..5 {
        ah.click_feedback(64, 5, false).unwrap();
    }
    for _ in 0..5 {
        ah.release_feedback(64, false).unwrap();
    }
    assert_eq!(ah.pending(), 10);
    let gen_old = ah.generation();
    ah.retarget("/dev/hidraw-new", true); // reconnect: new session
    assert_eq!(ah.pending(), 0);
    assert_eq!(ah.generation(), gen_old + 1);
    assert_eq!(ah.dropped_stale(), 10);
    gate.open(); // first pulse resumes against its old snapshot
    ah.click_feedback(70, 6, true).unwrap();
    ah.release_feedback(70, true).unwrap();
    gate.wait_executed(3); // drain BEFORE drop (drop retires, not drains)
    drop(ah); // retire (empty) + bounded join
    let got = gate.executed();
    assert_eq!(
        got,
        vec![
            ("/dev/hidraw-old".to_string(), false, true, 64, 5, false),
            ("/dev/hidraw-new".to_string(), true, true, 70, 6, true),
            ("/dev/hidraw-new".to_string(), true, false, 70, 0, true),
        ],
        "stale backlog fired: {got:?}"
    );
}

#[test]
fn haptic_update_route_repoints_pending_pulses() {
    // Same-session route correction (late actuator sibling): pending
    // pulses move to the corrected node with the generation unchanged
    // — nothing retired, nothing dropped stale. The pulse already
    // inside the send keeps its own (old) snapshot.
    let gate = GateHaptic::new_closed();
    let ah = AsyncHaptic::new(gate.clone());
    ah.retarget("/dev/hidraw-if1", false);
    let gen = ah.generation();
    ah.click_feedback(64, 5, false).unwrap();
    gate.wait_entered(1); // worker holds the first pulse inside the gate
    ah.click_feedback(64, 7, false).unwrap();
    ah.release_feedback(64, false).unwrap();
    assert_eq!(ah.pending(), 2);
    ah.update_route("/dev/hidraw-if2");
    assert_eq!(ah.generation(), gen, "route correction must not retire");
    assert_eq!(ah.pending(), 2, "route correction must not drop");
    assert_eq!(ah.dropped_stale(), 0);
    gate.open();
    gate.wait_executed(3); // drain BEFORE drop (drop retires, not drains)
    drop(ah); // retire (empty) + bounded join
    let got = gate.executed();
    assert_eq!(
        got,
        vec![
            ("/dev/hidraw-if1".to_string(), false, true, 64, 5, false),
            ("/dev/hidraw-if2".to_string(), false, true, 64, 7, false),
            ("/dev/hidraw-if2".to_string(), false, false, 64, 0, false),
        ],
        "pending pulses missed the corrected node: {got:?}"
    );
}

#[test]
fn haptic_overflow_drops_newest_without_blocking() {
    // A wedged actuator must not stall the pump: the bounded queue
    // reports overflow as `Err` instead of blocking, drops the
    // incoming pulse, and keeps already-queued pairs complete.
    let gate = GateHaptic::new_closed();
    let ah = AsyncHaptic::new(gate.clone());
    ah.retarget("/dev/hidraw9", false);
    ah.click_feedback(64, 5, false).unwrap();
    gate.wait_entered(1);
    for _ in 0..HAPTIC_QUEUE_CAP {
        ah.click_feedback(64, 5, false).unwrap();
    }
    assert_eq!(ah.pending(), HAPTIC_QUEUE_CAP);
    let t0 = std::time::Instant::now();
    let err = ah
        .click_feedback(64, 5, false)
        .expect_err("full queue must report, not block");
    assert!(
        t0.elapsed() < std::time::Duration::from_millis(250),
        "enqueue blocked on full queue: {:?}",
        t0.elapsed()
    );
    assert!(
        format!("{err:#}").contains("queue full"),
        "overflow error should say so: {err:#}"
    );
    assert_eq!(ah.dropped_overflow(), 1);
    ah.release_feedback(64, false)
        .expect_err("full queue must report on up-pulses too");
    assert_eq!(ah.dropped_overflow(), 2);
    gate.open();
    gate.wait_executed(HAPTIC_QUEUE_CAP + 1); // drain BEFORE drop
    drop(ah); // retire (empty) + bounded join
    let got = gate.executed();
    assert_eq!(
        got.len(),
        HAPTIC_QUEUE_CAP + 1,
        "queued pulses stay complete; only the incoming drops: {got:?}"
    );
    assert!(
        got.iter().all(|e| e.2),
        "no up-pulse was queued, none may fire: {got:?}"
    );
}

#[test]
fn haptic_down_overflow_owes_no_up() {
    // Pairing across the drop: an overflowed down-pulse reports
    // failure, so the proxy records it unfired and the later release
    // owes no up-pulse (no phantom release snap for a click that
    // never buzzed).
    let gate = GateHaptic::new_closed();
    let haptic = AsyncHaptic::new(gate.clone());
    haptic.retarget("/dev/hidraw9", false);
    haptic.click_feedback(1, 1, false).unwrap();
    gate.wait_entered(1);
    for _ in 0..HAPTIC_QUEUE_CAP {
        haptic.click_feedback(1, 1, false).unwrap();
    }
    let sinks = TestSinks::new();
    let px = ClickProxy::new(
        settings(true),
        FakeGrab::ok(),
        sinks.dual(),
        haptic,
        ScriptSource::new(vec![]),
    );
    let ev = ClickEvent {
        finger_count: 1,
        action: crate::config::ClickAction {
            raw: "empty".into(),
            stagger_ms: None,
            kind: crate::config::ActionKind::Empty,
        },
        haptic: 120,
        quiet: false,
        level: ClickLevel::First,
    };
    assert!(
        !px.fire_haptic(&ev, 120),
        "overflowed down must report unfired"
    );
    assert!(!px.pressed_haptic, "no up-pulse owed for a dropped down");
    gate.open();
}

#[test]
fn haptic_overflow_press_release_owes_no_up() {
    // Full proxy path across a full queue: the press edge's down-pulse
    // is rejected, so the proxy owes nothing and the later release
    // enqueues no up-pulse (no phantom release snap, no extra drop).
    let gate = GateHaptic::new_closed();
    let ah = AsyncHaptic::new(gate.clone());
    ah.click_feedback(1, 1, false).unwrap();
    gate.wait_entered(1);
    for _ in 0..HAPTIC_QUEUE_CAP {
        ah.click_feedback(1, 1, false).unwrap();
    }
    let mut px = ClickProxy::new(
        settings(true),
        FakeGrab::ok(),
        TestSinks::new().dual(),
        ah,
        ScriptSource::new(vec![
            Ok(Some(frame(vec![finger(1, 200, 0, 0)], 0))),
            Ok(Some(frame(vec![finger(1, 10, 0, 0)], 0))),
            Ok(Some(frame(vec![], 0))),
        ]),
    );
    px.set_pump_ready(true);
    px.attach(&usb_ready("fixture"));
    let now = std::time::Instant::now();
    let cfg = Config::default();
    px.handle_frame_at(&cfg, now).unwrap();
    assert!(!px.pressed_haptic);
    assert_eq!(px.haptic.dropped_overflow(), 1);
    px.handle_frame_at(&cfg, spaced_at(now, 2)).unwrap();
    px.handle_frame_at(&cfg, spaced_at(now, 3)).unwrap();
    assert!(!px.pressed_haptic);
    assert_eq!(
        px.haptic.dropped_overflow(),
        1,
        "release must not attempt up for rejected down"
    );
    gate.open();
    gate.wait_executed(HAPTIC_QUEUE_CAP + 1);
    assert!(gate.executed().iter().all(|pulse| pulse.2));
}

#[test]
fn haptic_panic_then_next_pulse_progresses() {
    // Panic containment through the real queue: a panicking pulse is
    // caught per pulse and the worker still runs later work in order.
    struct PanicOnce {
        panicked: std::sync::atomic::AtomicBool,
        calls: Mutex<Vec<(u8, u8, bool)>>,
        releases: Mutex<Vec<(u8, bool)>>,
    }
    impl HapticSender for PanicOnce {
        fn click_feedback(&self, _p: u8, _i: u8, _q: bool) -> Result<()> {
            Ok(())
        }
        fn release_feedback(&self, _d: u8, _q: bool) -> Result<()> {
            Ok(())
        }
        fn execute_down(
            &self,
            _target: &HapticTarget,
            pressure: u8,
            intensity: u8,
            quiet: bool,
        ) -> Result<()> {
            if !self
                .panicked
                .swap(true, std::sync::atomic::Ordering::SeqCst)
            {
                panic!("test panic in haptic pulse");
            }
            self.calls
                .lock()
                .unwrap()
                .push((pressure, intensity, quiet));
            Ok(())
        }
        fn execute_up(&self, _target: &HapticTarget, down_pressure: u8, quiet: bool) -> Result<()> {
            self.releases.lock().unwrap().push((down_pressure, quiet));
            Ok(())
        }
    }
    let rec = Arc::new(PanicOnce {
        panicked: std::sync::atomic::AtomicBool::new(false),
        calls: Mutex::new(Vec::new()),
        releases: Mutex::new(Vec::new()),
    });
    struct PanicOnceSender(Arc<PanicOnce>);
    impl HapticSender for PanicOnceSender {
        fn click_feedback(&self, _p: u8, _i: u8, _q: bool) -> Result<()> {
            Ok(())
        }
        fn release_feedback(&self, _d: u8, _q: bool) -> Result<()> {
            Ok(())
        }
        fn execute_down(&self, target: &HapticTarget, p: u8, i: u8, q: bool) -> Result<()> {
            self.0.execute_down(target, p, i, q)
        }
        fn execute_up(&self, target: &HapticTarget, d: u8, q: bool) -> Result<()> {
            self.0.execute_up(target, d, q)
        }
    }
    let ah = AsyncHaptic::new(PanicOnceSender(Arc::clone(&rec)));
    ah.click_feedback(64, 5, false).unwrap(); // panics inside worker
    ah.click_feedback(70, 6, true).unwrap();
    ah.release_feedback(70, true).unwrap();
    let t0 = std::time::Instant::now();
    loop {
        {
            let calls = rec.calls.lock().unwrap();
            let releases = rec.releases.lock().unwrap();
            if !calls.is_empty() && !releases.is_empty() {
                break;
            }
        }
        assert!(
            t0.elapsed() < std::time::Duration::from_secs(5),
            "worker died after panicking pulse"
        );
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    assert!(rec.panicked.load(std::sync::atomic::Ordering::SeqCst));
    assert_eq!(
        rec.calls.lock().unwrap().as_slice(),
        &[(70, 6, true)],
        "only post-panic pulses run, in order"
    );
    assert_eq!(
        rec.releases.lock().unwrap().as_slice(),
        &[(70, true)],
        "up-pulse after panic still fires"
    );
    drop(ah);
}

#[test]
fn haptic_shutdown_bounded_on_hung_actuator() {
    // A wedged firmware send (never returns until released) must not
    // hang teardown: `Drop` joins up to 500 ms, then detaches. The
    // entered gate proves the worker is inside the send (not draining),
    // so the measured Drop time exercises the join budget itself.
    struct HungHaptic {
        state: Mutex<bool>,
        cvar: Condvar,
    }
    impl HungHaptic {
        fn enter(&self) {
            let mut entered = self.state.lock().unwrap();
            *entered = true;
            self.cvar.notify_all();
            while *entered {
                entered = self.cvar.wait(entered).unwrap();
            }
        }
    }
    impl HapticSender for HungHaptic {
        fn click_feedback(&self, _pressure: u8, _intensity: u8, _quiet: bool) -> Result<()> {
            self.enter();
            Ok(())
        }
        fn release_feedback(&self, _down_pressure: u8, _quiet: bool) -> Result<()> {
            self.enter();
            Ok(())
        }
    }
    let hung = Arc::new(HungHaptic {
        state: Mutex::new(false),
        cvar: Condvar::new(),
    });
    struct HungSender(Arc<HungHaptic>);
    impl HapticSender for HungSender {
        fn click_feedback(&self, _p: u8, _i: u8, _q: bool) -> Result<()> {
            Ok(())
        }
        fn release_feedback(&self, _d: u8, _q: bool) -> Result<()> {
            Ok(())
        }
        fn execute_down(&self, _t: &HapticTarget, p: u8, i: u8, q: bool) -> Result<()> {
            self.0.click_feedback(p, i, q)
        }
        fn execute_up(&self, _t: &HapticTarget, d: u8, q: bool) -> Result<()> {
            self.0.release_feedback(d, q)
        }
    }
    let ah = AsyncHaptic::new(HungSender(Arc::clone(&hung)));
    ah.click_feedback(64, 5, false).unwrap();
    // Explicit entered signal: the worker is inside the hung send.
    let t0 = std::time::Instant::now();
    while !*hung.state.lock().unwrap() {
        assert!(
            t0.elapsed() < std::time::Duration::from_secs(5),
            "haptic worker never entered hung send"
        );
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    let t0 = std::time::Instant::now();
    drop(ah);
    let elapsed = t0.elapsed();
    assert!(
        elapsed >= std::time::Duration::from_millis(450),
        "Drop returned before the join budget engaged: {elapsed:?}"
    );
    assert!(
        elapsed < std::time::Duration::from_millis(2000),
        "shutdown hung on wedged actuator: {elapsed:?}"
    );
    // Release the fixture gate so the detached worker exits cleanly
    // instead of lingering parked until process exit.
    {
        let mut entered = hung.state.lock().unwrap();
        *entered = false;
        hung.cvar.notify_all();
    }
}

#[test]
fn haptic_fallback_uses_pinned_endpoint_across_pathname_reuse() {
    // F1: a frozen pathname is not a device identity. The worker pauses
    // at the fallback boundary (feature ioctl failed, before plain
    // write); the session retires and the kernel reuses the same
    // pathname for a replacement. The fallback must write the old fd
    // (the renamed old file), never the replacement at the same path.
    struct GateLog {
        state: Mutex<(bool, bool)>,
        cv: Condvar,
        // Fixture worker identity: the process-global logger sees every
        // test thread's records, and other haptic tests emit the same
        // prefix. Only the fixture worker's own thread may trip the gate;
        // otherwise a foreign warning could signal entered before this
        // worker reaches the fallback, and the retire would purge its
        // pulse.
        worker: std::thread::ThreadId,
    }
    impl log::Log for GateLog {
        fn enabled(&self, _: &log::Metadata<'_>) -> bool {
            true
        }
        fn log(&self, record: &log::Record<'_>) {
            if std::thread::current().id() != self.worker {
                return;
            }
            if record
                .args()
                .to_string()
                .starts_with("haptic feature report failed")
            {
                let mut state = self.state.lock().unwrap();
                state.0 = true;
                self.cv.notify_all();
                while !state.1 {
                    state = self.cv.wait(state).unwrap();
                }
            }
        }
        fn flush(&self) {}
    }
    let dir = tempfile::tempdir().unwrap();
    let node = dir.path().join("reused-node");
    let old_path = dir.path().join("old-node");
    std::fs::write(&node, []).unwrap();
    let ah = AsyncHaptic::new(RealHaptic::new());
    // The worker is idle before the first enqueue; pin its identity
    // before installing the process-global logger.
    let worker = ah.worker.as_ref().unwrap().thread().id();
    let logger = Box::leak(Box::new(GateLog {
        state: Mutex::new((false, false)),
        cv: Condvar::new(),
        worker,
    }));
    log::set_logger(logger).unwrap();
    log::set_max_level(log::LevelFilter::Info);
    ah.retarget(node.to_str().unwrap(), false);
    ah.click_feedback(64, 5, false).unwrap();
    let state = logger.state.lock().unwrap();
    let (state, timeout) = logger
        .cv
        .wait_timeout_while(state, std::time::Duration::from_secs(5), |s| !s.0)
        .unwrap();
    assert!(
        !timeout.timed_out(),
        "worker did not reach fallback boundary"
    );
    drop(state);
    // Feature ioctl on the original fixture failed (ENOTTY); retire,
    // then simulate the kernel reusing the same hidraw pathname.
    ah.retire_session();
    std::fs::rename(&node, &old_path).unwrap();
    std::fs::write(&node, []).unwrap();
    ah.retarget(node.to_str().unwrap(), false);
    {
        let mut state = logger.state.lock().unwrap();
        state.1 = true;
        logger.cv.notify_all();
    }
    drop(ah); // Bounded join waits for the already-entered send.
    let replacement = std::fs::read(&node).unwrap();
    assert!(
        replacement.is_empty(),
        "old-session fallback must not write the replacement node: {replacement:02x?}"
    );
    let old_bytes = std::fs::read(&old_path).unwrap();
    assert_eq!(
        old_bytes,
        &vibration_report(64, 5, false)[1..],
        "in-flight pulse must complete only against the old endpoint"
    );
}

#[test]
fn haptic_first_send_uses_pinned_endpoint_after_retire() {
    // F1 check-to-first-send race: the worker is descheduled after the
    // generation check but before the first send; retire + pathname
    // reuse must not redirect the in-flight pulse. The wrapper gates
    // inside `execute_down` before delegating to the pinned fd, which
    // simulates the deschedule. No pathname reopen occurs at send time
    // by construction (the fd was pinned at retarget).
    struct GateReal {
        state: Mutex<(bool, bool)>,
        cvar: Condvar,
        inner: RealHaptic,
    }
    impl HapticSender for GateReal {
        fn click_feedback(&self, _p: u8, _i: u8, _q: bool) -> Result<()> {
            Ok(())
        }
        fn release_feedback(&self, _d: u8, _q: bool) -> Result<()> {
            Ok(())
        }
        fn execute_down(
            &self,
            target: &HapticTarget,
            pressure: u8,
            intensity: u8,
            quiet: bool,
        ) -> Result<()> {
            {
                let mut state = self.state.lock().unwrap();
                state.0 = true;
                self.cvar.notify_all();
                while !state.1 {
                    state = self.cvar.wait(state).unwrap();
                }
            }
            self.inner.execute_down(target, pressure, intensity, quiet)
        }
    }
    let gate = std::sync::Arc::new(GateReal {
        state: Mutex::new((false, false)),
        cvar: Condvar::new(),
        inner: RealHaptic::new(),
    });
    struct GateRealSender(std::sync::Arc<GateReal>);
    impl HapticSender for GateRealSender {
        fn click_feedback(&self, _p: u8, _i: u8, _q: bool) -> Result<()> {
            Ok(())
        }
        fn release_feedback(&self, _d: u8, _q: bool) -> Result<()> {
            Ok(())
        }
        fn execute_down(&self, target: &HapticTarget, p: u8, i: u8, q: bool) -> Result<()> {
            self.0.execute_down(target, p, i, q)
        }
        fn execute_up(&self, target: &HapticTarget, d: u8, q: bool) -> Result<()> {
            self.0.inner.execute_up(target, d, q)
        }
    }
    let dir = tempfile::tempdir().unwrap();
    let node = dir.path().join("reused-first-open");
    let old_path = dir.path().join("old-first-open");
    std::fs::write(&node, []).unwrap();
    let ah = AsyncHaptic::new(GateRealSender(std::sync::Arc::clone(&gate)));
    ah.retarget(node.to_str().unwrap(), false);
    ah.click_feedback(64, 5, false).unwrap();
    let t0 = std::time::Instant::now();
    while !gate.state.lock().unwrap().0 {
        assert!(
            t0.elapsed() < std::time::Duration::from_secs(5),
            "worker never entered first send"
        );
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    // Worker holds the in-flight pulse past its generation check.
    ah.retire_session();
    std::fs::rename(&node, &old_path).unwrap();
    std::fs::write(&node, []).unwrap();
    ah.retarget(node.to_str().unwrap(), false);
    {
        let mut state = gate.state.lock().unwrap();
        state.1 = true;
        gate.cvar.notify_all();
    }
    drop(ah);
    let replacement = std::fs::read(&node).unwrap();
    assert!(
        replacement.is_empty(),
        "retired first send must not touch the reused pathname: {replacement:02x?}"
    );
    let old_bytes = std::fs::read(&old_path).unwrap();
    assert_eq!(
        old_bytes,
        &vibration_report(64, 5, false)[1..],
        "in-flight first send completes only on the old endpoint"
    );
}

#[test]
fn haptic_route_prepared_commits_same_session() {
    // F3 prepared route path: prepare (open) outside all live locks,
    // then commit generation-fenced without I/O. Pending pulses move
    // to the corrected endpoint; generation unchanged; in-flight keeps
    // the old endpoint.
    let dir = tempfile::tempdir().unwrap();
    let old = dir.path().join("old");
    let corrected = dir.path().join("corrected");
    std::fs::write(&old, []).unwrap();
    std::fs::write(&corrected, []).unwrap();
    let gate = GateHaptic::new_closed();
    let ah = AsyncHaptic::new(gate.clone());
    ah.retarget(old.to_str().unwrap(), false);
    let gen = ah.generation();
    ah.click_feedback(64, 5, false).unwrap();
    gate.wait_entered(1);
    ah.click_feedback(64, 7, false).unwrap();
    ah.release_feedback(64, false).unwrap();
    assert_eq!(ah.pending(), 2);
    // Prepare outside any proxy/queue lock (fast here; gated slow-open
    // placement is covered by the io evidence run).
    let (_, bt) = ah.current_routing();
    let prepared = HapticTarget::prepare(corrected.to_str().unwrap(), bt);
    assert!(ah.update_route_prepared(prepared, gen));
    assert_eq!(ah.generation(), gen, "route commit must not retire");
    assert_eq!(ah.pending(), 2, "route commit must not drop");
    gate.open();
    gate.wait_executed(3);
    drop(ah);
    let got = gate.executed();
    assert_eq!(
        got,
        vec![
            (old.to_str().unwrap().to_string(), false, true, 64, 5, false),
            (
                corrected.to_str().unwrap().to_string(),
                false,
                true,
                64,
                7,
                false
            ),
            (
                corrected.to_str().unwrap().to_string(),
                false,
                false,
                64,
                0,
                false
            ),
        ],
        "prepared route missed: {got:?}"
    );
}

#[test]
fn haptic_route_prepared_retries_failed_open_on_same_node() {
    let dir = tempfile::tempdir().unwrap();
    let node = dir.path().join("hidraw-late");
    let node = node.to_str().unwrap();
    let ah = AsyncHaptic::new(RealHaptic::new());
    ah.retarget(node, false);
    assert!(ah.endpoint_degraded(), "missing node degrades");
    let gen = ah.generation();
    assert!(
        !ah.update_route_prepared(HapticTarget::prepare(node, false), gen),
        "a still-failing open changes nothing"
    );
    std::fs::write(node, []).unwrap();
    assert!(ah.update_route_prepared(HapticTarget::prepare(node, false), gen));
    assert!(!ah.endpoint_degraded());
    assert!(
        !ah.update_route_prepared(HapticTarget::prepare(node, false), gen),
        "a working endpoint is never replaced by the same route"
    );
}

#[test]
fn haptic_route_prepared_fence_discards_stale() {
    // F3 generation fence: a correction prepared before a retire must
    // not clobber the new session's endpoint, generation, or mode.
    let dir = tempfile::tempdir().unwrap();
    let old = dir.path().join("old");
    let late = dir.path().join("late");
    let fresh = dir.path().join("fresh");
    for node in [&old, &late, &fresh] {
        std::fs::write(node, []).unwrap();
    }
    let ah = AsyncHaptic::new(RealHaptic::new());
    ah.retarget(old.to_str().unwrap(), false);
    let baseline = ah.generation();
    let (_, bt) = ah.current_routing();
    assert!(!bt);
    let prepared = HapticTarget::prepare(late.to_str().unwrap(), bt);
    ah.retire_session();
    ah.retarget(fresh.to_str().unwrap(), true);
    let generation = ah.generation();
    assert!(!ah.update_route_prepared(prepared, baseline));
    assert_eq!(ah.generation(), generation);
    // Prepared endpoint discarded; new session intact with its own fd.
    let target = ah.shared.state.lock().unwrap().target.clone();
    assert_eq!(target.node, fresh.to_str().unwrap());
    assert!(target.bluetooth);
    use std::os::unix::fs::MetadataExt;
    assert_eq!(
        target.try_clone_file().unwrap().metadata().unwrap().ino(),
        std::fs::metadata(&fresh).unwrap().ino()
    );
    drop(ah);
}

#[test]
fn disposal_pool_startup_failure_degrades_explicitly() {
    // F3 failure path: a cleanup worker that cannot start must deny
    // admission deterministically (mock spawner, no host limit
    // changes). Queue/pump/Drop work stays bounded on the degraded
    // file-less target; nothing closes synchronously on the caller.
    let failing =
        |_job: Box<dyn FnOnce() + Send + 'static>| -> std::io::Result<std::thread::JoinHandle<()>> {
            Err(std::io::Error::new(
                std::io::ErrorKind::ResourceBusy,
                "mock closer spawn failure",
            ))
        };
    assert!(
        DisposalPool::<std::fs::File>::start(2, failing).is_err(),
        "worker setup failure must be an explicit error, never silent"
    );
    // Degraded target keeps routing identity but acquires nothing.
    let target = HapticTarget::degraded("/dev/hidraw9", false);
    assert_eq!(target.node, "/dev/hidraw9");
    assert!(target.try_clone_file().is_none());
    // Queue lifecycle on file-less targets stays prompt and bounded.
    let gate = GateHaptic::new_closed();
    let ah = AsyncHaptic::new(gate.clone());
    ah.retarget_prepared(target);
    ah.click_feedback(64, 5, false).unwrap();
    gate.wait_entered(1);
    let t0 = std::time::Instant::now();
    ah.retire_session();
    assert_eq!(ah.pending(), 0);
    gate.open();
    gate.wait_executed(1);
    drop(ah);
    assert!(
        t0.elapsed() < std::time::Duration::from_secs(5),
        "degraded retire/Drop must stay bounded"
    );
}

#[test]
fn disposal_pool_capacity_bounds_outstanding() {
    // F3 capacity: reserve-before-open bounds simultaneous items;
    // handoff never blocks even while the closer is stuck in a slow
    // close (mock slow Drop, no shim); slots recycle after the close.
    struct SlowClose {
        gate: Arc<(Mutex<bool>, Condvar)>,
    }
    impl Drop for SlowClose {
        fn drop(&mut self) {
            let mut open = self.gate.0.lock().unwrap();
            while !*open {
                open = self.gate.1.wait(open).unwrap();
            }
        }
    }
    let pool = DisposalPool::start(2, |job| {
        std::thread::Builder::new()
            .name("ltd-test-closer".into())
            .spawn(job)
    })
    .unwrap();
    let gate = Arc::new((Mutex::new(false), Condvar::new()));
    let r1 = pool.reserve();
    let r2 = pool.reserve();
    assert!(r1.is_some() && r2.is_some());
    assert!(
        pool.reserve().is_none(),
        "third reservation past cap must deny, never block"
    );
    r1.unwrap().disarm();
    r2.unwrap().disarm();
    // Nonblocking handoff of both reserved items while closes stall.
    let t0 = std::time::Instant::now();
    pool.handoff(SlowClose {
        gate: Arc::clone(&gate),
    });
    pool.handoff(SlowClose {
        gate: Arc::clone(&gate),
    });
    assert!(
        t0.elapsed() < std::time::Duration::from_millis(250),
        "handoff must not wait for the stuck closer"
    );
    assert_eq!(pool.live.load(Ordering::SeqCst), 2);
    // Stuck closer holds both; capacity stays denied (bounded).
    std::thread::sleep(std::time::Duration::from_millis(50));
    assert!(pool.reserve().is_none());
    assert_eq!(pool.live.load(Ordering::SeqCst), 2);
    // Release: the single worker closes both, slots recycle.
    {
        let mut open = gate.0.lock().unwrap();
        *open = true;
        gate.1.notify_all();
    }
    let t0 = std::time::Instant::now();
    while pool.live.load(Ordering::SeqCst) != 0 {
        assert!(
            t0.elapsed() < std::time::Duration::from_secs(5),
            "slots must recycle after the close"
        );
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    assert!(pool.reserve().is_some());
}

#[test]
fn async_haptic_explicit_shutdown_drains_and_is_idempotent() {
    // Orderly shutdown drains the queued trailing pulses before
    // returning, then tolerates repeats and drop without hanging.
    let rec = Arc::new(FakeHaptic::new());
    let mut ah = AsyncHaptic::new(SharedHaptic(Arc::clone(&rec)));
    ah.click_feedback(64, 5, false).unwrap();
    ah.release_feedback(64, false).unwrap();
    ah.shutdown(std::time::Duration::from_secs(5));
    assert_eq!(rec.calls.lock().unwrap().as_slice(), &[(64, 5, false)]);
    assert_eq!(rec.releases.lock().unwrap().as_slice(), &[(64, false)]);
    // Idempotent: worker already gone, returns immediately.
    ah.shutdown(std::time::Duration::from_millis(10));
    drop(ah);
}

#[test]
fn async_haptic_shutdown_is_bounded_when_worker_stalls() {
    // A wedged actuator (firmware round-trip never returns) must not
    // hang shutdown: the worker detaches after the bound.
    struct StallHaptic {
        gate: Arc<(Mutex<bool>, std::sync::Condvar)>,
    }
    impl HapticSender for StallHaptic {
        fn click_feedback(&self, _: u8, _: u8, _: bool) -> Result<()> {
            let (lock, cvar) = &*self.gate;
            let mut open = lock.lock().unwrap();
            while !*open {
                open = cvar.wait(open).unwrap();
            }
            Ok(())
        }
        fn release_feedback(&self, _: u8, _: bool) -> Result<()> {
            Ok(())
        }
    }
    let gate = Arc::new((Mutex::new(false), std::sync::Condvar::new()));
    let mut ah = AsyncHaptic::new(StallHaptic {
        gate: Arc::clone(&gate),
    });
    ah.click_feedback(64, 5, false).unwrap();
    let t0 = std::time::Instant::now();
    ah.shutdown(std::time::Duration::from_millis(50));
    assert!(
        t0.elapsed() < std::time::Duration::from_secs(5),
        "shutdown must give up on a stalled worker: {:?}",
        t0.elapsed()
    );
    // Release the detached worker so it exits on its own.
    let (lock, cvar) = &*gate;
    *lock.lock().unwrap() = true;
    cvar.notify_all();
}

#[test]
fn async_haptic_post_shutdown_calls_fail_fast_without_actuator_work() {
    // Closed queue admits nothing: after shutdown, calls return promptly
    // with an error (the proxy owes no up-pulse) and no actuator send
    // runs — no synchronous fallback on the caller, no reopen. Input
    // callbacks must never run firmware I/O.
    let rec = Arc::new(FakeHaptic::new());
    let mut ah = AsyncHaptic::new(SharedHaptic(Arc::clone(&rec)));
    ah.click_feedback(64, 5, false).unwrap();
    ah.release_feedback(64, false).unwrap();
    ah.shutdown(std::time::Duration::from_secs(5));
    let calls = rec.calls.lock().unwrap().len();
    let releases = rec.releases.lock().unwrap().len();
    let t0 = std::time::Instant::now();
    assert!(ah.click_feedback(70, 6, true).is_err());
    assert!(ah.release_feedback(70, true).is_err());
    assert!(
        t0.elapsed() < std::time::Duration::from_secs(1),
        "post-shutdown calls must not block: {:?}",
        t0.elapsed()
    );
    assert_eq!(
        rec.calls.lock().unwrap().len(),
        calls,
        "no actuator down-pulse may run after shutdown"
    );
    assert_eq!(
        rec.releases.lock().unwrap().len(),
        releases,
        "no actuator release may run after shutdown"
    );
}
