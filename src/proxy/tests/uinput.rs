//! uinput backend regressions: ioctl layout, role split and create plans.
use super::*;

#[test]
fn uinput_ioctls_pin_kernel_layout() {
    assert_eq!(ui_set_evbit(), 0x4004_5564);
    assert_eq!(ui_set_keybit(), 0x4004_5565);
    assert_eq!(ui_set_absbit(), 0x4004_5567);
    assert_eq!(ui_set_propbit(), 0x4004_556e);
    assert_eq!(ui_dev_create(), 0x5501);
    assert_eq!(ui_dev_destroy(), 0x5502);
    // SETUP sizes ride the struct layouts (92 + 28 on 64-bit Linux).
    assert_eq!(ui_dev_setup() & 0xffff, 0x5503);
    assert_eq!(ui_abs_setup() & 0xffff, 0x5504);
}

#[test]
fn uinput_setup_is_type_b_pointer_no_ff() {
    // Cursor-motion contract (old-service parity): the classification
    // bits + touch axes + pointer density libinput needs. `EV_FF`
    // stays absent (no 2026 consumer) — extended, never weakened.
    let abs = uinput_abs_setup();
    let get = |code: u16| abs.iter().find(|(c, _, _, _)| *c == code).unwrap();
    assert_eq!(get(ABS_MT_SLOT), &(ABS_MT_SLOT, 0, 15, 0));
    assert_eq!(get(ABS_MT_PRESSURE), &(ABS_MT_PRESSURE, 0, 253, 0));
    // Single-touch position mirrors the MT ranges/density (owner sysfs:
    // the physical nodes advertise ABS_X/Y; libinput requires them for
    // pointer classification).
    assert_eq!(get(ABS_X), &(ABS_X, -3678, 3934, POSITION_RES_X));
    assert_eq!(get(ABS_Y), &(ABS_Y, -2478, 2587, POSITION_RES_Y));
    assert_eq!(get(ABS_MT_TOUCH_MAJOR), &(ABS_MT_TOUCH_MAJOR, 0, 1020, 0));
    assert_eq!(get(ABS_MT_TOUCH_MINOR), &(ABS_MT_TOUCH_MINOR, 0, 1020, 0));
    // Physical density: libinput scales slot motion by this.
    assert_eq!(
        get(ABS_MT_POSITION_X),
        &(ABS_MT_POSITION_X, -3678, 3934, POSITION_RES_X)
    );
    assert_eq!(
        get(ABS_MT_POSITION_Y),
        &(ABS_MT_POSITION_Y, -2478, 2587, POSITION_RES_Y)
    );
    assert!(get(ABS_MT_ORIENTATION).2 >= 3);
    // Pointer node: EXACTLY the classification-safe key bits and, as on any
    // clickpad, no button but left. Any keyboard code here reclassifies the
    // node as KEYBOARD and kills the cursor (owner hardware 2026-10-16).
    let mut want = vec![
        BTN_LEFT,
        BTN_TOUCH,
        BTN_TOOL_FINGER,
        BTN_TOOL_DOUBLETAP,
        BTN_TOOL_TRIPLETAP,
        BTN_TOOL_QUADTAP,
        BTN_TOOL_QUINTTAP,
    ];
    want.sort_unstable();
    assert_eq!(pointer_keybits(), want);
    // Regression pin: no keyboard-range code on the pointer node —
    // not letters, not digits, not modifiers, not the `back`/`forward`
    // mouse buttons (those ride extras like the old driver).
    for code in 0u16..=255 {
        assert!(
            !pointer_keybits().contains(&code),
            "keyboard code {code} on pointer node (KEYBOARD reclassification)"
        );
    }
    for spot in [
        KEY_A, KEY_Z, KEY_0, KEY_SPACE, KEY_ENTER, BTN_SIDE, BTN_EXTRA,
    ] {
        assert!(
            !pointer_keybits().contains(&spot),
            "code {spot} must not be on the pointer node"
        );
    }
    assert!(!pointer_evbits().contains(&EV_FF));
    // Extras node: keyboard outlet — SYN/KEY only, no ABS evbit, and
    // its key set carries every combo code while excluding the pointer
    // node's touch classification bits.
    assert_eq!(extras_evbits(), vec![EV_SYN, EV_KEY]);
    let extras = extras_keybits();
    for code in [BTN_TOUCH, BTN_TOOL_FINGER, BTN_TOOL_QUINTTAP] {
        assert!(
            !extras.contains(&code),
            "pointer code {code} must not be on the extras node"
        );
    }
    for code in [BTN_SIDE, BTN_EXTRA, 364, 387] {
        assert!(extras.contains(&code), "missing extras keybit {code}");
    }
}

