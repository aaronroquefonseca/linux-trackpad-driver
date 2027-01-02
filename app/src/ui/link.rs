//! The window's connection to the driver, and what is shown without one.

use super::test::Recorder;
use super::Ctx;
use crate::demo;
use crate::driver::{self, Live, Message, Touch};
use crate::file;
use crate::lang;
use crate::press::Event;
use crate::session::{describe, News, Session, Want, CONFIRM};
use crate::settings::{Catalog, Layers, Settings};
use crate::trackpad::Finish;
use adw::prelude::*;
use gtk::{gio, glib};
use serde_json::{json, Value as Json};
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

const RETRY: Duration = Duration::from_secs(2);
/// The driver plays at most one buzz in a tenth of a second.
const BUZZ_GAP: Duration = Duration::from_millis(130);
/// Changing how the driver takes a built-in touchpad over reconnects it, so
/// a slider is not followed all the way.
const TOUCHPAD_QUIET: Duration = Duration::from_millis(500);

#[derive(Default)]
pub struct Link {
    pub session: RefCell<Option<Session>>,
    /// The settings files are in the state.
    loaded: Cell<bool>,
    system: RefCell<Option<driver::File>>,
    /// Looks whether the system file can be read by now.
    unread: RefCell<Option<glib::SourceId>>,
    /// The last buzz, and one that has to wait.
    buzzed: Cell<Option<Instant>>,
    buzz_due: Cell<Option<Event>>,
    /// The next change is one to wait with, and how many there were.
    pub slow: Cell<bool>,
    slowed: Cell<u32>,
    /// Changes from before the connection was lost, and the file they are for.
    unsaved: RefCell<Option<(String, String)>>,
    /// The window closes once the changes are saved.
    closing: Cell<bool>,
    /// The version of the driver that runs, empty without one.
    pub version: RefCell<String>,
    /// The interaction test while it is open, and the settings it uses.
    pub test: RefCell<Option<Rc<dyn Recorder>>>,
    pub test_settings: RefCell<Option<Layers>>,
    /// The settings each trackpad works with now, by node.
    pub in_use: RefCell<HashMap<String, BTreeMap<String, Json>>>,
    /// Why the window shows no pages.
    missing: RefCell<Option<Missing>>,
}

/// Why there is nothing to set up.
#[derive(Clone, PartialEq)]
enum Missing {
    Connection,
    Service,
    NewerDriver,
    Permission(String),
    UserFiles,
    Trackpad,
    ValidFile(String),
    ValidSystemFile(String),
    ReadableSystemFile { path: String, why: String },
}

/// How many fingers touch it, and how hard the hardest one presses.
fn pressing(touches: &[Touch]) -> (u8, Option<f64>) {
    let hardest = touches.iter().filter_map(|t| t.pressure);
    (touches.len().min(5) as u8, hardest.max_by(f64::total_cmp))
}

fn config_path() -> PathBuf {
    // Fixed: the driver does not know `$XDG_CONFIG_HOME`.
    glib::home_dir().join(".config/linux-trackpad-driver/config.toml")
}

/// The app's own choices. The driver has no use for them.
fn app_path() -> PathBuf {
    config_path().with_file_name("app.toml")
}

fn app_file() -> Result<toml_edit::DocumentMut, String> {
    file::read_doc(&file::load(&app_path()).map_err(|e| e.to_string())?)
}

/// The language the user picked, or the system's.
pub fn language() -> String {
    let doc = app_file().unwrap_or_default();
    let choice = doc.get("language").and_then(|l| l.as_str());
    choice.unwrap_or(lang::SYSTEM).into()
}

const FINISHES: [Finish; 3] = [Finish::White, Finish::Black, Finish::SpaceGray];

/// A copy from the manual install of driver 0.1.7 and older.
const OLD_SERVICE: &str = "/etc/systemd/system/linux-trackpad-driver.service";
const OLD_SERVICE_FIX: &str = "sudo rm /etc/systemd/system/linux-trackpad-driver.service
sudo systemctl daemon-reload
sudo systemctl reenable linux-trackpad-driver.service
sudo systemctl restart linux-trackpad-driver.service";

