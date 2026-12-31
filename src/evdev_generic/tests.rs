use super::fixture::*;
use super::*;

fn config(press: u32, release: u32, force: u32) -> TouchpadConfig {
    TouchpadConfig {
        device: "auto".to_string(),
        press_pressure: press,
        release_pressure: release,
        force_pressure: force,
        ..TouchpadConfig::default()
    }
}

/// A pad past its first state read, which found nothing touching.
fn open(node: &Node, device: &Device, cfg: &TouchpadConfig) -> (EvdevPad<Node>, PadMirror) {
    let (mut pad, mirror) = EvdevPad::new(node.clone(), &pad_info(device), cfg).unwrap();
    assert!(pad.has_pending_frame(), "state is read before any event");
    assert!(pad.poll_frame().unwrap().unwrap().fingers.is_empty());
    assert!(!pad.has_pending_frame());
    (pad, mirror)
}

fn next(pad: &mut EvdevPad<Node>) -> TouchFrame {
    pad.poll_frame().unwrap().expect("a frame")
}

fn positions(frame: &TouchFrame) -> Vec<(i32, i32)> {
    frame.fingers.iter().map(|f| (f.x, f.y)).collect()
}

#[test]
fn scan_keeps_compatible_touchpads_and_says_why_others_are_not_supported() {
    let with = |change: &dyn Fn(&mut Device)| {
        let mut device = l1_device();
        change(&mut device);
        device
    };
    for (what, device, expected) in [
        ("L0", l0_device(), Some(None)),
        ("L1", l1_device(), Some(None)),
        ("Intel MacBook", macbook_device(), Some(None)),
        (
            "Apple silicon MacBook",
            with(&|d| d.id = [0x1c, 0x05ac, 0x0341, 1]),
            Some(None),
        ),
        // Not touchpads at all.
        (
            "touchscreen",
            with(&|d| d.props = vec![INPUT_PROP_DIRECT]),
            None,
        ),
        ("tablet", with(&|d| d.keys.push(BTN_TOOL_PEN)), None),
        (
            "mouse",
            with(&|d| {
                d.keys = vec![BTN_LEFT, BTN_RIGHT, BTN_MIDDLE];
                d.abs.clear();
            }),
            None,
        ),
        ("virtual device", with(&|d| d.physical = false), None),
        (
            "Magic Trackpad",
            with(&|d| d.id = [0x03, 0x05ac, 0x0324, 1]),
            None,
        ),
        ("USB", with(&|d| d.id[0] = BUS_USB), Some(None)),
        ("Bluetooth", with(&|d| d.id[0] = BUS_BLUETOOTH), Some(None)),
        // A first-generation Magic Trackpad has no dedicated driver path.
        // Judge the capabilities reported by the kernel like any other pad.
        (
            "Magic Trackpad 1 with slots",
            with(&|d| d.id = [BUS_BLUETOOTH, 0x05ac, 0x030e, 1]),
            Some(None),
        ),
        (
            "unknown bus",
            with(&|d| d.id[0] = 0xff),
            Some(Some("bus 0xff")),
        ),
        (
            "combined keyboard",
            with(&|d| {
                d.id[0] = BUS_USB;
                d.keys.push(30);
            }),
            Some(Some("keyboard")),
        ),
        (
            "Bluetooth mirror",
            with(&|d| {
                d.id[0] = BUS_BLUETOOTH;
                d.physical = false;
            }),
            None,
        ),
        (
            "USB without slots",
            with(&|d| {
                d.id[0] = BUS_USB;
                d.abs.retain(|axis| *axis != ABS_MT_SLOT);
            }),
            Some(Some("type B")),
        ),
        (
            "pad with haptics of its own",
            with(&|d| d.props.push(INPUT_PROP_PRESSUREPAD)),
            Some(None),
        ),
        (
            "semi-mt",
            with(&|d| d.props.push(INPUT_PROP_SEMI_MT)),
            Some(Some("semi-mt")),
        ),
        (
            "type A",
            with(&|d| d.abs.retain(|axis| *axis != ABS_MT_SLOT)),
            Some(Some("type B")),
        ),
        (
            "single touch",
            with(&|d| d.abs = vec![ABS_X, ABS_Y]),
            Some(Some("type B")),
        ),
        (
            "no left button",
            with(&|d| d.keys.retain(|key| *key != BTN_LEFT)),
            Some(Some("left button")),
        ),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let found = scan(&sysfs(dir.path(), &[device])).pop();
        match (expected, found.map(|pad| pad.unsupported)) {
            (None, None) | (Some(None), Some(None)) => {}
            (Some(Some(reason)), Some(Some(actual))) if actual.contains(reason) => {}
            (expected, actual) => panic!("{what}: wanted {expected:?}, got {actual:?}"),
        }
    }
}

