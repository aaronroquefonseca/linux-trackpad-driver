//! Virtual uinput devices: ioctl layout, pointer/extras role split
//! ([`DualSink`]) and the [`RealUinput`] backend.

use std::sync::atomic::{AtomicBool, Ordering::SeqCst};

use super::*;

/// uinput ioctl numbers (linux/uinput.h, `_IOW('U', nr, int)` etc).
/// Computed here so tests pin the exact kernel layout without headers.
pub const UINPUT_IOCTL_BASE: u8 = b'U';
const fn iow(nr: u8, size: usize) -> u64 {
    (1u64 << 30) | ((size as u64) << 16) | ((UINPUT_IOCTL_BASE as u64) << 8) | (nr as u64)
}
const fn io(nr: u8) -> u64 {
    ((UINPUT_IOCTL_BASE as u64) << 8) | (nr as u64)
}
pub fn ui_set_evbit() -> u64 {
    iow(100, 4)
}
pub fn ui_set_keybit() -> u64 {
    iow(101, 4)
}
pub fn ui_set_absbit() -> u64 {
    iow(103, 4)
}
/// `UI_SET_RELBIT` = `_IOW('U', 102, int)`.
pub fn ui_set_relbit() -> u64 {
    iow(102, 4)
}
/// `UI_SET_PROPBIT` = `_IOW('U', 110, int)` (carries `INPUT_PROP_POINTER`).
pub fn ui_set_propbit() -> u64 {
    iow(110, 4)
}
pub fn ui_dev_setup() -> u64 {
    iow(3, std::mem::size_of::<UinputSetup>())
}
pub fn ui_abs_setup() -> u64 {
    iow(4, std::mem::size_of::<UinputAbsSetup>())
}
pub fn ui_dev_create() -> u64 {
    io(1)
}
pub fn ui_dev_destroy() -> u64 {
    io(2)
}

/// Virtual device identities (proxy nodes, not hardware claims). The
/// pointer node keeps the established name; extras rides alongside it
/// (old-service `Magic Trackpad Extras` parity).
pub const UINPUT_NAME: &str = "Linux Trackpad Driver";
pub const UINPUT_EXTRAS_NAME: &str = "Linux Trackpad Driver Extras";
pub const UINPUT_BUSTYPE: u16 = 0x03;
const BUS_VIRTUAL: u16 = 0x06;
const EV_REL: u16 = 0x02;
const REL_X: u16 = 0x00;
const REL_Y: u16 = 0x01;
const REL_WHEEL: u16 = 0x08;
pub const UINPUT_VENDOR: u16 = 0x05ac;
pub const UINPUT_PRODUCT: u16 = 0x0324;
pub const UINPUT_VERSION: u16 = 1;

/// Which of the two virtual nodes a [`RealUinput`] drives. The pointer
/// node is the touchpad (MT axes + touch bits + `BTN_LEFT` + the `POINTER` and
/// `BUTTONPAD` props); extras is the keyboard outlet (combo codes only, no
/// axes, no prop).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UinputRole {
    Pointer,
    Extras,
    /// Extras that is also a mouse, for buttons from actions. libinput takes
    /// any button of a clickpad for a press of the pad itself.
    MouseExtras,
}

/// Absolute axis ranges for the pointer node. Pressure/major/minor carry
/// the old-service normalized per-contact values (60/800/800, see
/// [`TOUCH_PRESSURE_NORM`]/[`TOUCH_SIZE_NORM`]) with `res == 0`
/// (arbitrary units, never grams/newtons); orientation emits `-(raw)`
/// so the range is the negated device range widened to ±32 (matches
/// old-service tolerance).
/// Positions use the old-service Trackpad2 dimensions WITH the
/// old-service physical density ([`POSITION_RES_X`]/[`POSITION_RES_Y`]):
/// libinput needs nonzero resolution to scale slot motion into cursor
/// motion. `ABS_X`/`ABS_Y` mirror the first touching contact (slot 0)
/// with the same ranges/density — the physical nodes advertise them and
/// libinput requires them for pointer classification. Touch major/minor
/// mirror the old-service 0..1020 axes.
/// Deviations from old, documented: pressure range 0..253 (not 0..255,
/// the kernel `absmax`) and resolution fixed at the 1:1 density (old
/// varies it with speed; speed here applies once, in software).
pub fn uinput_abs_setup() -> Vec<(u16, i32, i32, i32)> {
    vec![
        (ABS_X, -3678, 3934, POSITION_RES_X),
        (ABS_Y, -2478, 2587, POSITION_RES_Y),
        (ABS_MT_SLOT, 0, 15, 0),
        (ABS_MT_TRACKING_ID, 0, 65535, 0),
        (ABS_MT_POSITION_X, -3678, 3934, POSITION_RES_X),
        (ABS_MT_POSITION_Y, -2478, 2587, POSITION_RES_Y),
        (ABS_MT_PRESSURE, 0, 253, 0),
        (ABS_MT_TOUCH_MAJOR, 0, 1020, 0),
        (ABS_MT_TOUCH_MINOR, 0, 1020, 0),
        (ABS_MT_ORIENTATION, -32, 32, 0),
    ]
}

