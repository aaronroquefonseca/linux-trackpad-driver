//! USB/BT core-init. Zero dependencies on clicks code.
//!
//! USB sequence (via hidraw `HIDIOCSFEATURE`, buf[0] = report ID):
//!   1. multitouch enable  `02 01`
//!   2. host-click enable  `21 01`
//!   3. polling interval   `99 F2 X`  (0x99, 0xF2; third byte is `X`)
//!
//! Polling posture (corrected): default request is the capped device maximum
//! ~110 Hz (`X = 0x23 = 35`, `3850/35 ≈ 110`). Never request above the
//! demonstrated ceiling (e.g. never 500 Hz): independent USB-C measurement
//! confirms `99 F2 XX` with freq ≈ `3850/XX`, max demonstrated `XX = 0x23` →
//! ~111 Hz; divisor values below 35 (`X < 35`) are unverified and the device
//! may NAK/ignore them. `resolve_polling` therefore clamps the *request* to
//! 110 Hz first, then maps to `X >= 35`. A user `-p` above 110 is clamped the
//! same way (defense in depth), never sent to hardware.
//! Sources: benjaminwestern/linux-apple-trackpad,
//! mr-cal/Linux-Magic-Trackpad-2-USB-C-Driver#26.
//!
//! Ordering (hidraw/probe race): the kernel `hid-magicmouse` probe sends its
//! own init, so userspace `HIDIOCSFEATURE` at `add` time can race it. Callers
//! must wait for the hidraw node + driver bind, then send with backoff retry
//! and verify via `HIDIOCGFEATURE` ([`send_with_retry`], [`verify_report`]).
//! Re-apply on resume: Trackpad 2 USB drops out of multitouch mode across
//! power transition (report 0x02 shrinks 21→8 bytes; clicks survive, motion
//! lost until re-init), so the resume hook MUST re-send multitouch enable —
//! [`init_usb`] always sends it first and is idempotent.
//!
//! Bluetooth path: single node + two init reports, then device-ready.
//! Bring-up sends `F1 02 01` (multitouch enable) then `F2 21 01`
//! (host-click ON) via [`send_bt_init`] — the kernel `hid-magicmouse`
//! probe sends the same pair, with host-click OFF by default, so without
//! the second report the trackpad falls back to plain clicks. Best-effort:
//! send failures warn and bring-up continues (passthrough stays live).
//! Note: hidraw coexists with `hid-magicmouse` on BT (no exclusivity). A
//! live enhanced proxy session suppresses duplicate delivery with a
//! reversible evdev grab. No known BT polling-rate equivalent; rate tuning
//! is USB-first.
//!
//! Clicks integration: the daemon proxy subscribes to [`DeviceReadyHub`].
//! Init never calls into clicks; it only emits readiness. The proxy node
//! must emit `res == 0`, arbitrary 0..253 range, Type-B slots + tracking IDs,
//! and must NOT claim grams/newtons or advertise `EV_FF`/`FF_HAPTIC`.

use std::cell::RefCell;
use std::os::unix::io::AsRawFd;
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result};

use crate::apple_parse::PRESSURE_VALID_MAX;
use crate::config::{force_threshold_value, Config};

/// USB multitouch-enable feature report.
pub const MULTITOUCH_USB: &[u8] = &[0x02, 0x01];
/// USB host-click enable (`21 01`) / disable (`21 00`).
pub const HOST_CLICK_USB_ON: &[u8] = &[0x21, 0x01];
pub const HOST_CLICK_USB_OFF: &[u8] = &[0x21, 0x00];
/// Polling report prefix bytes: 153 == 0x99, 242 == 0xF2; third byte is `X`.
pub const POLLING_PREFIX: [u8; 2] = [153, 242];

/// Numerator of the polling formula `effective_hz = BASE / X`.
pub const POLLING_BASE_HZ: f64 = 3850.0;
/// Demonstrated device ceiling; requests above this are clamped, never sent.
/// Max demonstrated `X = 0x23 = 35` → ~111 Hz (benjaminwestern measurement).
pub const EFFECTIVE_CAP_HZ: f64 = 110.0;
/// Minimum `X` ever placed on the wire (`0x23 = 35`). Values below 35 are
/// unverified and may be NAKed/ignored by the device.
pub const MIN_X_FOR_CAP: u8 = 0x23;
/// Lowest rate the `X` byte can express (`3850/255 ≈ 15.1 Hz`). Requests
/// below this are rejected instead of silently rounding up ~15×.
pub const MIN_EXPRESSIBLE_HZ: u32 = 16;

/// Transport of a discovered device.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Transport {
    Usb,
    Bluetooth,
}

/// Resolved polling decision: what was asked vs. what was sent.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PollingPlan {
    /// Requested Hz (config or `-p` override).
    pub requested_hz: u32,
    /// `X` byte actually sent (`>= 0x23` after cap clamp).
    pub x: u8,
    /// Formula output `3850/raw_x` for the raw request, before the device
    /// ceiling (`X >= 0x23`, `~110 Hz`) is applied — i.e. what the request
    /// *means*, even when the wire byte is clamped.
    pub theoretical_hz: f64,
    /// Output after honest cap (`min(3850/X, 110)`).
    pub effective_hz: f64,
}

/// Shared USB polling usability gate: the single floor check used by USB
/// startup validation ([`crate::daemon::validate_polling_rate`]) and doctor
/// ([`crate::doctor::check_config`]).
///
/// Errors on `0`, out-of-`u16` values, and anything below
/// [`MIN_EXPRESSIBLE_HZ`] (the `X` byte saturates at 255 → ~15.1 Hz, so
/// lower requests would silently round up ~15×). Above-cap requests are
/// usable — [`resolve_polling`] clamps them to `X >= 0x23` — so they pass
/// here; callers warn about the clamp themselves.
pub fn check_usb_polling_usable(polling_hz: u32) -> Result<()> {
    if polling_hz == 0 || polling_hz > u16::MAX as u32 {
        anyhow::bail!("invalid polling rate {polling_hz} (want 1..=65535)");
    }
    if polling_hz < MIN_EXPRESSIBLE_HZ {
        anyhow::bail!(
            "polling rate {polling_hz} Hz below device floor (~{MIN_EXPRESSIBLE_HZ} Hz; X saturates at 255)"
        );
    }
    Ok(())
}

/// Semantic warnings for threshold values that are syntactically valid but
/// effectively unreachable on hardware: press `sensitivity` in the
/// unobserved/reserved `254..=255` band (nominal device range `0..=253`,
/// see [`PRESSURE_VALID_MAX`]), and an armed force level whose
/// `sensitivity + force_offset` threshold sits above that nominal maximum
/// (shared [`crate::config::force_threshold_value`] with
/// [`crate::clicks::ClickMachine::force_threshold`]; thresholds
/// above 255 can never fire against a `u8` pressure byte at all).
/// Warnings only — intentional setups still validate and run.
pub fn usb_applicability_warnings(cfg: &Config) -> Vec<String> {
    let mut warnings = Vec::new();
    if cfg.click.sensitivity > u16::from(PRESSURE_VALID_MAX) {
        warnings.push(format!(
            "[click] sensitivity {} above nominal device max {PRESSURE_VALID_MAX} \
             (arbitrary units 0..=253; press may never fire)",
            cfg.click.sensitivity
        ));
    }
    if let Some(threshold) = force_threshold_value(cfg.click.sensitivity, cfg.force.force_offset) {
        if threshold > u16::from(PRESSURE_VALID_MAX) {
            warnings.push(format!(
                "[force] threshold {threshold} (sensitivity {} + offset {}) \
                 beyond nominal device max {PRESSURE_VALID_MAX}; force level may never fire",
                cfg.click.sensitivity, cfg.force.force_offset
            ));
        }
    }
    warnings
}

