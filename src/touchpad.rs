//! Opt-in session for one generic touchpad (`[touchpad]`).
//!
//! It is separate from the Apple session: its own proxy, pump thread and
//! virtual devices, so both can run at once and neither changes the other.
//! Nothing here opens or grabs a device unless `[touchpad] device` is set.
//!
//! The native touchpad comes back in every case. A read or output error ends
//! the session through the proxy's teardown, which releases the grab first.
//! Shutdown does the same. A crash closes the grabbed file, which releases it
//! in the kernel. A pump thread that panics or hangs is noticed by
//! [`TouchpadSession::tick`], which releases the grab without needing that
//! thread and then stops the daemon.

use std::fs::File;
use std::os::unix::fs::OpenOptionsExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};
use toml::Table;

use crate::apple_parse::TouchSource;
use crate::clicks::{AxisRange, PadGeometry};
use crate::config::{ClickConfig, Config, ForceConfig, HapticsConfig, PadId};
use crate::control::live::{Buzz, Feed};
use crate::control::state::{Live, Native, Trackpad};
use crate::daemon::{lock_bounded, PumpManager, PROXY_ACQUIRE_TIMEOUT, STATE_PATIENCE};
use crate::display::DisplayRate;
use crate::evdev_generic::{self, EvdevPad, PadInfo, PadIo};
use crate::haptic_pad::{HostHaptics, PadHaptic};
use crate::init::{DeviceReadyEvent, ReadyKind, Transport};
use crate::proxy::{
    ClickProxy, DualSink, GrabDevice, HapticSender, ProxySettings, RealUinput, UinputSink,
    ABS_MT_PRESSURE,
};
use crate::pump::{spawn_pump, PumpSource};

/// Between looks for a pad that is absent or whose session ended.
const SCAN_INTERVAL: Duration = Duration::from_secs(2);
/// Between looks at a pad that is being touched and so cannot be taken over.
const BUSY_INTERVAL: Duration = Duration::from_millis(250);
/// After a pad could not be taken over.
const FAILURE_INTERVAL: Duration = Duration::from_secs(30);
/// A pump thread that holds the proxy this long is stuck: frames take well
/// under a millisecond.
const STUCK_AFTER: Duration = Duration::from_secs(3);

/// The pad `[touchpad] device` means, or why there is none.
fn select<'a>(device: &str, pads: &'a [PadInfo]) -> Result<&'a PadInfo> {
    let auto = device == "auto";
    let matching: Vec<&PadInfo> = pads
        .iter()
        .filter(|pad| {
            if auto {
                pad.is_builtin() && pad.unsupported.is_none()
            } else {
                pad.name == device
            }
        })
        .collect();
    match matching[..] {
        [pad] => match &pad.unsupported {
            None => Ok(pad),
            Some(reason) => bail!("'{device}' is not supported: {reason}"),
        },
        [] if auto => {
            bail!("no supported built-in touchpad found; select an external touchpad by name")
        }
        [] => bail!("no touchpad named '{device}' found"),
        _ if auto => bail!(
            "several touchpads found, set [touchpad] device to one of: {}",
            matching
                .iter()
                .map(|pad| format!("'{}'", pad.name))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        _ => bail!("several touchpads are named '{device}', so none can be chosen"),
    }
}

