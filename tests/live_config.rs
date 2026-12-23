//! Saved config changes reach a running daemon, through the real binary.
//!
//! Hermetic like `tests/activation.rs`: private socket, empty sysfs root (no
//! device is ever found or opened) and an explicit file, so neither host
//! hardware nor the user's own config is involved. `enhanced_clicks` stays on
//! throughout: turning it on would look at the host's trackpad.

use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// A daemon in a private directory, and its log so far.
struct Daemon {
    dir: tempfile::TempDir,
    child: Child,
    lines: mpsc::Receiver<String>,
    log: Vec<String>,
}

impl Daemon {
    /// Run with `config` selected by `-c`, or by `$LTD_CONFIG` if `env`.
    fn start(config: &str, env: bool) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let sysfs = dir.path().join("sys/class/hidraw");
        std::fs::create_dir_all(&sysfs).unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(&path, config).unwrap();
        let mut command = Command::new(env!("CARGO_BIN_EXE_ltd"));
        command.arg("run").env_remove("LTD_CONFIG");
        if env {
            command.env("LTD_CONFIG", &path);
        } else {
            command.arg("-c").arg(&path);
        }
        let mut child = command
            .env("LTD_SOCKET", dir.path().join("driver.sock"))
            .env("LTD_HIDRAW_SYSFS", &sysfs)
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let (sender, lines) = mpsc::channel();
        let stderr = BufReader::new(child.stderr.take().unwrap());
        std::thread::spawn(move || {
            for line in stderr.lines().map_while(Result::ok) {
                let _ = sender.send(line);
            }
        });
        Self {
            dir,
            child,
            lines,
            log: Vec::new(),
        }
    }

    /// Save by rename, as many editors do.
    fn save(&self, body: &str) {
        let new = self.dir.path().join("new");
        std::fs::write(&new, format!("schema_version = 1\n{body}\n")).unwrap();
        std::fs::rename(&new, self.dir.path().join("config.toml")).unwrap();
    }

    fn wait_for(&mut self, text: &str) {
        loop {
            let Ok(line) = self.lines.recv_timeout(Duration::from_secs(10)) else {
                panic!("no {text:?} in {:#?}", self.log);
            };
            let found = line.contains(text);
            self.log.push(line);
            if found {
                return;
            }
        }
    }

    /// Ask it to stop and return the rest of its log.
    fn stop(mut self) -> Vec<String> {
        assert_eq!(
            unsafe { libc::kill(self.child.id() as libc::pid_t, libc::SIGTERM) },
            0
        );
        assert!(self.child.wait().unwrap().success());
        self.lines.iter().collect()
    }
}

#[test]
fn saved_changes_apply_to_a_running_daemon() {
    let mut daemon = Daemon::start("schema_version = 1\n", false);
    daemon.wait_for("user files are not used");
    let saved = Instant::now();
    daemon.save("[pointer]\nspeed = 150");
    daemon.wait_for("config: applied");
    eprintln!("applied after {:?}", saved.elapsed());
    daemon.save("[pointer]\nspeed = 0");
    daemon.wait_for("not applied, keeping the settings in use");
    daemon.save("[pointer]\nspeed = 50");
    daemon.wait_for("config: applied");
    // The log level is live too: `error` silences the shutdown lines.
    daemon.save("log_level = \"error\"");
    std::thread::sleep(Duration::from_millis(1000));
    let rest = daemon.stop();
    assert!(
        !rest.iter().any(|line| line.contains("shutdown requested")),
        "level not lowered live: {rest:#?}"
    );
}

#[test]
fn a_broken_file_at_startup_can_be_fixed_without_a_restart() {
    let mut daemon = Daemon::start("schema_version = 1\n[pointer]\nspeed =", true);
    daemon.wait_for("stays native until this file is fixed");
    daemon.save("enhanced_clicks = false\n[pointer]\nspeed = 150");
    daemon.wait_for("config: applied");
    daemon.stop();
}
