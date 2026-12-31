//! Multitouch touchpads read through evdev (tiers L0, L1 and L2s).
//!
//! [`scan`] decides from sysfs which event nodes are touchpads this
//! driver can serve; it opens nothing, so `ltd doctor` can use it without
//! root. [`EvdevPad`] decodes one such node into [`TouchFrame`]s for the
//! shared proxy: Type B slots, `SYN_DROPPED` recovery, hover and palm
//! contacts, and the pad's own buttons.
//!
//! | Tier | Pressure axis | What works |
//! |------|---------------|------------|
//! | L0 | none | motion, physical click and its actions, slides, five-finger gestures, pointer speed, finger-count remapping |
//! | L1 | `ABS_MT_PRESSURE` | L0 plus pressure and force clicks once the user sets thresholds |
//! | L2s | `ABS_MT_PRESSURE` in grams | L1 plus haptics; clicks have a default force |
//!
//! Pressure is in the pad's own units and its range differs per pad, so
//! thresholds come only from `[touchpad]`, never from the Apple defaults. The
//! exception are pads whose haptics the computer drives (L2s, see
//! [`crate::haptic_pad`]): they measure real force, so they have a default.

use std::collections::VecDeque;
use std::io;
use std::os::unix::io::{AsRawFd, RawFd};
use std::path::Path;

use anyhow::{ensure, Context, Result};

use crate::apple_parse::{CapabilityTier, FingerContact, PressureUnits, TouchFrame, TouchSource};
use crate::clicks::{AxisRange, PadGeometry};
use crate::config::{PadId, TouchpadConfig};
use crate::discovery::{self, BUS_BLUETOOTH, BUS_USB, VID_APPLE_USB};
use crate::haptic_pad::{FF_HAPTIC, PRESS_GRAMS, RELEASE_GRAMS};
use crate::proxy::{
    PadMirror, ABS_MT_ORIENTATION, ABS_MT_POSITION_X, ABS_MT_POSITION_Y, ABS_MT_PRESSURE,
    ABS_MT_SLOT, ABS_MT_TOUCH_MAJOR, ABS_MT_TOUCH_MINOR, ABS_MT_TRACKING_ID, ABS_X, ABS_Y,
    BTN_LEFT, BTN_MIDDLE, BTN_RIGHT, BTN_TOOL_DOUBLETAP, BTN_TOOL_FINGER, BTN_TOOL_QUADTAP,
    BTN_TOOL_QUINTTAP, BTN_TOOL_TRIPLETAP, BTN_TOUCH, EV_ABS, EV_KEY, EV_SYN, INPUT_PROP_BUTTONPAD,
    INPUT_PROP_POINTER, SYN_REPORT,
};
use crate::schema::Abilities;

const SYN_DROPPED: u16 = 3;
const BTN_TOOL_PEN: u16 = 0x140;
const ABS_MT_WIDTH_MAJOR: u16 = 50;
const ABS_MT_WIDTH_MINOR: u16 = 51;
pub(crate) const ABS_MT_TOOL_TYPE: u16 = 55;
const ABS_MT_DISTANCE: u16 = 59;
const MT_TOOL_PALM: i32 = 2;
const INPUT_PROP_DIRECT: u16 = 1;
const INPUT_PROP_SEMI_MT: u16 = 3;
const INPUT_PROP_TOPBUTTONPAD: u16 = 4;
pub(crate) const INPUT_PROP_PRESSUREPAD: u16 = 7;

/// `TouchFrame::clicks` bits of a non-Apple pad.
pub const BUTTON_LEFT: u8 = 1;
pub const BUTTON_RIGHT: u8 = 2;
pub const BUTTON_MIDDLE: u8 = 4;
const BUTTONS: [(u16, u8); 3] = [
    (BTN_LEFT, BUTTON_LEFT),
    (BTN_RIGHT, BUTTON_RIGHT),
    (BTN_MIDDLE, BUTTON_MIDDLE),
];

/// Per-contact axes passed through unchanged when the pad has them.
const NATIVE_AXES: [u16; 7] = [
    ABS_MT_TOUCH_MAJOR,
    ABS_MT_TOUCH_MINOR,
    ABS_MT_WIDTH_MAJOR,
    ABS_MT_WIDTH_MINOR,
    ABS_MT_ORIENTATION,
    ABS_MT_TOOL_TYPE,
    ABS_MT_PRESSURE,
];

/// A MacBook trackpad has about 95 units per mm but reports no resolution.
/// From the ranges in the kernel's `bcm5974` and `applespi` drivers.
const MACBOOK_UNITS_PER_MM: i32 = 95;
/// Touch size at which a finger lands on a MacBook trackpad, and below which
/// it lifts. The pad also reports fingers just above it. Same as libinput's
/// `AttrTouchSizeRange` for these pads.
const MACBOOK_TOUCH_SIZE: (i32, i32) = (150, 130);