/// Which virtual node an event belongs on. [`split_route`] is the single
/// routing decision for the two-node layout (old-service parity: mouse
/// buttons ride the pointer node, keyboard codes ride extras).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SplitRoute {
    Pointer,
    Extras,
    Both,
}

/// Key codes that belong to a touchpad: exactly the old-service 9 (buttons +
/// touch classification). A clickpad has only `BTN_LEFT` of the buttons, see
/// [`pointer_keybits`]. No keyboard code may ever appear
/// here — the kernel classifies a node advertising `1..=255` as KEYBOARD
/// and libinput never drives a pointer from it (owner hardware 2026-10-16).
/// Pinned exact by test, including the regression pin (no `KEY_A..Z`).
pub const POINTER_KEYBITS: [u16; 9] = [
    BTN_LEFT,
    BTN_RIGHT,
    BTN_MIDDLE,
    BTN_TOOL_FINGER,
    BTN_TOOL_DOUBLETAP,
    BTN_TOOL_TRIPLETAP,
    BTN_TOOL_QUADTAP,
    BTN_TOOL_QUINTTAP,
    BTN_TOUCH,
];

/// Route one event to its node: `ABS` axes + the 9 pointer key codes go to
/// the pointer node, every other `KEY` code (combos, `back`/`forward`,
/// media, app keys) goes to extras, `SYN` fans out to both (each node is
/// independently framed). Event types other than these three are never
/// emitted; they default to extras.
pub fn split_route(ev_type: u16, code: u16) -> SplitRoute {
    match ev_type {
        EV_SYN => SplitRoute::Both,
        EV_ABS => SplitRoute::Pointer,
        EV_KEY if POINTER_KEYBITS.contains(&code) => SplitRoute::Pointer,
        _ => SplitRoute::Extras,
    }
}

/// Two-node emit handle: owns the pointer sink plus the extras sink and
/// routes every event via [`split_route`]. `is_ready` reflects the POINTER
/// node only — the touch path is the emit path grab safety depends on; an
/// extras-only failure retires that node and degrades to pointer-only output:
/// motion and the pad's own press keep working, on a clickpad other buttons do
/// not. `destroy` tears down BOTH nodes.
pub struct DualSink<P, E> {
    pointer: P,
    extras: E,
    buttons: Buttons,
    /// `BTN_LEFT` is down on `pointer`, so its release goes there too.
    pad_left: AtomicBool,
}

/// Which node of a [`DualSink`] gets the mouse buttons.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Buttons {
    /// All on the pointer, a pad with three buttons.
    Pointer,
    /// From actions on extras; the pointer keeps the pad's own press.
    PadOwn,
    /// On extras, but a press the desktop should treat as the pad's own goes
    /// to the pointer ([`UinputSink::press_pad`]).
    Clickpad,
}

impl<P, E> DualSink<P, E> {
    pub fn new(pointer: P, extras: E) -> Self {
        Self {
            pointer,
            extras,
            buttons: Buttons::Pointer,
            pad_left: AtomicBool::new(false),
        }
    }

    /// For a clickpad whose own press is passed on: `extras` is a
    /// [`UinputRole::MouseExtras`] node.
    pub fn with_mouse_extras(mut self) -> Self {
        self.buttons = Buttons::PadOwn;
        self
    }

    /// For a clickpad whose presses are all this driver's: `extras` is a
    /// [`UinputRole::MouseExtras`] node.
    pub fn with_clickpad(mut self) -> Self {
        self.buttons = Buttons::Clickpad;
        self
    }

    pub fn pointer(&self) -> &P {
        &self.pointer
    }