#[test]
fn extras_keybits_cover_every_combo_code() {
    // Every code the shared token table can produce must be advertisable
    // on a node: left on the pointer node, everything else on extras. Candidate universe is the shared token
    // universe plus printable singles and f0..=f99 (unknowns must stay
    // unmapped), so a newly mapped token breaks here until its node
    // covers it.
    let mut candidates: Vec<String> = crate::action_tokens::all_known_tokens();
    for b in 0x20u8..=0x7Eu8 {
        candidates.push((b as char).to_string());
    }
    for n in 0..=99 {
        candidates.push(format!("f{n}"));
    }
    let pointer = pointer_keybits();
    let extras = RealUinput::create_plan_for(UinputRole::MouseExtras);
    let mut covered = 0;
    for cand in &candidates {
        let Some((ty, code)) = key_token_to_code(cand) else {
            continue;
        };
        assert_eq!(ty, EV_KEY, "non-EV_KEY mapping for '{cand}'");
        assert!(
            pointer.contains(&code)
                || extras.contains(&CreateOp::Bit(ui_set_keybit(), code.into())),
            "token '{cand}' maps to {code}, advertised on neither node"
        );
        covered += 1;
    }
    assert!(covered > 100, "sweep too small to mean anything: {covered}");
}

#[test]
fn real_uinput_create_fails_gracefully_without_node() {
    let u = RealUinput::new("/nonexistent-uinput-xyz");
    assert!(!u.is_created());
    assert!(!u.is_ready());
    assert!(u.create().is_err());
    assert!(!u.is_created());
}

#[test]
fn uinput_create_plan_pins_working_sequence() {
    // Hardware-verified on kernel 7.2.9-arch1-1: UI_SET_*BIT take
    // the bit as int VALUE (evdev crate `ioctl_write_int!`); a
    // pointer arg makes the first ioctl fail with EINVAL.
    assert_eq!(ui_dev_setup(), 0x405c_5503); // _IOW('U',3,uinput_setup=92)
    assert_eq!(ui_abs_setup(), 0x401c_5504); // _IOW('U',4,uinput_abs_setup=28)
    let plan = RealUinput::create_plan_for(UinputRole::Pointer);
    let mut i = 0;
    for ev in pointer_evbits() {
        assert_eq!(
            plan[i],
            CreateOp::Bit(ui_set_evbit(), ev as libc::c_int),
            "evbit #{i}"
        );
        i += 1;
    }
    for key in pointer_keybits() {
        assert_eq!(
            plan[i],
            CreateOp::Bit(ui_set_keybit(), key as libc::c_int),
            "keybit #{i}"
        );
        i += 1;
    }
    for (code, mn, mx, res) in uinput_abs_setup() {
        assert_eq!(
            plan[i],
            CreateOp::Bit(ui_set_absbit(), code as libc::c_int),
            "absbit #{i}"
        );
        i += 1;
        assert_eq!(plan[i], CreateOp::Abs(code, mn, mx, res), "abs-setup #{i}");
        i += 1;
    }
    // Pointer classification rides between the axes and dev-setup
    // (evdev VirtualDeviceBuilder order).
    for prop in [INPUT_PROP_POINTER, INPUT_PROP_BUTTONPAD] {
        assert_eq!(
            plan[i],
            CreateOp::Bit(ui_set_propbit(), prop as libc::c_int),
            "propbit {prop}"
        );
        i += 1;
    }
    assert_eq!(plan[i], CreateOp::DevSetup);
    assert_eq!(plan[i + 1], CreateOp::DevCreate);
    assert_eq!(plan.len(), i + 2);
}

#[test]
fn mirrored_node_is_created_as_the_pad_describes_itself() {
    let mut mirror = PadMirror {
        name: "Pad".to_string(),
        external: false,
        id: [0x18, 0x04f3, 0x3140, 0x100],
        keys: vec![BTN_LEFT],
        axes: vec![(ABS_X, 0, 3200, 31)],
        props: vec![INPUT_PROP_POINTER, 2],
    };
    let node = RealUinput::new_mirror("/dev/null", mirror.clone());
    let (setup, plan) = node.description();
    assert_eq!(&setup.name[..4], b"Pad\0");
    let id = &setup.id;
    assert_eq!(
        [id.bustype, id.vendor, id.product, id.version],
        [0x18, 0x04f3, 0x3140, 0x100]
    );
    let rest = [
        CreateOp::Bit(ui_set_keybit(), BTN_LEFT.into()),
        CreateOp::Bit(ui_set_absbit(), ABS_X.into()),
        CreateOp::Abs(ABS_X, 0, 3200, 31),
        CreateOp::Bit(ui_set_propbit(), INPUT_PROP_POINTER.into()),
        CreateOp::Bit(ui_set_propbit(), 2),
        CreateOp::DevSetup,
        CreateOp::DevCreate,
    ];
    assert_eq!(plan[pointer_evbits().len()..], rest);
    mirror.external = true;
    let (_, external) = RealUinput::new_mirror("/dev/null", mirror).description();
    assert_eq!(external[0], CreateOp::ExternalPhys);
    assert_eq!(external[1..], plan);
}