/// Buses of built-in touchpads: PCI, i8042 (PS/2), I2C, host, SPI, RMI.
const BUILT_IN_BUSES: [u16; 6] = [0x01, 0x11, 0x18, 0x19, 0x1c, 0x1d];

/// A touchpad found in sysfs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PadInfo {
    /// Event node name, `eventN`. Not stable across boots.
    pub event: String,
    /// Kernel device name, the user's selector.
    pub name: String,
    /// Bus, vendor, product, version.
    pub id: [u16; 4],
    pub has_pressure: bool,
    /// `hid-multitouch` ends touches the pad stopped reporting, a while later.
    pub kernel_lifts_late: bool,
    /// Apple's trackpad in a MacBook.
    pub is_macbook: bool,
    /// The kernel lets us play the click feedback.
    pub host_haptics: bool,
    /// Why this driver cannot serve the pad.
    pub unsupported: Option<String>,
    keys: Bitmap,
    abs: Bitmap,
    props: Bitmap,
}

impl PadInfo {
    /// Preserve the devices eligible for existing `device = "auto"` configs.
    pub fn is_builtin(&self) -> bool {
        self.is_macbook || BUILT_IN_BUSES.contains(&self.id[0])
    }

    /// The kernel can reuse an event number between discovery and open.
    pub fn verify_node(&self, file: &std::fs::File) -> Result<()> {
        let mut id = [0u16; 4];
        read_ioctl(file, 0x02, &mut id)?; // EVIOCGID
        let mut name = [0u8; 256];
        read_ioctl(file, 0x06, &mut name)?; // EVIOCGNAME
        let name = std::ffi::CStr::from_bytes_until_nul(&name)?;
        ensure!(
            id == self.id && name.to_bytes() == self.name.as_bytes(),
            "touchpad changed during discovery"
        );
        Ok(())
    }

    /// What the user's `[[trackpad]]` sections can call this touchpad.
    pub fn pad_id(&self) -> PadId {
        PadId {
            hardware: None,
            name: self.name.clone(),
        }
    }

    pub fn counts_five(&self) -> bool {
        self.max_fingers() == 5
    }

    pub fn max_fingers(&self) -> u8 {
        [
            (BTN_TOOL_QUINTTAP, 5),
            (BTN_TOOL_QUADTAP, 4),
            (BTN_TOOL_TRIPLETAP, 3),
            (BTN_TOOL_DOUBLETAP, 2),
        ]
        .into_iter()
        .find_map(|(key, count)| self.keys.has(key).then_some(count))
        .unwrap_or(1)
    }

    pub fn abilities(&self) -> Abilities {
        Abilities {
            is_apple: false,
            is_usb: false,
            has_pressure: self.has_pressure,
            has_haptics: self.host_haptics,
            is_clickpad: self.is_clickpad(),
            max_fingers: self.max_fingers(),
        }
    }

    /// The button is under the fingers. Like libinput, do not trust a missing
    /// property without a right button.
    pub fn is_clickpad(&self) -> bool {
        self.props.has(INPUT_PROP_BUTTONPAD) || !self.keys.has(BTN_RIGHT)
    }
}

/// Kernel capability bitmap: hex words, most significant first.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Bitmap(Vec<u64>);

impl Bitmap {
    fn read(path: &Path) -> Option<Self> {
        std::fs::read_to_string(path)
            .ok()?
            .split_whitespace()
            .rev()
            .map(|word| u64::from_str_radix(word, 16).ok())
            .collect::<Option<_>>()
            .map(Self)
    }

    fn has(&self, bit: u16) -> bool {
        self.0
            .get(usize::from(bit / 64))
            .is_some_and(|word| word >> (bit % 64) & 1 == 1)
    }
}

/// `/sys/class/input`, or `$LTD_INPUT_SYSFS` for tests.
pub fn input_sysfs_dir() -> String {
    std::env::var("LTD_INPUT_SYSFS").unwrap_or_else(|_| "/sys/class/input".to_string())
}

/// All touchpads under a sysfs input class dir, in event order. Touchscreens,
/// tablets, mice, virtual devices and the Apple trackpads that have their own
/// path are not touchpads for this purpose and are left out.
pub fn scan(input_root: &str) -> Vec<PadInfo> {
    let Ok(entries) = std::fs::read_dir(input_root) else {
        return Vec::new();
    };
    let mut events: Vec<String> = entries
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with("event"))
        .collect();
    discovery::sort_numerically(&mut events);
    events
        .iter()
        .filter_map(|event| classify(input_root, event))
        .collect()
}

