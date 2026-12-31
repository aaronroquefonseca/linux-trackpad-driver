//! Every setting, described for programs that edit the config file.
//!
//! [`crate::config`] decides what is valid. This table only describes it, so
//! that an editor can draw controls and [`check`] can report every problem of
//! a file at once; tests keep the two in step.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};
use serde_json::json;
use toml::{Table, Value};

use crate::config::{ActionBinding, PadId, SCHEMA_VERSION};
use crate::{action_tokens, config, reload};

/// More would not help anyone fix a file.
const MAX_PROBLEMS: usize = 50;

#[derive(Debug, Clone, PartialEq)]
pub enum Rule {
    Switch,
    /// A whole number from `min` to `max`, or one of `also`.
    Number {
        min: i64,
        max: i64,
        also: Vec<Value>,
    },
    Choice(&'static [&'static str]),
    Text,
    /// Key names joined by `+`, or `{ action = ..., stagger_ms = ... }`.
    Action,
}

/// Where a setting may be set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    /// In both files, and for a single trackpad.
    Trackpad,
    /// In both files.
    Driver,
    /// In the system file.
    System,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Setting {
    pub key: String,
    pub rule: Rule,
    pub unit: Option<&'static str>,
    pub scope: Scope,
    pub default: Value,
}

impl Setting {
    fn to_json(&self) -> serde_json::Value {
        let mut json = match &self.rule {
            Rule::Switch => json!({ "type": "switch" }),
            Rule::Number { min, max, also } => {
                json!({ "type": "number", "min": min, "max": max, "also": also })
            }
            Rule::Choice(choices) => json!({ "type": "choice", "choices": choices }),
            Rule::Text => json!({ "type": "text" }),
            Rule::Action => json!({ "type": "action" }),
        };
        json["key"] = json!(self.key);
        json["default"] = json!(self.default);
        json["unit"] = json!(self.unit);
        json["scope"] = json!(match self.scope {
            Scope::Trackpad => "trackpad",
            Scope::Driver => "driver",
            Scope::System => "system",
        });
        json
    }

    fn check(&self, value: &Value) -> Result<(), String> {
        let expected = match (&self.rule, value) {
            (Rule::Switch, Value::Boolean(_)) | (Rule::Text, Value::String(_)) => return Ok(()),
            (Rule::Number { min, max, .. }, Value::Integer(n)) if (min..=max).contains(&n) => {
                return Ok(())
            }
            (Rule::Number { also, .. }, value) if also.contains(value) => return Ok(()),
            (Rule::Choice(choices), Value::String(choice))
                if choices.contains(&choice.as_str()) =>
            {
                return Ok(())
            }
            (Rule::Action, value) => {
                return ActionBinding::deserialize(value.clone())
                    .map_err(|e| e.message().to_string())
                    .and_then(|action| action.parse().map(drop).map_err(|e| format!("{e:#}")))
            }
            (Rule::Switch, _) => "true or false".to_string(),
            (Rule::Text, _) => "text".to_string(),
            (Rule::Number { min, max, also }, _) => {
                also.iter().fold(format!("{min} to {max}"), |all, value| {
                    format!("{all}, or {value}")
                })
            }
            (Rule::Choice(choices), _) => choices.join(" or "),
        };
        Err(format!("want {expected}"))
    }
}