#[test]
fn extras_create_plan_has_no_abs_no_prop() {
    // The extras node is a pure keyboard outlet: evbits → keybits →
    // dev-setup → dev-create. No ABS bit/setup ops (it has no axes)
    // and no pointer propbit — pinned so a future axis/prop addition
    // fails here first.
    let plan = RealUinput::create_plan_for(UinputRole::Extras);
    let mut i = 0;
    for ev in extras_evbits() {
        assert_eq!(
            plan[i],
            CreateOp::Bit(ui_set_evbit(), ev as libc::c_int),
            "evbit #{i}"
        );
        i += 1;
    }
    for key in extras_keybits() {
        assert_eq!(
            plan[i],
            CreateOp::Bit(ui_set_keybit(), key as libc::c_int),
            "keybit #{i}"
        );
        i += 1;
    }
    assert_eq!(plan[i], CreateOp::DevSetup, "extras must skip ABS setup");
    assert_eq!(plan[i + 1], CreateOp::DevCreate);
    assert_eq!(plan.len(), i + 2);
    assert!(
        !plan.iter().any(|op| matches!(op, CreateOp::Abs(..)))
            && !plan.iter().any(|op| matches!(
                op,
                CreateOp::Bit(req, _) if *req == ui_set_absbit() || *req == ui_set_propbit()
            )),
        "extras plan must contain no ABS/prop ops: {plan:?}"
    );
}

#[test]
fn split_route_pins_node_assignment() {
    // MT axes + the 9 pointer codes → pointer node; SYN → both;
    // every other KEY (letters, modifiers, media, back/forward, app
    // keys) → extras node.
    assert_eq!(split_route(EV_ABS, ABS_X), SplitRoute::Pointer);
    assert_eq!(split_route(EV_ABS, ABS_Y), SplitRoute::Pointer);
    assert_eq!(split_route(EV_ABS, ABS_MT_SLOT), SplitRoute::Pointer);
    assert_eq!(split_route(EV_ABS, ABS_MT_POSITION_X), SplitRoute::Pointer);
    assert_eq!(split_route(EV_ABS, ABS_MT_TRACKING_ID), SplitRoute::Pointer);
    for code in POINTER_KEYBITS {
        assert_eq!(
            split_route(EV_KEY, code),
            SplitRoute::Pointer,
            "code {code}"
        );
    }
    assert_eq!(split_route(EV_SYN, SYN_REPORT), SplitRoute::Both);
    for code in [
        30u16, // KEY_A
        46,    // KEY_C
        29,    // KEY_LEFTCTRL
        125,   // KEY_LEFTMETA
        158, 159, // browser back/forward
        163, 173, // media/refresh
        275, 276, // back/forward mouse buttons (old-driver parity: extras)
        364, 387, // favorites/player
    ] {
        assert_eq!(split_route(EV_KEY, code), SplitRoute::Extras, "code {code}");
    }
}

#[test]
fn dual_sink_fans_out_per_node() {
    let ptr = Arc::new(FakeUinput::new());
    let ext = Arc::new(FakeUinput::new());
    let sink = DualSink::new(
        SharedUinput(Arc::clone(&ptr)),
        SharedUinput(Arc::clone(&ext)),
    );
    // Touch axis + button → pointer only; combo key → extras only.
    sink.emit(EV_ABS, ABS_MT_SLOT, 0).unwrap();
    sink.emit(EV_ABS, ABS_MT_TRACKING_ID, 1).unwrap();
    sink.emit(EV_KEY, BTN_LEFT, 1).unwrap();
    sink.emit(EV_KEY, 46, 1).unwrap(); // KEY_C
    sink.emit(EV_KEY, 29, 1).unwrap(); // KEY_LEFTCTRL
    sink.sync().unwrap(); // trailing SYN lands on BOTH nodes (each framed)
    let p = ptr.events.lock().unwrap().clone();
    let e = ext.events.lock().unwrap().clone();
    assert_eq!(
        p,
        vec![
            (EV_ABS, ABS_MT_SLOT, 0),
            (EV_ABS, ABS_MT_TRACKING_ID, 1),
            (EV_KEY, BTN_LEFT, 1),
            (EV_SYN, SYN_REPORT, 0),
        ],
        "pointer stream"
    );
    assert_eq!(
        e,
        vec![(EV_KEY, 46, 1), (EV_KEY, 29, 1), (EV_SYN, SYN_REPORT, 0),],
        "extras stream"
    );
    // Extras never carries axes or touch classification bits.
    assert!(!e.iter().any(|&(t, _, _)| t == EV_ABS), "{e:?}");
    for tool in [
        BTN_TOUCH,
        BTN_TOOL_FINGER,
        BTN_TOOL_DOUBLETAP,
        BTN_TOOL_TRIPLETAP,
        BTN_TOOL_QUADTAP,
        BTN_TOOL_QUINTTAP,
    ] {
        assert!(
            !e.contains(&(EV_KEY, tool, 0)) && !e.contains(&(EV_KEY, tool, 1)),
            "{e:?}"
        );
    }
}

