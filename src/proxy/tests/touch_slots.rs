//! Wire-level lifetime regressions: no host devices or compositor required.
use super::*;

fn tracking_changes(events: &[(u16, u16, i32)]) -> Vec<(i32, i32)> {
    let mut slot = 0;
    let mut changes = Vec::new();
    for &(ty, code, value) in events {
        if ty == EV_ABS && code == ABS_MT_SLOT {
            slot = value;
        } else if ty == EV_ABS && code == ABS_MT_TRACKING_ID {
            changes.push((slot, value));
        }
    }
    changes
}

#[test]
fn hovering_tappers_never_restart_the_resting_finger() {
    // The recorded failure: [7] -> [6 hover, 7] -> [5 hover, 6 hover,
    // 7, 10 hover]. Positional slots turned the held finger into a 10 ms
    // tap before the newcomers even touched down. Cover 2 and 3 tappers,
    // their activation, report reordering, liftoff and disappearing blocks.
    for extras in [&[4, 6][..], &[6, 5, 10][..]] {
        let held = finger(7, 9, 100, 200);
        let mut contacts = vec![held];
        let mut frames = vec![contacts.clone()];
        for &id in extras {
            let mut hover = finger(id, 0, i32::from(id) * 100, 0);
            hover.contact = false;
            contacts.push(hover);
            contacts.sort_by_key(|f| f.id);
            frames.push(contacts.clone());
        }
        for f in &mut contacts {
            f.contact = true;
        }
        frames.push(contacts.clone());
        contacts.reverse();
        frames.push(contacts.clone());
        for f in &mut contacts {
            if f.id != 7 {
                f.contact = false;
            }
        }
        frames.push(contacts.clone());
        for &id in extras {
            contacts.retain(|f| f.id != id);
            frames.push(contacts.clone());
        }
        let n = frames.len();
        let sinks = TestSinks::new();
        let haptic = Arc::new(FakeHaptic::new());
        let script = frames.into_iter().map(|f| Ok(Some(frame(f, 0)))).collect();
        let mut px = drive_ready_proxy(&sinks, &haptic, script);
        let cfg = Config::default();
        let t0 = std::time::Instant::now();
        let mut starts = 0;
        for i in 0..n {
            let mark = wire_events(&sinks.pointer).len();
            // The resting touch has exceeded libinput's 180 ms timeout;
            // successive hovering arrivals are then just 10 ms apart.
            let ms = if i == 0 { 0 } else { 500 + (i as u64 - 1) * 10 };
            px.handle_frame_at(&cfg, t0 + std::time::Duration::from_millis(ms))
                .unwrap();
            let events = wire_events(&sinks.pointer);
            for (slot, id) in tracking_changes(&events[mark..]) {
                if slot == 0 {
                    assert!(id >= 0, "resting finger ended in frame {i}: {events:?}");
                    starts += 1;
                    assert_eq!(starts, 1, "resting finger restarted in frame {i}");
                }
            }
            // The resting position must still be delivered to its original
            // slot, even when it is last in the report or others lift.
            assert!(events[mark..].windows(2).any(|w| {
                w[0] == (EV_ABS, ABS_MT_SLOT, 0)
                    && (w[1] == (EV_ABS, ABS_MT_POSITION_X, 100) || w[1].1 == ABS_MT_TRACKING_ID)
            }));
        }
        assert_eq!(starts, 1);
        assert_eq!(key_values(&sinks.pointer, BTN_TOUCH), vec![1; n]);
        assert_eq!(key_values(&sinks.pointer, BTN_TOOL_FINGER).last(), Some(&1));
        assert!(!sinks.pointer.has(EV_KEY, BTN_LEFT, 1));
        assert!(haptic.calls.lock().unwrap().is_empty());
    }
}