/// Every setting except `schema_version`.
pub fn settings() -> &'static [Setting] {
    static SETTINGS: OnceLock<Vec<Setting>> = OnceLock::new();
    SETTINGS.get_or_init(|| {
        // The shipped file sets the non-sparse defaults.
        let shipped: Table = toml::from_str(include_str!("../config/default.toml"))
            .expect("the shipped config is valid");
        let follow_default = Value::String("default".into());
        let mut defaults: BTreeMap<_, _> = leaves(&shipped).into_iter().collect();
        for n in 1..=5 {
            defaults.insert(format!("force.transitions.{n}"), &follow_default);
        }
        let mut all = Vec::new();
        let mut add = |key: &str, scope: Scope, unit: Option<&'static str>, rule: Rule| {
            // Only `[spoof]` rows are not in it: 0 leaves the count alone.
            let default = defaults.get(key).map(|value| (*value).clone());
            all.push(Setting {
                key: key.to_string(),
                rule,
                unit,
                scope,
                default: default.unwrap_or(Value::Integer(0)),
            });
        };
        let number = |min: i64, max: i64| Rule::Number {
            min,
            max,
            also: Vec::new(),
        };
        let byte = || number(0, i64::from(config::MAX_BYTE_VALUE));

        use Scope::{Driver, System, Trackpad};
        const LOG_LEVELS: &[&str] = &["debug", "info", "warn", "error"];
        add("log_level", Driver, None, Rule::Choice(LOG_LEVELS));
        add("enhanced_clicks", Driver, None, Rule::Switch);
        let polling = number(1, i64::from(config::MAX_POLLING_HZ));
        add("device.polling_rate", System, Some("Hz"), polling);
        let speed = number(config::MIN_SPEED.into(), config::MAX_SPEED.into());
        add("pointer.speed", Trackpad, Some("%"), speed);
        let output_rate = Rule::Number {
            min: config::MIN_OUTPUT_RATE_HZ.into(),
            max: config::MAX_OUTPUT_RATE_HZ.into(),
            also: vec!["auto".into(), Value::Integer(0)],
        };
        add("pointer.output_rate_hz", Trackpad, Some("Hz"), output_rate);
        let sensitivity = number(1, config::MAX_BYTE_VALUE.into());
        add("click.sensitivity", Trackpad, None, sensitivity);
        add("click.margin", Trackpad, None, byte());
        add("haptics.haptic", Trackpad, None, byte());
        add("haptics.quiet_click", Trackpad, None, Rule::Switch);
        let force_haptic = Rule::Number {
            min: 0,
            max: config::MAX_BYTE_VALUE.into(),
            also: vec!["click".into()],
        };
        add("haptics.force_haptic", Trackpad, None, force_haptic);
        add("haptics.force_quiet_click", Trackpad, None, Rule::Switch);
        add(
            "haptics.single_release_haptic",
            Trackpad,
            None,
            Rule::Switch,
        );
        let quick = number(
            config::MIN_SINGLE_RELEASE_MS.into(),
            config::MAX_SINGLE_RELEASE_MS.into(),
        );
        add("haptics.single_release_ms", Trackpad, Some("ms"), quick);
        add("force.force_offset", Trackpad, None, byte());
        let direct = number(0, config::MAX_DIRECT_SPEED.into());
        add("force.direct_speed", Trackpad, None, direct);
        let direct = number(1, config::MAX_BYTE_VALUE.into());
        add("force.direct_offset", Trackpad, None, direct);
        let transition = Rule::Choice(&["cut", "continuous"]);
        add("force.transition_mode", Trackpad, None, transition);
        let release = Rule::Choice(&["step", "all"]);
        add("force.release_mode", Trackpad, None, release);
        let stagger = number(0, 500);
        add("force.combo_stagger_ms", Trackpad, Some("ms"), stagger);
        for n in 1..=5 {
            add(
                &format!("force.transitions.{n}"),
                Trackpad,
                None,
                Rule::Choice(&["default", "cut", "continuous"]),
            );
            for level in ["click", "force", "slide"] {
                add(
                    &format!("{level}.{level}_{n}"),
                    Trackpad,
                    None,
                    Rule::Action,
                );
                add(&format!("spoof.{level}.{n}"), Trackpad, None, number(0, 5));
            }
        }
        add("spoof.actions_follow_spoof", Trackpad, None, Rule::Switch);
        for gesture in ["tap_5", "pinch_in_5", "pinch_out_5"] {
            add(&format!("gesture.{gesture}"), Trackpad, None, Rule::Action);
        }
        let tap = number(
            config::MIN_TAP_TIME_MS.into(),
            config::MAX_TAP_TIME_MS.into(),
        );
        add("gesture.tap_time_ms", Trackpad, Some("ms"), tap);
        let pinch = number(
            config::MIN_PINCH_DISTANCE_MM.into(),
            config::MAX_PINCH_DISTANCE_MM.into(),
        );
        add("gesture.pinch_distance_mm", Trackpad, Some("mm"), pinch);
        add("touchpad.device", Driver, None, Rule::Text);
        for key in ["press_pressure", "release_pressure", "force_pressure"] {
            // The pad's own range is the real limit.
            let any = number(0, u32::MAX.into());
            add(&format!("touchpad.{key}"), Driver, None, any);
        }
        add(
            "touchpad.haptic_strength",
            Driver,
            Some("%"),
            number(0, 100),
        );
        all
    })
}