    pub fn extras(&self) -> &E {
        &self.extras
    }
}

impl<P: UinputSink, E: UinputSink> UinputSink for DualSink<P, E> {
    fn is_ready(&self) -> bool {
        self.pointer.is_ready()
    }

    fn emit(&self, ev_type: u16, code: u16, value: i32) -> Result<()> {
        let button = ev_type == EV_KEY && matches!(code, BTN_LEFT | BTN_RIGHT | BTN_MIDDLE);
        if code == BTN_LEFT && button && value == 0 && self.pad_left.swap(false, SeqCst) {
            return self.pointer.emit(ev_type, code, value);
        }
        let route = if self.buttons != Buttons::Pointer && button {
            SplitRoute::Extras
        } else {
            split_route(ev_type, code)
        };
        match route {
            SplitRoute::Pointer => self.pointer.emit(ev_type, code, value),
            SplitRoute::Extras => {
                self.emit_extras(ev_type, code, value);
                Ok(())
            }
            SplitRoute::Both => {
                let pointer = self.pointer.emit(ev_type, code, value);
                self.emit_extras(ev_type, code, value);
                pointer
            }
        }
    }

    fn sync(&self) -> Result<()> {
        let pointer = self.pointer.sync();
        // Flush the surviving extras node even if pointer delivery failed.
        if self.extras.is_ready() {
            self.handle_extras_result(self.extras.sync());
        }
        pointer
    }

    fn destroy(&self) {
        self.pad_left.store(false, SeqCst);
        self.pointer.destroy();
        self.extras.destroy();
    }

    fn clickpad_button(&self) -> Option<&dyn UinputSink> {
        (self.buttons == Buttons::PadOwn).then_some(&self.pointer as &dyn UinputSink)
    }

    fn hides_buttons(&self) -> bool {
        self.buttons == Buttons::Clickpad
    }

    fn press_pad(&self) -> Result<()> {
        if self.buttons != Buttons::Clickpad {
            return self.emit(EV_KEY, BTN_LEFT, 1);
        }
        self.pad_left.store(true, SeqCst);
        self.pointer.emit(EV_KEY, BTN_LEFT, 1)
    }
}

impl<P, E: UinputSink> DualSink<P, E> {
    fn emit_extras(&self, ev_type: u16, code: u16, value: i32) {
        if self.extras.is_ready() {
            self.handle_extras_result(self.extras.emit(ev_type, code, value));
        }
    }

    fn handle_extras_result(&self, result: Result<()>) {
        if let Err(error) = result {
            log::warn!("proxy: extras output failed; continuing pointer-only: {error:#}");
            self.extras.destroy();
        }
    }
}

/// Key bits for the POINTER node: the classification-safe codes
/// ([`POINTER_KEYBITS`], sorted) without right and middle, which libinput
/// ignores on a clickpad. Pinned exact by test.
pub fn pointer_keybits() -> Vec<u16> {
    let mut keys = POINTER_KEYBITS.to_vec();
    keys.retain(|key| ![BTN_RIGHT, BTN_MIDDLE].contains(key));
    keys.sort_unstable();
    keys
}

/// Key bits for the EXTRAS node: every keyboard code the click maps can
/// emit (`1..=255` covers letters/digits/modifiers/nav/media/app/F-keys;
/// the four above-255 codes cover `back`/`forward`/`favorites`/`player`).
/// `BTN_LEFT/RIGHT/MIDDLE` ([`UinputRole::MouseExtras`] adds them) and the
/// touch classification bits are deliberately absent. `EV_FF` is never set (no 2026 consumer).
pub fn extras_keybits() -> Vec<u16> {
    let mut keys: Vec<u16> = (1u16..=255).collect();
    for extra in [BTN_SIDE, BTN_EXTRA, 364, 387] {
        if !keys.contains(&extra) {
            keys.push(extra);
        }
    }
    keys.sort_unstable();
    keys
}

#[repr(C)]
pub(super) struct InputId {
    pub(super) bustype: u16,
    pub(super) vendor: u16,
    pub(super) product: u16,
    pub(super) version: u16,
}

#[repr(C)]
pub struct UinputSetup {
    pub(super) id: InputId,
    pub(super) name: [u8; 80],
    ff_effects_max: u32,
}

#[repr(C)]
struct InputAbsinfo {
    value: i32,
    minimum: i32,
    maximum: i32,
    fuzz: i32,
    flat: i32,
    resolution: i32,
}