fn classify(input_root: &str, event: &str) -> Option<PadInfo> {
    let device = std::fs::canonicalize(format!("{input_root}/{event}/device")).ok()?;
    let keys = Bitmap::read(&device.join("capabilities/key"))?;
    let abs = Bitmap::read(&device.join("capabilities/abs"))?;
    let props = Bitmap::read(&device.join("properties"))?;
    let id = |field: &str| {
        let text = std::fs::read_to_string(device.join("id").join(field)).ok()?;
        u16::from_str_radix(text.trim(), 16).ok()
    };
    let id = [
        id("bustype")?,
        id("vendor")?,
        id("product")?,
        id("version")?,
    ];
    let [bus, vendor, product, _] = id;
    let name = std::fs::read_to_string(device.join("name"))
        .ok()?
        .trim_end_matches('\n')
        .to_string();
    // Apple's only external USB trackpads have their own path, so USB means
    // built-in here. The `applespi` driver reports Synaptics as the vendor.
    let is_macbook = (vendor == VID_APPLE_USB && (bus == BUS_USB || BUILT_IN_BUSES.contains(&bus)))
        || (bus == 0x1c && name == "Apple SPI Touchpad");
    // BlueZ can expose Bluetooth HID devices through UHID. Never follow
    // our own uinput mirrors, even when they copy the Bluetooth bus ID.
    let path = device.to_string_lossy();
    let bluetooth_uhid = bus == BUS_BLUETOOTH && path.contains("/devices/virtual/misc/uhid/");
    if !keys.has(BTN_TOOL_FINGER)
        || keys.has(BTN_TOOL_PEN)
        || props.has(INPUT_PROP_DIRECT)
        || !(abs.has(ABS_X) || abs.has(ABS_MT_POSITION_X))
        || (path.contains("/devices/virtual/") && !bluetooth_uhid)
        || discovery::is_supported_trackpad(vendor, product)
    {
        return None;
    }
    let multitouch = [
        ABS_MT_SLOT,
        ABS_MT_TRACKING_ID,
        ABS_MT_POSITION_X,
        ABS_MT_POSITION_Y,
    ];
    let external = matches!(bus, BUS_USB | BUS_BLUETOOTH) && !is_macbook;
    let unsupported = if !external && !is_macbook && !BUILT_IN_BUSES.contains(&bus) {
        Some(format!("unsupported touchpad bus {bus:#04x}"))
    } else if external && (1..0x100).any(|key| keys.has(key)) {
        // Grabbing a shared node would swallow keys we do not forward.
        Some("the touchpad shares its event node with keyboard keys".to_string())
    } else if props.has(INPUT_PROP_SEMI_MT) {
        Some("it reports only the area around the fingers (semi-mt), not each finger".to_string())
    } else if !multitouch.iter().all(|&axis| abs.has(axis)) {
        Some("it does not report fingers in multitouch slots (type B protocol)".to_string())
    } else if !props.has(INPUT_PROP_POINTER) || !keys.has(BTN_TOUCH) || !keys.has(BTN_LEFT) {
        Some("it lacks the pointer property, touch key or left button of a touchpad".to_string())
    } else {
        None
    };
    let has_pressure = abs.has(ABS_MT_PRESSURE);
    let force_feedback = Bitmap::read(&device.join("capabilities/ff"));
    Some(PadInfo {
        event: event.to_string(),
        name,
        id,
        has_pressure,
        host_haptics: has_pressure
            && props.has(INPUT_PROP_PRESSUREPAD)
            && force_feedback.is_some_and(|ff| ff.has(FF_HAPTIC)),
        kernel_lifts_late: std::fs::read_link(device.join("device/driver"))
            .is_ok_and(|driver| driver.ends_with("hid-multitouch")),
        is_macbook,
        unsupported,
        keys,
        abs,
        props,
    })
}

/// One `input_event`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Event {
    pub kind: u16,
    pub code: u16,
    pub value: i32,
}

/// Bytes of the `EVIOCGKEY` bitmap (`KEY_MAX` is 0x2ff).
const KEY_BYTES: usize = 0x300 / 8;

/// Device access of [`EvdevPad`], replaced by a fixture in tests.
pub trait PadIo {
    /// Read queued events. `WouldBlock` when there are none.
    fn read_events(&mut self, out: &mut Vec<Event>) -> io::Result<()>;
    /// Current value of one multitouch axis for every slot.
    fn slot_values(&self, code: u16, out: &mut [i32]) -> io::Result<()>;
    /// Current value and description of one axis.
    fn axis(&self, code: u16) -> io::Result<libc::input_absinfo>;
    fn keys(&self) -> io::Result<[u8; KEY_BYTES]>;
    /// Take or release the exclusive grab. It belongs to the open file, so
    /// any clone of it can release it, and only its clones get events.
    fn set_grab(&self, on: bool) -> io::Result<()>;
    fn fd(&self) -> Option<RawFd>;
}

