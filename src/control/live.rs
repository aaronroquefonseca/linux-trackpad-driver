//! Touches and fired actions, for an app that watches them.
//!
//! The input threads only ever try to put a sample into a bounded channel, so
//! no app and no slow socket thread can hold them up.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{sync_channel, Receiver, SyncSender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::clicks::{ClickEvent, ClickLevel};

/// About two seconds of reports. Beyond that samples are lost.
const CAPACITY: usize = 256;
const SCREEN_INTERVAL: Duration = Duration::from_secs(1);

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Touch {
    pub id: u8,
    /// Millimetres from the top left corner.
    pub x: f64,
    pub y: f64,
    /// In the pad's own units. `None` = it has no pressure.
    pub pressure: Option<i32>,
}

/// An action that started.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Fired {
    /// The setting it comes from.
    pub key: String,
    pub action: String,
}

impl Fired {
    pub fn press(press: &ClickEvent) -> Self {
        let level = match press.level {
            ClickLevel::First => "click",
            ClickLevel::Force => "force",
            ClickLevel::Slide => "slide",
        };
        Self {
            key: format!("{level}.{level}_{}", press.finger_count),
            action: press.action.raw.clone(),
        }
    }
}

/// Feedback an app can ask for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Buzz {
    Click,
    Force,
    Release,
}

/// `/dev/hidraw4` → `hidraw4`, as trackpads are called on the socket.
pub fn node_name(node: &str) -> String {
    node.rsplit('/').next().unwrap_or(node).to_string()
}

/// What one trackpad reported.
#[derive(Debug)]
pub struct Sample {
    pub node: String,
    /// `None` = as before.
    pub touches: Option<Vec<Touch>>,
    pub pressed: Option<&'static str>,
    pub fired: Vec<Fired>,
}

/// Between the trackpads and the socket thread.
#[derive(Debug)]
pub struct Live {
    watched: AtomicBool,
    sender: SyncSender<Sample>,
    /// Only the socket thread locks it.
    samples: Mutex<Receiver<Sample>>,
}

impl Default for Live {
    fn default() -> Self {
        let (sender, samples) = sync_channel(CAPACITY);
        Self {
            watched: AtomicBool::new(false),
            sender,
            samples: Mutex::new(samples),
        }
    }
}

impl Live {
    /// Whether to report at all.
    pub fn is_watched(&self) -> bool {
        self.watched.load(Ordering::Relaxed)
    }

    pub fn set_watched(&self, watched: bool) {
        self.watched.store(watched, Ordering::Relaxed);
    }

    /// Never waits.
    pub fn report(&self, sample: Sample) {
        let _ = self.sender.try_send(sample);
    }

    fn take(&self) -> Vec<Sample> {
        let samples = self.samples.lock().unwrap_or_else(|e| e.into_inner());
        samples.try_iter().take(CAPACITY).collect()
    }
}

#[derive(Debug, Default, Serialize)]
struct Pad {
    touches: Vec<Touch>,
    /// The level held at the moment.
    pressed: Option<&'static str>,
    /// Since the last message.
    fired: Vec<Fired>,
    #[serde(skip)]
    is_news: bool,
}

/// Samples put together for the next message.
#[derive(Debug, Default)]
pub struct Pads(BTreeMap<String, Pad>);

impl Pads {
    /// Take what was reported, so that the channel does not fill up.
    pub fn collect(&mut self, live: &Live) {
        for sample in live.take() {
            let pad = self.0.entry(sample.node).or_default();
            let is_same = sample.pressed == pad.pressed
                && sample.fired.is_empty()
                && sample.touches.as_ref().is_none_or(|t| *t == pad.touches);
            pad.is_news |= !is_same;
            pad.pressed = sample.pressed;
            pad.fired.extend(sample.fired);
            if let Some(touches) = sample.touches {
                pad.touches = touches;
            }
        }
    }

    /// Everything that changed since the last call, by trackpad.
    pub fn news(&mut self) -> Option<serde_json::Value> {
        let news: BTreeMap<_, _> = self.0.iter().filter(|(_, pad)| pad.is_news).collect();
        let news = (!news.is_empty()).then(|| serde_json::json!(news));
        // An untouched one may be unplugged next.
        self.0
            .retain(|_, pad| !pad.touches.is_empty() || pad.pressed.is_some());
        for pad in self.0.values_mut() {
            pad.is_news = false;
            pad.fired.clear();
        }
        news
    }

    /// Forget everything not sent yet and show no more touches.
    pub fn lift_all(&mut self, live: &Live) {
        live.take();
        for pad in self.0.values_mut() {
            *pad = Pad {
                is_news: true,
                ..Pad::default()
            };
        }
    }
}

/// Whether the screen is locked, checked only while someone watches.
pub struct Screen {
    check: fn() -> bool,
    state: Arc<ScreenState>,
    thread: Option<JoinHandle<()>>,
}

struct ScreenState {
    is_wanted: AtomicBool,
    is_locked: AtomicBool,
}

