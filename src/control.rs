//! Control socket: lets a settings app of the active user see the trackpads,
//! their touches, the settings and their limits, and try settings for a while.
//! It never writes a file or presses a key. `docs/CONTROL.md` has the format.
//!
//! Every local user can connect, so each message is untrusted: only the user
//! who is active on seat0 gets an answer, and messages, connections and
//! unsent output are limited. One thread serves the socket and talks to the
//! daemon loop only through [`Shared`], so no client can hold up input.

use std::io::{ErrorKind, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::mpsc::SyncSender;
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use serde::Deserialize;
use serde_json::{json, Map, Value};
use toml::Table;

use crate::lock::DRIVER_SOCK;
use crate::schema;

pub mod live;
pub mod permission;
pub mod state;

use live::{Buzz, Feed, Pads, Screen};
use permission::{Peer, Question};

/// Opens a dialog that asks the user about the process behind a connection.
type Ask = fn(&Peer) -> std::io::Result<std::process::Child>;

/// Raised when an existing message changes its meaning. New fields and new
/// methods do not raise it.
const PROTOCOL: u32 = 1;
const MAX_CONNECTIONS: usize = 4;
/// A config file of the maximum size, with room for JSON escapes.
const MAX_REQUEST: usize = 256 * 1024;
/// A client that takes none of its output for this long is dropped.
const WRITE_LIMIT: Duration = Duration::from_secs(5);

/// Between two messages with touches.
const LIVE_INTERVAL: Duration = Duration::from_millis(17);
/// How often to look for the user's answer.
const ANSWER_INTERVAL: Duration = Duration::from_millis(100);
const BUZZ_INTERVAL: Duration = Duration::from_millis(100);
/// Between two dialogs, whoever asks: each one starts a process.
const ASK_INTERVAL: Duration = Duration::from_secs(1);
/// Long enough to try something, short enough to sit out clicks that do not
/// work.
const MAX_TRIAL_SECONDS: u64 = 60;

/// As much as the main thread, which reads the same files.
const STACK_SIZE: usize = 8 * 1024 * 1024;

/// The socket beside the daemon's lock socket. A daemon started with another
/// lock has its own.
pub fn socket_path(lock_socket: &str) -> PathBuf {
    match lock_socket {
        DRIVER_SOCK => Path::new(lock_socket).with_file_name("control.sock"),
        other => format!("{other}.control").into(),
    }
}

/// What the daemon loop and the socket thread share.
#[derive(Default)]
struct Shared {
    /// The only user who gets answers.
    active: Option<u32>,
    /// How often `active` has changed. A user who comes back starts anew.
    switches: u64,
    /// What user files are checked against.
    system: Option<Table>,
    /// Not with `-c` or `$LTD_CONFIG`.
    takes_user_files: bool,
    subscribers: usize,
    /// For subscribers, and its number. `None` = not known yet.
    state: Option<Value>,
    revision: u64,
    trial: Option<Trial>,
    /// For the trackpad with this node.
    buzz: Option<(String, Buzz)>,
    last_buzz: Option<Instant>,
    last_question: Option<Instant>,
    /// `trial` or `buzz` is new to the daemon loop.
    has_orders: bool,
    stop: bool,
}

/// Settings used in place of the user file's for a while.
struct Trial {
    settings: Arc<Table>,
    until: Instant,
    /// The connection it ends with.
    client: u64,
}

/// The daemon loop's handle on the socket thread.
pub struct Control {
    shared: Arc<Mutex<Shared>>,
    wake: UnixStream,
    thread: Option<JoinHandle<()>>,
    path: PathBuf,
}

fn lock(shared: &Mutex<Shared>) -> MutexGuard<'_, Shared> {
    shared.lock().unwrap_or_else(|e| e.into_inner())
}

