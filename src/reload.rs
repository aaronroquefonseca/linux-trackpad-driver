//! Live configuration for the daemon: watch the selected system file and the
//! active seat user's own file, layer them key by key, and hand changed
//! settings to the main loop.
//!
//! - inotify reports a finished save at once. Files are also re-read every
//!   second, for what it cannot see: saves made by another computer on a network
//!   home, and links or directories that change further up. A read counts once it repeats, so a half-written
//!   file is never parsed.
//! - Every file has its own reader thread, so a home that hangs stalls only
//!   that thread: never the input pump, hotplug or shutdown.
//! - A user file belongs to whoever is active on `seat0` and stops applying
//!   the moment that changes. It is opened with that user's own permissions.
//! - A bad file keeps the last good settings of the same file. That is the
//!   normal case while an editor saves by itself during typing, and it is why
//!   a file counts as a whole: skipping the bad line would make that setting
//!   jump to another value and back.

use std::io::Read;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{sync_channel, Receiver, SyncSender};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::Result;
use serde_json::json;
use toml::Table;

use crate::config::{Config, ConfigSourceKind, SelectedConfigSource};
use crate::schema::{self, Problem};

/// Per-user file, relative to the home directory in the account database.
const USER_CONFIG: &str = ".config/linux-trackpad-driver/config.toml";
/// logind's seat state, the file libsystemd's `sd_seat_get_active` reads.
pub const SEAT_FILE: &str = "/run/systemd/seats/seat0";
/// Between two trials.
const TRIAL_INTERVAL: Duration = Duration::from_millis(200);
const READ_INTERVAL: Duration = Duration::from_secs(1);
/// Between the two reads of a changed file that must agree.
const SETTLE: Duration = Duration::from_millis(20);
const SETTLE_TRIES: u32 = 50;
/// How long a user who became active may take to deliver their file before the
/// system settings take over from the previous user's.
const USER_READ_LIMIT: Duration = Duration::from_millis(250);
pub const MAX_CONFIG_BYTES: usize = 64 * 1024;

/// One read of a config file: its text, `None` when absent, or why it is
/// unreadable. Never carries file contents in the error.
pub type FileRead = std::result::Result<Option<String>, String>;

/// User active on `seat0`, if any. Root is excluded: it owns the system file.
pub fn active_uid() -> Option<u32> {
    active_uid_from(&read_file(Path::new(SEAT_FILE)))
}

fn active_uid_from(seat: &FileRead) -> Option<u32> {
    seat.as_ref()
        .ok()?
        .as_ref()?
        .lines()
        .find_map(|line| line.strip_prefix("ACTIVE_UID=")?.parse().ok())
        .filter(|&uid| uid != 0)
}

pub fn user_label(uid: u32) -> String {
    format!("~/{USER_CONFIG} (uid {uid})")
}

/// Read `uid`'s file repeatedly, with that user's permissions. `wake` gets a
/// message whenever there is something new to receive.
pub fn watch_user(uid: u32, wake: SyncSender<()>) -> Receiver<FileRead> {
    watch(wake, move || become_user(uid))
}

/// Re-read a file on its own thread until the receiver is dropped. `locate`
/// runs on that thread too, since account lookups can be slow.
fn watch(
    wake: SyncSender<()>,
    locate: impl Fn() -> std::result::Result<PathBuf, String> + Send + 'static,
) -> Receiver<FileRead> {
    let (sender, receiver) = sync_channel(1);
    std::thread::spawn(move || {
        let mut path = Err(String::new());
        let mut sent = None;
        loop {
            // The account database may not be up yet when the daemon starts.
            if path.is_err() {
                path = locate();
            }
            let read = || path.as_deref().map_err(Clone::clone).and_then(read_file);
            // Before the read, so a save in between still ends the wait.
            let changes = path.as_deref().ok().and_then(watch_directories);
            let mut current = read();
            if sent.as_ref() != Some(&current) {
                current = settle(current, read);
            }
            let is_new = sent.as_ref() != Some(&current);
            if sender.send(current.clone()).is_err() {
                return;
            }
            if is_new {
                // Full means that a wake-up is already due.
                let _ = wake.try_send(());
                sent = Some(current);
            }
            wait_for_change(changes.as_ref(), READ_INTERVAL);
        }
    });
    receiver
}

/// Read until two reads agree. A file that never does, such as a link to
/// `/proc/uptime`, must not keep the thread from noticing that it can stop.
fn settle(mut current: FileRead, read: impl Fn() -> FileRead) -> FileRead {
    for _ in 0..SETTLE_TRIES {
        std::thread::sleep(SETTLE);
        let again = read();
        if again == current {
            return current;
        }
        current = again;
    }
    Err("it keeps changing".into())
}

/// Watch the directory of `path`, and of the file it links to, for finished
/// saves. While a directory is missing, its nearest existing parent counts.
fn watch_directories(path: &Path) -> Option<OwnedFd> {
    // SAFETY: a plain syscall; the result is checked before it is owned.
    let fd = unsafe { libc::inotify_init1(libc::IN_CLOEXEC | libc::IN_NONBLOCK) };
    if fd < 0 {
        return None;
    }
    // SAFETY: `fd` is open and nothing else owns it.
    let fd = unsafe { OwnedFd::from_raw_fd(fd) };
    for file in [Some(path.to_path_buf()), path.canonicalize().ok()]
        .into_iter()
        .flatten()
    {
        let directory = file.ancestors().skip(1).find(|dir| dir.is_dir());
        let name =
            directory.and_then(|dir| std::ffi::CString::new(dir.as_os_str().as_bytes()).ok());
        if let Some(name) = name {
            // SAFETY: `name` outlives the call. Failure leaves the re-reads.
            unsafe {
                libc::inotify_add_watch(
                    fd.as_raw_fd(),
                    name.as_ptr(),
                    libc::IN_CLOSE_WRITE | libc::IN_CREATE | libc::IN_DELETE | libc::IN_MOVE,
                );
            }
        }
    }
    Some(fd)
}