/// Shared hardware-applicability check for a parsed config: hard error when
/// USB init would fail (polling below the device floor — the same
/// [`check_usb_polling_usable`] startup uses), plus
/// [`usb_applicability_warnings`] otherwise. Syntax/range validity
/// ([`Config::validate`]) is a separate layer: a config can parse and
/// range-check yet still be unusable for USB hardware. Bluetooth ignores
/// polling (USB-first), so this gate is USB-only by design — BT paths keep
/// discarding the rate instead of rejecting it.
pub fn validate_config_for_usb(cfg: &Config) -> Result<Vec<String>> {
    check_usb_polling_usable(cfg.device.polling_rate)
        .context("config unusable for USB hardware (Bluetooth ignores polling; USB-first)")?;
    Ok(usb_applicability_warnings(cfg))
}

/// Map a requested rate to the `X` byte. The request is capped at
/// [`EFFECTIVE_CAP_HZ`] (~110 Hz) *before* mapping, so `X >= 0x23` always;
/// values that would imply `X < 35` are never sent (unverified, may NAK).
///
/// Errors on `0` or out-of-`u16` values (already validated at CLI/config
/// layer, but checked here so the function is total on its own).
pub fn resolve_polling(requested_hz: u32) -> Result<PollingPlan> {
    check_usb_polling_usable(requested_hz)?;
    let raw_x = (POLLING_BASE_HZ / f64::from(requested_hz)).round() as u32;
    let raw_x = raw_x.clamp(1, 255) as u8;
    let theoretical_hz = POLLING_BASE_HZ / f64::from(raw_x);
    let x = raw_x.max(MIN_X_FOR_CAP);
    let effective_hz = (POLLING_BASE_HZ / f64::from(x)).min(EFFECTIVE_CAP_HZ);
    Ok(PollingPlan {
        requested_hz,
        x,
        theoretical_hz,
        effective_hz,
    })
}

/// Build the 3-byte polling feature report for a resolved `X`.
pub fn polling_report(x: u8) -> [u8; 3] {
    [POLLING_PREFIX[0], POLLING_PREFIX[1], x]
}

/// Direction bits for both hidraw feature ioctls: the kernel defines them as
/// `_IOC(_IOC_WRITE|_IOC_READ, 'H', ...)` (see `linux/hidraw.h`:
/// `HIDIOCSFEATURE` nr 0x06, `HIDIOCGFEATURE` nr 0x07), so dir = 1|2 = 3.
/// A dir of 1 or 2 encodes a *different* ioctl number and fails with ENOTTY.
const HIDIOC_DIR: u64 = 3;
const HIDIOC_TYPE: u64 = 0x48;

/// Compute the `HIDIOCSFEATURE(len)` ioctl request code (Linux, nr `0x06`).
/// Pure so tests can pin the encoding.
pub fn hidiocsfeature_request(len: usize) -> u64 {
    const NR: u64 = 0x06;
    (HIDIOC_DIR << 30) | ((len as u64) << 16) | (HIDIOC_TYPE << 8) | NR
}

/// Send one feature report to a hidraw node via `HIDIOCSFEATURE`.
///
/// `EPIPE`/`EIO` after a mode-switch report are treated as success-with-log
/// (kernel precedent: device drops the node mid-switch; re-init on
/// replug/resume retries). All other errors propagate.
pub fn send_feature_report_hidraw(devnode: &str, report: &[u8]) -> Result<()> {
    send_feature_report_hidraw_inner(devnode, report, false)
}

/// Strict variant: propagates EVERY error, including `EPIPE`/`EIO`.
///
/// The lenient default above is only valid for init mode-switches. The
/// haptic actuator path MUST use this variant: a NAK there means
/// silent no-haptic, and swallowing it as success would skip the plain
/// write fallback forever.
pub fn send_feature_report_hidraw_strict(devnode: &str, report: &[u8]) -> Result<()> {
    send_feature_report_hidraw_inner(devnode, report, true)
}

fn send_feature_report_hidraw_inner(devnode: &str, report: &[u8], strict: bool) -> Result<()> {
    if report.is_empty() || report.len() > 4096 {
        anyhow::bail!("refusing feature report of length {}", report.len());
    }
    let file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(devnode)
        .with_context(|| format!("opening hidraw node '{devnode}'"))?;
    let req = hidiocsfeature_request(report.len());
    // Kernel copies `len` bytes from the buffer; buf[0] is the report ID.
    let ret = unsafe {
        libc::ioctl(
            file.as_raw_fd(),
            req as libc::c_ulong,
            report.as_ptr() as *const libc::c_void,
        )
    };
    if ret < 0 {
        let err = std::io::Error::last_os_error();
        let raw = err.raw_os_error().unwrap_or(0);
        if !strict && (raw == libc::EPIPE || raw == libc::EIO) {
            log::warn!(
                "feature report {:02X?} on {devnode} returned {} — treating as mode-switch success",
                report,
                err
            );
            return Ok(());
        }
        return Err(err).with_context(|| format!("HIDIOCSFEATURE on '{devnode}'"));
    }
    log::debug!("feature report {:02X?} sent to {devnode}", report);
    Ok(())
}

/// Compute the `HIDIOCGFEATURE(len)` ioctl request code (Linux, nr `0x07`).
/// Pure so tests can pin the encoding.
pub fn hidiocgfeature_request(len: usize) -> u64 {
    const NR: u64 = 0x07;
    (HIDIOC_DIR << 30) | ((len as u64) << 16) | (HIDIOC_TYPE << 8) | NR
}

/// Read back a feature report via `HIDIOCGFEATURE` for verify-after-write.
/// `report_id` goes in `buf[0]`; returns the raw bytes as the kernel gave them.
pub fn get_feature_report_hidraw(devnode: &str, report_id: u8, len: usize) -> Result<Vec<u8>> {
    if len == 0 || len > 4096 {
        anyhow::bail!("refusing feature read of length {len}");
    }
    let file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(devnode)
        .with_context(|| format!("opening hidraw node '{devnode}'"))?;
    let mut buf = vec![0u8; len];
    buf[0] = report_id;
    let req = hidiocgfeature_request(len);
    let ret = unsafe {
        libc::ioctl(
            file.as_raw_fd(),
            req as libc::c_ulong,
            buf.as_mut_ptr() as *mut libc::c_void,
        )
    };
    if ret < 0 {
        let err = std::io::Error::last_os_error();
        return Err(err).with_context(|| format!("HIDIOCGFEATURE on '{devnode}'"));
    }
    buf.truncate(ret as usize);
    Ok(buf)
}

/// Byte-exact comparison helper for verify-after-write (pure, unit-tested).
pub fn reports_match(got: &[u8], expected: &[u8]) -> bool {
    got.len() >= expected.len() && &got[..expected.len()] == expected
}

/// Verify a just-written report by reading it back. Returns `Ok(true)` on
/// match, `Ok(false)` on mismatch (caller decides retry policy), `Err` on I/O.
pub fn verify_report(devnode: &str, expected: &[u8]) -> Result<bool> {
    if expected.is_empty() {
        anyhow::bail!("cannot verify an empty report");
    }
    let got = get_feature_report_hidraw(devnode, expected[0], expected.len())?;
    Ok(reports_match(&got, expected))
}

