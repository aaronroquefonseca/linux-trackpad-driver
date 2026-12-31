//! Sectioned v1 TOML config schema for the driver.
//!
//! File layout (strict): `schema_version = 1` is required; every table and
//! nested object denies unknown keys (typos fail). Omitted keys fall back
//! to documented defaults; omitted tables fall back wholesale.
//!
//! ```toml
//! schema_version = 1
//! log_level = "info"
//! enhanced_clicks = true
//! [device]
//! polling_rate = 110
//! [pointer]
//! speed = 100
//! [click]
//! sensitivity = 30
//! ```
//!
//! Range-checked fields use a type wider than their valid range (`u16` for
//! byte-ranged values) so [`Config::validate`] can reject out-of-range
//! input with a clear error instead of failing opaquely at TOML parse.

use std::collections::BTreeMap;

use anyhow::{Context, Result};
use serde::de::{DeserializeSeed, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde::Deserialize;

/// File schema version. Only `1` is accepted (breaking pre-v1 allowed).
pub const SCHEMA_VERSION: u8 = 1;
/// Requested polling default (Hz): the most the device can do. See
/// [`crate::init::polling_report`].
pub const DEFAULT_POLLING_HZ: u32 = 110;
/// Device ceiling: config values above this are rejected (the init layer
/// additionally clamps any runtime override as defense in depth).
pub const MAX_POLLING_HZ: u32 = 110;
/// Upper bound for all byte-ranged settings (`sensitivity`, `margin`,
/// `haptic`, `force_offset`, `force_haptic`).
pub const MAX_BYTE_VALUE: u16 = 255;
/// Bounds for pointer speed percent (`100` = 1:1).
pub const MIN_SPEED: u32 = 1;
pub const MAX_SPEED: u32 = 1000;
pub const MIN_OUTPUT_RATE_HZ: u32 = 60;
pub const MAX_OUTPUT_RATE_HZ: u32 = 500;
/// Bounds for `[gesture] tap_time_ms`: below 100 ms five fingers cannot land
/// and lift, above 1000 ms resting fingers would count as a tap.
pub const MIN_TAP_TIME_MS: u16 = 100;
pub const MAX_TAP_TIME_MS: u16 = 1000;
/// Bounds for `[gesture] pinch_distance_mm`: below 3 mm fingertip jitter could
/// fire it, above 30 mm a hand cannot reach it.
pub const MIN_PINCH_DISTANCE_MM: u16 = 3;
pub const MAX_PINCH_DISTANCE_MM: u16 = 30;
/// Bounds for `[haptics] single_release_ms`: below 50 ms no lift is quick
/// enough, above 1000 ms it is a pause.
pub const MIN_SINGLE_RELEASE_MS: u16 = 50;
pub const MAX_SINGLE_RELEASE_MS: u16 = 1000;

/// Upper bound for `[force] direct_rise`: only a finger that hits it hard gets
/// there.
pub const MAX_DIRECT_RISE: u16 = 255;
/// Shared force arming threshold (`sensitivity + force_offset`, `u16` so
/// `255 + offset` never overflows; thresholds above 255 simply never fire
/// against a `u8` pressure byte). Clamps mirror the press path (`1..=255`,
/// offset capped at 255). `None` when `force_offset == 0` (force disabled).
/// Single source for runtime ([`crate::clicks::ClickMachine::force_threshold`])
/// and diagnostics ([`crate::init::usb_applicability_warnings`]) so the two
/// cannot drift.
pub fn force_threshold_value(sensitivity: u16, force_offset: u16) -> Option<u16> {
    if force_offset > 0 {
        Some(
            sensitivity
                .clamp(1, 255)
                .saturating_add(force_offset.min(255)),
        )
    } else {
        None
    }
}

/// Parsed daemon configuration (sectioned v1 schema).
#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// File schema version. Must be `1`.
    pub schema_version: u8,
    /// `debug|info|warn|error`. Defaults to `info`.
    #[serde(default = "default_log_level")]
    pub log_level: String,
    /// Opt-in gate for the entire clicks pipeline. Default ON; init works
    /// identically either way (passthrough via kernel/libinput).
    #[serde(default = "default_enhanced_clicks")]
    pub enhanced_clicks: bool,
    /// USB device tuning (independent of `enhanced_clicks`).
    #[serde(default)]
    pub device: DeviceConfig,
    /// Pointer tuning (requires `enhanced_clicks` to act).
    #[serde(default)]
    pub pointer: PointerConfig,
    /// Press thresholds + standard-level maps (requires `enhanced_clicks`).
    #[serde(default)]
    pub click: ClickConfig,
    /// Haptic output tuning (requires `enhanced_clicks`).
    #[serde(default)]
    pub haptics: HapticsConfig,
    /// Second pressure level (requires `enhanced_clicks`).
    #[serde(default)]
    pub force: ForceConfig,
    /// Touch-but-not-pressed maps (requires `enhanced_clicks`).
    #[serde(default)]
    pub slide: SlideConfig,
    /// Five-finger tap and pinch (requires `enhanced_clicks`).
    #[serde(default)]
    pub gesture: GestureConfig,
    /// Finger-count spoofing (requires `enhanced_clicks` to act).
    #[serde(default)]
    pub spoof: SpoofConfig,
    /// Built-in touchpad (requires `enhanced_clicks` to act).
    #[serde(default)]
    pub touchpad: TouchpadConfig,
    /// Settings of single trackpads. Only checked here:
    /// [`Config::for_trackpad`] takes them from `layers`, because which one
    /// wins depends on the file it is in.
    #[serde(default)]
    pub trackpad: Vec<TrackpadSection>,
    /// The files behind these settings, lowest priority first. Empty when
    /// none has a `[[trackpad]]` section.
    #[serde(skip)]
    pub(crate) layers: Vec<toml::Table>,
}

/// `[[trackpad]]`: settings for the trackpads `id` names.
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct TrackpadSection {
    /// Hardware ids or names as `ltd doctor` prints them, one or a list: a
    /// trackpad has a different hardware id on USB and on Bluetooth.
    #[serde(deserialize_with = "one_or_more")]
    pub id: Vec<String>,
    #[serde(default)]
    pub pointer: PointerConfig,
    #[serde(default)]
    pub click: ClickConfig,
    #[serde(default)]
    pub haptics: HapticsConfig,
    #[serde(default)]
    pub force: ForceConfig,
    #[serde(default)]
    pub slide: SlideConfig,
    #[serde(default)]
    pub gesture: GestureConfig,
    #[serde(default)]
    pub spoof: SpoofConfig,
}

/// What a `[[trackpad]]` section can name a trackpad by.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PadId {
    /// USB serial number or Bluetooth address. Built-in touchpads have none.
    pub hardware: Option<String>,
    pub name: String,
}

/// How a section names a trackpad. The better match is the greater one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Match {
    Name,
    Hardware,
}

impl PadId {
    /// Whether a section with these ids is about this trackpad.
    pub fn is_in(&self, ids: &[String]) -> bool {
        self.matched_by(ids).is_some()
    }

    fn matched_by(&self, ids: &[String]) -> Option<Match> {
        let named = |own: &str| {
            let own = own.trim().to_lowercase();
            !own.is_empty() && ids.iter().any(|id| id.trim().to_lowercase() == own)
        };
        if self.hardware.as_deref().is_some_and(named) {
            Some(Match::Hardware)
        } else {
            named(&self.name).then_some(Match::Name)
        }
    }
}

/// The `[[trackpad]]` sections of a checked file, with their ids.
fn trackpad_sections(layer: &toml::Table) -> Vec<(Vec<String>, &toml::Table)> {
    let sections = layer.get("trackpad").and_then(toml::Value::as_array);
    let sections = sections.into_iter().flatten().filter_map(|section| {
        let section = section.as_table()?;
        Some((one_or_more(section.get("id")?.clone()).ok()?, section))
    });
    sections.collect()
}

/// What one file says about `pad`, weakest first: its shared settings, then
/// (marked `true`) the sections about this trackpad.
pub fn parts_for(layer: &toml::Table, pad: &PadId) -> Vec<(bool, toml::Table)> {
    let mut sections: Vec<_> = trackpad_sections(layer)
        .into_iter()
        .filter_map(|(ids, section)| Some((pad.matched_by(&ids)?, section.clone())))
        .collect();
    // Stable: the order in the file decides between equal matches.
    sections.sort_by_key(|(quality, _)| *quality);
    let mut shared = layer.clone();
    shared.remove("trackpad");
    let sections = sections.into_iter().map(|(_, mut section)| {
        section.remove("id");
        (true, section)
    });
    std::iter::once((false, shared)).chain(sections).collect()
}

/// Replace every key of `base` that `over` sets.
fn merge(base: &mut toml::Table, over: toml::Table) {
    use toml::Value;
    for (key, value) in over {
        match (base.get_mut(&key), value) {
            // `{ action = ... }` is one value: a lower layer's `stagger_ms`
            // must not leak into the binding.
            (Some(Value::Table(base)), Value::Table(over)) if !over.contains_key("action") => {
                merge(base, over);
            }
            (_, value) => {
                base.insert(key, value);
            }
        }
    }
}

/// Opt-in for one built-in or external touchpad. The Magic Trackpad does not
/// need it and is not affected by it.
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields, default)]
pub struct TouchpadConfig {
    /// `""` = off (default), `"auto"` = the only supported built-in touchpad, else its
    /// exact name as `ltd doctor` prints it.
    pub device: String,
    /// Pressure that counts as a click, in the pad's own units. `0` = off
    /// (default): the pad's physical click is used, or with haptics this
    /// driver controls, a fixed force. No portable value exists.
    pub press_pressure: u32,
    /// Pressure at or below which a click ends. Needed with `press_pressure`.
    pub release_pressure: u32,
    /// Pressure of the force level. `0` = off (default).
    pub force_pressure: u32,
    /// Click feedback in percent, on pads whose haptics this driver controls.
    /// `0` = none. Default 90, as on ChromeOS.
    pub haptic_strength: u16,
}

impl Default for TouchpadConfig {
    fn default() -> Self {
        Self {
            device: String::new(),
            press_pressure: 0,
            release_pressure: 0,
            force_pressure: 0,
            haptic_strength: 90,
        }
    }
}

/// USB device tuning. Independent of `enhanced_clicks`.
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields, default)]
pub struct DeviceConfig {
    /// Requested polling Hz, `1..=110` (capped device maximum). Default 110.
    /// Apple USB only; effective floor 16 at init. No BT rate equivalent.
    #[serde(default = "default_polling")]
    pub polling_rate: u32,
}

/// Pointer tuning. Requires `enhanced_clicks` to act.
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields, default)]
pub struct PointerConfig {
    /// Pointer speed percent (`100` = 1:1). `1..=1000`. Default 100.
    /// Software delta scaling in the proxy path only, applied exactly once.
    #[serde(default = "default_speed")]
    pub speed: u32,
    /// Touch motion output rate in Hz. `0` disables interpolation; `None`
    /// (`"auto"`) follows the fastest monitor. Default auto.
    #[serde(deserialize_with = "auto_or_hz")]
    pub output_rate_hz: Option<u32>,
}

/// Press thresholds + standard-level finger maps. Requires `enhanced_clicks`.
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields, default)]
pub struct ClickConfig {
    /// Press pressure threshold. `1..=255`. Default 30 (firmer alt 64).
    /// Lower = more sensitive. Device-specific, not portable.
    #[serde(default = "default_sensitivity")]
    pub sensitivity: u16,
    /// Release hysteresis: release at `sensitivity - margin`. `0..=255`.
    /// Default 5.
    #[serde(default = "default_margin")]
    pub margin: u16,
    /// Finger-count press actions; see [`parse_click_action`]. Defaults
    /// `left/right/middle/none/none`. Each also accepts
    /// `{ action = "...", stagger_ms = 0..=500 }`.
    #[serde(default = "default_click_1")]
    pub click_1: ActionBinding,
    #[serde(default = "default_click_2")]
    pub click_2: ActionBinding,
    #[serde(default = "default_click_3")]
    pub click_3: ActionBinding,
    #[serde(default = "default_action_none")]
    pub click_4: ActionBinding,
    #[serde(default = "default_action_none")]
    pub click_5: ActionBinding,
}

/// Haptic output tuning. Requires `enhanced_clicks` to act.
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields, default)]
pub struct HapticsConfig {
    /// Haptic output strength, `0` = silent. `0..=255`. Default 2.
    #[serde(default = "default_haptic")]
    pub haptic: u16,
    /// Soft haptic waveform for the standard level. Default true.
    #[serde(default = "default_quiet_click")]
    pub quiet_click: bool,
    /// Force-level haptic override; `"click"` or unset = same as
    /// [`HapticsConfig::haptic`]. See [`Config::effective_force_haptic`].
    #[serde(deserialize_with = "click_or_strength")]
    pub force_haptic: Option<u16>,
    /// Soft waveform for the force level. Default false.
    #[serde(default)]
    pub force_quiet_click: bool,
    /// Lifting off a force press in one go plays one release pulse, when the
    /// force action ends. Staying at the click level first plays another at
    /// liftoff, as on macOS. `false` always plays both. Default true.
    #[serde(default = "default_single_release_haptic")]
    pub single_release_haptic: bool,
    /// How long after the force action ended a liftoff still counts as one
    /// go, in milliseconds (`50..=1000`, default 150).
    #[serde(default = "default_single_release_ms")]
    pub single_release_ms: u16,
}

