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
/// Reports kept for an app that does not read, about nine seconds.
const MAX_REPORTS: usize = 1024;

/// Not where it is: any app of the user may watch, also while they use another
/// one, and positions would tell what they tap on an on-screen keyboard.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Touch {
    pub id: u8,
    /// In the pad's own units. `None` = it has no pressure.
    pub pressure: Option<i32>,
    /// The spot it touches: size, longer and shorter side, and which way it
    /// points, as the pad sends them. Only in reports: it changes all the time.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub spot: Option<[i16; 4]>,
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
    /// [`clock_micros`] when it was handled.
    pub at: u64,
    /// `None` = as before.
    pub touches: Option<Vec<Touch>>,
    pub pressed: Option<&'static str>,
    pub fired: Vec<Fired>,
}

/// `CLOCK_MONOTONIC`, which apps and the desktop's input events use too.
pub fn clock_micros() -> u64 {
    let mut now = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `now` is valid for writing. This clock always exists on Linux.
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut now) };
    now.tv_sec as u64 * 1_000_000 + now.tv_nsec as u64 / 1000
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
        let had_lost = self.has_lost.swap(false, Ordering::Acquire);
        let taken = samples.try_iter().take(CAPACITY).collect();
        // Samples from after that one may be among these already.
        let is_complete = !had_lost && !self.has_lost.load(Ordering::Acquire);
        (taken, is_complete)
    }
}

#[derive(Debug, Serialize)]
struct Report {
    at: u64,
    touches: Vec<Touch>,
    pressed: Option<&'static str>,
    fired: Vec<Fired>,
}

#[derive(Debug, Default, Serialize)]
struct Pad {
    touches: Vec<Touch>,
    /// The level held at the moment.
    pressed: Option<&'static str>,
    /// Since the last message.
    fired: Vec<Fired>,
    /// Each one since the last message, for an app that wants them all.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    reports: Vec<Report>,
    #[serde(skip)]
    is_news: bool,
}

/// Samples put together for one app's next message.
#[derive(Debug, Default)]
pub struct Pads {
    pads: BTreeMap<String, Pad>,
    wants_reports: bool,
    /// Some of the reports it wants are missing.
    has_lost: bool,
}

impl Pads {
    pub fn wants_reports(&self) -> bool {
        self.wants_reports
    }

    /// Whether to send each report, also those in between two messages.
    pub fn set_wants_reports(&mut self, wanted: bool) {
        self.wants_reports = wanted;
        if !wanted {
            self.has_lost = false;
            for pad in self.pads.values_mut() {
                pad.reports.clear();
            }
        }
    }

    /// Whether reports got lost since the last call.
    pub fn take_lost(&mut self) -> bool {
        std::mem::take(&mut self.has_lost)
    }

    pub fn add(&mut self, samples: &[Sample]) {
        for sample in samples {
            let pad = self.pads.entry(sample.node.clone()).or_default();
            let touches = sample.touches.as_ref().map(|touches| {
                let without_spot = touches.iter().map(|t| Touch { spot: None, ..*t });
                without_spot.collect::<Vec<_>>()
            });
            let is_same = sample.pressed == pad.pressed
                && sample.fired.is_empty()
                && touches.as_ref().is_none_or(|t| *t == pad.touches);
            pad.is_news |= !is_same;
            pad.pressed = sample.pressed;
            let room = MAX_FIRED - pad.fired.len();
            pad.fired.extend(sample.fired.iter().take(room).cloned());
            if let Some(touches) = touches {
                pad.touches = touches;
            }
            if self.wants_reports && pad.reports.len() < MAX_REPORTS {
                pad.is_news = true;
                pad.reports.push(Report {
                    at: sample.at,
                    touches: sample.touches.as_ref().unwrap_or(&pad.touches).clone(),
                    pressed: sample.pressed,
                    fired: sample.fired.clone(),
                });
            } else {
                self.has_lost |= self.wants_reports;
            }
        }
    }