#[test]
fn reordered_contacts_keep_their_slots_and_positions() {
    let sinks = TestSinks::new();
    let haptic = Arc::new(FakeHaptic::new());
    let a = finger(7, 9, 100, 200);
    let b = finger(2, 9, 300, 400);
    let frames = vec![
        Ok(Some(frame(vec![a, b], 0))),
        Ok(Some(frame(vec![b, a], 0))),
        // Removing the first report contact must not compact the survivor.
        Ok(Some(frame(vec![b], 0))),
    ];
    let mut px = drive_ready_proxy(&sinks, &haptic, frames);
    let cfg = Config::default();
    px.handle_frame(&cfg).unwrap();
    let mark = wire_events(&sinks.pointer).len();
    px.handle_frame(&cfg).unwrap();
    let events = wire_events(&sinks.pointer);
    let update = &events[mark..];
    assert!(tracking_changes(update).is_empty());
    assert!(update
        .windows(2)
        .any(|w| { w == [(EV_ABS, ABS_MT_SLOT, 1), (EV_ABS, ABS_MT_POSITION_X, 300)] }));
    assert!(update
        .windows(2)
        .any(|w| { w == [(EV_ABS, ABS_MT_SLOT, 0), (EV_ABS, ABS_MT_POSITION_X, 100)] }));
    let mark = events.len();
    px.handle_frame(&cfg).unwrap();
    assert_eq!(
        tracking_changes(&wire_events(&sinks.pointer)[mark..]),
        vec![(0, -1)]
    );
}

#[test]
fn reused_hardware_id_starts_a_fresh_tracking_lifetime() {
    for disappearance in [false, true] {
        let sinks = TestSinks::new();
        let haptic = Arc::new(FakeHaptic::new());
        let held = finger(7, 9, 100, 200);
        let mut up = held;
        up.contact = false;
        up.pressure = 0;
        let frames = vec![
            Ok(Some(frame(vec![held], 0))),
            Ok(Some(frame(
                if disappearance { vec![] } else { vec![up] },
                0,
            ))),
            Ok(Some(frame(vec![held], 0))),
        ];
        let mut px = drive_ready_proxy(&sinks, &haptic, frames);
        for _ in 0..3 {
            px.handle_frame(&Config::default()).unwrap();
        }
        let changes = tracking_changes(&wire_events(&sinks.pointer));
        assert_eq!(changes.len(), 3);
        assert_eq!(changes[1], (changes[0].0, -1));
        assert!(changes[0].1 >= 0 && changes[2].1 >= 0);
        assert_ne!(changes[0].1, changes[2].1);
    }
}

#[test]
fn tracking_id_wrap_skips_ids_of_contacts_still_held() {
    let sinks = TestSinks::new();
    let haptic = Arc::new(FakeHaptic::new());
    let a = finger(7, 9, 100, 200);
    let b = finger(6, 9, 300, 400);
    let c = finger(5, 9, 500, 600);
    let frames = vec![
        Ok(Some(frame(vec![a], 0))),
        Ok(Some(frame(vec![a, b], 0))),
        Ok(Some(frame(vec![a, b, c], 0))),
    ];
    let mut px = drive_ready_proxy(&sinks, &haptic, frames);
    px.next_tracking_id = u16::MAX;
    px.handle_frame(&Config::default()).unwrap();
    px.handle_frame(&Config::default()).unwrap();
    // Simulate the counter wrapping again while both contacts remain down.
    px.next_tracking_id = u16::MAX;
    px.handle_frame(&Config::default()).unwrap();
    assert_eq!(
        tracking_changes(&wire_events(&sinks.pointer)),
        vec![(0, 65535), (1, 0), (2, 1)]
    );
}

#[test]
fn contact_replacement_uses_an_already_free_slot_when_available() {
    let sinks = TestSinks::new();
    let haptic = Arc::new(FakeHaptic::new());
    let frames = vec![
        Ok(Some(frame(vec![finger(7, 9, 100, 200)], 0))),
        Ok(Some(frame(vec![finger(8, 9, 300, 400)], 0))),
    ];
    let mut px = drive_ready_proxy(&sinks, &haptic, frames);
    px.handle_frame(&Config::default()).unwrap();
    let mark = wire_events(&sinks.pointer).len();
    px.handle_frame(&Config::default()).unwrap();
    let changes = tracking_changes(&wire_events(&sinks.pointer)[mark..]);
    assert_eq!(changes.len(), 2);
    assert_eq!(changes[0], (0, -1));
    assert!(changes[1].0 != changes[0].0 && changes[1].1 >= 0);
}

#[test]
fn spoof_changes_keep_the_real_finger_and_end_only_added_contacts() {
    // A resting finger must survive a spoof start and end with one tracking
    // ID and no position step: an end+begin under a quick press can read as
    // a tap. Id 1 once collided with a synthetic id; check it and another.
    for id in [7, 1] {
        spoof_changes_keep_the_real_finger_for(id);
    }
}

