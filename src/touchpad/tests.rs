use super::*;
use crate::config::TouchpadConfig;
use crate::evdev_generic::fixture::*;
use crate::evdev_generic::{Event, ABS_MT_TOOL_TYPE};
use crate::proxy::*;
use std::sync::atomic::Ordering;

type Wire = Arc<Mutex<Vec<(u16, u16, i32)>>>;

#[derive(Default)]
struct FakeSink {
    /// Shared by both virtual devices.
    wire: Wire,
    /// Only what this one sent.
    own: Wire,
    broken: Arc<AtomicBool>,
}

impl UinputSink for FakeSink {
    fn emit(&self, kind: u16, code: u16, value: i32) -> Result<()> {
        anyhow::ensure!(!self.broken.load(Ordering::SeqCst), "output failed");
        self.wire.lock().unwrap().push((kind, code, value));
        self.own.lock().unwrap().push((kind, code, value));
        Ok(())
    }
}

type TestProxy = ClickProxy<PadGrab<Node>, DualSink<FakeSink, FakeSink>, LogHaptic, EvdevPad<Node>>;

/// A grabbed fake pad behind the real proxy.
struct Rig {
    node: Node,
    proxy: Mutex<TestProxy>,
    cfg: Config,
    wire: Wire,
    /// What the virtual touchpad alone sent.
    pad_wire: Wire,
    broken: Arc<AtomicBool>,
    now: Instant,
    /// Time from one step to the next.
    pace: Duration,
}

impl Rig {
    fn new(device: &Device, settings: &str) -> Self {
        Self::on(Node::new(), device, settings)
    }

    fn on(node: Node, device: &Device, settings: &str) -> Self {
        let cfg: Config =
            toml::from_str(&format!("schema_version = 1\n{settings}")).expect(settings);
        cfg.validate().expect(settings);
        let info = pad_info(device);
        let (mut pad, _) = EvdevPad::new(node.clone(), &info, &cfg.touchpad).unwrap();
        pad.set_click_actions(click_actions(&cfg));
        let cfg = pad_config(&cfg, pad.force_active(), false);
        let grab = PadGrab {
            io: node.clone(),
            grabbed: AtomicBool::new(false),
        };
        let pointer = FakeSink::default();
        let (wire, broken) = (Arc::clone(&pointer.wire), Arc::clone(&pointer.broken));
        let pad_wire = Arc::clone(&pointer.own);
        let extras = FakeSink {
            wire: Arc::clone(&wire),
            broken: Arc::clone(&broken),
            own: Wire::default(),
        };
        let sink = pad_sink(pointer, extras, &info, pad.pressure_active());
        let geometry = pad.geometry();
        let mut proxy = TestProxy::new(ProxySettings::from(&cfg), grab, sink, LogHaptic, pad)
            .with_native_pad(geometry, info.kernel_lifts_late);
        proxy.set_pump_ready(true);
        proxy.attach(&DeviceReadyEvent {
            devnode: "/dev/input/event0".to_string(),
            transport: Transport::Usb,
            kind: ReadyKind::Ready,
        });
        assert!(node.state.lock().unwrap().grabbed);
        let mut rig = Self {
            node,
            proxy: Mutex::new(proxy),
            cfg,
            wire,
            pad_wire,
            broken,
            now: Instant::now(),
            pace: Duration::from_millis(100),
        };
        // The initial state read.
        rig.step();
        rig
    }

    fn grabbed(&self) -> bool {
        self.node.state.lock().unwrap().grabbed
    }

    fn health(&self, worker_finished: bool) -> Health {
        let patience = Duration::from_millis(5);
        health(&self.proxy, &self.node, worker_finished, patience)
    }

    fn step(&mut self) -> Vec<(u16, u16, i32)> {
        self.now += self.pace;
        let _ = self
            .proxy
            .lock()
            .unwrap()
            .handle_frame_at(&self.cfg, self.now);
        std::mem::take(&mut *self.wire.lock().unwrap())
    }

    /// Send one frame and return the button and tool keys it put on the wire.
    fn frame(&mut self, events: &[Event]) -> Vec<(u16, u16, i32)> {
        let mut events = events.to_vec();
        events.push(syn());
        self.node.push(&events);
        self.step()
    }
}

fn values(wire: &[(u16, u16, i32)], code: u16) -> Vec<i32> {
    wire.iter()
        .filter(|event| event.1 == code && event.0 != EV_SYN)
        .map(|event| event.2)
        .collect()
}