#[test]
fn dual_sink_teardown_destroys_both() {
    // Teardown must destroy BOTH nodes (no leaks): even the sibling
    // of a failed create is always attempted (destroy is idempotent).
    let ptr = Arc::new(FakeUinput::new());
    let ext = Arc::new(FakeUinput::new());
    let sink = DualSink::new(
        SharedUinput(Arc::clone(&ptr)),
        SharedUinput(Arc::clone(&ext)),
    );
    sink.destroy();
    assert!(ptr.was_destroyed(), "pointer node leaked");
    assert!(ext.was_destroyed(), "extras node leaked");
}

#[test]
fn dual_sink_ready_reflects_pointer_only() {
    // Grab safety depends on the touch emit path: pointer-unready
    // blocks attach even with extras ready; extras-unready never
    // blocks a working pointer session (single-node failure isolation).
    let gated_off = GatedUinput::new(false);
    let sink = DualSink::new(gated_off, FakeUinput::new());
    assert!(!sink.is_ready());
    let sink = DualSink::new(GatedUinput::new(true), GatedUinput::new(false));
    assert!(sink.is_ready());
}

#[test]
fn uinput_einval_error_names_likely_cause() {
    let hint = RealUinput::einval_hint(Some(libc::EINVAL), "int value, not a pointer");
    assert!(hint.contains("likely cause"), "hint was: {hint}");
    assert!(RealUinput::einval_hint(Some(libc::ENOMEM), "x").is_empty());
    assert!(RealUinput::einval_hint(None, "x").is_empty());
}

#[test]
fn real_uinput_create_e2e_on_hardware() {
    // Live check: skipped (Ok) where /dev/uinput is absent (CI).
    if std::fs::OpenOptions::new()
        .write(true)
        .open("/dev/uinput")
        .is_err()
    {
        return;
    }
    let u = RealUinput::new("/dev/uinput");
    u.create().expect("create on /dev/uinput");
    assert!(u.is_created());
    u.destroy();
    assert!(!u.is_created());
}

#[test]
fn encode_event_pins_input_event_layout() {
    // sec(8) usec(8) type(2) code(2) value(4), native-endian.
    let b = encode_event(EV_KEY, BTN_LEFT, 1);
    assert_eq!(b.len(), 24);
    assert_eq!(&b[..16], &[0u8; 16]);
    assert_eq!(u16::from_ne_bytes([b[16], b[17]]), EV_KEY);
    assert_eq!(u16::from_ne_bytes([b[18], b[19]]), BTN_LEFT);
    assert_eq!(i32::from_ne_bytes([b[20], b[21], b[22], b[23]]), 1);
}

#[test]
fn real_uinput_enospc_retires_fd_and_reports_unready() {
    let sink = fixture_uinput(
        std::fs::OpenOptions::new()
            .write(true)
            .open("/dev/full")
            .unwrap(),
    );
    sink.emit(EV_KEY, BTN_LEFT, 1).unwrap();
    assert_eq!(sink.staged_len(), 24);
    let error = sink.sync().unwrap_err();
    assert_eq!(
        error
            .downcast_ref::<std::io::Error>()
            .unwrap()
            .raw_os_error(),
        Some(libc::ENOSPC)
    );
    assert!(!sink.is_ready());
    assert!(!sink.fd_open());
    assert_eq!(sink.staged_len(), 0);
    assert!(sink.emit(EV_KEY, BTN_LEFT, 0).is_err());
    assert!(sink.sync().is_err());
    sink.destroy(); // idempotent after failure
    assert!(!sink.fd_open());
}

#[test]
fn real_uinput_normal_frame_is_batched_and_stays_ready() {
    use std::io::{Read, Seek};
    let file = tempfile::tempfile().unwrap();
    let mut reader = file.try_clone().unwrap();
    let sink = fixture_uinput(file);
    sink.emit(EV_KEY, BTN_LEFT, 1).unwrap();
    assert_eq!(reader.metadata().unwrap().len(), 0);
    sink.sync().unwrap();
    reader.rewind().unwrap();
    let mut bytes = Vec::new();
    reader.read_to_end(&mut bytes).unwrap();
    let expected = [
        encode_event(EV_KEY, BTN_LEFT, 1),
        encode_event(EV_SYN, SYN_REPORT, 0),
    ]
    .concat();
    assert_eq!(bytes, expected);
    assert!(sink.is_ready());
    assert_eq!(sink.staged_len(), 0);
    sink.destroy();
    assert!(!sink.is_ready() && !sink.fd_open());
}

