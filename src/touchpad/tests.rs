use super::*;
use crate::config::TouchpadConfig;
use crate::evdev_generic::fixture::*;
use crate::evdev_generic::Event;
use crate::proxy::*;
use std::sync::atomic::Ordering;

type Wire = Arc<Mutex<Vec<(u16, u16, i32)>>>;

#[derive(Default)]
struct FakeGrab {
    grabbed: Arc<AtomicBool>,
}

impl GrabDevice for FakeGrab {
    fn grab(&self) -> Result<()> {
        self.grabbed.store(true, Ordering::SeqCst);
        Ok(())
    }
    fn ungrab(&self) {
        self.grabbed.store(false, Ordering::SeqCst);
    }
    fn is_grabbed(&self) -> bool {
        self.grabbed.load(Ordering::SeqCst)
    }
}

#[derive(Default)]
struct FakeSink {
    wire: Wire,
    broken: Arc<AtomicBool>,
}

impl UinputSink for FakeSink {
    fn emit(&self, kind: u16, code: u16, value: i32) -> Result<()> {
        anyhow::ensure!(!self.broken.load(Ordering::SeqCst), "output failed");
        self.wire.lock().unwrap().push((kind, code, value));
        Ok(())
    }
}

type TestProxy = ClickProxy<FakeGrab, FakeSink, LogHaptic, EvdevPad<Node>>;

/// A grabbed fake pad behind the real proxy.
struct Rig {
    node: Node,
    proxy: Mutex<TestProxy>,
    cfg: Config,
    grabbed: Arc<AtomicBool>,
    wire: Wire,
    broken: Arc<AtomicBool>,
    now: Instant,
}

impl Rig {
    fn new(device: &Device, settings: &str) -> Self {
        let cfg: Config =
            toml::from_str(&format!("schema_version = 1\n{settings}")).expect(settings);
        cfg.validate().expect(settings);
        let node = Node::new();
        let (pad, _) = EvdevPad::new(node.clone(), &pad_info(device), &cfg.touchpad).unwrap();
        let cfg = pad_config(&cfg, pad.pressure_active(), pad.force_active());
        let (grab, sink) = (FakeGrab::default(), FakeSink::default());
        let (grabbed, wire) = (Arc::clone(&grab.grabbed), Arc::clone(&sink.wire));
        let broken = Arc::clone(&sink.broken);
        let geometry = pad.geometry();
        let mut proxy = TestProxy::new(ProxySettings::from(&cfg), grab, sink, LogHaptic, pad)
            .with_native_pad(geometry);
        proxy.set_pump_ready(true);
        proxy.attach(&DeviceReadyEvent {
            devnode: "/dev/input/event0".to_string(),
            transport: Transport::Usb,
            kind: ReadyKind::Ready,
        });
        assert!(grabbed.load(Ordering::SeqCst));
        let mut rig = Self {
            node,
            proxy: Mutex::new(proxy),
            cfg,
            grabbed,
            wire,
            broken,
            now: Instant::now(),
        };
        // The initial state read.
        rig.step();
        rig
    }

    fn step(&mut self) -> Vec<(u16, u16, i32)> {
        self.now += Duration::from_millis(100);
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
    let mut rig = Rig::new(
        &l0_device(),
        "[slide]\nslide_3 = \"super+left\"\n[spoof.slide]\n3 = 4\n[spoof.click]\n3 = 2",
    );
    let touch = rig.frame(&fingers(3));
    assert_eq!(values(&touch, BTN_TOOL_QUADTAP), [1]);
    // Slides need pressure: the mapped action stays inactive.
    assert!(values(&touch, BTN_LEFT).is_empty());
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
fn l1_without_thresholds_uses_the_physical_click() {
    let mut rig = Rig::new(
        &l1_device(),
        "[click]\nsensitivity = 5\nclick_1 = \"right\"",
    );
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
        assert_eq!(health(&rig.proxy, false, STUCK_AFTER), Health::Serving);
        if output {
            rig.broken.store(true, Ordering::SeqCst);
            rig.frame(&[abs(ABS_MT_POSITION_X, 900)]);
        } else {
            rig.node.fail(libc::ENODEV);
            let end = rig.step();
            assert_eq!(values(&end, ABS_MT_TRACKING_ID), [-1]);
        }
        assert!(!rig.grabbed.load(Ordering::SeqCst), "output: {output}");
        assert_eq!(health(&rig.proxy, false, STUCK_AFTER), Health::Ended);
    }
}

#[test]
fn a_dead_or_hanging_pump_is_noticed() {
    let rig = Rig::new(&l0_device(), "");
    assert_eq!(health(&rig.proxy, true, STUCK_AFTER), Health::Stuck);
    let held = rig.proxy.lock().unwrap();
    let patience = Duration::from_millis(5);
    assert_eq!(health(&rig.proxy, false, patience), Health::Stuck);
    drop(held);
    assert_eq!(health(&rig.proxy, false, patience), Health::Serving);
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
    for (device, reason) in [("USB Touchpad", "not supported"), ("other", "no touchpad")] {
        let error = select(device, &one).unwrap_err().to_string();
        assert!(error.contains(reason), "{error}");
    }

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
    assert!(TouchpadSession::new(&cfg).cfg.is_none());
    cfg.touchpad.device = "auto".to_string();
    assert!(TouchpadSession::new(&cfg).cfg.is_some());
    cfg.enhanced_clicks = false;
    assert!(TouchpadSession::new(&cfg).cfg.is_none());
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

    cfg.haptics.haptic = 9;
    cfg.click.sensitivity = 64;
    cfg.click.click_4 = "super".into();
    cfg.slide.slide_5 = "super+left".into();
    let changed = report(Some(&cfg), &class).text;
    for setting in ["[haptics]", "sensitivity", "click_1..5", "[slide]"] {
        assert!(changed.contains(setting), "{setting} missing: {changed}");
    }
    cfg.touchpad.press_pressure = 300;
    cfg.touchpad.release_pressure = 200;
    let pressure = report(Some(&cfg), &class).text;
    assert!(pressure.contains("sensitivity") && !pressure.contains("[slide]"));

    cfg.touchpad.device = "gone".to_string();
    let missing = report(Some(&cfg), &class);
    assert!(!missing.selected && missing.failed);
    assert!(missing.text.contains("[FAIL]"));
}