#[test]
fn opening_refuses_pads_that_do_not_track_every_finger() {
    for (slots, fits) in [(1, false), (2, false), (5, true), (16, true)] {
        let mut node = Node::new();
        node.slot_count = slots;
        let result = EvdevPad::new(node, &pad_info(&l0_device()), &config(0, 0, 0));
        assert_eq!(result.is_ok(), fits, "{slots} slots");
    }
}

#[test]
fn macbook_trackpads_are_known_and_their_size_too() {
    let mut spi = macbook_device();
    spi.name = "Apple SPI Touchpad";
    spi.id = [0x1c, 0x06cb, 0x0274, 0];
    let mut other = spi.clone();
    other.name = "SYNA8007:00 06CB:CD8C Touchpad";
    for (device, resolution, units_per_mm) in [
        (macbook_device(), 0, 95),
        (macbook_device(), 40, 40),
        (spi, 0, 95),
        // 3200 units over the 69 mm libinput assumes.
        (other, 0, 46),
    ] {
        let mut node = Node::new();
        node.resolution = resolution;
        let (pad, mirror) = open(&node, &device, &config(0, 0, 0));
        assert_eq!(pad.geometry().x.resolution, units_per_mm, "{}", device.name);
        assert!(
            mirror
                .axes
                .contains(&(ABS_MT_POSITION_X, 0, X_MAX, resolution)),
            "the desktop sees what the pad reports"
        );
    }
}

#[test]
fn fingers_just_above_a_macbook_trackpad_do_not_touch() {
    for (device, touching) in [
        (macbook_device(), [0, 1, 1, 0, 0, 1]),
        (l1_device(), [1; 6]),
    ] {
        let node = Node::new();
        let (mut pad, _) = open(&node, &device, &config(0, 0, 0));
        let mut events = land(0, 10, 100, 200);
        events.push(key(BTN_TOUCH, 1));
        for size in [150, 151, 130, 129, 150, 151] {
            events.extend([abs(ABS_MT_TOUCH_MAJOR, size), syn()]);
        }
        node.push(&events);
        let fingers = [(); 6].map(|()| next(&mut pad).fingers.len());
        assert_eq!(fingers, touching, "{}", device.name);
    }
}

#[test]
fn virtual_twin_repeats_the_pad_and_stays_a_clickpad() {
    let (_, l0) = open(&Node::new(), &l0_device(), &config(0, 0, 0));
    assert!(!l0.external);
    let mut usb = l0_device();
    usb.id[0] = BUS_USB;
    for (device, external) in [(usb, true), (macbook_device(), false)] {
        let (_, mirror) = open(&Node::new(), &device, &config(0, 0, 0));
        assert_eq!(mirror.external, external);
    }
    assert_eq!(l0.name, l0_device().name);
    assert_eq!(l0.id, l0_device().id);
    assert_eq!(l0.props, [INPUT_PROP_POINTER, INPUT_PROP_BUTTONPAD]);
    assert!(!l0.keys.contains(&BTN_RIGHT));
    assert!(l0.axes.contains(&(ABS_MT_POSITION_X, 0, X_MAX, 31)));
    assert!(l0.axes.contains(&(ABS_Y, 0, Y_MAX, 31)));
    assert!(!l0.axes.iter().any(|axis| axis.0 == ABS_MT_PRESSURE));

    // Thresholds outside the pad's range leave the physical click in charge.
    for cfg in [
        config(0, 0, 0),
        config(2000, 100, 0),
        config(200, 100, 2000),
    ] {
        let (pad, mirror) = open(&Node::new(), &l1_device(), &cfg);
        assert!(!pad.pressure_active(), "{cfg:?}");
        assert!(mirror.props.contains(&INPUT_PROP_BUTTONPAD), "{cfg:?}");
        assert!(mirror.axes.contains(&(ABS_MT_PRESSURE, 0, PRESSURE_MAX, 0)));
    }
    let (pad, mirror) = open(&Node::new(), &l1_device(), &config(200, 100, 0));
    assert!(pad.pressure_active() && !pad.force_active());
    assert_eq!(mirror.props, [INPUT_PROP_POINTER, INPUT_PROP_BUTTONPAD]);
    assert!(!mirror.keys.contains(&BTN_RIGHT) && !mirror.keys.contains(&BTN_MIDDLE));
}