/// Attempts for [`send_with_retry`]: first try + 4 backoff retries.
pub const DEFAULT_SEND_ATTEMPTS: u32 = 5;

/// True for errors worth retrying: the hidraw node mid-probe/bind (`ENOENT`
/// — udev `add` fired before the driver bound the node).
///
/// Programming errors (`EINVAL` bad length, `ENOTTY` wrong node/driver,
/// `EACCES` permissions) fail fast instead of burning 5 sleeps. Note
/// `EPIPE`/`EIO` never reach here: [`send_feature_report_hidraw`] already
/// treats them as mode-switch success one layer down.
pub fn is_transient_send_error(e: &anyhow::Error) -> bool {
    e.chain().any(|cause| {
        cause
            .downcast_ref::<std::io::Error>()
            .is_some_and(|io| io.raw_os_error() == Some(libc::ENOENT))
    })
}

/// Retry wrapper over any [`FeatureSender`]; `label` names the node in logs.
/// Split from [`send_with_retry`] so tests can drive the policy with a mock.
pub fn send_with_retry_on(
    sender: &dyn FeatureSender,
    report: &[u8],
    max_attempts: u32,
    label: &str,
) -> Result<()> {
    let attempts = max_attempts.max(1);
    let mut delay_ms = 25u64;
    let mut attempt = 0u32;
    loop {
        attempt += 1;
        match sender.send(report) {
            Ok(()) => return Ok(()),
            Err(e) => {
                if attempt >= attempts || !is_transient_send_error(&e) {
                    if attempt < attempts {
                        log::debug!("permanent send error on {label}, not retrying: {e:#}");
                    }
                    return Err(e).with_context(|| {
                        format!("feature report failed after {attempt} attempt(s) on '{label}'")
                    });
                }
                log::warn!(
                    "feature report {:02X?} on {label} attempt {attempt}/{attempts} failed ({e:#}); retrying in {delay_ms} ms",
                    report
                );
                std::thread::sleep(std::time::Duration::from_millis(delay_ms));
                delay_ms = (delay_ms * 2).min(500);
            }
        }
    }
}

/// Send with backoff retry against the hidraw/probe race (see
/// [`is_transient_send_error`] for what retries vs. fails fast).
pub fn send_with_retry(devnode: &str, report: &[u8], max_attempts: u32) -> Result<()> {
    let sender = HidrawSender {
        devnode: devnode.to_string(),
    };
    send_with_retry_on(&sender, report, max_attempts, devnode)
}
/// Sink for feature reports; real hardware vs. test recorder.
pub trait FeatureSender {
    fn send(&self, report: &[u8]) -> Result<()>;
}

/// [`FeatureSender`] that writes to a hidraw node, each report with backoff
/// retry against the probe/bind race.
pub struct HidrawSender {
    pub devnode: String,
}

/// Single-shot hidraw writer: one `HIDIOCSFEATURE`, no retry. Retry policy
/// is applied exactly once, by [`HidrawSender`] via [`send_with_retry_on`];
/// the sequence layer ([`init_usb_with_retry`]) adds sequence-level retries
/// on top, with no hidden per-report multiplier beyond
/// [`DEFAULT_SEND_ATTEMPTS`].
struct RawHidrawSender<'a> {
    devnode: &'a str,
}

impl FeatureSender for RawHidrawSender<'_> {
    fn send(&self, report: &[u8]) -> Result<()> {
        send_feature_report_hidraw(self.devnode, report)
    }
}

impl FeatureSender for HidrawSender {
    fn send(&self, report: &[u8]) -> Result<()> {
        send_with_retry_on(
            &RawHidrawSender {
                devnode: &self.devnode,
            },
            report,
            DEFAULT_SEND_ATTEMPTS,
            &self.devnode,
        )
    }
}

/// In-memory [`FeatureSender`] for unit tests.
#[derive(Default)]
pub struct Recorder {
    pub sent: RefCell<Vec<Vec<u8>>>,
}

impl FeatureSender for Recorder {
    fn send(&self, report: &[u8]) -> Result<()> {
        self.sent.borrow_mut().push(report.to_vec());
        Ok(())
    }
}

/// Full USB init sequence: multitouch → host-click → polling.
/// Idempotent: safe to re-run on udev-add / resume.
pub fn init_usb(sender: &dyn FeatureSender, requested_hz: u32) -> Result<PollingPlan> {
    let plan = resolve_polling(requested_hz)?;
    sender.send(MULTITOUCH_USB)?;
    sender.send(HOST_CLICK_USB_ON)?;
    sender.send(&polling_report(plan.x))?;
    log::info!(
        "USB init: multitouch 02 01, host-click 21 01, polling [99 F2 {:02X}] \
         (requested {} Hz → effective {:.0} Hz, device cap ~110 Hz)",
        plan.x,
        plan.requested_hz,
        plan.effective_hz,
    );
    Ok(plan)
}

/// USB disengage path (`-d`, explicit manual disengage only):
/// host-click off only; multitouch/polling untouched.
pub fn disengage_usb(sender: &dyn FeatureSender) -> Result<()> {
    sender.send(HOST_CLICK_USB_OFF)?;
    log::info!("USB disengage: host-click 21 00");
    Ok(())
}

/// Attempts for whole-sequence retry in [`init_usb_with_retry`].
pub const DEFAULT_INIT_ATTEMPTS: u32 = 3;

/// [`init_usb`] with whole-sequence retry: if any report fails after its own
/// per-report backoff, re-run the sequence from multitouch enable (required:
/// resume regression means multitouch must be re-sent first anyway).
pub fn init_usb_with_retry(sender: &dyn FeatureSender, requested_hz: u32) -> Result<PollingPlan> {
    let mut last_err = None;
    for attempt in 1..=DEFAULT_INIT_ATTEMPTS {
        match init_usb(sender, requested_hz) {
            Ok(plan) => return Ok(plan),
            Err(e) => {
                if !is_transient_send_error(&e) {
                    log::debug!("permanent USB init error, not retrying sequence: {e:#}");
                    return Err(e)
                        .with_context(|| format!("USB init failed after {attempt} attempt(s)"));
                }
                log::warn!("USB init attempt {attempt}/{DEFAULT_INIT_ATTEMPTS} failed: {e:#}");
                last_err = Some(e);
                std::thread::sleep(std::time::Duration::from_millis(100 * u64::from(attempt)));
            }
        }
    }
    Err(last_err.expect("retry loop always errors here"))
        .with_context(|| format!("USB init failed after {DEFAULT_INIT_ATTEMPTS} attempts"))
}

/// [`disengage_usb`] with the same whole-sequence retry posture.
pub fn disengage_usb_with_retry(sender: &dyn FeatureSender) -> Result<()> {
    let mut last_err = None;
    for attempt in 1..=DEFAULT_INIT_ATTEMPTS {
        match disengage_usb(sender) {
            Ok(()) => return Ok(()),
            Err(e) => {
                if !is_transient_send_error(&e) {
                    log::debug!("permanent USB disengage error, not retrying: {e:#}");
                    return Err(e).with_context(|| {
                        format!("USB disengage failed after {attempt} attempt(s)")
                    });
                }
                log::warn!("USB disengage attempt {attempt}/{DEFAULT_INIT_ATTEMPTS} failed: {e:#}");
                last_err = Some(e);
                std::thread::sleep(std::time::Duration::from_millis(100 * u64::from(attempt)));
            }
        }
    }
    Err(last_err.expect("retry loop always errors here"))
        .with_context(|| format!("USB disengage failed after {DEFAULT_INIT_ATTEMPTS} attempts"))
}

