//! Haptic actuator path: report builders, the synchronous [`RealHaptic`]
//! sender, the session-scoped [`AsyncHaptic`] queue and its endpoint
//! lifetime (bounded background disposal).

use super::*;

/// Bound on simultaneously outstanding haptic endpoint files.
///
/// Production needs at most a couple (current session plus an in-flight
/// pulse on the retired fd); the margin covers parallel test churn. One
/// background closer and one bounded channel serve the whole process, so
/// this is also the bound on queued disposal work and on fds retained if
/// the closer ever stalls.
const HAPTIC_ENDPOINT_CAP: usize = 32;

/// Bounded background disposal pool (F3).
///
/// One worker thread drops items; handoff is `try_send` and never blocks.
/// Admission reserves a slot *before* acquisition, so live plus queued
/// items never exceed `cap` and the handoff can never find a full
/// channel. Setup failure yields `Err` and callers must degrade
/// explicitly (no acquisition, no synchronous close on the caller).
pub(super) struct DisposalPool<T: Send + 'static> {
    tx: std::sync::mpsc::SyncSender<T>,
    pub(super) live: Arc<AtomicUsize>,
    cap: usize,
}

impl<T: Send + 'static> std::fmt::Debug for DisposalPool<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DisposalPool")
            .field("cap", &self.cap)
            .field("live", &self.live.load(Ordering::SeqCst))
            .finish_non_exhaustive()
    }
}

impl<T: Send + 'static> DisposalPool<T> {
    /// Start one daemon-lifetime worker. `spawner` runs the close loop;
    /// tests inject a failing spawner for a deterministic setup-failure
    /// path without touching host resource limits.
    pub(super) fn start<S>(cap: usize, spawner: S) -> std::io::Result<Arc<Self>>
    where
        S: FnOnce(
            Box<dyn FnOnce() + Send + 'static>,
        ) -> std::io::Result<std::thread::JoinHandle<()>>,
    {
        let (tx, rx) = std::sync::mpsc::sync_channel::<T>(cap);
        let live = Arc::new(AtomicUsize::new(0));
        let live_worker = Arc::clone(&live);
        let handle = spawner(Box::new(move || {
            while let Ok(item) = rx.recv() {
                drop(item);
                live_worker.fetch_sub(1, Ordering::SeqCst);
            }
            // Senders gone: queue already drained by `recv`, so nothing
            // is stranded. Forgotten items (handoff bug path) stay
            // retained until exit by design, bounded by `cap`.
        }))?;
        // Detached daemon lifetime: teardown never joins the closer, so
        // a stalled HID release cannot escape into the shutdown budget.
        // `drop` on the handle detaches; no extra thread is created here.
        drop(handle);
        Ok(Arc::new(Self { tx, live, cap }))
    }

    /// Reserve a slot before acquisition. `None` means at capacity: the
    /// caller must degrade explicitly instead of opening.
    pub(super) fn reserve(&self) -> Option<Reservation<'_, T>> {
        let mut current = self.live.load(Ordering::SeqCst);
        loop {
            if current >= self.cap {
                return None;
            }
            match self.live.compare_exchange_weak(
                current,
                current + 1,
                Ordering::SeqCst,
                Ordering::SeqCst,
            ) {
                Ok(_) => {
                    return Some(Reservation {
                        pool: self,
                        armed: true,
                    })
                }
                Err(observed) => current = observed,
            }
        }
    }

    /// Nonblocking handoff of a reserved item. Unreachable-by-construction
    /// when every acquisition reserved first (queued never exceeds live,
    /// live never exceeds `cap`, channel bound equals `cap`). The bug-path
    /// fallback retains until exit instead of closing on the caller, still
    /// bounded by `cap` because the slot stays consumed.
    pub(super) fn handoff(&self, item: T) {
        if let Err(e) = self.tx.try_send(item) {
            log::error!("haptic disposal queue full; retaining endpoint until exit (bounded)");
            match e {
                std::sync::mpsc::TrySendError::Full(item)
                | std::sync::mpsc::TrySendError::Disconnected(item) => {
                    std::mem::forget(item);
                }
            }
        }
    }
}

/// Outstanding-slot guard: releases back to the pool unless disarmed.
/// Prepare disarms once the opened file is owned by an endpoint (the
/// slot is then released by the closer worker after the close).
pub(super) struct Reservation<'a, T: Send + 'static> {
    pool: &'a DisposalPool<T>,
    armed: bool,
}

impl<T: Send + 'static> Reservation<'_, T> {
    pub(super) fn disarm(mut self) {
        self.armed = false;
    }
}

impl<T: Send + 'static> Drop for Reservation<'_, T> {
    fn drop(&mut self) {
        if self.armed {
            self.pool.live.fetch_sub(1, Ordering::SeqCst);
        }
    }
}