impl Control {
    /// Serve `path`. Only the holder of the daemon lock may call this: it
    /// replaces a socket left there. `wake_daemon` gets a message when the
    /// daemon loop has something to publish.
    pub fn start(
        path: PathBuf,
        wake_daemon: SyncSender<()>,
        feed: Arc<Feed>,
        screen_is_locked: fn() -> bool,
        ask: Ask,
        takes_user_files: bool,
    ) -> Result<Self> {
        match std::fs::remove_file(&path) {
            Err(e) if e.kind() != ErrorKind::NotFound => return Err(e).context("old socket"),
            _ => {}
        }
        let listener = UnixListener::bind(&path).context("binding")?;
        listener.set_nonblocking(true)?;
        // Who may use it is decided for each connection.
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o666))?;
        let (wake, woken) = UnixStream::pair()?;
        wake.set_nonblocking(true)?;
        woken.set_nonblocking(true)?;
        let shared = Arc::new(Mutex::new(Shared {
            takes_user_files,
            ..Shared::default()
        }));
        let server = Server {
            shared: Arc::clone(&shared),
            listener,
            woken,
            wake_daemon,
            clients: Vec::new(),
            accepted: 0,
            feed,
            live_due: Instant::now(),
            screen: Screen::new(screen_is_locked),
            screen_is_locked,
            ask,
            switches: 0,
        };
        let thread = std::thread::Builder::new()
            .name("control".into())
            .stack_size(STACK_SIZE)
            .spawn(move || server.run())?;
        Ok(Self {
            shared,
            wake,
            thread: Some(thread),
            path,
        })
    }

    /// Who may use the socket, and the system file's settings.
    pub fn set_active(&self, active: Option<u32>, system: Option<&Table>) {
        let mut shared = lock(&self.shared);
        if shared.system.as_ref() != system {
            shared.system = system.cloned();
        }
        if shared.active != active {
            shared.active = active;
            shared.switches += 1;
            // They are about the previous user.
            shared.state = None;
            shared.trial = None;
            shared.buzz = None;
            drop(shared);
            self.notify();
        }
    }

    /// Someone wants to be told the state.
    pub fn has_subscribers(&self) -> bool {
        lock(&self.shared).subscribers > 0
    }

    /// Tell every subscriber `state`, if it is new.
    pub fn publish(&self, state: Value) {
        let mut shared = lock(&self.shared);
        if shared.state.as_ref() != Some(&state) {
            shared.state = Some(state);
            shared.revision += 1;
            drop(shared);
            self.notify();
        }
    }

    /// Settings to use in place of the user file's, and for which user. The
    /// daemon loop asks all the time, so they end even if every app hangs.
    pub fn trial(&self) -> Option<(u32, Arc<Table>)> {
        let mut shared = lock(&self.shared);
        shared.trial.take_if(|trial| Instant::now() >= trial.until);
        let settings = Arc::clone(&shared.trial.as_ref()?.settings);
        Some((shared.active?, settings))
    }

    /// A feedback to play on the trackpad with this node.
    /// Not when the app tries other settings than `trial` by now: it is meant
    /// for those.
    pub fn take_buzz(&self, trial: Option<&(u32, Arc<Table>)>) -> Option<(String, Buzz)> {
        let mut shared = lock(&self.shared);
        let newest = shared.trial.as_ref().map(|trial| &trial.settings);
        let is_newest = match (newest, trial) {
            (Some(newest), Some((_, settings))) => Arc::ptr_eq(newest, settings),
            (newest, trial) => newest.is_none() && trial.is_none(),
        };
        is_newest.then(|| shared.buzz.take()).flatten()
    }

    fn notify(&self) {
        // When full, the thread has a wakeup pending already.
        let _ = (&self.wake).write(&[1]);
    }
}

impl Drop for Control {
    fn drop(&mut self) {
        lock(&self.shared).stop = true;
        self.notify();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        let _ = std::fs::remove_file(&self.path);
    }
}

struct Client {
    /// Never used twice.
    number: u64,
    stream: UnixStream,
    peer: Peer,
    /// [`Shared::switches`] when it connected. The next one ends it.
    switches: u64,
    ask: Ask,
    question: Option<Question>,
    /// The user lets it see touches and try settings.
    is_allowed: bool,
    input: Vec<u8>,
    /// Not sent yet. While there is any, no request is read, so a client
    /// that does not read its answers cannot make them pile up.
    output: Vec<u8>,
    /// When output was last taken, or started waiting.
    progress: Instant,
    subscribed: bool,
    /// Touches on their way to it, while it watches.
    pads: Option<Pads>,
    /// The last state this client was sent.
    revision: u64,
}

struct Server {
    shared: Arc<Mutex<Shared>>,
    listener: UnixListener,
    woken: UnixStream,
    wake_daemon: SyncSender<()>,
    clients: Vec<Client>,
    accepted: u64,
    feed: Arc<Feed>,
    /// When touches may be sent again.
    live_due: Instant,
    screen: Screen,
    screen_is_locked: fn() -> bool,
    ask: Ask,
    /// The last [`Shared::switches`] seen.
    switches: u64,
}

impl Server {
    fn run(mut self) {
        loop {
            self.wait();
            while matches!((&self.woken).read(&mut [0; 64]), Ok(n) if n > 0) {}
            let (active, switches) = {
                let shared = lock(&self.shared);
                if shared.stop {
                    return;
                }
                (shared.active, shared.switches)
            };
            if std::mem::replace(&mut self.switches, switches) != switches {
                // Of the previous user.
                self.clients.clear();
                self.feed.take();
                self.screen = Screen::new(self.screen_is_locked);
            }
            self.accept(active);
            let shared = &self.shared;
            self.clients
                .retain_mut(|client| client.serve(shared).is_ok());
            self.send_touches();
            self.update_shared();
        }
    }

    /// Whoever takes them slowly gets fewer positions, but every action.
    fn send_touches(&mut self) {
        let wanted = self.clients.iter().any(|client| client.pads.is_some());
        let open = self.screen.is_open(wanted);
        self.feed.set_watched(open);
        let (samples, is_complete) = self.feed.take();
        let now = Instant::now();
        let is_due = now >= self.live_due;
        let shared = &self.shared;
        let mut sent = false;
        self.clients.retain_mut(|client| {
            let Some(pads) = &mut client.pads else {
                return true;
            };
            if open {
                pads.add(&samples);
                if !is_complete {
                    // A lift may be among the lost ones. The next report
                    // brings back what still touches.
                    pads.lift();
                }
            } else {
                pads.lift_all();
            }
            if !is_due || !client.output.is_empty() {
                return true;
            }
            let Some(news) = pads.news() else { return true };
            sent = true;
            client.send_live(&news, shared).is_ok()
        });
        if sent {
            self.live_due = now + LIVE_INTERVAL;
        }
    }