/// Whether that copy hides a packaged service.
fn has_old_service() -> bool {
    let packaged = Path::new("/usr/lib/systemd/system/linux-trackpad-driver.service");
    Path::new(OLD_SERVICE).is_file() && packaged.is_file()
}

impl Ctx {
    /// Connects now, and again whenever the connection is lost.
    pub fn connect(&self) {
        let path = driver::socket_path();
        let connected = UnixStream::connect(&path).and_then(|stream| {
            let reader = gio::Socket::from_fd(stream.try_clone()?.into());
            let reader = reader.map_err(std::io::Error::other)?;
            Ok((reader, Session::new(stream, config_path())?))
        });
        let (reader, mut session) = match connected {
            Ok(both) => both,
            Err(e) => {
                let is_running = path.with_file_name("driver.sock").exists();
                self.show_missing(match e.kind() {
                    std::io::ErrorKind::NotFound if is_running => Missing::NewerDriver,
                    std::io::ErrorKind::NotFound | std::io::ErrorKind::ConnectionRefused => {
                        Missing::Service
                    }
                    _ => Missing::Permission(e.to_string()),
                });
                return self.connect_later();
            }
        };
        session.send("hello", json!({}));
        session.send("schema", json!({}));
        session.send("subscribe", json!({}));
        self.link.loaded.set(false);
        self.link.session.replace(Some(session));
        self.watch(self.window.is_active());
        let ctx = self.clone();
        glib::spawn_future_local(async move {
            let stream = reader.connection_factory_create_connection();
            let input = gio::DataInputStream::new(&stream.input_stream());
            while let Ok(Some(line)) = input.read_line_future(glib::Priority::DEFAULT).await {
                // One of a newer driver may look different.
                if let Ok(message) = serde_json::from_slice(&line) {
                    ctx.received(message);
                }
            }
            let session = ctx.link.session.take();
            ctx.link.version.take();
            ctx.stop_looking();
            ctx.link.closing.set(false);
            if ctx.link.loaded.replace(false) {
                ctx.state.borrow_mut().update_pads(vec![]);
                ctx.show_missing(Missing::Connection);
                // Connecting again starts with new settings.
                let file = session.map_or(String::new(), |s| s.text);
                let now = ctx.read(|s| {
                    let s = &s.settings;
                    let now = s
                        .is_changed()
                        .then(|| file::render(&file, s.now(), &s.catalog));
                    now?.ok()
                });
                ctx.link.unsaved.replace(now.map(|now| (file, now)));
            }
            ctx.connect_later();
        });
    }

    fn connect_later(&self) {
        let ctx = self.clone();
        glib::timeout_add_local_once(RETRY, move || {
            if ctx.window.is_visible() {
                ctx.connect();
            }
        });
    }

    fn received(&self, message: Message) {
        match message.event.as_deref() {
            Some("state") => {
                if let Ok(state) = serde_json::from_value(message.data) {
                    self.state_changed(state);
                }
            }
            Some("live") => {
                if let Ok(live) = serde_json::from_value(message.data) {
                    self.touched(live, message.lost);
                }
            }
            Some(_) => {}
            None => self.answered(message),
        }
    }

    fn answered(&self, message: Message) {
        if let (None, Some(failure)) = (message.id, &message.error) {
            // It does not serve this user, or has too many connections.
            return self.show_missing(Missing::Permission(failure.message.clone()));
        }
        if message.result["settings"].is_array() {
            if let Ok(schema) = serde_json::from_value(message.result) {
                let catalog = demo::catalog().updated(Catalog::new(schema));
                let nothing = Layers::default();
                self.state.borrow_mut().settings = Settings::new(catalog, nothing.clone(), nothing);
                self.link.system.take();
            }
            return;
        }
        if let Some(version) = message.result["driver"].as_str() {
            self.link.version.replace(version.into());
            return;
        }
        let news = self.with_session(|s| s.answered(&message));
        if let Some(News::Refused(why)) = news {
            self.link.closing.set(false);
            self.say(&tr!(
                "The driver did not take this change. {reason}",
                reason = why
            ));
            return self.revert();
        }
        self.saved(self.with_session(Session::save));
    }