/// Process-wide endpoint closer, established before any endpoint is
/// admitted. `None` (worker setup failed) means haptics degrade to
/// log-only explicitly: prepare acquires nothing.
static ENDPOINT_POOL: OnceLock<Option<Arc<DisposalPool<std::fs::File>>>> = OnceLock::new();

/// Borrow the process closer, starting it once. Never blocks on HID.
fn endpoint_pool() -> Option<Arc<DisposalPool<std::fs::File>>> {
    ENDPOINT_POOL
        .get_or_init(|| {
            match DisposalPool::start(HAPTIC_ENDPOINT_CAP, |job| {
                std::thread::Builder::new()
                    .name("ltd-haptic-close".into())
                    .spawn(job)
            }) {
                Ok(pool) => Some(pool),
                Err(e) => {
                    log::error!("haptic disposal worker failed to start ({e:#}); haptics log-only");
                    None
                }
            }
        })
        .clone()
}

/// Pinned kernel endpoint for one haptic session target.
///
/// A frozen pathname is NOT a device identity: the kernel may reuse a
/// hidraw pathname for a replacement device after reconnect. The endpoint
/// pins the session's device by holding the open [`std::fs::File`]
/// acquired at attach/route time; both the feature ioctl and the
/// plain-write fallback operate on that same fd, never a later pathname
/// reopen. Clones share the same underlying file description, so queued
/// pulses from one session share one identity and an in-flight pulse
/// keeps the old fd even after retirement installs a replacement.
///
/// The final close never runs on the caller: the last drop hands the
/// file to the bounded process closer, so retirement/teardown never
/// block under the queue mutex, on the input pump thread, or inside the
/// bounded worker join.
#[derive(Debug)]
struct HapticEndpoint {
    file: Mutex<Option<std::fs::File>>,
    pool: Option<Arc<DisposalPool<std::fs::File>>>,
}

impl HapticEndpoint {
    fn empty() -> Arc<Self> {
        Arc::new(Self {
            file: Mutex::new(None),
            pool: None,
        })
    }

    fn with_file(file: std::fs::File, pool: Arc<DisposalPool<std::fs::File>>) -> Arc<Self> {
        Arc::new(Self {
            file: Mutex::new(Some(file)),
            pool: Some(pool),
        })
    }
}

impl Drop for HapticEndpoint {
    fn drop(&mut self) {
        let file = self.file.lock().unwrap_or_else(|e| e.into_inner()).take();
        let Some(f) = file else { return };
        let Some(pool) = self.pool.as_ref() else {
            // Unreachable: a live file always carries its pool (prepare
            // only opens after admission). Retain boundedly rather than
            // closing on the caller if this ever breaks.
            log::error!("haptic endpoint without pool; retaining until exit (bounded)");
            std::mem::forget(f);
            return;
        };
        pool.handoff(f);
    }
}

/// Session snapshot for one queued actuator pulse.
///
/// The pump thread snapshots the current session target at enqueue time;
/// the worker executes against the snapshot, never a live lookup. A stale
/// pulse (older generation) is dropped without touching hardware. A pulse
/// already inside the firmware send at retire completes only against its
/// own pinned endpoint (the old fd), never a replacement device reusing
/// the same pathname: both the feature ioctl and the plain-write fallback
/// run on the snapshot's fd with no later pathname reopen.
///
/// Equality is routing equality (`node` + `bluetooth`) for queue
/// bookkeeping; fd identity is intentionally not compared.
#[derive(Debug, Clone)]
pub struct HapticTarget {
    pub node: String,
    pub bluetooth: bool,
    endpoint: Arc<HapticEndpoint>,
}

impl HapticTarget {
    /// Prepare (open) a session endpoint. Performs filesystem I/O and must
    /// be called outside the proxy mutex (live input path) and outside the
    /// queue mutex; commit with [`AsyncHaptic::retarget_prepared`] or
    /// [`AsyncHaptic::update_route_prepared`].
    ///
    /// Admission is reserved *before* opening against the bounded process
    /// closer: at capacity, or when the closer failed to start, this
    /// degrades to a file-less target explicitly (log-only sends, never a
    /// later pathname reopen) instead of acquiring unbounded work or
    /// closing synchronously on the caller.
    pub fn prepare(node: &str, bluetooth: bool) -> Self {
        if node.is_empty() {
            return Self::empty();
        }
        let Some(pool) = endpoint_pool() else {
            log::warn!("haptic disposal unavailable; degrading '{node}' to log-only");
            return Self::degraded(node, bluetooth);
        };
        let Some(reservation) = pool.reserve() else {
            log::warn!("haptic endpoint capacity reached; degrading '{node}' to log-only");
            return Self::degraded(node, bluetooth);
        };
        match std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(node)
        {
            Ok(file) => {
                reservation.disarm();
                Self {
                    node: node.to_string(),
                    bluetooth,
                    endpoint: HapticEndpoint::with_file(file, pool),
                }
            }
            Err(e) => {
                log::warn!("haptic endpoint unavailable for '{node}': {e:#}");
                Self::degraded(node, bluetooth)
            }
        }
    }