    /// Until a client, the daemon loop or the clock needs something.
    fn wait(&self) {
        let poll = |fd: i32, events: i16| libc::pollfd {
            fd,
            events,
            revents: 0,
        };
        let mut fds = vec![
            poll(self.woken.as_raw_fd(), libc::POLLIN),
            poll(self.listener.as_raw_fd(), libc::POLLIN),
        ];
        let mut timeout = -1;
        for client in &self.clients {
            let events = if client.output.is_empty() {
                libc::POLLIN
            } else {
                timeout = 1000;
                libc::POLLOUT
            };
            fds.push(poll(client.stream.as_raw_fd(), events));
        }
        if self.clients.iter().any(|client| client.question.is_some()) {
            timeout = ANSWER_INTERVAL.as_millis() as libc::c_int;
        }
        if self.clients.iter().any(|client| client.pads.is_some()) {
            timeout = LIVE_INTERVAL.as_millis() as libc::c_int;
        }
        // SAFETY: `fds` is valid for its length, and every descriptor in it is
        // open for as long as `self` is borrowed.
        let ready = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, timeout) };
        if ready < 0 && std::io::Error::last_os_error().kind() != ErrorKind::Interrupted {
            // Out of memory. Do not spin.
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    fn accept(&mut self, active: Option<u32>) {
        // The rest waits for the next round, so that nobody can fill this one.
        for _ in 0..16 {
            let stream = match self.listener.accept() {
                Ok((stream, _)) => stream,
                Err(e) if e.kind() == ErrorKind::WouldBlock => return,
                Err(e) => {
                    log::debug!("control: accept failed: {e}");
                    // It stays readable, for example without free descriptors.
                    std::thread::sleep(Duration::from_millis(100));
                    return;
                }
            };
            let peer = Peer::of(&stream);
            let refusal = if peer.is_none() || peer.map(|peer| peer.uid) != active {
                "only the user who is active on seat0 can connect"
            } else if self.clients.len() >= MAX_CONNECTIONS {
                "too many connections"
            } else {
                ""
            };
            let (true, Some(peer)) = (stream.set_nonblocking(true).is_ok(), peer) else {
                continue;
            };
            if !refusal.is_empty() {
                let _ = (&stream).write(&line(&error(Value::Null, "refused", refusal)));
                continue;
            }
            self.accepted += 1;
            self.clients.push(Client {
                number: self.accepted,
                stream,
                peer,
                switches: self.switches,
                ask: self.ask,
                question: None,
                is_allowed: false,
                input: Vec::new(),
                output: Vec::new(),
                progress: Instant::now(),
                subscribed: false,
                pads: None,
                revision: 0,
            });
        }
    }

    fn update_shared(&self) {
        let subscribers = self.clients.iter().filter(|c| c.subscribed).count();
        let mut shared = lock(&self.shared);
        if shared.subscribers == 0 && subscribers > 0 {
            // Nobody kept it up to date. No client has seen it either.
            shared.state = None;
            shared.has_orders = true;
        }
        shared.subscribers = subscribers;
        let is_gone = |trial: &mut Trial| self.clients.iter().all(|c| c.number != trial.client);
        if shared.trial.take_if(is_gone).is_some() {
            shared.has_orders = true;
        }
        if std::mem::take(&mut shared.has_orders) {
            let _ = self.wake_daemon.try_send(());
        }
    }
}

impl Client {
    /// Do what can be done without waiting. An error ends the connection.
    fn serve(&mut self, shared: &Mutex<Shared>) -> std::io::Result<()> {
        self.flush()?;
        // Not before the requests at hand are answered: they must not pile up,
        // nor get lost when no more follow.
        if self.output.is_empty() && !self.input.contains(&b'\n') {
            self.receive()?;
        }
        while self.output.is_empty() {
            let Some(end) = self.input.iter().position(|&byte| byte == b'\n') else {
                break;
            };
            if lock(shared).switches != self.switches {
                // The user changed since this round began.
                return Err(ErrorKind::ConnectionAborted.into());
            }
            let request: Vec<u8> = self.input.drain(..=end).collect();
            if let Some(answer) = self.answer(&request, shared) {
                self.send(&answer)?;
            }
        }
        if self.output.is_empty() {
            self.finish_question()?;
        }
        if self.output.is_empty() && self.subscribed {
            let state = {
                let shared = lock(shared);
                // The user may have changed since this round began.
                let is_news = shared.subscribers > 0
                    && shared.switches == self.switches
                    && shared.revision != self.revision;
                self.revision = if is_news {
                    shared.revision
                } else {
                    self.revision
                };
                shared.state.clone().filter(|_| is_news)
            };
            if let Some(state) = state {
                self.send(&json!({ "event": "state", "data": state }))?;
            }
        }
        Ok(())
    }

    /// Tell the app what the user decided, once they have.
    fn finish_question(&mut self) -> std::io::Result<()> {
        let Some(question) = &mut self.question else {
            return Ok(());
        };
        let Some(answer) = question.answer() else {
            return Ok(());
        };
        let id = question.id.take();
        self.question = None;
        self.is_allowed = answer.is_ok();
        self.send(&match answer {
            Ok(()) => json!({ "id": id, "result": {} }),
            Err(message) => error(id, "not_allowed", message),
        })
    }

    fn send_live(&mut self, news: &Value, shared: &Mutex<Shared>) -> std::io::Result<()> {
        // The user may have changed since this round began.
        if lock(shared).switches != self.switches {
            return Err(ErrorKind::ConnectionAborted.into());
        }
        self.send(&json!({ "event": "live", "data": news }))
    }

    fn receive(&mut self) -> std::io::Result<()> {
        let mut buffer = [0; 16 * 1024];
        loop {
            match self.stream.read(&mut buffer) {
                Ok(0) => return Err(ErrorKind::UnexpectedEof.into()),
                Ok(n) => self.input.extend_from_slice(&buffer[..n]),
                Err(e) if e.kind() == ErrorKind::WouldBlock => return Ok(()),
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(e) => return Err(e),
            }
            let end = self.input.iter().position(|&byte| byte == b'\n');
            if end.unwrap_or(self.input.len()) > MAX_REQUEST {
                return Err(ErrorKind::InvalidData.into());
            }
            if end.is_some() {
                return Ok(());
            }
        }
    }