/// Second pressure level. Requires `enhanced_clicks` to act.
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields, default)]
pub struct ForceConfig {
    /// Second-level pressure offset: force fires at
    /// `sensitivity + force_offset`. `0` disables. `0..=255`. Default 0.
    /// Example owner tune `130` with `sensitivity 30` fires at 160.
    #[serde(default)]
    pub force_offset: u16,
    /// Experimental. Straight to a force click: how much a press has to speed up when it gets
    /// to the click, to be a force click without the click before it. `0`
    /// (default) disables.
    pub direct_rise: u16,
    /// Experimental. Where such a press becomes a force click, above `sensitivity`: less deep
    /// than `force_offset`, as it is clear that it is meant.
    pub direct_offset: u16,
    /// Force-level finger-count actions. Defaults all `none`.
    /// Each also accepts `{ action = "...", stagger_ms = 0..=500 }`.
    #[serde(default = "default_action_none")]
    pub force_1: ActionBinding,
    #[serde(default = "default_action_none")]
    pub force_2: ActionBinding,
    #[serde(default = "default_action_none")]
    pub force_3: ActionBinding,
    #[serde(default = "default_action_none")]
    pub force_4: ActionBinding,
    #[serde(default = "default_action_none")]
    pub force_5: ActionBinding,
    /// Level-transition mode on a force edge over an active click:
    /// `"continuous"` (force keys join held click keys) or `"cut"`
    /// (default: release click keys first, then press force keys).
    #[serde(default = "default_transition_mode")]
    pub transition_mode: String,
    /// Optional overrides keyed by the selected force action's finger count.
    /// "default" follows transition_mode even if a lower layer sets an override.
    #[serde(default, deserialize_with = "deserialize_finger_table")]
    pub transitions: BTreeMap<u8, String>,
    /// What easing off a force press does: `"step"` (default) goes back to
    /// the held click, `"all"` ends the click too, with one release pulse.
    #[serde(default = "default_release_mode")]
    pub release_mode: String,
    /// Modifier-to-button gap for fresh mixed slide and gesture combos and
    /// cut force fresh-presses, in milliseconds (`0..=500`, default 50). Extras go
    /// down + SYN first; pointer buttons follow on the monotonic pump
    /// clock, including idle polls. `0` emits both groups in the same poll.
    /// Cut force presses additionally keep their 5 ms release floor.
    /// Selected action objects can override the gap on any mixed binding;
    /// omitted ordinary click/continuous force timing stays immediate.
    #[serde(default = "default_combo_stagger_ms")]
    pub combo_stagger_ms: u16,
}

/// Touch-but-not-pressed maps. Requires `enhanced_clicks` to act.
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields, default)]
pub struct SlideConfig {
    /// Slide-level finger-count actions (touch-but-not-pressed: contact
    /// present, every pressure at/below the release threshold). Defaults
    /// all `none` (= no action, sliding only moves the cursor).
    /// Each also accepts `{ action = "...", stagger_ms = 0..=500 }`.
    /// Example: `slide_5 = { action = "super+left", stagger_ms = 50 }`.
    /// See [`crate::clicks::ClickMachine`] for handoff semantics.
    #[serde(default = "default_action_none")]
    pub slide_1: ActionBinding,
    #[serde(default = "default_action_none")]
    pub slide_2: ActionBinding,
    #[serde(default = "default_action_none")]
    pub slide_3: ActionBinding,
    #[serde(default = "default_action_none")]
    pub slide_4: ActionBinding,
    #[serde(default = "default_action_none")]
    pub slide_5: ActionBinding,
}

/// One string or a list of them.
fn one_or_more<'de, D: serde::Deserializer<'de>>(value: D) -> Result<Vec<String>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged, expecting = "expected a string or a list of strings")]
    enum Ids {
        One(String),
        More(Vec<String>),
    }
    Ok(match Ids::deserialize(value)? {
        Ids::One(id) => vec![id],
        Ids::More(ids) => ids,
    })
}

/// Levels of tables and lists. Settings need five.
const MAX_NESTING: u8 = 8;

/// Refuse nesting deeper than any setting has. `toml` limits the levels of
/// brackets and those of a dotted key, but not both together, and reading
/// thousands of levels overflows the stack. Call it before anything else reads
/// `text`.
pub fn check_nesting(text: &str) -> Result<(), toml::de::Error> {
    Nesting(MAX_NESTING).deserialize(toml::Deserializer::new(text))
}

/// Reads any value and allows this many levels in it.
struct Nesting(u8);

impl Nesting {
    fn inner<E: serde::de::Error>(&self) -> Result<u8, E> {
        let too_deep = || E::custom("nested too deeply");
        self.0.checked_sub(1).ok_or_else(too_deep)
    }
}

impl<'de> DeserializeSeed<'de> for Nesting {
    type Value = ();
    fn deserialize<D: serde::Deserializer<'de>>(self, value: D) -> Result<(), D::Error> {
        value.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Nesting {
    type Value = ();
    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("a value")
    }
    fn visit_bool<E>(self, _: bool) -> Result<(), E> {
        Ok(())
    }
    fn visit_i64<E>(self, _: i64) -> Result<(), E> {
        Ok(())
    }
    fn visit_f64<E>(self, _: f64) -> Result<(), E> {
        Ok(())
    }
    fn visit_str<E>(self, _: &str) -> Result<(), E> {
        Ok(())
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut list: A) -> Result<(), A::Error> {
        let inner = self.inner()?;
        while list.next_element_seed(Nesting(inner))?.is_some() {}
        Ok(())
    }
    fn visit_map<A: MapAccess<'de>>(self, mut table: A) -> Result<(), A::Error> {
        let inner = self.inner()?;
        while table.next_key::<IgnoredAny>()?.is_some() {
            table.next_value_seed(Nesting(inner))?;
        }
        Ok(())
    }
}

/// `"click"` (`None`) or a strength.
fn click_or_strength<'de, D: serde::Deserializer<'de>>(value: D) -> Result<Option<u16>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged, expecting = "expected \"click\" or a number 0..=255")]
    enum Strength {
        Value(u16),
        Name(String),
    }
    match Strength::deserialize(value)? {
        Strength::Value(value) => Ok(Some(value)),
        Strength::Name(name) if name == "click" => Ok(None),
        Strength::Name(name) => Err(serde::de::Error::custom(format!(
            "invalid force_haptic \"{name}\" (want \"click\" or 0..=255)"
        ))),
    }
}

/// `"auto"` (`None`) or a rate in Hz.
fn auto_or_hz<'de, D: serde::Deserializer<'de>>(value: D) -> Result<Option<u32>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged, expecting = "expected \"auto\" or a whole number of Hz")]
    enum Rate {
        Hz(u32),
        Name(String),
    }
    match Rate::deserialize(value)? {
        Rate::Hz(hz) => Ok(Some(hz)),
        Rate::Name(name) if name == "auto" => Ok(None),
        Rate::Name(name) => Err(serde::de::Error::custom(format!(
            "invalid output_rate_hz \"{name}\" (want \"auto\" or a whole number of Hz)"
        ))),
    }
}

/// Five-finger gestures. Requires `enhanced_clicks` to act.
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields, default)]
pub struct GestureConfig {
    /// Actions pressed and released once per gesture. Defaults all `none`
    /// (= not recognized). Each also accepts
    /// `{ action = "...", stagger_ms = 0..=500 }`.
    /// See [`crate::gestures`] for recognition.
    pub tap_5: ActionBinding,
    pub pinch_in_5: ActionBinding,
    pub pinch_out_5: ActionBinding,
    /// Longest tap in milliseconds, from the fifth finger landing to the
    /// last one lifting. `100..=1000`. Default 300.
    pub tap_time_ms: u16,
    /// Pinch travel in millimeters: change of the fingers' average distance
    /// from their common center. `3..=30`. Default 4.
    pub pinch_distance_mm: u16,
}

/// A gesture that can be bound in `[gesture]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gesture {
    Tap,
    PinchIn,
    PinchOut,
}

impl Gesture {
    pub const ALL: [Self; 3] = [Self::Tap, Self::PinchIn, Self::PinchOut];

    /// Its key in `[gesture]`.
    pub fn name(self) -> &'static str {
        match self {
            Self::Tap => "tap_5",
            Self::PinchIn => "pinch_in_5",
            Self::PinchOut => "pinch_out_5",
        }
    }
}

fn default_log_level() -> String {
    "info".to_string()
}
fn default_enhanced_clicks() -> bool {
    true
}
fn default_polling() -> u32 {
    DEFAULT_POLLING_HZ
}
fn default_sensitivity() -> u16 {
    30
}
fn default_margin() -> u16 {
    5
}
fn default_haptic() -> u16 {
    2
}
fn default_quiet_click() -> bool {
    true
}
fn default_single_release_haptic() -> bool {
    true
}
fn default_single_release_ms() -> u16 {
    150
}
fn default_speed() -> u32 {
    100
}
fn default_click_1() -> ActionBinding {
    "left".into()
}
fn default_click_2() -> ActionBinding {
    "right".into()
}
fn default_click_3() -> ActionBinding {
    "middle".into()
}
fn default_action_none() -> ActionBinding {
    "none".into()
}
fn default_transition_mode() -> String {
    "cut".to_string()
}
fn default_release_mode() -> String {
    "step".to_string()
}
fn default_combo_stagger_ms() -> u16 {
    50
}

impl Default for DeviceConfig {
    fn default() -> Self {
        Self {
            polling_rate: default_polling(),
        }
    }
}

impl Default for PointerConfig {
    fn default() -> Self {
        Self {
            speed: default_speed(),
            output_rate_hz: None,
        }
    }
}

impl Default for ClickConfig {
    fn default() -> Self {
        Self {
            sensitivity: default_sensitivity(),
            margin: default_margin(),
            click_1: default_click_1(),
            click_2: default_click_2(),
            click_3: default_click_3(),
            click_4: default_action_none(),
            click_5: default_action_none(),
        }
    }
}

impl Default for HapticsConfig {
    fn default() -> Self {
        Self {
            haptic: default_haptic(),
            quiet_click: default_quiet_click(),
            force_haptic: None,
            force_quiet_click: false,
            single_release_haptic: default_single_release_haptic(),
            single_release_ms: default_single_release_ms(),
        }
    }
}

impl Default for ForceConfig {
    fn default() -> Self {
        Self {
            force_offset: 0,
            direct_rise: 0,
            direct_offset: 40,
            force_1: default_action_none(),
            force_2: default_action_none(),
            force_3: default_action_none(),
            force_4: default_action_none(),
            force_5: default_action_none(),
            transition_mode: default_transition_mode(),
            transitions: BTreeMap::new(),
            release_mode: default_release_mode(),
            combo_stagger_ms: default_combo_stagger_ms(),
        }
    }
}

impl Default for SlideConfig {
    fn default() -> Self {
        Self {
            slide_1: default_action_none(),
            slide_2: default_action_none(),
            slide_3: default_action_none(),
            slide_4: default_action_none(),
            slide_5: default_action_none(),
        }
    }
}

impl Default for GestureConfig {
    fn default() -> Self {
        Self {
            tap_5: default_action_none(),
            pinch_in_5: default_action_none(),
            pinch_out_5: default_action_none(),
            tap_time_ms: 300,
            pinch_distance_mm: 4,
        }
    }
}

/// Sparse finger-count table: TOML integer keys (`2 = 3`) arrive
/// as strings, so this parses them to `u8`. Unknown key shapes fail
/// here; out-of-range keys/values fail in [`Config::validate`].
fn deserialize_finger_table<'de, D, T>(
    deserializer: D,
) -> std::result::Result<BTreeMap<u8, T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    let raw = BTreeMap::<String, T>::deserialize(deserializer)?;
    raw.into_iter()
        .map(|(k, v)| {
            let count = k.parse::<u8>().map_err(serde::de::Error::custom)?;
            // `02` and `2` would be two rows when files are merged.
            if k != count.to_string() {
                let message = format!("finger count \"{k}\" (write {count})");
                return Err(serde::de::Error::custom(message));
            }
            Ok((count, v))
        })
        .collect()
}

