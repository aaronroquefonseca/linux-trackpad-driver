//! Example trackpads, to see the app without a driver.

use crate::settings::{Catalog, Layers, Settings, Value};
use crate::trackpad::{Model, Pressure, Told, Trackpad};

pub fn trackpads() -> Vec<Trackpad> {
    let magic = Trackpad {
        id: "magic-usb-c".into(),
        ids: vec![],
        node: String::new(),
        name: "Magic Trackpad".into(),
        has_twin: false,
        kernel_name: String::new(),
        model: Model::MagicUsbC,
        color: Told::from_number(Some(34)),
        connection: "Bluetooth",
        size_mm: (160., 114.9),
        fingers: 5,
        pressure: Pressure::Magic,
        buzz: true,
        report_hz: Some(90),
        output_hz: None,
        used: Default::default(),
        native: None,
    };
    let laptop = Trackpad {
        id: "laptop".into(),
        name: "Laptop touchpad".into(),
        kernel_name: "ELAN0A00:00 04F3:3183 Touchpad".into(),
        model: Model::Laptop,
        color: Told::Nothing,
        connection: "Built in",
        size_mm: (105., 68.),
        fingers: 5,
        pressure: Pressure::None,
        buzz: false,
        ..magic.clone()
    };
    let mut all = vec![
        magic.clone(),
        Trackpad {
            id: "magic-lightning".into(),
            name: "Magic Trackpad 2".into(),
            model: Model::MagicLightning,
            color: Told::Nothing,
            connection: "USB",
            report_hz: Some(110),
            ..magic
        },
        laptop.clone(),
        Trackpad {
            id: "laptop-pressure".into(),
            name: "Pressure touchpad".into(),
            kernel_name: "SYNA8004:00 06CB:CD8B Touchpad".into(),
            size_mm: (115., 73.),
            pressure: Pressure::Own {
                max: 255,
                unit: "",
                default: (0, 0),
            },
            ..laptop.clone()
        },
        Trackpad {
            id: "laptop-haptic".into(),
            name: "Haptic touchpad".into(),
            kernel_name: "GXTP5100:00 27C6:01E9 Touchpad".into(),
            size_mm: (125., 80.),
            pressure: Pressure::Own {
                max: 500,
                unit: "g",
                default: (130, 105),
            },
            buzz: true,
            ..laptop
        },
    ];
    let catalog = catalog();
    for pad in &mut all {
        let keys = catalog.specs.keys();
        pad.used = keys.filter(|key| uses(pad, key)).cloned().collect();
        pad.ids = vec![pad.id.clone()];
    }
    all
}

/// Whether a setting does anything on a trackpad. The driver tells it for real
/// ones.
fn uses(pad: &Trackpad, key: &str) -> bool {
    let (table, rest) = key.split_once('.').unwrap_or((key, ""));
    let magic = pad.pressure == Pressure::Magic;
    let pressure = pad.pressure != Pressure::None;
    if table == "force" && rest.starts_with("transitions.") {
        return pressure;
    }
    let per_finger = !matches!(rest, "tap_time_ms" | "pinch_distance_mm");
    if let Some(n) = key.chars().last().and_then(|c| c.to_digit(10)) {
        if per_finger && n as u8 > pad.fingers {
            return false;
        }
    }
    match table {
        "enhanced_clicks" | "pointer" | "slide" => true,
        "click" => magic || !matches!(rest, "sensitivity" | "margin"),
        "force" => match rest {
            "force_offset" | "direct_speed" | "direct_offset" => magic,
            "combo_stagger_ms" => true,
            _ => pressure,
        },
        "haptics" => magic || (pad.buzz && rest.starts_with("single_release_")),
        "gesture" => pad.fingers >= 5,
        "spoof" => pressure || !rest.starts_with("force"),
        "touchpad" => {
            !magic
                && match rest {
                    "device" => true,
                    "haptic_strength" => pad.buzz,
                    _ => pressure,
                }
        }
        _ => false,
    }
}

/// The trackpads that are plugged in when the demo starts.
pub const CONNECTED: [&str; 3] = ["magic-usb-c", "magic-lightning", "laptop"];

/// The driver's settings when this app was built. A test of the driver keeps
/// the copy current.
pub fn catalog() -> Catalog {
    let schema = serde_json::from_str(include_str!("schema.json"));
    Catalog::new(schema.expect("the copy is valid"))
}

pub fn settings() -> Settings {
    let start = [
        ("force.force_offset", Value::Int(130)),
        ("haptics.haptic", Value::Int(3)),
        ("haptics.force_haptic", Value::Int(8)),
        ("force.force_1", Value::action("super+left")),
        ("force.force_2", Value::action("back")),
        ("force.force_3", Value::action("forward")),
        ("force.force_4", Value::action("alt+f4")),
        ("slide.slide_5", Value::action("super+left")),
        ("spoof.slide.5", Value::Int(1)),
        ("gesture.pinch_in_5", Value::action("super+d")),
        (
            "touchpad.device",
            Value::text("ELAN0A00:00 04F3:3183 Touchpad"),
        ),
    ];
    let shared = start.map(|(key, value)| (key.to_string(), value)).into();
    let user = Layers {
        shared,
        ..Layers::default()
    };
    Settings::new(catalog(), Layers::default(), user)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn example_settings_are_valid() {
        let catalog = catalog();
        assert!(catalog.key_names.len() > 100);
        for (key, value) in &settings().now().shared {
            catalog.check(key, value).unwrap();
        }
        for (key, spec) in &catalog.specs {
            catalog.check(key, &spec.default).unwrap();
        }
    }

    #[test]
    fn each_trackpad_offers_only_what_works_on_it() {
        let pads = trackpads();
        let supports = |id: &str, key| pads.iter().find(|p| p.id == id).unwrap().supports(key);
        for (key, on) in [
            //                          magic  switch pressure haptic
            ("pointer.speed", [true, true, true, true]),
            ("click.click_3", [true, true, true, true]),
            ("click.sensitivity", [true, false, false, false]),
            ("force.force_1", [true, false, true, true]),
            ("force.force_offset", [true, false, false, false]),
            ("haptics.haptic", [true, false, false, false]),
            ("haptics.single_release_haptic", [true, false, false, true]),
            ("haptics.single_release_ms", [true, false, false, true]),
            ("force.release_mode", [true, false, true, true]),
            ("spoof.force.2", [true, false, true, true]),
            ("spoof.slide.2", [true, true, true, true]),
            ("touchpad.press_pressure", [false, false, true, true]),
            ("touchpad.haptic_strength", [false, false, false, true]),
        ] {
            let ids = ["magic-usb-c", "laptop", "laptop-pressure", "laptop-haptic"];
            assert_eq!(ids.map(|id| supports(id, key)), on, "{key}");
        }
        let mut three = pads[2].clone();
        three.fingers = 3;
        assert!(uses(&three, "click.click_3") && !uses(&three, "click.click_4"));
        assert!(!uses(&three, "gesture.tap_time_ms"));
    }
}