/// Settings changed from their defaults that do nothing on a generic pad.
/// `click` and `force` say which pressure levels work there.
fn inactive_settings(cfg: &Config, pad: &PadInfo, click: bool, force: bool) -> Vec<&'static str> {
    let default = Config::default();
    let click_actions = ClickConfig {
        sensitivity: default.click.sensitivity,
        margin: default.click.margin,
        ..cfg.click.clone()
    };
    let haptics = HapticsConfig {
        single_release_haptic: default.haptics.single_release_haptic,
        single_release_ms: default.haptics.single_release_ms,
        ..cfg.haptics.clone()
    };
    let force_actions = ForceConfig {
        force_offset: default.force.force_offset,
        direct_rise: default.force.direct_rise,
        direct_offset: default.force.direct_offset,
        // Also used by slides and gestures.
        combo_stagger_ms: default.force.combo_stagger_ms,
        ..cfg.force.clone()
    };
    [
        (
            "[device] polling_rate (Apple USB only)",
            cfg.device != default.device,
        ),
        (
            "[haptics] (no driver-controlled haptics)",
            !pad.host_haptics && cfg.haptics != default.haptics,
        ),
        (
            "[haptics] except single_release_haptic and single_release_ms (use [touchpad] haptic_strength)",
            pad.host_haptics && haptics != default.haptics,
        ),
        (
            "[touchpad] haptic_strength (no driver-controlled haptics)",
            !pad.host_haptics && cfg.touchpad.haptic_strength != default.touchpad.haptic_strength,
        ),
        (
            "[click] sensitivity and margin (Apple units; use [touchpad] press_pressure and release_pressure)",
            cfg.click.sensitivity != default.click.sensitivity
                || cfg.click.margin != default.click.margin,
        ),
        (
            "[force] force_offset (Apple units; use [touchpad] force_pressure)",
            cfg.force.force_offset != default.force.force_offset,
        ),
        (
            "[force] direct_rise and direct_offset (Magic Trackpads only)",
            cfg.force.direct_rise != default.force.direct_rise
                || cfg.force.direct_offset != default.force.direct_offset,
        ),
        (
            "[click] click_1..5 (separate buttons)",
            !click && !pad.is_clickpad() && click_actions != default.click,
        ),
        (
            "[force] actions and timing",
            !force && force_actions != default.force,
        ),
        (
            "[gesture] (it cannot track five fingers)",
            !pad.counts_five() && cfg.gesture != default.gesture,
        ),
        ("[spoof.force]", !force && !cfg.spoof.force.is_empty()),
        (
            "[touchpad] pressures",
            !click && cfg.touchpad.press_pressure > 0,
        ),
    ]
    .into_iter()
    .filter_map(|(setting, inactive)| inactive.then_some(setting))
    .collect()
}

/// The user's settings as they apply to this pad: haptics of its own or none,
/// and pressure limits that match the codes [`EvdevPad`] reports instead of
/// Apple's.
fn pad_config(cfg: &Config, force: bool, haptics: bool) -> Config {
    let mut cfg = cfg.clone();
    cfg.haptics = HapticsConfig {
        haptic: if haptics {
            cfg.touchpad.haptic_strength
        } else {
            0
        },
        force_haptic: None,
        single_release_haptic: cfg.haptics.single_release_haptic,
        single_release_ms: cfg.haptics.single_release_ms,
        ..HapticsConfig::default()
    };
    cfg.click.sensitivity = evdev_generic::CODE_SENSITIVITY;
    cfg.click.margin = evdev_generic::CODE_MARGIN;
    // It gets the pressure in steps, so nothing is quick or slow.
    cfg.force.direct_rise = 0;
    cfg.force.force_offset = if force {
        evdev_generic::CODE_FORCE_OFFSET
    } else {
        0
    };
    cfg
}

/// Finger counts, from one, with a `[click]` action of the user's own. For the
/// others the pad's click stays with the desktop, which knows button areas.
fn click_actions(cfg: &Config) -> [bool; 5] {
    let default = Config::default();
    std::array::from_fn(|index| {
        let count = cfg.select_count("click", index as u8 + 1);
        cfg.click_action(count).ok() != default.click_action(count).ok()
    })
}

/// `ltd doctor`'s view of the touchpads, from sysfs only.
#[derive(Debug, Default)]
pub struct Report {
    pub text: String,
    /// The configured touchpad was found, and the service will try to use it.
    pub selected: bool,
    /// A touchpad is configured but cannot be used.
    pub failed: bool,
}