/// Finger-count spoofing (`[spoof]` table). Sparse: set only needed
/// rows (`[spoof.slide]` / `[spoof.click]` / `[spoof.force]` with
/// `N = V`, N = real count `1..=5`, V = virtual `0..=5` where `0` =
/// passthrough). Omitted rows are passthrough. `actions_follow_spoof`
/// swaps action selection to the spoofed count (default false: wire only).
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct SpoofConfig {
    /// Slide-status map: real count → virtual count.
    #[serde(default, deserialize_with = "deserialize_finger_table")]
    pub slide: BTreeMap<u8, u16>,
    /// Standard-press map: real count → virtual count.
    #[serde(default, deserialize_with = "deserialize_finger_table")]
    pub click: BTreeMap<u8, u16>,
    /// Force-level map: real count → virtual count.
    #[serde(default, deserialize_with = "deserialize_finger_table")]
    pub force: BTreeMap<u8, u16>,
    /// When false (default, recommended), `click_N`/`force_N`/`slide_N`
    /// selection uses the real count while the wire always reports the
    /// virtual count (the desktop is fooled via wire always). When true
    /// (advanced alias), selection uses the virtual count too: e.g. real
    /// 5 with `5 = 4` fires `click_4`, reducing combos. Example with
    /// `[spoof.click]` `3 = 1`: real 3 fires `click_3` when false,
    /// `click_1` when true.
    #[serde(default)]
    pub actions_follow_spoof: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            log_level: default_log_level(),
            enhanced_clicks: default_enhanced_clicks(),
            device: DeviceConfig::default(),
            pointer: PointerConfig::default(),
            click: ClickConfig::default(),
            haptics: HapticsConfig::default(),
            force: ForceConfig::default(),
            slide: SlideConfig::default(),
            gesture: GestureConfig::default(),
            spoof: SpoofConfig::default(),
            touchpad: TouchpadConfig::default(),
            trackpad: Vec::new(),
            layers: Vec::new(),
        }
    }
}

/// A flat action setting: legacy string or `{ action = "...", stagger_ms = N }`.
/// Missing timing stays distinct from an explicit zero.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActionBinding {
    pub action: String,
    pub stagger_ms: Option<u16>,
}

impl From<&str> for ActionBinding {
    fn from(action: &str) -> Self {
        Self {
            action: action.into(),
            stagger_ms: None,
        }
    }
}

impl From<String> for ActionBinding {
    fn from(action: String) -> Self {
        Self {
            action,
            stagger_ms: None,
        }
    }
}

impl<'de> Deserialize<'de> for ActionBinding {
    fn deserialize<D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<Self, D::Error> {
        struct BindingVisitor;
        impl<'de> serde::de::Visitor<'de> for BindingVisitor {
            type Value = ActionBinding;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("an action string or { action = string, stagger_ms = 0..=500 }")
            }
            fn visit_str<E: serde::de::Error>(
                self,
                value: &str,
            ) -> std::result::Result<Self::Value, E> {
                Ok(value.into())
            }
            fn visit_map<M: serde::de::MapAccess<'de>>(
                self,
                map: M,
            ) -> std::result::Result<Self::Value, M::Error> {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct Expanded {
                    action: String,
                    stagger_ms: Option<u16>,
                }
                let value =
                    Expanded::deserialize(serde::de::value::MapAccessDeserializer::new(map))?;
                Ok(ActionBinding {
                    action: value.action,
                    stagger_ms: value.stagger_ms,
                })
            }
        }
        deserializer.deserialize_any(BindingVisitor)
    }
}

impl ActionBinding {
    pub fn parse(&self) -> std::result::Result<ClickAction, String> {
        if self.stagger_ms.is_some_and(|ms| ms > 500) {
            return Err("stagger_ms must be 0..=500 milliseconds".into());
        }
        let mut action = parse_click_action(&self.action)?;
        action.stagger_ms = self.stagger_ms;
        Ok(action)
    }

    /// Anything but `none`, without parsing: an invalid value still reaches
    /// the parse path and errors instead of being silently skipped.
    fn is_mapped(&self) -> bool {
        !self.action.trim().eq_ignore_ascii_case("none")
    }
}

/// A validated click/force action value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClickAction {
    /// Original string as written in config.
    pub raw: String,
    /// Selected binding timing; None preserves the applicable legacy path.
    pub stagger_ms: Option<u16>,
    /// Classified meaning.
    pub kind: ActionKind,
}

/// Meaning of a [`ClickAction`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ActionKind {
    /// No action and no haptic feedback.
    None,
    /// No keys sent, but haptic feedback still fires.
    Empty,
    /// One or more `+`-joined key/button names (lowercased, trimmed).
    Keys(Vec<String>),
}

/// Canonical representative for a key token: aliases resolving to the same
/// kernel code share one representative so [`ActionKind::is_same_action`]
/// compares wire identity, not spelling (`super+left` == `meta+left`,
/// `ctrl+c` == `control+c`). Single source is
/// [`crate::action_tokens::canonical_token`]; this wrapper preserves the
/// existing path. Tokens with distinct codes (`rctrl` vs `ctrl`,
/// `left` vs `left_arrow`, `pause` vs `pausecd`) intentionally keep
/// distinct representatives.
pub fn canonical_key_token(token: &str) -> &str {
    crate::action_tokens::canonical_token(token)
}

impl ActionKind {
    /// Wire-identity compare: key sets match as sets of canonical wire
    /// codes (order- and duplicate-insensitive, mirroring proxy same-level
    /// dedup: `left+ctrl`, `ctrl+left`, and `left+left+ctrl` all hold one
    /// `left` and one `ctrl`). Alias spellings resolving to the same code
    /// also merge (`super+left` == `meta+left`, `ctrl+c` == `control+c`),
    /// so alias-equivalent handoffs hold continuously instead of taking
    /// the release/repress path. `Empty == Empty`; `None` only equals
    /// `None` (a latched slide is never `None`, so handoffs only merge
    /// real holds).
    pub fn is_same_action(&self, other: &Self) -> bool {
        match (self, other) {
            (ActionKind::None, ActionKind::None) => true,
            (ActionKind::Empty, ActionKind::Empty) => true,
            (ActionKind::Keys(a), ActionKind::Keys(b)) => {
                a.iter()
                    .map(|k| canonical_key_token(k))
                    .collect::<std::collections::HashSet<_>>()
                    == b.iter()
                        .map(|k| canonical_key_token(k))
                        .collect::<std::collections::HashSet<_>>()
            }
            _ => false,
        }
    }
}

/// Parse a `click_*`/`force_*` value: `left|right|middle|back|forward|none`
/// `|empty` or `+`-joined key names (e.g. `ctrl+c`). Case-insensitive;
/// surrounding whitespace is ignored. Key names cover modifiers
/// (incl. right variants), nav/edit keys (`insert`, `print`, ...), media
/// keys (`playpause`/`playcd`/`pausecd`/`stop`/`next`/`prev`/`mute`/
/// `volumeup`/`volumedown`/`micmute`), browser keys (`browserback` /
/// `browserforward` — `back`/`forward` stay mouse buttons — plus `refresh`,
/// `homepage`, `search`, `favorites`, `bookmarks`, `www`), app keys
/// (`calc`, `mail`, `computer`, `player`, `screenlock`/`lock`), `a`-`z`,
/// `0`-`9`, and `f1`-`f24` (see [`crate::action_tokens::token_code`] for
/// codes and the deliberately-excluded list). Combos accept every known
/// key (e.g. `ctrl+refresh`). Returns a descriptive error naming
/// the offending key segment on failure.
pub fn parse_click_action(s: &str) -> std::result::Result<ClickAction, String> {
    let lowered = s.trim().to_lowercase();
    if lowered == "none" {
        return Ok(ClickAction {
            raw: s.to_string(),
            stagger_ms: None,
            kind: ActionKind::None,
        });
    }
    if lowered == "empty" {
        return Ok(ClickAction {
            raw: s.to_string(),
            stagger_ms: None,
            kind: ActionKind::Empty,
        });
    }
    if lowered.is_empty() {
        return Err(
            "empty click action (want left|right|middle|back|forward|none|empty|key-combo)"
                .to_string(),
        );
    }
    let mut keys = Vec::new();
    for part in lowered.split('+') {
        let key = part.trim();
        if key.is_empty() {
            return Err(format!("empty key segment in click action '{s}'"));
        }
        if !is_known_key(key) {
            return Err(format!("unknown key '{key}' in click action '{s}'"));
        }
        keys.push(key.to_string());
    }
    Ok(ClickAction {
        raw: s.to_string(),
        stagger_ms: None,
        kind: ActionKind::Keys(keys),
    })
}

/// Whether `name` (already lowercased + trimmed) is a valid key/button token
/// for a click action combo. Single source is
/// [`crate::action_tokens::is_known_token`]: accepts exactly what the
/// shared table maps (including dynamic `a`-`z`, `0`-`9`, `f1`-`f24`).
fn is_known_key(name: &str) -> bool {
    crate::action_tokens::is_known_token(name)
}