#[test]
fn buttons_from_actions_on_a_clickpad_come_from_a_mouse_node() {
    let sink = DualSink::new(FakeUinput::new(), FakeUinput::new()).with_mouse_extras();
    for code in [BTN_LEFT, BTN_RIGHT, BTN_MIDDLE] {
        sink.emit(EV_KEY, code, 1).unwrap();
    }
    let pad = sink.clickpad_button().unwrap();
    pad.emit(EV_KEY, BTN_LEFT, 1).unwrap();
    assert_eq!(
        *sink.pointer().events.lock().unwrap(),
        [(EV_KEY, BTN_LEFT, 1)]
    );
    assert_eq!(
        *sink.extras().events.lock().unwrap(),
        [BTN_LEFT, BTN_RIGHT, BTN_MIDDLE].map(|code| (EV_KEY, code, 1))
    );

    let (setup, plan) = RealUinput::new_mouse_extras("").description();
    // Not USB or Bluetooth: libinput would call it an external mouse.
    assert_eq!(setup.id.bustype, 6);
    for bit in [
        CreateOp::Bit(ui_set_evbit(), 2),
        CreateOp::Bit(ui_set_relbit(), 0),
        CreateOp::Bit(ui_set_relbit(), 1),
        CreateOp::Bit(ui_set_relbit(), 8),
        CreateOp::Bit(ui_set_keybit(), i32::from(BTN_LEFT)),
        CreateOp::Bit(ui_set_keybit(), i32::from(BTN_RIGHT)),
        CreateOp::Bit(ui_set_keybit(), i32::from(BTN_MIDDLE)),
    ] {
        assert!(plan.contains(&bit), "{bit:?}");
    }
}

#[test]
fn a_new_clickpad_does_not_remember_the_press_of_the_last_one() {
    let sink = DualSink::new(FakeUinput::new(), FakeUinput::new()).with_clickpad();
    sink.press_pad().unwrap();
    sink.destroy();
    sink.emit(EV_KEY, BTN_LEFT, 1).unwrap();
    sink.emit(EV_KEY, BTN_LEFT, 0).unwrap();
    assert_eq!(*sink.extras().events.lock().unwrap(), click(BTN_LEFT));
}

/// Finger counts per frame, all pressing or all resting; returns what each
/// node sent of the buttons and how often four fingers were shown.
fn press_on_clickpad(cfg: &Config, frames: &[(u8, bool)]) -> [Vec<(u16, u16, i32)>; 3] {
    let sinks = TestSinks::new();
    let script = frames.iter().map(|&(count, pressing)| {
        let pressure = if pressing { 200 } else { 10 };
        let fingers = (0..count).map(|id| finger(id, pressure, i32::from(id) * 1000, 0));
        Ok(Some(frame(fingers.collect(), 0)))
    });
    let mut px = ClickProxy::new(
        settings(true),
        SharedGrab(Arc::new(FakeGrab::ok())),
        sinks.dual().with_clickpad(),
        SharedHaptic(Arc::new(FakeHaptic::new())),
        ScriptSource::new(script.collect()),
    );
    px.set_pump_ready(true);
    px.attach(&usb_ready("/dev/hidraw1"));
    let t0 = std::time::Instant::now();
    for i in 0..frames.len() {
        px.handle_frame_at(cfg, spaced_at(t0, i as u64)).unwrap();
    }
    let sent = |sink: &FakeUinput, codes: &[u16]| {
        let events = sink.events.lock().unwrap();
        let wanted = |e: &&(u16, u16, i32)| e.0 == EV_KEY && codes.contains(&e.1);
        events.iter().filter(wanted).copied().collect::<Vec<_>>()
    };
    let buttons = [BTN_LEFT, BTN_RIGHT, BTN_MIDDLE];
    let mut four = sent(&sinks.pointer, &[BTN_TOOL_QUADTAP]);
    four.retain(|e| e.2 == 1);
    [
        sent(&sinks.pointer, &buttons),
        sent(&sinks.extras, &buttons),
        four,
    ]
}

fn click(code: u16) -> Vec<(u16, u16, i32)> {
    vec![(EV_KEY, code, 1), (EV_KEY, code, 0)]
}

const ONE_FRAME: [(u16, u16, i32); 1] = [(EV_KEY, BTN_TOOL_QUADTAP, 1)];

#[test]
fn a_plain_left_click_is_the_pads_own_press() {
    // The second finger lands during the click, to drag further.
    let frames = [(1, false), (1, true), (2, true), (2, true), (0, false)];
    let sent = press_on_clickpad(&Config::default(), &frames);
    assert_eq!(sent, [click(BTN_LEFT), vec![], vec![]]);
}