fn fingers(count: i32) -> Vec<Event> {
    let mut events: Vec<Event> = (0..count)
        .flat_map(|n| land(n, 10 + n, 500 + 300 * n, 600))
        .collect();
    events.push(key(BTN_TOUCH, 1));
    events
}

#[test]
fn l0_passes_motion_and_the_physical_click_and_scales_speed_once() {
    let mut rig = Rig::new(&l0_device(), "[pointer]\nspeed = 200");
    let down = rig.frame(&fingers(1));
    assert_eq!(values(&down, ABS_MT_POSITION_X), [500]);
    assert_eq!(values(&down, BTN_TOOL_FINGER), [1]);
    // No invented pressure or size on a pad that has none.
    assert!(values(&down, ABS_MT_PRESSURE).is_empty());
    assert!(values(&down, ABS_MT_TOUCH_MAJOR).is_empty());

    let press = rig.frame(&[abs(ABS_MT_POSITION_X, 510), key(BTN_LEFT, 1)]);
    assert_eq!(values(&press, ABS_MT_POSITION_X), [520]);
    assert_eq!(values(&press, BTN_LEFT), [1]);
    // The pad's own range limits the result, not the Apple pad's.
    let edge = rig.frame(&[abs(ABS_MT_POSITION_X, X_MAX)]);
    assert_eq!(values(&edge, ABS_MT_POSITION_X), [X_MAX]);
    assert!(values(&edge, BTN_LEFT).is_empty(), "still held");
    assert_eq!(values(&rig.frame(&[key(BTN_LEFT, 0)]), BTN_LEFT), [0]);
}

#[test]
fn l0_remaps_finger_counts_for_touches_and_physical_clicks() {
    let mut rig = Rig::new(&l0_device(), "[spoof.slide]\n3 = 4\n[spoof.click]\n3 = 2");
    let touch = rig.frame(&fingers(3));
    assert_eq!(values(&touch, BTN_TOOL_QUADTAP), [1]);
    let press = rig.frame(&[key(BTN_LEFT, 1)]);
    assert_eq!(values(&press, BTN_LEFT), [1]);
    assert_eq!(values(&press, BTN_TOOL_DOUBLETAP), [1]);
    let x = values(&press, ABS_MT_POSITION_X);
    // 0.75 mm apart at this pad's 31 units/mm, as on the Apple pad.
    assert_eq!((x.len(), x[1] - x[0]), (2, 24));
    let release = rig.frame(&[key(BTN_LEFT, 0)]);
    assert_eq!(values(&release, BTN_LEFT), [0]);
    assert_eq!(values(&release, BTN_TOOL_QUADTAP), [1]);
}

/// Five fingers land, then draw together (or apart) to `percent` of their
/// distance. Returns what the move and the lift put on the wire.
fn five_finger_move(rig: &mut Rig, percent: i32) -> Vec<(u16, u16, i32)> {
    rig.pace = Duration::from_millis(10);
    rig.frame(&fingers(5));
    let moved: Vec<Event> = (0..5)
        .flat_map(|n| {
            let x = 1100 + (300 * n - 600) * percent / 100;
            [abs(ABS_MT_SLOT, n), abs(ABS_MT_POSITION_X, x)]
        })
        .collect();
    let mut wire = rig.frame(&moved);
    wire.extend(rig.step());
    wire.extend(five_finger_lift(rig));
    wire
}

fn five_finger_lift(rig: &mut Rig) -> Vec<(u16, u16, i32)> {
    let mut lift: Vec<Event> = (0..5)
        .flat_map(|n| [abs(ABS_MT_SLOT, n), abs(ABS_MT_TRACKING_ID, -1)])
        .collect();
    lift.push(key(BTN_TOUCH, 0));
    let mut wire = rig.frame(&lift);
    // A tap's button is held for a moment.
    for _ in 0..10 {
        wire.extend(rig.step());
    }
    wire
}

const GESTURES: &str =
    "[gesture]\ntap_5 = \"left\"\npinch_in_5 = \"right\"\npinch_out_5 = \"middle\"";

#[test]
fn five_finger_gestures_work_with_and_without_pressure() {
    for device in [l0_device(), l1_device()] {
        for (percent, button) in [(100, BTN_LEFT), (60, BTN_RIGHT), (140, BTN_MIDDLE)] {
            let wire = five_finger_move(&mut Rig::new(&device, GESTURES), percent);
            for other in [BTN_LEFT, BTN_RIGHT, BTN_MIDDLE] {
                let expected: &[i32] = if other == button { &[1, 0] } else { &[] };
                assert_eq!(values(&wire, other), expected, "{percent}% {other:#x}");
            }
        }
    }
}