    /// File-less target that keeps its routing identity but never touches
    /// hardware: sends degrade to log-only and must not reopen the
    /// pathname later. Used for empty routing, failed opens, full
    /// disposal capacity, or a failed closer setup.
    pub(super) fn degraded(node: &str, bluetooth: bool) -> Self {
        Self {
            node: node.to_string(),
            bluetooth,
            endpoint: HapticEndpoint::empty(),
        }
    }

    /// True when the target holds an open actuator fd.
    fn has_endpoint(&self) -> bool {
        self.endpoint
            .file
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_some()
    }

    fn empty() -> Self {
        Self {
            node: String::new(),
            bluetooth: false,
            endpoint: HapticEndpoint::empty(),
        }
    }

    /// Clone the pinned fd for one firmware send. The queue/endpoint
    /// mutexes are held only for the clone; the blocking ioctl/write run
    /// on the clone with no lock held. `None` means log-only (empty
    /// routing or attach-time open failed): the caller must not reopen
    /// the pathname.
    pub(super) fn try_clone_file(&self) -> Option<std::fs::File> {
        self.endpoint
            .file
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .and_then(|f| f.try_clone().ok())
    }
}

impl PartialEq for HapticTarget {
    fn eq(&self, other: &Self) -> bool {
        self.node == other.node && self.bluetooth == other.bluetooth
    }
}

impl Eq for HapticTarget {}

/// Haptic feedback sender (host-click report path).
///
/// `pressure` is the actuator pressure byte (the press threshold —
/// old-service parity), `intensity` the click strength (`0` = silent,
/// never sent); `quiet` selects the soft waveform.
/// `release_feedback` is the release up-pulse (`down_pressure` = the same
/// threshold byte the down pulse carried; the sender scales it to
/// `threshold*3/5` with intensity 0 — old-service parity). Unlike the
/// down pulse it always sends: intensity 0 is the payload, not silence.
///
/// Session scope: [`AsyncHaptic`] tags every queued pulse with a session
/// generation plus a [`HapticTarget`] snapshot and executes via
/// `execute_down`/`execute_up` against that snapshot. Senders without
/// hardware routing use the defaults (snapshot ignored); [`RealHaptic`]
/// pins the report to the snapshot so stale work can never retarget.
/// `retire_session` drops a detached session's queued work; synchronous
/// senders use the default no-op.
pub trait HapticSender: Send {
    fn click_feedback(&self, pressure: u8, intensity: u8, quiet: bool) -> Result<()>;
    fn release_feedback(&self, down_pressure: u8, quiet: bool) -> Result<()>;

    /// Execute one queued down-pulse against its session snapshot.
    fn execute_down(
        &self,
        _target: &HapticTarget,
        pressure: u8,
        intensity: u8,
        quiet: bool,
    ) -> Result<()> {
        self.click_feedback(pressure, intensity, quiet)
    }
    /// Execute one queued up-pulse against its session snapshot.
    fn execute_up(&self, _target: &HapticTarget, down_pressure: u8, quiet: bool) -> Result<()> {
        self.release_feedback(down_pressure, quiet)
    }
    /// Retire this session's queued actuator work (owned detach / pump
    /// loss). No-op for synchronous senders.
    fn retire_session(&self) {}
}

/// Log-only haptic sender (default when no hardware wired).
#[derive(Debug, Default)]
pub struct LogHaptic;

impl HapticSender for LogHaptic {
    fn click_feedback(&self, pressure: u8, intensity: u8, quiet: bool) -> Result<()> {
        if intensity == 0 {
            return Ok(());
        }
        log::info!(
            "haptic feedback: pressure={pressure} intensity={intensity} quiet={quiet} (report 21 01)"
        );
        Ok(())
    }
    fn release_feedback(&self, down_pressure: u8, quiet: bool) -> Result<()> {
        log::info!("haptic release: down_pressure={down_pressure} quiet={quiet} (report 21 01)");
        Ok(())
    }
}