#[repr(C)]
pub struct UinputAbsSetup {
    code: u16,
    filler: u16,
    absinfo: InputAbsinfo,
}

/// Description of a non-Apple pad's own node, repeated on the virtual one so
/// libinput and the desktop treat it like the original.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PadMirror {
    pub external: bool,
    pub name: String,
    /// Bus, vendor, product, version.
    pub id: [u16; 4],
    pub keys: Vec<u16>,
    /// Code, minimum, maximum, resolution.
    pub axes: Vec<(u16, i32, i32, i32)>,
    pub props: Vec<u16>,
}

/// Best-effort uinput sink with real device creation (`UI_DEV_SETUP` +
/// `UI_SET_EVBIT/KEYBIT/ABSBIT` + `UI_ABS_SETUP` + `UI_DEV_CREATE`).
/// One instance drives ONE virtual node ([`UinputRole`]); the daemon owns
/// a pointer instance plus an extras instance (see [`DualSink`]).
/// The pointer instance is created BEFORE grab; [`UinputSink::is_ready`]
/// gates attach on it. Never sets `EV_FF` (see [`pointer_evbits`]).
/// Emits are `input_event` writes once created; unavailable output is an error.
pub struct RealUinput {
    node: String,
    role: UinputRole,
    mirror: Option<PadMirror>,
    pub(super) fd: Mutex<Option<std::fs::File>>,
    pub(super) created: std::sync::atomic::AtomicBool,
    /// Staged `input_event` bytes, flushed as one `write(2)` per `sync()`
    /// (one frame = one syscall). Pre-create emits are dropped with an
    /// error, never buffered: without a node there is no consumer.
    staging: Mutex<Vec<u8>>,
}

/// Serialize one `input_event` (zeroed timestamps). Layout pinned by
/// test: `sec(8) usec(8) type(2) code(2) value(4)`, native-endian.
pub(super) fn encode_event(ev_type: u16, code: u16, value: i32) -> [u8; 24] {
    let mut b = [0u8; 24];
    b[16..18].copy_from_slice(&ev_type.to_ne_bytes());
    b[18..20].copy_from_slice(&code.to_ne_bytes());
    b[20..24].copy_from_slice(&value.to_ne_bytes());
    b
}

impl RealUinput {
    pub fn new(node: &str) -> Self {
        Self::with_role(node, UinputRole::Pointer)
    }

    /// Extras-node instance: keyboard outlet, no axes, no pointer prop.
    /// Shares the `/dev/uinput` path (one fd per virtual node).
    pub fn new_extras(node: &str) -> Self {
        Self::with_role(node, UinputRole::Extras)
    }

    /// Extras node of a clickpad, see [`UinputRole::MouseExtras`].
    pub fn new_mouse_extras(node: &str) -> Self {
        Self::with_role(node, UinputRole::MouseExtras)
    }

    /// Pointer-node instance that repeats a non-Apple pad's description.
    pub fn new_mirror(node: &str, mirror: PadMirror) -> Self {
        Self {
            mirror: Some(mirror),
            ..Self::new(node)
        }
    }

    fn with_role(node: &str, role: UinputRole) -> Self {
        Self {
            node: node.to_string(),
            role,
            mirror: None,
            fd: Mutex::new(None),
            created: std::sync::atomic::AtomicBool::new(false),
            staging: Mutex::new(Vec::new()),
        }
    }

    pub fn role(&self) -> UinputRole {
        self.role
    }

    pub fn is_created(&self) -> bool {
        self.created.load(std::sync::atomic::Ordering::SeqCst)
    }

    fn open_locked(
        guard: &mut Option<std::fs::File>,
        node: &str,
    ) -> Result<std::os::unix::io::RawFd> {
        use std::os::unix::io::AsRawFd;
        if guard.is_none() {
            let f = std::fs::OpenOptions::new()
                .write(true)
                .open(node)
                .map_err(|e| anyhow::anyhow!("opening uinput '{node}': {e}"))?;
            *guard = Some(f);
        }
        Ok(guard.as_ref().expect("just opened").as_raw_fd())
    }