fn slot_x(events: &[(u16, u16, i32)], want: i32) -> Vec<i32> {
    let mut slot = 0;
    let mut xs = Vec::new();
    for &(ty, code, value) in events {
        if ty == EV_ABS && code == ABS_MT_SLOT {
            slot = value;
        } else if ty == EV_ABS && code == ABS_MT_POSITION_X && slot == want {
            xs.push(value);
        }
    }
    xs
}

fn spoof_changes_keep_the_real_finger_for(id: u8) {
    let sinks = TestSinks::new();
    let haptic = Arc::new(FakeHaptic::new());
    let frames = (0..4)
        .map(|_| Ok(Some(frame(vec![finger(id, 9, 100, 200)], 0))))
        .collect();
    let mut px = drive_ready_proxy(&sinks, &haptic, frames);
    let mut cfg = Config::default();
    px.handle_frame(&cfg).unwrap();
    let mut step = |cfg: &Config| {
        let mark = wire_events(&sinks.pointer).len();
        px.handle_frame(cfg).unwrap();
        tracking_changes(&wire_events(&sinks.pointer)[mark..])
    };
    cfg.spoof.slide.insert(1, 3);
    let changes = step(&cfg);
    assert_eq!(changes.len(), 2, "{changes:?}");
    assert!(changes.iter().all(|&(slot, tid)| slot != 0 && tid >= 0));
    cfg.spoof.slide.insert(1, 2);
    assert_eq!(step(&cfg), vec![(2, -1)]);
    cfg.spoof.slide.clear();
    assert_eq!(step(&cfg), vec![(1, -1)]);
    assert_eq!(key_values(&sinks.pointer, BTN_TOOL_FINGER).last(), Some(&1));
    let xs = slot_x(&wire_events(&sinks.pointer), 0);
    assert!(xs.iter().all(|&x| x == xs[0]), "slot 0 stepped: {xs:?}");
}

/// Feed `frames` with one config, returning each frame's tracking changes.
fn run_spoof(cfg: &Config, frames: Vec<Vec<FingerContact>>) -> Vec<Vec<(i32, i32)>> {
    let sinks = TestSinks::new();
    let haptic = Arc::new(FakeHaptic::new());
    let n = frames.len();
    let script = frames.into_iter().map(|f| Ok(Some(frame(f, 0)))).collect();
    let mut px = drive_ready_proxy(&sinks, &haptic, script);
    let mut changes = Vec::new();
    for _ in 0..n {
        let mark = wire_events(&sinks.pointer).len();
        px.handle_frame(cfg).unwrap();
        changes.push(tracking_changes(&wire_events(&sinks.pointer)[mark..]));
    }
    changes
}

#[test]
fn spoof_down_survives_report_reorder() {
    // `2 = 1` hides one finger. The resting touch's slot passes to the
    // emitted contact when a lower-id finger lands or the report reorders
    // (an end+begin while both stay down could read as a tap).
    let mut cfg = Config::default();
    cfg.spoof.slide.insert(2, 1);
    let (a, b) = (finger(3, 9, 100, 200), finger(5, 9, 400, 200));
    let changes = run_spoof(&cfg, vec![vec![b], vec![a, b], vec![b, a]]);
    assert_eq!(changes[0].len(), 1, "one emitted touch: {changes:?}");
    assert!(
        changes[1].is_empty() && changes[2].is_empty(),
        "{changes:?}"
    );
}

#[test]
fn spoof_up_keeps_every_real_finger() {
    // `2 = 3` adds one contact; both real touches' slots continue.
    let mut cfg = Config::default();
    let (a, b) = (finger(3, 9, 100, 200), finger(5, 9, 400, 200));
    cfg.spoof.slide.insert(2, 3);
    let sinks = TestSinks::new();
    let haptic = Arc::new(FakeHaptic::new());
    let script = (0..2).map(|_| Ok(Some(frame(vec![a, b], 0)))).collect();
    let mut px = drive_ready_proxy(&sinks, &haptic, script);
    px.handle_frame(&Config::default()).unwrap();
    let mark = wire_events(&sinks.pointer).len();
    px.handle_frame(&cfg).unwrap();
    let changes = tracking_changes(&wire_events(&sinks.pointer)[mark..]);
    assert_eq!(
        changes.len(),
        1,
        "only the added contact begins: {changes:?}"
    );
    assert!(changes[0].1 >= 0);
}