pub fn report(cfg: Option<&Config>, input_root: &str) -> Report {
    let pads = evdev_generic::scan(input_root);
    let mut report = Report::default();
    let device = cfg.map_or("", |cfg| cfg.touchpad.device.as_str());
    let chosen = (!device.is_empty()).then(|| select(device, &pads));
    for pad in &pads {
        let tier = if pad.host_haptics {
            "L2s: pressure and driver haptics"
        } else if pad.has_pressure {
            "L1: pressure, no driver haptics"
        } else {
            "L0: no pressure"
        };
        let used = matches!(chosen, Some(Ok(found)) if found == pad);
        let (mark, state) = match &pad.unsupported {
            Some(reason) => ("..", format!("not supported: {reason}")),
            None if used => ("ok", "selected in [touchpad]".to_string()),
            None => (
                "..",
                format!(
                    "supported but not used; opt in with [touchpad] device = \"{}\"",
                    pad.name
                ),
            ),
        };
        report.text.push_str(&format!(
            "[{mark}] touchpad '{}' (/dev/input/{}, tier {tier}): {state}\n",
            pad.name, pad.event
        ));
    }
    let Some(cfg) = cfg else { return report };
    match chosen {
        None => {}
        Some(Err(error)) => {
            report
                .text
                .push_str(&format!("[FAIL] [touchpad]: {error:#}\n"));
            report.failed = true;
        }
        Some(Ok(pad)) => {
            report.selected = cfg.enhanced_clicks;
            if !cfg.enhanced_clicks {
                report
                    .text
                    .push_str("[warn] [touchpad] is inactive: enhanced_clicks = false\n");
            }
            let click = pad.has_pressure && (pad.host_haptics || cfg.touchpad.press_pressure > 0);
            let force = click && cfg.touchpad.force_pressure > 0;
            for setting in inactive_settings(&cfg.for_trackpad(&pad.pad_id()), pad, click, force) {
                report
                    .text
                    .push_str(&format!("[..] inactive on this touchpad: {setting}\n"));
            }
            if pad.has_pressure && !click {
                report.text.push_str(
                    "[..] pressure clicks are off: set [touchpad] press_pressure and release_pressure to use click and force\n",
                );
            }
            // Reading these needs the device itself, which doctor leaves alone.
            report.text.push_str(
                "[..] not checked here: whether the touchpad tracks every finger and the pressures fit its range; the service checks when it starts, see `journalctl -u linux-trackpad-driver`\n",
            );
        }
    }
    report
}

/// Grabs the open file a touchpad is read from, and only while the pad is not
/// in use: a touch the desktop saw begin must also be seen ending there.
struct PadGrab<I> {
    io: I,
    grabbed: AtomicBool,
}

impl<I: PadIo + Send> GrabDevice for PadGrab<I> {
    fn grab(&self) -> Result<()> {
        if self.is_grabbed() {
            return Ok(());
        }
        self.io.set_grab(true).context("grabbing the touchpad")?;
        if !evdev_generic::is_idle(&self.io).unwrap_or(false) {
            self.ungrab();
            bail!("the touchpad is being touched");
        }
        self.grabbed.store(true, Ordering::SeqCst);
        Ok(())
    }

    fn ungrab(&self) {
        // Fails only when the pad is gone or not grabbed.
        let _ = self.io.set_grab(false);
        self.grabbed.store(false, Ordering::SeqCst);
    }

    fn is_grabbed(&self) -> bool {
        self.grabbed.load(Ordering::SeqCst)
    }
}

type PadManager =
    PumpManager<PadGrab<File>, DualSink<RealUinput, RealUinput>, Option<PadHaptic>, PumpSource>;

/// A touchpad that is grabbed and served.
struct LivePad {
    id: PadId,
    /// Its node, which no other pad has.
    event: String,
    manager: PadManager,
    worker: JoinHandle<()>,
    /// The grabbed open file, to release it without the pump's help.
    grabbed: File,
    haptics: Option<HostHaptics>,
    /// Force clicks work on this pad.
    force: bool,
    geometry: PadGeometry,
    pressure: Option<AxisRange>,
}

#[derive(Debug, PartialEq, Eq)]
enum Health {
    Serving,
    /// The session released the pad itself: unplugged or an I/O error.
    Ended,
    /// The pump thread died or hangs. Its grab is released.
    Stuck,
}

/// Check the session, releasing the pad directly if its pump cannot.
fn health<G, U, H, S>(
    proxy: &Mutex<ClickProxy<G, U, H, S>>,
    pad: &impl PadIo,
    worker_finished: bool,
    patience: Duration,
) -> Health
where
    G: GrabDevice,
    U: UinputSink,
    H: HapticSender,
    S: TouchSource,
{
    if !worker_finished {
        if let Some(proxy) = lock_bounded(proxy, patience) {
            return if proxy.is_attached() {
                Health::Serving
            } else {
                Health::Ended
            };
        }
    }
    let _ = pad.set_grab(false);
    Health::Stuck
}

/// The daemon's handle on the configured touchpad.
pub struct TouchpadSession {
    /// `None` when the feature is off.
    cfg: Option<Config>,
    /// Kept up to date by the daemon loop.
    display: Arc<DisplayRate>,
    feed: Arc<Feed>,
    live: Option<LivePad>,
    next_scan: Instant,
    /// Last problem logged, so a lasting one is logged once.
    last_problem: String,
}