/// Actuator report builder (reimplemented from observed old-service
/// behavior + kernel RE notes, no code copied).
///
/// 15-byte vibration report:
/// `[0xF2, 0x53, 0x01, pressure, amplitude, 0x02, intensity,
///   0x24, 0x30, 0x06, 0x01, pattern, 0x18, 0x48, 0x12]`
/// - `pressure` = the press threshold (`sensitivity`, old-service parity).
/// - `intensity` = click strength (`haptic` / force override, 0 = silent,
///   never sent).
/// - `amplitude` = `quiet ? 0xFF : 0x78`, `pattern` = `quiet ? 0 : 6`
///   (old-service parity: `120` / `6` normal, `255` / `0` quiet).
/// - Release up-pulse ([`vibration_up_report`]): same template at
///   `pressure = sensitivity*3/5`, `intensity = 0`, emitted on every
///   release whose down pulse fired (old-service parity: the actuator
///   needs the down+up pair for the click snap).
///
/// - Transport framing: old service sent full 15 B via hidapi feature
///   report on BT but stripped the leading `0xF2` on USB (14 B starting
///   `0x53`). We mirror that split over `HIDIOCSFEATURE`; whether the
///   kernel expects feature vs output (`write`) for `0x53` on this
///   firmware is unconfirmed — failures log + fall back to a plain
///   `write(2)` of the stripped bytes.
/// - Haptic node routing: the daemon resolves the interface-2 sibling
///   via [`crate::evdev::haptic_node_for`] (old-service actuator
///   interface); BT and unknown topologies fall back to the touch node
///   with a loud log — If2 placement is pending owner HW verify.
pub fn vibration_report(pressure: u8, intensity: u8, quiet: bool) -> [u8; 15] {
    let amplitude = if quiet { 0xFF } else { 0x78 };
    let pattern = if quiet { 0x00 } else { 0x06 };
    [
        0xF2, 0x53, 0x01, pressure, amplitude, 0x02, intensity, 0x24, 0x30, 0x06, 0x01, pattern,
        0x18, 0x48, 0x12,
    ]
}

/// Release up-pulse pressure (old-service parity): the down-pulse
/// threshold byte scaled lighter (`sensitivity*3/5`, `u16` math, no
/// overflow). Intensity is always 0 in the up report.
pub fn up_pressure(down_pressure: u8) -> u8 {
    (u16::from(down_pressure) * 3 / 5) as u8
}

/// Release up-pulse report (old-service `vibration_up` parity):
/// same template at `pressure = down*3/5`, `intensity = 0`, waveform
/// from `quiet` exactly like the down pulse.
pub fn vibration_up_report(down_pressure: u8, quiet: bool) -> [u8; 15] {
    vibration_report(up_pressure(down_pressure), 0, quiet)
}

/// Real haptic sender: fires the `0x53` actuator report per press edge
/// plus the release up-pulse per release edge (old-service down+up
/// pair). Down `intensity == 0` is silent (no bytes on the wire); the
/// up-pulse always sends (intensity 0 is its payload, not silence).
/// Empty node = log-only (daemon has not attached yet); never fails attach.
pub struct RealHaptic {
    target: Mutex<HapticTarget>,
}

impl RealHaptic {
    pub fn new() -> Self {
        Self {
            target: Mutex::new(HapticTarget::empty()),
        }
    }

    pub fn set_node(&self, node: &str) {
        // Read routing first, then prepare (open) with no lock held, so a
        // blocked open never stalls a concurrent sender on this mutex.
        let bluetooth = self
            .target
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .bluetooth;
        let target = HapticTarget::prepare(node, bluetooth);
        *self.target.lock().unwrap_or_else(|e| e.into_inner()) = target;
    }

    pub fn set_bluetooth(&self, bt: bool) {
        self.target
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .bluetooth = bt;
    }

    /// Live routing snapshot (direct-send path only; the daemon path
    /// snapshots per pulse inside [`AsyncHaptic`]). The snapshot shares
    /// the pinned endpoint, so the send below runs on the same fd.
    fn current_target(&self) -> HapticTarget {
        self.target
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }
}

impl Default for RealHaptic {
    fn default() -> Self {
        Self::new()
    }
}

impl HapticSender for RealHaptic {
    fn click_feedback(&self, pressure: u8, intensity: u8, quiet: bool) -> Result<()> {
        let target = self.current_target();
        self.execute_down(&target, pressure, intensity, quiet)
    }
    fn release_feedback(&self, down_pressure: u8, quiet: bool) -> Result<()> {
        let target = self.current_target();
        self.execute_up(&target, down_pressure, quiet)
    }
    fn execute_down(
        &self,
        target: &HapticTarget,
        pressure: u8,
        intensity: u8,
        quiet: bool,
    ) -> Result<()> {
        if intensity == 0 {
            return Ok(());
        }
        let report = vibration_report(pressure, intensity, quiet);
        log::info!(
            "haptic feedback: pressure={pressure} intensity={intensity} quiet={quiet} (report 53, node={} bt={})",
            target.node,
            target.bluetooth,
        );
        if target.node.is_empty() {
            return Ok(());
        }
        self.send_report(target, &report);
        Ok(())
    }
    fn execute_up(&self, target: &HapticTarget, down_pressure: u8, quiet: bool) -> Result<()> {
        let report = vibration_up_report(down_pressure, quiet);
        log::info!(
            "haptic release: down_pressure={down_pressure} quiet={quiet} (report 53, node={} bt={})",
            target.node,
            target.bluetooth,
        );
        if target.node.is_empty() {
            return Ok(());
        }
        self.send_report(target, &report);
        Ok(())
    }
}