/// `_IOC(_IOC_READ, 'E', nr, size)`.
fn read_ioctl<T: ?Sized>(file: &std::fs::File, nr: u8, buffer: &mut T) -> io::Result<()> {
    let size = std::mem::size_of_val(buffer);
    let request = (2u64 << 30) | ((size as u64) << 16) | (u64::from(b'E') << 8) | u64::from(nr);
    // SAFETY: the request encodes the exact size of `buffer`, which the
    // kernel never exceeds.
    let ret = unsafe {
        libc::ioctl(
            file.as_raw_fd(),
            request as libc::c_ulong,
            std::ptr::from_mut(buffer).cast::<libc::c_void>(),
        )
    };
    if ret < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

impl PadIo for std::fs::File {
    fn read_events(&mut self, out: &mut Vec<Event>) -> io::Result<()> {
        // SAFETY: all-zero is a valid `input_event`.
        let mut buffer: [libc::input_event; 64] = unsafe { std::mem::zeroed() };
        // SAFETY: the kernel writes whole events, at most the buffer size.
        let read = unsafe {
            libc::read(
                self.as_raw_fd(),
                buffer.as_mut_ptr().cast(),
                std::mem::size_of_val(&buffer),
            )
        };
        match read {
            ..0 => Err(io::Error::last_os_error()),
            0 => Err(io::Error::from_raw_os_error(libc::ENODEV)),
            bytes => {
                let count = bytes as usize / std::mem::size_of::<libc::input_event>();
                out.extend(buffer[..count].iter().map(|event| Event {
                    kind: event.type_,
                    code: event.code,
                    value: event.value,
                }));
                Ok(())
            }
        }
    }

    fn slot_values(&self, code: u16, out: &mut [i32]) -> io::Result<()> {
        let mut request = vec![-1i32; out.len() + 1];
        request[0] = i32::from(code);
        read_ioctl(self, 0x0a, request.as_mut_slice())?;
        out.copy_from_slice(&request[1..]);
        Ok(())
    }

    fn axis(&self, code: u16) -> io::Result<libc::input_absinfo> {
        // SAFETY: all-zero is a valid `input_absinfo`.
        let mut info: libc::input_absinfo = unsafe { std::mem::zeroed() };
        read_ioctl(self, 0x40 + code as u8, &mut info)?;
        Ok(info)
    }

    fn keys(&self) -> io::Result<[u8; KEY_BYTES]> {
        let mut keys = [0; KEY_BYTES];
        read_ioctl(self, 0x18, &mut keys)?;
        Ok(keys)
    }

    fn set_grab(&self, on: bool) -> io::Result<()> {
        // SAFETY: EVIOCGRAB takes its argument by value.
        let ret = unsafe {
            libc::ioctl(
                self.as_raw_fd(),
                crate::proxy::eviocgrab_request() as libc::c_ulong,
                libc::c_int::from(on),
            )
        };
        if ret < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    fn fd(&self) -> Option<RawFd> {
        Some(self.as_raw_fd())
    }
}

fn key_down(keys: &[u8; KEY_BYTES], code: u16) -> bool {
    keys[usize::from(code / 8)] >> (code % 8) & 1 == 1
}

/// True when no finger is on the pad and none of its buttons is down.
pub fn is_idle<I: PadIo>(io: &I) -> io::Result<bool> {
    let keys = io.keys()?;
    // Slots the pad does not have keep the -1 of a lifted finger.
    let mut tracking = [-1; MAX_SLOTS];
    io.slot_values(ABS_MT_TRACKING_ID, &mut tracking)?;
    Ok(!key_down(&keys, BTN_TOUCH)
        && !BUTTONS.iter().any(|&(code, _)| key_down(&keys, code))
        && tracking.iter().all(|&id| id < 0))
}

/// Contact ids are 4-bit in the proxy, and a contact that replaces another one
/// in its slot needs an id of its own.
const CONTACT_IDS: u8 = 16;
/// Slots read. MacBook trackpads have 16; nobody has that many fingers.
const MAX_SLOTS: usize = CONTACT_IDS as usize - 1;
/// First and last multitouch axis kept per slot.
const MT_AXES: std::ops::RangeInclusive<u16> = ABS_MT_TOUCH_MAJOR..=ABS_MT_DISTANCE;
const MT_AXIS_COUNT: usize = (ABS_MT_DISTANCE - ABS_MT_TOUCH_MAJOR + 1) as usize;

#[derive(Debug, Clone, Copy)]
struct Slot {
    axes: [i32; MT_AXIS_COUNT],
    /// Proxy id of the current contact, new for every contact.
    id: u8,
    /// The contact was in a frame.
    reported: bool,
    /// The contact is a palm and no longer in frames.
    palm: bool,
}

impl Slot {
    fn get(&self, axis: u16) -> i32 {
        self.axes[usize::from(axis - MT_AXES.start())]
    }

    fn is_active(&self) -> bool {
        self.get(ABS_MT_TRACKING_ID) >= 0
    }
}

/// Pressure limits in the pad's own units.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Thresholds {
    press: i32,
    release: i32,
    force: Option<i32>,
}

/// Click-machine settings that go with the codes of [`Thresholds::code`].
pub const CODE_SENSITIVITY: u16 = 100;
pub const CODE_MARGIN: u16 = 50;
pub const CODE_FORCE_OFFSET: u16 = 100;

/// [`Thresholds::code`] of a click.
const PRESSED_CODE: u8 = 125;
/// [`Thresholds::code`] between release and press: changes nothing.
const HELD_CODE: u8 = 75;

impl Thresholds {
    /// The thresholds the user set, or else the default force if clicks are
    /// ours to give (`host_haptics`). `None` when they are off or outside the
    /// pad's range.
    fn from_config(
        cfg: &TouchpadConfig,
        pressure: Option<libc::input_absinfo>,
        host_haptics: bool,
    ) -> Option<Self> {
        let (mut press, mut release) = (cfg.press_pressure, cfg.release_pressure);
        if press == 0 && !host_haptics {
            return None;
        }
        let Some(range) = pressure else {
            log::warn!("touchpad: it has no pressure axis; press_pressure is inactive");
            return None;
        };
        if press == 0 {
            let Some(per_gram) = u32::try_from(range.resolution).ok().filter(|&r| r > 0) else {
                log::warn!("touchpad: it does not report the unit of its pressure; set press_pressure and release_pressure");
                return None;
            };
            press = per_gram.saturating_mul(PRESS_GRAMS);
            release = per_gram.saturating_mul(RELEASE_GRAMS);
        }
        let highest = press.max(cfg.force_pressure);
        if i64::from(highest) > i64::from(range.maximum)
            || i64::from(release) < i64::from(range.minimum)
        {
            log::warn!(
                "touchpad: the click pressures {release}..{highest} are outside this pad's range {}..={}; pressure clicks are inactive and the physical click works",
                range.minimum,
                range.maximum
            );
            return None;
        }
        Some(Self {
            press: press as i32,
            release: release as i32,
            force: (cfg.force_pressure > 0).then_some(cfg.force_pressure as i32),
        })
    }

    /// Sort a raw pressure into the bands the click machine tells apart. It
    /// only compares pressure with its press, release, force and force-release
    /// limits (100, 50, 200 and 150 with the `CODE_*` settings), so nothing
    /// is lost and pads may use any range. Force is released as far below its
    /// threshold as a click is, but never below the press threshold.
    fn code(&self, raw: i32) -> u8 {
        let force_release = self
            .force
            .map(|force| (force - (self.press - self.release)).max(self.press));
        match (self.force, force_release) {
            (Some(force), _) if raw >= force => 225,
            (_, Some(release)) if raw > release => 175,
            _ if raw >= self.press => PRESSED_CODE,
            _ if raw > self.release => HELD_CODE,
            _ => 0,
        }
    }
}

/// One touchpad node decoded into frames. Reads must go through the open file
/// that holds the grab, see [`PadIo::set_grab`].
pub struct EvdevPad<I> {
    io: I,
    geometry: PadGeometry,
    native_axes: Vec<u16>,
    has_palm: bool,
    has_distance: bool,
    /// Fingers count from [`MACBOOK_TOUCH_SIZE`] on.
    has_macbook_size: bool,
    /// Physical buttons that reach the desktop.
    buttons_passed: u8,
    clickpad: bool,
    /// Finger counts whose physical click runs an action, see
    /// [`EvdevPad::set_click_actions`].
    click_actions: [bool; 5],
    /// The current physical click runs an action. `None` = not clicked.
    action_click: Option<bool>,
    thresholds: Option<Thresholds>,
    slots: Vec<Slot>,
    current: usize,
    touching: bool,
    buttons: u8,
    queue: VecDeque<Event>,
    /// Read the whole state before trusting events again.
    resync: bool,
    last_id: u8,
}

impl<I: PadIo> EvdevPad<I> {
    /// Check the opened node and describe its virtual twin.
    pub fn new(io: I, info: &PadInfo, cfg: &TouchpadConfig) -> Result<(Self, PadMirror)> {
        let axis = |code: u16| {
            io.axis(code)
                .with_context(|| format!("reading axis {code} of '{}'", info.name))
        };
        let slot_count = axis(ABS_MT_SLOT)?.maximum + 1;
        let fingers = i32::from(info.max_fingers());
        ensure!(
            slot_count >= 2 && slot_count >= fingers,
            "it counts up to {fingers} fingers but tracks {slot_count}; this driver needs every finger tracked"
        );
        let (x, y) = (axis(ABS_MT_POSITION_X)?, axis(ABS_MT_POSITION_Y)?);
        ensure!(
            x.maximum > x.minimum
                && y.maximum > y.minimum
                && x.resolution >= 0
                && y.resolution >= 0
                && (x.resolution == 0) == (y.resolution == 0),
            "its position axes are not usable"
        );
        let native_axes: Vec<u16> = NATIVE_AXES
            .into_iter()
            .filter(|&code| info.abs.has(code))
            .collect();
        let pressure = info
            .has_pressure
            .then(|| axis(ABS_MT_PRESSURE))
            .transpose()?;
        let thresholds = Thresholds::from_config(cfg, pressure, info.host_haptics);

        let mut axes = vec![
            (ABS_X, x.minimum, x.maximum, x.resolution),
            (ABS_Y, y.minimum, y.maximum, y.resolution),
            (ABS_MT_SLOT, 0, 15, 0),
            (ABS_MT_TRACKING_ID, 0, 65535, 0),
            (ABS_MT_POSITION_X, x.minimum, x.maximum, x.resolution),
            (ABS_MT_POSITION_Y, y.minimum, y.maximum, y.resolution),
        ];
        for &code in &native_axes {
            let a = axis(code)?;
            axes.push((code, a.minimum, a.maximum, a.resolution));
        }
        // A clickpad's one button is under the fingers, so libinput works out
        // right and middle from them. With pressure clicks this driver does
        // that, as on the Apple pad, and sends them from a mouse node.
        let clickpad = info.is_clickpad();
        let mut props = vec![INPUT_PROP_POINTER];
        if thresholds.is_none() {
            props.extend(
                [
                    INPUT_PROP_BUTTONPAD,
                    INPUT_PROP_TOPBUTTONPAD,
                    INPUT_PROP_PRESSUREPAD,
                ]
                .into_iter()
                .filter(|&prop| info.props.has(prop)),
            );
        } else if clickpad {
            props.push(INPUT_PROP_BUTTONPAD);
        }
        let mut keys = vec![
            BTN_LEFT,
            BTN_TOOL_FINGER,
            BTN_TOOL_QUINTTAP,
            BTN_TOUCH,
            BTN_TOOL_DOUBLETAP,
            BTN_TOOL_TRIPLETAP,
            BTN_TOOL_QUADTAP,
        ];
        keys.extend(
            [BTN_RIGHT, BTN_MIDDLE]
                .into_iter()
                .filter(|&key| info.keys.has(key) || (thresholds.is_some() && !clickpad)),
        );
        let mirror = PadMirror {
            name: info.name.clone(),
            external: !info.is_builtin(),
            id: info.id,
            keys,
            axes,
            props,
        };

        if x.resolution == 0 && !info.is_macbook {
            log::info!("touchpad: it does not report its size, assuming 69x50 mm");
        }
        // Without a reported size, libinput assumes 69x50 mm too.
        let range = |a: &libc::input_absinfo, assumed_mm: i32| AxisRange {
            min: a.minimum,
            max: a.maximum,
            resolution: match a.resolution {
                0 if info.is_macbook => MACBOOK_UNITS_PER_MM,
                0 => (a.maximum.saturating_sub(a.minimum) / assumed_mm).max(1),
                known => known,
            },
        };
        let geometry = PadGeometry {
            x: range(&x, 69),
            y: range(&y, 50),
            // Smaller steps can come after a report without a change. With
            // `fuzz`, the kernel also holds back or shortens small ones.
            steady_step: (x.fuzz.max(2), y.fuzz.max(2)),
        };
        let mut lifted = Slot {
            axes: [0; MT_AXIS_COUNT],
            id: 0,
            reported: false,
            palm: false,
        };
        lifted.axes[usize::from(ABS_MT_TRACKING_ID - MT_AXES.start())] = -1;
        let pad = Self {
            geometry,
            has_palm: info.abs.has(ABS_MT_TOOL_TYPE),
            has_distance: info.abs.has(ABS_MT_DISTANCE),
            has_macbook_size: info.is_macbook && info.abs.has(ABS_MT_TOUCH_MAJOR),
            native_axes,
            // The same press would click twice, once by pressure.
            buttons_passed: if clickpad && thresholds.is_some() {
                0
            } else {
                BUTTON_LEFT | BUTTON_RIGHT | BUTTON_MIDDLE
            },
            clickpad,
            click_actions: [false; 5],
            action_click: None,
            thresholds,
            slots: vec![lifted; (slot_count as usize).min(MAX_SLOTS)],
            current: 0,
            touching: false,
            buttons: 0,
            queue: VecDeque::new(),
            resync: true,
            last_id: 0,
            io,
        };
        Ok((pad, mirror))
    }

    /// Finger counts, from one, whose physical click is reported as a firm
    /// press for the click machine instead of as the pad's button. Only for a
    /// clickpad without pressure clicks.
    pub fn set_click_actions(&mut self, counts: [bool; 5]) {
        if self.clickpad && self.thresholds.is_none() {
            self.click_actions = counts;
        }
    }

    pub fn geometry(&self) -> PadGeometry {
        self.geometry
    }

    /// The user's thresholds fit this pad: click, force and slide work.
    pub fn pressure_active(&self) -> bool {
        self.thresholds.is_some()
    }

    pub fn force_active(&self) -> bool {
        self.thresholds.is_some_and(|t| t.force.is_some())
    }

    /// Next id no slot is using, so that a contact replacing another one
    /// within a frame is not taken for it.
    fn fresh_id(&mut self) -> u8 {
        self.last_id = (1..=CONTACT_IDS)
            .map(|step| (self.last_id + step) % CONTACT_IDS)
            .find(|id| !self.slots.iter().any(|slot| slot.id == *id))
            .expect("more ids than slots");
        self.last_id
    }

    fn set_axis(&mut self, slot: usize, axis: u16, value: i32) {
        if slot >= self.slots.len() || !MT_AXES.contains(&axis) {
            return;
        }
        let palm_ended = axis == ABS_MT_TOOL_TYPE && value != MT_TOOL_PALM && self.slots[slot].palm;
        let new_contact = axis == ABS_MT_TRACKING_ID
            && value >= 0
            && value != self.slots[slot].get(ABS_MT_TRACKING_ID);
        if new_contact || palm_ended {
            let id = self.fresh_id();
            let slot = &mut self.slots[slot];
            slot.id = id;
            slot.reported = false;
            slot.palm = false;
        }
        self.slots[slot].axes[usize::from(axis - MT_AXES.start())] = value;
    }

    /// Replace the known state with the device's. Events already queued are
    /// older than that state, so they are dropped, and any that arrive while
    /// reading it mean reading it again.
    fn read_state(&mut self) -> io::Result<()> {
        self.queue.clear();
        self.drain()?;
        for _ in 0..8 {
            for axis in MT_AXES {
                if axis != ABS_MT_TRACKING_ID && !self.uses_axis(axis) {
                    continue;
                }
                let mut values = vec![0; self.slots.len()];
                self.io.slot_values(axis, &mut values)?;
                for (slot, value) in values.into_iter().enumerate() {
                    self.set_axis(slot, axis, value);
                }
            }
            self.current = usize::try_from(self.io.axis(ABS_MT_SLOT)?.value).unwrap_or(usize::MAX);
            let keys = self.io.keys()?;
            self.touching = key_down(&keys, BTN_TOUCH);
            self.buttons = BUTTONS
                .iter()
                .filter(|&&(code, _)| key_down(&keys, code))
                .fold(0, |bits, &(_, bit)| bits | bit);
            if !self.drain()? {
                self.resync = false;
                return Ok(());
            }
        }
        // Still changing: use this state and read it again next time.
        Ok(())
    }

    fn uses_axis(&self, axis: u16) -> bool {
        matches!(axis, ABS_MT_POSITION_X | ABS_MT_POSITION_Y)
            || (axis == ABS_MT_DISTANCE && self.has_distance)
            || self.native_axes.contains(&axis)
    }

    /// Discard queued events. Returns whether there were any.
    fn drain(&mut self) -> io::Result<bool> {
        let mut discarded = Vec::new();
        loop {
            let before = discarded.len();
            match self.io.read_events(&mut discarded) {
                Ok(()) if discarded.len() > before => {}
                Ok(()) => return Ok(before > 0),
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(before > 0),
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) => return Err(e),
            }
        }
    }

    fn frame(&mut self) -> TouchFrame {
        let mut fingers = Vec::new();
        for slot in &mut self.slots {
            // Hovering fingers have a slot but do not touch.
            if !self.touching
                || !slot.is_active()
                || slot.palm
                || (self.has_distance && slot.get(ABS_MT_DISTANCE) > 0)
            {
                continue;
            }
            if self.has_macbook_size {
                let (land, lift) = MACBOOK_TOUCH_SIZE;
                let size = slot.get(ABS_MT_TOUCH_MAJOR);
                if size < lift || (!slot.reported && size <= land) {
                    slot.reported = false;
                    continue;
                }
            }
            // Pass a contact on once more as it becomes a palm, so libinput
            // drops it instead of seeing a tap, and leave it out after that.
            slot.palm = self.has_palm && slot.get(ABS_MT_TOOL_TYPE) == MT_TOOL_PALM;
            if slot.palm && !slot.reported {
                continue;
            }
            slot.reported = true;
            fingers.push(FingerContact {
                id: slot.id,
                x: slot.get(ABS_MT_POSITION_X),
                y: slot.get(ABS_MT_POSITION_Y),
                size: 0,
                orientation: 0,
                touch_major: 0,
                touch_minor: 0,
                // A palm must neither click nor count as a light touch.
                pressure: self
                    .thresholds
                    .map_or(0, |t| t.code(slot.get(ABS_MT_PRESSURE)))
                    .min(if slot.palm { HELD_CODE } else { u8::MAX }),
                contact: true,
            });
        }
        let mut clicks = self.buttons & self.buttons_passed;
        if clicks & BUTTON_LEFT == 0 {
            self.action_click = None;
        } else {
            // Decided once: fingers may lift or land during the click.
            let action = *self.action_click.get_or_insert_with(|| {
                (1..=5).contains(&fingers.len()) && self.click_actions[fingers.len() - 1]
            });
            if action {
                clicks &= !BUTTON_LEFT;
                for finger in &mut fingers {
                    finger.pressure = PRESSED_CODE;
                }
            }
        }
        TouchFrame {
            fingers,
            clicks,
            timestamp_ms: 0,
        }
    }

    fn next_frame(&mut self) -> io::Result<Option<TouchFrame>> {
        loop {
            if self.resync {
                self.read_state()?;
                return Ok(Some(self.frame()));
            }
            while let Some(event) = self.queue.pop_front() {
                match (event.kind, event.code) {
                    (EV_SYN, SYN_REPORT) => return Ok(Some(self.frame())),
                    (EV_SYN, SYN_DROPPED) => {
                        log::debug!("touchpad: events lost, reading the pad's state");
                        self.resync = true;
                        break;
                    }
                    (EV_ABS, ABS_MT_SLOT) => {
                        self.current = usize::try_from(event.value).unwrap_or(usize::MAX);
                    }
                    (EV_ABS, axis) => self.set_axis(self.current, axis, event.value),
                    (EV_KEY, BTN_TOUCH) => self.touching = event.value != 0,
                    (EV_KEY, code) => {
                        for (button, bit) in BUTTONS {
                            if button == code {
                                self.buttons &= !bit;
                                self.buttons |= if event.value != 0 { bit } else { 0 };
                            }
                        }
                    }
                    _ => {}
                }
            }
            if self.resync {
                continue;
            }
            let mut events = Vec::new();
            match self.io.read_events(&mut events) {
                Ok(()) => self.queue.extend(events),
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(None),
                Err(e) => return Err(e),
            }
        }
    }
}

