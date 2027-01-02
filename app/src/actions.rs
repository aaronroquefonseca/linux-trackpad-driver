//! Plain names for settings, actions and keys.

use crate::lang::tr;
use crate::settings::{Catalog, Value};

pub const BUTTONS: [&str; 5] = ["left", "right", "middle", "back", "forward"];
pub const MODIFIERS: [&str; 4] = ["ctrl", "super", "alt", "shift"];
const RIGHT_MODIFIERS: [&str; 4] = ["rctrl", "rmeta", "ralt", "rshift"];
pub const LEVELS: [&str; 3] = ["slide", "click", "force"];

pub const COMMON: [(&str, &[&str]); 5] = [
    ("Mouse", &["left", "right", "middle", "back", "forward"]),
    (
        "Windows",
        &["super+left", "alt+f4", "super+d", "super", "lock"],
    ),
    (
        "Editing",
        &["ctrl+c", "ctrl+v", "ctrl+x", "ctrl+z", "ctrl+shift+z"],
    ),
    (
        "Browser",
        &["ctrl+t", "ctrl+w", "ctrl+shift+t", "ctrl+tab", "refresh"],
    ),
    (
        "Sound",
        &["playpause", "next", "mute", "volumedown", "volumeup"],
    ),
];

/// A keyboard to click on, row by row: each key's name, what it says, and its
/// width in quarters of a letter key. The driver cannot send those without a
/// name.
pub const KEYBOARD: [&[(&str, &str, i32)]; 6] = [
    &[
        ("esc", "Esc", 4),
        ("f1", "F1", 4),
        ("f2", "F2", 4),
        ("f3", "F3", 4),
        ("f4", "F4", 4),
        ("f5", "F5", 4),
        ("f6", "F6", 4),
        ("f7", "F7", 4),
        ("f8", "F8", 4),
        ("f9", "F9", 4),
        ("f10", "F10", 4),
        ("f11", "F11", 4),
        ("f12", "F12", 4),
        ("insert", "Ins", 4),
        ("delete", "Del", 4),
    ],
    &[
        ("", "", 4),
        ("1", "1", 4),
        ("2", "2", 4),
        ("3", "3", 4),
        ("4", "4", 4),
        ("5", "5", 4),
        ("6", "6", 4),
        ("7", "7", 4),
        ("8", "8", 4),
        ("9", "9", 4),
        ("0", "0", 4),
        ("", "", 4),
        ("", "", 4),
        ("backspace", "Backspace", 8),
    ],
    &[
        ("tab", "Tab", 6),
        ("q", "Q", 4),
        ("w", "W", 4),
        ("e", "E", 4),
        ("r", "R", 4),
        ("t", "T", 4),
        ("y", "Y", 4),
        ("u", "U", 4),
        ("i", "I", 4),
        ("o", "O", 4),
        ("p", "P", 4),
        ("", "", 4),
        ("", "", 4),
        ("", "", 6),
    ],
    &[
        ("", "", 7),
        ("a", "A", 4),
        ("s", "S", 4),
        ("d", "D", 4),
        ("f", "F", 4),
        ("g", "G", 4),
        ("h", "H", 4),
        ("j", "J", 4),
        ("k", "K", 4),
        ("l", "L", 4),
        ("", "", 4),
        ("", "", 4),
        ("enter", "Enter", 9),
    ],
    &[
        ("shift", "Shift", 9),
        ("z", "Z", 4),
        ("x", "X", 4),
        ("c", "C", 4),
        ("v", "V", 4),
        ("b", "B", 4),
        ("n", "N", 4),
        ("m", "M", 4),
        ("", "", 4),
        ("", "", 4),
        ("", "", 4),
        ("rshift", "Shift", 11),
    ],
    &[
        ("ctrl", "Ctrl", 5),
        ("super", "Super", 5),
        ("alt", "Alt", 5),
        ("space", "Space", 14),
        ("ralt", "Alt Gr", 5),
        ("rmeta", "Super", 5),
        ("rctrl", "Ctrl", 5),
        ("left_arrow", "←", 4),
        ("up", "↑", 4),
        ("down", "↓", 4),
        ("right_arrow", "→", 4),
    ],
];

