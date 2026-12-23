//! Fake touchpads for tests: a sysfs tree and a scripted event node.

use std::cell::Cell;
use std::collections::{BTreeMap, VecDeque};
use std::path::Path;
use std::sync::{Arc, Mutex};

use super::*;

/// Capabilities of one fake input device.
#[derive(Clone)]
pub(crate) struct Device {
    pub name: &'static str,
    /// `false` puts it under `/devices/virtual/`.
    pub physical: bool,
    pub id: [u16; 4],
    pub keys: Vec<u16>,
    pub abs: Vec<u16>,
    pub props: Vec<u16>,
    /// `FF_HAPTIC` is supported.
    pub haptic: bool,
    pub driver: &'static str,
}

/// I2C clickpad without pressure, five slots.
pub(crate) fn l0_device() -> Device {
    Device {
        name: "ELAN0001:00 04F3:3140 Touchpad",
        physical: true,
        id: [0x18, 0x04f3, 0x3140, 0x100],
        keys: vec![
            BTN_LEFT,
            BTN_TOOL_FINGER,
            BTN_TOOL_QUINTTAP,
            BTN_TOUCH,
            BTN_TOOL_DOUBLETAP,
            BTN_TOOL_TRIPLETAP,
            BTN_TOOL_QUADTAP,
        ],
        abs: vec![
            ABS_X,
            ABS_Y,
            ABS_MT_SLOT,
            ABS_MT_POSITION_X,
            ABS_MT_POSITION_Y,
            ABS_MT_TOOL_TYPE,
            ABS_MT_TRACKING_ID,
        ],
        props: vec![INPUT_PROP_POINTER, INPUT_PROP_BUTTONPAD],
        haptic: false,
        driver: "hid-multitouch",
    }
}

/// The same pad with a pressure and a touch size axis.
pub(crate) fn l1_device() -> Device {
    let mut device = l0_device();
    device.name = "SYNA0002:00 06CB:CE67 Touchpad";
    device.id = [0x18, 0x06cb, 0xce67, 0x100];
    device.abs.extend([ABS_MT_PRESSURE, ABS_MT_TOUCH_MAJOR]);
    device
}

/// A pad whose haptics the computer drives.
pub(crate) fn haptic_device() -> Device {
    let mut device = l1_device();
    device.props.push(INPUT_PROP_PRESSUREPAD);
    device.haptic = true;
    device
}

/// A MacBook's USB trackpad (`bcm5974`): no pressure per finger.
pub(crate) fn macbook_device() -> Device {
    let mut device = l0_device();
    device.name = "bcm5974";
    device.id = [0x03, 0x05ac, 0x0262, 0x111];
    device.abs.retain(|axis| *axis != ABS_MT_TOOL_TYPE);
    device
        .abs
        .extend([ABS_MT_TOUCH_MAJOR, ABS_MT_TOUCH_MINOR, ABS_MT_ORIENTATION]);
    device.driver = "bcm5974";
    device
}

fn bitmap(bits: &[u16]) -> String {
    let mut words = vec![0u64; usize::from(bits.iter().max().map_or(0, |bit| bit / 64)) + 1];
    for bit in bits {
        words[usize::from(bit / 64)] |= 1 << (bit % 64);
    }
    let words: Vec<String> = words.iter().rev().map(|word| format!("{word:x}")).collect();
    format!("{}\n", words.join(" "))
}

/// Lay out `<root>/eventN/device` for each device. Returns the class dir.
pub(crate) fn sysfs(root: &Path, devices: &[Device]) -> String {
    let class = root.join("class");
    for (n, device) in devices.iter().enumerate() {
        let parent = if device.physical { "pci0" } else { "virtual" };
        let dir = root.join(format!("devices/{parent}/input{n}"));
        for sub in ["capabilities", "id"] {
            std::fs::create_dir_all(dir.join(sub)).unwrap();
        }
        let write = |file: &str, text: String| std::fs::write(dir.join(file), text).unwrap();
        write("name", format!("{}\n", device.name));
        write("capabilities/key", bitmap(&device.keys));
        write("capabilities/abs", bitmap(&device.abs));
        write("properties", bitmap(&device.props));
        let force_feedback: &[u16] = if device.haptic { &[FF_HAPTIC] } else { &[] };
        write("capabilities/ff", bitmap(force_feedback));
        for (field, value) in ["bustype", "vendor", "product", "version"]
            .iter()
            .zip(device.id)
        {
            write(&format!("id/{field}"), format!("{value:04x}\n"));
        }
        std::fs::create_dir(dir.join("device")).unwrap();
        let driver = Path::new("../../bus/hid/drivers").join(device.driver);
        std::os::unix::fs::symlink(driver, dir.join("device/driver")).unwrap();
        let event = class.join(format!("event{n}"));
        std::fs::create_dir_all(&event).unwrap();
        std::os::unix::fs::symlink(&dir, event.join("device")).unwrap();
    }
    class.to_string_lossy().into_owned()
}