fn wait_for_change(changes: Option<&OwnedFd>, limit: Duration) {
    let Some(changes) = changes else {
        return std::thread::sleep(limit);
    };
    let mut fd = libc::pollfd {
        fd: changes.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    // SAFETY: one valid entry. An early return only means an early re-read.
    unsafe { libc::poll(&mut fd, 1, limit.as_millis() as libc::c_int) };
}

/// Give the calling thread `uid`'s file permissions and return the path of
/// that user's config. A symlink then reaches only what the user could read.
fn become_user(uid: u32) -> std::result::Result<PathBuf, String> {
    let mut buffer = vec![0 as libc::c_char; 16 * 1024];
    let mut account: libc::passwd = unsafe { std::mem::zeroed() };
    let mut found = std::ptr::null_mut();
    // SAFETY: every pointer outlives the call; `account` borrows `buffer`.
    let status = unsafe {
        libc::getpwuid_r(
            uid,
            &mut account,
            buffer.as_mut_ptr(),
            buffer.len(),
            &mut found,
        )
    };
    if status != 0 || found.is_null() {
        return Err("no such account".into());
    }
    // SAFETY: a found account has a NUL-terminated home directory.
    let home = unsafe { std::ffi::CStr::from_ptr(account.pw_dir) };
    let path = Path::new(std::ffi::OsStr::from_bytes(home.to_bytes())).join(USER_CONFIG);
    // SAFETY: plain syscalls. `setgroups` is raw because the libc wrapper
    // changes every thread; the setfs*id calls are per thread and report
    // failure only through the value the next call returns.
    let switched = unsafe {
        let groups = libc::syscall(libc::SYS_setgroups, 0, std::ptr::null::<libc::gid_t>());
        libc::setfsgid(account.pw_gid);
        libc::setfsuid(uid);
        (groups == 0 || libc::geteuid() != 0)
            && libc::setfsgid(libc::gid_t::MAX) as libc::gid_t == account.pw_gid
            && libc::setfsuid(libc::uid_t::MAX) as libc::uid_t == uid
    };
    if switched {
        Ok(path)
    } else {
        Err("cannot switch to that user's permissions".into())
    }
}

fn read_file(path: &Path) -> FileRead {
    let opened = std::fs::OpenOptions::new()
        .read(true)
        // A FIFO must not block the open.
        .custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(path);
    let file = match opened {
        // A dangling symlink is a broken file, not an absent one.
        Err(e)
            if e.kind() == std::io::ErrorKind::NotFound
                && std::fs::symlink_metadata(path).is_err() =>
        {
            return Ok(None);
        }
        opened => opened.map_err(|e| e.to_string())?,
    };
    if !file.metadata().map_err(|e| e.to_string())?.is_file() {
        return Err("not a regular file".into());
    }
    let mut text = String::new();
    file.take(MAX_CONFIG_BYTES as u64 + 1)
        .read_to_string(&mut text)
        .map_err(|e| e.to_string())?;
    if text.len() > MAX_CONFIG_BYTES {
        return Err(too_large());
    }
    Ok(Some(text))
}

/// Parse one file as strictly as startup does, but return only the keys it
/// sets. The whole file must be valid.
pub fn parse_layer(text: &str) -> Result<Table> {
    Config::parse(text)?;
    Ok(toml::from_str(text)?)
}

/// Parse a user file and combine it with `system`. Only the result has to be
/// valid: a user may set one of several keys that are checked together.
pub fn parse_user_layer(text: &str, system: Option<&Table>) -> Result<(Table, Config)> {
    crate::config::check_nesting(text)?;
    toml::from_str::<Config>(text)?;
    let user: Table = toml::from_str(text)?;
    let merged = merge_layers(system, Some(&user))?;
    Ok((user, merged))
}

/// `system` with every key `user` sets replaced. `[device]` is skipped: it
/// configures the hardware for everyone, and the hotplug and resume helpers,
/// which never see a user file, must agree with the daemon on it.
pub fn merge_layers(system: Option<&Table>, user: Option<&Table>) -> Result<Config> {
    let user = user.cloned().map(|mut user| {
        user.remove("device");
        user
    });
    Config::from_layers(system.cloned().into_iter().chain(user).collect())
}

/// One watched file and the last good settings read from it.
struct Layer {
    label: String,
    is_user: bool,
    /// An explicit `-c` file has nothing to fall back to when it vanishes.
    required: bool,
    reads: Receiver<FileRead>,
    last: Option<FileRead>,
    /// Judge the next read even if it equals the last one.
    recheck: bool,
    opened: Instant,
    /// Read successfully at least once (including "absent").
    ready: bool,
    table: Option<Table>,
    /// Why the last read is not in `table`.
    problems: Vec<Problem>,
}

impl Layer {
    fn new(label: String, is_user: bool, required: bool, reads: Receiver<FileRead>) -> Self {
        Self {
            label,
            is_user,
            required,
            reads,
            last: None,
            recheck: false,
            opened: Instant::now(),
            ready: false,
            table: None,
            problems: Vec::new(),
        }
    }

    /// The first read is still on its way.
    fn is_loading(&self) -> bool {
        self.last.is_none() && self.opened.elapsed() < USER_READ_LIMIT
    }

    /// Take the next read, if any. True when it changed the good settings.
    /// `system` is what a user file is combined with.
    fn update(&mut self, system: Option<&Table>) -> bool {
        let Ok(read) = self.reads.try_recv() else {
            return false;
        };
        if !std::mem::take(&mut self.recheck) && self.last.as_ref() == Some(&read) {
            return false;
        }
        self.last = Some(read.clone());
        self.problems.clear();
        let parsed = match read {
            Ok(None) if self.required => Err("file is missing".to_string()),
            Ok(None) => Ok(None),
            Ok(Some(text)) if self.is_user => match parse_user_layer(&text, system) {
                Ok((table, _)) => Ok(Some(table)),
                Err(e) => Err(private_reason(&text, &e)),
            },
            Ok(Some(text)) => parse_layer(&text).map(Some).map_err(|e| format!("{e:#}")),
            Err(reason) => Err(reason),
        };
        match parsed {
            Ok(table) => {
                if self.is_user && table.as_ref().is_some_and(|t| t.contains_key("device")) {
                    log::warn!(
                        "config: {}: [device] is ignored, set it in the system file",
                        self.label
                    );
                }
                self.table = table;
                self.ready = true;
                true
            }
            Err(reason) => {
                log::warn!(
                    "config: {} not applied, keeping the settings in use: {reason}",
                    self.label
                );
                self.problems = match &self.last {
                    Some(Ok(Some(text))) if self.is_user => schema::check(text, system),
                    Some(Ok(Some(text))) => schema::check_system(text),
                    _ => Vec::new(),
                };
                if self.problems.is_empty() {
                    self.problems.push(reason.into());
                }
                false
            }
        }
    }

    /// For the control socket. `applies` is false when the file is valid but
    /// left out of the settings.
    fn state(&self, applies: bool) -> serde_json::Value {
        let status = match &self.last {
            None => "loading",
            Some(_) if !self.problems.is_empty() => "rejected",
            Some(Ok(None)) => "absent",
            Some(_) if applies => "applied",
            Some(_) => "rejected",
        };
        let text = self
            .last
            .as_ref()
            .and_then(|read| read.as_ref().ok()?.as_ref());
        json!({
            "path": self.label,
            "status": status,
            "hash": text.map(|text| content_hash(text)),
            "problems": self.problems,
        })
    }
}

pub fn too_large() -> String {
    format!("larger than {MAX_CONFIG_BYTES} bytes")
}

/// 64-bit FNV-1a, so that an app can tell which of its saves was read.
fn content_hash(text: &str) -> String {
    let hash = text.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3)
    });
    format!("{hash:016x}")
}