/// The settings and the key names actions are made of.
pub fn to_json() -> &'static serde_json::Value {
    static JSON: OnceLock<serde_json::Value> = OnceLock::new();
    JSON.get_or_init(describe)
}

fn describe() -> serde_json::Value {
    let settings: Vec<_> = settings().iter().map(Setting::to_json).collect();
    let keys: Vec<_> = action_tokens::grouped_tokens()
        .into_iter()
        .map(|(name, group)| {
            json!({ "name": name, "group": group, "same_as": action_tokens::canonical_token(&name) })
        })
        .collect();
    json!({ "settings": settings, "keys": keys })
}

/// Every value in `table` with its dotted key. An action object is one value.
fn leaves(table: &Table) -> Vec<(String, &Value)> {
    let mut all = Vec::new();
    for (key, value) in table {
        match value {
            Value::Table(inner) if !inner.contains_key("action") => {
                let inner = leaves(inner).into_iter();
                all.extend(inner.map(|(rest, value)| (format!("{key}.{rest}"), value)));
            }
            value => all.push((key.clone(), value)),
        }
    }
    all
}

/// What a trackpad can do, as far as settings are concerned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Abilities {
    pub is_apple: bool,
    pub is_usb: bool,
    pub has_pressure: bool,
    /// The driver plays the click feedback.
    pub has_haptics: bool,
    /// The button is under the fingers, so a click has a finger count.
    pub is_clickpad: bool,
    pub max_fingers: u8,
}

impl Abilities {
    /// Whether `key` can do anything on this trackpad.
    pub fn uses(&self, key: &str) -> bool {
        let (table, name) = key.split_once('.').unwrap_or(("", key));
        let level = name.split('.').next().unwrap_or(name);
        // A spoofed force binding can exceed the physical finger limit.
        if table == "force" && level == "transitions" {
            return self.has_pressure;
        }
        let fingers = match table {
            "click" | "force" | "slide" | "spoof" => {
                name.chars().last().and_then(|last| last.to_digit(10))
            }
            "gesture" => Some(5),
            _ => None,
        };
        if fingers.is_some_and(|fingers| fingers > u32::from(self.max_fingers)) {
            return false;
        }
        match (table, name) {
            ("", name) => name == "enhanced_clicks",
            ("device", _) => self.is_apple && self.is_usb,
            ("click", "sensitivity" | "margin") => self.is_apple,
            ("force", "force_offset" | "direct_speed" | "direct_offset") => self.is_apple,
            ("click", _) => self.is_apple || self.has_pressure || self.is_clickpad,
            // Slides and gestures use it too.
            ("force", "combo_stagger_ms") => true,
            ("force", _) => self.has_pressure,
            ("spoof", _) if level == "force" => self.has_pressure,
            ("haptics", "single_release_haptic" | "single_release_ms") => self.has_haptics,
            ("haptics", _) => self.is_apple,
            ("touchpad", "device") => !self.is_apple,
            ("touchpad", "haptic_strength") => !self.is_apple && self.has_haptics,
            ("touchpad", _) => !self.is_apple && self.has_pressure,
            _ => true,
        }
    }
}