/// The settings to serve a pad with, or `None` when the feature is off.
fn wanted(cfg: &Config) -> Option<Config> {
    (!cfg.touchpad.device.is_empty() && cfg.enhanced_clicks).then(|| cfg.clone())
}

pub fn warn_if_inactive(cfg: &Config) {
    if !cfg.touchpad.device.is_empty() && !cfg.enhanced_clicks {
        log::warn!("touchpad: [touchpad] is inactive because enhanced_clicks = false");
    }
}

impl TouchpadSession {
    pub fn new(cfg: &Config, display: Arc<DisplayRate>, feed: Arc<Feed>) -> Self {
        warn_if_inactive(cfg);
        Self {
            cfg: wanted(cfg),
            display,
            feed,
            live: None,
            next_scan: Instant::now(),
            last_problem: String::new(),
        }
    }

    /// Switch to `cfg`, or return false while the pad is in use. The pad is
    /// taken over again only when `[touchpad]` itself changed, since that can
    /// mean another pad or other virtual devices.
    pub fn apply_config(&mut self, cfg: &Config, now: Instant) -> bool {
        let cfg = wanted(cfg);
        if self.cfg == cfg {
            return true;
        }
        if let Some(live) = &self.live {
            match (&self.cfg, &cfg) {
                (Some(old), Some(new)) if old.touchpad == new.touchpad => {
                    let new = new.for_trackpad(&live.id);
                    if new != old.for_trackpad(&live.id) && !live.reconfigure(&new) {
                        return false;
                    }
                }
                _ if live.retire() => self.shutdown(),
                _ => return false,
            }
        }
        self.cfg = cfg;
        // It may name a pad only the previous user's settings know.
        self.last_problem.clear();
        if self.live.is_none() {
            self.next_scan = now;
        }
        true
    }

    /// Check the live session, or look for the pad when it is time to. An
    /// error means the pump failed: the pad is native again and the daemon
    /// must exit, which also removes the virtual devices.
    pub fn tick(&mut self, now: Instant) -> Result<()> {
        let Some(cfg) = &self.cfg else { return Ok(()) };
        if let Some(live) = &self.live {
            match live.health() {
                Health::Serving => {
                    if live.haptics.as_ref().is_some_and(HostHaptics::is_stale) {
                        log::info!("touchpad: taking its haptics over again after a suspend");
                        self.shutdown();
                        self.next_scan = now;
                    }
                }
                Health::Ended => {
                    log::warn!("touchpad: session ended, the native touchpad is back");
                    self.shutdown();
                    self.next_scan = now + SCAN_INTERVAL;
                }
                Health::Stuck => bail!("the touchpad pump failed; the native touchpad is back"),
            }
            return Ok(());
        }
        if now < self.next_scan {
            return Ok(());
        }
        let pads = evdev_generic::scan(&evdev_generic::input_sysfs_dir());
        let (wait, problem) = match select(&cfg.touchpad.device, &pads) {
            Err(e) => (SCAN_INTERVAL, format!("{e:#}")),
            Ok(pad) => match attach(
                &cfg.for_trackpad(&pad.pad_id()),
                pad,
                &self.display,
                &self.feed,
            ) {
                Ok(Some(live)) => {
                    self.live = Some(live);
                    (SCAN_INTERVAL, String::new())
                }
                Ok(None) => (
                    BUSY_INTERVAL,
                    format!("waiting until nothing touches '{}'", pad.name),
                ),
                Err(e) => (FAILURE_INTERVAL, format!("'{}': {e:#}", pad.name)),
            },
        };
        self.next_scan = now + wait;
        if problem != self.last_problem {
            if !problem.is_empty() {
                log::warn!("touchpad: {problem}; the native touchpad stays in use");
            }
            self.last_problem = problem;
        }
        Ok(())
    }