    fn send(&mut self, message: &Value) -> std::io::Result<()> {
        self.output = line(message);
        self.progress = Instant::now();
        self.flush()
    }

    fn flush(&mut self) -> std::io::Result<()> {
        while !self.output.is_empty() {
            match self.stream.write(&self.output) {
                Ok(n) => {
                    self.output.drain(..n);
                    self.progress = Instant::now();
                }
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(e) if e.kind() != ErrorKind::WouldBlock => return Err(e),
                Err(_) if self.progress.elapsed() > WRITE_LIMIT => {
                    return Err(ErrorKind::TimedOut.into())
                }
                Err(_) => return Ok(()),
            }
        }
        Ok(())
    }

    /// `None` when the user has to decide first.
    fn answer(&mut self, request: &[u8], shared: &Mutex<Shared>) -> Option<Value> {
        let mut request: Map<String, Value> = match serde_json::from_slice(request) {
            Ok(request) => request,
            Err(e) => return Some(error(Value::Null, "bad_request", &e.to_string())),
        };
        let id = request.remove("id").unwrap_or_default();
        if request.get("method").and_then(Value::as_str) == Some("allow") {
            return self.ask_user(id, shared);
        }
        Some(self.answer_now(id, &request, shared))
    }

    fn ask_user(&mut self, id: Value, shared: &Mutex<Shared>) -> Option<Value> {
        if self.is_allowed {
            return Some(json!({ "id": id, "result": {} }));
        }
        if self.question.is_some() {
            return Some(error(id, "refused", "the user is being asked already"));
        }
        let now = Instant::now();
        let last = lock(shared).last_question;
        if last.is_some_and(|last| now < last + ASK_INTERVAL) {
            return Some(error(id, "refused", "too soon after the last question"));
        }
        lock(shared).last_question = Some(now);
        match (self.ask)(&self.peer) {
            Ok(dialog) => {
                self.question = Some(Question { id, dialog });
                None
            }
            Err(e) => {
                log::debug!("control: cannot ask the user with pkcheck (polkit): {e}");
                Some(error(id, "not_allowed", "polkit could not ask the user"))
            }
        }
    }

    fn answer_now(
        &mut self,
        id: Value,
        request: &Map<String, Value>,
        shared: &Mutex<Shared>,
    ) -> Value {
        let Some(method) = request.get("method").and_then(Value::as_str) else {
            return error(id, "bad_request", "no method");
        };
        let params = request.get("params").cloned().unwrap_or_default();
        let result = match method {
            "hello" => json!({ "protocol": PROTOCOL, "driver": env!("CARGO_PKG_VERSION") }),
            "schema" => schema::to_json().clone(),
            "check" => {
                let Some(text) = params.get("text").and_then(Value::as_str) else {
                    return error(id, "bad_request", "check needs params.text");
                };
                let system = lock(shared).system.clone();
                json!({ "problems": schema::check(text, system.as_ref()) })
            }
            "subscribe" => {
                self.subscribed = true;
                json!({})
            }
            "watch" | "buzz" | "try" if !self.is_allowed => {
                return error(id, "not_allowed", "ask the user first, with `allow`");
            }
            "watch" => match params.get("on").map_or(Some(true), Value::as_bool) {
                Some(on) => {
                    self.pads = on.then(|| self.pads.take().unwrap_or_default());
                    json!({})
                }
                None => return error(id, "bad_request", "want on: true or false"),
            },
            "buzz" => {
                let node = params.get("node").and_then(Value::as_str);
                let kind = params
                    .get("kind")
                    .and_then(|kind| Buzz::deserialize(kind).ok());
                let (Some(node), Some(kind)) = (node, kind) else {
                    return error(
                        id,
                        "bad_request",
                        "want node and kind: click, force or release",
                    );
                };
                let mut shared = lock(shared);
                // The user may have changed since this round began.
                if shared.switches != self.switches {
                    return error(id, "refused", "not active any more");
                }
                if shared
                    .last_buzz
                    .is_some_and(|last| last.elapsed() < BUZZ_INTERVAL)
                {
                    return error(id, "refused", "too soon after the last one");
                }
                shared.last_buzz = Some(Instant::now());
                shared.buzz = Some((node.to_string(), kind));
                shared.has_orders = true;
                json!({})
            }
            "try" if !lock(shared).takes_user_files => {
                return error(id, "refused", "-c or LTD_CONFIG turns user settings off");
            }
            "try" => match self.start_trial(&params, shared) {
                Ok(problems) => json!({ "problems": problems }),
                Err(message) => return error(id, "bad_request", message),
            },
            _ => return error(id, "unknown_method", "no such method"),
        };
        json!({ "id": id, "result": result })
    }

    /// `text: null` ends the one under way, whoever started it. The last one
    /// wins.
    fn start_trial(
        &self,
        params: &Value,
        shared: &Mutex<Shared>,
    ) -> std::result::Result<Vec<schema::Problem>, &'static str> {
        let text = match params.get("text") {
            Some(Value::Null) => None,
            Some(Value::String(text)) => Some(text),
            _ => return Err("want text, or null to end it"),
        };
        let mut trial = None;
        if let Some(text) = text {
            let seconds = params.get("seconds").and_then(Value::as_u64);
            let seconds = seconds.filter(|seconds| (1..=MAX_TRIAL_SECONDS).contains(seconds));
            let seconds = seconds.ok_or("want seconds from 1 to 60")?;
            let system = lock(shared).system.clone();
            let problems = schema::check(text, system.as_ref());
            if !problems.is_empty() {
                return Ok(problems);
            }
            let (settings, _) = crate::reload::parse_user_layer(text, system.as_ref())
                .map_err(|_| "the system file changed, ask again")?;
            trial = Some(Trial {
                settings: Arc::new(settings),
                until: Instant::now() + Duration::from_secs(seconds),
                client: self.number,
            });
        }
        let mut shared = lock(shared);
        // The user may have changed since this round began.
        if shared.switches == self.switches {
            shared.trial = trial;
            shared.has_orders = true;
        }
        Ok(Vec::new())
    }
}