/// One reason why a file is not applied.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Problem {
    /// Line of a syntax error, from 1.
    pub line: Option<usize>,
    /// Which `[[trackpad]]` section it is in, from 1.
    pub trackpad: Option<usize>,
    pub key: Option<String>,
    pub message: String,
}

impl From<String> for Problem {
    fn from(message: String) -> Self {
        Self {
            message,
            ..Self::default()
        }
    }
}

/// Everything wrong with a user file on top of `system`. Empty when the
/// driver would apply it.
pub fn check(text: &str, system: Option<&Table>) -> Vec<Problem> {
    check_with(text, Scope::Driver, |text| {
        reload::parse_user_layer(text, system).map(drop)
    })
}

/// The same for a system file.
pub fn check_system(text: &str) -> Vec<Problem> {
    check_with(text, Scope::System, |text| {
        reload::parse_layer(text).map(drop)
    })
}

/// `scope`: the widest one the file may set. `parse` is the real check. It
/// stops at the first problem, but also knows ids and values that depend on
/// each other.
fn check_with(
    text: &str,
    scope: Scope,
    parse: impl Fn(&str) -> anyhow::Result<()>,
) -> Vec<Problem> {
    if text.len() > reload::MAX_CONFIG_BYTES {
        return vec![reload::too_large().into()];
    }
    let parsed = config::check_nesting(text).and_then(|()| toml::from_str::<Table>(text));
    let table = match parsed {
        Ok(table) => table,
        Err(e) => {
            let before = e.span().and_then(|span| text.get(..span.start));
            return vec![Problem {
                line: before.map(|before| before.matches('\n').count() + 1),
                ..Problem::from(e.message().to_string())
            }];
        }
    };
    let mut problems = Vec::new();
    let mut shared = table.clone();
    let sections = shared.remove("trackpad");
    if shared.remove("schema_version") != Some(Value::Integer(SCHEMA_VERSION.into())) {
        problems.push(Problem {
            key: Some("schema_version".into()),
            ..Problem::from(format!("want schema_version = {SCHEMA_VERSION}"))
        });
    }
    check_values(&shared, "", scope, None, &mut problems);
    let sections = sections.as_ref().and_then(Value::as_array);
    for (index, section) in sections.into_iter().flatten().enumerate() {
        if let Some(section) = section.as_table() {
            let mut section = section.clone();
            section.remove("id");
            check_values(
                &section,
                "",
                Scope::Trackpad,
                Some(index + 1),
                &mut problems,
            );
        }
    }
    if problems.is_empty() {
        if let Err(e) = parse(text) {
            problems.push(format!("{e:#}").into());
        }
    }
    problems
}

/// Problems of the values below `prefix`. An unknown name is one problem, no
/// matter what is in it: a small file can hold a lot of long paths.
fn check_values(
    table: &Table,
    prefix: &str,
    scope: Scope,
    trackpad: Option<usize>,
    problems: &mut Vec<Problem>,
) {
    for (name, value) in table {
        if problems.len() >= MAX_PROBLEMS {
            return;
        }
        let key = format!("{prefix}{name}");
        let inside = format!("{key}.");
        let result = if let Some(setting) = settings().iter().find(|setting| setting.key == key) {
            if trackpad.is_some() && setting.scope != Scope::Trackpad {
                Err("cannot be set for a single trackpad".to_string())
            } else if setting.scope == Scope::System && scope != Scope::System {
                // The driver ignores it there, so its limits do not matter.
                Ok(())
            } else {
                setting.check(value)
            }
        } else if !settings().iter().any(|s| s.key.starts_with(&inside)) {
            Err("no such setting".to_string())
        } else if let Value::Table(table) = value {
            check_values(table, &inside, scope, trackpad, problems);
            Ok(())
        } else {
            Err("want a table".to_string())
        };
        if let Err(message) = result {
            problems.push(Problem {
                line: None,
                trackpad,
                key: Some(key),
                message,
            });
        }
    }
}