#[test]
fn pinch_distance_follows_the_size_of_the_pad() {
    // The same coordinates: 4.6 mm on a pad of 31 units/mm, 3.1 mm on one
    // that reports no size and is taken for 69 mm wide.
    let unsized_pad = || Node {
        resolution: 0,
        ..Node::new()
    };
    for (node, percent, pinches) in [
        (Node::new(), 60, true),
        (unsized_pad(), 60, false),
        (unsized_pad(), 40, true),
    ] {
        let wire = five_finger_move(&mut Rig::on(node, &l0_device(), GESTURES), percent);
        assert_eq!(!values(&wire, BTN_RIGHT).is_empty(), pinches, "{percent}%");
    }
}

#[test]
fn a_physical_click_is_not_a_five_finger_tap() {
    let mut rig = Rig::new(&l0_device(), "[gesture]\ntap_5 = \"right\"");
    rig.pace = Duration::from_millis(10);
    rig.frame(&fingers(5));
    let mut wire = rig.frame(&[key(BTN_LEFT, 1)]);
    wire.extend(rig.frame(&[key(BTN_LEFT, 0)]));
    wire.extend(five_finger_lift(&mut rig));
    assert_eq!(values(&wire, BTN_LEFT), [1, 0]);
    assert!(values(&wire, BTN_RIGHT).is_empty());
}

#[test]
fn a_tap_does_not_include_the_kernels_lift_delay() {
    // Recorded on a Dell Inspiron 5406: the last fingers lift without a
    // report, so the kernel ends the touch 100 ms later, here after 320 ms.
    // Other drivers add no delay, so there the touch really was that long.
    for (driver, hold_ms, taps) in [
        ("hid-multitouch", 220, 1),
        ("hid-multitouch", 420, 0),
        ("psmouse", 220, 0),
    ] {
        let mut device = l0_device();
        device.driver = driver;
        let mut rig = Rig::new(&device, "[gesture]\ntap_5 = \"right\"");
        rig.pace = Duration::from_millis(10);
        rig.frame(&fingers(5));
        let mut wire = Vec::new();
        for ms in (10..=hold_ms).step_by(10) {
            wire.extend(rig.frame(&[abs(ABS_MT_POSITION_X, 1700 + ms % 20)]));
        }
        for _ in 0..9 {
            wire.extend(rig.step());
        }
        wire.extend(five_finger_lift(&mut rig));
        let presses = values(&wire, BTN_RIGHT).iter().filter(|&&v| v == 1).count();
        assert_eq!(presses, taps, "{driver}, held {hold_ms} ms");
    }
}

#[test]
fn motion_is_smoothed_between_reports() {
    // `auto` on a 165 Hz monitor, 100 reports per second.
    let mut rig = Rig::new(&l0_device(), "");
    let display = Arc::new(DisplayRate::default());
    display.set(Some(165));
    rig.proxy.lock().unwrap().set_display(display);
    rig.pace = Duration::from_millis(1);
    let mut updates = Vec::new();
    for tracking in [1, 2] {
        let mut touch = land(0, tracking, 500, 600);
        touch.push(key(BTN_TOUCH, 1));
        rig.frame(&touch);
        let mut count = 0;
        for ms in 1..=300 {
            let wire = if ms % 10 == 0 {
                rig.frame(&[abs(ABS_MT_POSITION_X, 500 + 4 * ms)])
            } else {
                rig.step()
            };
            count += values(&wire, ABS_MT_POSITION_X).len();
        }
        updates.push(count);
        let lift = rig.frame(&[abs(ABS_MT_TRACKING_ID, -1), key(BTN_TOUCH, 0)]);
        assert_eq!(values(&lift, ABS_MT_TRACKING_ID), [-1]);
    }
    // 330 Hz for 0.3 s, less the first report's delay.
    assert!(
        updates.iter().all(|n| (90..=100).contains(n)),
        "{updates:?}"
    );
}

