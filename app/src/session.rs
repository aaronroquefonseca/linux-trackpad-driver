//! Keeps the driver and the settings file at what the window shows.
//!
//! A change is only tried until the user keeps it, so it works at once and the
//! driver can refuse it. The driver ends a trial by itself when this app is
//! gone or hangs. After a save, the trial ends once the driver has read the file.

use crate::driver::{Files, Message, Problem};
use crate::file;
use serde_json::{json, Value as Json};
use std::io::{ErrorKind, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// The longest there is. The window asks again before it ends.
const TRY_SECONDS: u64 = 60;
/// Longer than the question whether clicking still works.
const ASK_SECONDS: u64 = 13;
/// How long a request may wait for a busy driver.
const SEND_LIMIT: Duration = Duration::from_millis(400);
/// The driver normally takes a tenth of a second.
pub const CONFIRM: Duration = Duration::from_secs(5);

/// The settings the driver should use, as the text of a settings file.
#[derive(Clone, PartialEq, Debug)]
pub enum Want {
    /// The file as it is.
    File,
    /// Until the user keeps it or this app is gone.
    Try(String),
    /// Only for a moment: it may leave no way to click.
    Ask(String),
}

#[derive(PartialEq, Debug)]
pub enum News {
    Nothing,
    /// The file has what was wanted.
    Saved,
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
    /// The last text to try that the driver took.
    taken: Option<String>,
    /// Save what is tried once the driver took it.
    keeping: bool,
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
            taken: None,
            keeping: false,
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
                Err(e) if e.kind() == ErrorKind::WouldBlock && start.elapsed() < SEND_LIMIT => {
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
        self.keeping = false;
        self.apply();
    }

    /// Asks again, before a trial ends.
    pub fn renew(&mut self) {
        if matches!(self.want, Want::Try(_)) {
            self.apply();
        }
    }

    fn apply(&mut self) {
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
            Want::Try(text) => (text, TRY_SECONDS),
            Want::Ask(text) => (text, ASK_SECONDS),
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
        let tried = match &self.want {
            Want::Try(text) => Some(text.clone()),
            _ => None,
        };
        let was_taken = tried.is_some() && tried == self.taken;
        if let Some(failure) = &answer.error {
            // Not about the settings then: another user is active, for example.
            if was_taken {
                return News::Nothing;
            }
            return self.refused(failure.message.clone());
        }
        let problems: Vec<Problem> =
            serde_json::from_value(answer.result["problems"].clone()).unwrap_or_default();
        if let Some(problem) = problems.first() {
            if was_taken {
                self.taken = None;
            }
            return self.refused(describe(problem));
        }
        self.taken = tried.or(self.taken.take());
        News::Nothing
    }

    fn refused(&mut self, why: String) -> News {
        self.keeping = false;
        News::Refused(why)
    }

    /// The last settings that worked, to go back to after a refused change.
    pub fn working(&self) -> &str {
        self.taken.as_ref().unwrap_or(&self.text)
    }

    /// Saves what is tried, now or once the driver took it.
    pub fn keep(&mut self) -> Result<News, String> {
        self.keeping = true;
        self.save()
    }

    /// Writes what is to be kept. Does nothing while the driver has not
    /// answered.
    pub fn save(&mut self) -> Result<News, String> {
        if !self.keeping || self.trial.is_some() {
            return Ok(News::Nothing);
        }
        self.keeping = false;
        let text = match &self.want {
            Want::File => return Ok(News::Saved),
            Want::Ask(_) => return Ok(News::Nothing),
            Want::Try(text) => text,
        };
        let failed = |e: std::io::Error| tr!("Could not save your settings: {reason}", reason = e);
        if !file::save(&self.path, text, Some(&self.text)).map_err(failed)? {
            return Ok(News::FileChanged);
        }
        self.text = text.clone();
        self.saved = Some((file::hash(text), Instant::now()));
        self.taken = None;
        self.want = Want::File;
        Ok(News::Saved)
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
        (self.saved, self.taken, self.keeping) = (None, None, false);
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
    fn a_change_is_only_tried_until_it_is_kept() {
        let mut fx = Fixture::new("save");
        let ok = json!({ "problems": [] });
        fx.session.want(Want::Try("a".into()));
        let old = fx.asked().unwrap();
        fx.session.want(Want::Try("b".into()));
        let new = fx.asked().unwrap();
        assert_eq!(new["params"], json!({ "text": "b", "seconds": 60 }));
        assert_eq!(fx.answer(&old["id"], ok.clone()), News::Nothing);
        assert_eq!(fx.session.working(), "", "an old answer");
        fx.answer(&new["id"], ok.clone());
        assert_eq!(fx.session.save(), Ok(News::Nothing));
        fx.session.renew();
        let again = fx.asked().unwrap();
        assert_eq!(again["params"], new["params"]);
        assert_eq!(fx.saved(), "");

        // Not before the driver's answer.
        assert_eq!(fx.session.keep(), Ok(News::Nothing));
        assert_eq!(fx.saved(), "");
        fx.answer(&again["id"], ok);
        assert_eq!(fx.session.save(), Ok(News::Saved));
        assert_eq!(fx.saved(), "b");
        fx.session.renew();
        assert_eq!(fx.state(None), News::Nothing);
        assert!(fx.asked().is_none());
        assert_eq!(fx.state(Some("b")), News::Nothing);
        assert_eq!(fx.asked().unwrap()["params"], json!({ "text": null }));
        assert_eq!(fx.state(Some("b")), News::Nothing);
        assert!(fx.asked().is_none());
    }

    #[test]
    fn a_change_after_keeping_is_not_saved_with_it() {
        let mut fx = Fixture::new("late");
        fx.session.want(Want::Try("a".into()));
        fx.asked();
        fx.session.keep().unwrap();
        fx.session.want(Want::Try("b".into()));
        let id = fx.asked().unwrap()["id"].clone();
        fx.answer(&id, json!({ "problems": [] }));
        assert_eq!(fx.session.save(), Ok(News::Nothing));
        assert_eq!(fx.saved(), "");
    }

    #[test]
    fn a_refused_change_leaves_the_ones_before_it() {
        let mut fx = Fixture::new("refused");
        let ok = json!({ "problems": [] });
        let problems = json!({ "problems": [
            { "key": "pointer.speed", "line": null, "trackpad": null, "message": "want 1" }
        ] });
        let why = News::Refused("pointer.speed: want 1".into());
        fx.session.want(Want::Try("good".into()));
        let id = fx.asked().unwrap()["id"].clone();
        fx.answer(&id, ok.clone());
        fx.session.want(Want::Try("bad".into()));
        let id = fx.asked().unwrap()["id"].clone();
        fx.session.keep().unwrap();
        assert_eq!(fx.answer(&id, problems.clone()), why);
        assert_eq!(fx.session.save(), Ok(News::Nothing));
        assert_eq!(fx.session.working(), "good");

        // Never again and again, when the driver changed its mind.
        fx.session.want(Want::Try("good".into()));
        let id = fx.asked().unwrap()["id"].clone();
        let error = json!({ "id": id, "error": { "code": "refused", "message": "" } });
        let error = serde_json::from_value(error).unwrap();
        assert_eq!(fx.session.answered(&error), News::Nothing);
        assert_eq!(fx.session.working(), "good");
        fx.session.renew();
        let id = fx.asked().unwrap()["id"].clone();
        assert_eq!(fx.answer(&id, problems), why);
        assert_eq!(fx.session.working(), "");

        // A question is not an answer.
        fx.session.want(Want::Ask("risky".into()));
        let asked = fx.asked().unwrap();
        assert_eq!(asked["params"]["seconds"], 13);
        fx.answer(&asked["id"], ok);
        fx.session.renew();
        assert!(fx.asked().is_none());
        assert_eq!(fx.session.keep(), Ok(News::Nothing));
        assert_eq!((fx.session.working(), fx.saved().as_str()), ("", ""));
        fx.session.want(Want::File);
        assert_eq!(fx.asked().unwrap()["params"], json!({ "text": null }));
    }

    #[test]
    fn a_file_something_else_changed_is_not_overwritten() {
        let mut fx = Fixture::new("changed");
        let ok = json!({ "problems": [] });
        fx.session.want(Want::Try("mine".into()));
        let id = fx.asked().unwrap()["id"].clone();
        fx.answer(&id, ok.clone());
        file::save(&fx.session.path, "other", None).unwrap();
        assert_eq!(fx.session.keep(), Ok(News::FileChanged));
        assert_eq!(fx.saved(), "other");
        assert_eq!(fx.state(Some("other")), News::FileChanged);
        fx.session.reload().unwrap();
        assert_eq!(fx.state(Some("other")), News::Nothing);

        // Also when that happens before the driver has read ours.
        fx.session.want(Want::Try("mine".into()));
        fx.asked();
        let id = fx.asked().unwrap()["id"].clone();
        fx.answer(&id, ok);
        assert_eq!(fx.session.keep(), Ok(News::Saved));
        assert_eq!(fx.saved(), "mine");
        file::save(&fx.session.path, "theirs", None).unwrap();
        assert_eq!(fx.state(Some("theirs")), News::FileChanged);
    }
}