    fn with_session<T>(&self, f: impl FnOnce(&mut Session) -> T) -> Option<T> {
        self.link.session.borrow_mut().as_mut().map(f)
    }

    pub fn say(&self, text: &str) {
        let toast = adw::Toast::builder().title(text).use_markup(false).build();
        let place = match self.is_missing_shown() {
            true => &self.missing,
            false => &self.toasts,
        };
        place.add_toast(toast);
    }

    fn stop_looking(&self) {
        if let Some(timer) = self.link.unread.take() {
            timer.remove();
        }
    }

    fn state_changed(&self, state: driver::State) {
        self.stop_looking();
        self.link.in_use.replace(state.in_use());
        let missing = match (&state.files.system, &state.files.user) {
            (_, None) => Some(Missing::UserFiles),
            (system, Some(user)) if user.status == "loading" => {
                if system.status != "rejected" {
                    return;
                }
                let why = system.problems.first().map_or(String::new(), describe);
                Some(Missing::ValidSystemFile(why))
            }
            (_, Some(user)) if user.status == "rejected" => {
                let why = user.problems.first().map_or(String::new(), describe);
                Some(Missing::ValidFile(why))
            }
            _ => None,
        };
        if let Some(missing) = missing.or_else(|| self.load_system(&state.files.system)) {
            self.link.loaded.set(false);
            self.state.borrow_mut().update_pads(vec![]);
            if let Missing::ReadableSystemFile { path, .. } = &missing {
                self.look_again(path.into(), state);
            }
            return self.show_missing(missing);
        }
        let is_first = !self.link.loaded.replace(true);
        let news = self.with_session(|s| s.state(&state.files));
        if is_first {
            self.reload(true);
        } else if news == Some(News::FileChanged) {
            self.reload(false);
        }
        self.state.borrow_mut().update_pads(state.trackpads());
        if self.read(|s| s.pads.is_empty()) {
            return self.show_missing(Missing::Trackpad);
        }
        self.views.set_visible_child_name("main");
        self.sync();
    }

    /// Without the system file, the app cannot tell which clicks are left, so
    /// there is nothing to set up then.
    fn load_system(&self, system: &driver::File) -> Option<Missing> {
        let known = self.link.system.borrow().clone();
        if known.as_ref() == Some(system) {
            return None;
        }
        if system.status == "rejected" {
            if known.is_none() {
                let why = system.problems.first().map_or(String::new(), describe);
                return Some(Missing::ValidSystemFile(why));
            }
            self.say(tr!("The system settings file has a mistake. The driver still uses the settings from before it."));
        } else {
            let text = match file::load(system.path.as_ref()) {
                Ok(text) => text,
                Err(e) => {
                    let (path, why) = (system.path.clone(), e.to_string());
                    return Some(Missing::ReadableSystemFile { path, why });
                }
            };
            let mut s = self.state.borrow_mut();
            match file::parse(&text, &s.settings.catalog) {
                Ok(layers) => s.settings.set_system(layers),
                Err(why) => return Some(Missing::ValidSystemFile(why)),
            }
        }
        self.link.system.replace(Some(system.clone()));
        None
    }

    /// The driver sends nothing when only the permissions change.
    fn look_again(&self, path: PathBuf, state: driver::State) {
        let ctx = self.clone();
        let mut state = Some(state);
        let timer = glib::timeout_add_local(RETRY, move || {
            if file::load(&path).is_err() {
                return glib::ControlFlow::Continue;
            }
            ctx.link.unread.take();
            state.take().into_iter().for_each(|s| ctx.state_changed(s));
            glib::ControlFlow::Break
        });
        self.link.unread.replace(Some(timer));
    }