/// Why a user file is invalid, without quoting it: the journal has other
/// readers than the file.
fn private_reason(text: &str, error: &anyhow::Error) -> String {
    let line = error
        .downcast_ref::<toml::de::Error>()
        .and_then(toml::de::Error::span)
        .and_then(|span| text.get(..span.start))
        .map(|before| format!(" at line {}", before.matches('\n').count() + 1))
        .unwrap_or_default();
    format!("invalid{line}; run `ltd doctor` as that user for details")
}

/// Settings the daemon should run with, kept up to date.
pub struct Reloader {
    system: Layer,
    user: Option<(u32, Layer)>,
    /// Only the installed file takes a user file on top: `-c` and
    /// `$LTD_CONFIG` outrank it.
    per_user: bool,
    /// logind's seat state.
    seat: Option<Receiver<FileRead>>,
    active: Option<u32>,
    current: Config,
    /// The user's table fits the system file and is part of `current`.
    user_applies: bool,
    /// Settings an app tries in place of that table, and for which user.
    trial: Option<(u32, Arc<Table>)>,
    last_trial: Instant,
    /// The trial fits the system file and is part of `current`.
    trial_applies: bool,
    /// Something changed that `current` does not reflect yet.
    changed: bool,
    wake: (SyncSender<()>, Receiver<()>),
}

impl Reloader {
    /// Watch `selected`, which startup already loaded as `current`.
    pub fn new(selected: SelectedConfigSource, current: Config) -> Self {
        let path = PathBuf::from(&selected.path);
        let per_user = selected.kind == ConfigSourceKind::Installed;
        let wake = sync_channel(1);
        Self {
            per_user,
            seat: Some(watch(wake.0.clone(), || Ok(PathBuf::from(SEAT_FILE)))),
            active: None,
            user_applies: false,
            trial: None,
            last_trial: Instant::now(),
            trial_applies: false,
            changed: false,
            system: Layer::new(
                selected.path,
                false,
                selected.kind == ConfigSourceKind::Explicit,
                watch(wake.0.clone(), move || Ok(path.clone())),
            ),
            user: None,
            current,
            wake,
        }
    }

    pub fn per_user(&self) -> bool {
        self.per_user
    }

    /// The active user changed and their file has not answered yet.
    pub fn is_switching(&self) -> bool {
        self.user
            .as_ref()
            .is_some_and(|(_, user)| user.is_loading())
    }

    /// Files behind the current settings, for the log.
    pub fn sources(&self) -> String {
        let system = match self.system.table {
            Some(_) => &self.system.label,
            None => "built-in defaults",
        };
        match &self.user {
            Some(_) if self.trial().is_some() => format!("{system} + settings an app tries"),
            Some((_, user)) if self.user_applies => format!("{system} + {}", user.label),
            _ => system.to_string(),
        }
    }