#[test]
fn other_buttons_come_from_the_mouse_and_are_no_tap() {
    // libinput ignores right and middle from a clickpad, and a press it does
    // not see could count as a tap: a fourth finger, once, rules that out.
    for (count, code) in [(2, BTN_RIGHT), (3, BTN_MIDDLE)] {
        let frames = [(count, false), (count, true), (count, true), (0, false)];
        let sent = press_on_clickpad(&Config::default(), &frames);
        assert_eq!(sent, [vec![], click(code), ONE_FRAME.to_vec()], "{count}");
    }
    // Also when fewer are shown than touch.
    let mut cfg = Config::default();
    cfg.click.click_4 = "right".into();
    cfg.spoof.slide.insert(4, 1);
    cfg.spoof.click.insert(4, 1);
    let sent = press_on_clickpad(&cfg, &[(4, false), (4, true), (4, true), (0, false)]);
    assert_eq!(sent, [vec![], click(BTN_RIGHT), ONE_FRAME.to_vec()]);
    // Left under two shown fingers would be a right click on the pad.
    let mut cfg = Config::default();
    cfg.spoof.click.insert(1, 2);
    let sent = press_on_clickpad(&cfg, &[(1, false), (1, true), (0, false)]);
    assert_eq!(sent, [vec![], click(BTN_LEFT), ONE_FRAME.to_vec()]);
    // And the other way round, one shown finger does not make it a left click.
    let mut cfg = Config::default();
    cfg.spoof.click.insert(2, 1);
    let sent = press_on_clickpad(&cfg, &[(2, false), (2, true), (0, false)]);
    assert_eq!(sent, [vec![], click(BTN_RIGHT), ONE_FRAME.to_vec()]);
    let mut cfg = Config::default();
    cfg.click.click_2 = "left".into();
    let sent = press_on_clickpad(&cfg, &[(2, false), (2, true), (0, false)]);
    assert_eq!(sent, [vec![], click(BTN_LEFT), ONE_FRAME.to_vec()]);
}

#[test]
fn combos_and_slides_on_a_clickpad_use_the_mouse() {
    let mut combo = Config::default();
    combo.click.click_1 = "super+left".into();
    let sent = press_on_clickpad(&combo, &[(1, false), (1, true), (1, true), (0, false)]);
    assert_eq!(sent, [vec![], click(BTN_LEFT), ONE_FRAME.to_vec()]);

    let mut slide = Config::default();
    slide.slide.slide_3 = "left".into();
    let sent = press_on_clickpad(&slide, &[(3, false), (3, false), (3, false), (0, false)]);
    assert_eq!(sent, [vec![], click(BTN_LEFT), ONE_FRAME.to_vec()]);
}

/// Fingers `x` positions per frame, from the third frame on; the first two press
/// with the first positions. Returns what the pointer node shows from there: the
/// X positions of slot 0 and the tool bits.
fn drag_on_clickpad(cfg: &Config, positions: &[Vec<(u8, i32)>]) -> (Vec<i32>, Vec<u16>) {
    let sinks = TestSinks::new();
    let at = |pressure: u8, fingers: &[(u8, i32)]| {
        let fingers = fingers.iter().map(|&(id, x)| finger(id, pressure, x, 0));
        Ok(Some(frame(fingers.collect(), 0)))
    };
    let first = &positions[0];
    let mut script = vec![at(10, first), at(200, first), at(200, first)];
    script.extend(positions.iter().map(|fingers| at(200, fingers)));
    let frames = script.len();
    let mut px = ClickProxy::new(
        settings(true),
        SharedGrab(Arc::new(FakeGrab::ok())),
        sinks.dual().with_clickpad(),
        SharedHaptic(Arc::new(FakeHaptic::new())),
        ScriptSource::new(script),
    );
    px.set_pump_ready(true);
    px.attach(&usb_ready("/dev/hidraw1"));
    let t0 = std::time::Instant::now();
    let mut before = 0;
    for i in 0..frames {
        if i == 3 {
            before = sinks.pointer.events.lock().unwrap().len();
        }
        px.handle_frame_at(cfg, spaced_at(t0, i as u64)).unwrap();
    }
    let events = sinks.pointer.events.lock().unwrap();
    let sent = &events[before..];
    let x = sent.iter().filter(|e| (e.0, e.1) == (EV_ABS, ABS_X));
    let tools = sent
        .iter()
        .filter(|e| e.0 == EV_KEY && e.2 == 1 && e.1 != BTN_TOUCH);
    let mut tools: Vec<u16> = tools.map(|e| e.1).collect();
    tools.dedup();
    (x.map(|e| e.2).collect(), tools)
}