    /// Shows what the settings file has now.
    fn reload(&self, is_first: bool) {
        let text = self.with_session(|s| s.reload().map(|()| s.text.clone()));
        let text = match text {
            Some(Ok(text)) => text,
            Some(Err(e)) => {
                return self.say(&tr!("Could not read your settings: {reason}", reason = e))
            }
            None => return,
        };
        let changed = {
            let mut s = self.state.borrow_mut();
            let Ok(user) = file::parse(&text, &s.settings.catalog) else {
                // The driver is about to say so.
                return;
            };
            let changed = *s.settings.now() != user;
            let unsaved = self.link.unsaved.take().and_then(|(file, now)| {
                let now = file::parse(&now, &s.settings.catalog).ok()?;
                Some((file == text, now))
            });
            let is_other_file = matches!(unsaved, Some((false, _)));
            match unsaved {
                Some((true, unsaved)) => {
                    s.settings.adopt(user);
                    s.settings.restore(unsaved);
                }
                // The file wins, and an undo brings them back.
                Some((false, unsaved)) => {
                    s.settings.restore(unsaved);
                    s.settings.adopt(user);
                }
                None => s.settings.adopt(user),
            }
            is_other_file || changed && !is_first
        };
        self.push();
        if changed {
            self.say(tr!(
                "Your settings file was changed outside this app, so it was loaded again."
            ));
        }
        self.sync();
    }

    /// Tells the driver what the window shows.
    pub fn push(&self) {
        if !self.link.loaded.get() {
            return;
        }
        if self.link.slow.replace(false) {
            let turn = self.link.slowed.get() + 1;
            self.link.slowed.set(turn);
            let ctx = self.clone();
            glib::timeout_add_local_once(TOUCHPAD_QUIET, move || {
                if ctx.link.slowed.get() == turn {
                    ctx.push();
                }
            });
            return;
        }
        let Some(text) = self.with_session(|s| s.text.clone()) else {
            return;
        };
        let asking = self.asking.get();
        let want: Result<_, String> = self.read(|s| {
            let s = &s.settings;
            if let Some(test) = &*self.link.test_settings.borrow() {
                return Ok(Want::Try(file::render(&text, test, &s.catalog)?));
            }
            if s.showing_before() {
                return Ok(Want::File);
            }
            let now = file::render(&text, s.now(), &s.catalog)?;
            Ok(match now {
                now if now == text => Want::File,
                now if asking => Want::Ask(now),
                now => Want::Try(now),
            })
        });
        match want {
            Ok(want) => drop(self.with_session(|s| s.want(want))),
            Err(why) => {
                self.say(&why);
                self.revert();
            }
        }
    }

    /// Back to what worked, after a change that cannot be.
    fn revert(&self) {
        let text = self.with_session(|s| s.working().to_string());
        let working = text.map(|text| self.read(|s| file::parse(&text, &s.settings.catalog)));
        if let Some(Ok(working)) = working {
            self.change(|s| s.settings.revert(working));
        }
    }

    /// Keeps the changes on until they are saved.
    pub fn renew(&self) {
        self.with_session(Session::renew);
    }

    /// Saves the changes, once the driver took them. Then closes the window
    /// if it is `closing`.
    pub fn keep(&self, closing: bool) {
        self.link.closing.set(closing);
        // Also tells the driver a change that was still waiting.
        self.change(|s| s.settings.show_before(false));
        if self.demo {
            let now = self.read(|s| s.settings.now().clone());
            return self.change(|s| s.settings.accept(now));
        }
        self.saved(self.with_session(Session::keep));
    }

    fn saved(&self, result: Option<Result<News, String>>) {
        match result {
            Some(Ok(News::Saved)) => {}
            Some(Ok(News::FileChanged)) => {
                self.link.closing.set(false);
                return self.reload(false);
            }
            Some(Err(why)) => {
                self.link.closing.set(false);
                return self.say(&why);
            }
            _ => return,
        }
        let text = self.with_session(|s| s.text.clone()).unwrap_or_default();
        let saved = self.read(|s| file::parse(&text, &s.settings.catalog));
        if let Ok(saved) = saved {
            self.change(|s| s.settings.accept(saved));
        }
        if self.link.closing.replace(false) {
            return self.window.close();
        }
        let ctx = self.clone();
        let wait = CONFIRM + Duration::from_millis(400);
        glib::timeout_add_local_once(wait, move || {
            if ctx.with_session(|s| s.is_overdue()) == Some(true) {
                ctx.say(tr!("Saved, but the driver has not used it yet."));
            }
        });
    }

