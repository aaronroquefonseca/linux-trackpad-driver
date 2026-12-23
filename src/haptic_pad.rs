//! Click feedback of touchpads whose haptics the computer can drive: the HID
//! haptics page, `hid-haptic` in the kernel since 6.18, as in Chromebooks, and
//! MacBooks with Asahi's `hid-apple-actuator`.
//!
//! Such a pad clicks by itself until told not to. Uploading its press or
//! release waveform makes the kernel switch that off. Asahi's driver switches
//! it on again when the waveforms are erased, also when this process dies, but
//! `hid_haptic_erase` never does: up to 7.3 at least, it compares the wrong
//! effect. So for those pads [`OwnFeedback`] writes the setting itself,
//! through the hidraw node, and puts the original back when dropped.

use std::fs::File;
use std::io::{self, Write};
use std::os::fd::AsRawFd;
use std::path::Path;
use std::time::Duration;

use anyhow::{ensure, Context, Result};

use crate::evdev_generic::PadInfo;
use crate::init::{hidiocgfeature_request, hidiocsfeature_request};
use crate::proxy::HapticSender;

/// ChromeOS's default force for a click and for its release, in grams.
pub const PRESS_GRAMS: u32 = 130;
pub const RELEASE_GRAMS: u32 = 105;

const EV_FF: u16 = 0x15;
pub const FF_HAPTIC: u16 = 0x4f;

const HAPTICS_WAVEFORM_LIST: u32 = 0x000e_0010;
const HAPTICS_AUTO_TRIGGER: u32 = 0x000e_0020;
const ORDINAL_PAGE: u32 = 0x000a;
const WAVEFORM_PRESS: u16 = 0x1006;
const WAVEFORM_RELEASE: u16 = 0x1007;
/// The waveform numbers 1 and 2 are always "none" and "stop".
const ORDINAL_STOP: u32 = 2;

/// Bits of one value in a report, counted after the report id.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Field {
    offset: usize,
    size: usize,
}

impl Field {
    fn get(self, data: &[u8]) -> u32 {
        (0..self.size).fold(0, |value, n| {
            let bit = self.offset + n;
            value | u32::from(data[bit / 8] >> (bit % 8) & 1) << n
        })
    }

    fn set(self, data: &mut [u8], value: u32) {
        for n in 0..self.size {
            let bit = self.offset + n;
            data[bit / 8] &= !(1 << (bit % 8));
            data[bit / 8] |= ((value >> n & 1) as u8) << (bit % 8);
        }
    }
}

/// The feature report that says which waveform the pad plays by itself.
#[derive(Debug, PartialEq, Eq)]
struct AutoTriggerReport {
    id: u8,
    /// Without the report id.
    bytes: usize,
    trigger: Field,
    /// Waveform numbers and where the report says which waveform each one is.
    waveforms: Vec<(u32, Field)>,
}

impl AutoTriggerReport {
    /// Find it in a HID report descriptor.
    fn parse(descriptor: &[u8]) -> Option<Self> {
        #[derive(Clone, Copy, Default)]
        struct Global {
            page: u32,
            size: usize,
            count: usize,
            id: u8,
        }
        let (mut global, mut stack) = (Global::default(), Vec::new());
        let (mut usages, mut range_start) = (Vec::new(), 0);
        let mut collections = Vec::new();
        // Bits so far and fields (usage, collection, place) of each report.
        let mut bits = [0usize; 256];
        let mut fields: Vec<(u8, u32, u32, Field)> = Vec::new();

        let mut rest = descriptor;
        while let Some((&prefix, tail)) = rest.split_first() {
            if prefix == 0xfe {
                // A long item: its size, its tag, its data.
                rest = tail.get(2 + usize::from(*tail.first()?)..)?;
                continue;
            }
            let length = [0, 1, 2, 4][usize::from(prefix & 3)];
            let data = tail.get(..length)?;
            rest = &tail[length..];
            let value = data
                .iter()
                .rev()
                .fold(0u32, |value, &byte| value << 8 | u32::from(byte));
            let full_usage = |value: u32| match length {
                4 => value,
                _ => global.page << 16 | value,
            };
            match prefix & 0xfc {
                0x04 => global.page = value,
                0x74 => global.size = value as usize,
                0x84 => global.id = value as u8,
                0x94 => global.count = value as usize,
                0xa4 => stack.push(global),
                0xb4 => global = stack.pop()?,
                0x08 => usages.push(full_usage(value)),
                0x18 => range_start = full_usage(value),
                0x28 => {
                    let end = full_usage(value);
                    if end.checked_sub(range_start)? > 0xffff {
                        return None;
                    }
                    usages.extend(range_start..=end);
                }
                0xa0 => collections.push(usages.first().copied().unwrap_or(0)),
                0xc0 => drop(collections.pop()?),
                0xb0 => {
                    let used = &mut bits[usize::from(global.id)];
                    let end = global.size.checked_mul(global.count)?.checked_add(*used)?;
                    // The kernel's own limit is 16 KiB.
                    if end > 16384 * 8 {
                        return None;
                    }
                    let constant = value & 1 != 0;
                    for n in 0..global.count {
                        let usage = usages.get(n).or(usages.last());
                        if let (Some(&usage), false, 1..=32) = (usage, constant, global.size) {
                            let field = Field {
                                offset: *used + n * global.size,
                                size: global.size,
                            };
                            let collection = collections.last().copied().unwrap_or(0);
                            fields.push((global.id, usage, collection, field));
                        }
                    }
                    *used = end;
                }
                _ => {}
            }
            // Main items end the scope of the usages before them.
            if prefix >> 2 & 3 == 0 {
                usages.clear();
            }
        }
        let &(id, _, _, trigger) = fields
            .iter()
            .find(|(_, usage, _, _)| *usage == HAPTICS_AUTO_TRIGGER)?;
        Some(Self {
            id,
            bytes: bits[usize::from(id)].div_ceil(8),
            trigger,
            waveforms: fields
                .iter()
                .filter(|&&(report, usage, collection, _)| {
                    report == id
                        && usage >> 16 == ORDINAL_PAGE
                        && collection == HAPTICS_WAVEFORM_LIST
                })
                .map(|&(_, usage, _, field)| (usage & 0xffff, field))
                .collect(),
        })
    }