#[test]
fn spoof_added_contact_starts_beside_the_carried_one() {
    // At 200% speed the carried finger's emitted X drifts from raw; an added
    // contact must keep the pattern spacing, not start at raw.
    let mut cfg = Config::default();
    cfg.pointer.speed = 200;
    let frames = vec![
        vec![finger(7, 9, 0, 0)],
        vec![finger(7, 9, 500, 0)],
        vec![finger(7, 9, 500, 0)],
    ];
    let sinks = TestSinks::new();
    let haptic = Arc::new(FakeHaptic::new());
    let script = frames.into_iter().map(|f| Ok(Some(frame(f, 0)))).collect();
    let mut px = drive_ready_proxy(&sinks, &haptic, script);
    px.handle_frame(&cfg).unwrap();
    px.handle_frame(&cfg).unwrap();
    cfg.spoof.slide.insert(1, 2);
    px.handle_frame(&cfg).unwrap();
    let events = wire_events(&sinks.pointer);
    let (x0, x1) = (slot_x(&events, 0), slot_x(&events, 1));
    assert_eq!(x0, vec![0, 1000, 1000], "carried finger never steps");
    assert_eq!(x1.len(), 1);
    assert_eq!(
        (x1[0] - x0[2]).abs(),
        2 * clicks::SPOOF_PAIR_DX,
        "{x0:?} {x1:?}"
    );
}

/// Last emitted MT position per slot.
fn slot_positions(events: &[(u16, u16, i32)]) -> HashMap<i32, (i32, i32)> {
    let mut slot = 0;
    let mut pos: HashMap<i32, (i32, i32)> = HashMap::new();
    for &(ty, code, value) in events {
        match (ty, code) {
            (EV_ABS, ABS_MT_SLOT) => slot = value,
            (EV_ABS, ABS_MT_POSITION_X) => pos.entry(slot).or_default().0 = value,
            (EV_ABS, ABS_MT_POSITION_Y) => pos.entry(slot).or_default().1 = value,
            _ => {}
        }
    }
    pos
}

/// Feed `frames` with one config, returning each frame's slot positions.
fn spoof_positions(cfg: &Config, frames: Vec<Vec<FingerContact>>) -> Vec<HashMap<i32, (i32, i32)>> {
    let sinks = TestSinks::new();
    let haptic = Arc::new(FakeHaptic::new());
    let n = frames.len();
    let script = frames.into_iter().map(|f| Ok(Some(frame(f, 0)))).collect();
    let mut px = drive_ready_proxy(&sinks, &haptic, script);
    (0..n)
        .map(|_| {
            px.handle_frame(cfg).unwrap();
            slot_positions(&wire_events(&sinks.pointer))
        })
        .collect()
}

#[test]
fn spoof_pattern_points_keep_their_slots_after_slot_reuse() {
    // `2 = 3`: B keeps slot 1 while C and D lift, then A lands and fills
    // the freed slots. Identical later reports must not swap pattern points.
    let mut cfg = Config::default();
    cfg.spoof.slide.insert(2, 3);
    let (a, b, c, d) = (
        finger(1, 9, 100, 200),
        finger(2, 9, 400, 200),
        finger(3, 9, 700, 200),
        finger(4, 9, 1000, 200),
    );
    let pos = spoof_positions(&cfg, vec![vec![c, b, d], vec![b], vec![b, a], vec![b, a]]);
    assert_eq!(pos[2], pos[3]);
}

#[test]
fn spoof_contacts_do_not_jump_when_a_real_finger_lands() {
    // `1 = 3`, `2 = 3` at 200%: B landing moves the real centroid but the
    // spoofed count stays 3; the emitted pattern must not step.
    let mut cfg = Config::default();
    cfg.pointer.speed = 200;
    cfg.spoof.slide.insert(1, 3);
    cfg.spoof.slide.insert(2, 3);
    let a = finger(1, 9, 0, 0);
    let b = finger(2, 9, 1000, 0);
    let pos = spoof_positions(&cfg, vec![vec![a], vec![a, b]]);
    assert_eq!(pos[0], pos[1]);
}