#[test]
fn slow_motion_is_smoothed_and_is_not_a_slow_pad() {
    // 100 reports per second, but the kernel passes on only those that change
    // something, here by at least 4 units: 40 when the finger moves slowly.
    let mut rig = Rig::new(&l0_device(), "");
    let display = Arc::new(DisplayRate::default());
    display.set(Some(60));
    rig.proxy.lock().unwrap().set_display(display);
    rig.pace = Duration::from_millis(1);
    let mut touch = |tracking, units_per_s: i32| {
        let mut down = land(0, tracking, 500, 600);
        down.push(key(BTN_TOUCH, 1));
        rig.frame(&down);
        let mut last = 500;
        let mut shown = 0;
        for ms in 1..=1000 {
            let x = 500 + units_per_s * ms / 1000 / 4 * 4;
            let wire = if ms % 10 == 0 && x != last {
                last = x;
                rig.frame(&[abs(ABS_MT_POSITION_X, x)])
            } else {
                rig.step()
            };
            shown += values(&wire, ABS_MT_POSITION_X).len();
        }
        rig.frame(&[abs(ABS_MT_TRACKING_ID, -1), key(BTN_TOUCH, 0)]);
        (shown, rig.proxy.lock().unwrap().rates_hz())
    };
    let (shown, _) = touch(1, 160);
    assert!((90..=120).contains(&shown), "{shown} of 40 reports");
    let (_, rates) = touch(2, 1000);
    assert_eq!((rates.0.map(f64::round), rates.1), (Some(100.0), Some(120)));
    let (_, rates) = touch(3, 40);
    assert_eq!((rates.0.map(f64::round), rates.1), (Some(100.0), Some(120)));
}

#[test]
fn a_five_finger_drag_works_without_pressure() {
    const KEY_LEFTMETA: u16 = 125;
    const DRAG: &str = "[slide]\nslide_5 = \"super+left\"\n[spoof.slide]\n5 = 1\n";
    // Alone, and with a gesture that could also begin with five fingers.
    for settings in [DRAG.to_string(), format!("{DRAG}{GESTURES}")] {
        for device in [l0_device(), l1_device()] {
            let mut rig = Rig::new(&device, &settings);
            rig.pace = Duration::from_millis(10);
            let mut wire = rig.frame(&fingers(5));
            // 40 mm to the side with all fingers.
            for step in 1..=40 {
                let moved: Vec<Event> = (0..5)
                    .flat_map(|n| {
                        let x = 500 + 300 * n + 31 * step;
                        [abs(ABS_MT_SLOT, n), abs(ABS_MT_POSITION_X, x)]
                    })
                    .collect();
                wire.extend(rig.frame(&moved));
            }
            assert_eq!(values(&wire, BTN_LEFT), [1], "held: {settings}");
            assert_eq!(values(&wire, KEY_LEFTMETA), [1]);
            assert_eq!(values(&wire, BTN_TOOL_FINGER).last(), Some(&1));
            let x = values(&wire, ABS_X);
            assert!(x[x.len() - 1] - x[0] > 30 * 31, "the window follows");

            // The pad's own click ends the drag and is passed on.
            let click = rig.frame(&[key(BTN_LEFT, 1)]);
            assert_eq!(values(&click, KEY_LEFTMETA), [0]);
            assert_eq!(values(&rig.pad_wire.lock().unwrap(), BTN_LEFT), [1]);
            assert_eq!(values(&click, BTN_LEFT).len(), 2, "the drag's own goes up");
            let wire = five_finger_lift(&mut rig);
            assert!(!values(&wire, KEY_LEFTMETA).contains(&1));
            assert_eq!(values(&rig.frame(&[key(BTN_LEFT, 0)]), BTN_LEFT), [0]);
        }
    }
}

#[test]
fn a_physical_click_runs_the_users_own_action_for_that_finger_count() {
    let settings = "[click]\nclick_3 = \"super+left\"\nclick_4 = \"middle\"";
    for device in [l0_device(), l1_device()] {
        let mut rig = Rig::new(&device, settings);
        rig.frame(&fingers(3));
        let press = rig.frame(&[key(BTN_LEFT, 1)]);
        assert_eq!(values(&press, 125), [1], "super");
        assert_eq!(values(&press, BTN_LEFT), [1]);
        // Lifting one finger while clicking changes nothing.
        let fewer = rig.frame(&[abs(ABS_MT_SLOT, 2), abs(ABS_MT_TRACKING_ID, -1)]);
        assert!(values(&fewer, 125).is_empty() && values(&fewer, BTN_LEFT).is_empty());
        let release = rig.frame(&[key(BTN_LEFT, 0)]);
        assert_eq!(values(&release, 125), [0]);
        assert_eq!(values(&release, BTN_LEFT), [0]);

        // Two fingers have the default action: the desktop decides.
        let press = rig.frame(&[key(BTN_LEFT, 1)]);
        assert_eq!(values(&press, BTN_LEFT), [1]);
        assert!(values(&press, BTN_RIGHT).is_empty());
    }

    // Buttons next to the pad are never a click of the pad.
    let mut device = l0_device();
    device.props.pop();
    device.keys.extend([BTN_RIGHT, BTN_MIDDLE]);
    let mut rig = Rig::new(&device, settings);
    rig.frame(&fingers(3));
    let press = rig.frame(&[key(BTN_LEFT, 1)]);
    assert_eq!(values(&press, BTN_LEFT), [1]);
    assert!(values(&press, 125).is_empty());
}