impl RealHaptic {
    fn send_report(&self, target: &HapticTarget, report: &[u8; 15]) {
        let payload: &[u8] = if target.bluetooth {
            &report[..]
        } else {
            &report[1..]
        };
        let node = target.node.as_str();
        // Both sends run on the SAME pinned fd from the session snapshot.
        // No pathname reopen: a replacement device reusing this pathname
        // after reconnect can never receive this (old-session) pulse.
        let Some(mut file) = target.try_clone_file() else {
            if !target.node.is_empty() {
                log::error!(
                    "haptic FAILED on {node} (no pinned endpoint); clicks stay silent until re-attach"
                );
            }
            return;
        };
        // Strict send: EPIPE/EIO (device NAK) must fall through to the
        // plain-write fallback below. The lenient init variant would
        // swallow the NAK as success → silent no-haptic with no fallback.
        let req = crate::init::hidiocsfeature_request(payload.len());
        let ret = unsafe {
            libc::ioctl(
                std::os::unix::io::AsRawFd::as_raw_fd(&file),
                req as libc::c_ulong,
                payload.as_ptr() as *const libc::c_void,
            )
        };
        if ret >= 0 {
            log::debug!("feature report {:02X?} sent to {node}", payload);
            return;
        }
        let e = std::io::Error::last_os_error();
        log::warn!("haptic feature report failed ({e:#}); trying plain write fallback");
        if let Err(e2) = plain_write_pinned(&mut file, payload) {
            log::error!(
                "haptic FAILED on {node} (feature: {e:#}; write: {e2:#}); clicks stay silent until re-attach"
            );
        }
    }
}

/// Plain-write fallback on the already-pinned fd (no pathname reopen).
/// Rewinds regular files so each pulse overwrites from the start (same
/// bytes the old reopen-per-send path produced); hidraw ignores the
/// offset and the rewind error is ignored there.
fn plain_write_pinned(file: &mut std::fs::File, bytes: &[u8]) -> Result<()> {
    use std::io::{Seek, SeekFrom, Write};
    let rewound = file.seek(SeekFrom::Start(0)).is_ok();
    file.write_all(bytes)
        .map_err(|e| anyhow::anyhow!("haptic write: {e}"))?;
    if rewound {
        let _ = file.set_len(bytes.len() as u64);
    }
    Ok(())
}

/// One actuator command for the haptic worker queue.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HapticCmd {
    Down {
        pressure: u8,
        intensity: u8,
        quiet: bool,
    },
    Up {
        down_pressure: u8,
        quiet: bool,
    },
}

/// Bound on queued actuator pulses ([`AsyncHaptic`]).
///
/// Worst-case drain at ~10 ms per firmware round-trip is ~160 ms; hover
/// chatter bursts (dozens of edges per drag) fit without blocking the
/// pump, while a wedged actuator cannot accumulate unbounded stale work.
pub const HAPTIC_QUEUE_CAP: usize = 16;

/// Bounded shutdown join for the haptic worker at `Drop` ([`AsyncHaptic`]).
/// Covers a full-queue drain under a slow actuator with margin; a
/// hung firmware send detaches instead of stalling teardown. Orderly
/// shutdown drains longer via [`AsyncHaptic::shutdown`].
const HAPTIC_SHUTDOWN_JOIN_MS: u64 = 500;

/// One queued actuator pulse: pulse data plus the session generation and
/// routing snapshot taken at enqueue time.
#[derive(Debug, Clone)]
struct QueuedPulse {
    generation: u64,
    target: HapticTarget,
    cmd: HapticCmd,
}

pub(super) struct HapticState {
    pulses: VecDeque<QueuedPulse>,
    pub(super) target: HapticTarget,
    closed: bool,
    dropped_overflow: u64,
    dropped_stale: u64,
}

pub(super) struct HapticShared {
    pub(super) state: Mutex<HapticState>,
    cvar: Condvar,
    generation: AtomicU64,
}