    /// The waveform the pad plays by itself for a press, given the report as
    /// read. A driver that was killed leaves "stop" behind; then it is the
    /// one listed as the press waveform.
    fn native_trigger(&self, data: &[u8]) -> Option<u32> {
        match self.trigger.get(data) {
            ORDINAL_STOP => self
                .waveforms
                .iter()
                .find(|(_, field)| field.get(data) == u32::from(WAVEFORM_PRESS))
                .map(|&(ordinal, _)| ordinal),
            original => Some(original),
        }
    }
}

fn ioctl<T: ?Sized>(file: &File, request: u64, data: &mut T) -> io::Result<usize> {
    // SAFETY: every request used here encodes the size of `data`, which the
    // kernel never exceeds.
    let ret = unsafe {
        libc::ioctl(
            file.as_raw_fd(),
            request as libc::c_ulong,
            std::ptr::from_mut(data).cast::<libc::c_void>(),
        )
    };
    if ret < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(ret as usize)
}

/// The pad's own click feedback, switched off while this exists.
struct OwnFeedback {
    hidraw: File,
    /// Report id and data that switch it on.
    native: Vec<u8>,
}

impl OwnFeedback {
    /// `hid_dir` is the pad's HID device in sysfs.
    fn switch_off(hid_dir: &Path) -> Result<Self> {
        let descriptor = std::fs::read(hid_dir.join("report_descriptor"))
            .context("reading its report descriptor")?;
        let report = AutoTriggerReport::parse(&descriptor)
            .context("its report descriptor has no haptic trigger")?;
        let node = std::fs::read_dir(hid_dir.join("hidraw"))
            .and_then(|mut nodes| nodes.next().ok_or(io::ErrorKind::NotFound)?)
            .context("finding its hidraw node")?;
        let hidraw = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(Path::new("/dev").join(node.file_name()))
            .context("opening its hidraw node")?;

        let mut native = vec![0; report.bytes + 1];
        native[0] = report.id;
        let read = ioctl(
            &hidraw,
            hidiocgfeature_request(native.len()),
            native.as_mut_slice(),
        )
        .context("reading its haptic trigger")?;
        ensure!(read >= native.len(), "its haptic trigger report is short");
        native[0] = report.id;
        let trigger = report
            .native_trigger(&native[1..])
            .context("its own click waveform is unknown")?;
        report.trigger.set(&mut native[1..], trigger);
        let mut off = native.clone();
        report.trigger.set(&mut off[1..], ORDINAL_STOP);
        // From here on a failure drops this, which switches it on again.
        let feedback = Self { hidraw, native };
        feedback
            .send(&off)
            .context("switching its own click feedback off")?;
        Ok(feedback)
    }

    fn send(&self, report: &[u8]) -> io::Result<()> {
        ioctl(
            &self.hidraw,
            hidiocsfeature_request(report.len()),
            report.to_vec().as_mut_slice(),
        )
        .map(drop)
    }
}

impl Drop for OwnFeedback {
    fn drop(&mut self) {
        match self.send(&self.native) {
            Err(e) if e.raw_os_error() != Some(libc::ENODEV) => {
                log::error!("touchpad: could not switch its own click feedback on again: {e}");
            }
            _ => {}
        }
    }
}

/// Control over the pad's click feedback. Dropping it gives it back.
pub struct HostHaptics {
    /// `None` = the kernel switches it by itself. Dropped after the erase.
    _own: Option<OwnFeedback>,
    pad: File,
    effects: Vec<i16>,
    /// [`time_asleep`] when it was taken.
    asleep: Duration,
}