#[test]
fn only_the_pads_own_press_is_a_button_of_a_clickpad() {
    // libinput would turn any other into a right click, or drop it.
    let settings = "[click]\nclick_2 = \"left\"\nclick_3 = \"right\"\n\
                    [gesture]\ntap_5 = \"left\"\n[spoof.click]\n1 = 2";
    let mut advertises_right = l0_device();
    advertises_right.keys.push(BTN_RIGHT);
    for device in [l0_device(), advertises_right] {
        let mut rig = Rig::new(&device, settings);
        rig.pace = Duration::from_millis(60);
        for (count, button) in [(2, BTN_LEFT), (3, BTN_RIGHT)] {
            rig.frame(&fingers(count));
            let press = rig.frame(&[key(BTN_LEFT, 1)]);
            assert_eq!(values(&press, button), [1]);
            // Four contacts for one report: not a tap for libinput.
            assert_eq!(values(&press, BTN_TOOL_QUADTAP), [1]);
            assert_eq!(values(&rig.frame(&[key(BTN_LEFT, 0)]), button), [0]);
            five_finger_lift(&mut rig);
        }
        rig.frame(&fingers(5));
        assert_eq!(values(&five_finger_lift(&mut rig), BTN_LEFT), [1, 0]);
        for code in [BTN_LEFT, BTN_RIGHT] {
            assert!(values(&rig.pad_wire.lock().unwrap(), code).is_empty());
        }

        rig.frame(&fingers(1));
        let press = rig.frame(&[key(BTN_LEFT, 1)]);
        assert_eq!(values(&press, BTN_TOOL_DOUBLETAP), [1], "[spoof.click]");
        assert_eq!(values(&rig.pad_wire.lock().unwrap(), BTN_LEFT), [1]);
        // A lost session lets go of it.
        rig.node.fail(libc::ENODEV);
        rig.step();
        assert_eq!(values(&rig.pad_wire.lock().unwrap(), BTN_LEFT), [1, 0]);
    }
}

#[test]
fn separate_buttons_are_passed_on() {
    let mut device = l0_device();
    device.props.pop();
    device.keys.extend([BTN_RIGHT, BTN_MIDDLE]);
    let mut rig = Rig::new(&device, "");
    let press = rig.frame(&[key(BTN_RIGHT, 1), key(BTN_MIDDLE, 1)]);
    assert_eq!(values(&press, BTN_RIGHT), [1]);
    assert_eq!(values(&press, BTN_MIDDLE), [1]);
    assert_eq!(values(&press, BTN_TOUCH), [0], "a button is not a touch");
    let release = rig.frame(&[key(BTN_RIGHT, 0)]);
    assert_eq!(values(&release, BTN_RIGHT), [0]);
    assert!(values(&release, BTN_MIDDLE).is_empty());
    // A lost session lets go of what is still held.
    rig.node.fail(libc::ENODEV);
    assert_eq!(values(&rig.step(), BTN_MIDDLE), [0]);
}

#[test]
fn l1_clicks_forces_and_slides_at_the_users_pressures() {
    let mut rig = Rig::new(
        &l1_device(),
        "[touchpad]\npress_pressure = 300\nrelease_pressure = 200\nforce_pressure = 700\n\
         [click]\nclick_2 = \"right\"\n[force]\nforce_2 = \"middle\"\n[slide]\nslide_1 = \"left\"",
    );
    let pressure = |slot, value| [abs(ABS_MT_SLOT, slot), abs(ABS_MT_PRESSURE, value)];

    // 299 would be a firm press by any Apple number.
    let mut touch = fingers(2);
    touch.push(abs(ABS_MT_PRESSURE, 299));
    let light = rig.frame(&touch);
    assert!(values(&light, BTN_RIGHT).is_empty());
    assert_eq!(values(&light, ABS_MT_PRESSURE), [0, 299], "raw values");

    // The pad's own switch does not click a second time.
    let mut press = pressure(1, 300).to_vec();
    press.push(key(BTN_LEFT, 1));
    let press = rig.frame(&press);
    assert_eq!(values(&press, BTN_RIGHT), [1]);
    assert!(values(&press, BTN_LEFT).is_empty());

    let mut force = rig.frame(&pressure(1, 700));
    for _ in 0..3 {
        force.extend(rig.step());
    }
    assert_eq!(
        values(&force, BTN_RIGHT),
        [0],
        "cut mode releases the click"
    );
    assert_eq!(values(&force, BTN_MIDDLE), [1]);
    assert_eq!(values(&rig.frame(&pressure(1, 200)), BTN_MIDDLE), [0]);

    // One light finger holds the slide action.
    let slide = rig.frame(&[abs(ABS_MT_SLOT, 1), abs(ABS_MT_TRACKING_ID, -1)]);
    assert_eq!(values(&slide, BTN_LEFT), [1]);
}