/// Whether a [`DeviceReadyEvent`] announces a usable device or a detach.
/// Disengage and engage emit *different* kinds so subscribers never confuse
/// "device ready" with "device going away".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadyKind {
    Ready,
    Detached,
}

/// Bluetooth multitouch-enable report (`F1 02 01`, kernel `magicmouse` BT
/// path). Sent first by [`send_bt_init`] on every BT start/reconnect.
pub const MULTITOUCH_BT: &[u8] = &[0xF1, 0x02, 0x01];
/// Bluetooth host-click report builder (`F2 21 0X`). [`send_bt_init`] sends
/// the ON variant; the OFF variant is available for a future disengage arm.
pub fn host_click_bt(enabled: bool) -> [u8; 3] {
    [0xF2, 0x21, u8::from(enabled)]
}

/// Bluetooth init sequence: multitouch-enable then host-click ON.
///
/// Old reference driver (`reconnect.rs`) and the kernel `hid-magicmouse`
/// probe both send `F1 02 01` + `F2 21 01` on every BT start/reconnect; the
/// kernel default is host-click OFF, so the second report is what keeps
/// haptic clicks alive over Bluetooth. Idempotent: safe to re-run on every
/// BT start/reconnect (same two bytes each time).
///
/// Transport-agnostic over [`FeatureSender`] so unit tests drive it with
/// [`Recorder`]; production passes [`HidrawSender`] (backoff retry + the
/// mode-switch `EPIPE`/`EIO`-as-success precedent, same as the USB path —
/// matching the old driver's broken-pipe tolerance). Resume reuses this
/// for the resume re-send path.
pub fn send_bt_init(sender: &dyn FeatureSender) -> Result<()> {
    sender.send(MULTITOUCH_BT)?;
    sender.send(&host_click_bt(true))?;
    log::info!("BT init: multitouch F1 02 01, host-click F2 21 01 (ON)");
    Ok(())
}

/// [`send_bt_init`] against a live hidraw node, with the probe/bind-race
/// backoff retry ([`HidrawSender`]) and a best-effort `HIDIOCGFEATURE`
/// readback logged for diagnosis (some firmware NAKs reads — unreadable is
/// a debug note, never fatal). Errors propagate; the caller (e.g.
/// [`init_bluetooth`]) downgrades to a warning so BT bring-up never fails
/// on init reports alone.
pub fn send_bt_init_hidraw(devnode: &str) -> Result<()> {
    let sender = HidrawSender {
        devnode: devnode.to_string(),
    };
    send_bt_init(&sender)?;
    match get_feature_report_hidraw(devnode, MULTITOUCH_BT[0], MULTITOUCH_BT.len()) {
        Ok(back) => log::debug!("BT {devnode}: multitouch readback {:02X?}", back),
        Err(e) => log::debug!("BT {devnode}: multitouch readback unreadable: {e:#}"),
    }
    Ok(())
}

/// Outcome of one idempotent USB init run: the polling plan plus which
/// interface node the sequence was written to (per-interface routing
/// groundwork).
///
/// Trust limits — sibling routing must NOT treat these as device-confirmed
/// acceptance:
/// - `iface` is caller-supplied (sysfs-derived at call time for the node the
///   reports were written to), not a device confirmation.
/// - `multitouch_accepted` is true iff the full sequence — starting with the
///   multitouch write — returned success on this node. A sibling interface
///   must still be initialized and verified itself; never skip it because
///   another node reported success.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UsbInitOutcome {
    pub plan: PollingPlan,
    /// Caller-supplied hint: interface number of the node written to
    /// (`None` = unknown layout; full sequence still sent).
    pub iface: Option<u8>,
    /// True iff the multitouch-first sequence wrote without error on this node.
    pub multitouch_accepted: bool,
}

/// [`init_usb`] recording which interface accepted multitouch.
/// Idempotent: safe to re-run on the same node or a sibling interface node.
pub fn init_usb_recorded(
    sender: &dyn FeatureSender,
    requested_hz: u32,
    iface: Option<u8>,
) -> Result<UsbInitOutcome> {
    let plan = init_usb(sender, requested_hz)?;
    if let Some(n) = iface {
        log::debug!("USB init accepted on interface {n} (multitouch 02 01 sent)");
    } else {
        log::debug!("USB init accepted on unknown interface (multitouch 02 01 sent)");
    }
    Ok(UsbInitOutcome {
        plan,
        iface,
        multitouch_accepted: true,
    })
}

/// Resume re-init: re-send multitouch enable FIRST.
///
/// Resume regression (RESEARCH §6): Trackpad 2 USB drops out of multitouch
/// mode across a power transition (report `0x02` shrinks 21→8 bytes; clicks
/// survive, motion lost until re-init). The resume path MUST re-run the full
/// USB sequence starting at multitouch enable.
///
/// Production entry for the resume path (`ltd resume` hook/one-shot and the
/// daemon belt-and-braces tick): idempotent, same bytes as init.
pub fn resume_usb(
    sender: &dyn FeatureSender,
    requested_hz: u32,
    iface: Option<u8>,
) -> Result<UsbInitOutcome> {
    log::info!("resume re-init: re-sending multitouch enable first (21→8 byte dropout fix)");
    init_usb_recorded(sender, requested_hz, iface)
}

/// [`resume_usb`] with whole-sequence retry: same posture as
/// [`init_usb_with_retry`] — transient failures re-run from multitouch
/// enable, permanent errors fail fast.
pub fn resume_usb_with_retry(
    sender: &dyn FeatureSender,
    requested_hz: u32,
    iface: Option<u8>,
) -> Result<UsbInitOutcome> {
    let mut last_err = None;
    for attempt in 1..=DEFAULT_INIT_ATTEMPTS {
        match resume_usb(sender, requested_hz, iface) {
            Ok(outcome) => return Ok(outcome),
            Err(e) => {
                if !is_transient_send_error(&e) {
                    log::debug!("permanent resume re-init error, not retrying sequence: {e:#}");
                    return Err(e).with_context(|| {
                        format!("resume re-init failed after {attempt} attempt(s)")
                    });
                }
                log::warn!(
                    "resume re-init attempt {attempt}/{DEFAULT_INIT_ATTEMPTS} failed: {e:#}"
                );
                last_err = Some(e);
                std::thread::sleep(std::time::Duration::from_millis(100 * u64::from(attempt)));
            }
        }
    }
    Err(last_err.expect("retry loop always errors here"))
        .with_context(|| format!("resume re-init failed after {DEFAULT_INIT_ATTEMPTS} attempts"))
}