#[test]
fn fingers_holding_a_mouse_button_drag_instead_of_scrolling() {
    let mut cfg = Config::default();
    cfg.pointer.output_rate_hz = Some(0);
    let mm = POSITION_RES_X;
    // `moving` of `count` fingers move, the others rest.
    let stroke = |count: u8, moving: u8, step: i32| -> Vec<Vec<(u8, i32)>> {
        let at = |id: u8, i: i32| i32::from(id) * 1000 + if id < moving { i * step } else { 0 };
        (0..=10)
            .map(|i| (0..count).map(|id| (id, at(id, i))).collect())
            .collect()
    };
    for (count, moving) in [(2, 2), (2, 1), (3, 3), (3, 1)] {
        // 1 mm per frame: one frame of rest, then the pointer follows.
        let (x, tools) = drag_on_clickpad(&cfg, &stroke(count, moving, mm));
        assert_eq!(tools, [BTN_TOOL_FINGER], "{count} {moving}");
        assert_eq!(x.last().unwrap() - x[0], 9 * mm, "{count} {moving}");
    }
    // A trembling finger, 1 mm in all, does not move the pointer.
    let (x, _) = drag_on_clickpad(&cfg, &stroke(2, 2, mm / 10));
    assert!(x.iter().all(|&at| at == x[0]), "{x:?}");
    // Asking for the real count keeps the two fingers.
    cfg.spoof.click.insert(2, 2);
    let (_, tools) = drag_on_clickpad(&cfg, &stroke(2, 2, mm));
    assert_eq!(tools, [BTN_TOOL_DOUBLETAP]);
}

#[test]
fn a_drag_never_runs_out_of_room() {
    let mut cfg = Config::default();
    cfg.pointer.output_rate_hz = Some(0);
    // Both fingers across the whole pad.
    let both = (0..=60).map(|i| vec![(0, -3600 + i * 100), (1, -2600 + i * 100)]);
    // Two hold, a third strokes 100 mm to the right, three times. Then two more
    // land one after the other.
    let hold = [(0, -3000), (1, -2500)];
    let stroke = (0..=48).map(|i| [&hold[..], &[(2, -1400 + i * 100)]].concat());
    let mut strokes = vec![hold.to_vec()];
    for _ in 0..3 {
        strokes.extend(stroke.clone());
        strokes.push(hold.to_vec());
    }
    strokes.push([&hold[..], &[(2, 3000)]].concat());
    strokes.push([&hold[..], &[(2, 3000), (3, -500)]].concat());
    // One stroke has room anyway, as the shown contact is where a finger is.
    for (positions, travel, resets) in [(both.collect::<Vec<_>>(), 6000, 0), (strokes, 3 * 4800, 3)]
    {
        let (x, tools) = drag_on_clickpad(&cfg, &positions);
        // Going to another place shows four contacts, so it is not motion.
        let steps: Vec<i32> = x.windows(2).map(|x| x[1] - x[0]).collect();
        let back = steps.iter().filter(|&&step| step < 0).count();
        let four = tools
            .iter()
            .filter(|&&tool| tool == BTN_TOOL_QUADTAP)
            .count();
        assert!(four <= resets && back <= 2 * four, "{four} {steps:?}");
        assert!(!tools.contains(&BTN_TOOL_DOUBLETAP));
        let moved: i32 = steps.iter().filter(|&&step| step == 100).sum();
        // Lost: the rest before the start and a report or two each time.
        assert!(
            moved >= travel - 100 - 300 * four as i32,
            "{moved} {steps:?}"
        );
        assert!(
            steps.iter().all(|&step| step <= 100 || step > 400),
            "{steps:?}"
        );
    }
}

#[test]
fn a_drag_follows_one_finger() {
    let mut cfg = Config::default();
    cfg.pointer.output_rate_hz = Some(0);
    let mm = POSITION_RES_X;
    let moved = |positions: &[Vec<(u8, i32)>]| {
        let (x, _) = drag_on_clickpad(&cfg, positions);
        (x.last().unwrap() - x[0], x)
    };
    // Uneven fingers, each ahead in turn: neither adds to the other.
    let uneven = |i: i32| vec![(0, i * mm + i % 2 * mm / 2), (1, 1000 + i * mm)];
    let (sum, x) = moved(&(0..=20).map(uneven).collect::<Vec<_>>());
    assert!((18 * mm..=20 * mm).contains(&sum), "{x:?}");
    // The trackpad saw two fingers as one contact in between. It jumps when
    // they part, and back when they meet.
    let hop = [
        vec![vec![(0, 0), (1, 1000)]; 3],
        vec![vec![(0, -4 * mm), (1, 1000), (2, 4 * mm)]; 3],
        vec![vec![(0, 0), (1, 1000)]; 3],
    ];
    let (_, x) = moved(&hop.concat());
    assert!(x.iter().all(|&at| at == x[0]), "{x:?}");
    // Also in the middle of a drag, and when the followed finger lifts.
    let mut drag: Vec<_> = (0..=10)
        .map(|i| vec![(0, i * mm), (1, 1000 + i * mm)])
        .collect();
    drag.extend((11..=20).map(|i| vec![(1, 1000 + 4 * mm + i * mm)]));
    let (sum, x) = moved(&drag);
    assert!((17 * mm..=20 * mm).contains(&sum), "{x:?}");
    assert!(x.windows(2).all(|x| x[1] - x[0] <= mm), "{x:?}");
}

