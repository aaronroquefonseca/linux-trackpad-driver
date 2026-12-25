//! What a settings app is told about each connected trackpad.

use std::collections::BTreeMap;

use serde::Serialize;
use toml::Table;

use crate::apple_parse::PRESSURE_VALID_MAX;
use crate::clicks::{AxisRange, PadGeometry};
use crate::config::PadId;
use crate::control::live::node_name;
use crate::discovery::{DiscoveredDevice, BUS_BLUETOOTH, BUS_USB, PID_USB_C};
use crate::evdev_generic::PadInfo;
use crate::haptic_pad::{PRESS_GRAMS, RELEASE_GRAMS};
use crate::init::Transport;
use crate::schema::{self, Abilities, Effective};

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Trackpad {
    /// Kernel node, unique while connected.
    pub node: String,
    pub name: String,
    /// What a `[[trackpad]]` section can call it, best first.
    pub ids: Vec<String>,
    pub connection: &'static str,
    pub model: &'static str,
    /// The number the trackpad has for its color, if it tells.
    pub color: Option<u8>,
    /// Why the desktop uses it without this driver. `None` = served.
    pub native: Option<Native>,
    /// Saved settings are not in use yet, because it is being touched.
    pub waiting: bool,
    /// Known for a touchpad once the driver serves it.
    pub size_mm: Option<[f64; 2]>,
    pub max_fingers: u8,
    pub pressure: Option<Pressure>,
    /// This driver plays the click feedback.
    pub haptics: bool,
    pub report_hz: Option<u32>,
    /// Rate of smoothed positions; 0 = as reported.
    pub output_hz: Option<u32>,
    pub settings: BTreeMap<String, Effective>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Native {
    pub reason: &'static str,
    pub detail: Option<String>,
}

impl Native {
    pub fn new(reason: &'static str) -> Self {
        Self {
            reason,
            detail: None,
        }
    }

    pub fn because(reason: &'static str, detail: &str) -> Self {
        Self {
            reason,
            detail: Some(detail.to_string()).filter(|detail| !detail.is_empty()),
        }
    }
}

/// Pressure in the pad's own units. The range of a touchpad is known once the
/// driver serves it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Pressure {
    pub min: Option<i32>,
    pub max: Option<i32>,
    /// `None` = the unit means nothing outside this pad.
    pub units_per_gram: Option<i32>,
    /// Used while `[touchpad] press_pressure` is 0.
    pub default_press: Option<i32>,
    pub default_release: Option<i32>,
}

impl Pressure {
    pub fn of_touchpad(range: Option<AxisRange>, has_haptics: bool) -> Self {
        let Some(range) = range else {
            return Self::default();
        };
        let units_per_gram = Some(range.resolution).filter(|&units| units > 0);
        let default = |grams: u32| {
            let units = units_per_gram.filter(|_| has_haptics)?;
            Some(units.saturating_mul(grams as i32))
        };
        Self {
            min: Some(range.min),
            max: Some(range.max),
            units_per_gram,
            default_press: default(PRESS_GRAMS),
            default_release: default(RELEASE_GRAMS),
        }
    }
}

/// How a trackpad is doing at the moment.
#[derive(Debug, Clone, Default)]
pub struct Live {
    pub native: Option<Native>,
    pub waiting: bool,
    pub report_hz: Option<f64>,
    pub output_hz: Option<u32>,
}

impl Trackpad {
    pub fn apple(
        device: &DiscoveredDevice,
        id: &PadId,
        live: Live,
        files: &[(&str, Table)],
    ) -> Self {
        let is_usb = device.transport == Transport::Usb;
        let abilities = Abilities {
            is_apple: true,
            is_usb,
            has_pressure: true,
            has_haptics: true,
            is_clickpad: true,
            max_fingers: 5,
        };
        let pressure = Pressure {
            min: Some(0),
            max: Some(PRESSURE_VALID_MAX.into()),
            ..Pressure::default()
        };
        Self {
            connection: if is_usb { "usb" } else { "bluetooth" },
            model: if device.product_id == PID_USB_C {
                "magic_trackpad_usb_c"
            } else {
                "magic_trackpad_lightning"
            },
            size_mm: Some(size_mm(&PadGeometry::APPLE)),
            pressure: Some(pressure),
            ..Self::new(&device.devnode, id, &abilities, live, files)
        }
    }