    /// Everything that changed since the last call, by trackpad.
    pub fn news(&mut self) -> Option<serde_json::Value> {
        let news: BTreeMap<_, _> = self.pads.iter().filter(|(_, pad)| pad.is_news).collect();
        let news = (!news.is_empty()).then(|| serde_json::json!(news));
        // An untouched one may be unplugged next.
        self.pads
            .retain(|_, pad| !pad.touches.is_empty() || pad.pressed.is_some());
        for pad in self.pads.values_mut() {
            pad.is_news = false;
            pad.fired.clear();
            pad.reports.clear();
        }
        news
    }

    /// Show no more touches, but still send the actions.
    pub fn lift(&mut self) {
        self.has_lost |= self.wants_reports;
        for pad in self.pads.values_mut() {
            pad.is_news = true;
            pad.touches.clear();
            pad.pressed = None;
        }
    }

    /// Forget everything not sent yet and show no more touches.
    pub fn lift_all(&mut self) {
        for pad in self.pads.values_mut() {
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
            at: 7,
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
            spot: None,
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
        assert!(pads.pads.is_empty());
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
    fn every_report_is_sent_to_who_wants_them() {
        let press = |at, pressure| Sample {
            at,
            ..sample(
                Some(vec![Touch {
                    id: 1,
                    pressure,
                    spot: Some([5, 9, 7, -1]),
                }]),
                Some("click"),
            )
        };
        let mut pads = Pads::default();
        pads.set_wants_reports(true);
        // The same pressure again, and an action without news from the pad.
        let fired = Fired {
            key: "click.click_1".into(),
            action: "left".into(),
        };
        let action = Sample {
            at: 30,
            fired: vec![fired.clone()],
            ..sample(None, Some("click"))
        };
        pads.add(&[press(10, Some(40)), press(20, Some(40)), action]);
        let news = pads.news().unwrap();
        let now = json!([{ "id": 1, "pressure": 40 }]);
        assert_eq!(news["hidraw4"]["touches"], now, "a spot only in reports");
        let report = |at: u64, fired: &[Fired]| {
            // An action without news from the pad has no spot of its own.
            let touches = match fired {
                [] => json!([{ "id": 1, "pressure": 40, "spot": [5, 9, 7, -1] }]),
                _ => json!([{ "id": 1, "pressure": 40 }]),
            };
            json!({ "at": at, "touches": touches, "pressed": "click", "fired": fired })
        };
        assert_eq!(
            news["hidraw4"]["reports"],
            json!([report(10, &[]), report(20, &[]), report(30, &[fired])])
        );
        pads.add(&[press(40, Some(40))]);
        assert_eq!(
            pads.news().unwrap()["hidraw4"]["reports"],
            json!([report(40, &[])])
        );
        assert!(!pads.take_lost());
        // An app that does not read misses some, and is told.
        pads.add(&vec![press(50, Some(40)); MAX_REPORTS + 1]);
        assert!(pads.take_lost() && !pads.take_lost());
        let news = pads.news().unwrap();
        assert_eq!(
            news["hidraw4"]["reports"].as_array().unwrap().len(),
            MAX_REPORTS
        );
        pads.lift();
        assert!(pads.take_lost());
        // A locked screen drops what was not sent.
        pads.add(&[press(60, Some(40))]);
        pads.lift_all();
        assert!(pads.news().unwrap()["hidraw4"].get("reports").is_none());
        pads.set_wants_reports(false);
        pads.add(&[press(70, Some(40))]);
        assert!(pads.news().unwrap()["hidraw4"].get("reports").is_none());
    }

    #[test]
    fn no_touch_outlives_a_lost_lift() {
        let touch = Touch {
            id: 1,
            pressure: None,
            spot: None,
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
            assert!(pads.pads.is_empty(), "{pads:?}");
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
