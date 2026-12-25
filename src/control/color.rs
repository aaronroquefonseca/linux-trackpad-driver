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
        self.of_with(discovery::connection_of(&device.devnode)?, device, read)
    }

    fn of_with(
        &self,
        connection: String,
        device: &DiscoveredDevice,
        read: fn(&DiscoveredDevice) -> Result<Option<u8>>,
    ) -> Option<u8> {
        if let Some(known) = lock(&self.0).get(&connection) {
            return *known;
        }
        lock(&self.0).insert(connection.clone(), None);
        let (all, device) = (Arc::clone(&self.0), device.clone());
        let ask = move || match read(&device) {
            Ok(color) => {
                // Gone if it was disconnected meanwhile.
                if let Some(known) = lock(&all).get_mut(&connection) {
                    *known = color;
                }
            }
            Err(e) => log::debug!("{} did not tell its color: {e:#}", device.devnode),
        };
        if let Err(e) = std::thread::Builder::new().spawn(ask) {
            log::warn!("cannot ask for the color of a trackpad: {e}");
        }
        None
    }

    /// Forget the disconnected ones.
    pub fn keep(&self, connected: &[DiscoveredDevice]) {
        let connected: Vec<_> = connected
            .iter()
            .filter_map(|device| discovery::connection_of(&device.devnode))
            .collect();
        self.keep_only(&connected);
    }

    fn keep_only(&self, connected: &[String]) {
        lock(&self.0).retain(|connection, _| connected.contains(connection));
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

    /// Waits for the thread that asks.
    fn told(colors: &Colors, connection: &str, device: &DiscoveredDevice) -> Option<u8> {
        let start = Instant::now();
        while Arc::strong_count(&colors.0) > 1 {
            assert!(start.elapsed() < Duration::from_secs(5));
            std::thread::yield_now();
        }
        colors.of_with(connection.into(), device, |_| panic!("asked again"))
    }

    #[test]
    fn asks_once_per_connection_without_waiting() {
        let (colors, device) = (Colors::default(), pad(Transport::Usb, PID_USB_C));
        let black = |_: &DiscoveredDevice| Ok(Some(34));
        assert_eq!(colors.of_with("a.1".into(), &device, black), None);
        assert_eq!(told(&colors, "a.1", &device), Some(34));
        // Another trackpad on the same node.
        let refuses = |_: &DiscoveredDevice| anyhow::bail!("refused");
        assert_eq!(colors.of_with("a.2".into(), &device, refuses), None);
        assert_eq!(told(&colors, "a.2", &device), None);
        colors.keep_only(&["a.2".into()]);
        assert_eq!(lock(&colors.0).keys().collect::<Vec<_>>(), ["a.2"]);
    }

    #[test]
    fn a_late_answer_is_dropped_after_a_disconnect() {
        let (colors, device) = (Colors::default(), pad(Transport::Usb, PID_USB_C));
        let slow = |_: &DiscoveredDevice| {
            std::thread::sleep(Duration::from_millis(50));
            Ok(Some(34))
        };
        colors.of_with("a.1".into(), &device, slow);
        colors.keep_only(&[]);
        colors.of_with("a.2".into(), &device, |_| Ok(None));
        assert_eq!(told(&colors, "a.2", &device), None);
        assert_eq!(lock(&colors.0).len(), 1);
    }
}