    /// The ordinary user who is active on seat0.
    pub fn active(&self) -> Option<u32> {
        self.active
    }

    /// Ends a [`Self::wait`].
    pub fn waker(&self) -> SyncSender<()> {
        self.wake.0.clone()
    }

    pub fn system(&self) -> Option<&Table> {
        self.system.table.as_ref()
    }

    /// Use `trial` in place of the user file's settings until told otherwise.
    /// False when a new one has to wait for a later call, so that an app cannot
    /// keep the daemon busy with them.
    pub fn set_trial(&mut self, trial: Option<(u32, Arc<Table>)>) -> bool {
        let is_same = match (&self.trial, &trial) {
            (Some((_, old)), Some((_, new))) => Arc::ptr_eq(old, new),
            (old, new) => old.is_none() && new.is_none(),
        };
        if is_same {
            return true;
        }
        if trial.is_some() && self.last_trial.elapsed() < TRIAL_INTERVAL {
            return false;
        }
        self.trial = trial;
        self.last_trial = Instant::now();
        self.changed = true;
        true
    }

    /// The trial's settings while they are in use.
    pub fn trial(&self) -> Option<&Table> {
        self.own_trial().filter(|_| self.trial_applies)
    }

    /// The trial, if it is the active user's.
    fn own_trial(&self) -> Option<&Table> {
        let trial = self.trial.as_ref();
        let own = trial.filter(|(uid, _)| Some(*uid) == self.active)?;
        Some(&own.1)
    }

    /// The files behind the settings, by name, lowest priority first.
    pub fn files(&self) -> Vec<(&'static str, Table)> {
        let system = match &self.system.table {
            Some(table) => Some(("system", table.clone())),
            // Never readable: what startup chose instead.
            None if !self.system.problems.is_empty() => {
                let mut fallback = Table::new();
                fallback.insert(
                    "enhanced_clicks".into(),
                    self.current.enhanced_clicks.into(),
                );
                Some(("default", fallback))
            }
            None => None,
        };
        let user = self.user.as_ref().filter(|_| self.user_applies);
        let user = user.and_then(|(_, user)| user.table.as_ref());
        let user = self.trial().or(user).cloned().map(|mut table| {
            table.remove("device");
            ("user", table)
        });
        system.into_iter().chain(user).collect()
    }

    /// Both files' state for the control socket. No user file: `null`.
    pub fn state(&self) -> serde_json::Value {
        let user = self.user.as_ref();
        json!({
            "system": self.system.state(true),
            "user": user.map(|(_, user)| user.state(self.user_applies)),
        })
    }

    /// Sleep for `limit`, or until a file changed.
    pub fn wait(&self, limit: Duration) {
        // Never disconnected: `self` holds a sender too.
        let _ = self.wake.1.recv_timeout(limit);
    }

    /// Complete settings when they changed since the last call. Never blocks
    /// on a config file.
    pub fn poll(&mut self) -> Option<Config> {
        if let Some(Ok(seat)) = self.seat.as_ref().map(Receiver::try_recv) {
            self.active = active_uid_from(&seat);
        }
        let wake = self.wake.0.clone();
        let user = self.active.filter(|_| self.per_user);
        self.poll_as(user, move |uid| {
            Layer::new(user_label(uid), true, false, watch_user(uid, wake.clone()))
        })
    }

