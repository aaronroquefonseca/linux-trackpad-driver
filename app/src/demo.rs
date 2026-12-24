//! Stands in for the driver: example trackpads, and the settings the driver
//! has today. The app will ask the driver for both.

use crate::settings::{Catalog, Rule, Settings, Spec, Value};
use crate::trackpad::{Model, Pressure, Trackpad};

pub fn trackpads() -> Vec<Trackpad> {
    let magic = Trackpad {
        id: "magic-usb-c",
        name: "Magic Trackpad",
        kernel_name: "",
        model: Model::MagicUsbC,
        connection: "Bluetooth",
        size_mm: (160., 114.9),
        fingers: 5,
        pressure: Pressure::Magic,
        buzz: true,
    };
    let laptop = Trackpad {
        id: "laptop",
        name: "Laptop touchpad",
        kernel_name: "ELAN0A00:00 04F3:3183 Touchpad",
        model: Model::Laptop,
        connection: "Built in",
        size_mm: (105., 68.),
        fingers: 5,
        pressure: Pressure::None,
        buzz: false,
    };
    vec![
        magic.clone(),
        Trackpad {
            id: "magic-lightning",
            name: "Magic Trackpad 2",
            model: Model::MagicLightning,
            connection: "USB",
            ..magic
        },
        laptop.clone(),
        Trackpad {
            id: "laptop-pressure",
            name: "Pressure touchpad",
            kernel_name: "SYNA8004:00 06CB:CD8B Touchpad",
            size_mm: (115., 73.),
            pressure: Pressure::Own {
                max: 255,
                unit: "",
                default: (0, 0),
            },
            ..laptop.clone()
        },
        Trackpad {
            id: "laptop-haptic",
            name: "Haptic touchpad",
            kernel_name: "GXTP5100:00 27C6:01E9 Touchpad",
            size_mm: (125., 80.),
            pressure: Pressure::Own {
                max: 500,
                unit: "g",
                default: (130, 105),
            },
            buzz: true,
            ..laptop
        },
    ]
}

/// The trackpads that are plugged in when the demo starts.
pub const CONNECTED: [&str; 3] = ["magic-usb-c", "magic-lightning", "laptop"];

// shortcut: read from the driver's docs, until the driver sends its key names.
const KEYS_MD: &str = include_str!("../../docs/KEYS.md");

fn key_names() -> Vec<String> {
    let rows = KEYS_MD.lines().filter_map(|l| l.strip_prefix("| `"));
    rows.filter_map(|l| Some(l.split_once('`')?.0.to_string()))
        .collect()
}

pub fn catalog() -> Catalog {
    let mut specs = std::collections::BTreeMap::new();
    let mut add = |key: &str, default, rule| {
        specs.insert(key.to_string(), Spec { default, rule });
    };
    let int = Value::Int;
    let words = Value::text;
    add("enhanced_clicks", Value::Bool(true), Rule::Bool);
    add("pointer.speed", int(100), Rule::Int(1, 1000));
    add(
        "pointer.output_rate_hz",
        words("auto"),
        Rule::IntOr(0, 500, &["auto"]),
    );
    add("click.sensitivity", int(30), Rule::Int(1, 255));
    add("click.margin", int(5), Rule::Int(0, 255));
    add("haptics.haptic", int(2), Rule::Int(0, 255));
    add("haptics.quiet_click", Value::Bool(true), Rule::Bool);
    // Leaving the key out means this today; the app needs a word for it.
    add(
        "haptics.force_haptic",
        words("click"),
        Rule::IntOr(0, 255, &["click"]),
    );
    add("haptics.force_quiet_click", Value::Bool(false), Rule::Bool);
    add(
        "haptics.single_release_haptic",
        Value::Bool(true),
        Rule::Bool,
    );
    add("force.force_offset", int(0), Rule::Int(0, 255));
    add(
        "force.transition_mode",
        words("cut"),
        Rule::Choice(&["cut", "continuous"]),
    );
    add("force.combo_stagger_ms", int(50), Rule::Int(0, 500));
    for n in 1..=5 {
        let click = ["left", "right", "middle", "none", "none"][n - 1];
        add(
            &format!("click.click_{n}"),
            Value::action(click),
            Rule::Action,
        );
        add(
            &format!("force.force_{n}"),
            Value::action("none"),
            Rule::Action,
        );
        add(
            &format!("slide.slide_{n}"),
            Value::action("none"),
            Rule::Action,
        );
        for level in ["slide", "click", "force"] {
            add(&format!("spoof.{level}.{n}"), int(0), Rule::Int(0, 5));
        }
    }
    add("spoof.actions_follow_spoof", Value::Bool(false), Rule::Bool);
    for gesture in ["tap_5", "pinch_in_5", "pinch_out_5"] {
        add(
            &format!("gesture.{gesture}"),
            Value::action("none"),
            Rule::Action,
        );
    }
    add("gesture.tap_time_ms", int(300), Rule::Int(100, 1000));
    add("gesture.pinch_distance_mm", int(4), Rule::Int(3, 30));
    add("touchpad.device", words(""), Rule::AnyText);
    add("touchpad.press_pressure", int(0), Rule::Int(0, 1023));
    add("touchpad.release_pressure", int(0), Rule::Int(0, 1023));
    add("touchpad.force_pressure", int(0), Rule::Int(0, 1023));
    add("touchpad.haptic_strength", int(90), Rule::Int(0, 100));
    Catalog {
        specs,
        key_names: key_names(),
    }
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
    Settings::new(catalog(), &start)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_matches_the_driver() {
        let catalog = catalog();
        assert_eq!(catalog.key_names.len(), 138);
        for (key, spec) in &catalog.specs {
            catalog.check(key, &spec.default).unwrap();
        }
        // Every key in the driver's own default file is one the app has.
        let mut table = String::new();
        for line in include_str!("../../config/default.toml").lines() {
            if let Some(name) = line.strip_prefix('[') {
                table = name.trim_end_matches(']').to_string();
            } else if let Some((key, _)) = line.split_once(" = ").filter(|l| !l.0.contains('#')) {
                let key = if table.is_empty() {
                    key.to_string()
                } else {
                    format!("{table}.{key}")
                };
                // System-wide, so not for the app.
                let left_out = ["schema_version", "log_level", "device.polling_rate"];
                assert!(
                    left_out.contains(&key.as_str()) || catalog.specs.contains_key(&key),
                    "{key}"
                );
            }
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
            ("spoof.force.2", [true, false, true, true]),
            ("spoof.slide.2", [true, true, true, true]),
            ("touchpad.press_pressure", [false, false, true, true]),
            ("touchpad.haptic_strength", [false, false, false, true]),
        ] {
            let ids = ["magic-usb-c", "laptop", "laptop-pressure", "laptop-haptic"];
            assert_eq!(ids.map(|id| supports(id, key)), on, "{key}");
        }
        let three = Trackpad {
            fingers: 3,
            ..pads[2].clone()
        };
        assert!(three.supports("click.click_3") && !three.supports("click.click_4"));
        assert!(!three.supports("gesture.tap_time_ms"));
    }
}