impl<I: PadIo> TouchSource for EvdevPad<I> {
    fn tier(&self) -> CapabilityTier {
        if self.native_axes.contains(&ABS_MT_PRESSURE) {
            CapabilityTier::L1a
        } else {
            CapabilityTier::L0
        }
    }

    fn pressure_units(&self) -> PressureUnits {
        PressureUnits::Arbitrary
    }

    fn poll_frame(&mut self) -> Result<Option<TouchFrame>> {
        // Any failure ends the session, which hands the pad back.
        self.next_frame()
            .map_err(|e| crate::pump::DisconnectError(format!("touchpad read: {e}")).into())
    }

    fn poll_fd(&self) -> Option<RawFd> {
        self.io.fd()
    }

    fn has_pending_frame(&self) -> bool {
        self.resync
            || self
                .queue
                .iter()
                .any(|event| event.kind == EV_SYN && matches!(event.code, SYN_REPORT | SYN_DROPPED))
    }

    fn native_axes(&self, contact: u8) -> Option<Vec<(u16, i32)>> {
        let mut active = self.slots.iter().filter(|slot| slot.is_active());
        let own = active.clone().find(|slot| slot.id == contact);
        // A spoofed contact looks like the first real one, but is no palm.
        let slot = own.or_else(|| active.find(|slot| !slot.palm))?;
        Some(
            self.native_axes
                .iter()
                .map(|&axis| match axis {
                    ABS_MT_TOOL_TYPE if own.is_none() => (axis, 0),
                    _ => (axis, slot.get(axis)),
                })
                .collect(),
        )
    }
}

#[cfg(test)]
pub(crate) mod fixture;
#[cfg(test)]
mod tests;
