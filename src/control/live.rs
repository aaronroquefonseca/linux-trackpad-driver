//! Touches and fired actions, for an app that watches them.
//!
//! The input threads only ever try to put a sample into a bounded channel, so
//! no app and no slow socket thread can hold them up.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{sync_channel, Receiver, SyncSender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::clicks::{ClickEvent, ClickLevel};

/// About two seconds of reports. Beyond that samples are lost.
const CAPACITY: usize = 256;
const SCREEN_INTERVAL: Duration = Duration::from_secs(1);
/// How long the screen counts as unlocked after logind said so.
const SCREEN_TRUST: Duration = Duration::from_secs(2);
/// Actions kept for an app that does not read.
const MAX_FIRED: usize = 256;

/// Not where it is: any app of the user may watch, also while they use another
/// one, and positions would tell what they tap on an on-screen keyboard.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Touch {
    pub id: u8,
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
#[derive(Debug, Clone)]
pub struct Sample {
    pub node: String,
    /// `None` = as before.
    pub touches: Option<Vec<Touch>>,
    pub pressed: Option<&'static str>,
    pub fired: Vec<Fired>,
}

/// Between the trackpads and the socket thread.
#[derive(Debug)]
pub struct Feed {
    watched: AtomicBool,
    /// A sample did not fit since the last [`Self::take`].
    has_lost: AtomicBool,
    sender: SyncSender<Sample>,
    /// Only the socket thread locks it.
    samples: Mutex<Receiver<Sample>>,
}

impl Default for Feed {
    fn default() -> Self {
        let (sender, samples) = sync_channel(CAPACITY);
        Self {
            watched: AtomicBool::new(false),
            has_lost: AtomicBool::new(false),
            sender,
            samples: Mutex::new(samples),
        }
    }
}

impl Feed {
    /// Whether to report at all.
    pub fn is_watched(&self) -> bool {
        self.watched.load(Ordering::Relaxed)
    }

    pub fn set_watched(&self, watched: bool) {
        self.watched.store(watched, Ordering::Relaxed);
    }

    /// Never waits.
    pub fn report(&self, sample: Sample) {
        if self.sender.try_send(sample).is_err() {
            self.has_lost.store(true, Ordering::Release);
        }
    }