    /// Whether the window can close now. Otherwise, asks what to do with the
    /// changes and closes it afterwards. Never called with a dialog open: that
    /// closes first.
    pub fn finish(&self) -> bool {
        if !self.link.loaded.get() || self.read(|s| s.settings.changes(&s.pads).is_empty()) {
            // The app may stay open with another window.
            self.with_session(|s| s.want(Want::File));
            return true;
        }
        let dialog = adw::AlertDialog::new(
            Some(tr!("Keep your changes?")),
            Some(tr!("They are not saved yet.")),
        );
        dialog.add_responses(&[
            ("cancel", tr!("_Cancel")),
            ("undo", tr!("_Undo All")),
            ("keep", tr!("_Keep")),
        ]);
        dialog.set_response_appearance("undo", adw::ResponseAppearance::Destructive);
        dialog.set_response_appearance("keep", adw::ResponseAppearance::Suggested);
        dialog.set_default_response(Some("keep"));
        dialog.set_close_response("cancel");
        let ctx = self.clone();
        dialog.connect_response(None, move |_, response| {
            ctx.link.closing.set(false);
            match response {
                "keep" => ctx.keep(true),
                "undo" => {
                    ctx.change(|s| s.settings.undo_all());
                    ctx.window.close();
                }
                _ => {}
            }
        });
        dialog.present(Some(&self.window));
        false
    }

    /// Asks the driver for touches while someone can see them.
    pub fn watch(&self, on: bool) {
        self.with_session(|s| s.send("watch", json!({ "on": on, "reports": true })));
        if !on && self.read(|s| !s.pads.is_empty() && s.press.touching > 0) {
            let mut s = self.state.borrow_mut();
            let feel = s.feel();
            s.press.touch(0, None, None, &feel);
        }
    }

    fn touched(&self, live: HashMap<String, Live>, lost: bool) {
        let test = self.link.test.borrow().clone();
        if let Some(test) = test {
            test.touched(&live, lost);
        }
        let tries = {
            let mut s = self.state.borrow_mut();
            if s.pads.is_empty() {
                return;
            }
            let Some(pad) = live.get(&s.pad().node) else {
                return;
            };
            let feel = s.feel();
            let mut tries = vec![];
            for report in &pad.reports {
                let (fingers, hardest) = pressing(&report.touches);
                let pressed = report.pressed.as_deref();
                tries.extend(s.press.touch(fingers, hardest, pressed, &feel));
                s.press.report(report.at as f64 / 1000.);
            }
            // The same as the last one, and all that older drivers send.
            let (fingers, hardest) = pressing(&pad.touches);
            let pressed = pad.pressed.as_deref();
            tries.extend(s.press.touch(fingers, hardest, pressed, &feel));
            tries
        };
        if self.page() == 1 && self.window.visible_dialog().is_none() {
            tries.into_iter().for_each(|n| self.show_fingers(n));
        }
        self.play_due();
        self.wake();
    }

    /// Shows what this many fingers do on the Actions page.
    pub fn show_fingers(&self, n: u8) {
        if self.read(|s| s.fingers != n && n <= s.pad().fingers) {
            self.change(|s| s.fingers = n);
        }
    }

    /// Plays a buzz on the trackpad, or as soon as it can.
    pub fn play(&self, event: Event) {
        self.link.buzz_due.set(Some(event));
        self.play_due();
    }