    /// Every generic touchpad for the control socket. `wanted` are the
    /// latest settings. `None` = busy, ask again.
    pub fn state(
        &self,
        wanted: &Config,
        files: &[(&str, Table)],
        input_root: &str,
    ) -> Option<Vec<Trackpad>> {
        let pads = evdev_generic::scan(input_root);
        let chosen = &wanted.touchpad.device;
        let selected = (!chosen.is_empty()).then(|| select(chosen, &pads));
        let describe = |pad: &PadInfo| {
            let id = pad.pad_id();
            if let Some(live) = self.live.as_ref().filter(|live| live.event == pad.event) {
                let (report_hz, auto_hz) =
                    lock_bounded(live.manager.proxy(), STATE_PATIENCE)?.rates_hz();
                let served = self.cfg.as_ref().map(|cfg| cfg.for_trackpad(&id));
                let own = wanted.for_trackpad(&id);
                let now = Live {
                    native: None,
                    output_hz: served
                        .as_ref()
                        .and_then(|served| served.pointer.output_rate_hz)
                        .or(auto_hz),
                    waiting: served.as_ref() != Some(&own),
                    report_hz,
                };
                let geometry = Some(live.geometry);
                return Some(Trackpad::touchpad(pad, geometry, live.pressure, now, files));
            }
            let native = match &selected {
                _ if pad.unsupported.is_some() => {
                    Native::because("unsupported", pad.unsupported.as_deref().unwrap_or(""))
                }
                Some(Ok(found)) if *found == pad => {
                    if wanted.enhanced_clicks {
                        Native::because("starting", &self.last_problem)
                    } else {
                        Native::new("off")
                    }
                }
                _ => Native::new("not_selected"),
            };
            let now = Live {
                native: Some(native),
                ..Live::default()
            };
            Some(Trackpad::touchpad(pad, None, None, now, files))
        };
        pads.iter().map(describe).collect()
    }

    /// Play a feedback if this is the pad served, as `wanted` has it, but at
    /// the strength it was taken over with: the kernel has that one.
    pub fn buzz(&self, node: &str, kind: Buzz, wanted: &Config) {
        let Some(live) = self.live.as_ref().filter(|live| live.event == node) else {
            return;
        };
        let own = wanted.for_trackpad(&live.id);
        let own = pad_config(&own, live.force, live.haptics.is_some());
        if let Some(proxy) = lock_bounded(live.manager.proxy(), STATE_PATIENCE) {
            proxy.buzz(&own, kind);
        }
    }

    /// Give the pad back and remove its virtual devices. Safe to repeat.
    pub fn shutdown(&mut self) {
        if let Some(live) = self.live.take() {
            live.close();
        }
    }
}

impl Drop for TouchpadSession {
    fn drop(&mut self) {
        self.shutdown();
    }
}

impl LivePad {
    fn health(&self) -> Health {
        health(
            self.manager.proxy(),
            &self.grabbed,
            self.worker.is_finished(),
            STUCK_AFTER,
        )
    }

    /// Give the pad back if it is not in use, in one step, so that no touch
    /// can start in between.
    fn retire(&self) -> bool {
        lock_bounded(self.manager.proxy(), PROXY_ACQUIRE_TIMEOUT).is_some_and(|mut proxy| {
            let idle = proxy.is_idle();
            if idle {
                proxy.set_pump_ready(false);
            }
            idle
        })
    }

    /// Change everything but `[touchpad]`. False while the pad is in use.
    fn reconfigure(&self, cfg: &Config) -> bool {
        // One lock for both, so that no click sees only half of the change.
        lock_bounded(self.manager.proxy(), PROXY_ACQUIRE_TIMEOUT).is_some_and(|mut proxy| {
            let applied = proxy.reconfigure(&pad_config(cfg, self.force, self.haptics.is_some()));
            if let (true, PumpSource::Touchpad(source)) = (applied, proxy.source_mut()) {
                source.set_click_actions(click_actions(cfg));
            }
            applied
        })
    }

    fn close(self) {
        // Stops the pump and tears the session down, within a time limit.
        drop(self.manager);
        drop(self.haptics);
        // Already released unless the pump is stuck.
        let _ = self.grabbed.set_grab(false);
        if let crate::pump::WorkerJoin::Panicked(message) =
            crate::pump::join_bounded(self.worker, Duration::from_secs(1))
        {
            log::error!("touchpad: pump thread panicked: {message}");
        }
    }
}

/// libinput reinterprets the buttons of a clickpad, so `extras` must be a mouse
/// node for one ([`RealUinput::new_mouse_extras`]).
fn pad_sink<P, E>(pointer: P, extras: E, pad: &PadInfo, pressure_clicks: bool) -> DualSink<P, E> {
    let sink = DualSink::new(pointer, extras);
    match (pad.is_clickpad(), pressure_clicks) {
        (false, _) => sink,
        (true, false) => sink.with_mouse_extras(),
        (true, true) => sink.with_clickpad(),
    }
}