#[test]
fn only_pads_with_host_haptics_have_a_default_click_force() {
    let mut no_property = haptic_device();
    no_property.props.pop();
    let mut no_effect = haptic_device();
    no_effect.haptic = false;
    let press_and_release = Some((260, 210));
    for (device, per_gram, cfg, expected) in [
        (haptic_device(), 2, config(0, 0, 0), press_and_release),
        (haptic_device(), 2, config(300, 200, 0), Some((300, 200))),
        // No unit, or a click above the 1023 the pad can report.
        (haptic_device(), 0, config(0, 0, 0), None),
        (haptic_device(), 8, config(0, 0, 0), None),
        (no_property, 2, config(0, 0, 0), None),
        (no_effect, 2, config(0, 0, 0), None),
    ] {
        let mut node = Node::new();
        node.per_gram = per_gram;
        let (pad, _) = open(&node, &device, &cfg);
        let limits = pad.thresholds.map(|t| (t.press, t.release));
        assert_eq!(limits, expected, "{per_gram} per gram, {cfg:?}");
    }
}

#[test]
fn pressure_codes_agree_with_the_raw_limits() {
    let limits = Thresholds {
        press: 300,
        release: 200,
        force: Some(700),
    };
    let sensitivity = CODE_SENSITIVITY as u8;
    let release = (CODE_SENSITIVITY - CODE_MARGIN) as u8;
    let force = (CODE_SENSITIVITY + CODE_FORCE_OFFSET) as u8;
    let force_release = force - CODE_MARGIN as u8;
    for raw in 0..=PRESSURE_MAX {
        let code = limits.code(raw);
        assert_eq!(code >= sensitivity, raw >= 300, "press at {raw}");
        assert_eq!(code <= release, raw <= 200, "release at {raw}");
        assert_eq!(code >= force, raw >= 700, "force at {raw}");
        assert_eq!(code <= force_release, raw <= 600, "force release at {raw}");
    }
}

#[test]
fn frames_follow_slots_buttons_and_several_frames_per_read() {
    let node = Node::new();
    let (mut pad, _) = open(&node, &l0_device(), &config(0, 0, 0));
    let mut events = land(0, 10, 100, 200);
    events.extend([key(BTN_TOUCH, 1), syn()]);
    events.extend(land(1, 11, 300, 400));
    events.extend([key(BTN_LEFT, 1), syn()]);
    // Slot 1 is still current.
    events.extend([abs(ABS_MT_POSITION_X, 310), syn()]);
    events.extend([
        abs(ABS_MT_SLOT, 0),
        abs(ABS_MT_TRACKING_ID, -1),
        key(BTN_LEFT, 0),
        syn(),
    ]);
    node.push(&events);

    let one = next(&mut pad);
    assert_eq!((positions(&one), one.clicks), (vec![(100, 200)], 0));
    assert!(pad.has_pending_frame());
    let two = next(&mut pad);
    assert_eq!(positions(&two), [(100, 200), (300, 400)]);
    assert_eq!(two.clicks, BUTTON_LEFT);
    assert_ne!(two.fingers[0].id, two.fingers[1].id);
    assert_eq!(positions(&next(&mut pad)), [(100, 200), (310, 400)]);
    let last = next(&mut pad);
    assert_eq!((positions(&last), last.clicks), (vec![(310, 400)], 0));
    assert_eq!(last.fingers[0].id, two.fingers[1].id);
    assert!(pad.poll_frame().unwrap().is_none());
}

