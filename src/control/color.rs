//! The number a Magic Trackpad has for its color.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard};

use anyhow::{Context, Result};

use crate::discovery::{self, DiscoveredDevice, PID_USB_C};
use crate::evdev::management_node;
use crate::init::{get_feature_report_hidraw, Transport};

/// Feature report and length. The color is the first byte after the id.
type Question = (u8, usize);

/// macOS asks this one.
const USB: Question = (0x14, 2);
/// A USB-C trackpad refuses 0x14 over Bluetooth. The first byte here was the
/// same number on the only one tried, a black one. What the rest means is
/// unknown.
const BLUETOOTH: Question = (0xC8, 5);

/// Asks each trackpad once per connection, on its own thread because an answer
/// over Bluetooth can take seconds.
#[derive(Default)]
pub struct Colors(Arc<Mutex<BTreeMap<String, Option<u8>>>>);

impl Colors {
    /// `None` = not known, or not yet.
    pub fn of(&self, device: &DiscoveredDevice) -> Option<u8> {
        self.of_with(device, read)
    }

    fn of_with(
        &self,
        device: &DiscoveredDevice,
        read: fn(&DiscoveredDevice) -> Result<Option<u8>>,
    ) -> Option<u8> {
        if let Some(known) = lock(&self.0).get(&device.devnode) {
            return *known;
        }
        lock(&self.0).insert(device.devnode.clone(), None);
        let (all, device) = (Arc::clone(&self.0), device.clone());
        std::thread::spawn(move || match read(&device) {
            Ok(color) => {
                // Gone if it was disconnected meanwhile.
                if let Some(known) = lock(&all).get_mut(&device.devnode) {
                    *known = color;
                }
            }
            Err(e) => log::debug!("{} did not tell its color: {e:#}", device.devnode),
        });
        None
    }

    /// Forget the disconnected ones: another trackpad can get their node.
    pub fn keep(&self, connected: &[DiscoveredDevice]) {
        lock(&self.0).retain(|node, _| connected.iter().any(|d| d.devnode == *node));
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

fn read(device: &DiscoveredDevice) -> Result<Option<u8>> {
    let Some((id, len)) = question(device) else {
        return Ok(None);
    };
    let node = match device.transport {
        Transport::Usb => management_node(&device.devnode, &discovery::sysfs_class_dir(), "/dev")
            .context("no interface 0")?,
        Transport::Bluetooth => device.devnode.clone(),
    };
    Ok(color_in(id, &get_feature_report_hidraw(&node, id, len)?))
}

fn question(device: &DiscoveredDevice) -> Option<Question> {
    match device.transport {
        Transport::Usb => Some(USB),
        Transport::Bluetooth if device.product_id == PID_USB_C => Some(BLUETOOTH),
        // Never tried.
        Transport::Bluetooth => None,
    }
}

fn color_in(id: u8, report: &[u8]) -> Option<u8> {
    match report {
        [first, color, ..] if *first == id => Some(*color),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn pad(transport: Transport, product_id: u16) -> DiscoveredDevice {
        DiscoveredDevice {
            devnode: "/dev/hidraw4".into(),
            vendor_id: 0x05ac,
            product_id,
            transport,
        }
    }

    #[test]
    fn finds_the_color_in_what_a_black_trackpad_answered() {
        let usb = question(&pad(Transport::Usb, PID_USB_C)).unwrap();
        assert_eq!(color_in(usb.0, &[0x14, 0x22]), Some(34));
        let bluetooth = question(&pad(Transport::Bluetooth, PID_USB_C)).unwrap();
        let answer = [0xC8, 0x22, 0x41, 0x16, 0x10];
        assert_eq!(bluetooth.1, answer.len());
        assert_eq!(color_in(bluetooth.0, &answer), Some(34));
        assert_eq!(color_in(usb.0, &answer), None);
        assert_eq!(question(&pad(Transport::Bluetooth, 0x0265)), None);
    }

    #[test]
    fn asks_once_per_connection_without_waiting() {
        let (colors, device) = (Colors::default(), pad(Transport::Usb, PID_USB_C));
        assert_eq!(colors.of_with(&device, |_| Ok(Some(34))), None);
        let start = Instant::now();
        let never = |_: &DiscoveredDevice| -> Result<Option<u8>> { panic!("asked again") };
        while colors.of_with(&device, never) != Some(34) {
            assert!(start.elapsed() < Duration::from_secs(5));
            std::thread::yield_now();
        }
        colors.keep(std::slice::from_ref(&device));
        assert_eq!(colors.of_with(&device, never), Some(34));
        colors.keep(&[]);
        assert_eq!(colors.of_with(&device, |_| anyhow::bail!("refused")), None);
        assert_eq!(colors.of_with(&device, never), None);
    }
}