#[test]
fn haptics_follow_the_touchpad_strength() {
    let mut cfg = Config::default();
    cfg.haptics.haptic = 200;
    cfg.haptics.force_haptic = Some(200);
    cfg.haptics.single_release_haptic = false;
    cfg.touchpad.haptic_strength = 40;
    for (driven, strength) in [(true, 40), (false, 0)] {
        let applied = pad_config(&cfg, true, driven);
        assert_eq!(applied.haptics.haptic, strength);
        assert_eq!(applied.effective_force_haptic(), strength);
        assert!(!applied.haptics.single_release_haptic);
    }
}

#[test]
fn a_touch_that_becomes_a_palm_does_not_click() {
    let settings = "[touchpad]\npress_pressure = 300\nrelease_pressure = 200";
    for (tool, clicks) in [(0, 1), (2, 0)] {
        let mut rig = Rig::new(&l1_device(), settings);
        rig.frame(&fingers(1));
        let press = rig.frame(&[abs(ABS_MT_TOOL_TYPE, tool), abs(ABS_MT_PRESSURE, 900)]);
        assert_eq!(values(&press, BTN_LEFT).len(), clicks, "tool {tool}");
    }
}

#[test]
fn a_touch_that_becomes_a_palm_does_not_start_a_slide() {
    let settings =
        "[touchpad]\npress_pressure = 300\nrelease_pressure = 200\n[slide]\nslide_1 = \"left\"";
    for (tool, pressure, slides) in [(0, 100, 1), (2, 250, 0)] {
        let mut rig = Rig::new(&l1_device(), settings);
        let mut touch = fingers(1);
        touch.push(abs(ABS_MT_PRESSURE, 250));
        let mut wire = rig.frame(&touch);
        wire.extend(rig.frame(&[abs(ABS_MT_TOOL_TYPE, tool), abs(ABS_MT_PRESSURE, pressure)]));
        wire.extend(rig.step());
        assert_eq!(values(&wire, BTN_LEFT).len(), slides, "tool {tool}");
    }
}

#[test]
fn l1_without_thresholds_uses_the_physical_click() {
    let mut rig = Rig::new(&l1_device(), "[click]\nsensitivity = 5");
    let mut press = fingers(1);
    press.extend([abs(ABS_MT_PRESSURE, PRESSURE_MAX), key(BTN_LEFT, 1)]);
    let press = rig.frame(&press);
    assert_eq!(values(&press, BTN_LEFT), [1]);
    assert!(values(&press, BTN_RIGHT).is_empty());
}

#[test]
fn read_and_output_errors_give_the_pad_back() {
    for output in [false, true] {
        let mut rig = Rig::new(&l0_device(), "");
        rig.frame(&fingers(1));
        assert_eq!(rig.health(false), Health::Serving);
        if output {
            rig.broken.store(true, Ordering::SeqCst);
            rig.frame(&[abs(ABS_MT_POSITION_X, 900)]);
        } else {
            rig.node.fail(libc::ENODEV);
            let end = rig.step();
            assert_eq!(values(&end, ABS_MT_TRACKING_ID), [-1]);
        }
        assert!(!rig.grabbed(), "output: {output}");
        assert_eq!(rig.health(false), Health::Ended);
    }
}

#[test]
fn a_dead_or_hanging_pump_gives_the_pad_back() {
    for dead in [true, false] {
        let rig = Rig::new(&l0_device(), "");
        assert_eq!(rig.health(false), Health::Serving);
        assert!(rig.grabbed());
        let hanging = (!dead).then(|| rig.proxy.lock().unwrap());
        assert_eq!(rig.health(dead), Health::Stuck);
        assert!(!rig.grabbed(), "dead: {dead}");
        drop(hanging);
    }
}

#[test]
fn a_touch_that_races_the_grab_stays_with_the_desktop() {
    let node = Node::new();
    let grab = PadGrab {
        io: node.clone(),
        grabbed: AtomicBool::new(false),
    };
    node.state.lock().unwrap().touched_on_grab = true;
    assert!(grab.grab().is_err());
    assert!(!grab.is_grabbed() && !node.state.lock().unwrap().grabbed);
}

