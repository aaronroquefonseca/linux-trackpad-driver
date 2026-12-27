//! What the app knows about a trackpad. It comes from the driver, or from
//! `demo.rs`.

use crate::lang::tr;
use std::collections::BTreeSet;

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
    /// In English, also for the file.
    pub fn name(self) -> &'static str {
        match self {
            Finish::White => "White",
            Finish::Black => "Black",
            Finish::SpaceGray => "Space gray",
        }
    }
}

/// What a trackpad says about its colour.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Told {
    Nothing,
    /// A number that was not seen on a trackpad of a known colour yet.
    Unknown(u8),
    Known(Finish),
}

impl Told {
    pub fn from_number(number: Option<u8>) -> Self {
        match number {
            None => Told::Nothing,
            Some(34) => Told::Known(Finish::Black),
            Some(other) => Told::Unknown(other),
        }
    }
}

impl Model {
    /// Colours the model was sold in, most common first.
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
    /// Unique among the connected ones, and the same the next time.
    pub id: String,
    /// What a file can call it, best first.
    pub ids: Vec<String>,
    /// What the driver calls it while it is connected.
    pub node: String,
    /// In English. `title` is the one to show.
    pub name: String,
    /// Another one has the same name.
    pub has_twin: bool,
    /// The name it reports itself.
    pub kernel_name: String,
    pub model: Model,
    pub color: Told,
    pub connection: &'static str,
    pub size_mm: (f64, f64),
    pub fingers: u8,
    pub pressure: Pressure,
    pub buzz: bool,
    /// Its reports a second, as measured. None until it was moved.
    pub report_hz: Option<u32>,
    /// Positions a second the driver sends on, 0 = as reported. None until it
    /// is known.
    pub output_hz: Option<u32>,
    /// The settings that do something on it.
    pub used: BTreeSet<String>,
    pub native: Option<Native>,
}

/// Why the driver does not serve a trackpad.
#[derive(Clone, PartialEq, Debug)]
pub struct Native {
    /// It never can.
    pub unsupported: bool,
    pub detail: String,
}

impl Trackpad {
    pub fn supports(&self, key: &str) -> bool {
        self.used.contains(key)
    }

    /// Its name where something else says how it is connected.
    pub fn short_title(&self) -> &str {
        // The others have the name their owner gave them.
        match self.model {
            Model::Laptop => tr(&self.name),
            _ => &self.name,
        }
    }

    pub fn title(&self) -> String {
        match self.has_twin {
            true => format!("{} ({})", self.short_title(), tr(self.connection)),
            false => self.short_title().into(),
        }
    }

    pub fn is_unsupported(&self) -> bool {
        self.native.as_ref().is_some_and(|n| n.unsupported)
    }
}