fn phrase(keys: &str) -> Option<&'static str> {
    Some(match keys {
        "none" => tr!("Nothing"),
        "empty" => tr!("Only a buzz"),
        "super+left" => tr!("Move window"),
        "super+right" => tr!("Window menu"),
        "alt+f4" => tr!("Close window"),
        "super+d" => tr!("Show desktop"),
        "super" => tr!("Open overview"),
        "ctrl+c" => tr!("Copy"),
        "ctrl+v" => tr!("Paste"),
        "ctrl+x" => tr!("Cut"),
        "ctrl+z" => tr!("Undo"),
        "ctrl+t" => tr!("New tab"),
        "ctrl+w" => tr!("Close tab"),
        "ctrl+shift+t" => tr!("Reopen tab"),
        "ctrl+tab" => tr!("Next tab"),
        "ctrl+shift+z" => tr!("Redo"),
        _ => return None,
    })
}

pub fn key_name(key: &str) -> String {
    let name = match key {
        "left" => tr!("Left click"),
        "right" => tr!("Right click"),
        "middle" => tr!("Middle click"),
        "back" => tr!("Back"),
        "forward" => tr!("Forward"),
        "rctrl" => tr!("Right Ctrl"),
        "rmeta" => tr!("Right Super"),
        "ralt" => "Alt Gr",
        "rshift" => tr!("Right Shift"),
        "esc" => "Esc",
        "pageup" => tr!("Page up"),
        "pagedown" => tr!("Page down"),
        "left_arrow" => "←",
        "right_arrow" => "→",
        "up" => "↑",
        "down" => "↓",
        "volumedown" => tr!("Volume down"),
        "volumeup" => tr!("Volume up"),
        "micmute" => tr!("Mute microphone"),
        "playpause" => tr!("Play or pause"),
        "previous" => tr!("Previous track"),
        "next" => tr!("Next track"),
        "www" => tr!("Open browser"),
        "browserback" => tr!("Page back"),
        "browserforward" => tr!("Page forward"),
        "calc" => tr!("Calculator"),
        "lock" => tr!("Lock screen"),
        "computer" => tr!("Files"),
        _ => {
            let mut chars = key.chars();
            let first = chars.next().map(|c| c.to_uppercase().to_string());
            let name = first.unwrap_or_default() + &chars.as_str().replace('_', " ");
            return tr(&name).to_string();
        }
    };
    name.to_string()
}

pub fn action_name(keys: &str) -> String {
    match phrase(keys) {
        Some(name) => name.to_string(),
        None => keys
            .split('+')
            .map(key_name)
            .collect::<Vec<_>>()
            .join(" + "),
    }
}

fn is_modifier(key: &str) -> bool {
    MODIFIERS.contains(&key) || RIGHT_MODIFIERS.contains(&key)
}

/// Adds a key or mouse button to an action, or takes it out. There can be any
/// number of modifiers, one other key and one button.
pub fn toggle(action: &str, key: &str) -> String {
    let kind = |k: &str| (is_modifier(k), BUTTONS.contains(&k));
    let mut keys = split(action);
    if keys.iter().any(|k| k == key) {
        keys.retain(|k| k != key);
    } else {
        keys.retain(|k| is_modifier(k) || kind(k) != kind(key));
        keys.push(key.into());
    }
    join(keys)
}

/// The keys behind a name like "Close window"; none when the name says it all.
pub fn shortcut_hint(keys: &str) -> Option<String> {
    phrase(keys)?;
    (!matches!(keys, "none" | "empty")).then(|| {
        keys.split('+')
            .map(key_name)
            .collect::<Vec<_>>()
            .join(" + ")
    })
}

/// Puts modifiers first and buttons last, without repeats.
pub fn join(mut keys: Vec<String>) -> String {
    let rank = |k: &String| match MODIFIERS.iter().position(|m| m == k) {
        Some(i) => i,
        None if is_modifier(k) => 4,
        None if BUTTONS.contains(&k.as_str()) => 6,
        None => 5,
    };
    let mut seen = vec![];
    keys.retain(|k| !seen.contains(k) && (seen.push(k.clone()), true).1);
    keys.sort_by_key(rank);
    if keys.is_empty() {
        "none".into()
    } else {
        keys.join("+")
    }
}

pub fn split(action: &str) -> Vec<String> {
    match action {
        "none" | "empty" => vec![],
        _ => action.split('+').map(String::from).collect(),
    }
}