    pub fn touchpad(
        pad: &PadInfo,
        geometry: Option<PadGeometry>,
        pressure: Option<AxisRange>,
        live: Live,
        files: &[(&str, Table)],
    ) -> Self {
        let abilities = pad.abilities();
        Self {
            connection: match pad.id[0] {
                BUS_USB if !pad.is_macbook => "usb",
                BUS_BLUETOOTH => "bluetooth",
                _ => "built_in",
            },
            model: if pad.is_macbook { "macbook" } else { "other" },
            size_mm: geometry.as_ref().map(size_mm),
            pressure: pad
                .has_pressure
                .then(|| Pressure::of_touchpad(pressure, pad.host_haptics)),
            ..Self::new(&pad.event, &pad.pad_id(), &abilities, live, files)
        }
    }

    fn new(
        node: &str,
        id: &PadId,
        abilities: &Abilities,
        live: Live,
        files: &[(&str, Table)],
    ) -> Self {
        let ids = id.hardware.iter().chain([&id.name]);
        Self {
            node: node_name(node),
            name: id.name.clone(),
            ids: ids.filter(|id| !id.is_empty()).cloned().collect(),
            connection: "",
            model: "",
            color: None,
            native: live.native,
            waiting: live.waiting,
            size_mm: None,
            max_fingers: abilities.max_fingers,
            pressure: None,
            haptics: abilities.has_haptics,
            report_hz: live.report_hz.map(|hz| hz.round() as u32),
            output_hz: live.output_hz,
            settings: schema::effective(files, id, abilities),
        }
    }
}

fn size_mm(pad: &PadGeometry) -> [f64; 2] {
    [pad.x, pad.y].map(|axis| {
        let mm = f64::from(axis.max - axis.min) / f64::from(axis.resolution);
        (mm * 10.0).round() / 10.0
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn describes_a_magic_trackpad() {
        let device = DiscoveredDevice {
            devnode: "/dev/hidraw4".into(),
            vendor_id: 0x05ac,
            product_id: PID_USB_C,
            transport: Transport::Usb,
        };
        let id = PadId {
            hardware: Some("SERIAL".into()),
            name: "Magic".into(),
        };
        let live = Live {
            report_hz: Some(89.7),
            output_hz: Some(330),
            ..Live::default()
        };
        let system = "schema_version = 1\n[[trackpad]]\nid = \"serial\"\npointer.speed = 80";
        let files = [("system", toml::from_str(system).unwrap())];
        let mut json = serde_json::to_value(Trackpad::apple(&device, &id, live, &files)).unwrap();
        let settings = json["settings"].take();
        assert_eq!(
            settings["pointer.speed"],
            serde_json::json!({ "value": 80, "from": "system_trackpad", "used": true })
        );
        assert_eq!(
            json,
            serde_json::json!({
                "node": "hidraw4", "name": "Magic", "ids": ["SERIAL", "Magic"],
                "connection": "usb", "model": "magic_trackpad_usb_c", "color": null,
                "native": null, "waiting": false,
                "size_mm": [158.6, 115.1], "max_fingers": 5,
                "pressure": {
                    "min": 0, "max": 253, "units_per_gram": null,
                    "default_press": null, "default_release": null,
                },
                "haptics": true, "report_hz": 90, "output_hz": 330, "settings": null,
            })
        );
    }

    #[test]
    fn a_touchpads_pressure_has_defaults_only_with_haptics() {
        let range = AxisRange {
            min: 0,
            max: 5000,
            resolution: 10,
        };
        let haptic = Pressure::of_touchpad(Some(range), true);
        assert_eq!(haptic.default_press, Some(1300));
        assert_eq!(haptic.default_release, Some(1050));
        let plain = Pressure::of_touchpad(Some(range), false);
        assert_eq!(
            (plain.default_press, plain.units_per_gram),
            (None, Some(10))
        );
        assert_eq!(Pressure::of_touchpad(None, true), Pressure::default());
    }
}
