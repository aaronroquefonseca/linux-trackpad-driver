//! Fastest active monitor refresh rate, for `[pointer] output_rate_hz = "auto"`.
//!
//! Read through the kernel's read-only KMS queries, so it works the same under
//! every compositor. The daemon loop does the reading: these ioctls can wait on
//! a modeset, which the input thread must never do.

use std::fs::File;
use std::os::fd::AsRawFd;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::Duration;

/// Shortest time between two reads. Touches ask for one; an idle trackpad
/// never does.
pub const CHECK_INTERVAL: Duration = Duration::from_secs(5);

/// Refresh rate shared between the daemon loop (writer) and the proxy (reader).
#[derive(Debug, Default)]
pub struct DisplayRate {
    hz: AtomicU32,
    wanted: AtomicBool,
}

impl DisplayRate {
    /// Last known rate. `None` until one has been read, or with no active
    /// monitor.
    pub fn hz(&self) -> Option<u32> {
        Some(self.hz.load(Ordering::Relaxed)).filter(|&hz| hz != 0)
    }

    /// Ask the daemon loop for a fresh reading.
    pub fn request(&self) {
        self.wanted.store(true, Ordering::Relaxed);
    }

    pub fn take_request(&self) -> bool {
        self.wanted.swap(false, Ordering::Relaxed)
    }

    pub fn set(&self, hz: Option<u32>) {
        self.hz.store(hz.unwrap_or(0), Ordering::Relaxed);
    }
}

/// `struct drm_mode_card_res` from `linux/drm_mode.h`.
#[repr(C)]
#[derive(Default)]
struct CardResources {
    fb_ids: u64,
    crtc_ids: u64,
    connector_ids: u64,
    encoder_ids: u64,
    count_fbs: u32,
    count_crtcs: u32,
    count_connectors: u32,
    count_encoders: u32,
    size_limits: [u32; 4],
}

/// `struct drm_mode_crtc`, with its `struct drm_mode_modeinfo` inlined.
#[repr(C)]
#[derive(Default)]
struct Crtc {
    set_connectors: u64,
    count_connectors: u32,
    crtc_id: u32,
    fb_id: u32,
    x: u32,
    y: u32,
    gamma_size: u32,
    mode_valid: u32,
    clock: u32,
    timings: [u16; 10],
    vrefresh: u32,
    flags: u32,
    kind: u32,
    name: [u8; 32],
}

const DRM_IOCTL_DROP_MASTER: u64 = 0x641f;
const DRM_IOCTL_MODE_GETRESOURCES: u64 = drm_iowr(0xa0, std::mem::size_of::<CardResources>());
const DRM_IOCTL_MODE_GETCRTC: u64 = drm_iowr(0xa1, std::mem::size_of::<Crtc>());

const fn drm_iowr(nr: u64, size: usize) -> u64 {
    (3 << 30) | ((size as u64) << 16) | (0x64 << 8) | nr
}

/// Highest refresh rate among the monitors in use, or `None` without one.
pub fn fastest_refresh_hz() -> Option<u32> {
    cards_with_monitor(Path::new("/sys/class/drm"))
        .iter()
        .filter_map(|card| card_refresh_hz(&Path::new("/dev/dri").join(card)))
        .max()
}

/// Cards driving at least one monitor, from cached sysfs state. Opening any
/// other card could wake a sleeping GPU.
fn cards_with_monitor(class: &Path) -> Vec<String> {
    let mut cards: Vec<String> = std::fs::read_dir(class)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| {
            std::fs::read_to_string(entry.path().join("enabled"))
                .is_ok_and(|state| state.trim() == "enabled")
        })
        // Connectors are named after their card: `card1-DP-3`.
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            Some(name.split_once('-')?.0.to_string())
        })
        .collect();
    cards.sort();
    cards.dedup();
    cards
}

fn card_refresh_hz(node: &Path) -> Option<u32> {
    let card = File::open(node)
        .inspect_err(|e| log::debug!("display: cannot open {}: {e}", node.display()))
        .ok()?;
    let fd = card.as_raw_fd();
    // With no compositor running, opening the node makes us the DRM master,
    // which would block one that starts now. Give it back; succeeding also
    // means there is no desktop to match.
    if unsafe { libc::ioctl(fd, DRM_IOCTL_DROP_MASTER as libc::c_ulong) } == 0 {
        return None;
    }
    let mut ids = [0u32; 32];
    let mut resources = CardResources {
        crtc_ids: ids.as_mut_ptr() as u64,
        count_crtcs: ids.len() as u32,
        ..Default::default()
    };
    // SAFETY: the struct matches the kernel layout, and the only non-null
    // array pointer has room for `count_crtcs` ids.
    let ret = unsafe {
        libc::ioctl(
            fd,
            DRM_IOCTL_MODE_GETRESOURCES as libc::c_ulong,
            &mut resources,
        )
    };
    if ret != 0 {
        let error = std::io::Error::last_os_error();
        log::debug!(
            "display: no mode information on {}: {error}",
            node.display()
        );
        return None;
    }
    let count = (resources.count_crtcs as usize).min(ids.len());
    ids[..count]
        .iter()
        .filter_map(|&crtc_id| {
            let mut crtc = Crtc {
                crtc_id,
                ..Default::default()
            };
            // SAFETY: the struct matches the kernel layout.
            let ret =
                unsafe { libc::ioctl(fd, DRM_IOCTL_MODE_GETCRTC as libc::c_ulong, &mut crtc) };
            (ret == 0 && crtc.mode_valid != 0 && crtc.vrefresh != 0).then_some(crtc.vrefresh)
        })
        .max()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ioctls_match_the_kernel_header() {
        // Values of the macros in linux/drm.h on 64-bit Linux.
        assert_eq!(DRM_IOCTL_MODE_GETRESOURCES, 0xc040_64a0);
        assert_eq!(DRM_IOCTL_MODE_GETCRTC, 0xc068_64a1);
    }

    #[test]
    fn only_cards_with_an_enabled_monitor_are_opened() {
        let class = tempfile::tempdir().unwrap();
        for (connector, state) in [
            ("card0-eDP-1", "disabled\n"),
            ("card1-DP-3", "enabled\n"),
            ("card1-HDMI-A-1", "enabled\n"),
        ] {
            let dir = class.path().join(connector);
            std::fs::create_dir(&dir).unwrap();
            std::fs::write(dir.join("enabled"), state).unwrap();
        }
        std::fs::create_dir(class.path().join("card1")).unwrap();
        assert_eq!(cards_with_monitor(class.path()), ["card1"]);
        assert!(cards_with_monitor(&class.path().join("absent")).is_empty());
    }

    #[test]
    fn rate_is_unknown_until_set_and_requests_are_taken_once() {
        let rate = DisplayRate::default();
        assert_eq!(rate.hz(), None);
        assert!(!rate.take_request());
        rate.request();
        assert!(rate.take_request() && !rate.take_request());
        rate.set(Some(144));
        assert_eq!(rate.hz(), Some(144));
        rate.set(None);
        assert_eq!(rate.hz(), None);
    }
}