    fn ioctl_ptr(fd: std::os::unix::io::RawFd, req: u64, arg: *mut libc::c_void) -> Result<()> {
        let ret = unsafe { libc::ioctl(fd, req as libc::c_ulong, arg) };
        if ret < 0 {
            let io = std::io::Error::last_os_error();
            return Err(anyhow::anyhow!(
                "uinput ioctl {req:#x} (struct ptr): {io}{}",
                Self::einval_hint(io.raw_os_error(), "UI_DEV_SETUP/UI_ABS_SETUP take a struct pointer; check struct size/layout vs linux/uinput.h")
            ));
        }
        Ok(())
    }

    /// `UI_SET_*BIT` take the bit number as an int VALUE (like the
    /// `evdev` crate's `ioctl_write_int!`), not a pointer. Passing
    /// `&val` makes the kernel read the pointer address as the bit
    /// number and fail the first ioctl (`UI_SET_EVBIT`) with `EINVAL`.
    fn ioctl_int(fd: std::os::unix::io::RawFd, req: u64, val: libc::c_int) -> Result<()> {
        let ret = unsafe { libc::ioctl(fd, req as libc::c_ulong, val) };
        if ret < 0 {
            let io = std::io::Error::last_os_error();
            return Err(anyhow::anyhow!(
                "uinput ioctl {req:#x} (int value {val}): {io}{}",
                Self::einval_hint(io.raw_os_error(), "UI_SET_*BIT take the bit number as int value, not a pointer; out-of-range bit or restricted /dev/uinput also give EINVAL")
            ));
        }
        Ok(())
    }

    pub(super) fn einval_hint(errno: Option<i32>, likely: &str) -> String {
        if errno == Some(libc::EINVAL) {
            format!("; likely cause: {likely}")
        } else {
            String::new()
        }
    }
}

/// One step of the virtual-node create sequence, in order.
/// `Bit` steps must go through the int-value ioctl; struct steps
/// through the pointer ioctl (pinned by test).
#[derive(Debug, PartialEq)]
pub(super) enum CreateOp {
    ExternalPhys,
    Bit(u64, libc::c_int),
    Abs(u16, i32, i32, i32),
    DevSetup,
    DevCreate,
}

impl RealUinput {
    /// Ordered create plan per role. Pointer: evbits → keybits →
    /// (absbit + abs-setup per axis) → propbit → dev-setup → dev-create.
    /// Matches the working `evdev` crate `VirtualDeviceBuilder` sequence
    /// (hardware-verified), plus `UI_SET_PROPBIT` for the pointer
    /// classification and to be a clickpad like the real trackpad: only then
    /// does libinput move the pointer with a second finger during a click and
    /// offer button areas. Extras: evbits → keybits →
    /// dev-setup → dev-create (no axes, no prop — a pure keyboard outlet).
    /// A single-node failure must not break the other: the daemon creates
    /// each role independently and continues pointer-only when extras
    /// fails (and vice versa on teardown, where both destroys always run).
    pub(super) fn create_plan_for(role: UinputRole) -> Vec<CreateOp> {
        match role {
            UinputRole::Pointer => Self::create_plan(
                pointer_evbits(),
                &pointer_keybits(),
                &uinput_abs_setup(),
                &[INPUT_PROP_POINTER, INPUT_PROP_BUTTONPAD],
            ),
            UinputRole::Extras => Self::create_plan(extras_evbits(), &extras_keybits(), &[], &[]),
            UinputRole::MouseExtras => {
                let mut evbits = extras_evbits();
                evbits.push(EV_REL);
                let mut keys = extras_keybits();
                keys.extend([BTN_LEFT, BTN_RIGHT, BTN_MIDDLE]);
                let mut plan = Self::create_plan(evbits, &keys, &[], &[]);
                // Never sent, but without the first two it would not count as a
                // mouse, and without a wheel libinput keeps a middle press for
                // scrolling until its release.
                let rel = [REL_X, REL_Y, REL_WHEEL]
                    .map(|code| CreateOp::Bit(ui_set_relbit(), libc::c_int::from(code)));
                plan.splice(0..0, rel);
                plan
            }
        }
    }

