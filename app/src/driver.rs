//! What the driver says. `docs/CONTROL.md` has the format.

use crate::trackpad::{Model, Native, Pressure, Told, Trackpad};
use serde::Deserialize;
use serde_json::Value as Json;
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;

pub fn socket_path() -> PathBuf {
    match std::env::var("LTD_SOCKET") {
        Ok(lock) => format!("{lock}.control").into(),
        Err(_) => "/run/linux-trackpad-driver/control.sock".into(),
    }
}

/// One line from the driver: an event, or the answer to the request `id`.
#[derive(Deserialize)]
pub struct Message {
    #[serde(default)]
    pub id: Option<u64>,
    #[serde(default)]
    pub event: Option<String>,
    #[serde(default)]
    pub data: Json,
    /// Some reports before this message are missing.
    #[serde(default)]
    pub lost: bool,
    #[serde(default)]
    pub result: Json,
    #[serde(default)]
    pub error: Option<Failure>,
}

#[derive(Deserialize, Clone, Debug)]
pub struct Failure {
    pub message: String,
}

#[derive(Deserialize, Clone, PartialEq, Debug)]
pub struct Problem {
    pub key: Option<String>,
    pub line: Option<u32>,
    pub message: String,
}

#[derive(Deserialize)]
pub struct State {
    pub files: Files,
    trackpads: Vec<Pad>,
}

#[derive(Deserialize)]
pub struct Files {
    pub system: File,
    /// Missing when the driver was started with its own config file.
    pub user: Option<File>,
}

#[derive(Deserialize, Clone, PartialEq, Debug)]
pub struct File {
    pub path: String,
    pub status: String,
    pub hash: Option<String>,
    #[serde(default)]
    pub problems: Vec<Problem>,
}

#[derive(Deserialize)]
struct Pad {
    node: String,
    name: String,
    ids: Vec<String>,
    connection: String,
    model: String,
    /// Drivers up to 0.1.6 do not have it.
    #[serde(default)]
    color: Option<u8>,
    native: Option<Unserved>,
    size_mm: Option<(f64, f64)>,
    max_fingers: u8,
    pressure: Option<Range>,
    haptics: bool,
    report_hz: Option<u32>,
    output_hz: Option<u32>,
    /// It still uses older settings than these.
    waiting: bool,
    settings: BTreeMap<String, Setting>,
}

#[derive(Deserialize)]
struct Unserved {
    reason: String,
    detail: Option<String>,
}

#[derive(Deserialize)]
struct Range {
    max: Option<i64>,
    units_per_gram: Option<i64>,
    default_press: Option<i64>,
    default_release: Option<i64>,
}

#[derive(Deserialize)]
struct Setting {
    value: Json,
    used: bool,
}

/// What one trackpad feels at the moment.
#[derive(Deserialize)]
pub struct Live {
    pub touches: Vec<Touch>,
    pub pressed: Option<String>,
    /// Every one since the last message, while they are asked for.
    #[serde(default)]
    pub reports: Vec<Report>,
}

#[derive(Deserialize)]
pub struct Report {
    /// Microseconds of `CLOCK_MONOTONIC`, as `glib::monotonic_time`.
    pub at: u64,
    pub touches: Vec<Touch>,
    pub pressed: Option<String>,
}

#[derive(Deserialize)]
pub struct Touch {
    #[serde(default)]
    pub id: u8,
    pub pressure: Option<f64>,
}

impl State {
    /// What each trackpad works with now. Without those that will only change
    /// to their settings once nothing touches them.
    pub fn in_use(&self) -> HashMap<String, BTreeMap<String, Json>> {
        let settled = self.trackpads.iter().filter(|p| !p.waiting);
        let values = |p: &Pad| {
            let settings = p.settings.iter();
            settings
                .map(|(k, s)| (k.clone(), s.value.clone()))
                .collect()
        };
        settled.map(|p| (p.node.clone(), values(p))).collect()
    }

    pub fn trackpads(self) -> Vec<Trackpad> {
        let mut all: Vec<_> = self.trackpads.into_iter().map(Pad::known).collect();
        // Two of the same: tell them apart by how they are connected.
        let names: Vec<_> = all.iter().map(|p| p.name.clone()).collect();
        let mut taken: Vec<String> = vec![];
        for pad in &mut all {
            if names.iter().filter(|n| **n == pad.name).count() > 1 {
                pad.has_twin = true;
            }
            if taken.contains(&pad.id) {
                pad.id = format!("{} {}", pad.id, pad.node);
            }
            taken.push(pad.id.clone());
        }
        all
    }
}