impl HapticShared {
    /// End the current session: purge queued pulses and advance the
    /// generation so pulses already popped by the worker are dropped at
    /// execution instead of running. Optionally installs the next
    /// session's target (new attach) or clears routing (detach, so a
    /// stray enqueue degrades to log-only). Returns pulses purged.
    /// Enqueue/retarget serialize here. Replaced endpoints and cleared
    /// pulses drop their last references here, but the blocking device
    /// close itself runs on the bounded process closer (see
    /// [`DisposalPool`]), so this never stalls the queue lock owner or
    /// the input pump, and teardown's bounded join does not include
    /// endpoint close.
    fn retire(&self, target: Option<HapticTarget>) -> u64 {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let stale = state.pulses.len() as u64;
        state.pulses.clear();
        if stale > 0 {
            state.dropped_stale += stale;
            log::info!("proxy: haptic retired {stale} stale pulse(s) on session change");
        }
        self.generation.fetch_add(1, Ordering::SeqCst);
        if let Some(t) = target {
            state.target = t;
        }
        stale
    }
}

/// Async actuator sender: the pump thread enqueues down/up pulses and
/// never waits for the firmware round-trip.
///
/// Why: every [`HapticSender`] call issues a blocking `HIDIOCSFEATURE`
/// (+ a fallback write on NAK) on the worker thread. On the pump thread
/// that steals frame time per click edge; during release/re-press
/// chatter (noisy pressure hovering at the release point mid-drag)
/// dozens of edges × ~10 ms round-trips stall motion in 150-800 ms
/// bursts. The worker drains a bounded FIFO instead, so input latency
/// never depends on actuator timing. Order is preserved (down/up pairs
/// stay paired); bytes and silent rules are unchanged.
///
/// Session scope: each pulse carries the session generation plus a
/// [`HapticTarget`] snapshot pinning the kernel endpoint (open fd, not
/// just a pathname).
///
/// [`ClickProxy::detach`], pump loss, pointer-output failure, and
/// [`AsyncHaptic::retarget`] retire the old session (purge + generation
/// bump). The worker drops stale pulses without touching hardware, so a
/// backlog can never fire on a newly selected node after reconnect, even
/// when the kernel reuses the same hidraw pathname.
///
/// A pulse already inside the firmware send at retire completes only
/// against its own pinned (old) fd; it is never reopened or redirected.
/// A same-session route correction ([`AsyncHaptic::update_route`])
/// re-points pending pulses to a newly pinned endpoint without retiring
/// them; an already in-flight pulse keeps the old endpoint.
///
/// Policy (input responsiveness wins over click feel in every case):
/// - Overflow: the pump never blocks — the incoming pulse is dropped and
///   reported as `Err`. A dropped down-pulse reports failure so the proxy
///   owes no up-pulse (down/up pairing preserved); a dropped up-pulse is
///   a missing release snap, never stuck state (pulses are momentary).
/// - Error: a panicking/broken actuator send is caught per pulse and the
///   worker continues; a pulse that cannot run is dropped with a log.
///   The pump never degrades to synchronous sends.
/// - Shutdown: the session is retired first (queued pulses are dropped,
///   never drained against the dead target), then close is signaled and
///   `Drop` joins up to [`HAPTIC_SHUTDOWN_JOIN_MS`]; past that the thread
///   detaches and teardown returns instead of hanging.
pub struct AsyncHaptic<H> {
    pub(super) shared: std::sync::Arc<HapticShared>,
    pub(super) worker: Option<std::thread::JoinHandle<()>>,
    _sender: std::marker::PhantomData<H>,
}