    fn play_due(&self) {
        let link = &self.link;
        if self.read(|s| s.pads.is_empty()) {
            link.buzz_due.take();
            return;
        }
        // The driver plays nothing into a press. It would feel like part of it.
        if link.buzz_due.get().is_none() || self.read(|s| s.press.pressed) {
            return;
        }
        let since = link.buzzed.get().map(|at| at.elapsed());
        if let Some(wait) = since.and_then(|since| BUZZ_GAP.checked_sub(since)) {
            let ctx = self.clone();
            glib::timeout_add_local_once(wait + Duration::from_millis(1), move || ctx.play_due());
            return;
        }
        let kind = match link.buzz_due.take() {
            Some(Event::Click) => "click",
            Some(Event::Force | Event::Ease) => "force",
            _ => "release",
        };
        link.buzzed.set(Some(Instant::now()));
        let node = self.read(|s| s.pad().node.clone());
        self.with_session(|s| s.send("buzz", json!({ "node": node, "kind": kind })));
    }

    /// The colors the user picked, from last time.
    pub fn load_finishes(&self) {
        let doc = app_file().unwrap_or_default();
        let colors = doc.get("colors").and_then(|c| c.as_table_like());
        let mut s = self.state.borrow_mut();
        for (id, name) in colors.iter().flat_map(|c| c.iter()) {
            let finish = FINISHES.iter().find(|f| Some(f.name()) == name.as_str());
            if let Some(finish) = finish {
                s.set_finish(id.into(), *finish);
            }
        }
    }

    pub fn save_finishes(&self) {
        self.change_app_file(|doc| {
            // Indexing panics on anything else, and no color could be read from it.
            if !doc.get("colors").is_none_or(|c| c.is_table_like()) {
                doc.remove("colors");
            }
            self.read(|s| {
                for (id, finish) in s.finishes() {
                    doc["colors"][id] = toml_edit::value(finish.name());
                }
            })
        });
    }

    pub fn save_language(&self, choice: &str) {
        self.change_app_file(|doc| doc["language"] = toml_edit::value(choice));
    }

    fn change_app_file(&self, change: impl FnOnce(&mut toml_edit::DocumentMut)) {
        if self.demo {
            return;
        }
        // Without what the file has now, saving would lose the other choices.
        let saved = app_file().and_then(|mut doc| {
            change(&mut doc);
            file::save(&app_path(), &doc.to_string(), None).map_err(|e| e.to_string())
        });
        if let Err(e) = saved {
            self.say(&tr!("Could not save your choice: {reason}", reason = e));
        }
    }

    /// In the language that is chosen now.
    pub fn show_missing_again(&self) {
        let missing = self.link.missing.take();
        if self.is_missing_shown() {
            missing.into_iter().for_each(|m| self.show_missing(m));
        }
    }

    fn is_missing_shown(&self) -> bool {
        self.views.visible_child_name().as_deref() == Some("missing")
    }