    pub(super) fn create_plan(
        evbits: Vec<u16>,
        keybits: &[u16],
        axes: &[(u16, i32, i32, i32)],
        props: &[u16],
    ) -> Vec<CreateOp> {
        let mut plan = Vec::new();
        for ev in evbits {
            plan.push(CreateOp::Bit(ui_set_evbit(), ev as libc::c_int));
        }
        for &key in keybits {
            plan.push(CreateOp::Bit(ui_set_keybit(), key as libc::c_int));
        }
        for &(code, mn, mx, res) in axes {
            plan.push(CreateOp::Bit(ui_set_absbit(), code as libc::c_int));
            plan.push(CreateOp::Abs(code, mn, mx, res));
        }
        for &prop in props {
            plan.push(CreateOp::Bit(ui_set_propbit(), prop as libc::c_int));
        }
        plan.push(CreateOp::DevSetup);
        plan.push(CreateOp::DevCreate);
        plan
    }

    fn run_plan(
        fd: std::os::unix::io::RawFd,
        plan: &[CreateOp],
        setup: &UinputSetup,
    ) -> Result<()> {
        for op in plan {
            match *op {
                // UI_SET_PHYS lets udev recognize external mirrors without
                // changing the name used by desktop settings.
                CreateOp::ExternalPhys => Self::ioctl_ptr(
                    fd,
                    iow(108, std::mem::size_of::<*const libc::c_char>()),
                    c"linux-trackpad-driver/external".as_ptr().cast_mut().cast(),
                )?,
                CreateOp::Bit(req, val) => Self::ioctl_int(fd, req, val)?,
                CreateOp::Abs(code, mn, mx, res) => {
                    let abs = UinputAbsSetup {
                        code,
                        filler: 0,
                        absinfo: InputAbsinfo {
                            value: 0,
                            minimum: mn,
                            maximum: mx,
                            fuzz: 0,
                            flat: 0,
                            resolution: res,
                        },
                    };
                    Self::ioctl_ptr(
                        fd,
                        ui_abs_setup(),
                        (&abs as *const UinputAbsSetup).cast_mut().cast(),
                    )?;
                }
                CreateOp::DevSetup => Self::ioctl_ptr(
                    fd,
                    ui_dev_setup(),
                    (setup as *const UinputSetup).cast_mut().cast(),
                )?,
                CreateOp::DevCreate => Self::ioctl_ptr(fd, ui_dev_create(), std::ptr::null_mut())?,
            }
        }
        Ok(())
    }

    /// Create the virtual node. Idempotent; fails gracefully without
    /// hardware/`/dev/uinput` (caller logs + stays passthrough). A
    /// mid-sequence failure closes the fd instead of leaking a
    /// half-configured node: the next `create()` starts clean.
    pub fn create(&self) -> Result<()> {
        if self.is_created() {
            return Ok(());
        }
        let mut guard = self.fd.lock().unwrap_or_else(|e| e.into_inner());
        let fd = Self::open_locked(&mut guard, &self.node)?;
        let r = self.create_on(fd);
        if r.is_err() {
            *guard = None;
        } else {
            self.created
                .store(true, std::sync::atomic::Ordering::SeqCst);
            log::info!(
                "proxy: uinput node {} created ({})",
                self.node,
                self.device_name()
            );
        }
        r
    }

    #[cfg(test)]
    pub(crate) fn fd_open(&self) -> bool {
        self.fd.lock().unwrap_or_else(|e| e.into_inner()).is_some()
    }

    fn device_name(&self) -> &str {
        match (&self.mirror, self.role) {
            (Some(mirror), _) => &mirror.name,
            (None, UinputRole::Pointer) => UINPUT_NAME,
            (None, UinputRole::Extras | UinputRole::MouseExtras) => UINPUT_EXTRAS_NAME,
        }
    }

    fn create_on(&self, fd: std::os::unix::io::RawFd) -> Result<()> {
        let (setup, plan) = self.description();
        Self::run_plan(fd, &plan, &setup)
    }

    /// Identity and create plan of this node.
    pub(super) fn description(&self) -> (UinputSetup, Vec<CreateOp>) {
        let [bustype, vendor, product, version] = self.mirror.as_ref().map_or(
            [
                match self.role {
                    // A mouse on the USB bus would switch the touchpad off
                    // for users who disable it while a mouse is connected.
                    UinputRole::MouseExtras => BUS_VIRTUAL,
                    _ => UINPUT_BUSTYPE,
                },
                UINPUT_VENDOR,
                UINPUT_PRODUCT,
                UINPUT_VERSION,
            ],
            |mirror| mirror.id,
        );
        let mut setup = UinputSetup {
            id: InputId {
                bustype,
                vendor,
                product,
                version,
            },
            name: [0u8; 80],
            ff_effects_max: 0,
        };
        let name = self.device_name().as_bytes();
        let n = name.len().min(79);
        setup.name[..n].copy_from_slice(&name[..n]);
        let plan = match &self.mirror {
            Some(mirror) => {
                let mut plan =
                    Self::create_plan(pointer_evbits(), &mirror.keys, &mirror.axes, &mirror.props);
                if mirror.external {
                    plan.insert(0, CreateOp::ExternalPhys);
                }
                plan
            }
            None => Self::create_plan_for(self.role),
        };
        (setup, plan)
    }