    fn poll_as(&mut self, active: Option<u32>, open: impl Fn(u32) -> Layer) -> Option<Config> {
        let system_changed = self.system.update(None);
        self.changed |= system_changed;
        if self.user.as_ref().map(|(uid, _)| *uid) != active {
            self.user = active.map(|uid| (uid, open(uid)));
            self.changed = true;
        }
        if !self.system.ready {
            return None;
        }
        let system = self.system.table.as_ref();
        if let Some((_, user)) = &mut self.user {
            if system_changed {
                // The same user file may fit now, or no longer.
                user.recheck = true;
            }
            self.changed |= user.update(system);
            // Waiting for the next user's file avoids a detour over the system
            // settings.
            if user.is_loading() {
                return None;
            }
        }
        if !std::mem::take(&mut self.changed) {
            return None;
        }
        let user = self.user.as_ref().and_then(|(_, user)| user.table.as_ref());
        self.user_applies = user.is_some();
        let merged = merge_layers(system, user).or_else(|_| {
            // Only a new system file gets here: user files are checked above.
            log::warn!(
                "config: the user file no longer fits the system file and is not \
                 applied; run `ltd doctor` as that user for details"
            );
            self.user_applies = false;
            merge_layers(system, None)
        });
        // Checked before, but the system file may have changed since.
        let trial = self
            .own_trial()
            .and_then(|trial| merge_layers(system, Some(trial)).ok());
        self.trial_applies = trial.is_some();
        let merged = trial.or(merged.ok());
        let merged = merged.filter(|merged| *merged != self.current)?;
        self.current = merged.clone();
        Some(merged)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::PadId;
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::rc::Rc;
    use std::sync::mpsc::SyncSender;

    fn toml(body: &str) -> String {
        format!("schema_version = 1\n{body}")
    }

    fn ok(body: &str) -> FileRead {
        Ok(Some(toml(body)))
    }

    #[test]
    fn a_trial_replaces_the_user_file_for_its_user_only() {
        let mut fx = Fixture::new(ConfigSourceKind::Installed);
        fx.active = Some(1);
        fx.reloader.active = fx.active;
        fx.system(ok("click.margin = 7\n\
             touchpad.press_pressure = 50\ntouchpad.release_pressure = 40"));
        let saved = fx.user(1, ok("pointer.speed = 60")).unwrap();
        let trial = |fx: &mut Fixture, uid: u32, body: &str| {
            fx.reloader.last_trial -= TRIAL_INTERVAL;
            let table: Table = ::toml::from_str(&toml(body)).unwrap();
            assert!(fx.reloader.set_trial(Some((uid, Arc::new(table)))));
            fx.poll()
        };
        let tried = trial(&mut fx, 1, "pointer.speed = 70").unwrap();
        assert_eq!((tried.pointer.speed, tried.click.margin), (70, 7));
        assert_eq!(fx.reloader.files()[1].1["pointer"]["speed"], 70.into());
        // Too soon for another one.
        let table: Table = ::toml::from_str(&toml("pointer.speed = 80")).unwrap();
        assert!(!fx.reloader.set_trial(Some((1, Arc::new(table)))));
        assert_eq!(fx.poll(), None);
        // A file saved meanwhile counts afterwards.
        assert_eq!(fx.user(1, ok("pointer.speed = 90")), None);
        fx.reloader.set_trial(None);
        assert_eq!(fx.poll().unwrap().pointer.speed, 90);
        fx.user(1, ok("pointer.speed = 60"));
        assert_eq!(fx.reloader.current, saved);
        assert_eq!(trial(&mut fx, 2, "pointer.speed = 70"), None);
        // One that no longer fits a new system file is not used.
        trial(&mut fx, 1, "touchpad.release_pressure = 45").unwrap();
        fx.system(ok(
            "touchpad.press_pressure = 30\ntouchpad.release_pressure = 20",
        ));
        fx.poll();
        assert_eq!(fx.reloader.current.pointer.speed, 60);
        assert_eq!(fx.reloader.trial(), None);
        assert_eq!(fx.reloader.files()[1].1["pointer"]["speed"], 60.into());
    }

    /// Reloader fed by the test instead of reader threads.
    struct Fixture {
        reloader: Reloader,
        system: SyncSender<FileRead>,
        users: Rc<RefCell<HashMap<u32, SyncSender<FileRead>>>>,
        active: Option<u32>,
    }

    impl Fixture {
        fn new(kind: ConfigSourceKind) -> Self {
            let (system, reads) = sync_channel(4);
            Self {
                reloader: Reloader {
                    system: Layer::new(
                        "system".into(),
                        false,
                        kind == ConfigSourceKind::Explicit,
                        reads,
                    ),
                    user: None,
                    per_user: kind == ConfigSourceKind::Installed,
                    seat: None,
                    active: None,
                    current: Config::default(),
                    user_applies: false,
                    trial: None,
                    last_trial: Instant::now(),
                    trial_applies: false,
                    changed: false,
                    wake: sync_channel(1),
                },
                system,
                users: Rc::default(),
                active: None,
            }
        }

        fn poll(&mut self) -> Option<Config> {
            let users = Rc::clone(&self.users);
            self.reloader.poll_as(self.active, |uid| {
                let (sender, reads) = sync_channel(4);
                users.borrow_mut().insert(uid, sender);
                Layer::new(format!("user {uid}"), true, false, reads)
            })
        }

        fn system(&mut self, read: FileRead) -> Option<Config> {
            self.system.send(read).unwrap();
            self.poll()
        }

        fn user(&mut self, uid: u32, read: FileRead) -> Option<Config> {
            self.users.borrow()[&uid].send(read).unwrap();
            self.poll()
        }

        /// Poll again after the active user's file did not arrive in time.
        fn poll_late(&mut self) -> Option<Config> {
            assert_eq!(self.poll(), None, "the file may still arrive");
            let (_, layer) = self.reloader.user.as_mut().unwrap();
            layer.opened = Instant::now().checked_sub(USER_READ_LIMIT).unwrap();
            self.poll()
        }
    }

    #[test]
    fn user_keys_override_system_keys_and_defaults() {
        let system = parse_layer(&toml(
            r#"
[device]
polling_rate = 90
[click]
sensitivity = 40
click_1 = { action = "super+left", stagger_ms = 200 }
click_2 = "back"
[force]
transition_mode = "continuous"
[force.transitions]
1 = "cut"
2 = "cut"
[spoof.slide]
4 = 1
5 = 2
"#,
        ))
        .unwrap();
        let user = parse_layer(&toml(
            r#"
[device]
polling_rate = 60
[click]
margin = 9
click_1 = { action = "super+right" }
[force.transitions]
1 = "default"
3 = "cut"
[spoof.slide]
5 = 0
[haptics]
haptic = 7
"#,
        ))
        .unwrap();
        let merged = merge_layers(Some(&system), Some(&user)).unwrap();
        assert_eq!(merged.click.margin, 9);
        assert_eq!(merged.haptics.haptic, 7);
        assert_eq!(merged.click.sensitivity, 40, "unset by the user");
        assert_eq!(merged.click.click_2, "back".into());
        assert_eq!(merged.click.click_1, "super+right".into(), "no old stagger");
        assert!(!merged.is_cut_transition(1), "reset the system override");
        assert!(merged.is_cut_transition(2), "keep the system override");
        assert!(merged.is_cut_transition(3), "set a user override");
        assert_eq!(merged.spoof.slide, [(4, 1), (5, 0)].into());
        assert_eq!(merged.device.polling_rate, 90, "[device] is system-wide");
        assert_eq!(merged.pointer.speed, 100, "default");
        assert_eq!(merge_layers(None, None).unwrap(), Config::default());
    }

    #[test]
    fn edits_apply_and_bad_ones_keep_the_last_good_settings() {
        let mut fx = Fixture::new(ConfigSourceKind::Installed);
        fx.active = Some(1000);
        assert_eq!(fx.poll(), None);
        // The user's file is not used before the system file was read once.
        assert_eq!(fx.user(1000, ok("[pointer]\nspeed = 150")), None);
        let both = fx.system(ok("[click]\nmargin = 9")).unwrap();
        assert_eq!((both.pointer.speed, both.click.margin), (150, 9));

        for bad in [
            Ok(Some(String::new())),
            ok("[pointer]\nspeed = 0"),
            ok("[pointer]\nsped = 5"),
            Err("Permission denied".into()),
        ] {
            assert_eq!(fx.system(bad.clone()), None, "{bad:?}");
            assert_eq!(fx.user(1000, bad.clone()), None, "{bad:?}");
        }
        // Each file recovers on its own, and a deleted one stops applying.
        let good = fx.user(1000, ok("[pointer]\nspeed = 160")).unwrap();
        assert_eq!((good.pointer.speed, good.click.margin), (160, 9));
        let lower = fx.user(1000, Ok(None)).unwrap();
        assert_eq!((lower.pointer.speed, lower.click.margin), (100, 9));
        assert_eq!(fx.system(Ok(None)), Some(Config::default()));
        assert_eq!(fx.reloader.sources(), "built-in defaults");
    }

    #[test]
    fn only_the_active_users_file_applies() {
        let mut fx = Fixture::new(ConfigSourceKind::Installed);
        assert_eq!(fx.system(ok("")), None);
        fx.active = Some(1000);
        assert_eq!(fx.poll(), None);
        let first = fx.user(1000, ok("[pointer]\nspeed = 150")).unwrap();
        assert_eq!(first.pointer.speed, 150);
        assert_eq!(fx.reloader.sources(), "system + user 1000");

        // The next user's file replaces the settings in one step.
        fx.active = Some(1001);
        assert_eq!(fx.poll(), None);
        let second = fx.user(1001, ok("[click]\nmargin = 9")).unwrap();
        assert_eq!((second.pointer.speed, second.click.margin), (100, 9));

        // A slow or broken one does not keep the previous user's settings.
        fx.active = Some(1000);
        assert_eq!(fx.poll_late(), Some(Config::default()));
        assert!(fx.user(1000, ok("[pointer]\nspeed = 150")).is_some());
        fx.active = Some(1001);
        assert_eq!(fx.poll(), None);
        assert_eq!(
            fx.user(1001, ok("[pointer]\nspeed = 0")),
            Some(Config::default())
        );
        assert_eq!(
            fx.user(1001, ok("[pointer]\nspeed = 50"))
                .unwrap()
                .pointer
                .speed,
            50
        );
        fx.active = None;
        assert_eq!(fx.poll(), Some(Config::default()), "logout");
        fx.active = Some(1000);
        assert_eq!(fx.poll(), None);
        assert_eq!(
            fx.user(1000, ok("[pointer]\nspeed = 150"))
                .unwrap()
                .pointer
                .speed,
            150,
            "login again"
        );
    }

    #[test]
    fn missing_explicit_file_keeps_settings_but_env_file_falls_back() {
        for (kind, expected) in [
            (ConfigSourceKind::Explicit, None),
            (ConfigSourceKind::Env, Some(Config::default())),
        ] {
            let mut fx = Fixture::new(kind);
            assert!(fx.system(ok("[pointer]\nspeed = 150")).is_some());
            assert_eq!(fx.system(Ok(None)), expected, "{kind:?}");
        }
    }

    #[test]
    fn user_errors_name_the_line_but_never_the_content() {
        for (text, line) in [
            ("schema_version = 1\nsecret-token\n", " at line 2"),
            (
                "schema_version = 1\n\nlog_level = [\"secret\"]",
                " at line 3",
            ),
            ("schema_version = 1\nlog_level = \"secret\"", ""),
        ] {
            let error = parse_layer(text).unwrap_err();
            let reason = private_reason(text, &error);
            assert!(!reason.contains("secret"), "{reason}");
            assert!(reason.starts_with(&format!("invalid{line};")), "{reason}");
        }
    }

    #[test]
    fn state_tells_an_app_what_became_of_a_save() {
        let mut fx = Fixture::new(ConfigSourceKind::Installed);
        assert_eq!(fx.reloader.state()["system"]["status"], "loading");
        assert!(fx.reloader.state()["user"].is_null());
        fx.active = Some(1000);
        fx.system(ok("[touchpad]\npress_pressure = 60\nrelease_pressure = 40"));
        fx.user(1000, ok("[pointer]\nspeed = 50"));
        let state = fx.reloader.state();
        assert_eq!(state["system"]["status"], "applied");
        assert_eq!(state["user"]["status"], "applied");
        let hash = content_hash(&toml("[pointer]\nspeed = 50"));
        assert_eq!(state["user"]["hash"], hash);
        assert_eq!(content_hash("a"), "af63dc4c8601ec8c", "the usual FNV-1a");

        fx.user(
            1000,
            ok("[pointer]\nspeed = 0\n[touchpad]\nrelease_pressure = 1"),
        );
        let user = &fx.reloader.state()["user"];
        assert_eq!(user["status"], "rejected");
        assert_eq!(user["problems"][0]["key"], "pointer.speed");
        assert_ne!(user["hash"], hash);
        let speed = &fx.reloader.files()[1].1["pointer"]["speed"];
        assert_eq!(speed.as_integer(), Some(50), "still the last good one");

        // Valid alone, but no longer with the system file.
        fx.user(1000, ok("[touchpad]\npress_pressure = 70"));
        fx.system(Ok(None));
        assert_eq!(fx.reloader.state()["system"]["status"], "absent");
        assert_eq!(fx.reloader.state()["user"]["status"], "rejected");
        assert!(fx.reloader.files().is_empty());
        fx.user(1000, Ok(None));
        assert_eq!(fx.reloader.state()["user"]["status"], "absent");
    }

    #[test]
    fn a_system_file_that_was_never_good_is_rejected_not_absent() {
        let mut fx = Fixture::new(ConfigSourceKind::Installed);
        // What startup falls back to.
        fx.reloader.current.enhanced_clicks = false;
        // Only a system file's `[device]` counts.
        fx.system(ok("device.polling_rate = 0"));
        let system = &fx.reloader.state()["system"];
        assert_eq!(system["status"], "rejected");
        assert_eq!(system["problems"][0]["key"], "device.polling_rate");
        let files = fx.reloader.files();
        assert_eq!(files[0].0, "default");
        assert_eq!(files[0].1["enhanced_clicks"].as_bool(), Some(false));
        fx.system(ok(""));
        assert_eq!(fx.reloader.files()[0].0, "system");
    }

    #[test]
    fn a_trackpad_section_applies_from_both_files_and_a_bad_one_changes_nothing() {
        let section = |speed: u32| {
            ok(&format!(
                "[[trackpad]]\nid = \"a\"\npointer.speed = {speed}"
            ))
        };
        let speed = |config: Option<Config>| {
            let pad = PadId {
                name: "A".into(),
                ..PadId::default()
            };
            config.map(|config| config.for_trackpad(&pad).pointer.speed)
        };
        let mut fx = Fixture::new(ConfigSourceKind::Installed);
        fx.active = Some(1000);
        fx.poll();
        fx.user(1000, Ok(None));
        assert_eq!(speed(fx.system(section(30))), Some(30));
        assert_eq!(speed(fx.user(1000, section(60))), Some(60));
        assert_eq!(speed(fx.user(1000, section(0))), None);
        assert_eq!(speed(fx.system(section(40))), Some(60), "still the user's");
        assert_eq!(speed(fx.user(1000, Ok(None))), Some(40));
    }

    #[test]
    fn active_uid_comes_from_the_seat_file() {
        let dir = tempfile::tempdir().unwrap();
        let seat = dir.path().join("seat0");
        assert_eq!(active_uid_from(&read_file(&seat)), None, "no logind");
        for (text, expected) in [
            (
                "IS_SEAT0=1\nACTIVE=2\nACTIVE_UID=1000\nUIDS=1001 1000\n",
                Some(1000),
            ),
            ("IS_SEAT0=1\nUIDS=1000\n", None),
            ("ACTIVE=2\nACTIVE_UID=0\n", None),
            ("ACTIVE_UID=x\n", None),
        ] {
            std::fs::write(&seat, text).unwrap();
            assert_eq!(active_uid_from(&read_file(&seat)), expected, "{text}");
        }
    }

    #[test]
    fn reads_only_bounded_regular_files() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        assert_eq!(read_file(&path), Ok(None));
        std::fs::write(&path, "text").unwrap();
        assert_eq!(read_file(&path), Ok(Some("text".into())));
        std::fs::write(&path, vec![b'#'; MAX_CONFIG_BYTES]).unwrap();
        assert!(read_file(&path).is_ok());
        std::fs::write(&path, vec![b'#'; MAX_CONFIG_BYTES + 1]).unwrap();
        assert!(read_file(&path).unwrap_err().contains("larger"));
        std::fs::write(&path, [0xff, 0xfe]).unwrap();
        assert!(read_file(&path).is_err());

        let link = dir.path().join("link");
        std::os::unix::fs::symlink(dir.path().join("gone"), &link).unwrap();
        assert!(read_file(&link).is_err(), "dangling link is not absence");
        assert!(read_file(dir.path()).is_err(), "directory");
        assert!(read_file(Path::new("/dev/zero")).is_err(), "device");
        let fifo = dir.path().join("fifo");
        let name = std::ffi::CString::new(fifo.as_os_str().as_bytes()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
        // Would hang here if the open waited for a writer.
        assert!(read_file(&fifo).is_err(), "FIFO");
    }

    #[test]
    fn become_user_drops_to_that_users_permissions() {
        let own = unsafe { libc::geteuid() };
        let dir = tempfile::tempdir().unwrap();
        let private = dir.path().join("private");
        std::fs::write(&private, "root only").unwrap();
        let owner_only = std::os::unix::fs::PermissionsExt::from_mode(0o600);
        std::fs::set_permissions(&private, owner_only).unwrap();
        // Own threads: file permissions change per thread and stay changed.
        let other = std::thread::spawn(move || become_user(1).map(|_| read_file(&private)));
        match other.join().unwrap() {
            Ok(read) => {
                assert_eq!(own, 0, "only root may switch");
                assert!(read.is_err(), "still reads as root: {read:?}");
            }
            Err(_) => assert_ne!(own, 0, "root must be able to switch"),
        }
        let unknown = std::thread::spawn(|| become_user(u32::MAX - 7));
        assert!(unknown.join().unwrap().is_err());
    }

    #[test]
    fn user_file_is_checked_together_with_the_system_file() {
        let system = "[touchpad]\npress_pressure = 60\nrelease_pressure = 40\nforce_pressure = 100";
        let pressures = |cfg: Config| {
            let pad = cfg.touchpad;
            (pad.press_pressure, pad.release_pressure, pad.force_pressure)
        };
        let mut fx = Fixture::new(ConfigSourceKind::Installed);
        fx.active = Some(1000);
        assert_eq!(fx.system(ok(system)), None);
        // Each of these would be invalid without the system file.
        for (key, expected) in [
            ("press_pressure = 80", (80, 40, 100)),
            ("force_pressure = 120", (60, 40, 120)),
            ("release_pressure = 30", (60, 30, 100)),
        ] {
            let read = ok(&format!("[touchpad]\n{key}"));
            assert_eq!(pressures(fx.user(1000, read).unwrap()), expected);
        }
        // Valid alone, but above the system's force pressure.
        let clash = ok("[touchpad]\npress_pressure = 200\nrelease_pressure = 150");
        assert_eq!(fx.user(1000, clash.clone()), None, "keeps the last good");
        fx.active = Some(1001);
        assert_eq!(fx.poll(), None);
        assert_eq!(
            pressures(fx.user(1001, clash.clone()).unwrap()),
            (60, 40, 100)
        );

        // A system file that fits later brings the same user file back, and one
        // that stops fitting applies without it.
        let alone = fx.system(ok("[click]\nmargin = 9")).unwrap();
        assert_eq!((alone.click.margin, alone.touchpad.press_pressure), (9, 0));
        let both = fx.user(1001, clash).unwrap();
        assert_eq!((both.click.margin, both.touchpad.press_pressure), (9, 200));
        assert_eq!(pressures(fx.system(ok(system)).unwrap()), (60, 40, 100));
        assert_eq!(fx.reloader.sources(), "system");
        // Its settings return with the system file that they fit, even if the
        // user broke the file in the meantime.
        assert_eq!(fx.user(1001, ok("[pointer]\nspeed = 0")), None);
        let again = fx.system(ok("[click]\nmargin = 9")).unwrap();
        assert_eq!(again.touchpad.press_pressure, 200);
        assert_eq!(fx.reloader.sources(), "system + user 1001");
    }

    #[test]
    fn a_file_that_never_settles_does_not_keep_its_thread() {
        let count = std::cell::Cell::new(0);
        let read = || {
            count.set(count.get() + 1);
            Ok(Some(count.get().to_string()))
        };
        assert!(settle(read(), read).unwrap_err().contains("changing"));
        assert_eq!(
            settle(Ok(None), || Ok(Some("a".into()))),
            Ok(Some("a".into()))
        );
    }

    #[test]
    fn a_failed_account_lookup_is_repeated() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(&path, "one").unwrap();
        let failures = std::sync::atomic::AtomicU32::new(1);
        let (wake, _wakes) = sync_channel(1);
        let reads = watch(wake, move || {
            match failures.swap(0, std::sync::atomic::Ordering::SeqCst) {
                0 => Ok(path.clone()),
                _ => Err("no such account".into()),
            }
        });
        wait_for(&reads, Err("no such account".into()));
        wait_for(&reads, Ok(Some("one".into())));
    }

