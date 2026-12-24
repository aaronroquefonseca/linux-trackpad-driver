//! Asks the user, with polkit's dialog, whether an app may see their touches
//! and try settings.

use std::os::fd::AsRawFd;
use std::os::unix::net::UnixStream;
use std::process::{Child, Command, Stdio};

use serde_json::Value;

const ACTION: &str = "io.github.aaronroquefonseca.linux-trackpad-driver.live";

/// The process that opened a connection.
#[derive(Debug, Clone, Copy)]
pub struct Peer {
    pub uid: u32,
    pid: i32,
    /// In clock ticks since boot: tells it from a later process with its pid.
    started: Option<u64>,
}

impl Peer {
    pub fn of(stream: &UnixStream) -> Option<Self> {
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
        (status == 0).then(|| Self {
            uid: peer.uid,
            pid: peer.pid,
            started: std::fs::read_to_string(format!("/proc/{}/stat", peer.pid))
                .ok()
                .and_then(|stat| start_time(&stat)),
        })
    }

    /// Its program's path, for the dialog. Harder to fake than a process' name,
    /// but not proof: it may have passed the connection on and become another
    /// program since.
    fn program(&self) -> String {
        let path = std::fs::read_link(format!("/proc/{}/exe", self.pid)).ok();
        let path = path.as_deref().and_then(|path| path.to_str());
        path.filter(|path| is_plain(path))
            .unwrap_or("An unknown program")
            .into()
    }
}

/// Short, and without anything that could rearrange the dialog's text.
fn is_plain(path: &str) -> bool {
    let is_plain = |c: char| c.is_ascii_alphanumeric() || "/._-+".contains(c);
    path.len() <= 100 && path.chars().all(is_plain)
}

/// Field 22 of `/proc/<pid>/stat`. The second one is the process' name, which
/// may hold spaces and brackets.
fn start_time(stat: &str) -> Option<u64> {
    let (_, rest) = stat.rsplit_once(')')?;
    rest.split_ascii_whitespace().nth(19)?.parse().ok()
}

/// Open the dialog. The process ends with the user's answer.
pub fn ask(peer: &Peer) -> std::io::Result<Child> {
    let started = peer.started.ok_or(std::io::ErrorKind::NotFound)?;
    let process = format!("{},{started},{}", peer.pid, peer.uid);
    Command::new("pkcheck")
        .args(["--action-id", ACTION, "--process", &process])
        .args(["--detail", "program", &peer.program()])
        .arg("--allow-user-interaction")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
}

/// A dialog that is open for a client.
pub struct Question {
    /// Of the request it answers.
    pub id: Value,
    pub dialog: Child,
}

impl Question {
    /// `None` until the user has decided.
    pub fn answer(&mut self) -> Option<Result<(), &'static str>> {
        match self.dialog.try_wait() {
            Ok(None) => None,
            Ok(Some(status)) => Some(match status.code() {
                Some(0) => Ok(()),
                // pkcheck(1)
                Some(1 | 3) => Err("it was not allowed"),
                Some(2) => Err("no polkit agent is running that could ask the user"),
                _ => Err("polkit could not ask the user"),
            }),
            Err(_) => Some(Err("polkit could not ask the user")),
        }
    }
}

impl Drop for Question {
    /// Nobody waits for the answer: close the dialog.
    fn drop(&mut self) {
        let _ = self.dialog.kill();
        let _ = self.dialog.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_process_name_or_path_cannot_confuse_the_question() {
        let stat = "7 (a) 1 2 (b) S 1 7 7 0 -1 4194304 1 2 3 4 5 6 7 8 20 0 1 0 98765 9 9";
        assert_eq!(start_time(stat), Some(98765));
        assert_eq!(start_time("7 (a"), None);

        let (one, _other) = UnixStream::pair().unwrap();
        let peer = Peer::of(&one).unwrap();
        assert_eq!(peer.pid, std::process::id() as i32);
        assert!(peer.started.is_some());
        let own = std::env::current_exe().unwrap();
        assert!([own.to_str().unwrap(), "An unknown program"].contains(&peer.program().as_str()));

        assert!(is_plain("/usr/bin/python3.14"));
        for path in ["/a b", "/a\nb", "/$(x)", "/\u{202e}a", &"/a".repeat(51)] {
            assert!(!is_plain(path), "{path:?}");
        }
    }

    #[test]
    fn only_a_clear_yes_allows() {
        let answer = |script: &str| {
            let dialog = Command::new("sh").args(["-c", script]).spawn().unwrap();
            let mut question = Question {
                id: Value::Null,
                dialog,
            };
            loop {
                if let Some(answer) = question.answer() {
                    return answer.is_ok();
                }
                std::thread::yield_now();
            }
        };
        assert!(answer("exit 0"));
        for script in ["exit 1", "exit 2", "exit 3", "exit 127", "kill -9 $$"] {
            assert!(!answer(script), "{script}");
        }
    }
}