/// [`resume_usb`] + best-effort `HIDIOCGFEATURE` verify of the polling report.
///
/// Same contract as [`init_usb_verified`]: only an `Ok(false)` mismatch
/// re-runs the whole sequence from multitouch enable; an unreadable verify
/// (`Err`) is a best-effort warning, not fatal.
pub fn resume_usb_verified(
    sender: &dyn FeatureSender,
    verifier: &dyn ReportVerifier,
    requested_hz: u32,
    iface: Option<u8>,
) -> Result<UsbInitOutcome> {
    let mut last_mismatch = 0u32;
    for attempt in 1..=DEFAULT_INIT_ATTEMPTS {
        let outcome = resume_usb_with_retry(sender, requested_hz, iface)?;
        let expected = polling_report(outcome.plan.x);
        match verifier.verify(&expected) {
            Ok(true) => {
                return Ok(outcome);
            }
            Ok(false) => {
                last_mismatch += 1;
                if attempt >= DEFAULT_INIT_ATTEMPTS {
                    break;
                }
                log::warn!(
                    "resume polling verify mismatch (attempt {attempt}/{DEFAULT_INIT_ATTEMPTS}); re-running from multitouch enable"
                );
                std::thread::sleep(std::time::Duration::from_millis(100 * u64::from(attempt)));
            }
            Err(e) => {
                log::warn!(
                    "resume polling verify unreadable: {e:#}; accepting re-init (firmware may NAK reads)"
                );
                return Ok(outcome);
            }
        }
    }
    anyhow::bail!("resume polling verify mismatch after {DEFAULT_INIT_ATTEMPTS} attempts ({last_mismatch} mismatches)");
}

/// Read-back side of verify-after-write. Real hardware vs. test stub.
pub trait ReportVerifier {
    fn verify(&self, expected: &[u8]) -> Result<bool>;
}

/// [`ReportVerifier`] that reads back via `HIDIOCGFEATURE`.
pub struct HidrawVerifier {
    pub devnode: String,
}

impl ReportVerifier for HidrawVerifier {
    fn verify(&self, expected: &[u8]) -> Result<bool> {
        verify_report(&self.devnode, expected)
    }
}

/// In-memory [`ReportVerifier`] for unit tests.
#[derive(Default)]
pub struct StubVerifier {
    pub results: RefCell<Vec<Result<bool>>>,
    pub calls: RefCell<Vec<Vec<u8>>>,
}

impl StubVerifier {
    pub fn with_results(results: Vec<Result<bool>>) -> Self {
        Self {
            results: RefCell::new(results.into_iter().rev().collect()),
            calls: RefCell::new(Vec::new()),
        }
    }
}

impl ReportVerifier for StubVerifier {
    fn verify(&self, expected: &[u8]) -> Result<bool> {
        self.calls.borrow_mut().push(expected.to_vec());
        self.results.borrow_mut().pop().unwrap_or(Ok(true))
    }
}

/// [`init_usb`] + best-effort `HIDIOCGFEATURE` verify of the polling report.
///
/// Only an `Ok(false)` mismatch re-runs the whole sequence from multitouch
/// enable (up to [`DEFAULT_INIT_ATTEMPTS`]×, no sleep after the final
/// attempt). An unreadable verify (`Err` — some firmware NAKs reads) is a
/// best-effort warning, not fatal: init still succeeds.
pub fn init_usb_verified(
    sender: &dyn FeatureSender,
    verifier: &dyn ReportVerifier,
    requested_hz: u32,
    iface: Option<u8>,
) -> Result<UsbInitOutcome> {
    let mut last_mismatch = 0u32;
    for attempt in 1..=DEFAULT_INIT_ATTEMPTS {
        let plan = init_usb_with_retry(sender, requested_hz)?;
        let expected = polling_report(plan.x);
        match verifier.verify(&expected) {
            Ok(true) => {
                return Ok(UsbInitOutcome {
                    iface,
                    multitouch_accepted: true,
                    plan,
                });
            }
            Ok(false) => {
                last_mismatch += 1;
                if attempt >= DEFAULT_INIT_ATTEMPTS {
                    break;
                }
                log::warn!(
                    "polling verify mismatch (attempt {attempt}/{DEFAULT_INIT_ATTEMPTS}); re-running from multitouch enable"
                );
                std::thread::sleep(std::time::Duration::from_millis(100 * u64::from(attempt)));
            }
            Err(e) => {
                log::warn!(
                    "polling verify unreadable: {e:#}; accepting init (firmware may NAK reads)"
                );
                return Ok(UsbInitOutcome {
                    iface,
                    multitouch_accepted: true,
                    plan,
                });
            }
        }
    }
    anyhow::bail!("polling verify mismatch after {DEFAULT_INIT_ATTEMPTS} attempts ({last_mismatch} mismatches)");
}

/// Device-ready event emitted after successful init (or immediately for BT).
/// The daemon proxy subscribes via [`DeviceReadyHub`]; init holds
/// no reference to clicks code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceReadyEvent {
    pub devnode: String,
    pub transport: Transport,
    pub kind: ReadyKind,
}

/// Bluetooth path: single node + init reports, then device-ready.
///
/// Sends [`send_bt_init`] (`F1 02 01` multitouch + `F2 21 01` host-click ON)
/// best-effort via [`send_bt_init_hidraw`]: failures warn and bring-up
/// continues to Ready (kernel passthrough stays live), never panics.
pub fn init_bluetooth(devnode: &str) -> DeviceReadyEvent {
    if let Err(e) = send_bt_init_hidraw(devnode) {
        log::warn!(
            "BT {devnode}: init reports best-effort failed ({e:#}); continuing to ready (passthrough still live)"
        );
    }
    log::info!("BT {devnode}: single-node path — device ready");
    DeviceReadyEvent {
        devnode: devnode.to_string(),
        transport: Transport::Bluetooth,
        kind: ReadyKind::Ready,
    }
}

/// Constructor for the USB device-ready event (call after [`init_usb`]).
pub fn usb_ready(devnode: &str) -> DeviceReadyEvent {
    DeviceReadyEvent {
        devnode: devnode.to_string(),
        transport: Transport::Usb,
        kind: ReadyKind::Ready,
    }
}

/// Constructor for the detach event (call after a disengage path).
/// Distinct from [`usb_ready`]/[`init_bluetooth`] so subscribers can tell
/// detach apart from ready.
pub fn detached(devnode: &str, transport: Transport) -> DeviceReadyEvent {
    DeviceReadyEvent {
        devnode: devnode.to_string(),
        transport,
        kind: ReadyKind::Detached,
    }
}

/// Listener callback type for [`DeviceReadyHub`].
pub type DeviceReadyCallback = dyn Fn(&DeviceReadyEvent) + Send + Sync;

/// Fan-out hook for device-ready events. The daemon proxy subscribes;
/// init only emits. Listeners run on snapshots outside the lock, so a
/// listener may (un)subscribe re-entrantly without deadlock; a poisoned
/// mutex is recovered instead of panicking (daemon never-panic contract).
#[derive(Default)]
pub struct DeviceReadyHub {
    listeners: Mutex<Vec<Arc<DeviceReadyCallback>>>,
}

impl DeviceReadyHub {
    pub fn new() -> Self {
        Self::default()
    }

    /// Subscribe a listener. Returns index.
    pub fn subscribe<F>(&self, f: F) -> usize
    where
        F: Fn(&DeviceReadyEvent) + Send + Sync + 'static,
    {
        let mut guard = self.listeners.lock().unwrap_or_else(|e| e.into_inner());
        guard.push(Arc::new(f));
        guard.len() - 1
    }