    /// `write_all` completes partial writes, retries EINTR, and treats zero
    /// writes as WriteZero. A failed frame is never replayed: some events may
    /// already have reached the consumer, so its virtual node must be retired.
    pub(super) fn flush_locked(
        writer: &mut impl std::io::Write,
        buf: &[u8],
    ) -> std::io::Result<()> {
        writer.write_all(buf)
    }

    /// Lock order is always fd → staging (matches [`UinputSink::emit`]);
    /// never the reverse.
    fn flush(&self) -> Result<()> {
        let mut guard = self.fd.lock().unwrap_or_else(|e| e.into_inner());
        let mut staging = self.staging.lock().unwrap_or_else(|e| e.into_inner());
        let result = match guard.as_mut() {
            Some(f) if self.is_created() => Self::flush_locked(f, &staging)
                .with_context(|| format!("uinput {:?} write failed", self.role)),
            _ => Err(anyhow::anyhow!("uinput {:?} output unavailable", self.role)),
        };
        staging.clear();
        if result.is_err() {
            Self::retire_locked(&mut guard);
            self.created
                .store(false, std::sync::atomic::Ordering::SeqCst);
        }
        result
    }

    fn retire_locked(guard: &mut Option<std::fs::File>) {
        if let Some(f) = guard.as_ref() {
            unsafe {
                libc::ioctl(f.as_raw_fd(), ui_dev_destroy() as libc::c_ulong);
            }
        }
        // Closing the fd also removes the virtual node if UI_DEV_DESTROY fails.
        *guard = None;
    }

    /// Destroy the virtual node (detach path). Flushes staged events
    /// first so no key-up is lost, then releases grab-side state via caller.
    pub fn destroy(&self) {
        let _ = self.flush();
        let mut guard = self.fd.lock().unwrap_or_else(|e| e.into_inner());
        Self::retire_locked(&mut guard);
        self.created
            .store(false, std::sync::atomic::Ordering::SeqCst);
        log::info!("proxy: uinput node {} destroyed", self.node);
    }

    #[cfg(test)]
    pub(crate) fn staged_len(&self) -> usize {
        self.staging.lock().unwrap_or_else(|e| e.into_inner()).len()
    }

    /// Test hook: fake a created virtual node without opening /dev/uinput.
    /// `destroy` stays safe (flush errors, nothing to retire).
    #[cfg(test)]
    pub(crate) fn test_mark_created(&self) {
        self.created
            .store(true, std::sync::atomic::Ordering::SeqCst);
    }
}

impl UinputSink for RealUinput {
    fn is_ready(&self) -> bool {
        self.is_created()
    }
    fn destroy(&self) {
        RealUinput::destroy(self);
    }
    fn emit(&self, ev_type: u16, code: u16, value: i32) -> Result<()> {
        log::debug!("uinput emit: type={ev_type} code={code} value={value}");
        let guard = self.fd.lock().unwrap_or_else(|e| e.into_inner());
        anyhow::ensure!(
            guard.is_some() && self.is_created(),
            "uinput {:?} output unavailable",
            self.role
        );
        self.staging
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .extend_from_slice(&encode_event(ev_type, code, value));
        Ok(())
    }

    /// Frame boundary: stage the trailing `SYN` and flush the whole
    /// frame in one write.
    fn sync(&self) -> Result<()> {
        self.emit(EV_SYN, SYN_REPORT, 0)?;
        self.flush()
    }
}

/// Daemon-side create helpers for the two real nodes behind a
/// [`DualSink`]: each role is created (and may fail) independently, so a
/// single-node failure never breaks the other — the caller continues
/// pointer-only when extras fails, and teardown destroys both.
impl DualSink<RealUinput, RealUinput> {
    pub fn create_pointer(&self) -> Result<()> {
        self.pointer.create()
    }

    pub fn create_extras(&self) -> Result<()> {
        self.extras.create()
    }
}
