//! Control socket: lets a settings app of the active user see the trackpads,
//! the settings and their limits. Read-only. `docs/CONTROL.md` has the format.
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
use serde_json::{json, Map, Value};
use toml::Table;

use crate::lock::DRIVER_SOCK;
use crate::schema;

pub mod state;

/// Raised when an existing message changes its meaning. New fields and new
/// methods do not raise it.
const PROTOCOL: u32 = 1;
const MAX_CONNECTIONS: usize = 4;
/// A config file of the maximum size, with room for JSON escapes.
const MAX_REQUEST: usize = 256 * 1024;
/// A client that takes none of its output for this long is dropped.
const WRITE_LIMIT: Duration = Duration::from_secs(5);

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
    /// What user files are checked against.
    system: Option<Table>,
    subscribers: usize,
    /// For subscribers, and its number. `None` = not known yet.
    state: Option<Value>,
    revision: u64,
    stop: bool,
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
    pub fn start(path: PathBuf, wake_daemon: SyncSender<()>) -> Result<Self> {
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
        let shared = Arc::new(Mutex::new(Shared::default()));
        let server = Server {
            shared: Arc::clone(&shared),
            listener,
            woken,
            wake_daemon,
            clients: Vec::new(),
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
            // It is about the previous user.
            shared.state = None;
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
    stream: UnixStream,
    uid: u32,
    input: Vec<u8>,
    /// Not sent yet. While there is any, no request is read, so a client
    /// that does not read its answers cannot make them pile up.
    output: Vec<u8>,
    /// When output was last taken, or started waiting.
    progress: Instant,
    subscribed: bool,
    /// The last state this client was sent.
    revision: u64,
}

struct Server {
    shared: Arc<Mutex<Shared>>,
    listener: UnixListener,
    woken: UnixStream,
    wake_daemon: SyncSender<()>,
    clients: Vec<Client>,
}

impl Server {
    fn run(mut self) {
        loop {
            self.wait();
            while matches!((&self.woken).read(&mut [0; 64]), Ok(n) if n > 0) {}
            let active = {
                let shared = lock(&self.shared);
                if shared.stop {
                    return;
                }
                shared.active
            };
            self.clients.retain(|client| Some(client.uid) == active);
            self.accept(active);
            let shared = &self.shared;
            self.clients
                .retain_mut(|client| client.serve(shared).is_ok());
            self.update_subscribers();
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
            let uid = peer_uid(&stream);
            let refusal = if uid.is_none() || uid != active {
                "only the user who is active on seat0 can connect"
            } else if self.clients.len() >= MAX_CONNECTIONS {
                "too many connections"
            } else {
                ""
            };
            let (true, Some(uid)) = (stream.set_nonblocking(true).is_ok(), uid) else {
                continue;
            };
            if !refusal.is_empty() {
                let _ = (&stream).write(&line(&error(Value::Null, "refused", refusal)));
                continue;
            }
            self.clients.push(Client {
                stream,
                uid,
                input: Vec::new(),
                output: Vec::new(),
                progress: Instant::now(),
                subscribed: false,
                revision: 0,
            });
        }
    }

    fn update_subscribers(&self) {
        let subscribers = self.clients.iter().filter(|c| c.subscribed).count();
        let mut shared = lock(&self.shared);
        if shared.subscribers == 0 && subscribers > 0 {
            // Nobody kept it up to date. No client has seen it either.
            shared.state = None;
            let _ = self.wake_daemon.try_send(());
        }
        shared.subscribers = subscribers;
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
            if lock(shared).active != Some(self.uid) {
                // The user changed since this round began.
                return Err(ErrorKind::ConnectionAborted.into());
            }
            let request: Vec<u8> = self.input.drain(..=end).collect();
            let answer = self.answer(&request, shared);
            self.send(&answer)?;
        }
        if self.output.is_empty() && self.subscribed {
            let state = {
                let shared = lock(shared);
                // The user may have changed since this round began.
                let is_news = shared.subscribers > 0
                    && shared.active == Some(self.uid)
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

    fn answer(&mut self, request: &[u8], shared: &Mutex<Shared>) -> Value {
        let mut request: Map<String, Value> = match serde_json::from_slice(request) {
            Ok(request) => request,
            Err(e) => return error(Value::Null, "bad_request", &e.to_string()),
        };
        let id = request.remove("id").unwrap_or_default();
        let Some(method) = request.get("method").and_then(Value::as_str) else {
            return error(id, "bad_request", "no method");
        };
        let result = match method {
            "hello" => json!({ "protocol": PROTOCOL, "driver": env!("CARGO_PKG_VERSION") }),
            "schema" => schema::to_json().clone(),
            "check" => {
                let text = request.get("params").and_then(|params| params.get("text"));
                let Some(text) = text.and_then(Value::as_str) else {
                    return error(id, "bad_request", "check needs params.text");
                };
                let system = lock(shared).system.clone();
                json!({ "problems": schema::check(text, system.as_ref()) })
            }
            "subscribe" => {
                self.subscribed = true;
                json!({})
            }
            _ => return error(id, "unknown_method", "no such method"),
        };
        json!({ "id": id, "result": result })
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

fn peer_uid(stream: &UnixStream) -> Option<u32> {
    let mut peer = libc::ucred {
        pid: 0,
        uid: u32::MAX,
        gid: u32::MAX,
    };
    let mut size = std::mem::size_of_val(&peer) as libc::socklen_t;
    // SAFETY: both pointers are valid for the call, and `size` is the room
    // behind the first one.
    let status = unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            (&raw mut peer).cast(),
            &mut size,
        )
    };
    (status == 0).then_some(peer.uid)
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
        woken: Receiver<()>,
        _dir: tempfile::TempDir,
    }

    impl Fixture {
        /// Serving the user who runs the tests.
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let path = socket_path(dir.path().join("driver.sock").to_str().unwrap());
            std::fs::write(&path, "left behind").unwrap();
            let (wake, woken) = sync_channel(1);
            let control = Control::start(path, wake).unwrap();
            control.set_active(Some(own_uid()), None);
            Self {
                control,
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
            stream,
            uid: 5,
            input: Vec::new(),
            output: Vec::new(),
            progress: Instant::now(),
            subscribed: false,
            revision: 0,
        };
        (client, other)
    }

    #[test]
    fn the_state_goes_only_to_the_user_it_is_about() {
        let (mut client, other) = client();
        client.subscribed = true;
        let shared = Mutex::new(Shared {
            active: Some(6),
            subscribers: 1,
            state: Some(json!("of user 6")),
            revision: 1,
            ..Shared::default()
        });
        client.serve(&shared).unwrap();
        other.set_nonblocking(true).unwrap();
        let nothing = (&other).read(&mut [0; 64]).unwrap_err();
        assert_eq!(nothing.kind(), ErrorKind::WouldBlock);
        lock(&shared).active = Some(client.uid);
        client.serve(&shared).unwrap();
        assert!((&other).read(&mut [0; 64]).unwrap() > 0);
    }

    #[test]
    fn requests_sent_at_once_are_all_answered_and_do_not_pile_up() {
        const REQUESTS: usize = 1500;
        let (mut client, other) = client();
        let shared = Mutex::new(Shared {
            active: Some(client.uid),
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
    fn a_request_the_previous_user_sent_gets_no_answer() {
        let (mut client, mut other) = client();
        other.write_all(b"{\"method\":\"schema\"}\n").unwrap();
        let shared = Mutex::new(Shared {
            active: Some(client.uid + 1),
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