#[test]
fn a_contact_replaced_within_a_frame_gets_a_new_id() {
    let node = Node::new();
    let (mut pad, _) = open(&node, &l0_device(), &config(0, 0, 0));
    let mut events = land(0, 10, 100, 200);
    events.extend([key(BTN_TOUCH, 1), syn()]);
    events.extend([
        abs(ABS_MT_TRACKING_ID, -1),
        abs(ABS_MT_TRACKING_ID, 11),
        syn(),
    ]);
    node.push(&events);
    let first = next(&mut pad).fingers[0].id;
    assert_ne!(next(&mut pad).fingers[0].id, first);
}

#[test]
fn lost_events_are_replaced_by_the_pads_state() {
    let node = Node::new();
    let (mut pad, _) = open(&node, &l0_device(), &config(0, 0, 0));
    let mut events = land(0, 10, 100, 200);
    events.extend(land(1, 11, 300, 400));
    events.extend([key(BTN_TOUCH, 1), key(BTN_LEFT, 1), syn()]);
    node.push(&events);
    let before = next(&mut pad);

    // Lost: finger 10 lifted, 11 moved, 12 landed in slot 0, button released.
    {
        let mut state = node.state.lock().unwrap();
        state.slots = [
            (ABS_MT_TRACKING_ID, vec![12, 11]),
            (ABS_MT_POSITION_X, vec![700, 350]),
            (ABS_MT_POSITION_Y, vec![800, 450]),
        ]
        .into();
        state.current_slot = 1;
        state.keys_down = vec![BTN_TOUCH];
    }
    let dropped = Event {
        kind: EV_SYN,
        code: SYN_DROPPED,
        value: 0,
    };
    // Stale values around the marker must not survive.
    node.push(&[abs(ABS_MT_POSITION_X, 1), dropped, abs(ABS_MT_SLOT, 0)]);
    node.push(&[abs(ABS_MT_POSITION_X, 2), syn()]);
    assert!(pad.poll_frame().unwrap().is_some());
    let after = pad.frame();
    assert_eq!(positions(&after), [(700, 800), (350, 450)]);
    assert_eq!(after.clicks, 0);
    assert_ne!(after.fingers[0].id, before.fingers[0].id, "a new finger");
    assert_eq!(after.fingers[1].id, before.fingers[1].id, "the same finger");

    // Later events apply on top, starting from the device's current slot.
    node.push(&[abs(ABS_MT_POSITION_X, 360), syn()]);
    assert_eq!(positions(&next(&mut pad)), [(700, 800), (360, 450)]);
}

#[test]
fn state_is_read_again_when_events_arrive_meanwhile() {
    let node = Node::new();
    let (mut pad, _) =
        EvdevPad::new(node.clone(), &pad_info(&l0_device()), &config(0, 0, 0)).unwrap();
    // The first drain ends at the gap; the second one finds more.
    node.push(&[syn()]);
    node.fail(libc::EAGAIN);
    node.push(&[syn()]);
    let before = node.state_reads.lock().unwrap().get();
    next(&mut pad);
    assert_eq!(node.state_reads.lock().unwrap().get() - before, 2);
}

#[test]
fn hovering_fingers_do_not_touch() {
    let mut device = l0_device();
    device.abs.push(ABS_MT_DISTANCE);
    let node = Node::new();
    let (mut pad, _) = open(&node, &device, &config(0, 0, 0));
    let mut events = land(0, 10, 100, 200);
    events.extend([abs(ABS_MT_DISTANCE, 1), syn()]);
    events.extend(land(1, 11, 300, 400));
    events.extend([key(BTN_TOUCH, 1), syn()]);
    events.extend([key(BTN_TOUCH, 0), syn()]);
    node.push(&events);
    assert!(next(&mut pad).fingers.is_empty());
    assert_eq!(positions(&next(&mut pad)), [(300, 400)]);
    assert!(next(&mut pad).fingers.is_empty(), "nothing touches the pad");
}