    fn show_missing(&self, missing: Missing) {
        let before = self.link.missing.replace(Some(missing.clone()));
        // Each attempt to connect comes here. New widgets would take the
        // focus, also from an open menu.
        if before.as_ref() == Some(&missing) && self.is_missing_shown() {
            return;
        }
        let mut command: Option<String> = None;
        let mut can_reset = false;
        let mut has_demo = true;
        let (title, text) = match missing {
            Missing::Connection => (tr!("Connecting…"), tr!("Lost the connection to the driver.").into()),
            Missing::Service => {
                command = Some("sudo systemctl enable --now linux-trackpad-driver.service".into());
                let text = tr!("This app changes the settings of linux-trackpad-driver, which is not running. To start it now and with every boot:");
                (tr!("Start the Driver First"), text.to_string())
            }
            Missing::NewerDriver => (
                tr!("Update the Driver"),
                tr!("The driver that is running is too old for this app. It needs version 0.1.6 or newer, and a restart after the update.").into(),
            ),
            Missing::Permission(why) => (
                tr!("The Driver Does Not Answer"),
                tr!("It only talks to the user in front of this computer. It says: {reason}.", reason = why),
            ),
            Missing::UserFiles if has_old_service() => {
                command = Some(OLD_SERVICE_FIX.into());
                (tr!("An Old Service File Is in Use"), tr!("{file} was copied there by hand and replaces the one of your package. It gives the driver its own config file, so the driver does not use yours. To remove it and use the packaged one:", file = OLD_SERVICE))
            }
            Missing::UserFiles => (
                tr!("Settings Are Fixed"),
                tr!("The driver was started with its own config file, so it does not use yours. Start it without -c and LTD_CONFIG to use this app.").into(),
            ),
            Missing::Trackpad => (
                tr!("Connect a Trackpad"),
                tr!("Plug in your trackpad or turn it on. It shows up here by itself.").into(),
            ),
            Missing::ValidFile(why) => {
                (can_reset, has_demo) = (true, false);
                let path = config_path();
                (tr!("Your Settings File Has a Mistake"), format!("{}\n\n{why}", tr!("Fix it in {file}, or start over.", file = path.display())))
            }
            Missing::ValidSystemFile(why) => {
                has_demo = false;
                (tr!("The System Settings File Has a Mistake"), format!("{}\n\n{why}", tr!("An administrator has to fix it first.")))
            }
            Missing::ReadableSystemFile { path, why } => {
                let folder = Path::new(&path).parent().unwrap_or(Path::new("/"));
                let [folder, file] = [folder, path.as_ref()].map(|p| glib::shell_quote(p).display().to_string());
                command = Some(format!("sudo chmod a+rX {folder} {file}"));
                (tr!("Cannot Read the System Settings"), format!("{}\n\n{}", tr!("This app needs them to know which settings are in use. {reason}.", reason = why), tr!("To let every user read them:")))
            }
        };
        let content = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(18)
            .halign(gtk::Align::Center)
            .build();
        if let Some(command) = command {
            let line = gtk::Label::builder()
                .label(command)
                .selectable(true)
                .wrap(true)
                .css_classes(["monospace", "card", "command"])
                .build();
            content.append(&line);
        }
        let button = |label: &str| {
            let button = gtk::Button::builder()
                .label(label)
                .halign(gtk::Align::Center)
                .css_classes(["pill"])
                .build();
            content.append(&button);
            button
        };
        if can_reset {
            let ctx = self.clone();
            button(tr!("Start Over…")).connect_clicked(move |_| ctx.ask_to_reset());
        }
        if has_demo {
            let ctx = self.clone();
            button(tr!("Look Around with Example Trackpads")).connect_clicked(move |_| {
                let app = ctx.window.application().and_downcast();
                app.iter().for_each(|app| super::window(app, true));
            });
        }
        let page = adw::StatusPage::builder()
            .icon_name("input-touchpad-symbolic")
            .title(title)
            .description(glib::markup_escape_text(&text))
            .child(&content)
            .build();
        // Its controls are about a trackpad that is gone.
        let dialog = self.window.visible_dialog();
        let was_main = self.views.visible_child_name().as_deref() == Some("main");
        if let Some(dialog) = dialog.filter(|_| was_main) {
            dialog.force_close();
        }
        self.missing.set_child(Some(&page));
        self.views.set_visible_child_name("missing");
        // Otherwise the command gets it, and is shown selected.
        if let Some(button) = content.last_child() {
            button.grab_focus();
        }
    }

    fn ask_to_reset(&self) {
        let path = config_path();
        let kept = (1..)
            .map(|n| path.with_file_name(format!("config.old-{n}.toml")))
            .find(|p| !p.exists())
            .unwrap_or_default();
        let body = tr!(
            "Your own settings go back to the defaults. The file is kept as {file}.",
            file = kept.file_name().unwrap_or_default().to_string_lossy()
        );
        let dialog = adw::AlertDialog::new(Some(tr!("Start Over?")), Some(&body));
        dialog.add_responses(&[("cancel", tr!("_Cancel")), ("reset", tr!("_Start Over"))]);
        dialog.set_response_appearance("reset", adw::ResponseAppearance::Destructive);
        dialog.set_close_response("cancel");
        let ctx = self.clone();
        dialog.connect_response(Some("reset"), move |_, _| {
            if let Err(e) = std::fs::rename(&path, &kept) {
                ctx.say(&tr!("Could not move the file: {reason}", reason = e));
            }
        });
        dialog.present(Some(&self.window));
    }
}