impl HostHaptics {
    /// Take the feedback over and prepare the click waveforms. `strength` is
    /// a percentage.
    pub fn take(hid_dir: &Path, info: &PadInfo, pad: &File, strength: u16) -> Result<Self> {
        let mut haptics = Self {
            _own: None,
            pad: pad.try_clone()?,
            effects: Vec::new(),
            asleep: time_asleep(),
        };
        // ChromeOS plays releases softer in the same proportion.
        for (waveform, strength) in [
            (WAVEFORM_PRESS, strength),
            (WAVEFORM_RELEASE, strength * 5 / 6),
        ] {
            haptics.effects.push(upload(pad, waveform, strength)?);
        }
        // Asahi's `hid-apple-actuator` switches back with the last erase.
        if !info.is_macbook {
            haptics._own = Some(OwnFeedback::switch_off(hid_dir)?);
        }
        Ok(haptics)
    }

    pub fn sender(&self) -> Result<PadHaptic> {
        Ok(PadHaptic {
            pad: self.pad.try_clone()?,
            press: self.effects[0],
            release: self.effects[1],
        })
    }

    /// The computer slept since, so the pad may have been reset and click by
    /// itself again.
    pub fn is_stale(&self) -> bool {
        time_asleep() > self.asleep + Duration::from_millis(100)
    }
}

impl Drop for HostHaptics {
    fn drop(&mut self) {
        for &effect in &self.effects {
            // EVIOCRMFF: `_IOW('E', 0x81, int)`, passed by value.
            let request = 1u64 << 30 | 4 << 16 | u64::from(b'E') << 8 | 0x81;
            // SAFETY: the kernel does not take the argument for a pointer.
            // It fails only when the pad is gone.
            unsafe {
                libc::ioctl(
                    self.pad.as_raw_fd(),
                    request as libc::c_ulong,
                    libc::c_int::from(effect),
                )
            };
        }
    }
}

/// How long the computer has been suspended since it started.
fn time_asleep() -> Duration {
    let now = |clock| {
        let mut time = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        // SAFETY: `time` is valid for the write; both clocks always exist.
        unsafe { libc::clock_gettime(clock, &mut time) };
        Duration::new(time.tv_sec as u64, time.tv_nsec as u32)
    };
    let awake = now(libc::CLOCK_MONOTONIC);
    now(libc::CLOCK_BOOTTIME).saturating_sub(awake)
}

/// Store a waveform in the kernel, which erases it when `pad` is closed.
fn upload(pad: &File, waveform: u16, strength: u16) -> Result<i16> {
    // SAFETY: all-zero is a valid `ff_effect`.
    let mut effect: libc::ff_effect = unsafe { std::mem::zeroed() };
    effect.type_ = FF_HAPTIC;
    effect.id = -1;
    // `struct ff_haptic_effect`: usage, vendor id, vendor page, intensity.
    let haptic = [waveform, 0, 0, strength];
    // SAFETY: the union is larger than these 8 bytes and has no invalid values.
    unsafe {
        std::ptr::from_mut(&mut effect.u)
            .cast::<[u16; 4]>()
            .write(haptic);
    }
    let size = std::mem::size_of_val(&effect) as u64;
    // EVIOCSFF: `_IOW('E', 0x80, struct ff_effect)`.
    let request = 1 << 30 | size << 16 | u64::from(b'E') << 8 | 0x80;
    ioctl(pad, request, &mut effect)
        .with_context(|| format!("preparing its waveform {waveform:#x}"))?;
    ensure!(effect.id >= 0, "the kernel stored no waveform");
    Ok(effect.id)
}

/// Plays the prepared waveforms. The kernel queues them, so this never waits
/// for the pad.
pub struct PadHaptic {
    pad: File,
    press: i16,
    release: i16,
}

impl PadHaptic {
    fn play(&self, effect: i16) -> Result<()> {
        // SAFETY: all-zero is a valid `input_event`.
        let mut event: libc::input_event = unsafe { std::mem::zeroed() };
        event.type_ = EV_FF;
        event.code = effect as u16;
        event.value = 1;
        // SAFETY: `input_event` is plain data without padding.
        let bytes = unsafe {
            std::slice::from_raw_parts(
                std::ptr::from_ref(&event).cast::<u8>(),
                std::mem::size_of_val(&event),
            )
        };
        (&self.pad)
            .write_all(bytes)
            .context("playing a click on the touchpad")
    }
}

/// `None` = the pad gives its own feedback or has none.
impl HapticSender for Option<PadHaptic> {
    fn click_feedback(&self, _pressure: u8, _intensity: u8, _quiet: bool) -> Result<()> {
        self.as_ref().map_or(Ok(()), |pad| pad.play(pad.press))
    }

    fn release_feedback(&self, _down_pressure: u8, _quiet: bool) -> Result<()> {
        self.as_ref().map_or(Ok(()), |pad| pad.play(pad.release))
    }
}

#[cfg(test)]
mod tests;