    /// Emit to all listeners; a panicking listener is isolated so init
    /// (and passthrough) is never taken down by clicks.
    pub fn emit(&self, event: &DeviceReadyEvent) {
        let snapshot: Vec<Arc<DeviceReadyCallback>> = self
            .listeners
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        for listener in snapshot.iter() {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| listener(event)));
        }
    }

    pub fn listener_count(&self) -> usize {
        self.listeners
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    #[test]
    fn default_110_maps_to_0x23() {
        let plan = resolve_polling(crate::config::DEFAULT_POLLING_HZ).unwrap();
        assert_eq!(plan.requested_hz, 110);
        assert_eq!(plan.x, MIN_X_FOR_CAP);
        assert_eq!(plan.x, 0x23);
        assert!((plan.effective_hz - 110.0).abs() < 1e-6);
    }

    #[test]
    fn above_cap_is_clamped_never_sent() {
        // Defense in depth: a 500 Hz override must still land on X >= 0x23.
        let plan = resolve_polling(500).unwrap();
        assert_eq!(plan.x, MIN_X_FOR_CAP);
        assert!(plan.effective_hz <= EFFECTIVE_CAP_HZ + 1e-6);
        // Theoretical reflects the request's meaning, not the clamped wire byte.
        assert!((plan.theoretical_hz - 3850.0 / 8.0).abs() < 1e-9);
    }

    #[test]
    fn low_rate_passes_through() {
        let plan = resolve_polling(60).unwrap();
        assert_eq!(plan.x, 64); // round(3850/60)
        assert!((plan.effective_hz - 60.15625).abs() < 1e-6);
    }

    #[test]
    fn ninety_hz_maps_honestly() {
        let plan = resolve_polling(90).unwrap();
        assert_eq!(plan.x, 43); // round(3850/90); raw 43 > 35 so unclamped
        assert!((plan.theoretical_hz - 3850.0 / 43.0).abs() < 1e-9);
    }

    #[test]
    fn rejects_zero_huge_and_below_floor() {
        assert!(resolve_polling(0).is_err());
        assert!(resolve_polling(100_000).is_err());
        // 1 Hz would silently round to X=255 (~15.1 Hz): reject instead.
        assert!(resolve_polling(1).is_err());
        assert!(resolve_polling(15).is_err());
        let plan = resolve_polling(16).unwrap();
        assert_eq!(plan.x, 241); // round(3850/16)
    }

    #[test]
    fn polling_report_bytes() {
        assert_eq!(polling_report(35), [153, 242, 35]);
        assert_eq!(polling_report(8), [0x99, 0xF2, 0x08]);
    }

    #[test]
    fn ioctl_encoding_pins_linux_layout() {
        // dir=3 (_IOC_WRITE|_IOC_READ) << 30 | len << 16 | 'H'(0x48) << 8 | nr.
        // Ground truth: linux/hidraw.h HIDIOCSFEATURE nr 0x06, HIDIOCGFEATURE nr 0x07.
        assert_eq!(hidiocsfeature_request(2), 0xC002_4806);
        assert_eq!(hidiocsfeature_request(3), 0xC003_4806);
        assert_eq!(hidiocgfeature_request(3), 0xC003_4807);
    }

    #[test]
    fn ioctl_dir_matches_host_header() {
        // Cross-check the direction bits against the host kernel header so a
        // wrong-dir regression fails loudly instead of passing pinned values.
        let Ok(text) = std::fs::read_to_string("/usr/include/linux/hidraw.h") else {
            return; // headers absent (non-dev machine): pinned test above still guards.
        };
        for macro_name in ["HIDIOCSFEATURE", "HIDIOCGFEATURE"] {
            let line = text
                .lines()
                .find(|l| l.contains(macro_name))
                .unwrap_or_else(|| panic!("{macro_name} missing from host hidraw.h"));
            assert!(
                line.contains("_IOC_WRITE|_IOC_READ") || line.contains("_IOC_READ|_IOC_WRITE"),
                "{macro_name} not _IOC_WRITE|_IOC_READ in host header: {line}"
            );
        }
        // And our encoder must agree with dir=3 for those macros.
        assert_eq!(hidiocsfeature_request(2) >> 30, 3);
        assert_eq!(hidiocgfeature_request(3) >> 30, 3);
    }

    #[test]
    fn verify_comparison_is_prefix_exact() {
        assert!(reports_match(&[0x02, 0x01, 0xFF], &[0x02, 0x01]));
        assert!(!reports_match(&[0x02, 0x00], &[0x02, 0x01]));
        assert!(!reports_match(&[0x02], &[0x02, 0x01]));
    }

    #[test]
    fn usb_sequence_order() {
        let rec = Recorder::default();
        let plan = init_usb(&rec, 110).unwrap();
        assert_eq!(plan.x, 0x23);
        assert_eq!(
            *rec.sent.borrow(),
            vec![vec![0x02, 0x01], vec![0x21, 0x01], vec![153, 242, 35],]
        );
    }

    #[test]
    fn disengage_sends_host_click_off_only() {
        let rec = Recorder::default();
        disengage_usb(&rec).unwrap();
        assert_eq!(*rec.sent.borrow(), vec![vec![0x21, 0x00]]);
    }

    #[test]
    fn bt_init_sequence_order() {
        // Multitouch first, then host-click ON — old driver + kernel order.
        let rec = Recorder::default();
        send_bt_init(&rec).unwrap();
        assert_eq!(
            *rec.sent.borrow(),
            vec![vec![0xF1, 0x02, 0x01], vec![0xF2, 0x21, 0x01]]
        );
    }

    #[test]
    fn bt_init_idempotent_rerun_sends_same_reports() {
        // Safe re-run on every BT start/reconnect: same two bytes each time.
        let rec = Recorder::default();
        send_bt_init(&rec).unwrap();
        send_bt_init(&rec).unwrap();
        let sent = rec.sent.borrow();
        assert_eq!(sent.len(), 4);
        assert_eq!(sent[0], vec![0xF1, 0x02, 0x01]);
        assert_eq!(sent[1], vec![0xF2, 0x21, 0x01]);
        assert_eq!(sent[2], sent[0]);
        assert_eq!(sent[3], sent[1]);
    }

    #[test]
    fn bt_init_propagates_sender_errors() {
        struct FailAll;
        impl FeatureSender for FailAll {
            fn send(&self, _report: &[u8]) -> Result<()> {
                Err(anyhow::anyhow!("no hardware"))
            }
        }
        assert!(send_bt_init(&FailAll).is_err());
    }

    #[test]
    fn bt_init_hidraw_missing_node_errors() {
        // hidraw convenience propagates (caller downgrades to warning).
        assert!(send_bt_init_hidraw("/nonexistent-hidraw-xyz").is_err());
    }

    #[test]
    fn bt_bring_up_reaches_ready_without_hardware() {
        // init_bluetooth is best-effort: a missing node warns, still Ready.
        let ev = init_bluetooth("/nonexistent-hidraw-xyz");
        assert_eq!(ev.transport, Transport::Bluetooth);
        assert_eq!(ev.devnode, "/nonexistent-hidraw-xyz");
        assert_eq!(ev.kind, ReadyKind::Ready);
    }

    #[test]
    fn detach_event_distinct_from_ready() {
        let ready = usb_ready("/dev/hidraw1");
        let off = detached("/dev/hidraw1", Transport::Usb);
        assert_eq!(ready.kind, ReadyKind::Ready);
        assert_eq!(off.kind, ReadyKind::Detached);
        assert_ne!(ready, off);
        let bt_off = detached("/dev/hidraw9", Transport::Bluetooth);
        assert_eq!(bt_off.kind, ReadyKind::Detached);
    }

    #[test]
    fn hub_supports_reentrant_subscribe() {
        let hub = Arc::new(DeviceReadyHub::new());
        let hub2 = Arc::clone(&hub);
        hub.subscribe(move |_| {
            hub2.subscribe(|_| {});
        });
        hub.emit(&usb_ready("/dev/hidraw1")); // must not deadlock
        assert_eq!(hub.listener_count(), 2);
    }

    /// Failing sender with a programmed errno + attempt counter.
    struct FailSender {
        attempts: std::cell::Cell<usize>,
        errno: i32,
    }

    impl FeatureSender for FailSender {
        fn send(&self, _report: &[u8]) -> Result<()> {
            self.attempts.set(self.attempts.get() + 1);
            Err(anyhow::Error::from(std::io::Error::from_raw_os_error(
                self.errno,
            )))
        }
    }

    #[test]
    fn retry_transient_until_attempts_exhausted() {
        let sender = FailSender {
            attempts: std::cell::Cell::new(0),
            errno: libc::ENOENT,
        };
        let r = send_with_retry_on(&sender, &[0x02, 0x01], 3, "test-node");
        assert!(r.is_err());
        assert_eq!(sender.attempts.get(), 3);
        assert!(is_transient_send_error(&r.unwrap_err()));
    }

    #[test]
    fn permanent_error_fails_fast_without_sleep() {
        for errno in [libc::EINVAL, libc::ENOTTY, libc::EACCES] {
            let sender = FailSender {
                attempts: std::cell::Cell::new(0),
                errno,
            };
            let before = std::time::Instant::now();
            let r = send_with_retry_on(&sender, &[0x02, 0x01], 5, "test-node");
            assert!(r.is_err(), "errno {errno} should fail");
            assert_eq!(sender.attempts.get(), 1, "errno {errno} must not retry");
            assert!(
                before.elapsed() < std::time::Duration::from_millis(25),
                "errno {errno} must fail fast (no backoff sleep)"
            );
            assert!(!is_transient_send_error(&r.unwrap_err()));
        }
    }
    #[test]
    fn hub_fans_out_and_isolates_panics() {
        let hub = DeviceReadyHub::new();
        let count = Arc::new(AtomicUsize::new(0));
        let c = Arc::clone(&count);
        hub.subscribe(move |_| {
            c.fetch_add(1, Ordering::SeqCst);
        });
        hub.subscribe(|_| panic!("clicks listener blew up"));
        hub.emit(&usb_ready("/dev/hidraw1"));
        assert_eq!(hub.listener_count(), 2);
        assert_eq!(count.load(Ordering::SeqCst), 1);
    }

    /// Flaky sender: fails the first `failures` sends with `errno`, then records.
    struct FlakySender {
        failures: RefCell<usize>,
        errno: i32,
        sent: RefCell<Vec<Vec<u8>>>,
    }

    impl FeatureSender for FlakySender {
        fn send(&self, report: &[u8]) -> Result<()> {
            let mut f = self.failures.borrow_mut();
            if *f > 0 {
                *f -= 1;
                return Err(anyhow::Error::from(std::io::Error::from_raw_os_error(
                    self.errno,
                )));
            }
            self.sent.borrow_mut().push(report.to_vec());
            Ok(())
        }
    }

    #[test]
    fn retry_recovers_from_transient_flakes() {
        let s = FlakySender {
            failures: RefCell::new(2),
            errno: libc::ENOENT,
            sent: RefCell::new(Vec::new()),
        };
        // init_usb_with_retry re-runs the whole sequence per attempt; 2 transient
        // flakes across attempts still converge to one full 3-report sequence.
        let plan = init_usb_with_retry(&s, 110).unwrap();
        assert_eq!(plan.x, 0x23);
        assert_eq!(s.sent.borrow().len(), 3);
        assert_eq!(s.sent.borrow()[0], vec![0x02, 0x01]);
    }

    #[test]
    fn retry_gives_up_after_persistent_transient_failure() {
        let s = FlakySender {
            failures: RefCell::new(usize::MAX / 2),
            errno: libc::ENOENT,
            sent: RefCell::new(Vec::new()),
        };
        assert!(init_usb_with_retry(&s, 110).is_err());
    }

    #[test]
    fn retry_fails_fast_on_permanent_error() {
        // EINVAL is permanent: no whole-sequence retry, no backoff sleep.
        let s = FlakySender {
            failures: RefCell::new(usize::MAX / 2),
            errno: libc::EINVAL,
            sent: RefCell::new(Vec::new()),
        };
        let before = std::time::Instant::now();
        assert!(init_usb_with_retry(&s, 110).is_err());
        assert!(s.sent.borrow().is_empty());
        assert!(before.elapsed() < std::time::Duration::from_millis(100));
    }

    #[test]
    fn sequence_retry_attempts_exact_count_no_multiplier() {
        // Always-transient sender: each sequence attempt fails on its first
        // report and the mock performs no per-report retry of its own, so the
        // total write count is exactly DEFAULT_INIT_ATTEMPTS — no nesting
        // multiplier between the sequence and per-report layers.
        let sender = FailSender {
            attempts: std::cell::Cell::new(0),
            errno: libc::ENOENT,
        };
        assert!(init_usb_with_retry(&sender, 110).is_err());
        assert_eq!(
            sender.attempts.get(),
            DEFAULT_INIT_ATTEMPTS as usize,
            "sequence layer must attempt exactly DEFAULT_INIT_ATTEMPTS writes"
        );
    }

    #[test]
    fn idempotent_rerun_sends_same_sequence() {
        // Safe re-run on the same node: two consecutive inits emit the same
        // 3-report sequence (multitouch first — resume regression fix).
        let rec = Recorder::default();
        let first = init_usb_recorded(&rec, 110, Some(1)).unwrap();
        let second = init_usb_recorded(&rec, 110, Some(1)).unwrap();
        assert_eq!(first.plan, second.plan);
        assert!(first.multitouch_accepted && second.multitouch_accepted);
        assert_eq!(first.iface, Some(1));
        let sent = rec.sent.borrow();
        assert_eq!(sent.len(), 6);
        assert_eq!(sent[0], vec![0x02, 0x01]);
        assert_eq!(sent[3], vec![0x02, 0x01]);
    }

    #[test]
    fn resume_resends_multitouch_first() {
        let rec = Recorder::default();
        let out = resume_usb(&rec, 110, Some(2)).unwrap();
        assert!(out.multitouch_accepted);
        assert_eq!(rec.sent.borrow()[0], vec![0x02, 0x01]);
        assert_eq!(rec.sent.borrow().len(), 3);
    }

    #[test]
    fn resume_with_retry_recovers_from_transient_flakes() {
        let s = FlakySender {
            failures: RefCell::new(2),
            errno: libc::ENOENT,
            sent: RefCell::new(Vec::new()),
        };
        let out = resume_usb_with_retry(&s, 110, Some(2)).unwrap();
        assert_eq!(out.plan.x, 0x23);
        assert_eq!(out.iface, Some(2));
        assert!(out.multitouch_accepted);
        assert_eq!(s.sent.borrow().len(), 3);
        assert_eq!(s.sent.borrow()[0], vec![0x02, 0x01]);
    }

    #[test]
    fn resume_with_retry_fails_fast_on_permanent_error() {
        let s = FlakySender {
            failures: RefCell::new(usize::MAX / 2),
            errno: libc::EINVAL,
            sent: RefCell::new(Vec::new()),
        };
        let before = std::time::Instant::now();
        assert!(resume_usb_with_retry(&s, 110, None).is_err());
        assert!(s.sent.borrow().is_empty());
        assert!(before.elapsed() < std::time::Duration::from_millis(100));
    }

    #[test]
    fn resume_verified_retries_whole_sequence_on_mismatch() {
        let rec = Recorder::default();
        let verifier = StubVerifier::with_results(vec![Ok(false), Ok(true)]);
        let out = resume_usb_verified(&rec, &verifier, 110, Some(1)).unwrap();
        assert_eq!(out.plan.x, 0x23);
        assert_eq!(out.iface, Some(1));
        // Two full sequences (multitouch first each time).
        assert_eq!(rec.sent.borrow().len(), 6);
        assert_eq!(rec.sent.borrow()[0], vec![0x02, 0x01]);
        assert_eq!(rec.sent.borrow()[3], vec![0x02, 0x01]);
    }

    #[test]
    fn resume_verified_tolerates_unreadable_readback() {
        let rec = Recorder::default();
        let verifier =
            StubVerifier::with_results(vec![Err(anyhow::anyhow!("firmware NAKs reads"))]);
        // Warning, not fatal.
        assert!(resume_usb_verified(&rec, &verifier, 110, None).is_ok());
        assert_eq!(rec.sent.borrow()[0], vec![0x02, 0x01]);
    }

    #[test]
    fn verified_init_accepts_matching_readback() {
        let rec = Recorder::default();
        let verifier = StubVerifier::with_results(vec![Ok(true)]);
        let out = init_usb_verified(&rec, &verifier, 110, Some(1)).unwrap();
        assert_eq!(out.plan.x, 0x23);
        assert_eq!(verifier.calls.borrow().len(), 1);
    }

    #[test]
    fn verified_init_retries_whole_sequence_on_mismatch() {
        let rec = Recorder::default();
        let verifier = StubVerifier::with_results(vec![Ok(false), Ok(true)]);
        let out = init_usb_verified(&rec, &verifier, 110, None).unwrap();
        assert_eq!(out.plan.x, 0x23);
        // Two full sequences (multitouch first each time).
        assert_eq!(rec.sent.borrow().len(), 6);
        assert_eq!(rec.sent.borrow()[3], vec![0x02, 0x01]);
    }

    #[test]
    fn verified_init_tolerates_unreadable_readback() {
        let rec = Recorder::default();
        let verifier =
            StubVerifier::with_results(vec![Err(anyhow::anyhow!("firmware NAKs reads"))]);
        // Warning, not fatal.
        assert!(init_usb_verified(&rec, &verifier, 110, None).is_ok());
    }

    #[test]
    fn bt_report_constants_pinned() {
        assert_eq!(MULTITOUCH_BT, &[0xF1, 0x02, 0x01]);
        assert_eq!(host_click_bt(true), [0xF2, 0x21, 0x01]);
        assert_eq!(host_click_bt(false), [0xF2, 0x21, 0x00]);
    }

    #[test]
    fn usb_polling_gate_agrees_with_resolve() {
        // Shared gate and the wire resolver must agree on every boundary:
        // doctor and USB init can no longer diverge (finding #16).
        for hz in [0, 1, 15] {
            assert!(
                check_usb_polling_usable(hz).is_err(),
                "{hz} must be unusable"
            );
            assert!(resolve_polling(hz).is_err(), "{hz} must fail resolve");
        }
        for hz in [16, 60, 110, 500] {
            assert!(check_usb_polling_usable(hz).is_ok(), "{hz} must be usable");
            assert!(resolve_polling(hz).is_ok(), "{hz} must resolve");
        }
        assert!(check_usb_polling_usable(70_000).is_err());
        assert!(resolve_polling(70_000).is_err());
    }

    #[test]
    fn config_usb_gate_agrees_with_init() {
        // The config-level gate is the same check init runs: polling 1..=15
        // is syntax-valid yet fails doctor exactly as it fails USB init.
        for hz in [1u32, 5, 15] {
            let mut cfg = crate::config::Config::default();
            cfg.device.polling_rate = hz;
            cfg.validate().unwrap();
            assert!(
                validate_config_for_usb(&cfg).is_err(),
                "{hz} must be unusable"
            );
            assert!(resolve_polling(hz).is_err());
        }
        for hz in [16u32, 60, 110] {
            let mut cfg = crate::config::Config::default();
            cfg.device.polling_rate = hz;
            cfg.validate().unwrap();
            assert!(validate_config_for_usb(&cfg).is_ok(), "{hz} must be usable");
            assert!(resolve_polling(hz).is_ok());
        }
    }

    #[test]
    fn usb_warnings_cover_unreachable_thresholds_only() {
        // Defaults and the nominal-max pressure are clean.
        assert!(usb_applicability_warnings(&crate::config::Config::default()).is_empty());
        let mut nominal = crate::config::Config::default();
        nominal.click.sensitivity = u16::from(crate::apple_parse::PRESSURE_VALID_MAX);
        assert!(usb_applicability_warnings(&nominal).is_empty());
        // The reserved band warns but still validates.
        for s in [254u16, 255] {
            let mut cfg = crate::config::Config::default();
            cfg.click.sensitivity = s;
            cfg.validate().unwrap();
            let warnings = usb_applicability_warnings(&cfg);
            assert_eq!(warnings.len(), 1, "sensitivity {s}");
            assert!(warnings[0].contains("sensitivity"), "{}", warnings[0]);
            assert!(validate_config_for_usb(&cfg).is_ok());
        }
        // Armed force level beyond the nominal max warns (still valid);
        // exactly at the max stays silent.
        let mut armed = crate::config::Config::default();
        armed.force.force_offset = 223; // 30 + 223 = 253
        armed.validate().unwrap();
        assert!(validate_config_for_usb(&armed).unwrap().is_empty());
        armed.force.force_offset = 230; // 30 + 230 = 260 > 253
        armed.validate().unwrap();
        let warnings = validate_config_for_usb(&armed).unwrap();
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].contains("[force]"), "{}", warnings[0]);
        // Disabled force never warns.
        let mut off = crate::config::Config::default();
        off.force.force_offset = 0;
        assert!(validate_config_for_usb(&off).unwrap().is_empty());
        // Owner tune stays clean: 30 + 130 = 160 <= 253.
        let mut tune = crate::config::Config::default();
        tune.force.force_offset = 130;
        assert!(validate_config_for_usb(&tune).unwrap().is_empty());
    }

    #[test]
    fn force_warnings_agree_with_shared_threshold() {
        // Doctor warnings must fire exactly when the single shared threshold
        // exceeds the nominal max; disabled force never warns.
        for (sensitivity, offset) in [
            (30u16, 0u16),
            (30, 130),
            (30, 223),
            (30, 230),
            (0, 255),
            (255, 255),
            (254, 10),
        ] {
            let mut cfg = crate::config::Config::default();
            cfg.click.sensitivity = sensitivity;
            cfg.force.force_offset = offset;
            let shared = crate::config::force_threshold_value(sensitivity, offset);
            assert_eq!(
                shared,
                crate::clicks::ClickMachine::force_threshold(&cfg),
                "shared helper must match runtime for {sensitivity}+{offset}"
            );
            let warns = usb_applicability_warnings(&cfg)
                .iter()
                .any(|w| w.contains("[force]"));
            let expect =
                shared.is_some_and(|t| t > u16::from(crate::apple_parse::PRESSURE_VALID_MAX));
            assert_eq!(
                warns, expect,
                "force warn mismatch for {sensitivity}+{offset}"
            );
        }
    }
}