impl Config {
    /// Validate every user-facing value; each failure names the key and the
    /// accepted range/set.
    ///
    /// Syntax/range layer only: polling `1..=110` passes here while USB init
    /// needs `>= 16`, and extreme-but-in-range thresholds pass while being
    /// effectively unreachable. That hardware applicability is
    /// [`crate::init::check_usb_polling_usable`], shared by USB startup
    /// (via [`crate::daemon::validate_polling_rate`] /
    /// [`crate::init::polling_report`]) and doctor (via the doctor-facing
    /// [`crate::init::validate_config_for_usb`] wrapper) so the two can
    /// never diverge again.
    pub fn validate(&self) -> Result<()> {
        if self.schema_version != SCHEMA_VERSION {
            anyhow::bail!(
                "unsupported schema_version {} (want {SCHEMA_VERSION})",
                self.schema_version
            );
        }
        match self.log_level.as_str() {
            "debug" | "info" | "warn" | "error" => {}
            other => anyhow::bail!("invalid log_level '{other}' (want debug|info|warn|error)"),
        }
        if self.device.polling_rate == 0 || self.device.polling_rate > MAX_POLLING_HZ {
            anyhow::bail!(
                "invalid [device] polling_rate {} (want 1..={MAX_POLLING_HZ}; device max ~110 Hz)",
                self.device.polling_rate
            );
        }
        if self.click.sensitivity == 0 || self.click.sensitivity > MAX_BYTE_VALUE {
            anyhow::bail!(
                "invalid [click] sensitivity {} (want 1..={MAX_BYTE_VALUE})",
                self.click.sensitivity
            );
        }
        if self.click.margin > MAX_BYTE_VALUE {
            anyhow::bail!(
                "invalid [click] margin {} (want 0..={MAX_BYTE_VALUE})",
                self.click.margin
            );
        }
        if self.haptics.haptic > MAX_BYTE_VALUE {
            anyhow::bail!(
                "invalid [haptics] haptic {} (want 0..={MAX_BYTE_VALUE}, 0 = silent)",
                self.haptics.haptic
            );
        }
        if self.pointer.speed < MIN_SPEED || self.pointer.speed > MAX_SPEED {
            anyhow::bail!(
                "invalid [pointer] speed {} (want {MIN_SPEED}..={MAX_SPEED}, 100 = 1:1)",
                self.pointer.speed
            );
        }
        // It is logged when no such touchpad exists.
        anyhow::ensure!(
            !self.touchpad.device.contains(char::is_control),
            "invalid [touchpad] device (control characters)"
        );
        let output_rate = self.pointer.output_rate_hz.unwrap_or(0);
        anyhow::ensure!(
            output_rate == 0 || (MIN_OUTPUT_RATE_HZ..=MAX_OUTPUT_RATE_HZ).contains(&output_rate),
            "invalid [pointer] output_rate_hz {output_rate} (want \"auto\", 0 or {MIN_OUTPUT_RATE_HZ}..={MAX_OUTPUT_RATE_HZ} Hz)"
        );
        for (key, value) in [
            ("[click] click_1", &self.click.click_1),
            ("[click] click_2", &self.click.click_2),
            ("[click] click_3", &self.click.click_3),
            ("[click] click_4", &self.click.click_4),
            ("[click] click_5", &self.click.click_5),
            ("[force] force_1", &self.force.force_1),
            ("[force] force_2", &self.force.force_2),
            ("[force] force_3", &self.force.force_3),
            ("[force] force_4", &self.force.force_4),
            ("[force] force_5", &self.force.force_5),
            ("[slide] slide_1", &self.slide.slide_1),
            ("[slide] slide_2", &self.slide.slide_2),
            ("[slide] slide_3", &self.slide.slide_3),
            ("[slide] slide_4", &self.slide.slide_4),
            ("[slide] slide_5", &self.slide.slide_5),
            ("[gesture] tap_5", &self.gesture.tap_5),
            ("[gesture] pinch_in_5", &self.gesture.pinch_in_5),
            ("[gesture] pinch_out_5", &self.gesture.pinch_out_5),
        ] {
            value
                .parse()
                .map_err(|e| anyhow::anyhow!("invalid {key}: {e}"))?;
        }
        if !(MIN_TAP_TIME_MS..=MAX_TAP_TIME_MS).contains(&self.gesture.tap_time_ms) {
            anyhow::bail!(
                "invalid [gesture] tap_time_ms {} (want {MIN_TAP_TIME_MS}..={MAX_TAP_TIME_MS})",
                self.gesture.tap_time_ms
            );
        }
        if !(MIN_PINCH_DISTANCE_MM..=MAX_PINCH_DISTANCE_MM)
            .contains(&self.gesture.pinch_distance_mm)
        {
            anyhow::bail!(
                "invalid [gesture] pinch_distance_mm {} (want {MIN_PINCH_DISTANCE_MM}..={MAX_PINCH_DISTANCE_MM})",
                self.gesture.pinch_distance_mm
            );
        }
        for (table, map) in [
            ("[spoof.slide]", &self.spoof.slide),
            ("[spoof.click]", &self.spoof.click),
            ("[spoof.force]", &self.spoof.force),
        ] {
            for (real, virtual_n) in map {
                if !(1..=5).contains(real) {
                    anyhow::bail!("invalid {table}.{real} (want real count 1..=5)");
                }
                if *virtual_n > 5 {
                    anyhow::bail!(
                        "invalid {table}.{real} {virtual_n} (want 0..=5, 0 = passthrough)"
                    );
                }
            }
        }
        match self.force.transition_mode.as_str() {
            "continuous" | "cut" => {}
            other => {
                anyhow::bail!("invalid [force] transition_mode '{other}' (want continuous|cut)")
            }
        }
        for (fingers, mode) in &self.force.transitions {
            if !(1..=5).contains(fingers) {
                anyhow::bail!("invalid [force.transitions].{fingers} (want finger count 1..=5)");
            }
            if !matches!(mode.as_str(), "default" | "continuous" | "cut") {
                anyhow::bail!(
                    "invalid [force.transitions].{fingers} '{mode}' (want default|continuous|cut)"
                );
            }
        }
        if !matches!(self.force.release_mode.as_str(), "step" | "all") {
            anyhow::bail!(
                "invalid [force] release_mode '{}' (want step|all)",
                self.force.release_mode
            );
        }
        if !(MIN_SINGLE_RELEASE_MS..=MAX_SINGLE_RELEASE_MS)
            .contains(&self.haptics.single_release_ms)
        {
            anyhow::bail!(
                "invalid [haptics] single_release_ms {} (want {MIN_SINGLE_RELEASE_MS}..={MAX_SINGLE_RELEASE_MS})",
                self.haptics.single_release_ms
            );
        }
        if self.force.combo_stagger_ms > 500 {
            anyhow::bail!(
                "invalid [force] combo_stagger_ms {} (want 0..=500)",
                self.force.combo_stagger_ms
            );
        }
        if !(1..=MAX_BYTE_VALUE).contains(&self.force.direct_offset) {
            anyhow::bail!(
                "invalid [force] direct_offset {} (want 1..={MAX_BYTE_VALUE})",
                self.force.direct_offset
            );
        }
        if self.force.direct_rise > MAX_DIRECT_RISE {
            anyhow::bail!(
                "invalid [force] direct_rise {} (want 0..={MAX_DIRECT_RISE}, 0 = disabled)",
                self.force.direct_rise
            );
        }
        if self.force.force_offset > MAX_BYTE_VALUE {
            anyhow::bail!(
                "invalid [force] force_offset {} (want 0..={MAX_BYTE_VALUE}, 0 = disabled)",
                self.force.force_offset
            );
        }
        if let Some(h) = self.haptics.force_haptic {
            if h > MAX_BYTE_VALUE {
                anyhow::bail!(
                    "invalid [haptics] force_haptic {h} (want 0..={MAX_BYTE_VALUE}; \"click\" = same as haptic)"
                );
            }
        }
        let TouchpadConfig {
            press_pressure: press,
            release_pressure: release,
            force_pressure: force,
            haptic_strength: strength,
            ..
        } = self.touchpad;
        anyhow::ensure!(
            strength <= 100,
            "invalid [touchpad] haptic_strength {strength} (want 0..=100)"
        );
        if press == 0 {
            anyhow::ensure!(
                release == 0 && force == 0,
                "invalid [touchpad]: release_pressure and force_pressure need press_pressure"
            );
        } else {
            anyhow::ensure!(
                (1..press).contains(&release),
                "invalid [touchpad] release_pressure {release} (want 1..{press}, below press_pressure)"
            );
            anyhow::ensure!(
                force == 0 || force > press,
                "invalid [touchpad] force_pressure {force} (want 0 = off, or above press_pressure {press})"
            );
        }
        for (index, section) in self.trackpad.iter().enumerate() {
            // By number, to keep ids out of the journal.
            let number = index + 1;
            let ids = &section.id;
            anyhow::ensure!(
                !ids.is_empty()
                    && ids
                        .iter()
                        .all(|id| !id.trim().is_empty() && !id.contains(char::is_control)),
                "invalid id in [[trackpad]] number {number} (want an id or name as `ltd doctor` prints it)"
            );
            let alone = Self {
                pointer: section.pointer.clone(),
                click: section.click.clone(),
                haptics: section.haptics.clone(),
                force: section.force.clone(),
                slide: section.slide.clone(),
                gesture: section.gesture.clone(),
                spoof: section.spoof.clone(),
                ..Self::default()
            };
            alone
                .validate()
                .with_context(|| format!("in [[trackpad]] number {number}"))?;
        }
        Ok(())
    }

    /// Settings from the text of one file. All of it must be valid.
    pub fn parse(text: &str) -> Result<Self> {
        check_nesting(text)?;
        // Straight from the text, so that errors name the line.
        let config: Self = toml::from_str(text)?;
        config.checked(vec![toml::from_str(text)?])
    }

    /// Settings from several files, lowest priority first.
    pub fn from_layers(layers: Vec<toml::Table>) -> Result<Self> {
        if layers.is_empty() {
            return Ok(Self::default());
        }
        let mut merged = toml::Table::new();
        for layer in &layers {
            merge(&mut merged, layer.clone());
        }
        let config: Self = merged.try_into()?;
        config.checked(layers)
    }

    fn checked(mut self, layers: Vec<toml::Table>) -> Result<Self> {
        self.validate()?;
        if layers.iter().any(|layer| layer.contains_key("trackpad")) {
            self.layers = layers;
        }
        Ok(self)
    }

    /// The settings for one trackpad. In each file its `[[trackpad]]`
    /// sections replace the shared settings, and a later file replaces both.
    /// Within a file a hardware id beats a name, then the later section wins.
    pub fn for_trackpad(&self, pad: &PadId) -> Self {
        if self.layers.is_empty() {
            return self.clone();
        }
        let mut merged = toml::Table::new();
        for layer in &self.layers {
            for (_, part) in parts_for(layer, pad) {
                merge(&mut merged, part);
            }
        }
        // Cannot fail: every part was checked, and none depends on another.
        merged.try_into().unwrap_or_else(|_| {
            log::error!("config: ignoring [[trackpad]] sections that do not fit");
            Self {
                trackpad: Vec::new(),
                layers: Vec::new(),
                ..self.clone()
            }
        })
    }

    /// The ids of every `[[trackpad]]` section, lowest priority file first.
    pub fn trackpad_ids(&self) -> Vec<Vec<String>> {
        let sections = self.layers.iter().flat_map(trackpad_sections);
        sections.map(|(ids, _)| ids).collect()
    }

    /// Standard-level action for finger count `n` (`1..=5`).
    pub fn click_action(&self, n: u8) -> Result<ClickAction> {
        let raw = match n {
            1 => &self.click.click_1,
            2 => &self.click.click_2,
            3 => &self.click.click_3,
            4 => &self.click.click_4,
            5 => &self.click.click_5,
            _ => anyhow::bail!("finger count {n} out of range (want 1..=5)"),
        };
        raw.parse()
            .map_err(|e| anyhow::anyhow!("invalid [click] click_{n}: {e}"))
    }

    /// Force-level action for finger count `n` (`1..=5`).
    pub fn force_action(&self, n: u8) -> Result<ClickAction> {
        let raw = match n {
            1 => &self.force.force_1,
            2 => &self.force.force_2,
            3 => &self.force.force_3,
            4 => &self.force.force_4,
            5 => &self.force.force_5,
            _ => anyhow::bail!("finger count {n} out of range (want 1..=5)"),
        };
        raw.parse()
            .map_err(|e| anyhow::anyhow!("invalid [force] force_{n}: {e}"))
    }

    /// True when at least one `slide_N` maps an action (string-level
    /// check, no parse: anything but `none` — modulo case/whitespace —
    /// counts, including values that would fail validation, so an invalid
    /// value still reaches the parse path and errors instead of being
    /// silently skipped). The click machine uses this to skip slide
    /// selection entirely in the common all-`none` case.
    pub fn any_slide_mapped(&self) -> bool {
        [
            &self.slide.slide_1,
            &self.slide.slide_2,
            &self.slide.slide_3,
            &self.slide.slide_4,
            &self.slide.slide_5,
        ]
        .iter()
        .any(|s| s.is_mapped())
    }

    /// Slide-level action for finger count `n` (`1..=5`).
    pub fn slide_action(&self, n: u8) -> Result<ClickAction> {
        let raw = match n {
            1 => &self.slide.slide_1,
            2 => &self.slide.slide_2,
            3 => &self.slide.slide_3,
            4 => &self.slide.slide_4,
            5 => &self.slide.slide_5,
            _ => anyhow::bail!("finger count {n} out of range (want 1..=5)"),
        };
        raw.parse()
            .map_err(|e| anyhow::anyhow!("invalid [slide] slide_{n}: {e}"))
    }

    fn gesture_binding(&self, gesture: Gesture) -> &ActionBinding {
        match gesture {
            Gesture::Tap => &self.gesture.tap_5,
            Gesture::PinchIn => &self.gesture.pinch_in_5,
            Gesture::PinchOut => &self.gesture.pinch_out_5,
        }
    }

    /// True when `gesture` maps an action (anything but `none`).
    pub fn gesture_bound(&self, gesture: Gesture) -> bool {
        self.gesture_binding(gesture).is_mapped()
    }

    /// Action for `gesture`.
    pub fn gesture_action(&self, gesture: Gesture) -> Result<ClickAction> {
        self.gesture_binding(gesture)
            .parse()
            .map_err(|e| anyhow::anyhow!("invalid [gesture] {gesture:?} action: {e}"))
    }

    /// Raw spoof cell for (`status`, real count `n`): `0` = passthrough
    /// (omitted row). `status` is `slide`/`click`/`force`; anything else
    /// returns `0`. Values above 5 can only come from an unvalidated
    /// `Config` (validation rejects them): debug builds assert, release
    /// falls back to `0` (passthrough) rather than emitting a bogus count.
    pub fn spoof_cell(&self, status: &str, n: u8) -> u16 {
        let map = match status {
            "slide" => &self.spoof.slide,
            "click" => &self.spoof.click,
            "force" => &self.spoof.force,
            _ => return 0,
        };
        let cell = map.get(&n).copied().unwrap_or(0);
        if cell > 5 {
            debug_assert!(
                false,
                "spoof cell {cell} out of range (validate() must reject 6..)"
            );
            0
        } else {
            cell
        }
    }

    /// Virtual count the computer sees for (`status`, real count `n`):
    /// the spoof cell when set (`1..=5`), else the real count.
    pub fn spoofed_count(&self, status: &str, real: u8) -> u8 {
        let cell = self.spoof_cell(status, real);
        if (1..=5).contains(&cell) {
            cell as u8
        } else {
            real
        }
    }

    /// Count used for `*_N` action selection: the spoofed count when
    /// [`SpoofConfig::actions_follow_spoof`] is on, else the real count.
    pub fn select_count(&self, status: &str, real: u8) -> u8 {
        if self.spoof.actions_follow_spoof {
            self.spoofed_count(status, real)
        } else {
            real
        }
    }

    /// True when this force binding cuts level-1/slide keys first (`"cut"`, default);
    /// false is `"continuous"` (force keys join held click keys).
    pub fn is_cut_transition(&self, fingers: u8) -> bool {
        match self.force.transitions.get(&fingers).map(String::as_str) {
            None | Some("default") => self.force.transition_mode == "cut",
            Some(mode) => mode == "cut",
        }
    }

    /// True when the end of a force press ends the click under it (`"all"`).
    pub fn force_ends_click(&self) -> bool {
        self.force.release_mode == "all"
    }

    /// Whether the second pressure level is armed (`force_offset > 0`).
    pub fn force_enabled(&self) -> bool {
        self.force.force_offset > 0
    }

    /// Haptic strength for the force level: explicit `force_haptic` override,
    /// else the standard [`HapticsConfig::haptic`] value.
    pub fn effective_force_haptic(&self) -> u16 {
        self.haptics.force_haptic.unwrap_or(self.haptics.haptic)
    }
}

/// Env var naming the config file for contexts that cannot take `-c`
/// (udev/systemd one-shots run `ltd reconnect /dev/%I` with no room for
/// per-call flags). An explicit `-c` path always wins over this.
pub const CONFIG_ENV: &str = "LTD_CONFIG";

/// Config path from the environment, if set and non-empty.
pub fn config_path_from_env() -> Option<String> {
    std::env::var(CONFIG_ENV).ok().filter(|v| !v.is_empty())
}

/// Installed system config: final fallback before built-in defaults.
/// Shared by every entry point (`run`, `reconnect`, `resume`, `doctor`).
pub const SYSTEM_CONFIG_PATH: &str = "/etc/linux-trackpad-driver/config.toml";