/// The driver's name for a key the user pressed, if it can send that key.
/// Takes the key's position, so it works on every keyboard layout.
pub fn key_for_code(code: u32, catalog: &Catalog) -> Option<String> {
    const ROWS: [(u32, &[&str]); 4] = [
        (2, &["1", "2", "3", "4", "5", "6", "7", "8", "9", "0"]),
        (16, &["q", "w", "e", "r", "t", "y", "u", "i", "o", "p"]),
        (30, &["a", "s", "d", "f", "g", "h", "j", "k", "l"]),
        (44, &["z", "x", "c", "v", "b", "n", "m"]),
    ];
    let row = ROWS
        .iter()
        .find_map(|(start, keys)| keys.get(code.checked_sub(*start)? as usize));
    let name = match code {
        1 => "esc".into(),
        14 => "backspace".into(),
        15 => "tab".into(),
        28 => "enter".into(),
        57 => "space".into(),
        59..=68 => format!("f{}", code - 58),
        87 | 88 => format!("f{}", code - 76),
        102 => "home".into(),
        103 => "up".into(),
        104 => "pageup".into(),
        105 => "left_arrow".into(),
        106 => "right_arrow".into(),
        107 => "end".into(),
        108 => "down".into(),
        109 => "pagedown".into(),
        110 => "insert".into(),
        111 => "delete".into(),
        183..=194 => format!("f{}", code - 170),
        _ => row?.to_string(),
    };
    catalog.key_names.contains(&name).then_some(name)
}

pub fn finger_name(n: u8) -> &'static str {
    [
        "",
        tr!("One finger"),
        tr!("Two fingers"),
        tr!("Three fingers"),
        tr!("Four fingers"),
        tr!("Five fingers"),
    ][n as usize]
}

pub fn level_name(level: &str) -> &'static str {
    match level {
        "slide" => tr!("Rest"),
        "click" => tr!("Click"),
        "force" => tr!("Force click"),
        "tap_5" => tr!("Tap"),
        "pinch_in_5" => tr!("Pinch in"),
        _ => tr!("Spread out"),
    }
}

pub fn setting_name(key: &str) -> String {
    let name = match key {
        "enhanced_clicks" => tr!("Trackpad features"),
        "log_level" => tr!("Log detail"),
        "pointer.speed" => tr!("Pointer speed"),
        "pointer.output_rate_hz" => tr!("Smoothing"),
        "click.sensitivity" | "touchpad.press_pressure" => tr!("Click pressure"),
        "click.margin" | "touchpad.release_pressure" => tr!("Letting go"),
        "haptics.haptic" | "touchpad.haptic_strength" => tr!("Click buzz"),
        "haptics.quiet_click" => tr!("Click buzz style"),
        "haptics.force_haptic" => tr!("Force click buzz"),
        "haptics.force_quiet_click" => tr!("Force click buzz style"),
        "haptics.single_release_haptic" => tr!("Buzz after a force click"),
        "haptics.single_release_ms" => tr!("Time to lift after a force click"),
        "force.release_mode" => tr!("When a force click ends"),
        "force.force_offset" | "touchpad.force_pressure" => tr!("Force click pressure"),
        "force.direct_rise" => tr!("Straight to a force click"),
        "force.direct_offset" => tr!("Pressure straight to a force click"),
        "force.transition_mode" => tr!("Default force click behavior"),
        "force.combo_stagger_ms" => tr!("Pause between key and click"),
        "gesture.tap_time_ms" => tr!("Tap time"),
        "gesture.pinch_distance_mm" => tr!("Pinch distance"),
        "spoof.actions_follow_spoof" => tr!("Use the action of the number Linux sees"),
        "touchpad.device" => tr!("Touchpad"),
        _ => {
            let n = key.chars().last().and_then(|c| c.to_digit(10));
            let fingers = finger_name(n.unwrap_or(0) as u8);
            let (table, rest) = key.split_once('.').unwrap_or((key, ""));
            return match table {
                "spoof" => {
                    let level = level_name(rest.split('.').next().unwrap_or(""));
                    tr!(
                        "{fingers}, {touch}: fingers Linux sees",
                        fingers = fingers,
                        touch = level.to_lowercase()
                    )
                }
                "force" if rest.starts_with("transitions.") => {
                    tr!("{fingers}: force click behavior", fingers = fingers)
                }
                _ => {
                    let touch = if table == "gesture" { rest } else { table };
                    let touch = level_name(touch).to_lowercase();
                    tr!("{fingers}, {touch}", fingers = fingers, touch = touch)
                }
            };
        }
    };
    name.to_string()
}