impl Pad {
    fn known(self) -> Trackpad {
        let model = match self.model.as_str() {
            "magic_trackpad_usb_c" => Model::MagicUsbC,
            "magic_trackpad_lightning" => Model::MagicLightning,
            _ => Model::Laptop,
        };
        let pressure = match &self.pressure {
            _ if model.is_magic() => Pressure::Magic,
            Some(range) => Pressure::Own {
                // Its range is only known once the driver serves it.
                max: range.max.unwrap_or(255),
                unit: if range.units_per_gram == Some(1) {
                    "g"
                } else {
                    ""
                },
                default: (
                    range.default_press.unwrap_or(0),
                    range.default_release.unwrap_or(0),
                ),
            },
            None => Pressure::None,
        };
        let name = match self.model.as_str() {
            _ if model.is_magic() && !self.name.is_empty() => self.name.clone(),
            _ if model.is_magic() => "Magic Trackpad".into(),
            "macbook" => "MacBook trackpad".into(),
            _ if self.connection == "usb" || self.connection == "bluetooth" => {
                "External touchpad".into()
            }
            _ => "Laptop touchpad".into(),
        };
        Trackpad {
            id: self.ids.first().unwrap_or(&self.node).clone(),
            ids: self.ids,
            node: self.node,
            name,
            kernel_name: self.name,
            has_twin: false,
            model,
            color: Told::from_number(self.color),
            connection: match self.connection.as_str() {
                "usb" => "USB",
                "bluetooth" => "Bluetooth",
                _ => "Built in",
            },
            size_mm: self.size_mm.unwrap_or((105., 68.)),
            fingers: self.max_fingers.clamp(1, 5),
            pressure,
            buzz: self.haptics,
            report_hz: self.report_hz,
            output_hz: self.output_hz,
            used: self
                .settings
                .into_iter()
                .filter(|s| s.1.used)
                .map(|s| s.0)
                .collect(),
            native: self.native.map(|n| Native {
                unsupported: n.reason == "unsupported",
                detail: n.detail.unwrap_or_default(),
            }),
        }
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::trackpad::Finish;
    use serde_json::json;

    pub fn pad(node: &str, id: &str, connection: &str, model: &str) -> Json {
        json!({
            "node": node, "name": "Magic Trackpad", "ids": [id, "Magic Trackpad"],
            "connection": connection, "model": model, "native": null, "waiting": false,
            "size_mm": [158.6, 115.1], "max_fingers": 5,
            "pressure": { "min": 0, "max": 253, "units_per_gram": null,
                "default_press": null, "default_release": null },
            "haptics": true, "report_hz": 90, "output_hz": 330, "new": 1,
            "settings": {
                "pointer.speed": { "value": 100, "from": "default", "used": true },
                "touchpad.device": { "value": "", "from": "default", "used": false },
            },
        })
    }

    pub fn state(user: Json, trackpads: Vec<Json>) -> Json {
        let system = json!({ "path": "/etc/x", "status": "absent", "hash": null, "problems": [] });
        json!({ "files": { "system": system, "user": user }, "trackpads": trackpads, "trying": false })
    }

    #[test]
    fn a_trackpad_that_is_touched_does_not_use_its_new_settings_yet() {
        let user = json!({ "path": "/c", "status": "applied", "hash": null });
        let mut touched = pad("hidraw5", "B", "usb", "magic_trackpad_usb_c");
        touched["waiting"] = json!(true);
        let all = vec![pad("hidraw4", "A", "usb", "magic_trackpad_usb_c"), touched];
        let state: State = serde_json::from_value(state(user, all)).unwrap();
        let in_use = state.in_use();
        assert_eq!(in_use["hidraw4"]["pointer.speed"], 100);
        assert!(!in_use.contains_key("hidraw5"));
    }

    #[test]
    fn reads_trackpads_of_every_kind() {
        let mut touchpad = pad("event7", "", "built_in", "other");
        touchpad["ids"] = json!(["ELAN Touchpad"]);
        touchpad["name"] = json!("ELAN Touchpad");
        touchpad["size_mm"] = Json::Null;
        touchpad["native"] = json!({ "reason": "not_selected", "detail": null });
        touchpad["pressure"] = json!({ "min": 0, "max": 500, "units_per_gram": 1,
            "default_press": 130, "default_release": 105 });
        (touchpad["report_hz"], touchpad["output_hz"]) = (Json::Null, Json::Null);
        let mut all = vec![
            pad("hidraw4", "AA", "usb", "magic_trackpad_usb_c"),
            pad("hidraw5", "BB", "bluetooth", "magic_trackpad_lightning"),
            touchpad,
        ];
        all[1]["color"] = json!(34);
        all[2]["color"] = Json::Null;
        let state: State = serde_json::from_value(state(Json::Null, all)).unwrap();
        assert!(state.files.user.is_none());
        let pads = state.trackpads();
        let names: Vec<_> = pads.iter().map(Trackpad::title).collect();
        assert_eq!(
            names,
            [
                "Magic Trackpad (USB)",
                "Magic Trackpad (Bluetooth)",
                "Laptop touchpad"
            ]
        );
        assert_eq!(
            (pads[0].id.as_str(), pads[0].pressure),
            ("AA", Pressure::Magic)
        );
        assert!(pads[0].supports("pointer.speed") && !pads[0].supports("touchpad.device"));
        assert_eq!(
            (pads[0].report_hz, pads[0].output_hz),
            (Some(90), Some(330))
        );
        assert_eq!((pads[2].report_hz, pads[2].output_hz), (None, None));
        assert_eq!(pads[2].id, "ELAN Touchpad");
        // The first is from a driver that does not know colors.
        let told: Vec<_> = pads.iter().map(|p| p.color).collect();
        let black = Told::Known(Finish::Black);
        assert_eq!(told, [Told::Nothing, black, Told::Nothing]);
        assert!(!pads[2].is_unsupported() && pads[2].native.is_some());
        let own = Pressure::Own {
            max: 500,
            unit: "g",
            default: (130, 105),
        };
        assert_eq!(pads[2].pressure, own);
    }
}
