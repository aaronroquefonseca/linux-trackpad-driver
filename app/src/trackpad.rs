//! What the app knows about a trackpad. The driver will supply all of this;
//! until then `demo.rs` does.

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Model {
    MagicUsbC,
    MagicLightning,
    Laptop,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Finish {
    White,
    Black,
    SpaceGray,
}

impl Finish {
    pub fn name(self) -> &'static str {
        match self {
            Finish::White => "White",
            Finish::Black => "Black",
            Finish::SpaceGray => "Space gray",
        }
    }
}

impl Model {
    /// Colours the model was sold in, most common first. Nothing the trackpad
    /// is known to report tells them apart, so the user picks.
    pub fn finishes(self) -> &'static [Finish] {
        match self {
            Model::MagicUsbC => &[Finish::White, Finish::Black],
            Model::MagicLightning => &[Finish::White, Finish::SpaceGray, Finish::Black],
            Model::Laptop => &[],
        }
    }

    pub fn is_magic(self) -> bool {
        self != Model::Laptop
    }
}

/// How a trackpad reports pressure. Units differ per pad and never convert.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Pressure {
    None,
    /// Magic Trackpads: `[click]`, `[force]` and `[haptics]` apply.
    Magic,
    /// Other pads: `[touchpad]` thresholds apply, up to `max`. `default` is the
    /// click and release pressure when none is set (0 = the pad's own switch).
    Own {
        max: i64,
        unit: &'static str,
        default: (i64, i64),
    },
}

#[derive(Clone, PartialEq, Debug)]
pub struct Trackpad {
    pub id: &'static str,
    pub name: &'static str,
    /// The name `[touchpad] device` takes for a laptop's touchpad.
    pub kernel_name: &'static str,
    pub model: Model,
    pub connection: &'static str,
    pub size_mm: (f64, f64),
    pub fingers: u8,
    pub pressure: Pressure,
    pub buzz: bool,
}

impl Trackpad {
    /// Whether a setting does anything on this trackpad. Mirrors the tables in
    /// `docs/CONFIG.md`; the driver is meant to send this list itself.
    pub fn supports(&self, key: &str) -> bool {
        let (table, rest) = key.split_once('.').unwrap_or((key, ""));
        let magic = self.pressure == Pressure::Magic;
        let pressure = self.pressure != Pressure::None;
        let per_finger = !matches!(rest, "tap_time_ms" | "pinch_distance_mm");
        if let Some(n) = key.chars().last().and_then(|c| c.to_digit(10)) {
            if per_finger && n as u8 > self.fingers {
                return false;
            }
        }
        match table {
            "enhanced_clicks" | "pointer" | "slide" => true,
            "click" => magic || !matches!(rest, "sensitivity" | "margin"),
            "force" => match rest {
                "force_offset" => magic,
                "combo_stagger_ms" => true,
                _ => pressure,
            },
            "haptics" => magic || (self.buzz && rest == "single_release_haptic"),
            "gesture" => self.fingers >= 5,
            "spoof" => pressure || !rest.starts_with("force"),
            "touchpad" => {
                !magic
                    && match rest {
                        "device" => true,
                        "haptic_strength" => self.buzz,
                        _ => pressure,
                    }
            }
            _ => false,
        }
    }
}
