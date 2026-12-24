//! Plain names for settings, actions and keys.

use crate::settings::{Catalog, Value};

pub const BUTTONS: [&str; 5] = ["left", "right", "middle", "back", "forward"];
pub const MODIFIERS: [&str; 4] = ["ctrl", "super", "alt", "shift"];
pub const LEVELS: [&str; 3] = ["slide", "click", "force"];

pub const COMMON: [(&str, &[&str]); 5] = [
    ("Mouse", &["left", "right", "middle", "back", "forward"]),
    (
        "Windows",
        &["super+left", "alt+f4", "super+d", "super", "lock"],
    ),
    ("Editing", &["ctrl+c", "ctrl+v", "ctrl+x", "ctrl+z"]),
    ("Browser", &["ctrl+t", "ctrl+w", "ctrl+shift+t", "refresh"]),
    ("Sound", &["playpause", "mute", "volumeup", "volumedown"]),
];

fn phrase(keys: &str) -> Option<&'static str> {
    Some(match keys {
        "none" => "Nothing",
        "empty" => "Only a buzz",
        "super+left" => "Move window",
        "super+right" => "Window menu",
        "alt+f4" => "Close window",
        "super+d" => "Show desktop",
        "super" => "Open overview",
        "ctrl+c" => "Copy",
        "ctrl+v" => "Paste",
        "ctrl+x" => "Cut",
        "ctrl+z" => "Undo",
        "ctrl+t" => "New tab",
        "ctrl+w" => "Close tab",
        "ctrl+shift+t" => "Reopen tab",
        _ => return None,
    })
}

pub fn key_name(key: &str) -> String {
    let name = match key {
        "left" => "Left click",
        "right" => "Right click",
        "middle" => "Middle click",
        "back" => "Back",
        "forward" => "Forward",
        "esc" => "Esc",
        "pageup" => "Page up",
        "pagedown" => "Page down",
        "left_arrow" => "←",
        "right_arrow" => "→",
        "up" => "↑",
        "down" => "↓",
        "volumedown" => "Volume down",
        "volumeup" => "Volume up",
        "micmute" => "Mute microphone",
        "playpause" => "Play or pause",
        "previous" => "Previous track",
        "next" => "Next track",
        "www" => "Open browser",
        "browserback" => "Page back",
        "browserforward" => "Page forward",
        "calc" => "Calculator",
        "lock" => "Lock screen",
        "computer" => "Files",
        _ => {
            let mut chars = key.chars();
            let first = chars.next().map(|c| c.to_uppercase().to_string());
            return first.unwrap_or_default() + &chars.as_str().replace('_', " ");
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
        None if BUTTONS.contains(&k.as_str()) => 5,
        None => 4,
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
        "One finger",
        "Two fingers",
        "Three fingers",
        "Four fingers",
        "Five fingers",
    ][n as usize]
}

pub fn level_name(level: &str) -> &'static str {
    match level {
        "slide" => "Rest",
        "click" => "Click",
        "force" => "Force click",
        "tap_5" => "Tap",
        "pinch_in_5" => "Pinch in",
        _ => "Spread out",
    }
}

pub fn setting_name(key: &str) -> String {
    let name = match key {
        "enhanced_clicks" => "Trackpad features",
        "log_level" => "Log detail",
        "pointer.speed" => "Pointer speed",
        "pointer.output_rate_hz" => "Smoothing",
        "click.sensitivity" | "touchpad.press_pressure" => "Click pressure",
        "click.margin" | "touchpad.release_pressure" => "Letting go",
        "haptics.haptic" | "touchpad.haptic_strength" => "Click buzz",
        "haptics.quiet_click" => "Click buzz style",
        "haptics.force_haptic" => "Force click buzz",
        "haptics.force_quiet_click" => "Force click buzz style",
        "haptics.single_release_haptic" => "Buzz after a force click",
        "force.force_offset" | "touchpad.force_pressure" => "Force click pressure",
        "force.transition_mode" => "When a click becomes a force click",
        "force.combo_stagger_ms" => "Pause between key and click",
        "gesture.tap_time_ms" => "Tap time",
        "gesture.pinch_distance_mm" => "Pinch distance",
        "spoof.actions_follow_spoof" => "Use the action of the number Linux sees",
        "touchpad.device" => "Built-in touchpad",
        _ => {
            let n = key.chars().last().and_then(|c| c.to_digit(10));
            let fingers = finger_name(n.unwrap_or(0) as u8);
            let (table, rest) = key.split_once('.').unwrap_or((key, ""));
            return match table {
                "spoof" => {
                    let level = level_name(rest.split('.').next().unwrap_or(""));
                    format!("{fingers}, {}: fingers Linux sees", level.to_lowercase())
                }
                "gesture" => format!("{fingers}, {}", level_name(rest).to_lowercase()),
                _ => format!("{fingers}, {}", level_name(table).to_lowercase()),
            };
        }
    };
    name.to_string()
}

pub fn value_name(key: &str, value: &Value) -> String {
    match value {
        Value::Action(keys, None) => action_name(keys),
        Value::Action(keys, Some(ms)) => format!("{}, {ms} ms", action_name(keys)),
        Value::Bool(on) if key.contains("quiet") => ["crisp", "soft"][*on as usize].into(),
        Value::Bool(on) if key.contains("single") => ["twice", "once"][*on as usize].into(),
        Value::Bool(on) => ["off", "on"][*on as usize].into(),
        Value::Int(0) if key.starts_with("spoof") => "as they are".into(),
        Value::Int(0) => "off".into(),
        Value::Int(v) if key == "pointer.speed" => format!("{v}%"),
        Value::Int(v) => v.to_string(),
        Value::Text(t) => match (key, t.as_str()) {
            ("touchpad.device", "auto") => "the only one there is".into(),
            ("touchpad.device", "") => "handled by Linux".into(),
            (_, "auto") => "automatic".into(),
            (_, "cut") => "replace".into(),
            (_, "continuous") => "add".into(),
            (_, "click") => "same as click".into(),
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
    fn every_setting_has_a_name() {
        for key in demo::catalog().specs.keys() {
            assert!(!setting_name(key).starts_with(','), "{key}");
        }
    }
}
