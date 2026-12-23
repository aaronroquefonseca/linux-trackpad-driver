//! Live settings changes against a running session: no host devices.
use super::*;
use crate::pump::pump_once_at;

fn config(text: &str) -> Config {
    let cfg: Config = toml::from_str(&format!("schema_version = 1\n{text}")).unwrap();
    cfg.validate().unwrap();
    cfg
}

/// Codes left down on a node after replaying its whole wire log.
fn still_down(sink: &FakeUinput) -> Vec<u16> {
    let mut down = std::collections::BTreeSet::new();
    for (ty, code, value) in wire_events(sink) {
        if ty == EV_KEY && value == 0 {
            down.remove(&code);
        } else if ty == EV_KEY {
            down.insert(code);
        }
    }
    down.into_iter().collect()
}

#[test]
fn settings_change_only_between_gestures() {
    let before = config(
        r#"
[click]
sensitivity = 60
click_1 = "left"
click_2 = { action = "super+right", stagger_ms = 200 }
[force]
force_offset = 60
force_1 = "super+back"
[slide]
slide_3 = "ctrl+left"
[spoof.slide]
4 = 1
"#,
    );
    // Every held contact below would press under these thresholds, and none
    // of the held actions exist here any more.
    let after = config("[click]\nsensitivity = 5\nclick_1 = \"middle\"");
    let fingers = |n: u8, pressure| {
        (1..=n)
            .map(|id| finger(id, pressure, i32::from(id) * 300, 0))
            .collect::<Vec<_>>()
    };
    for (gesture, held, clicks) in [
        ("rest", fingers(1, 20), 0),
        ("click", fingers(1, 70), 0),
        ("staggered click", fingers(2, 70), 0),
        ("force", fingers(1, 200), 0),
        ("slide", fingers(3, 20), 0),
        ("spoof", fingers(4, 20), 0),
        ("bare button", vec![], 1),
    ] {
        let sinks = TestSinks::new();
        let haptic = Arc::new(FakeHaptic::new());
        let mut script: Vec<_> = (0..4)
            .map(|_| Ok(Some(frame(held.clone(), clicks))))
            .collect();
        script.push(Ok(Some(frame(vec![], 0))));
        let proxy = Arc::new(Mutex::new(drive_ready_proxy(&sinks, &haptic, script)));
        let t0 = std::time::Instant::now();
        for i in 0..4 {
            pump_once_at(&proxy, &before, spaced_at(t0, i));
            let mark = wire_events(&sinks.pointer).len();
            assert!(
                !proxy.lock().unwrap().reconfigure(&after),
                "{gesture}: changed mid-gesture"
            );
            assert_eq!(wire_events(&sinks.pointer).len(), mark, "{gesture}");
        }
        assert!(
            !sinks.pointer.has(EV_KEY, BTN_MIDDLE, 1),
            "{gesture}: phantom press"
        );
        // Lift, then let the release debounce expire.
        pump_once_at(&proxy, &before, spaced_at(t0, 4));
        pump_once_at(&proxy, &before, spaced_at(t0, 5));
        assert_eq!(still_down(&sinks.pointer), [0u16; 0], "{gesture}");
        assert_eq!(still_down(&sinks.extras), [0u16; 0], "{gesture}");
        assert!(proxy.lock().unwrap().reconfigure(&after), "{gesture}");

        // The pump still holds its startup copy; the new settings win.
        proxy.lock().unwrap().replace_source(ScriptSource::new(vec![
            Ok(Some(frame(fingers(1, 20), 0))),
            Ok(Some(frame(vec![], 0))),
        ]));
        pump_once_at(&proxy, &before, spaced_at(t0, 10));
        assert_eq!(key_values(&sinks.pointer, BTN_MIDDLE), [1], "{gesture}");
        pump_once_at(&proxy, &before, spaced_at(t0, 11));
        assert_eq!(key_values(&sinks.pointer, BTN_MIDDLE), [1, 0], "{gesture}");
    }
}

#[test]
fn enhanced_clicks_toggles_the_session_live() {
    let grab = Arc::new(FakeGrab::ok());
    let sinks = TestSinks::new();
    let haptic = Arc::new(FakeHaptic::new());
    let control = Arc::new(crate::pump::PumpControl::new().unwrap());
    let manager = test_manager(&grab, &sinks, &haptic).with_control(Arc::clone(&control));
    let ready = usb_ready("/dev/hidraw1");
    let on = Config::default();
    let off = config("enhanced_clicks = false");
    let press = || {
        ScriptSource::new(vec![
            Ok(Some(frame(vec![finger(1, 200, 100, 60)], 0))),
            Ok(Some(frame(vec![], 0))),
        ])
    };
    manager.finish_attach(&ready, press(), |_| {});
    let t0 = std::time::Instant::now();
    pump_once_at(manager.proxy(), &on, t0);
    assert!(
        !manager.apply_config(&off),
        "a held click keeps its session"
    );
    assert!(grab.is_grabbed());
    pump_once_at(manager.proxy(), &on, spaced_at(t0, 1));
    pump_once_at(manager.proxy(), &on, spaced_at(t0, 2));

    control.drain();
    assert!(manager.apply_config(&off));
    assert!(control_wakes_within(
        &control,
        std::time::Duration::from_secs(2)
    ));
    assert!(!grab.is_grabbed(), "kernel input must be back");
    assert!(sinks.pointer.was_destroyed() && sinks.extras.was_destroyed());
    assert_eq!(still_down(&sinks.pointer), [0u16; 0]);
    assert!(!manager.proxy().lock().unwrap().is_attached());

    // Off again is a no-op; on leaves the node free for a fresh attach.
    assert!(manager.apply_config(&off));
    assert!(manager.apply_config(&on));
    assert!(!grab.is_grabbed(), "only an attach may take the grab");
    manager.finish_attach(&ready, press(), |_| {});
    assert!(grab.is_grabbed());
}