pub fn value_name(key: &str, value: &Value) -> String {
    match value {
        Value::Action(keys, None) => action_name(keys),
        Value::Action(keys, Some(ms)) => format!("{}, {ms} ms", action_name(keys)),
        Value::Bool(on) if key.contains("quiet") => {
            [tr!("crisp"), tr!("soft")][*on as usize].into()
        }
        Value::Bool(on) if key.contains("single") => {
            [tr!("twice"), tr!("once")][*on as usize].into()
        }
        Value::Bool(on) => [tr!("off"), tr!("on")][*on as usize].into(),
        Value::Int(0) if key.starts_with("spoof") => tr!("as they are").into(),
        Value::Int(0) => tr!("off").into(),
        // What its switch sets.
        Value::Int(crate::settings::STRAIGHT) if key == "force.direct_rise" => tr!("on").into(),
        Value::Int(v) if key == "pointer.speed" => format!("{v}%"),
        Value::Int(v) => v.to_string(),
        Value::Text(t) => match (key, t.as_str()) {
            ("touchpad.device", "auto") => tr!("the only built-in touchpad").into(),
            ("touchpad.device", "") => tr!("handled by Linux").into(),
            (_, "auto") => tr!("automatic").into(),
            (_, "cut") => tr!("replace").into(),
            (_, "continuous") => tr!("add").into(),
            (_, "default") if key.starts_with("force.transitions.") => tr!("Use default").into(),
            (_, "click") => tr!("same as click").into(),
            (_, "step") => tr!("back to the click").into(),
            (_, "all") => tr!("end the click too").into(),
            (_, other) => other.into(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::demo;

    #[test]
    fn offered_actions_are_valid() {
        let catalog = demo::catalog();
        for action in COMMON.iter().flat_map(|c| c.1) {
            catalog
                .check("click.click_1", &Value::action(action))
                .unwrap();
        }
        for code in 1..=200 {
            // Must not panic, and only ever returns keys the driver knows.
            key_for_code(code, &catalog);
        }
        let key = |code| key_for_code(code, &catalog);
        let known = [(30, "a"), (50, "m"), (59, "f1"), (88, "f12"), (183, "f13")];
        for (code, name) in known {
            assert_eq!(key(code).as_deref(), Some(name));
        }
        assert_eq!(key(39), None);
    }

    #[test]
    fn keys_join_in_the_order_people_say_them() {
        let join = |s: &str| super::join(s.split(' ').map(String::from).collect());
        assert_eq!(join("left super left"), "super+left");
        assert_eq!(join("t shift ctrl"), "ctrl+shift+t");
        assert_eq!(split("none"), Vec::<String>::new());
    }

    #[test]
    fn toggling_keeps_modifiers_and_swaps_the_rest() {
        let press = |keys: &[&str]| {
            keys.iter()
                .fold("none".into(), |a: String, k| toggle(&a, k))
        };
        assert_eq!(press(&["t", "ctrl", "ralt"]), "ctrl+ralt+t");
        assert_eq!(press(&["ctrl", "t", "w"]), "ctrl+w");
        assert_eq!(press(&["super", "left", "right"]), "super+right");
        assert_eq!(press(&["ctrl", "t", "left", "t"]), "ctrl+left");
        assert_eq!(press(&["ctrl", "ctrl"]), "none");
        assert_eq!(toggle("empty", "a"), "a");
    }

    #[test]
    fn the_keyboard_is_even_and_known_to_the_driver() {
        let catalog = demo::catalog();
        for row in KEYBOARD {
            assert_eq!(row.iter().map(|k| k.2).sum::<i32>(), 60, "{row:?}");
            for (name, _, _) in row.iter().filter(|k| !k.0.is_empty()) {
                assert!(catalog.key_names.iter().any(|k| k == name), "{name}");
            }
        }
        // The list of other keys has room for one, so no modifiers in there.
        for name in MODIFIERS.iter().chain(&RIGHT_MODIFIERS) {
            let mut keys = KEYBOARD.iter().flat_map(|row| row.iter());
            assert!(keys.any(|k| k.0 == *name), "{name}");
        }
    }

    #[test]
    fn every_setting_has_a_name() {
        for key in demo::catalog().specs.keys() {
            assert!(!setting_name(key).starts_with(','), "{key}");
        }
    }
}