/// Take over `pad`. `None` = it is being touched, try again soon.
fn attach(
    cfg: &Config,
    pad: &PadInfo,
    display: &Arc<DisplayRate>,
    feed: &Arc<Feed>,
) -> Result<Option<LivePad>> {
    let node = format!("/dev/input/{}", pad.event);
    let file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(&node)
        .with_context(|| format!("opening {node}"))?;
    pad.verify_node(&file)?;
    if !evdev_generic::is_idle(&file).with_context(|| format!("reading {node}"))? {
        return Ok(None);
    }
    let input_root = evdev_generic::input_sysfs_dir();
    let hid_dir = PathBuf::from(format!("{input_root}/{}/device/device", pad.event));
    let mut pad = pad.clone();
    let mut haptics = None;
    if pad.host_haptics {
        match HostHaptics::take(&hid_dir, &pad, &file, cfg.touchpad.haptic_strength) {
            Ok(taken) => haptics = Some(taken),
            Err(e) => {
                log::warn!(
                    "touchpad: cannot control its haptics, it keeps clicking by itself: {e:#}"
                );
                pad.host_haptics = false;
            }
        }
    }
    let pad = &pad;
    let (mut source, mirror) = EvdevPad::new(file.try_clone()?, pad, &cfg.touchpad)?;
    source.set_click_actions(click_actions(cfg));
    let (click, force) = (source.pressure_active(), source.force_active());
    let geometry = source.geometry();
    let pressure = pad.has_pressure.then(|| file.axis(ABS_MT_PRESSURE));
    let pressure = pressure.transpose()?.map(|axis| AxisRange {
        min: axis.minimum,
        max: axis.maximum,
        resolution: axis.resolution,
    });
    if !click {
        // The physical click stays, and so does its own feedback.
        haptics = None;
    }
    let cfg = pad_config(cfg, force, haptics.is_some());
    let sender = haptics.as_ref().map(HostHaptics::sender).transpose()?;

    let uinput = std::env::var("LTD_UINPUT_NODE").unwrap_or("/dev/uinput".to_string());
    let pointer = RealUinput::new_mirror(&uinput, mirror);
    let extras = if pad.is_clickpad() {
        RealUinput::new_mouse_extras(&uinput)
    } else {
        RealUinput::new_extras(&uinput)
    };
    let sink = pad_sink(pointer, extras, pad, click);
    sink.create_pointer()?;
    if let Err(e) = sink.create_extras() {
        log::warn!("touchpad: no virtual keyboard and mouse, their actions are dropped: {e:#}");
    }
    let mut proxy = ClickProxy::new(
        ProxySettings::from(&cfg),
        PadGrab {
            io: file.try_clone()?,
            grabbed: AtomicBool::new(false),
        },
        sink,
        sender,
        PumpSource::Idle,
    )
    .with_native_pad(geometry, pad.kernel_lifts_late);
    proxy.set_display(Arc::clone(display));
    proxy.set_feed(Arc::clone(feed));
    let proxy = Arc::new(Mutex::new(proxy));
    let stop = Arc::new(AtomicBool::new(false));
    let (worker, control) = spawn_pump(
        "touchpad".to_string(),
        Arc::clone(&proxy),
        cfg,
        Arc::clone(&stop),
    );
    let live = LivePad {
        id: pad.pad_id(),
        event: pad.event.clone(),
        manager: PumpManager::new(proxy, stop, || PumpSource::Idle).with_control(control),
        worker,
        grabbed: file,
        haptics,
        force,
        geometry,
        pressure,
    };
    let event = DeviceReadyEvent {
        devnode: node,
        // Only the Apple path reads the transport.
        transport: Transport::Usb,
        kind: ReadyKind::Ready,
    };
    live.manager
        .finish_attach(&event, PumpSource::Touchpad(source), |_| {});
    if live.health() != Health::Serving {
        // A finger may have landed since the first look.
        let touched = matches!(evdev_generic::is_idle(&live.grabbed), Ok(false));
        live.close();
        if touched {
            return Ok(None);
        }
        bail!("could not grab {}", event.devnode);
    }
    log::info!(
        "touchpad: serving '{}' ({}), pressure clicks {}, force {}, driver haptics {}",
        pad.name,
        event.devnode,
        if click { "on" } else { "off" },
        if force { "on" } else { "off" },
        if live.haptics.is_some() { "on" } else { "off" },
    );
    Ok(Some(live))
}

#[cfg(test)]
mod tests;