impl<H> AsyncHaptic<H>
where
    H: HapticSender + Send + Sync + 'static,
{
    pub fn new(inner: H) -> Self {
        let inner = std::sync::Arc::new(inner);
        let shared = std::sync::Arc::new(HapticShared {
            state: Mutex::new(HapticState {
                pulses: VecDeque::new(),
                target: HapticTarget::empty(),
                closed: false,
                dropped_overflow: 0,
                dropped_stale: 0,
            }),
            cvar: Condvar::new(),
            generation: AtomicU64::new(0),
        });
        let worker_shared = std::sync::Arc::clone(&shared);
        let worker_inner = std::sync::Arc::clone(&inner);
        let worker = std::thread::Builder::new()
            .name("ltd-haptic".into())
            .spawn(move || haptic_worker(worker_shared, worker_inner))
            .expect("haptic worker thread spawn");
        Self {
            shared,
            worker: Some(worker),
            _sender: std::marker::PhantomData,
        }
    }

    fn enqueue(&self, cmd: HapticCmd) -> Result<()> {
        let mut state = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
        if state.closed {
            anyhow::bail!("haptic worker shutting down");
        }
        if state.pulses.len() >= HAPTIC_QUEUE_CAP {
            state.dropped_overflow += 1;
            let total = state.dropped_overflow;
            anyhow::bail!(
                "haptic queue full ({HAPTIC_QUEUE_CAP}); dropping pulse (overflow={total})"
            );
        }
        // Generation + snapshot read under the queue lock: a concurrent
        // retire either purged first (this pulse tags the new session) or
        // bumped after (this pulse is purged / dropped stale). No mix.
        let generation = self.shared.generation.load(Ordering::SeqCst);
        let target = state.target.clone();
        state.pulses.push_back(QueuedPulse {
            generation,
            target,
            cmd,
        });
        self.shared.cvar.notify_one();
        Ok(())
    }

    /// New session: retire queued work and pin the actuator target.
    /// Convenience wrapper that prepares (opens) outside the queue lock;
    /// callers holding the live proxy mutex must use
    /// [`AsyncHaptic::retarget_prepared`] with a target prepared before
    /// locking instead, so the open never stalls input processing.
    /// The retire then commits the new endpoint together with the
    /// generation bump. Final disposal of the replaced endpoint runs on
    /// the bounded process closer, never under the queue lock or on the
    /// caller.
    pub fn retarget(&self, node: &str, bluetooth: bool) {
        let target = HapticTarget::prepare(node, bluetooth);
        self.shared.retire(Some(target));
    }

    /// New session commit for a target prepared outside all live locks.
    /// No filesystem I/O under any mutex; replaced endpoints close on the
    /// bounded process closer.
    pub fn retarget_prepared(&self, target: HapticTarget) {
        self.shared.retire(Some(target));
    }

    /// Same-session route correction (late actuator sibling): re-point
    /// pending pulses at the corrected node without retiring them. Pins
    /// a new endpoint fd for the corrected node; pulses already popped
    /// by the worker keep the old endpoint. The generation is unchanged.
    /// Convenience wrapper; proxy-mutex holders must prepare outside and
    /// use [`AsyncHaptic::update_route_prepared`] instead.
    pub fn update_route(&self, node: &str) {
        let (generation, bluetooth, current) = {
            let state = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
            if state.target.node == node {
                return;
            }
            (
                self.shared.generation.load(Ordering::SeqCst),
                state.target.bluetooth,
                state.target.node.clone(),
            )
        };
        // Open outside the queue lock; commit below only if the session
        // has not retired meanwhile (otherwise the correction would clobber
        // the new session's endpoint).
        let corrected = HapticTarget::prepare(node, bluetooth);
        let mut state = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
        if self.shared.generation.load(Ordering::SeqCst) != generation {
            return;
        }
        if state.target.node != current {
            return;
        }
        state.target = corrected.clone();
        for pulse in state.pulses.iter_mut() {
            if pulse.generation == generation {
                pulse.target = corrected.clone();
            }
        }
    }

    /// Same-session route commit for a target prepared outside all live
    /// locks. Generation-fenced: returns false (discarding the prepared
    /// endpoint, which then closes on a background thread) when the
    /// session retired between prepare and commit, or when the route is
    /// already correct. No filesystem I/O under any mutex.
    pub fn update_route_prepared(&self, prepared: HapticTarget, baseline_generation: u64) -> bool {
        let mut state = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
        if self.shared.generation.load(Ordering::SeqCst) != baseline_generation {
            return false;
        }
        // Same route: only replace a degraded target with a working one.
        if state.target.node == prepared.node
            && (state.target.has_endpoint() || !prepared.has_endpoint())
        {
            return false;
        }
        state.target = prepared.clone();
        for pulse in state.pulses.iter_mut() {
            if pulse.generation == baseline_generation {
                pulse.target = prepared.clone();
            }
        }
        true
    }

    /// Current session generation (atomic load, no locks, no I/O).
    /// Daemon captures this before preparing a route correction outside
    /// the proxy mutex, then fences the commit with it.
    pub fn generation(&self) -> u64 {
        self.shared.generation.load(Ordering::SeqCst)
    }

    /// Current routing (node + bluetooth) under a brief queue lock; no I/O.
    /// Daemon reads this before preparing outside the proxy mutex.
    pub fn current_routing(&self) -> (String, bool) {
        let state = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
        (state.target.node.clone(), state.target.bluetooth)
    }

    /// True when a routed actuator has no open fd (its open failed), so
    /// the daemon should retry it. Brief queue lock; no I/O.
    pub fn endpoint_degraded(&self) -> bool {
        let state = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
        !state.target.node.is_empty() && !state.target.has_endpoint()
    }

    #[cfg(test)]
    pub fn pending(&self) -> usize {
        self.shared
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .pulses
            .len()
    }

    #[cfg(test)]
    pub fn dropped_overflow(&self) -> u64 {
        self.shared
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .dropped_overflow
    }

    #[cfg(test)]
    pub fn dropped_stale(&self) -> u64 {
        self.shared
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .dropped_stale
    }
}