#[test]
fn spoof_pattern_shifts_inward_as_a_group_at_the_edge() {
    // At 200% the carried finger clamps at the right edge; added contacts
    // must not clamp onto each other (`1 = 2` and the ring of `1 = 4`).
    for (want, raw) in [
        (2u16, vec![(-18, 0), (18, 0)]),
        (4, vec![(0, -24), (24, 0), (0, 24), (-24, 0)]),
    ] {
        let mut cfg = Config::default();
        cfg.pointer.speed = 200;
        let sinks = TestSinks::new();
        let haptic = Arc::new(FakeHaptic::new());
        let script = [0, 2500, 2500]
            .into_iter()
            .map(|x| Ok(Some(frame(vec![finger(7, 9, x, 0)], 0))))
            .collect();
        let mut px = drive_ready_proxy(&sinks, &haptic, script);
        px.handle_frame(&cfg).unwrap();
        px.handle_frame(&cfg).unwrap();
        cfg.spoof.slide.insert(1, want);
        px.handle_frame(&cfg).unwrap();
        let pos = slot_positions(&wire_events(&sinks.pointer));
        let pts: Vec<(i32, i32)> = (0..want as i32).map(|slot| pos[&slot]).collect();
        let max_x = pts.iter().map(|p| p.0).max().unwrap();
        assert_eq!(max_x, POSITION_MAX_X, "{pts:?}");
        for (p, r) in pts.iter().zip(&raw) {
            assert_eq!(
                (p.0 - pts[0].0, p.1 - pts[0].1),
                (r.0 - raw[0].0, r.1 - raw[0].1),
                "{pts:?}"
            );
        }
    }
}

#[test]
fn spoof_count_changes_emit_the_compact_pattern() {
    // Continuing slots move onto the new pattern when the count changes:
    // two far-apart fingers entering `2 = 3` form the small ring, and a
    // `1 = 3` to `1 = 2` resize becomes the horizontal pair.
    let mut cfg = Config::default();
    let (a, b) = (finger(1, 9, -1000, 0), finger(2, 9, 1000, 0));
    let sinks = TestSinks::new();
    let haptic = Arc::new(FakeHaptic::new());
    let script = (0..2).map(|_| Ok(Some(frame(vec![a, b], 0)))).collect();
    let mut px = drive_ready_proxy(&sinks, &haptic, script);
    px.handle_frame(&cfg).unwrap();
    cfg.spoof.slide.insert(2, 3);
    px.handle_frame(&cfg).unwrap();
    let pos = slot_positions(&wire_events(&sinks.pointer));
    let pts: Vec<(i32, i32)> = (0..3).map(|slot| pos[&slot]).collect();
    for p in &pts {
        for q in &pts {
            assert!(
                (p.0 - q.0).abs() <= 2 * clicks::SPOOF_RING_RADIUS,
                "{pts:?}"
            );
            assert!(
                (p.1 - q.1).abs() <= 2 * clicks::SPOOF_RING_RADIUS,
                "{pts:?}"
            );
        }
    }

    let mut cfg = Config::default();
    cfg.spoof.slide.insert(1, 3);
    let sinks = TestSinks::new();
    let script = (0..2)
        .map(|_| Ok(Some(frame(vec![finger(1, 9, 0, 0)], 0))))
        .collect();
    let mut px = drive_ready_proxy(&sinks, &haptic, script);
    px.handle_frame(&cfg).unwrap();
    cfg.spoof.slide.insert(1, 2);
    px.handle_frame(&cfg).unwrap();
    let pos = slot_positions(&wire_events(&sinks.pointer));
    assert_eq!(pos[&1].0 - pos[&0].0, 2 * clicks::SPOOF_PAIR_DX, "{pos:?}");
    assert_eq!(pos[&1].1, pos[&0].1, "{pos:?}");
}