/// A setting's value on one trackpad.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Effective {
    pub value: Value,
    /// The file it comes from, with `_trackpad` for a section, or `default`.
    pub from: String,
    /// Whether it can do anything on this trackpad.
    pub used: bool,
}

/// Every setting as it applies to `pad`, from named files, lowest priority
/// first.
pub fn effective(
    files: &[(&str, Table)],
    pad: &PadId,
    abilities: &Abilities,
) -> BTreeMap<String, Effective> {
    let mut all: BTreeMap<_, _> = settings()
        .iter()
        .map(|setting| {
            let effective = Effective {
                value: setting.default.clone(),
                from: "default".into(),
                used: abilities.uses(&setting.key),
            };
            (setting.key.clone(), effective)
        })
        .collect();
    for (name, table) in files {
        for (is_section, part) in config::parts_for(table, pad) {
            for (key, value) in leaves(&part) {
                if let Some(effective) = all.get_mut(&key) {
                    effective.value = value.clone();
                    effective.from = match is_section {
                        true => format!("{name}_trackpad"),
                        false => name.to_string(),
                    };
                }
            }
        }
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;

    /// A file that sets only `key`.
    fn file(key: &str, value: &Value) -> String {
        format!("schema_version = 1\n{key} = {value}")
    }

    /// The settings app shows its example trackpads with this copy.
    #[test]
    fn the_app_has_a_current_copy() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/app/src/schema.json");
        if std::env::var_os("LTD_UPDATE_SCHEMA").is_some() {
            std::fs::write(path, format!("{:#}\n", to_json())).unwrap();
        }
        let copy: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        assert!(
            &copy == to_json(),
            "run: LTD_UPDATE_SCHEMA=1 cargo test the_app_has_a_current_copy"
        );
    }

    #[test]
    fn describes_exactly_the_settings_there_are() {
        let shipped: Table = toml::from_str(include_str!("../config/default.toml")).unwrap();
        let known: Vec<_> = settings().iter().map(|s| s.key.as_str()).collect();
        for (key, _) in leaves(&shipped) {
            assert!(
                key == "schema_version" || known.contains(&key.as_str()),
                "{key}"
            );
        }
        for setting in settings() {
            let Setting { key, default, .. } = setting;
            assert_eq!(setting.check(default), Ok(()), "{key}");
            Config::parse(&file(key, default)).unwrap_or_else(|e| panic!("{key}: {e:#}"));
            let single = format!("schema_version = 1\n[[trackpad]]\nid = \"a\"\n{key} = {default}");
            let allowed = setting.scope == Scope::Trackpad;
            assert_eq!(Config::parse(&single).is_ok(), allowed, "{key}");
            assert_eq!(check(&single, None).is_empty(), allowed, "{key}");
        }
    }

    #[test]
    fn agrees_with_the_real_check_on_every_limit() {
        for setting in settings() {
            // These three depend on each other.
            if setting.key.starts_with("touchpad.") && setting.key.ends_with("_pressure") {
                continue;
            }
            let mut values = vec![
                Value::Boolean(true),
                Value::Integer(-1),
                Value::Float(1.5),
                "no such word".into(),
                "ctrl+c".into(),
                Value::Array(Vec::new()),
                toml::from_str::<Table>("x = { action = \"a\", stagger_ms = 501 }").unwrap()["x"]
                    .clone(),
                toml::from_str::<Table>("x = { action = \"a\", stagger_ms = 500 }").unwrap()["x"]
                    .clone(),
            ];
            match &setting.rule {
                Rule::Number { min, max, also } => {
                    values.extend([min - 1, *min, *max, max + 1].map(Value::Integer));
                    values.extend(also.clone());
                }
                Rule::Choice(choices) => values.extend(choices.iter().map(|&c| c.into())),
                _ => {}
            }
            for value in values {
                let text = file(&setting.key, &value);
                assert_eq!(
                    setting.check(&value).is_ok(),
                    Config::parse(&text).is_ok(),
                    "{text}"
                );
            }
        }
    }

    #[test]
    fn check_reports_every_problem_with_its_place() {
        let problems = check(
            "[pointer]\nspeed = 0\nsped = 1\n[click]\nclick_1 = \"nokey\"\n\
             [[trackpad]]\nid = \"a\"\n[[trackpad]]\nid = \"b\"\n\
             pointer.speed = 5000\ntouchpad.device = \"x\"",
            None,
        );
        let places: Vec<_> = problems
            .iter()
            .map(|p| (p.trackpad, p.key.as_deref().unwrap()))
            .collect();
        assert_eq!(
            places,
            [
                (None, "schema_version"),
                (None, "click.click_1"),
                (None, "pointer.sped"),
                (None, "pointer.speed"),
                (Some(2), "pointer.speed"),
                (Some(2), "touchpad.device"),
            ]
        );
        assert_eq!(
            check("schema_version = 1\n[pointer]\nspeed =\n", None)[0].line,
            Some(3)
        );
        // Found only by the real check.
        let touchpad = "schema_version = 1\n[touchpad]\npress_pressure = 60";
        assert_eq!(check(touchpad, None).len(), 1);
        let system: Table = toml::from_str(
            "schema_version = 1\n[touchpad]\npress_pressure = 50\nrelease_pressure = 40",
        )
        .unwrap();
        assert_eq!(check(touchpad, Some(&system)), []);
        assert_eq!(
            check("schema_version = 1\n[[trackpad]]\nid = \" \"", None).len(),
            1
        );
        assert_eq!(check("schema_version = 1\ntrackpad = 5", None).len(), 1);
        assert_eq!(check("pointer = 5\nschema_version = 1", None).len(), 1);
        // Ignored in a user file, as long as it can be read at all.
        let ignored = "schema_version = 1\ndevice.polling_rate = 0";
        assert_eq!(check(ignored, None), []);
        assert_eq!(check_system(ignored).len(), 1);
        let large = "#".repeat(reload::MAX_CONFIG_BYTES + 1);
        assert_eq!(check(&large, None), [reload::too_large().into()]);
        // One problem, and not a copy of the long name for each value.
        let values = "0123456789abcdefghijklmnopqrstuvwxyz".chars();
        let values: String = values.map(|name| format!("{name} = 1\n")).collect();
        let name = "n".repeat(50_000);
        let text = format!("schema_version = 1\n[{name}]\n{values}");
        let problems = check(&text, None);
        assert_eq!(problems.len(), 1);
        assert_eq!(problems[0].key.as_ref(), Some(&name));
        let many: String = (0..999).map(|n| format!("x{n} = 1\n")).collect();
        assert_eq!(check(&many, None).len(), MAX_PROBLEMS);
    }

    #[test]
    fn effective_values_name_their_file() {
        let system: Table = toml::from_str(
            "schema_version = 1\npointer.speed = 50\nclick.margin = 6\n\
             click.click_1 = { action = \"a\", stagger_ms = 5 }\n\
             [[trackpad]]\nid = \"Pad\"\nclick.margin = 7\nspoof.click.2 = 3",
        )
        .unwrap();
        let user: Table = toml::from_str("schema_version = 1\npointer.speed = 60").unwrap();
        let pad = PadId {
            name: "pad".into(),
            ..PadId::default()
        };
        let abilities = Abilities {
            is_apple: true,
            is_usb: false,
            has_pressure: true,
            has_haptics: true,
            is_clickpad: true,
            max_fingers: 5,
        };
        let files = [("system", system.clone()), ("user", user.clone())];
        let all = effective(&files, &pad, &abilities);
        for (key, from) in [
            ("pointer.speed", "user"),
            ("click.margin", "system_trackpad"),
            ("spoof.click.2", "system_trackpad"),
            ("click.click_1", "system"),
            ("slide.slide_1", "default"),
        ] {
            assert_eq!(all[key].from, from, "{key}");
        }
        // The same values as the driver uses.
        let config = Config::from_layers(vec![system, user]).unwrap();
        let config = config.for_trackpad(&pad);
        assert_eq!(
            all["pointer.speed"].value,
            i64::from(config.pointer.speed).into()
        );
        assert_eq!(
            all["click.margin"].value,
            i64::from(config.click.margin).into()
        );
        assert!(all["click.margin"].used && !all["device.polling_rate"].used);
        assert_eq!(all.len(), settings().len());
    }

    #[test]
    fn each_trackpad_uses_only_what_works_on_it() {
        let magic = Abilities {
            is_apple: true,
            is_usb: true,
            has_pressure: true,
            has_haptics: true,
            is_clickpad: true,
            max_fingers: 5,
        };
        let basic = Abilities {
            is_apple: false,
            is_usb: false,
            has_pressure: false,
            has_haptics: false,
            is_clickpad: true,
            max_fingers: 5,
        };
        let pressure = Abilities {
            has_pressure: true,
            ..basic
        };
        let haptic = Abilities {
            has_haptics: true,
            ..pressure
        };
        let buttons = Abilities {
            is_clickpad: false,
            max_fingers: 3,
            ..basic
        };
        assert!(Abilities {
            max_fingers: 3,
            ..pressure
        }
        .uses("force.transitions.5"));
        for (key, used) in [
            ("pointer.speed", [true, true, true, true, true]),
            ("device.polling_rate", [true, false, false, false, false]),
            ("click.click_3", [true, true, true, true, false]),
            ("click.sensitivity", [true, false, false, false, false]),
            ("slide.slide_3", [true, true, true, true, true]),
            ("slide.slide_4", [true, true, true, true, false]),
            ("force.force_1", [true, false, true, true, false]),
            ("force.force_offset", [true, false, false, false, false]),
            ("force.release_mode", [true, false, true, true, false]),
            ("force.transitions.5", [true, false, true, true, false]),
            ("force.combo_stagger_ms", [true, true, true, true, true]),
            ("haptics.haptic", [true, false, false, false, false]),
            (
                "haptics.single_release_haptic",
                [true, false, false, true, false],
            ),
            (
                "haptics.single_release_ms",
                [true, false, false, true, false],
            ),
            ("gesture.tap_time_ms", [true, true, true, true, false]),
            ("spoof.force.2", [true, false, true, true, false]),
            ("spoof.slide.2", [true, true, true, true, true]),
            ("touchpad.device", [false, true, true, true, true]),
            ("touchpad.press_pressure", [false, false, true, true, false]),
            (
                "touchpad.haptic_strength",
                [false, false, false, true, false],
            ),
        ] {
            let pads = [magic, basic, pressure, haptic, buttons];
            assert_eq!(pads.map(|pad| pad.uses(key)), used, "{key}");
        }
    }

    #[test]
    fn the_description_names_types_limits_and_keys() {
        let json = to_json();
        let find = |list: &str, field: &str, name: &str| {
            let all = json[list].as_array().unwrap();
            all.iter().find(|item| item[field] == name).unwrap().clone()
        };
        assert_eq!(
            find("settings", "key", "pointer.output_rate_hz"),
            json!({
                "key": "pointer.output_rate_hz", "type": "number", "min": 60, "max": 500,
                "also": ["auto", 0], "default": "auto", "unit": "Hz", "scope": "trackpad",
            })
        );
        assert_eq!(find("settings", "key", "click.click_1")["default"], "left");
        for (name, group, same_as) in [
            ("left", "mouse", "left"),
            ("super", "modifier", "meta"),
            ("rmeta", "modifier", "rmeta"),
            ("f12", "function", "f12"),
            ("x", "letter", "x"),
            ("lock", "system", "screenlock"),
        ] {
            let key = find("keys", "name", name);
            assert_eq!(
                (&key["group"], &key["same_as"]),
                (&json!(group), &json!(same_as))
            );
        }
    }
}