impl Screen {
    pub fn new(check: fn() -> bool) -> Self {
        let state = Arc::new(ScreenState {
            is_wanted: AtomicBool::new(false),
            is_locked: AtomicBool::new(true),
        });
        Self {
            check,
            state,
            thread: None,
        }
    }

    /// Whether `wanted`, and the screen is known to be unlocked. Never waits:
    /// the check runs on its own thread.
    pub fn is_open(&mut self, wanted: bool) -> bool {
        self.state.is_wanted.store(wanted, Ordering::Relaxed);
        if !wanted {
            return false;
        }
        if self.thread.as_ref().is_none_or(JoinHandle::is_finished) {
            self.state.is_locked.store(true, Ordering::Relaxed);
            let (check, state) = (self.check, Arc::clone(&self.state));
            let watch = move || {
                while state.is_wanted.load(Ordering::Relaxed) {
                    state.is_locked.store(check(), Ordering::Relaxed);
                    std::thread::sleep(SCREEN_INTERVAL);
                }
            };
            self.thread = std::thread::Builder::new()
                .name("screen lock".into())
                .spawn(watch)
                .ok();
        }
        !self.state.is_locked.load(Ordering::Relaxed)
    }
}

impl Drop for Screen {
    fn drop(&mut self) {
        self.state.is_wanted.store(false, Ordering::Relaxed);
    }
}

/// Ask logind about the session on seat0. Anything but a clear "no" counts as
/// locked. Its files do not have this, and `loginctl` saves a D-Bus client.
pub fn screen_is_locked() -> bool {
    let seat = std::fs::read_to_string(crate::reload::SEAT_FILE).unwrap_or_default();
    let session = seat.lines().find_map(|line| line.strip_prefix("ACTIVE="));
    let Some(session) = session.filter(|id| id.chars().all(char::is_alphanumeric)) else {
        return true;
    };
    std::process::Command::new("loginctl")
        .args(["show-session", session, "--property=LockedHint", "--value"])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .map_or(true, |output| output.stdout.trim_ascii() != b"no")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn sample(touches: Option<Vec<Touch>>, pressed: Option<&'static str>) -> Sample {
        Sample {
            node: "hidraw4".into(),
            touches,
            pressed,
            fired: Vec::new(),
        }
    }

    #[test]
    fn messages_have_the_latest_touches_and_every_action() {
        let touch = |x| Touch {
            id: 1,
            x,
            y: 2.5,
            pressure: Some(60),
        };
        let fired = |key: &str| Fired {
            key: key.into(),
            action: "a".into(),
        };
        let live = Live::default();
        let mut pads = Pads::default();
        let news = |pads: &mut Pads| {
            pads.collect(&live);
            pads.news()
        };
        assert_eq!(news(&mut pads), None);
        for (x, key) in [(1.0, "click.click_1"), (2.0, "force.force_1")] {
            live.report(Sample {
                fired: vec![fired(key)],
                ..sample(Some(vec![touch(x)]), Some("force"))
            });
        }
        let touches = json!([{ "id": 1, "x": 2.0, "y": 2.5, "pressure": 60 }]);
        assert_eq!(
            news(&mut pads).unwrap(),
            json!({ "hidraw4": { "touches": touches, "pressed": "force", "fired": [
                { "key": "click.click_1", "action": "a" },
                { "key": "force.force_1", "action": "a" },
            ]}})
        );
        live.report(sample(Some(vec![touch(2.0)]), Some("force")));
        assert_eq!(news(&mut pads), None, "nothing changed");
        live.report(sample(None, None));
        assert_eq!(
            news(&mut pads).unwrap(),
            json!({ "hidraw4": { "touches": touches, "pressed": null, "fired": [] } })
        );
        live.report(sample(Some(Vec::new()), None));
        assert_eq!(news(&mut pads).unwrap()["hidraw4"]["touches"], json!([]));
        assert!(pads.0.is_empty());
        live.report(sample(Some(vec![touch(2.0)]), None));
        news(&mut pads);
        live.report(sample(Some(vec![touch(3.0)]), Some("click")));
        pads.lift_all(&live);
        assert_eq!(
            news(&mut pads).unwrap(),
            json!({ "hidraw4": { "touches": [], "pressed": null, "fired": [] } })
        );
        // Nobody takes them: neither blocks nor grows.
        for _ in 0..2 * CAPACITY {
            live.report(sample(None, None));
        }
        assert_eq!(live.take().len(), CAPACITY);
    }

    #[test]
    fn a_screen_is_open_only_once_known_to_be_unlocked() {
        let mut locked = Screen::new(|| true);
        let mut unlocked = Screen::new(|| false);
        assert!(!unlocked.is_open(false) && !locked.is_open(true));
        let start = std::time::Instant::now();
        while !unlocked.is_open(true) {
            assert!(start.elapsed() < Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(!locked.is_open(true));
        assert!(!unlocked.is_open(false));
    }
}