/// What `scan` says about one device.
pub(crate) fn pad_info(device: &Device) -> PadInfo {
    let dir = tempfile::tempdir().unwrap();
    let class = sysfs(dir.path(), std::slice::from_ref(device));
    scan(&class).pop().expect("a touchpad")
}

pub(crate) const X_MAX: i32 = 3200;
pub(crate) const Y_MAX: i32 = 1800;
pub(crate) const PRESSURE_MAX: i32 = 1023;

#[derive(Default)]
pub(crate) struct NodeState {
    /// One entry per read: events, or an errno.
    pub reads: VecDeque<Result<Vec<Event>, i32>>,
    /// Slot values by axis code, for state reads. Unset = 0, or -1 for the
    /// tracking id.
    pub slots: BTreeMap<u16, Vec<i32>>,
    pub current_slot: i32,
    pub keys_down: Vec<u16>,
    pub grabbed: bool,
    /// A finger lands just before the grab takes effect.
    pub touched_on_grab: bool,
}

/// Scripted event node.
#[derive(Clone)]
pub(crate) struct Node {
    pub state: Arc<Mutex<NodeState>>,
    pub slot_count: i32,
    pub resolution: i32,
    /// Pressure units per gram.
    pub per_gram: i32,
    pub state_reads: Arc<Mutex<Cell<usize>>>,
}

impl Node {
    pub fn new() -> Self {
        Self {
            state: Arc::default(),
            slot_count: 5,
            resolution: 31,
            per_gram: 0,
            state_reads: Arc::default(),
        }
    }

    pub fn push(&self, events: &[Event]) {
        let mut state = self.state.lock().unwrap();
        state.reads.push_back(Ok(events.to_vec()));
    }

    pub fn fail(&self, errno: i32) {
        self.state.lock().unwrap().reads.push_back(Err(errno));
    }
}

impl PadIo for Node {
    fn read_events(&mut self, out: &mut Vec<Event>) -> io::Result<()> {
        match self.state.lock().unwrap().reads.pop_front() {
            None => Err(io::ErrorKind::WouldBlock.into()),
            Some(Err(errno)) => Err(io::Error::from_raw_os_error(errno)),
            Some(Ok(events)) => {
                out.extend(events);
                Ok(())
            }
        }
    }

    fn slot_values(&self, code: u16, out: &mut [i32]) -> io::Result<()> {
        let state = self.state.lock().unwrap();
        out.fill(if code == ABS_MT_TRACKING_ID { -1 } else { 0 });
        if let Some(values) = state.slots.get(&code) {
            for (out, value) in out.iter_mut().zip(values) {
                *out = *value;
            }
        }
        Ok(())
    }

    fn axis(&self, code: u16) -> io::Result<libc::input_absinfo> {
        let (maximum, resolution) = match code {
            ABS_MT_SLOT => (self.slot_count - 1, 0),
            ABS_MT_POSITION_X => (X_MAX, self.resolution),
            ABS_MT_POSITION_Y => (Y_MAX, self.resolution),
            ABS_MT_PRESSURE => (PRESSURE_MAX, self.per_gram),
            _ => (15, 0),
        };
        if code == ABS_MT_SLOT {
            let reads = self.state_reads.lock().unwrap();
            reads.set(reads.get() + 1);
        }
        Ok(libc::input_absinfo {
            value: self.state.lock().unwrap().current_slot,
            minimum: 0,
            maximum,
            fuzz: 0,
            flat: 0,
            resolution,
        })
    }

    fn keys(&self) -> io::Result<[u8; KEY_BYTES]> {
        let mut keys = [0; KEY_BYTES];
        for key in &self.state.lock().unwrap().keys_down {
            keys[usize::from(key / 8)] |= 1 << (key % 8);
        }
        Ok(keys)
    }

    fn set_grab(&self, on: bool) -> io::Result<()> {
        let mut state = self.state.lock().unwrap();
        state.grabbed = on;
        if on && state.touched_on_grab {
            state.keys_down.push(BTN_TOUCH);
        }
        Ok(())
    }

    fn fd(&self) -> Option<RawFd> {
        None
    }
}

pub(crate) fn abs(code: u16, value: i32) -> Event {
    Event {
        kind: EV_ABS,
        code,
        value,
    }
}

pub(crate) fn key(code: u16, value: i32) -> Event {
    Event {
        kind: EV_KEY,
        code,
        value,
    }
}

pub(crate) fn syn() -> Event {
    Event {
        kind: EV_SYN,
        code: SYN_REPORT,
        value: 0,
    }
}

/// A finger landing in `slot`, without the touch key or the end of the frame.
pub(crate) fn land(slot: i32, tracking: i32, x: i32, y: i32) -> Vec<Event> {
    vec![
        abs(ABS_MT_SLOT, slot),
        abs(ABS_MT_TRACKING_ID, tracking),
        abs(ABS_MT_POSITION_X, x),
        abs(ABS_MT_POSITION_Y, y),
    ]
}