#[test]
fn selection_never_guesses() {
    let dir = tempfile::tempdir().unwrap();
    let mut usb = l0_device();
    usb.name = "USB Touchpad";
    usb.id[0] = 0x03;
    let one = evdev_generic::scan(&sysfs(dir.path(), &[usb.clone(), l0_device()]));
    assert_eq!(select("auto", &one).unwrap().name, l0_device().name);
    assert_eq!(select(l0_device().name, &one).unwrap().event, "event1");
    assert_eq!(select(usb.name, &one).unwrap().event, "event0");
    assert!(select("other", &one)
        .unwrap_err()
        .to_string()
        .contains("no touchpad"));

    let dir = tempfile::tempdir().unwrap();
    let two = evdev_generic::scan(&sysfs(dir.path(), &[l0_device(), l1_device(), l1_device()]));
    let error = select("auto", &two).unwrap_err().to_string();
    assert!(error.contains(l0_device().name) && error.contains(l1_device().name));
    assert!(select(l0_device().name, &two).is_ok());
    assert!(select(l1_device().name, &two).is_err(), "same name twice");
    assert!(select("auto", &[]).is_err());
}

#[test]
fn off_by_default_and_without_enhanced_clicks() {
    let mut cfg = Config::default();
    assert!(
        TouchpadSession::new(&cfg, Default::default(), Default::default())
            .cfg
            .is_none()
    );
    cfg.touchpad.device = "auto".to_string();
    assert!(
        TouchpadSession::new(&cfg, Default::default(), Default::default())
            .cfg
            .is_some()
    );
    cfg.enhanced_clicks = false;
    assert!(
        TouchpadSession::new(&cfg, Default::default(), Default::default())
            .cfg
            .is_none()
    );
}

#[test]
fn new_settings_wait_for_the_pads_button_and_reach_the_session() {
    let mut device = l0_device();
    device.props.pop();
    let mut rig = Rig::new(&device, "");
    let faster = Config::default();
    assert!(rig.proxy.lock().unwrap().is_idle());
    rig.frame(&[key(BTN_LEFT, 1)]);
    assert!(!rig.proxy.lock().unwrap().reconfigure(&faster));
    rig.frame(&[key(BTN_LEFT, 0)]);
    assert!(rig.proxy.lock().unwrap().reconfigure(&faster));

    let now = Instant::now();
    let mut session = TouchpadSession::new(&faster, Default::default(), Default::default());
    let mut wanted = faster.clone();
    wanted.touchpad.device = "auto".into();
    assert!(session.apply_config(&wanted, now + SCAN_INTERVAL));
    assert_eq!(session.cfg.as_ref(), Some(&wanted));
    assert_eq!(session.next_scan, now + SCAN_INTERVAL, "looked for at once");
    assert!(session.apply_config(&faster, now));
    assert!(session.cfg.is_none());
}

#[test]
fn report_names_the_pad_its_tier_and_what_is_inactive() {
    let dir = tempfile::tempdir().unwrap();
    let class = sysfs(dir.path(), &[l1_device()]);
    let mut cfg = Config::default();
    let off = report(Some(&cfg), &class);
    assert!(!off.selected && !off.failed);
    assert!(off.text.contains("opt in with [touchpad]"), "{}", off.text);

    cfg.touchpad = TouchpadConfig {
        device: "auto".to_string(),
        ..TouchpadConfig::default()
    };
    let defaults = report(Some(&cfg), &class);
    assert!(defaults.selected && !defaults.failed);
    assert!(defaults.text.contains("tier L1") && defaults.text.contains("selected"));
    assert!(!defaults.text.contains("inactive"), "{}", defaults.text);
    assert!(defaults.text.contains("not checked here"));

    cfg.haptics.haptic = 9;
    cfg.click.sensitivity = 64;
    cfg.click.click_4 = "super".into();
    cfg.slide.slide_5 = "super+left".into();
    let changed = report(Some(&cfg), &class).text;
    for setting in ["[haptics]", "sensitivity"] {
        assert!(changed.contains(setting), "{setting} missing: {changed}");
    }
    assert!(!changed.contains("[slide]") && !changed.contains("click_1..5"));
    cfg.touchpad.press_pressure = 300;
    cfg.touchpad.release_pressure = 200;
    let pressure = report(Some(&cfg), &class).text;
    assert!(pressure.contains("sensitivity"));

    let name = evdev_generic::scan(&class)[0].name.clone();
    let own = Config::parse(&format!(
        "schema_version = 1\ntouchpad.device = \"auto\"\n\
         [[trackpad]]\nid = {name:?}\nclick.margin = 9"
    ));
    let own = report(Some(&own.unwrap()), &class).text;
    assert!(own.contains("sensitivity"), "its section counts: {own}");

    let dir = tempfile::tempdir().unwrap();
    let mut haptic = Config::default();
    haptic.touchpad.device = "auto".to_string();
    haptic.haptics.single_release_haptic = false;
    let class = sysfs(dir.path(), &[haptic_device()]);
    let text = report(Some(&haptic), &class).text;
    assert!(
        text.contains("tier L2s") && !text.contains("inactive"),
        "{text}"
    );
    haptic.haptics.haptic = 9;
    let text = report(Some(&haptic), &class).text;
    assert!(
        text.contains("[haptics] except single_release_haptic"),
        "{text}"
    );

    let mut four = l1_device();
    four.keys.retain(|&key| key != BTN_TOOL_QUINTTAP);
    cfg.gesture.tap_5 = "super".into();
    for (device, inactive) in [(l1_device(), false), (four, true)] {
        let dir = tempfile::tempdir().unwrap();
        let text = report(Some(&cfg), &sysfs(dir.path(), &[device])).text;
        assert_eq!(text.contains("[gesture]"), inactive, "{text}");
    }

    // Off means the service does not use it, so doctor must not count on it.
    cfg.enhanced_clicks = false;
    let off = report(Some(&cfg), &class);
    assert!(!off.selected && off.text.contains("enhanced_clicks = false"));
    cfg.enhanced_clicks = true;

    cfg.touchpad.device = "gone".to_string();
    let missing = report(Some(&cfg), &class);
    assert!(!missing.selected && missing.failed);
    assert!(missing.text.contains("[FAIL]"));
}