/// Two fingers rest at the right while the pressure changes; how far the one
/// shown contact strays, and the buttons on the pointer node.
fn hold_with_pressures(cfg: &Config, pressures: &[u8]) -> (i32, Vec<(u16, u16, i32)>) {
    let sinks = TestSinks::new();
    let at = |&pressure: &u8| {
        let fingers = [(0, 2000), (1, 3000)].map(|(id, x)| finger(id, pressure, x, 0));
        Ok(Some(frame(fingers.to_vec(), 0)))
    };
    let mut px = ClickProxy::new(
        settings(true),
        SharedGrab(Arc::new(FakeGrab::ok())),
        sinks.dual().with_clickpad(),
        SharedHaptic(Arc::new(FakeHaptic::new())),
        ScriptSource::new(pressures.iter().map(at).collect()),
    );
    px.set_pump_ready(true);
    px.attach(&usb_ready("/dev/hidraw1"));
    let t0 = std::time::Instant::now();
    let (mut last, mut strayed) = (None, 0);
    for i in 0..pressures.len() {
        let before = sinks.pointer.events.lock().unwrap().len();
        px.handle_frame_at(cfg, spaced_at(t0, i as u64)).unwrap();
        let events = sinks.pointer.events.lock().unwrap();
        let sent = &events[before..];
        let one = sent.contains(&(EV_KEY, BTN_TOOL_FINGER, 1));
        let x = sent.iter().rfind(|e| (e.0, e.1) == (EV_ABS, ABS_X));
        let x = x.filter(|_| one).map(|e| e.2);
        if let (Some(from), Some(to)) = (last, x) {
            strayed = strayed.max(i32::abs(to - from));
        }
        last = x;
    }
    let events = sinks.pointer.events.lock().unwrap();
    let buttons = [BTN_LEFT, BTN_RIGHT, BTN_MIDDLE];
    let buttons = events
        .iter()
        .filter(|e| e.0 == EV_KEY && buttons.contains(&e.1));
    (strayed, buttons.copied().collect())
}

#[test]
fn a_drag_goes_to_the_finger_only_when_out_of_room() {
    let pad = PadGeometry::APPLE;
    let mm = pad.y.resolution;
    let top = pad.y.min + 5 * mm;
    let at = |y0: i32, y1: i32| [finger(0, 200, 0, y0), finger(1, 200, 0, y1)];
    let mut drag = ButtonDrag::new(&at(top, 0).iter().collect::<Vec<_>>(), &pad);
    assert_eq!(drag.at, (0, pad.y.min + DRAG_EDGE_MM * mm));
    let mut follow = |y0: i32, y1: i32, shown: i32| {
        let fingers = at(y0, y1);
        drag.follow(&fingers.iter().collect::<Vec<_>>(), Some((0, shown)), &pad);
        (drag.leader, drag.recentered, drag.at.1)
    };
    // Not before the drag moves.
    assert!(!follow(top, 0, top).1);
    // Finger 1 is only a bit ahead, so finger 0 stays the one to follow.
    assert_eq!(follow(top + 2 * mm, 3 * mm, 0).0, 0);
    // Now only finger 1 moves: it takes over, and the contact goes to it.
    assert_eq!(follow(top + 2 * mm, 5 * mm, top), (1, true, 5 * mm));
    // Not twice in a row: with the same count shown, the jump would be motion.
    assert!(!follow(top + 2 * mm, 5 * mm, top).1);
    assert!(follow(top + 2 * mm, 5 * mm, top).1);
    // Near the edge, but the finger is there too.
    follow(top, top, 0);
    assert!(!follow(top, top, top).1);
}

#[test]
fn a_drag_takes_over_a_spoofed_single_contact_where_it_is() {
    // Click, press through to force, ease off again.
    let pressures = [10, 100, 100, 100, 240, 240, 240, 100, 100, 100];
    for transition in ["cut", "continuous"] {
        for spoofed in ["click", "force"] {
            let mut cfg = Config::default();
            cfg.pointer.output_rate_hz = Some(0);
            cfg.force.force_offset = 130;
            cfg.force.transition_mode = transition.to_string();
            cfg.force.force_2 = "middle".into();
            if spoofed == "click" {
                cfg.spoof.click.insert(2, 1);
            } else {
                cfg.spoof.force.insert(2, 1);
            }
            let (strayed, _) = hold_with_pressures(&cfg, &pressures);
            assert_eq!(strayed, 0, "{transition} {spoofed}");
        }
    }
}

#[test]
fn a_left_click_with_two_fingers_stays_on_the_mouse_after_a_force_click() {
    let mut cfg = Config::default();
    cfg.click.click_2 = "left".into();
    cfg.force.force_offset = 130;
    cfg.force.transition_mode = "cut".to_string();
    cfg.force.force_2 = "right".into();
    let pressures = [10, 100, 100, 240, 240, 240, 100, 100, 100];
    let (_, buttons) = hold_with_pressures(&cfg, &pressures);
    assert_eq!(buttons, []);
}