#[test]
fn palms_are_passed_on_once_as_palms_and_then_left_out() {
    let node = Node::new();
    let (mut pad, _) = open(&node, &l0_device(), &config(0, 0, 0));
    let mut events = land(0, 10, 100, 200);
    events.extend([key(BTN_TOUCH, 1), syn()]);
    events.extend([abs(ABS_MT_TOOL_TYPE, MT_TOOL_PALM), syn()]);
    events.push(syn());
    // This one is a palm from the start.
    events.extend(land(1, 11, 300, 400));
    events.extend([abs(ABS_MT_TOOL_TYPE, MT_TOOL_PALM), syn()]);
    // The first turns out to be a finger.
    events.extend([abs(ABS_MT_SLOT, 0), abs(ABS_MT_TOOL_TYPE, 0), syn()]);
    node.push(&events);

    let finger = next(&mut pad).fingers[0];
    assert_eq!(
        pad.native_axes(finger.id),
        Some(vec![(ABS_MT_TOOL_TYPE, 0)])
    );
    assert_eq!(next(&mut pad).fingers, [finger]);
    assert_eq!(
        pad.native_axes(finger.id),
        Some(vec![(ABS_MT_TOOL_TYPE, MT_TOOL_PALM)])
    );
    assert!(next(&mut pad).fingers.is_empty());
    assert!(next(&mut pad).fingers.is_empty(), "never reported");
    let again = next(&mut pad);
    assert_eq!(positions(&again), [(100, 200)]);
    assert_ne!(again.fingers[0].id, finger.id);
}

#[test]
fn a_clickpads_button_is_not_reported_next_to_pressure_clicks() {
    let mut separate = l1_device();
    separate.props = vec![INPUT_PROP_POINTER];
    separate.keys.push(BTN_RIGHT);
    let mut unmarked = l1_device();
    unmarked.props = vec![INPUT_PROP_POINTER];
    for (device, cfg, expected) in [
        (unmarked, config(200, 100, 0), 0),
        (l1_device(), config(200, 100, 0), 0),
        (l1_device(), config(0, 0, 0), BUTTON_LEFT),
        (separate, config(200, 100, 0), BUTTON_LEFT | BUTTON_RIGHT),
    ] {
        let node = Node::new();
        let (mut pad, _) = open(&node, &device, &cfg);
        let mut events = vec![key(BTN_LEFT, 1)];
        if device.keys.contains(&BTN_RIGHT) {
            events.push(key(BTN_RIGHT, 1));
        }
        events.push(syn());
        node.push(&events);
        assert_eq!(next(&mut pad).clicks, expected, "{:?}", device.props);
    }
}

#[test]
fn read_failures_end_the_session() {
    for errno in [libc::ENODEV, libc::EIO] {
        let node = Node::new();
        let (mut pad, _) = open(&node, &l0_device(), &config(0, 0, 0));
        node.fail(errno);
        let error = pad.poll_frame().unwrap_err();
        assert!(crate::pump::is_disconnect(&error), "{error:#}");
    }
}

#[test]
fn idle_means_no_contact_and_no_button() {
    let node = Node::new();
    assert!(is_idle(&node).unwrap());
    node.state.lock().unwrap().keys_down = vec![BTN_LEFT];
    assert!(!is_idle(&node).unwrap());
    node.state.lock().unwrap().keys_down.clear();
    node.state.lock().unwrap().slots = [(ABS_MT_TRACKING_ID, vec![-1, -1, 7])].into();
    assert!(!is_idle(&node).unwrap());
}

#[test]
fn bluetooth_touchpad_under_uhid_is_visible() {
    let dir = tempfile::tempdir().unwrap();
    let mut pad = l0_device();
    pad.id[0] = BUS_BLUETOOTH;
    let root = dir
        .path()
        .join("devices/virtual/misc/uhid/0005:1234:5678.0001");
    assert_eq!(scan(&sysfs(&root, &[pad])).len(), 1);
}