/// Which selector chose the config path (shared selection matrix).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfigSourceKind {
    /// Explicit `-c`/`--config` flag.
    Explicit,
    /// Nonempty `$LTD_CONFIG`.
    Env,
    /// Installed system file ([`SYSTEM_CONFIG_PATH`]).
    Installed,
}

/// Selected config path plus which selector chose it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelectedConfigSource {
    pub path: String,
    pub kind: ConfigSourceKind,
}

/// Shared selection: explicit `-c` wins, else nonempty `$LTD_CONFIG`,
/// else the installed system file. Pure over its inputs so every entry
/// point resolves identically; [`load_selected_config`] reads the process
/// environment. An empty env value counts as unset.
pub fn select_config_source_with_installed(
    explicit: Option<&str>,
    env: Option<&str>,
    installed: &str,
) -> SelectedConfigSource {
    if let Some(path) = explicit {
        SelectedConfigSource {
            path: path.to_string(),
            kind: ConfigSourceKind::Explicit,
        }
    } else if let Some(path) = env.filter(|p| !p.is_empty()) {
        SelectedConfigSource {
            path: path.to_string(),
            kind: ConfigSourceKind::Env,
        }
    } else {
        SelectedConfigSource {
            path: installed.to_string(),
            kind: ConfigSourceKind::Installed,
        }
    }
}

/// Source label for a successfully selected file (shared with doctor).
pub fn loaded_config_source(path: &str) -> String {
    format!("{path}; on disk")
}

/// Source label when the env/installed file is missing and built-in
/// defaults apply (shared with doctor). Explicit files never fall back;
/// the `Explicit` arm is defensive only.
pub fn fallback_config_source(path: &str, kind: ConfigSourceKind) -> String {
    let selection = match kind {
        ConfigSourceKind::Env => "LTD_CONFIG",
        ConfigSourceKind::Installed => "installed",
        ConfigSourceKind::Explicit => "explicit",
    };
    format!("<built-in defaults>; {selection} config missing: {path}")
}

/// Read a config file: `Ok(None)` means truly absent (no directory entry,
/// not even a dangling symlink); `Err` means selected-but-broken (dangling
/// symlink, directory, permissions, other I/O). Shared by startup loading
/// and doctor so a dangling symlink errors everywhere instead of silently
/// falling back to defaults in one command and failing in another.
pub fn read_config_text(path: &str) -> std::io::Result<Option<String>> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            // A dangling symlink is a selected but broken config, not absence.
            match std::fs::symlink_metadata(path) {
                Err(missing) if missing.kind() == std::io::ErrorKind::NotFound => Ok(None),
                Ok(_) => Err(e),
                Err(other) => Err(other),
            }
        }
        Err(e) => Err(e),
    }
}

/// Load config for entry points and report the selected source, using the
/// shared selection matrix. A *missing* env/installed file falls back to
/// defaults (hotplug must keep working on machines with no system config
/// installed); a present-but-unparsable file is an error, as is a missing
/// explicit `-c` file. Returns `(config, source)` where `source` uses the
/// same labels doctor reports (`"<path>; on disk"` or
/// `"<built-in defaults>; <LTD_CONFIG|installed> config missing: <path>"`).
pub fn load_selected_config_with_installed(
    explicit: Option<&str>,
    env: Option<&str>,
    installed: &str,
) -> Result<(Config, String)> {
    let selected = select_config_source_with_installed(explicit, env, installed);
    match read_config_text(&selected.path) {
        Ok(None) if selected.kind != ConfigSourceKind::Explicit => Ok((
            Config::default(),
            fallback_config_source(&selected.path, selected.kind),
        )),
        Ok(text) => {
            let source = loaded_config_source(&selected.path);
            let text =
                text.with_context(|| format!("config '{}' does not exist", selected.path))?;
            let cfg = Config::parse(&text)
                .with_context(|| format!("parsing config '{}'", selected.path))?;
            Ok((cfg, source))
        }
        Err(e) => Err(anyhow::anyhow!(e).context(format!("reading config '{}'", selected.path))),
    }
}

/// Load config plus selected source for real entry points (process env +
/// installed system path). Every command logs/prints the returned source:
/// startup entries log it, doctor prints it as the on-disk file it
/// validated. The daemon layers a user file on top ([`crate::reload`]).
pub fn load_selected_config(explicit: Option<&str>) -> Result<(Config, String)> {
    load_selected_config_with_installed(
        explicit,
        config_path_from_env().as_deref(),
        SYSTEM_CONFIG_PATH,
    )
}

/// [`select_config_source_with_installed`] over the process environment.
pub fn selected_config_source(explicit: Option<&str>) -> SelectedConfigSource {
    select_config_source_with_installed(
        explicit,
        config_path_from_env().as_deref(),
        SYSTEM_CONFIG_PATH,
    )
}

