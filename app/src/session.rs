//! Keeps the driver and the settings file at what the window shows.
//!
//! A change is tried first, so it works at once and the driver can refuse it.
//! When it stays, it is saved, and the trial ends once the driver has read the
//! file. A trial ends by itself, also when this app hangs.

use crate::driver::{Files, Message, Problem};
use crate::file;
use serde_json::{json, Value as Json};
use std::io::{ErrorKind, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// Longer than it takes to save.
const TRY_SECONDS: u64 = 10;
/// Longer than the question whether clicking still works.
const ASK_SECONDS: u64 = 13;
/// The longest there is. The window asks again before it ends.
const BEFORE_SECONDS: u64 = 60;
/// A change is saved when nothing else changes for this long.
pub const QUIET: Duration = Duration::from_millis(400);
/// The driver normally takes a tenth of a second.
pub const CONFIRM: Duration = Duration::from_secs(5);

/// The settings the driver should use, as the text of a settings file.
#[derive(Clone, PartialEq, Debug)]
pub enum Want {
    /// The file as it is.
    File,
    /// To be saved.
    Save(String),
    /// Only for now: the user has to confirm it first.
    Ask(String),
    /// Only for now, to compare with.
    Before(String),
}

#[derive(PartialEq, Debug)]
pub enum News {
    Nothing,
    /// Call `save` after `QUIET`.
    Accepted,
    /// The driver does not take what was wanted last.
    Refused(String),
    /// Something else wrote the file.
    FileChanged,
}

pub struct Session {
    out: UnixStream,
    next: u64,
    pub path: PathBuf,
    /// The settings file as last read or written.
    pub text: String,
    want: Want,
    /// The `try` whose answer matters.
    trial: Option<u64>,
    accepted: Option<Instant>,
    trying: bool,
    /// The save the driver has not read yet.
    saved: Option<(String, Instant)>,
}

impl Session {
    pub fn new(out: UnixStream, path: PathBuf) -> std::io::Result<Self> {
        Ok(Session {
            text: file::load(&path)?,
            out,
            next: 0,
            path,
            want: Want::File,
            trial: None,
            accepted: None,
            trying: false,
            saved: None,
        })
    }

    /// Sends a request and returns its number. A lost connection is noticed
    /// by who reads from it.
    pub fn send(&mut self, method: &str, params: Json) -> u64 {
        self.next += 1;
        let request = json!({ "id": self.next, "method": method, "params": params });
        let line = format!("{request}\n");
        let mut rest = line.as_bytes();
        let start = Instant::now();
        while !rest.is_empty() {
            match self.out.write(rest) {
                Ok(n) => rest = &rest[n..],
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                // The reader makes it non-blocking. The driver takes this much
                // at once unless it hangs.
                Err(e) if e.kind() == ErrorKind::WouldBlock && start.elapsed() < QUIET => {
                    std::thread::sleep(Duration::from_millis(2));
                }
                Err(_) => {
                    let _ = self.out.shutdown(std::net::Shutdown::Both);
                    break;
                }
            }
        }
        self.next
    }

    pub fn want(&mut self, want: Want) {
        if want == self.want {
            return;
        }
        self.want = want;
        self.apply();
    }

    /// Asks again, before a long trial ends.
    pub fn renew(&mut self) {
        if matches!(self.want, Want::Before(_)) {
            self.apply();
        }
    }

    fn apply(&mut self) {
        self.accepted = None;
        let (text, seconds) = match &self.want {
            Want::File => {
                self.trial = None;
                // Until the driver has read the last save, that would show the
                // settings from before it.
                if self.trying && self.saved.is_none() {
                    self.trying = false;
                    self.send("try", json!({ "text": null }));
                }
                return;
            }
            Want::Save(text) => (text, TRY_SECONDS),
            Want::Ask(text) => (text, ASK_SECONDS),
            Want::Before(text) => (text, BEFORE_SECONDS),
        };
        let params = json!({ "text": text, "seconds": seconds });
        self.trying = true;
        self.trial = Some(self.send("try", params));
    }

    pub fn answered(&mut self, answer: &Message) -> News {
        if answer.id.is_none() || answer.id != self.trial {
            return News::Nothing;
        }
        self.trial = None;
        let refused = |why: String| News::Refused(why);
        if let Some(failure) = &answer.error {
            return refused(failure.message.clone());
        }
        let problems: Vec<Problem> =
            serde_json::from_value(answer.result["problems"].clone()).unwrap_or_default();
        if let Some(problem) = problems.first() {
            return refused(describe(problem));
        }
        if !matches!(self.want, Want::Save(_)) {
            return News::Nothing;
        }
        self.accepted = Some(Instant::now());
        News::Accepted
    }

    /// A change waits for the driver's answer.
    pub fn is_saving(&self) -> bool {
        matches!(self.want, Want::Save(_)) && self.trial.is_some()
    }

    /// Writes an accepted change once it is quiet, or `now`.
    pub fn save(&mut self, now: bool) -> Result<News, String> {
        let Want::Save(text) = &self.want else {
            return Ok(News::Nothing);
        };
        let is_due = |at: Instant| now || at.elapsed() >= QUIET;
        if !self.accepted.is_some_and(is_due) {
            return Ok(News::Nothing);
        }
        let failed = |e: std::io::Error| tr!("Could not save your settings: {reason}", reason = e);
        if !file::save(&self.path, text, Some(&self.text)).map_err(failed)? {
            return Ok(News::FileChanged);
        }
        self.text = text.clone();
        self.saved = Some((file::hash(text), Instant::now()));
        self.accepted = None;
        self.want = Want::File;
        Ok(News::Nothing)
    }

    /// What the state the driver is in means for the file.
    pub fn state(&mut self, files: &Files) -> News {
        let Some(user) = &files.user else {
            return News::Nothing;
        };
        let read = user.hash.clone();
        if let Some((hash, _)) = &self.saved {
            // Before that, it is still about the file before the save.
            if read.as_ref() == Some(hash) && user.status != "loading" {
                self.saved = None;
                if self.want == Want::File {
                    self.apply();
                }
            } else if file::load(&self.path).is_ok_and(|text| text != self.text) {
                return News::FileChanged;
            }
            return News::Nothing;
        }
        let ours = (!self.text.is_empty()).then(|| file::hash(&self.text));
        // An empty file and none at all are the same here.
        let empty = file::hash("");
        if read.filter(|h| *h != empty) == ours || user.status == "loading" {
            return News::Nothing;
        }
        News::FileChanged
    }

    /// Reads the file again.
    pub fn reload(&mut self) -> std::io::Result<()> {
        self.text = file::load(&self.path)?;
        self.saved = None;
        self.want = Want::File;
        self.apply();
        Ok(())
    }

    /// The driver has not read the last save, although it had time to.
    pub fn is_overdue(&self) -> bool {
        self.saved
            .as_ref()
            .is_some_and(|s| s.1.elapsed() >= CONFIRM)
    }
}

pub fn describe(problem: &Problem) -> String {
    let place = match (&problem.key, problem.line) {
        (Some(key), _) => format!("{key}: "),
        (None, Some(line)) => tr!("line {line}: ", line = line),
        (None, None) => String::new(),
    };
    place + &problem.message
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::driver;
    use std::io::{BufRead, BufReader};

    struct Fixture {
        session: Session,
        driver: BufReader<UnixStream>,
        dir: PathBuf,
    }

    impl Fixture {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("ltd-app-{name}-{}", std::process::id()));
            let (ours, theirs) = UnixStream::pair().unwrap();
            theirs.set_nonblocking(true).unwrap();
            Fixture {
                session: Session::new(ours, dir.join("config.toml")).unwrap(),
                driver: BufReader::new(theirs),
                dir,
            }
        }
        fn asked(&mut self) -> Option<Json> {
            let mut line = String::new();
            self.driver.read_line(&mut line).ok()?;
            serde_json::from_str(&line).ok()
        }
        fn answer(&mut self, id: &Json, result: Json) -> News {
            let answer = json!({ "id": id, "result": result });
            self.session
                .answered(&serde_json::from_value(answer).unwrap())
        }
        fn state(&mut self, text: Option<&str>) -> News {
            let user = json!({ "path": "", "status": "applied", "hash": text.map(file::hash) });
            let state: driver::State =
                serde_json::from_value(driver::tests::state(user, vec![])).unwrap();
            self.session.state(&state.files)
        }
        fn saved(&self) -> String {
            file::load(&self.session.path).unwrap()
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    #[test]
    fn a_change_is_tried_then_saved_and_the_trial_ends_when_it_is_read() {
        let mut fx = Fixture::new("save");
        fx.session.want(Want::Save("a".into()));
        let old = fx.asked().unwrap();
        fx.session.want(Want::Save("b".into()));
        let new = fx.asked().unwrap();
        assert_eq!(new["params"], json!({ "text": "b", "seconds": 10 }));
        let ok = json!({ "problems": [] });
        assert_eq!(fx.answer(&old["id"], ok.clone()), News::Nothing);
        assert_eq!(fx.answer(&new["id"], ok), News::Accepted);
        fx.session.save(false).unwrap();
        assert_eq!(fx.saved(), "", "too soon");
        std::thread::sleep(QUIET);
        fx.session.save(false).unwrap();
        assert_eq!(fx.saved(), "b");
        assert_eq!(fx.state(None), News::Nothing);
        assert!(fx.asked().is_none());
        assert_eq!(fx.state(Some("b")), News::Nothing);
        assert_eq!(fx.asked().unwrap()["params"], json!({ "text": null }));
        assert_eq!(fx.state(Some("b")), News::Nothing);
        assert!(fx.asked().is_none());
    }

    #[test]
    fn refused_and_unconfirmed_settings_are_never_saved() {
        let mut fx = Fixture::new("refused");
        fx.session.want(Want::Save("a".into()));
        let id = fx.asked().unwrap()["id"].clone();
        let problems = json!({ "problems": [
            { "key": "pointer.speed", "line": null, "trackpad": null, "message": "want 1" }
        ] });
        let why = News::Refused("pointer.speed: want 1".into());
        assert_eq!(fx.answer(&id, problems), why);
        for want in [Want::Ask("b".into()), Want::Before("c".into())] {
            fx.session.want(want);
            let id = fx.asked().unwrap()["id"].clone();
            assert_eq!(fx.answer(&id, json!({ "problems": [] })), News::Nothing);
            fx.session.save(true).unwrap();
        }
        assert_eq!(fx.saved(), "");
        fx.session.want(Want::File);
        assert_eq!(fx.asked().unwrap()["params"], json!({ "text": null }));
    }

    #[test]
    fn a_file_something_else_changed_is_not_overwritten() {
        let mut fx = Fixture::new("changed");
        fx.session.want(Want::Save("mine".into()));
        // Not even in a hurry without the driver's answer.
        assert!(fx.session.is_saving());
        fx.session.save(true).unwrap();
        assert_eq!(fx.saved(), "");
        let id = fx.asked().unwrap()["id"].clone();
        fx.answer(&id, json!({ "problems": [] }));
        file::save(&fx.session.path, "other", None).unwrap();
        assert_eq!(fx.session.save(true), Ok(News::FileChanged));
        assert_eq!(fx.saved(), "other");
        assert_eq!(fx.state(Some("other")), News::FileChanged);
        fx.session.reload().unwrap();
        assert_eq!(fx.state(Some("other")), News::Nothing);

        // Also when that happens before the driver has read ours.
        fx.session.want(Want::Save("mine".into()));
        fx.asked();
        let id = fx.asked().unwrap()["id"].clone();
        fx.answer(&id, json!({ "problems": [] }));
        fx.session.save(true).unwrap();
        assert_eq!(fx.saved(), "mine");
        file::save(&fx.session.path, "theirs", None).unwrap();
        assert_eq!(fx.state(Some("theirs")), News::FileChanged);
    }
}