fn error(id: Value, code: &str, message: &str) -> Value {
    json!({ "id": id, "error": { "code": code, "message": message } })
}

/// One line: JSON text escapes line breaks.
fn line(message: &Value) -> Vec<u8> {
    let mut line = message.to_string().into_bytes();
    line.push(b'\n');
    line
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};
    use std::sync::mpsc::{sync_channel, Receiver};

    fn own_uid() -> u32 {
        // SAFETY: it takes nothing and cannot fail.
        unsafe { libc::geteuid() }
    }

    struct Fixture {
        control: Control,
        feed: Arc<Feed>,
        woken: Receiver<()>,
        _dir: tempfile::TempDir,
    }

    impl Fixture {
        /// Serving the user who runs the tests.
        fn new() -> Self {
            Self::with(|| false, yes, true)
        }

        fn with(is_locked: fn() -> bool, ask: Ask, takes_user_files: bool) -> Self {
            let dir = tempfile::tempdir().unwrap();
            let path = socket_path(dir.path().join("driver.sock").to_str().unwrap());
            std::fs::write(&path, "left behind").unwrap();
            let (wake, woken) = sync_channel(1);
            let feed = Arc::new(Feed::default());
            let control = Control::start(
                path,
                wake,
                Arc::clone(&feed),
                is_locked,
                ask,
                takes_user_files,
            )
            .unwrap();
            control.set_active(Some(own_uid()), None);
            Self {
                control,
                feed,
                woken,
                _dir: dir,
            }
        }

        fn connect(&self) -> App {
            let stream = UnixStream::connect(&self.control.path).unwrap();
            let limit = Some(Duration::from_secs(5));
            stream.set_read_timeout(limit).unwrap();
            stream.set_write_timeout(limit).unwrap();
            App(BufReader::new(stream))
        }

        fn forget_last_question(&self) {
            lock(&self.control.shared).last_question = None;
        }

        /// An app the user has allowed to see touches and try settings.
        fn connect_allowed(&self) -> App {
            let mut app = self.connect();
            self.forget_last_question();
            assert_eq!(app.ask(r#"{"method":"allow"}"#)["result"], json!({}));
            app
        }
    }

    fn dialog(script: &str) -> std::io::Result<std::process::Child> {
        std::process::Command::new("sh")
            .args(["-c", script])
            .spawn()
    }

    fn yes(_: &Peer) -> std::io::Result<std::process::Child> {
        dialog("exit 0")
    }

    struct App(BufReader<UnixStream>);

    impl App {
        fn send(&mut self, text: &str) {
            // The other end may refuse to read it all.
            let _ = self.0.get_mut().write_all(text.as_bytes());
        }

        /// `None` = disconnected.
        fn read(&mut self) -> Option<Value> {
            let mut line = String::new();
            match self.0.read_line(&mut line) {
                Ok(0) => None,
                Ok(_) => Some(serde_json::from_str(&line).unwrap()),
                Err(e) if e.kind() == ErrorKind::ConnectionReset => None,
                Err(e) => panic!("{e}"),
            }
        }

        fn ask(&mut self, text: &str) -> Value {
            self.send(&format!("{text}\n"));
            self.read().expect("an answer")
        }
    }

    #[test]
    fn answers_requests_and_survives_nonsense() {
        let fx = Fixture::new();
        let mut app = fx.connect();
        assert_eq!(
            app.ask(r#"{"id":7,"method":"hello","params":{"new":1},"other":2}"#),
            json!({ "id": 7, "result": { "protocol": 1, "driver": env!("CARGO_PKG_VERSION") } })
        );
        for (request, code) in [
            ("nonsense", "bad_request"),
            ("", "bad_request"),
            ("[]", "bad_request"),
            (r#"[7,"hello"]"#, "bad_request"),
            (r#"{"id":1}"#, "bad_request"),
            (r#"{"id":1,"method":5}"#, "bad_request"),
            (r#"{"id":1,"method":"press"}"#, "unknown_method"),
            (r#"{"id":1,"method":"check"}"#, "bad_request"),
            (r#"{"id":1,"method":"check","params":[]}"#, "bad_request"),
            (&"[".repeat(5000), "bad_request"),
        ] {
            assert_eq!(app.ask(request)["error"]["code"], code, "{request}");
        }
        // Two in one packet, one in two.
        app.send("{\"id\":1,\"method\":\"hello\"}\n{\"id\":2,\"method\":\"schema\"}\n{\"id\":3,");
        assert_eq!(app.read().unwrap()["id"], 1);
        assert!(app.read().unwrap()["result"]["settings"].is_array());
        assert_eq!(app.ask("\"method\":\"hello\"}")["id"], 3);
    }

    #[test]
    fn check_uses_the_system_file() {
        let fx = Fixture::new();
        let request = json!({ "id": 1, "method": "check", "params": {
            "text": "schema_version = 1\n[touchpad]\npress_pressure = 60",
        }});
        let mut app = fx.connect();
        let problems = |app: &mut App| {
            let answer = app.ask(&request.to_string());
            answer["result"]["problems"].as_array().unwrap().len()
        };
        assert_eq!(problems(&mut app), 1);
        let system = "schema_version = 1\n[touchpad]\npress_pressure = 50\nrelease_pressure = 40";
        let system: Table = toml::from_str(system).unwrap();
        fx.control.set_active(Some(own_uid()), Some(&system));
        assert_eq!(problems(&mut app), 0);
    }

    #[test]
    fn subscribers_get_the_state_and_then_every_change() {
        let fx = Fixture::new();
        fx.control.publish(json!("outdated"));
        let mut first = fx.connect();
        assert!(!fx.control.has_subscribers());
        assert_eq!(
            first.ask(r#"{"id":1,"method":"subscribe"}"#)["result"],
            json!({})
        );
        let limit = Duration::from_secs(5);
        fx.woken.recv_timeout(limit).expect("the daemon is asked");
        assert!(fx.control.has_subscribers());
        let state = |data: &str| Some(json!({ "event": "state", "data": data }));
        fx.control.publish(json!("a"));
        assert_eq!(first.read(), state("a"));
        let mut second = fx.connect();
        second.ask(r#"{"id":1,"method":"subscribe"}"#);
        assert_eq!(second.read(), state("a"), "at once");
        fx.control.publish(json!("a"));
        fx.control.publish(json!("b"));
        assert_eq!(first.read(), state("b"), "a repeat is not news");
        assert_eq!(second.read(), state("b"));
        drop((first, second));
        let start = Instant::now();
        while fx.control.has_subscribers() {
            assert!(start.elapsed() < limit);
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    #[test]
    fn only_the_active_user_is_served() {
        let fx = Fixture::new();
        let mut app = fx.connect();
        app.ask(r#"{"id":1,"method":"subscribe"}"#);
        fx.control.set_active(Some(u32::MAX - 7), None);
        assert_eq!(app.read(), None, "disconnected by the switch");
        // Not even one still waiting to be sent.
        assert!(lock(&fx.control.shared).state.is_none());
        let mut late = fx.connect();
        assert_eq!(late.read().unwrap()["error"]["code"], "refused");
        assert_eq!(late.read(), None);
        fx.control.set_active(None, None);
        assert_eq!(fx.connect().read().unwrap()["error"]["code"], "refused");
    }

    #[test]
    fn a_bad_client_is_cut_off_and_the_others_do_not_notice() {
        let fx = Fixture::new();
        let mut good = fx.connect();
        let mut endless = fx.connect();
        endless.send(&"x".repeat(2 * MAX_REQUEST));
        assert_eq!(endless.read(), None);
        let mut long = fx.connect();
        long.send(&format!("{}\n", " ".repeat(MAX_REQUEST + 1)));
        assert_eq!(long.read(), None);
        // Asks a lot and never reads the answers.
        let deaf = fx.connect();
        let limit = Some(Duration::from_millis(200));
        deaf.0.get_ref().set_write_timeout(limit).unwrap();
        let ask = "{\"method\":\"schema\"}\n".repeat(1000);
        while (&mut deaf.0.get_ref()).write_all(ask.as_bytes()).is_ok() {}
        assert_eq!(good.ask(r#"{"id":1,"method":"hello"}"#)["id"], 1);

        let mut more: Vec<_> = (2..MAX_CONNECTIONS).map(|_| fx.connect()).collect();
        for app in &mut more {
            app.ask(r#"{"method":"hello"}"#);
        }
        assert_eq!(
            fx.connect().read().unwrap()["error"]["message"],
            "too many connections"
        );
        let path = fx.control.path.clone();
        drop(fx);
        assert_eq!(good.read(), None);
        assert!(!path.exists());
    }

    fn client() -> (Client, UnixStream) {
        let (stream, other) = UnixStream::pair().unwrap();
        stream.set_nonblocking(true).unwrap();
        let client = Client {
            number: 1,
            stream,
            peer: Peer::of(&other).unwrap(),
            switches: 1,
            ask: yes,
            question: None,
            is_allowed: false,
            input: Vec::new(),
            output: Vec::new(),
            progress: Instant::now(),
            subscribed: false,
            pads: None,
            revision: 0,
        };
        (client, other)
    }

    fn wait_until(mut done: impl FnMut() -> bool) {
        let start = Instant::now();
        while !done() {
            assert!(start.elapsed() < Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn pressed(level: &'static str) -> live::Sample {
        live::Sample {
            node: "hidraw4".into(),
            touches: None,
            pressed: Some(level),
            fired: Vec::new(),
        }
    }

    #[test]
    fn touches_go_only_to_who_watches() {
        let fx = Fixture::new();
        let (mut app, mut other) = (fx.connect_allowed(), fx.connect_allowed());
        assert_eq!(app.ask(r#"{"method":"watch"}"#)["result"], json!({}));
        wait_until(|| fx.feed.is_watched());
        fx.feed.report(pressed("click"));
        let event = app.read().unwrap();
        assert_eq!(event["event"], "live");
        assert_eq!(event["data"]["hidraw4"]["pressed"], "click");
        assert_eq!(other.ask(r#"{"id":2,"method":"hello"}"#)["id"], 2);
        // One that does not read holds up nobody else.
        other.ask(r#"{"method":"watch"}"#);
        other.send(&"{\"method\":\"schema\"}\n".repeat(100));
        fx.feed.report(pressed("force"));
        assert_eq!(app.read().unwrap()["data"]["hidraw4"]["pressed"], "force");
        drop(other);
        // Not reported any more, but the last press is over for the app.
        app.send("{\"id\":3,\"method\":\"watch\",\"params\":{\"on\":false}}\n");
        assert_eq!(app.read().unwrap()["id"], 3);
        wait_until(|| !fx.feed.is_watched());
        app.ask(r#"{"method":"watch"}"#);
        wait_until(|| fx.feed.is_watched());
        drop(app);
        wait_until(|| !fx.feed.is_watched());
    }

    #[test]
    fn a_user_who_is_back_must_connect_and_be_asked_again() {
        let fx = Fixture::new();
        let mut app = fx.connect_allowed();
        app.ask(r#"{"method":"watch"}"#);
        wait_until(|| fx.feed.is_watched());
        // Faster than the socket thread may notice.
        fx.control.set_active(Some(own_uid() + 1), None);
        fx.feed.report(pressed("click"));
        fx.control.set_active(Some(own_uid()), None);
        assert_eq!(app.read(), None);
        assert_eq!(
            fx.connect().ask(r#"{"method":"watch"}"#)["error"]["code"],
            "not_allowed"
        );
    }

    #[test]
    fn a_feedback_waits_for_the_settings_it_is_meant_for() {
        let fx = Fixture::new();
        let mut app = fx.connect_allowed();
        let old = fx.control.trial();
        app.ask(r#"{"method":"try","params":{"text":"schema_version = 1","seconds":5}}"#);
        app.ask(r#"{"method":"buzz","params":{"node":"hidraw4","kind":"click"}}"#);
        assert_eq!(fx.control.take_buzz(old.as_ref()), None);
        let new = fx.control.trial();
        assert!(fx.control.take_buzz(new.as_ref()).is_some());
    }

    #[test]
    fn a_locked_screen_shows_no_touches() {
        let fx = Fixture::with(|| true, yes, true);
        let mut app = fx.connect_allowed();
        app.ask(r#"{"method":"watch"}"#);
        fx.feed.report(pressed("click"));
        std::thread::sleep(Duration::from_millis(50));
        assert!(!fx.feed.is_watched());
        assert_eq!(app.ask(r#"{"id":1,"method":"hello"}"#)["id"], 1);
    }

    #[test]
    fn feedback_is_limited() {
        let fx = Fixture::new();
        let mut app = fx.connect_allowed();
        let ask = r#"{"method":"buzz","params":{"node":"hidraw4","kind":"force"}}"#;
        assert_eq!(app.ask(ask)["result"], json!({}));
        fx.woken.recv_timeout(Duration::from_secs(5)).unwrap();
        let buzz = Some(("hidraw4".to_string(), Buzz::Force));
        assert_eq!(fx.control.take_buzz(None), buzz);
        assert_eq!(fx.control.take_buzz(None), None);
        assert_eq!(app.ask(ask)["error"]["code"], "refused");
        let wrong = r#"{"method":"buzz","params":{"node":"hidraw4","kind":"loud"}}"#;
        assert_eq!(app.ask(wrong)["error"]["code"], "bad_request");
    }

    #[test]
    fn a_trial_ends_with_time_connection_user_or_request() {
        let fx = Fixture::new();
        let speed = |fx: &Fixture| {
            let (_, settings) = fx.control.trial()?;
            settings["pointer"]["speed"].as_integer()
        };
        let start = |app: &mut App, speed: u32, seconds: u32| {
            let text = format!("schema_version = 1\npointer.speed = {speed}");
            let params = json!({ "text": text, "seconds": seconds });
            app.ask(&json!({ "method": "try", "params": params }).to_string())
        };
        let end = r#"{"method":"try","params":{"text":null}}"#;
        let (mut first, mut second) = (fx.connect_allowed(), fx.connect_allowed());
        for (speed, seconds) in [(50, 0), (50, 61)] {
            assert_eq!(
                start(&mut first, speed, seconds)["error"]["code"],
                "bad_request"
            );
        }
        let problems = start(&mut first, 0, 5);
        assert_eq!(problems["result"]["problems"][0]["key"], "pointer.speed");
        assert_eq!(speed(&fx), None);

        assert_eq!(start(&mut first, 50, 60)["result"]["problems"], json!([]));
        fx.woken.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(speed(&fx), Some(50));
        start(&mut second, 60, 60);
        drop(first);
        std::thread::sleep(Duration::from_millis(50));
        assert_eq!(speed(&fx), Some(60), "the last one wins");
        second.ask(end);
        assert_eq!(speed(&fx), None);

        start(&mut second, 70, 60);
        assert_eq!(speed(&fx), Some(70));
        drop(second);
        wait_until(|| speed(&fx).is_none());

        let mut third = fx.connect_allowed();
        start(&mut third, 80, 1);
        assert_eq!(speed(&fx), Some(80));
        let started = Instant::now();
        wait_until(|| speed(&fx).is_none());
        assert!(started.elapsed() > Duration::from_millis(800));

        let pinned = Fixture::with(|| false, yes, false);
        let answer = start(&mut pinned.connect_allowed(), 50, 5);
        assert_eq!(answer["error"]["code"], "refused");

        start(&mut third, 90, 60);
        fx.control.set_active(Some(u32::MAX - 7), None);
        assert_eq!(speed(&fx), None);
    }

    #[test]
    fn the_state_goes_only_to_the_user_it_is_about() {
        let (mut client, other) = client();
        client.subscribed = true;
        let shared = Mutex::new(Shared {
            switches: client.switches + 1,
            subscribers: 1,
            state: Some(json!("of user 6")),
            revision: 1,
            ..Shared::default()
        });
        client.serve(&shared).unwrap();
        other.set_nonblocking(true).unwrap();
        let nothing = (&other).read(&mut [0; 64]).unwrap_err();
        assert_eq!(nothing.kind(), ErrorKind::WouldBlock);
        lock(&shared).switches = client.switches;
        client.serve(&shared).unwrap();
        assert!((&other).read(&mut [0; 64]).unwrap() > 0);
    }

    #[test]
    fn requests_sent_at_once_are_all_answered_and_do_not_pile_up() {
        const REQUESTS: usize = 1500;
        let (mut client, other) = client();
        let shared = Mutex::new(Shared {
            switches: client.switches,
            ..Shared::default()
        });
        let sender = other.try_clone().unwrap();
        let sending = std::thread::spawn(move || {
            let requests = "{\"method\":\"schema\"}\n".repeat(REQUESTS);
            (&sender).write_all(requests.as_bytes()).unwrap();
            sender.shutdown(std::net::Shutdown::Write).unwrap();
        });
        let reading = std::thread::spawn(move || BufReader::new(other).lines().count());
        while client.serve(&shared).is_ok() {
            assert!(client.input.len() <= 16 * 1024);
            std::thread::yield_now();
        }
        drop(client);
        sending.join().unwrap();
        assert_eq!(reading.join().unwrap(), REQUESTS);
    }

    #[test]
    fn touches_and_trials_need_the_users_permission() {
        const LIVE: [&str; 3] = [
            r#"{"method":"watch"}"#,
            r#"{"method":"buzz","params":{"node":"hidraw4","kind":"click"}}"#,
            r#"{"method":"try","params":{"text":"schema_version = 1","seconds":5}}"#,
        ];
        let is_refused = |app: &mut App| {
            LIVE.iter()
                .all(|request| app.ask(request)["error"]["code"] == "not_allowed")
        };
        let allow = r#"{"id":7,"method":"allow"}"#;

        let no = Fixture::with(|| false, |_| dialog("exit 1"), true);
        let mut app = no.connect();
        assert!(is_refused(&mut app));
        let answer = app.ask(allow);
        assert_eq!(
            (&answer["id"], &answer["error"]["code"]),
            (&json!(7), &json!("not_allowed"))
        );
        assert!(is_refused(&mut app));
        // Nobody can flood the user or the daemon with questions.
        for app in [&mut app, &mut no.connect()] {
            assert_eq!(app.ask(allow)["error"]["code"], "refused");
        }
        assert!(no.control.trial().is_none() && no.control.take_buzz(None).is_none());

        let broken = Fixture::with(|| false, |_| Err(ErrorKind::NotFound.into()), true);
        let mut app = broken.connect();
        assert_eq!(app.ask(allow)["error"]["code"], "not_allowed");
        assert!(is_refused(&mut app));

        // Only the app the user allowed, and only on that connection.
        let fx = Fixture::new();
        let mut allowed = fx.connect_allowed();
        assert!(LIVE
            .iter()
            .all(|request| allowed.ask(request)["error"].is_null()));
        assert!(is_refused(&mut fx.connect()));
    }

    #[test]
    fn a_dialog_holds_up_nobody_and_closes_with_its_app() {
        use std::sync::atomic::{AtomicU32, Ordering};
        static DIALOG: AtomicU32 = AtomicU32::new(0);
        fn slow(_: &Peer) -> std::io::Result<std::process::Child> {
            let child = std::process::Command::new("sleep").arg("60").spawn()?;
            DIALOG.store(child.id(), Ordering::SeqCst);
            Ok(child)
        }
        let is_open = || {
            let id = DIALOG.load(Ordering::SeqCst);
            id != 0 && Path::new(&format!("/proc/{id}")).exists()
        };
        let fx = Fixture::with(|| false, slow, true);
        let mut app = fx.connect();
        app.send("{\"id\":1,\"method\":\"allow\"}\n");
        assert_eq!(app.ask(r#"{"method":"hello"}"#)["result"]["protocol"], 1);
        assert_eq!(app.ask(r#"{"method":"allow"}"#)["error"]["code"], "refused");
        assert_eq!(
            app.ask(r#"{"method":"watch"}"#)["error"]["code"],
            "not_allowed"
        );
        assert!(is_open());
        drop(app);
        wait_until(|| !is_open());

        // Also when the user changes.
        let mut app = fx.connect();
        fx.forget_last_question();
        app.send("{\"method\":\"allow\"}\n");
        wait_until(is_open);
        fx.control.set_active(Some(own_uid() + 1), None);
        assert_eq!(app.read(), None);
        wait_until(|| !is_open());
    }

    #[test]
    fn a_request_the_previous_user_sent_gets_no_answer() {
        let (mut client, mut other) = client();
        other.write_all(b"{\"method\":\"schema\"}\n").unwrap();
        let shared = Mutex::new(Shared {
            switches: client.switches + 1,
            ..Shared::default()
        });
        let error = client.serve(&shared).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::ConnectionAborted);
        assert!(client.output.is_empty());
    }

    #[test]
    fn only_the_default_lock_uses_the_public_path() {
        let public = socket_path(DRIVER_SOCK);
        assert_eq!(public, Path::new("/run/linux-trackpad-driver/control.sock"));
        let beside = socket_path("/run/linux-trackpad-driver/test.sock");
        assert_ne!(beside, public);
    }

    #[test]
    fn output_nobody_takes_times_out() {
        let (mut client, other) = client();
        let long = json!("x".repeat(4 * 1024 * 1024));
        client.send(&long).unwrap();
        client.flush().unwrap();
        client.progress = Instant::now().checked_sub(2 * WRITE_LIMIT).unwrap();
        assert_eq!(client.flush().unwrap_err().kind(), ErrorKind::TimedOut);
        drop(other);
    }
}