    /// A watched file, with the reads and wake-ups its thread sends.
    fn watched(path: &Path) -> (Receiver<FileRead>, Receiver<()>) {
        let (wake, wakes) = sync_channel(1);
        let path = path.to_path_buf();
        (watch(wake, move || Ok(path.clone())), wakes)
    }

    fn wait_for(reads: &Receiver<FileRead>, expected: FileRead) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while reads.recv_timeout(Duration::from_secs(5)).unwrap() != expected {
            assert!(Instant::now() < deadline, "no {expected:?}");
        }
    }

    #[test]
    fn watcher_follows_renames_deletion_and_late_directories() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("late");
        let path = folder.join("config.toml");
        let (reads, wakes) = watched(&path);
        wait_for(&reads, Ok(None));
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(&path, "one").unwrap();
        wait_for(&reads, Ok(Some("one".into())));
        // Same size, by rename: contents decide, not timestamps.
        std::fs::write(folder.join("new"), "two").unwrap();
        std::fs::rename(folder.join("new"), &path).unwrap();
        wait_for(&reads, Ok(Some("two".into())));
        assert!(wakes.try_recv().is_ok());
        std::fs::remove_dir_all(&folder).unwrap();
        wait_for(&reads, Ok(None));
    }

    #[test]
    fn a_save_ends_the_wait_but_a_half_written_file_does_not() {
        use std::io::Write;
        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().join("dotfiles");
        let home = dir.path().join("home");
        std::fs::create_dir(&real).unwrap();
        std::fs::create_dir(&home).unwrap();
        let link = home.join("config.toml");
        std::os::unix::fs::symlink(real.join("config.toml"), &link).unwrap();
        let ends_wait = |changes: &OwnedFd| {
            let mut fd = libc::pollfd {
                fd: changes.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            };
            unsafe { libc::poll(&mut fd, 1, 0) == 1 }
        };

        let mut file = std::fs::File::create(real.join("config.toml")).unwrap();
        let changes = watch_directories(&link).unwrap();
        file.write_all(b"half").unwrap();
        assert!(!ends_wait(&changes), "still being written");
        file.write_all(b" and the rest").unwrap();
        drop(file);
        assert!(ends_wait(&changes), "saved, behind a link");

        let changes = watch_directories(&link).unwrap();
        assert!(!ends_wait(&changes));
        std::fs::remove_file(&link).unwrap();
        assert!(ends_wait(&changes), "link removed");
    }
}