    /// The samples, and whether none got lost before.
    pub fn take(&self) -> (Vec<Sample>, bool) {
        let samples = self.samples.lock().unwrap_or_else(|e| e.into_inner());
        // First: then everything queued before the lost one is taken below, and
        // one lost meanwhile counts for the next call.
        let is_complete = !self.has_lost.swap(false, Ordering::Acquire);
        (samples.try_iter().take(CAPACITY).collect(), is_complete)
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

/// Samples put together for one app's next message.
#[derive(Debug, Default)]
pub struct Pads(BTreeMap<String, Pad>);

impl Pads {
    pub fn add(&mut self, samples: &[Sample]) {
        for sample in samples {
            let pad = self.0.entry(sample.node.clone()).or_default();
            let is_same = sample.pressed == pad.pressed
                && sample.fired.is_empty()
                && sample.touches.as_ref().is_none_or(|t| *t == pad.touches);
            pad.is_news |= !is_same;
            pad.pressed = sample.pressed;
            let room = MAX_FIRED - pad.fired.len();
            pad.fired.extend(sample.fired.iter().take(room).cloned());
            if let Some(touches) = &sample.touches {
                pad.touches.clone_from(touches);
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

    /// Show no more touches, but still send the actions.
    pub fn lift(&mut self) {
        for pad in self.0.values_mut() {
            pad.is_news = true;
            pad.touches.clear();
            pad.pressed = None;
        }
    }

    /// Forget everything not sent yet and show no more touches.
    pub fn lift_all(&mut self) {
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

#[derive(Default)]
struct ScreenState {
    is_wanted: AtomicBool,
    /// Start of the last check, if the screen was unlocked.
    unlocked_at: Mutex<Option<Instant>>,
}

impl ScreenState {
    fn unlocked_at(&self) -> MutexGuard<'_, Option<Instant>> {
        self.unlocked_at.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl Screen {
    /// `check` tells whether it is locked, and may take its time.
    pub fn new(check: fn() -> bool) -> Self {
        Self {
            check,
            state: Arc::default(),
            thread: None,
        }
    }

    /// Whether `wanted`, and the screen was unlocked a moment ago. Never waits:
    /// the check runs on its own thread, and one that hangs counts as locked.
    pub fn is_open(&mut self, wanted: bool) -> bool {
        self.state.is_wanted.store(wanted, Ordering::Relaxed);
        if !wanted {
            return false;
        }
        if self.thread.as_ref().is_none_or(JoinHandle::is_finished) {
            let (check, state) = (self.check, Arc::clone(&self.state));
            let watch = move || {
                while state.is_wanted.load(Ordering::Relaxed) {
                    let now = Instant::now();
                    let unlocked = (!check()).then_some(now);
                    *state.unlocked_at() = unlocked;
                    std::thread::sleep(SCREEN_INTERVAL);
                }
            };
            self.thread = std::thread::Builder::new()
                .name("screen lock".into())
                .spawn(watch)
                .ok();
        }
        let unlocked_at = *self.state.unlocked_at();
        unlocked_at.is_some_and(|at| at.elapsed() < SCREEN_TRUST)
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
        let touch = |pressure| Touch {
            id: 1,
            pressure: Some(pressure),
        };
        let fired = |key: &str| Fired {
            key: key.into(),
            action: "a".into(),
        };
        let feed = Feed::default();
        let mut pads = Pads::default();
        let news = |pads: &mut Pads| {
            pads.add(&feed.take().0);
            pads.news()
        };
        assert_eq!(news(&mut pads), None);
        for (pressure, key) in [(10, "click.click_1"), (20, "force.force_1")] {
            feed.report(Sample {
                fired: vec![fired(key)],
                ..sample(Some(vec![touch(pressure)]), Some("force"))
            });
        }
        let touches = json!([{ "id": 1, "pressure": 20 }]);
        assert_eq!(
            news(&mut pads).unwrap(),
            json!({ "hidraw4": { "touches": touches, "pressed": "force", "fired": [
                { "key": "click.click_1", "action": "a" },
                { "key": "force.force_1", "action": "a" },
            ]}})
        );
        feed.report(sample(Some(vec![touch(20)]), Some("force")));
        assert_eq!(news(&mut pads), None, "nothing changed");
        feed.report(sample(None, None));
        assert_eq!(
            news(&mut pads).unwrap(),
            json!({ "hidraw4": { "touches": touches, "pressed": null, "fired": [] } })
        );
        feed.report(sample(Some(Vec::new()), None));
        assert_eq!(news(&mut pads).unwrap()["hidraw4"]["touches"], json!([]));
        assert!(pads.0.is_empty());
        feed.report(sample(Some(vec![touch(20)]), None));
        news(&mut pads);
        feed.report(sample(Some(vec![touch(30)]), Some("click")));
        feed.take();
        pads.lift_all();
        assert_eq!(
            news(&mut pads).unwrap(),
            json!({ "hidraw4": { "touches": [], "pressed": null, "fired": [] } })
        );
        // Nobody takes them: neither blocks nor grows.
        for _ in 0..2 * CAPACITY {
            feed.report(sample(None, None));
        }
        let (samples, is_complete) = feed.take();
        assert_eq!((samples.len(), is_complete), (CAPACITY, false));
        assert!(feed.take().1);
        // The lost one may have been the lift.
        feed.report(Sample {
            fired: vec![fired("click.click_1")],
            ..sample(Some(vec![touch(20)]), Some("click"))
        });
        pads.add(&feed.take().0);
        pads.lift();
        let action = json!([{ "key": "click.click_1", "action": "a" }]);
        assert_eq!(
            news(&mut pads).unwrap(),
            json!({ "hidraw4": { "touches": [], "pressed": null, "fired": action } })
        );
    }

    #[test]
    fn no_touch_outlives_a_lost_lift() {
        let touch = Touch {
            id: 1,
            pressure: None,
        };
        let feed = Feed::default();
        for _ in 0..2000 {
            let is_done = AtomicBool::new(false);
            let mut pads = Pads::default();
            let mut take = || {
                let (samples, is_complete) = feed.take();
                pads.add(&samples);
                if !is_complete {
                    pads.lift();
                }
                pads.news();
            };
            std::thread::scope(|scope| {
                scope.spawn(|| {
                    for _ in 0..CAPACITY + 8 {
                        feed.report(sample(Some(vec![touch.clone()]), None));
                    }
                    feed.report(sample(Some(Vec::new()), None));
                    is_done.store(true, Ordering::Release);
                });
                while !is_done.load(Ordering::Acquire) {
                    take();
                }
            });
            take();
            take();
            assert!(pads.0.is_empty(), "{pads:?}");
        }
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
        // What a check that hangs leaves behind.
        let old = Instant::now().checked_sub(SCREEN_TRUST).unwrap();
        *locked.state.unlocked_at() = Some(old);
        assert!(!locked.is_open(true));
    }
}