/// Worker: pop in FIFO order, drop stale generations without touching
/// hardware, execute the rest against their snapshots. A panicking send
/// is caught per pulse so one bad report cannot kill the worker; close
/// exits once the queue is empty (teardown retires first, so close-time
/// drain only ever sees pulses enqueued after the retire — normally
/// none), then the thread exits.
fn haptic_worker<H>(shared: std::sync::Arc<HapticShared>, inner: std::sync::Arc<H>)
where
    H: HapticSender + Send + Sync + 'static,
{
    loop {
        let pulse = {
            let mut state = shared.state.lock().unwrap_or_else(|e| e.into_inner());
            while state.pulses.is_empty() && !state.closed {
                state = shared.cvar.wait(state).unwrap_or_else(|e| e.into_inner());
            }
            match state.pulses.pop_front() {
                Some(pulse) => pulse,
                None => {
                    if state.closed {
                        break;
                    }
                    continue;
                }
            }
        };
        if pulse.generation != shared.generation.load(Ordering::SeqCst) {
            shared
                .state
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .dropped_stale += 1;
            continue;
        }
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| match pulse.cmd {
            HapticCmd::Down {
                pressure,
                intensity,
                quiet,
            } => inner.execute_down(&pulse.target, pressure, intensity, quiet),
            HapticCmd::Up {
                down_pressure,
                quiet,
            } => inner.execute_up(&pulse.target, down_pressure, quiet),
        }));
        match outcome {
            Ok(Ok(())) => {}
            Ok(Err(e)) => log::warn!("proxy: async haptic pulse failed: {e:#}"),
            Err(_) => log::error!("proxy: async haptic pulse panicked; worker continues"),
        }
    }
    log::debug!("proxy: haptic worker drained, exiting");
}

impl<H> AsyncHaptic<H> {
    /// Bounded drain for orderly shutdown: disconnect the queue so the
    /// worker finishes the trailing pulses, then join with `timeout`.
    /// A stalled worker is detached (with a loud log) rather than hanging
    /// shutdown; a panicked worker is reported. Idempotent: safe to call
    /// after a previous shutdown or before drop.
    pub fn shutdown(&mut self, timeout: std::time::Duration) {
        // Disconnect first so the worker drains the queued trailing pulses
        // and exits once the queue is empty.
        {
            let mut state = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
            state.closed = true;
            self.shared.cvar.notify_all();
        }
        let Some(worker) = self.worker.take() else {
            return;
        };
        match crate::pump::join_bounded(worker, timeout) {
            crate::pump::WorkerJoin::Completed(()) => {}
            crate::pump::WorkerJoin::Panicked(msg) => {
                log::error!("proxy: haptic worker panicked: {msg}");
            }
            crate::pump::WorkerJoin::TimedOut => {
                log::error!("proxy: haptic worker did not drain within {timeout:?}; detaching");
            }
        }
    }
}

/// Bound for the actuator drain at shutdown/drop: queued pulses are click
/// edges only, each a ~10 ms firmware round-trip, so two seconds is
/// generous; a wedged actuator must never hang process exit.
pub const HAPTIC_SHUTDOWN_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(2);

impl<H> Drop for AsyncHaptic<H> {
    fn drop(&mut self) {
        // Retire first: queued pulses belong to a session that no longer
        // exists, so purge them (and invalidate the generation) instead of
        // draining them against the old endpoint during teardown. Then
        // close and join bounded: a wedged actuator detaches with a log
        // instead of hanging process exit forever. Drop-scale budget (see
        // HAPTIC_SHUTDOWN_JOIN_MS); orderly shutdown drains longer via
        // `shutdown`.
        self.shared.retire(Some(HapticTarget::empty()));
        self.shutdown(std::time::Duration::from_millis(HAPTIC_SHUTDOWN_JOIN_MS));
    }
}

impl<H> HapticSender for AsyncHaptic<H>
where
    H: HapticSender + Send + Sync + 'static,
{
    fn click_feedback(&self, pressure: u8, intensity: u8, quiet: bool) -> Result<()> {
        if intensity == 0 {
            return Ok(());
        }
        let cmd = HapticCmd::Down {
            pressure,
            intensity,
            quiet,
        };
        if let Err(e) = self.enqueue(cmd) {
            // Overflow: drop the pulse, never block the pump.
            // `Err` tells the proxy the down never fired, so no up-pulse
            // is owed and pairs stay paired.
            log::warn!("proxy: haptic down dropped ({e:#}); input path unaffected");
            return Err(e);
        }
        Ok(())
    }
    fn release_feedback(&self, down_pressure: u8, quiet: bool) -> Result<()> {
        let cmd = HapticCmd::Up {
            down_pressure,
            quiet,
        };
        if let Err(e) = self.enqueue(cmd) {
            // A dropped up-pulse is a missing release snap (best effort),
            // never stuck state: actuator pulses are momentary.
            log::warn!("proxy: haptic up dropped ({e:#}); input path unaffected");
            return Err(e);
        }
        Ok(())
    }
    fn retire_session(&self) {
        self.shared.retire(Some(HapticTarget::empty()));
    }
}