/// Best-effort logging init. Call again to change the level: the logger
/// accepts everything and the global maximum does the filtering.
pub fn init_logging(level: &str) {
    let filter = match level {
        "debug" => log::LevelFilter::Debug,
        "warn" => log::LevelFilter::Warn,
        "error" => log::LevelFilter::Error,
        _ => log::LevelFilter::Info,
    };
    let _ = env_logger::Builder::new()
        .filter_level(log::LevelFilter::Debug)
        .format_timestamp_secs()
        .try_init();
    log::set_max_level(filter);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn minimal_toml(body: &str) -> String {
        format!("schema_version = 1\n{body}")
    }

    fn toml_in(section: &str, key: &str, value: &str) -> String {
        format!("schema_version = 1\n[{section}]\n{key} = {value}\n")
    }

    #[test]
    fn deep_nesting_is_an_error_not_a_stack_overflow() {
        // As much stack as the daemon has: debug builds of `toml` need more
        // than a test gets.
        let test = std::thread::Builder::new().stack_size(8 * 1024 * 1024);
        test.spawn(|| {
            // About as deep as `toml` lets a file be.
            let path = ["a"; 78].join(".");
            let deep = (0..78).fold("1".to_string(), |deep, _| format!("{{{path}={deep}}}"));
            for body in [
                format!("unknown = {deep}"),
                format!("pointer.output_rate_hz = {deep}"),
                format!("[[trackpad]]\nid = {deep}"),
            ] {
                let text = minimal_toml(&body);
                for error in [
                    Config::parse(&text).unwrap_err(),
                    crate::reload::parse_user_layer(&text, None).unwrap_err(),
                ] {
                    assert!(format!("{error:#}").contains("nested too deeply"));
                }
            }
        })
        .unwrap()
        .join()
        .unwrap();
        let deepest = "[[trackpad]]\nid = \"a\"\nclick.click_1 = { action = \"b\" }";
        Config::parse(&minimal_toml(deepest)).unwrap();
        // Only a value of the wrong type.
        let date = Config::parse(&minimal_toml("click.click_1 = 2026-01-01")).unwrap_err();
        assert!(!format!("{date:#}").contains("nested"));
    }

    fn layer(body: &str) -> toml::Table {
        toml::from_str(&minimal_toml(body)).unwrap()
    }

    fn pad(hardware: &str, name: &str) -> PadId {
        PadId {
            hardware: (!hardware.is_empty()).then(|| hardware.to_string()),
            name: name.to_string(),
        }
    }

    #[test]
    fn the_closest_trackpad_section_wins_within_a_file_and_a_later_file_over_both() {
        const SYSTEM: &str = r#"
            [pointer]
            speed = 10
            [click]
            click_3 = { action = "back", stagger_ms = 9 }
            [spoof.click]
            2 = 3
            [[trackpad]]
            id = ["other", "aa:BB"]
            pointer.speed = 30
            click.click_3 = "forward"
            spoof.click.4 = 1
            [[trackpad]]
            id = "Desk"
            pointer.speed = 20
            click.margin = 7
        "#;
        let speeds = |layers: &[&str]| {
            let config = Config::from_layers(layers.iter().map(|text| layer(text)).collect());
            let config = config.unwrap();
            [pad("AA:bb", "Desk"), pad("", "desk"), pad("cc", "Sofa")]
                .map(|pad| config.for_trackpad(&pad).pointer.speed)
        };
        assert_eq!(speeds(&[SYSTEM]), [30, 20, 10]);
        let same_name = "[[trackpad]]\nid = \"desk\"\npointer.speed = 21";
        assert_eq!(speeds(&[&format!("{SYSTEM}{same_name}")]), [30, 21, 10]);
        // The user's shared speed beats every section of the system file.
        let shared = "[pointer]\nspeed = 40";
        assert_eq!(speeds(&[SYSTEM, shared]), [40, 40, 40]);
        let own = format!("{shared}\n{same_name}");
        assert_eq!(speeds(&[SYSTEM, &own]), [21, 21, 40]);
        assert_eq!(speeds(&["", &own]), [21, 21, 40]);

        // Both sections apply, on top of what they leave alone.
        let config = Config::parse(&minimal_toml(SYSTEM)).unwrap();
        let both = config.for_trackpad(&pad("aa:bb", "Desk"));
        assert_eq!(both.click.margin, 7);
        assert_eq!(both.click.click_3, "forward".into(), "no old stagger");
        assert_eq!(both.spoof.click, [(2, 3), (4, 1)].into());
    }

    #[test]
    fn other_trackpads_do_not_notice_a_new_section() {
        let shared = "[pointer]\nspeed = 50\n";
        let plain = Config::parse(&minimal_toml(shared)).unwrap();
        let section = "[[trackpad]]\nid = \"desk\"\nhaptics.haptic = 9";
        let with = Config::parse(&minimal_toml(&format!("{shared}{section}"))).unwrap();
        assert_ne!(with, plain, "a change to apply");
        let sofa = pad("", "sofa");
        assert_eq!(with.for_trackpad(&sofa), plain.for_trackpad(&sofa));
        assert_eq!(with.for_trackpad(&pad("", "")), plain);
        assert_eq!(with.for_trackpad(&pad("", "desk")).haptics.haptic, 9);
    }

    #[test]
    fn a_trackpad_section_is_as_strict_as_the_rest() {
        for invalid in [
            "pointer.speed = 5",
            "id = []",
            "id = \" \"",
            "id = 5",
            "id = \"a\\nb\"",
            "id = \"a\"\npointer.speed = 0",
            "id = \"a\"\npointer.sped = 5",
            "id = \"a\"\nclick.click_1 = \"nope\"",
            "id = \"a\"\nenhanced_clicks = false",
            "id = \"a\"\ndevice.polling_rate = 90",
            "id = \"a\"\ntouchpad.device = \"auto\"",
        ] {
            let text = minimal_toml(&format!("[[trackpad]]\n{invalid}"));
            assert!(Config::parse(&text).is_err(), "{invalid}");
        }
        let error = Config::parse(&minimal_toml(
            "[[trackpad]]\nid = \"desk\"\npointer.speed = 0",
        ));
        let error = format!("{:#}", error.unwrap_err());
        assert!(
            error.contains("[[trackpad]] number 1") && error.contains("speed"),
            "{error}"
        );
        assert!(!error.contains("desk"), "{error}");
    }

    #[test]
    fn force_haptic_can_go_back_to_the_click_strength() {
        let system = layer("[haptics]\nhaptic = 4\nforce_haptic = 200");
        let user = layer("[haptics]\nforce_haptic = \"click\"");
        let config = Config::from_layers(vec![system, user]).unwrap();
        assert_eq!(config.effective_force_haptic(), 4);
        for invalid in ["\"clik\"", "256", "-1", "true"] {
            let text = toml_in("haptics", "force_haptic", invalid);
            assert!(Config::parse(&text).is_err(), "{invalid}");
        }
    }

    #[test]
    fn touchpad_is_off_by_default_and_its_pressures_are_ordered() {
        assert_eq!(Config::default().touchpad.device, "");
        let check = |table: &str| {
            toml::from_str::<Config>(&format!("schema_version = 1\n[touchpad]\n{table}"))
                .map_err(anyhow::Error::from)
                .and_then(|cfg| cfg.validate())
        };
        for valid in [
            "device = \"auto\"",
            "press_pressure = 60\nrelease_pressure = 40",
            "press_pressure = 600\nrelease_pressure = 1\nforce_pressure = 601",
            "haptic_strength = 0",
            "haptic_strength = 100",
        ] {
            check(valid).expect(valid);
        }
        for invalid in [
            "press_pressure = 60",
            "press_pressure = 60\nrelease_pressure = 60",
            "press_pressure = 60\nrelease_pressure = 40\nforce_pressure = 60",
            "release_pressure = 40",
            "force_pressure = 90",
            "press_pressure = -1",
            "haptic_strength = 101",
            "device = \"pad\\nforged line\"",
            "sensitivity = 30",
        ] {
            assert!(check(invalid).is_err(), "{invalid}");
        }
    }

    #[test]
    fn defaults_match_v1_spec() {
        let c = Config::default();
        assert_eq!(c.schema_version, 1);
        assert_eq!(c.log_level, "info");
        assert!(c.enhanced_clicks);
        assert_eq!(c.device.polling_rate, 110);
        assert_eq!(c.pointer.speed, 100);
        assert_eq!(c.click.sensitivity, 30);
        assert_eq!(c.click.margin, 5);
        assert_eq!(c.click.click_1.action, "left");
        assert_eq!(c.click.click_2.action, "right");
        assert_eq!(c.click.click_3.action, "middle");
        assert_eq!(c.click.click_4.action, "none");
        assert_eq!(c.click.click_5.action, "none");
        assert_eq!(c.haptics.haptic, 2);
        assert!(c.haptics.quiet_click);
        assert_eq!(c.haptics.force_haptic, None);
        assert!(!c.haptics.force_quiet_click);
        assert!(c.haptics.single_release_haptic);
        assert_eq!(c.force.force_offset, 0);
        for f in [
            &c.force.force_1,
            &c.force.force_2,
            &c.force.force_3,
            &c.force.force_4,
            &c.force.force_5,
        ] {
            assert_eq!(f.action, "none");
        }
        for s in [
            &c.slide.slide_1,
            &c.slide.slide_2,
            &c.slide.slide_3,
            &c.slide.slide_4,
            &c.slide.slide_5,
        ] {
            assert_eq!(s.action, "none");
        }
        assert!(c.spoof.slide.is_empty());
        assert!(c.spoof.click.is_empty());
        assert!(c.spoof.force.is_empty());
        assert!(!c.spoof.actions_follow_spoof);
        assert_eq!(c.force.transition_mode, "cut");
        assert!(c.is_cut_transition(1));
        c.validate().unwrap();
        assert!(!c.force_enabled());
        assert_eq!(c.effective_force_haptic(), 2);
    }

    #[test]
    fn schema_version_required_and_rejected_when_unknown() {
        // Missing version fails at parse (required field).
        let missing: std::result::Result<Config, _> = toml::from_str("enhanced_clicks = true\n");
        assert!(missing.is_err());
        // Wrong version parses but fails validation.
        for v in [0, 2, 99] {
            let cfg: Config = toml::from_str(&format!("schema_version = {v}\n")).unwrap();
            let err = cfg.validate().unwrap_err().to_string();
            assert!(err.contains("schema_version"), "v={v}: {err}");
        }
        let ok: Config = toml::from_str("schema_version = 1\n").unwrap();
        ok.validate().unwrap();
    }

    #[test]
    fn omission_equals_defaults() {
        let bare: Config = toml::from_str("schema_version = 1\n").unwrap();
        bare.validate().unwrap();
        assert_eq!(bare, Config::default());
        // Omitted tables fall back wholesale.
        let partial: Config =
            toml::from_str("schema_version = 1\n[click]\nsensitivity = 48\n").unwrap();
        partial.validate().unwrap();
        assert_eq!(partial.click.sensitivity, 48);
        assert_eq!(partial.click.margin, 5);
        assert_eq!(partial.click.click_1.action, "left");
        assert_eq!(partial.device.polling_rate, 110);
        assert_eq!(
            partial,
            Config {
                click: ClickConfig {
                    sensitivity: 48,
                    ..ClickConfig::default()
                },
                ..Config::default()
            }
        );
        // A `[haptics]` table without the key keeps the single release pulse.
        for (line, single) in [("", true), ("single_release_haptic = false", false)] {
            let cfg: Config = toml::from_str(&format!(
                "schema_version = 1\n[haptics]\nhaptic = 5\n{line}\n"
            ))
            .unwrap();
            assert_eq!(cfg.haptics.single_release_haptic, single, "{line}");
        }
    }

    #[test]
    fn nested_typo_rejected_everywhere() {
        // Top-level typo.
        assert!(toml::from_str::<Config>("schema_version = 1\nsensitivty = 30\n").is_err());
        // Section typos.
        for (section, key) in [
            ("device", "poling_rate"),
            ("pointer", "speeed"),
            ("click", "sensitivty"),
            ("click", "click_6"),
            ("haptics", "haptik"),
            ("force", "force_6"),
            ("force", "transition_modes"),
            ("slide", "slide_6"),
            ("spoof", "bogus"),
        ] {
            let text = format!("schema_version = 1\n[{section}]\n{key} = 1\n");
            assert!(
                toml::from_str::<Config>(&text).is_err(),
                "{section}.{key} must be rejected"
            );
        }
        // Nested binding object typo.
        let bad: std::result::Result<Config, _> = toml::from_str(
            "schema_version = 1\n[click]\nclick_1 = { action = \"left\", typo = 1 }\n",
        );
        assert!(bad.is_err());
        // Spoof sub-table typo.
        let bad: std::result::Result<Config, _> =
            toml::from_str("schema_version = 1\n[spoof.bogus]\n1 = 2\n");
        assert!(bad.is_err());
        // Legacy flat keys are gone (breaking, pre-v1): unknown field.
        for flat in [
            "schema_version = 1\nsensitivity = 30\n",
            "schema_version = 1\npolling_rate = 110\n",
            "schema_version = 1\nspoof_click_2 = 3\n",
        ] {
            assert!(
                toml::from_str::<Config>(flat).is_err(),
                "{flat:?} must fail"
            );
        }
    }

    #[test]
    fn rejects_bad_log_level() {
        let bad = Config {
            log_level: "verbose".into(),
            ..Config::default()
        };
        assert!(bad.validate().is_err());
    }

    #[test]
    fn rejects_polling_zero_and_above_cap() {
        for rate in [0, 111, 500, 65535] {
            let mut c = Config::default();
            c.device.polling_rate = rate;
            assert!(c.validate().is_err(), "rate {rate} must be rejected");
        }
        for rate in [1, 60, 110] {
            let mut c = Config::default();
            c.device.polling_rate = rate;
            assert!(c.validate().is_ok(), "rate {rate} must be accepted");
        }
    }

    #[test]
    fn rejects_sensitivity_outside_1_255() {
        for v in [0, 256, 1000] {
            let mut c = Config::default();
            c.click.sensitivity = v;
            assert!(c.validate().is_err(), "sensitivity {v} must be rejected");
        }
        for v in [1, 30, 64, 255] {
            let mut c = Config::default();
            c.click.sensitivity = v;
            assert!(c.validate().is_ok(), "sensitivity {v} must be accepted");
        }
    }

    #[test]
    fn rejects_margin_above_255() {
        let mut bad = Config::default();
        bad.click.margin = 256;
        assert!(bad.validate().is_err());
        let mut ok = Config::default();
        ok.click.margin = 0;
        assert!(ok.validate().is_ok());
    }

    #[test]
    fn rejects_haptic_above_255() {
        let mut bad = Config::default();
        bad.haptics.haptic = 300;
        assert!(bad.validate().is_err());
        let mut ok = Config::default();
        ok.haptics.haptic = 0;
        assert!(ok.validate().is_ok());
    }

    #[test]
    fn rejects_speed_outside_1_1000() {
        for v in [0, 1001, 10_000] {
            let mut c = Config::default();
            c.pointer.speed = v;
            assert!(c.validate().is_err(), "speed {v} must be rejected");
        }
        for v in [1, 100, 1000] {
            let mut c = Config::default();
            c.pointer.speed = v;
            assert!(c.validate().is_ok(), "speed {v} must be accepted");
        }
    }

    #[test]
    fn pointer_output_rate_defaults_to_auto_and_is_independent_of_usb_polling() {
        for rate in [0, 60, 240, 500] {
            let config: Config = toml::from_str(&format!(
                "schema_version = 1\n[device]\npolling_rate = 16\n[pointer]\noutput_rate_hz = {rate}"
            ))
            .unwrap();
            config.validate().unwrap();
            assert_eq!(config.pointer.output_rate_hz, Some(rate));
            assert_eq!(config.device.polling_rate, 16);
        }
        for rate in [1, 59, 501] {
            let mut config = Config::default();
            config.pointer.output_rate_hz = Some(rate);
            assert!(config
                .validate()
                .unwrap_err()
                .to_string()
                .contains("output_rate_hz"));
        }
        for auto in ["speed = 120", "output_rate_hz = \"auto\""] {
            let config: Config =
                toml::from_str(&format!("schema_version = 1\n[pointer]\n{auto}")).unwrap();
            config.validate().unwrap();
            assert_eq!(config.pointer.output_rate_hz, None, "{auto}");
        }
        for bad in ["\"fast\"", "-1", "true"] {
            let error = toml::from_str::<Config>(&format!(
                "schema_version = 1\n[pointer]\noutput_rate_hz = {bad}"
            ))
            .unwrap_err()
            .to_string();
            assert!(error.contains("\"auto\" or a whole number"), "{error}");
        }
    }

    #[test]
    fn gestures_are_off_by_default_and_validated() {
        let c = Config::default();
        assert!(Gesture::ALL.iter().all(|&g| !c.gesture_bound(g)));
        let c: Config = toml::from_str(
            "schema_version = 1\n[gesture]\ntap_5 = \"ctrl+w\"\npinch_in_5 = { action = \"super+left\", stagger_ms = 0 }",
        )
        .unwrap();
        c.validate().unwrap();
        assert!(c.gesture_bound(Gesture::Tap) && c.gesture_bound(Gesture::PinchIn));
        assert!(!c.gesture_bound(Gesture::PinchOut));
        assert_eq!(
            c.gesture_action(Gesture::PinchIn).unwrap().stagger_ms,
            Some(0)
        );
        for (key, value) in [
            ("tap_5", "\"bogus\""),
            ("pinch_in_5", "{ action = \"left\", stagger_ms = 501 }"),
            ("pinch_out_5", "\"\""),
            ("tap_time_ms", "99"),
            ("tap_time_ms", "1001"),
            ("pinch_distance_mm", "2"),
            ("pinch_distance_mm", "31"),
        ] {
            let bad: Config = toml::from_str(&toml_in("gesture", key, value)).unwrap();
            let err = bad.validate().unwrap_err().to_string();
            assert!(err.contains(&format!("[gesture] {key}")), "{key}: {err}");
        }
        assert!(toml::from_str::<Config>(&toml_in("gesture", "tap_4", "\"left\"")).is_err());
    }

    #[test]
    fn rejects_bad_click_values() {
        for bad_value in ["doubleclick", "ctrl++c", "ctrl+", "", "left click"] {
            let mut c = Config::default();
            c.click.click_1 = bad_value.into();
            assert!(
                c.validate().is_err(),
                "click_1 '{bad_value}' must be rejected"
            );
        }
    }

    #[test]
    fn accepts_click_buttons_and_key_combos() {
        for good in [
            "left",
            "right",
            "middle",
            "back",
            "forward",
            "none",
            "empty",
            "LEFT",
            "ctrl+c",
            "Shift + F5",
            "Shift + F15",
            "f13",
            "f24",
            "meta+space",
            "insert",
            "print",
            "volumeup",
            "volumedown",
            "micmute",
            "playpause",
            "playcd",
            "pausecd",
            "stop",
            "stopcd",
            "next",
            "nextsong",
            "prev",
            "previoussong",
            "browserback",
            "browser_back",
            "browserforward",
            "browser_forward",
            "refresh",
            "homepage",
            "search",
            "favorites",
            "bookmarks",
            "www",
            "calc",
            "mail",
            "computer",
            "player",
            "screenlock",
            "lock",
            "ctrl+refresh",
            "ctrl+playpause",
            "shift+browserback",
        ] {
            let mut c = Config::default();
            c.click.click_4 = good.into();
            assert!(c.validate().is_ok(), "click_4 '{good}' must be accepted");
        }
        let combo = parse_click_action("ctrl+c").unwrap();
        assert_eq!(
            combo.kind,
            ActionKind::Keys(vec!["ctrl".to_string(), "c".to_string()])
        );
        assert_eq!(parse_click_action("none").unwrap().kind, ActionKind::None);
        assert_eq!(parse_click_action("EMPTY").unwrap().kind, ActionKind::Empty);
    }

    #[test]
    fn same_action_compares_wire_identity() {
        let keys = |s: &str| parse_click_action(s).unwrap().kind;
        assert!(keys("left+ctrl").is_same_action(&keys("ctrl+left")));
        assert!(keys("left+left+ctrl").is_same_action(&keys("ctrl+left")));
        assert!(!keys("left+ctrl").is_same_action(&keys("left+shift")));
        assert!(!keys("left").is_same_action(&keys("left+ctrl")));
        assert!(keys("empty").is_same_action(&keys("EMPTY")));
        assert!(!keys("empty").is_same_action(&keys("left")));
        assert!(!keys("none").is_same_action(&keys("empty")));
    }

    #[test]
    fn same_action_agrees_with_shared_token_table() {
        // Shared-driven drift guarantee: group the shared token universe
        // by wire code. Same-code tokens merge (aliases, both directions);
        // different-code tokens never do. Adding a token to the shared
        // table extends this coverage automatically; no manual pair list.
        use crate::action_tokens::{all_known_tokens, token_code};
        let tokens = all_known_tokens();
        let kinds: Vec<ActionKind> = tokens
            .iter()
            .map(|t| parse_click_action(t).unwrap().kind)
            .collect();
        for (i, a) in tokens.iter().enumerate() {
            for (j, b) in tokens.iter().enumerate() {
                let same_wire = token_code(a) == token_code(b);
                assert_eq!(
                    kinds[i].is_same_action(&kinds[j]),
                    same_wire,
                    "comparison must agree with wire codes: '{a}' vs '{b}'"
                );
            }
        }
        // Combo-level semantics survive canonicalization: order- and
        // duplicate-insensitive, alias-aware.
        let keys = |s: &str| parse_click_action(s).unwrap().kind;
        assert!(keys("left+super").is_same_action(&keys("meta+left")));
        assert!(keys("ctrl+ctrl+c").is_same_action(&keys("control+c")));
        assert!(!keys("super+left").is_same_action(&keys("meta+right")));
        assert!(!keys("ctrl+c").is_same_action(&keys("ctrl+v")));
        // `None`/`Empty` keep their distinct identity.
        assert!(keys("empty").is_same_action(&keys("EMPTY")));
        assert!(!keys("empty").is_same_action(&keys("left")));
        assert!(!keys("none").is_same_action(&keys("empty")));
    }

    #[test]
    fn accepts_f13_through_f24_and_rejects_f25() {
        for n in 13..=24 {
            let name = format!("f{n}");
            assert!(parse_click_action(&name).is_ok(), "{name} must be accepted");
        }
        assert!(parse_click_action("f25").is_err());
        assert!(parse_click_action("f0").is_err());
    }

    #[test]
    fn rejects_bad_force_actions() {
        let mut c = Config::default();
        c.force.force_2 = "bogus-key".into();
        assert!(c.validate().is_err());
    }

    #[test]
    fn slide_actions_validate_like_click() {
        let mut bad = Config::default();
        bad.slide.slide_2 = "bogus-key".into();
        assert!(bad.validate().is_err());
        let mut ok = Config::default();
        ok.slide.slide_1 = "left".into();
        ok.slide.slide_2 = "ctrl+c".into();
        ok.slide.slide_3 = "empty".into();
        assert!(ok.validate().is_ok());
        assert_eq!(
            ok.slide_action(2).unwrap().kind,
            ActionKind::Keys(vec!["ctrl".to_string(), "c".to_string()])
        );
        assert_eq!(ok.slide_action(4).unwrap().kind, ActionKind::None);
        assert!(ok.slide_action(0).is_err());
        assert!(ok.slide_action(6).is_err());
    }

    #[test]
    fn any_slide_mapped_short_circuits_all_none() {
        assert!(!Config::default().any_slide_mapped());
        let mut mapped = Config::default();
        mapped.slide.slide_3 = "middle".into();
        assert!(mapped.any_slide_mapped());
        let mut noneish = Config::default();
        noneish.slide.slide_1 = " NONE ".into();
        assert!(!noneish.any_slide_mapped());
        let mut bad = Config::default();
        bad.slide.slide_1 = "bogus-key".into();
        assert!(bad.any_slide_mapped());
        let mut m = crate::clicks::ClickMachine::new();
        assert!(m
            .update(
                &[crate::apple_parse::FingerContact {
                    id: 1,
                    x: 0,
                    y: 0,
                    size: 10,
                    orientation: 0,
                    touch_major: 8,
                    touch_minor: 6,
                    pressure: 20,
                    contact: true,
                }],
                0,
                &bad
            )
            .is_err());
    }

    #[test]
    fn spoof_rows_have_one_spelling() {
        assert!(Config::parse(&minimal_toml("[spoof.click]\n2 = 1")).is_ok());
        for key in ["02", "\"+2\""] {
            let error = Config::parse(&minimal_toml(&format!("[spoof.click]\n{key} = 1")));
            assert!(format!("{:#}", error.unwrap_err()).contains("(write 2)"));
        }
    }

    #[test]
    fn rejects_spoof_outside_0_5() {
        for v in [6, 9, 255] {
            let mut spoof = SpoofConfig::default();
            spoof.click.insert(2, v);
            let c = Config {
                spoof,
                ..Config::default()
            };
            assert!(
                c.validate().is_err(),
                "spoof.click 2 = {v} must be rejected"
            );
        }
        for v in [0, 1, 3, 5] {
            let mut spoof = SpoofConfig::default();
            spoof.click.insert(2, v);
            spoof.slide.insert(1, v);
            spoof.force.insert(5, v);
            let c = Config {
                spoof,
                ..Config::default()
            };
            assert!(c.validate().is_ok(), "spoof = {v} must be accepted");
        }
        for bad_key in [0, 6, 255] {
            let mut spoof = SpoofConfig::default();
            spoof.click.insert(bad_key, 3);
            let c = Config {
                spoof,
                ..Config::default()
            };
            assert!(
                c.validate().is_err(),
                "spoof key {bad_key} must be rejected"
            );
        }
    }

    #[test]
    fn spoof_cells_default_passthrough() {
        let c = Config::default();
        assert_eq!(c.spoofed_count("click", 2), 2);
        assert_eq!(c.select_count("click", 2), 2);
        let mut spoof = SpoofConfig::default();
        spoof.click.insert(2, 3);
        let c = Config {
            spoof,
            ..Config::default()
        };
        c.validate().unwrap();
        assert_eq!(c.spoofed_count("click", 2), 3);
        assert_eq!(c.select_count("click", 2), 2);
        assert_eq!(c.spoofed_count("click", 1), 1);
        assert_eq!(c.spoofed_count("force", 2), 2);
        let c = Config {
            spoof: SpoofConfig {
                actions_follow_spoof: true,
                ..c.spoof.clone()
            },
            ..c
        };
        assert_eq!(c.select_count("click", 2), 3);
    }

    #[test]
    fn spoof_sparse_toml_omitted_is_passthrough() {
        let c: Config = toml::from_str(&minimal_toml(
            "[spoof.click]\n2 = 3\n[spoof.slide]\n2 = 3\n",
        ))
        .unwrap();
        c.validate().unwrap();
        assert_eq!(c.spoofed_count("click", 2), 3);
        assert_eq!(c.spoofed_count("click", 1), 1);
        assert_eq!(c.spoofed_count("slide", 2), 3);
        assert_eq!(c.spoofed_count("slide", 1), 1);
        assert_eq!(c.spoofed_count("force", 2), 2);
        assert!(!c.spoof.actions_follow_spoof);
        let c: Config = toml::from_str(&minimal_toml("[spoof.click]\n2 = 0\n")).unwrap();
        c.validate().unwrap();
        assert_eq!(c.spoofed_count("click", 2), 2);
        let c: Config = toml::from_str(&minimal_toml("[spoof.click]\n2 = 6\n")).unwrap();
        assert!(c.validate().is_err());
        let bad: std::result::Result<Config, _> =
            toml::from_str(&minimal_toml("[spoof.click]\nfoo = 3\n"));
        assert!(bad.is_err());
        let unknown: std::result::Result<Config, _> = toml::from_str(&minimal_toml(
            "[spoof.click]\n2 = 3\n[spoof.bogus]\n1 = 2\n",
        ));
        assert!(unknown.is_err());
        // New key parses both values (TOML-safe: parent first).
        for value in ["true", "false"] {
            let c: Config = toml::from_str(&minimal_toml(&format!(
                "[spoof]\nactions_follow_spoof = {value}\n"
            )))
            .unwrap();
            c.validate().unwrap();
            assert_eq!(c.spoof.actions_follow_spoof, value == "true");
        }
    }

    #[test]
    fn force_release_settings_validate() {
        for (line, ok) in [
            ("[force]\nrelease_mode = \"step\"", true),
            ("[force]\nrelease_mode = \"all\"", true),
            ("[force]\nrelease_mode = \"both\"", false),
            ("[haptics]\nhaptic = 2\nsingle_release_ms = 49", false),
            ("[haptics]\nhaptic = 2\nsingle_release_ms = 50", true),
            ("[haptics]\nhaptic = 2\nsingle_release_ms = 1000", true),
            ("[haptics]\nhaptic = 2\nsingle_release_ms = 1001", false),
        ] {
            let parsed = Config::parse(&format!("schema_version = 1\n{line}\n"));
            let valid = parsed.and_then(|cfg| cfg.validate());
            assert_eq!(valid.is_ok(), ok, "{line}");
        }
    }

    #[test]
    fn transition_mode_validates() {
        let c = Config::default();
        assert!(c.is_cut_transition(1));
        let mut continuous = Config::default();
        continuous.force.transition_mode = "continuous".into();
        assert!(continuous.validate().is_ok());
        assert!(!continuous.is_cut_transition(1));
        let mut cut = Config::default();
        cut.force.transition_mode = "cut".into();
        assert!(cut.validate().is_ok());
        assert!(cut.is_cut_transition(1));
        let mut bad = Config::default();
        bad.force.transition_mode = "restart".into();
        assert!(bad.validate().is_err());
        let mut bad = Config::default();
        bad.force.transition_mode = "CUT".into();
        assert!(bad.validate().is_err(), "mode is exact lowercase");
    }

    #[test]
    fn force_transition_overrides_validate() {
        let config = |rows| {
            Config::parse(&format!(
                "schema_version = 1\n[force]\ntransition_mode = \"continuous\"\n[force.transitions]\n{rows}"
            ))
        };
        let cfg = config("1 = \"cut\"\n5 = \"default\"").unwrap();
        assert!(cfg.is_cut_transition(1));
        assert!(!cfg.is_cut_transition(2));
        assert!(!cfg.is_cut_transition(5));
        for row in [
            "0 = \"cut\"",
            "6 = \"cut\"",
            "02 = \"cut\"",
            "2 = \"CUT\"",
            "2 = true",
        ] {
            assert!(config(row).is_err(), "{row}");
        }
    }

    #[test]
    fn combo_stagger_ms_defaults_and_validates() {
        assert_eq!(Config::default().force.combo_stagger_ms, 50);
        for ok in [0, 50, 500] {
            let mut c = Config::default();
            c.force.combo_stagger_ms = ok;
            assert!(c.validate().is_ok(), "{ok} must validate");
        }
        let mut bad = Config::default();
        bad.force.combo_stagger_ms = 501;
        assert!(bad.validate().is_err());
    }

    #[test]
    fn rejects_force_offset_and_haptic_out_of_range() {
        let mut bad = Config::default();
        bad.force.force_offset = 256;
        assert!(bad.validate().is_err());
        let mut bad = Config::default();
        bad.haptics.force_haptic = Some(999);
        assert!(bad.validate().is_err());
        let mut ok = Config::default();
        ok.force.force_offset = 0;
        ok.haptics.force_haptic = Some(0);
        assert!(ok.validate().is_ok());
    }

    #[test]
    fn force_override_fallback() {
        let c = Config::default();
        assert_eq!(c.effective_force_haptic(), c.haptics.haptic);
        let mut c = Config::default();
        c.haptics.haptic = 5;
        c.haptics.force_haptic = Some(9);
        c.validate().unwrap();
        assert_eq!(c.effective_force_haptic(), 9);
        let mut armed = Config::default();
        armed.force.force_offset = 20;
        assert!(armed.force_enabled());
    }

    #[test]
    fn force_threshold_value_single_source() {
        // Disabled stays silent.
        assert_eq!(force_threshold_value(30, 0), None);
        // Owner tune: 30 + 130 = 160.
        assert_eq!(force_threshold_value(30, 130), Some(160));
        // Clamps mirror the press path: sensitivity 0 -> 1, offset capped at 255.
        assert_eq!(force_threshold_value(0, 300), Some(1 + 255));
        // Unvalidated max never overflows: 255 + 255 = 510.
        assert_eq!(force_threshold_value(255, 255), Some(510));
    }

    #[test]
    fn click_and_force_accessors() {
        let c = Config::default();
        assert_eq!(
            c.click_action(1).unwrap().kind,
            ActionKind::Keys(vec!["left".to_string()])
        );
        assert_eq!(c.click_action(4).unwrap().kind, ActionKind::None);
        assert_eq!(c.force_action(5).unwrap().kind, ActionKind::None);
        assert!(c.click_action(0).is_err());
        assert!(c.click_action(6).is_err());
        assert!(c.force_action(6).is_err());
    }

    #[test]
    fn parses_full_sectioned_toml() {
        let text = minimal_toml(
            r#"
log_level = "debug"
enhanced_clicks = true
[device]
polling_rate = 90
[pointer]
speed = 120
[click]
sensitivity = 80
margin = 8
click_1 = "left"
click_2 = "ctrl+c"
click_3 = "middle"
click_4 = "back"
click_5 = "empty"
[haptics]
haptic = 7
quiet_click = true
force_haptic = 9
force_quiet_click = true
[force]
force_offset = 20
force_1 = "forward"
force_2 = "none"
force_3 = "none"
force_4 = "none"
force_5 = "none"
transition_mode = "cut"
combo_stagger_ms = 50
[slide]
slide_1 = "none"
"#,
        );
        let c: Config = toml::from_str(&text).unwrap();
        c.validate().unwrap();
        assert_eq!(c.log_level, "debug");
        assert_eq!(c.device.polling_rate, 90);
        assert!(c.enhanced_clicks);
        assert!(c.force_enabled());
        assert_eq!(c.effective_force_haptic(), 9);
        assert_eq!(
            c.click_action(2).unwrap().kind,
            ActionKind::Keys(vec!["ctrl".to_string(), "c".to_string()])
        );
    }

    #[test]
    fn parses_gesture_power_toml() {
        let text = minimal_toml(
            r#"
[click]
click_1 = "left"
[force]
force_offset = 20
force_1 = "left+super"
transition_mode = "cut"
[slide]
slide_1 = "left"
slide_2 = "ctrl+c"
[spoof.click]
2 = 3
[spoof.slide]
1 = 2
[spoof.force]
1 = 1
[spoof]
actions_follow_spoof = true
"#,
        );
        let c: Config = toml::from_str(&text).unwrap();
        c.validate().unwrap();
        assert_eq!(c.slide.slide_1.action, "left");
        assert_eq!(c.spoofed_count("click", 2), 3);
        assert_eq!(c.select_count("click", 2), 3);
        assert!(c.is_cut_transition(1));
    }

    fn binding_sections() -> Vec<(&'static str, &'static str)> {
        ["click", "force", "slide"]
            .into_iter()
            .flat_map(|level| (1..=5).map(move |n| (level, n)))
            .map(|(level, n)| {
                let name: &'static str = Box::leak(format!("{level}_{n}").into_boxed_str());
                (level, name)
            })
            .collect()
    }

    #[test]
    fn all_bindings_accept_objects_and_omission_equals_string() {
        for (section, name) in binding_sections() {
            for action in [
                "left",
                "super+left",
                "alt+f4",
                "control+right",
                "none",
                "empty",
            ] {
                let legacy: Config =
                    toml::from_str(&toml_in(section, name, &format!("\"{action}\""))).unwrap();
                let expanded: Config = toml::from_str(&toml_in(
                    section,
                    name,
                    &format!("{{ action = \"{action}\" }}"),
                ))
                .unwrap();
                legacy.validate().unwrap();
                expanded.validate().unwrap();
                assert_eq!(
                    legacy, expanded,
                    "{section}.{name}: omitted timing stays omitted"
                );
                for ms in [0, 50, 500] {
                    let timed: Config = toml::from_str(&toml_in(
                        section,
                        name,
                        &format!("{{ action = \"{action}\", stagger_ms = {ms} }}"),
                    ))
                    .unwrap();
                    timed.validate().unwrap();
                    let n: u8 = name.split_once('_').unwrap().1.parse().unwrap();
                    let parsed = match section {
                        "click" => timed.click_action(n),
                        "force" => timed.force_action(n),
                        _ => timed.slide_action(n),
                    }
                    .unwrap();
                    assert_eq!(parsed.stagger_ms, Some(ms), "{section}.{name}");
                    assert_eq!(parsed.kind, parse_click_action(action).unwrap().kind);
                }
            }
        }
    }

    #[test]
    fn bad_binding_objects_name_the_binding_and_problem() {
        for (section, name) in binding_sections() {
            for (value, problem) in [
                ("{}", "action"),
                ("{ stagger_ms = 50 }", "action"),
                ("{ action = 3 }", "string"),
                ("{ action = true }", "string"),
                ("{ action = [] }", "string"),
                ("{ action = \"left\", stagger_ms = -1 }", "u16"),
                ("{ action = \"left\", stagger_ms = 501 }", "0..=500"),
                ("{ action = \"left\", stagger_ms = 65536 }", "u16"),
                ("{ action = \"left\", stagger_ms = \"50\" }", "u16"),
                ("{ action = \"left\", stagger_ms = 1.5 }", "u16"),
                ("{ action = \"left\", stagger_ms = true }", "u16"),
                ("{ action = \"left\", stagger_ms = {} }", "u16"),
                ("{ action = \"left\", typo = 50 }", "unknown field"),
                ("{ action = \"ctrl++c\" }", "empty key"),
                ("{ action = \"bogus\" }", "unknown key"),
                ("{ action = \"\" }", "empty click"),
                ("50", "action string"),
                ("[]", "action string"),
            ] {
                let text = format!("schema_version = 1\n[{section}]\n{name} = {value}\n");
                let result = toml::from_str::<Config>(&text)
                    .map_err(anyhow::Error::from)
                    .and_then(|cfg| cfg.validate());
                let error = result.unwrap_err().to_string();
                assert!(error.contains(name), "missing binding: {error}");
                assert!(error.contains(problem), "missing {problem}: {error}");
            }
        }
    }

    #[test]
    fn documentation_examples_use_the_real_config_reader() {
        let doc = include_str!("../docs/CONFIG.md");
        for block in doc.split("```toml\n").skip(1) {
            let text = block.split("```").next().unwrap();
            let cfg: Config = toml::from_str(text).unwrap_or_else(|e| panic!("{text}: {e}"));
            cfg.validate().unwrap_or_else(|e| panic!("{text}: {e}"));
        }
    }

    #[test]
    fn shipped_default_toml_validates() {
        let _env_guard = crate::test_env::lock_env();
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/config/default.toml");
        let (cfg, source) = load_selected_config(Some(path)).unwrap();
        assert_eq!(cfg, Config::default());
        assert_eq!(source, format!("{path}; on disk"));
    }

    #[test]
    fn missing_installed_file_gives_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let absent = dir.path().join("absent-installed.toml");
        let absent = absent.to_str().unwrap();
        let (cfg, source) = load_selected_config_with_installed(None, None, absent).unwrap();
        assert_eq!(cfg, Config::default());
        assert_eq!(
            source,
            format!("<built-in defaults>; installed config missing: {absent}")
        );
    }

    #[test]
    fn env_config_propagates_non_default_values() {
        let _env_guard = crate::test_env::lock_env();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("ltd.toml");
        std::fs::write(
            &path,
            "schema_version = 1\nenhanced_clicks = true\n[device]\npolling_rate = 90\n",
        )
        .unwrap();
        let old = std::env::var(CONFIG_ENV).ok();
        unsafe { std::env::set_var(CONFIG_ENV, &path) };
        let (cfg, source) = load_selected_config(None).unwrap();
        match old {
            Some(v) => unsafe { std::env::set_var(CONFIG_ENV, v) },
            None => unsafe { std::env::remove_var(CONFIG_ENV) },
        }
        assert!(cfg.enhanced_clicks);
        assert_eq!(cfg.device.polling_rate, 90);
        assert_eq!(source, format!("{}; on disk", path.display()));
    }

    #[test]
    fn explicit_path_wins_over_env() {
        let _env_guard = crate::test_env::lock_env();
        let dir = tempfile::tempdir().unwrap();
        let env_path = dir.path().join("env.toml");
        let cli_path = dir.path().join("cli.toml");
        std::fs::write(&env_path, "schema_version = 1\nenhanced_clicks = true\n").unwrap();
        std::fs::write(&cli_path, "schema_version = 1\nenhanced_clicks = false\n").unwrap();
        let old = std::env::var(CONFIG_ENV).ok();
        unsafe { std::env::set_var(CONFIG_ENV, &env_path) };
        let (cfg, source) = load_selected_config(Some(cli_path.to_str().unwrap())).unwrap();
        match old {
            Some(v) => unsafe { std::env::set_var(CONFIG_ENV, v) },
            None => unsafe { std::env::remove_var(CONFIG_ENV) },
        }
        assert!(!cfg.enhanced_clicks);
        assert_eq!(source, format!("{}; on disk", cli_path.display()));
    }

    #[test]
    fn missing_env_file_falls_back_to_defaults() {
        let _env_guard = crate::test_env::lock_env();
        let old = std::env::var(CONFIG_ENV).ok();
        let missing = "/nonexistent-ltd-config-xyz.toml";
        unsafe { std::env::set_var(CONFIG_ENV, missing) };
        let (cfg, source) = load_selected_config(None).unwrap();
        match old {
            Some(v) => unsafe { std::env::set_var(CONFIG_ENV, v) },
            None => unsafe { std::env::remove_var(CONFIG_ENV) },
        }
        assert_eq!(cfg, Config::default());
        assert_eq!(
            source,
            format!("<built-in defaults>; LTD_CONFIG config missing: {missing}")
        );
    }

    #[test]
    fn missing_explicit_file_errors() {
        let _env_guard = crate::test_env::lock_env();
        assert!(load_selected_config(Some("/nonexistent-ltd-config-xyz.toml")).is_err());
    }

    #[test]
    fn invalid_file_values_fail_load() {
        let _env_guard = crate::test_env::lock_env();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("bad.toml");
        std::fs::write(&path, "schema_version = 1\n[device]\npolling_rate = 500\n").unwrap();
        assert!(load_selected_config(Some(path.to_str().unwrap())).is_err());
        let path = dir.path().join("badkey.toml");
        std::fs::write(
            &path,
            "schema_version = 1\n[click]\nclick_1 = \"frobnicate\"\n",
        )
        .unwrap();
        assert!(load_selected_config(Some(path.to_str().unwrap())).is_err());
    }

    #[test]
    fn shared_selection_matrix_explicit_env_installed() {
        // Flag > env > installed file. Empty env counts as unset.
        let selected =
            select_config_source_with_installed(Some("explicit"), Some("env"), "installed");
        assert_eq!(
            selected,
            SelectedConfigSource {
                path: "explicit".into(),
                kind: ConfigSourceKind::Explicit,
            }
        );
        let selected = select_config_source_with_installed(None, Some("env"), "installed");
        assert_eq!(
            selected,
            SelectedConfigSource {
                path: "env".into(),
                kind: ConfigSourceKind::Env,
            }
        );
        for env in [None, Some("")] {
            let selected = select_config_source_with_installed(None, env, "installed");
            assert_eq!(
                selected,
                SelectedConfigSource {
                    path: "installed".into(),
                    kind: ConfigSourceKind::Installed,
                }
            );
        }
    }

    #[test]
    fn startup_loading_follows_shared_selection_with_sources() {
        let dir = tempfile::tempdir().unwrap();
        let installed = dir.path().join("installed.toml");
        let installed = installed.to_str().unwrap();
        std::fs::write(
            installed,
            "schema_version = 1\n[device]\npolling_rate = 90\n",
        )
        .unwrap();
        let env_path = dir.path().join("env.toml");
        let env_path = env_path.to_str().unwrap();
        std::fs::write(
            env_path,
            "schema_version = 1\n[device]\npolling_rate = 60\n",
        )
        .unwrap();
        let explicit = dir.path().join("explicit.toml");
        let explicit = explicit.to_str().unwrap();
        std::fs::write(
            explicit,
            "schema_version = 1\n[device]\npolling_rate = 16\n",
        )
        .unwrap();
        // Explicit wins over env and installed; env wins over installed;
        // installed applies with no flag/env.
        for (exp, env, rate, path) in [
            (Some(explicit), Some(env_path), 16, explicit),
            (None, Some(env_path), 60, env_path),
            (None, None, 90, installed),
        ] {
            let (cfg, source) = load_selected_config_with_installed(exp, env, installed).unwrap();
            assert_eq!(cfg.device.polling_rate, rate);
            assert_eq!(source, format!("{path}; on disk"));
        }
        // Missing env/installed files fall back to defaults and name the
        // missing selector; an empty env falls through to installed.
        let missing = dir.path().join("missing.toml");
        let missing = missing.to_str().unwrap();
        let (cfg, source) =
            load_selected_config_with_installed(None, Some(missing), installed).unwrap();
        assert_eq!(cfg, Config::default());
        assert_eq!(
            source,
            format!("<built-in defaults>; LTD_CONFIG config missing: {missing}")
        );
        let absent = dir.path().join("absent-installed.toml");
        let absent = absent.to_str().unwrap();
        let (cfg, source) = load_selected_config_with_installed(None, None, absent).unwrap();
        assert_eq!(cfg, Config::default());
        assert_eq!(
            source,
            format!("<built-in defaults>; installed config missing: {absent}")
        );
        let (cfg, source) = load_selected_config_with_installed(None, Some(""), installed).unwrap();
        assert_eq!(cfg.device.polling_rate, 90);
        assert_eq!(source, format!("{installed}; on disk"));
        // Missing explicit files, dangling symlinks, and invalid content
        // are errors everywhere, never silent defaults.
        assert!(load_selected_config_with_installed(Some(missing), None, installed).is_err());
        std::os::unix::fs::symlink(dir.path().join("nowhere"), missing).unwrap();
        assert!(load_selected_config_with_installed(None, Some(missing), installed).is_err());
        assert!(load_selected_config_with_installed(Some(missing), None, installed).is_err());
        std::fs::remove_file(missing).unwrap();
        std::fs::write(
            missing,
            "schema_version = 1\n[device]\npolling_rate = 500\n",
        )
        .unwrap();
        assert!(load_selected_config_with_installed(None, Some(missing), installed).is_err());
        // A directory as the selected file errors (shared read semantic),
        // and an empty explicit path never falls back to defaults.
        let subdir = dir.path().join("adir");
        std::fs::create_dir(&subdir).unwrap();
        assert!(load_selected_config_with_installed(
            None,
            Some(subdir.to_str().unwrap()),
            installed
        )
        .is_err());
        assert!(load_selected_config_with_installed(Some(""), None, installed).is_err());
    }
}