#[test]
fn state_says_why_a_touchpad_is_native() {
    let dir = tempfile::tempdir().unwrap();
    let class = sysfs(dir.path(), &[l1_device()]);
    let native = |cfg: &Config| {
        let session = TouchpadSession::new(cfg, Default::default(), Default::default());
        let state = session.state(cfg, &[], &class).unwrap();
        assert_eq!((state.len(), state[0].connection), (1, "built_in"));
        assert!(state[0].size_mm.is_none() && state[0].pressure.is_some());
        state[0].native.as_ref().unwrap().reason
    };
    let mut cfg = Config::default();
    assert_eq!(native(&cfg), "not_selected");
    cfg.touchpad.device = "auto".to_string();
    assert_eq!(native(&cfg), "starting");
    cfg.enhanced_clicks = false;
    assert_eq!(native(&cfg), "off");

    // The bus counts, except that a MacBook's own trackpad is on USB.
    let mut external = l1_device();
    external.id[0] = 0x03;
    let dir = tempfile::tempdir().unwrap();
    let class = sysfs(dir.path(), &[external, macbook_device()]);
    let session = TouchpadSession::new(&cfg, Default::default(), Default::default());
    let state = session.state(&cfg, &[], &class).unwrap();
    let mut places: Vec<_> = state
        .iter()
        .map(|pad| (pad.connection, pad.model))
        .collect();
    places.sort_unstable();
    assert_eq!(places, [("built_in", "macbook"), ("usb", "other")]);
}

#[test]
fn external_clickpad_needs_a_name_and_can_return_on_another_node() {
    for bus in [crate::discovery::BUS_USB, crate::discovery::BUS_BLUETOOTH] {
        let mut pad = l0_device();
        pad.id[0] = bus;
        pad.name = "External Touchpad";
        let dir = tempfile::tempdir().unwrap();
        let class = sysfs(dir.path(), &[pad.clone()]);
        let pads = evdev_generic::scan(&class);
        assert!(select("auto", &pads).is_err());
        assert_eq!(select(pad.name, &pads).unwrap().event, "event0");
        let mut cfg = Config::default();
        cfg.touchpad.device = pad.name.into();
        assert!(report(Some(&cfg), &class).selected);
        let mut rig = Rig::new(&pad, "[click]\nclick_3 = \"super+left\"");
        rig.frame(&fingers(3));
        assert_eq!(values(&rig.frame(&[key(BTN_LEFT, 1)]), 125), [1]);
        rig.node.fail(libc::ENODEV);
        rig.step();
        assert!(!rig.grabbed());
        assert_eq!(rig.health(false), Health::Ended);

        let dir = tempfile::tempdir().unwrap();
        let pads = evdev_generic::scan(&sysfs(dir.path(), &[l1_device(), pad.clone()]));
        assert_eq!(select(pad.name, &pads).unwrap().event, "event1");
        assert_eq!(select("auto", &pads).unwrap().event, "event0");
    }
}