/// Feed `frames` with one config each, returning the slot positions the
/// last frame emitted.
fn last_frame_positions(script: Vec<(Config, Vec<FingerContact>)>) -> Vec<(i32, i32)> {
    let sinks = TestSinks::new();
    let haptic = Arc::new(FakeHaptic::new());
    let frames = script
        .iter()
        .map(|(_, f)| Ok(Some(frame(f.clone(), 0))))
        .collect();
    let mut px = drive_ready_proxy(&sinks, &haptic, frames);
    let mut mark = 0;
    for (cfg, _) in &script {
        mark = wire_events(&sinks.pointer).len();
        px.handle_frame(cfg).unwrap();
    }
    let mut pts: Vec<(i32, i32)> = slot_positions(&wire_events(&sinks.pointer)[mark..])
        .into_values()
        .collect();
    pts.sort();
    pts
}

#[test]
fn spoof_same_count_changes_use_main_geometry() {
    // `1 = 2`: lifting one of two far-apart fingers emits the compact pair,
    // and landing a second finger exposes both real positions.
    let mut cfg = Config::default();
    cfg.spoof.slide.insert(1, 2);
    let (a, b) = (finger(7, 9, -1000, 0), finger(8, 9, 1000, 0));
    let pts = last_frame_positions(vec![(cfg.clone(), vec![a, b]), (cfg.clone(), vec![a])]);
    assert_eq!(pts, vec![(-1018, 0), (-982, 0)]);
    let pts = last_frame_positions(vec![(cfg.clone(), vec![a]), (cfg, vec![a, b])]);
    assert_eq!(pts, vec![(-1000, 0), (1000, 0)]);
}

#[test]
fn spoof_exit_restores_the_hidden_fingers_scaled_spacing() {
    // 200% pinch: real X -350/+350 emit -200/+200. A third finger briefly
    // entering `3 = 4` (or `3 = 1`, which releases a hidden finger's slot)
    // must not change that spacing once it lifts.
    for spoofed in [4, 1] {
        let mut cfg = Config::default();
        cfg.pointer.speed = 200;
        cfg.spoof.slide.insert(3, spoofed);
        let (a, b) = (finger(1, 9, -350, 0), finger(2, 9, 350, 0));
        let pts = last_frame_positions(vec![
            (
                cfg.clone(),
                vec![finger(1, 9, -500, 0), finger(2, 9, 500, 0)],
            ),
            (cfg.clone(), vec![a, b]),
            (cfg.clone(), vec![a, b, finger(3, 9, 0, 0)]),
            (cfg, vec![a, b]),
        ]);
        assert_eq!(pts, vec![(-200, 0), (200, 0)], "3 = {spoofed}");
    }
}

#[test]
fn spoof_exit_anchors_newly_exposed_fingers_at_raw() {
    // `2 = 1`: ID 7 lands under the spoof; disabling it exposes 7 at its
    // real position next to 8, not pinned beside the carried point.
    let mut cfg = Config::default();
    cfg.spoof.slide.insert(2, 1);
    let (a, b) = (finger(7, 9, -3000, 0), finger(8, 9, 3000, 0));
    let pts = last_frame_positions(vec![
        (cfg.clone(), vec![b]),
        (cfg, vec![a, b]),
        (Config::default(), vec![a, b]),
    ]);
    assert_eq!(pts, vec![(-3000, 0), (3000, 0)]);
}

#[test]
fn spoof_exit_applies_motion_made_while_hidden() {
    // A spoof held by a click (`2 = 3` while pressed, same path as a config
    // switch): a pinch made under it shows once it ends. `1 = 2`: 7 moves
    // while hidden, then 8 lands again.
    let (a, b) = (finger(7, 9, -1000, 0), finger(8, 9, 1000, 0));
    let (a2, b2) = (finger(7, 9, -50, 0), finger(8, 9, 50, 0));
    let mut held = Config::default();
    held.spoof.slide.insert(2, 3);
    let pts = last_frame_positions(vec![
        (Config::default(), vec![a, b]),
        (held.clone(), vec![a, b]),
        (held, vec![a2, b2]),
        (Config::default(), vec![a2, b2]),
    ]);
    assert_eq!(pts, vec![(-50, 0), (50, 0)]);

    let mut cfg = Config::default();
    cfg.spoof.slide.insert(1, 2);
    let pts = last_frame_positions(vec![
        (cfg.clone(), vec![a, b]),
        (cfg.clone(), vec![a]),
        (cfg.clone(), vec![finger(7, 9, 0, 0)]),
        (cfg, vec![finger(7, 9, 0, 0), b]),
    ]);
    assert_eq!(pts, vec![(0, 0), (1000, 0)]);
}
