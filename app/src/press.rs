//! From pressure to clicks: the same steps the driver takes, so the picture
//! can show what a press does.

use crate::settings::{Settings, Value};
use crate::trackpad::{Pressure, Trackpad};

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Buzz {
    /// 0 to 1.
    pub strength: f64,
    pub soft: bool,
}

/// How a press works on one trackpad, in that pad's own pressure units.
#[derive(Clone, PartialEq, Debug)]
pub struct Feel {
    pub max: f64,
    pub unit: &'static str,
    pub click: f64,
    pub release: f64,
    pub force: Option<f64>,
    /// Where a press that goes straight to a force click gets there.
    pub direct: Option<f64>,
    /// The lowest pressure at which the force level can end.
    force_floor: f64,
    pub click_buzz: Option<Buzz>,
    pub force_buzz: Option<Buzz>,
    /// Lifting less than this many ms after a force click ended is one release,
    /// with one buzz. `None` = always two.
    pub one_release_ms: Option<f64>,
    /// The end of a force click ends the click too.
    pub force_ends_click: bool,
    /// The pad's own switch clicks: no pressure is known.
    pub switch: bool,
}

impl Feel {
    pub fn of(pad: &Trackpad, s: &Settings) -> Feel {
        let int = |key| s.int(pad, key) as f64;
        let buzz = |strength: f64, soft| (strength > 0.).then_some(Buzz { strength, soft });
        let one_release_ms = s
            .bool(pad, "haptics.single_release_haptic")
            .then(|| int("haptics.single_release_ms"));
        let force_ends_click = s.keys(pad, "force.release_mode") == "all";
        match pad.pressure {
            Pressure::Magic => {
                let (click, margin) = (int("click.sensitivity"), int("click.margin"));
                let force = click + int("force.force_offset");
                let strength = int("haptics.haptic");
                let force_strength = match s.get(pad, "haptics.force_haptic") {
                    Value::Int(v) => *v as f64,
                    _ => strength,
                };
                let soft = |key| s.bool(pad, key);
                let force = (force > click && force <= 253.).then_some(force);
                let direct =
                    (int("force.direct_rise") > 0.).then(|| click + int("force.direct_offset"));
                Feel {
                    max: 253.,
                    unit: "",
                    click,
                    release: (click - margin).max(1.),
                    force,
                    direct: force.zip(direct).map(|(force, direct)| force.min(direct)),
                    force_floor: (click - margin).max(1.) + 1.,
                    click_buzz: buzz(strength / 255., soft("haptics.quiet_click")),
                    force_buzz: buzz(force_strength / 255., soft("haptics.force_quiet_click")),
                    one_release_ms,
                    force_ends_click,
                    switch: false,
                }
            }
            Pressure::Own { max, unit, default } => {
                let set = int("touchpad.press_pressure");
                let (click, release) = if set > 0. {
                    (set, int("touchpad.release_pressure"))
                } else {
                    (default.0 as f64, default.1 as f64)
                };
                if click == 0. {
                    return Feel::switch();
                }
                let force = int("touchpad.force_pressure");
                let strength = if pad.buzz {
                    int("touchpad.haptic_strength") / 100.
                } else {
                    0.
                };
                Feel {
                    max: max as f64,
                    unit,
                    click,
                    release,
                    force: (force > click).then_some(force),
                    direct: None,
                    force_floor: click,
                    click_buzz: buzz(strength, false),
                    force_buzz: buzz(strength, false),
                    one_release_ms,
                    force_ends_click,
                    switch: false,
                }
            }
            Pressure::None => Feel::switch(),
        }
    }

    fn switch() -> Feel {
        Feel {
            max: 100.,
            unit: "",
            click: 25.,
            release: 22.,
            force: None,
            direct: None,
            force_floor: 25.,
            click_buzz: None,
            force_buzz: None,
            one_release_ms: None,
            force_ends_click: false,
            switch: true,
        }
    }

    /// Where the force level ends.
    fn force_release(&self, force: f64) -> f64 {
        (force - (self.click - self.release)).max(self.force_floor)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Event {
    Click,
    Force,
    /// Back from force to click.
    Ease,
    Release,
}

#[derive(Clone, Copy, PartialEq, Default, Debug)]
pub struct Level {
    pub click: bool,
    pub force: bool,
    /// When the buzz for easing off a force click played.
    eased_at: Option<f64>,
    /// The click ended with the force click, but the finger still presses.
    pub ended: bool,
}

impl Level {
    /// Moves to pressure `p` at `now` ms and returns what happened, with its
    /// buzz.
    pub fn step(&mut self, (now, p, kept): Sample, feel: &Feel) -> Vec<(Event, Option<Buzz>)> {
        let mut out = vec![];
        let (was_down, was_forced) = (self.click, self.force);
        self.ended &= p > feel.release;
        if !self.click && !self.ended && !kept && p >= feel.click {
            *self = Level {
                click: true,
                ..Default::default()
            };
            out.push((Event::Click, feel.click_buzz));
        }
        let force = match kept && !self.click && !self.ended {
            true => feel.direct.or(feel.force),
            false => feel.force,
        };
        if let Some(force) = force {
            if !self.force && p >= force {
                self.force = true;
                out.push((Event::Force, feel.force_buzz));
            }
        }
        if was_forced
            && feel
                .direct
                .filter(|_| !self.click)
                .or(feel.force)
                .is_none_or(|f| p <= feel.force_release(f) || p <= feel.release)
        {
            self.force = false;
            // Without a click there is none to go back to.
            if feel.force_ends_click || !self.click {
                let click_buzz = feel.click_buzz.filter(|_| self.click);
                out.push((Event::Release, feel.force_buzz.or(click_buzz)));
                (self.click, self.ended) = (false, p > feel.release);
            } else {
                self.eased_at = feel.force_buzz.map(|_| now);
                out.push((Event::Ease, feel.force_buzz));
            }
        }
        if was_down && self.click && p <= feel.release {
            self.click = false;
            let eased = self.eased_at.zip(feel.one_release_ms);
            let played = eased.is_some_and(|(at, quick)| now - at < quick);
            out.push((Event::Release, feel.click_buzz.filter(|_| !played)));
        }
        out
    }
}

/// One recorded moment: milliseconds, pressure, and whether the driver keeps
/// the click back or has left it out.
pub type Sample = (f64, f64, bool);

/// How long the picture's line reaches back.
pub const WINDOW_MS: f64 = 2900.;

/// The press on screen: on the trackpad, held in the picture, replayed, or an
/// example.
#[derive(Default)]
pub struct Press {
    pub pressure: f64,
    pub level: Level,
    pub trace: Vec<Sample>,
    /// The level just before the trace, which only reaches back so far.
    pub before: Level,
    pub time: f64,
    pub peak: f64,
    /// The line is the user's own press, not the example.
    pub mine: bool,
    pub held: bool,
    pub target: f64,
    /// What the trackpad reported since the last frame.
    reported: Vec<Sample>,
    /// The last part of a [`Sample`].
    kept: bool,
    /// Between the trackpad's clock and `time`, once it reported in this touch.
    clock: Option<f64>,
    /// How many fingers touch the trackpad.
    pub touching: u8,
    /// The most that touched it in this press. 0 for the example.
    most: u8,
    /// The trackpad has a press held, as the driver sees it.
    pub pressed: bool,
    tapped: bool,
    replay: Option<(Vec<Sample>, f64)>,
    idle: f64,
}

/// How late a report may show before the line catches up with it.
const LATE_MS: f64 = 40.;
/// How long the line keeps running after a press ends.
const TAIL_MS: f64 = 700.;

impl Press {
    /// A new press by the user. Goes on with the line of the last one.
    fn begin(&mut self) {
        if !self.mine || self.idle >= TAIL_MS || self.replay.is_some() {
            self.trace.clear();
            self.time = 0.;
            (self.level, self.before) = Default::default();
            self.pressure = 0.;
        }
        self.replay = None;
        self.reported.clear();
        self.clock = None;
        self.tapped = false;
        self.mine = true;
        self.idle = 0.;
        self.peak = 0.;
        self.most = 0;
        self.kept = false;
    }

    /// How many fingers press.
    pub fn fingers(&self) -> u8 {
        self.most.max(1)
    }

    /// Follows the trackpad: how many fingers, how hard the hardest one
    /// presses, and the level the driver has it at. Returns the number of
    /// fingers when several start a press. Without a press they may only scroll
    /// or swipe, and one finger also clicks things in the window.
    pub fn touch(
        &mut self,
        fingers: u8,
        pressure: Option<f64>,
        pressed: Option<&str>,
        feel: &Feel,
    ) -> Option<u8> {
        if fingers > 0 && self.touching == 0 {
            self.held = false;
            self.begin();
        }
        self.touching = fingers;
        self.most = self.most.max(fingers);
        let was_pressed = self.pressed;
        self.pressed = matches!(pressed, Some("click" | "force"));
        let tries = fingers > 1 && self.pressed && !was_pressed;
        // Without a direct force click, a press this deep always clicked.
        self.kept = feel.direct.is_some()
            && match pressed {
                None => true,
                Some(level) => level == "force" && self.kept,
            };
        let force = match self.kept {
            true => feel.direct,
            false => feel.force,
        };
        // A peak between two messages is only seen by the driver.
        let least = match pressed {
            Some("force") => force.unwrap_or(feel.click),
            Some("click") if !self.level.click => feel.click,
            Some("click") => feel.release + feel.max * 0.002,
            _ => 0.,
        };
        // A pad without pressure only tells that it is touched or clicked.
        let resting = feel.release * 0.4;
        let pressing = if self.pressed {
            feel.click * 1.6
        } else {
            resting
        };
        let pressure = pressure.unwrap_or(pressing);
        self.target = pressure.max(least).min(feel.max);
        tries.then_some(fingers)
    }

    /// Keeps where `touch` got for the line, with its time in ms.
    pub fn report(&mut self, at: f64) {
        if self.touching > 0 {
            self.reported.push((at, self.target, self.kept));
        }
    }

    pub fn hold(&mut self, feel: &Feel) {
        // A click on the picture made with the trackpad shows by itself.
        if self.touching > 0 {
            return;
        }
        self.begin();
        self.held = true;
        // Enough to click, but not to force click by accident.
        let to_force = feel.force.unwrap_or(feel.max) - feel.click;
        self.target = feel.click + (to_force * 0.4).min(feel.click * 0.8 + feel.max * 0.02);
        self.trace.push((self.time, 0., false));
    }

    pub fn release(&mut self) {
        if !self.held {
            return;
        }
        self.held = false;
        // A quick tap with the mouse means a click, so it gets that far.
        self.tapped = self.target > self.peak && !self.level.click;
    }

    pub fn replaying(&self) -> bool {
        self.replay.is_some()
    }

    /// Shows the example press for these settings, unless the user made one.
    pub fn show_example(&mut self, feel: &Feel) {
        if self.mine || self.held || self.touching > 0 || self.replay.is_some() {
            return;
        }
        self.trace = example(feel);
        self.time = self.trace.last().map_or(0., |s| s.0);
        self.peak = self.trace.iter().fold(0., |m, s| m.max(s.1));
        self.idle = TAIL_MS;
    }

    pub fn forget(&mut self, feel: &Feel) {
        *self = Press::default();
        self.show_example(feel);
    }

    pub fn play(&mut self) {
        let source = match self.replay.take() {
            Some((source, _)) => source,
            None => {
                let pressed = |s: &&Sample| s.1 > 0.;
                let start = self.trace.iter().find(pressed).map_or(0., |s| s.0) - 120.;
                let end = self.trace.iter().rfind(pressed).map_or(0., |s| s.0) + 620.;
                let part = self.trace.iter().filter(|s| (start..=end).contains(&s.0));
                part.map(|s| (s.0 - start, s.1, s.2)).collect()
            }
        };
        self.replay = Some((source, 0.));
        self.reported.clear();
        self.trace.clear();
        self.time = 0.;
        self.pressure = 0.;
        self.peak = 0.;
        (self.level, self.before) = Default::default();
    }

    /// Advances by `dt` ms. None when nothing moves.
    pub fn advance(&mut self, dt: f64, feel: &Feel) -> Option<Vec<(Event, Option<Buzz>)>> {
        let mut events = vec![];
        let reported = std::mem::take(&mut self.reported);
        let last = reported.last().copied();
        if let Some((at, ..)) = last {
            let now = self.time + dt;
            let clock = self
                .clock
                .filter(|c| (now - LATE_MS..=now).contains(&(at + c)));
            let clock = *self.clock.insert(clock.unwrap_or(now - at));
            for (at, pressure, kept) in reported {
                let before = self.trace.last().map_or(0., |s| s.0);
                self.add(
                    ((at + clock).max(before), pressure, kept),
                    feel,
                    &mut events,
                );
            }
        }
        if let Some((source, at)) = &mut self.replay {
            *at += dt;
            match source.iter().find(|s| s.0 >= *at) {
                Some(sample) => (self.pressure, self.kept) = (sample.1, sample.2),
                None => {
                    self.replay = None;
                    self.pressure = 0.;
                    self.idle = TAIL_MS;
                }
            }
        } else if let Some((_, pressure, _)) = last {
            self.pressure = pressure;
        } else if self.touching > 0 {
            self.pressure = self.target;
        } else if self.held || self.tapped {
            self.pressure += (self.target - self.pressure) * (1. - (-dt / 95.).exp());
        } else if self.pressure > 0. {
            self.pressure *= (-dt / 45.).exp();
            if self.pressure < feel.max * 0.002 {
                self.pressure = 0.;
            }
        } else if self.idle < TAIL_MS && self.mine {
            self.idle += dt;
        } else {
            return None;
        }
        self.time += dt;
        // The next report brings the next point, not each frame until then.
        if last.is_none() && (self.touching == 0 || self.clock.is_none()) {
            self.add((self.time, self.pressure, self.kept), feel, &mut events);
        }
        let start = self.time - WINDOW_MS - 300.;
        let old = self.trace.iter().take_while(|s| s.0 < start).count();
        for sample in self.trace.drain(..old) {
            self.before.step(sample, feel);
        }
        self.tapped &= !self.level.click && self.target >= feel.click;
        Some(events)
    }

    fn add(&mut self, sample: Sample, feel: &Feel, events: &mut Vec<(Event, Option<Buzz>)>) {
        self.trace.push(sample);
        self.peak = self.peak.max(sample.1);
        events.extend(self.level.step(sample, feel));
    }
}

/// A press that rests, clicks, force clicks if it can, and lets go.
fn example(feel: &Feel) -> Vec<Sample> {
    let rest = feel.release * 0.3;
    let (click, deep) = match feel.force {
        Some(f) => (
            feel.click + (f - feel.click) * 0.38,
            f + (feel.max - f) * 0.2,
        ),
        None => {
            let p = (feel.click * 1.7 + feel.max * 0.02).min(feel.max);
            (p, p)
        }
    };
    let straight = [
        (0., 0.),
        (150., rest),
        (560., rest),
        (720., deep),
        (1400., deep),
        (1580., 0.),
        (2760., 0.),
    ];
    let steps = [
        (0., 0.),
        (150., rest),
        (560., rest),
        (720., click),
        (1050., click),
        (1230., deep),
        (1680., deep),
        (1860., 0.),
        (2760., 0.),
    ];
    let points = match feel.direct {
        Some(_) => &straight[..],
        None => &steps[..],
    };
    let mut out = vec![];
    for pair in points.windows(2) {
        let ((t0, a), (t1, b)) = (pair[0], pair[1]);
        let mut t = t0;
        while t < t1 {
            let f = (t - t0) / (t1 - t0);
            let pressure = a + (b - a) * f * f * (3. - 2. * f);
            out.push((t, pressure, feel.direct.is_some()));
            t += 10.;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::demo;
    use crate::settings::Scope;

    /// What happens and whether it buzzes, with 149 ms between the pressures.
    fn events(feel: &Feel, path: &[f64]) -> Vec<(Event, bool)> {
        let mut level = Level::default();
        path.iter()
            .enumerate()
            .flat_map(|(i, p)| level.step((i as f64 * 149., *p, false), feel))
            .map(|(e, b)| (e, b.is_some()))
            .collect()
    }

    #[test]
    fn magic_press_goes_through_every_level() {
        let (pads, mut s) = (demo::trackpads(), demo::settings());
        let feel = Feel::of(&pads[0], &s);
        assert_eq!((feel.click, feel.force), (30., Some(160.)));
        let path = [10., 40., 200., 40., 0.];
        use Event::*;
        assert_eq!(
            events(&feel, &path),
            [(Click, true), (Force, true), (Ease, true), (Release, false)]
        );
        // Straight up is one release, a pause on the way makes it two.
        assert_eq!(
            events(&feel, &[200., 0.])[2..],
            [(Ease, true), (Release, false)]
        );
        let pause = [200., 40., 40., 0.];
        assert_eq!(events(&feel, &pause)[2..], [(Ease, true), (Release, true)]);
        // The example lets go in one go, so the setting shows in the picture.
        let last = |feel: &Feel| {
            let mut level = Level::default();
            let steps = example(feel).into_iter();
            steps.flat_map(|at| level.step(at, feel)).last()
        };
        assert_eq!(last(&feel), Some((Release, None)));
        let longer = [("haptics.single_release_ms", Value::Int(299))];
        s.set(&pads[0], Scope::All, &longer).unwrap();
        let feel = Feel::of(&pads[0], &s);
        assert_eq!(events(&feel, &pause)[2..], [(Ease, true), (Release, false)]);
        let twice = [("haptics.single_release_haptic", Value::Bool(false))];
        s.set(&pads[0], Scope::All, &twice).unwrap();
        let both = [(Ease, true), (Release, true)];
        let feel = Feel::of(&pads[0], &s);
        assert_eq!(events(&feel, &path)[2..], both);
        assert_eq!(last(&feel), Some((Release, feel.click_buzz)));
    }

    #[test]
    fn the_end_of_a_force_click_can_end_the_click_too() {
        let (pads, mut s) = (demo::trackpads(), demo::settings());
        use Event::*;
        let all = [("force.release_mode", Value::text("all"))];
        s.set(&pads[0], Scope::All, &all).unwrap();
        // The finger has to lift before the next click, but can push again.
        let path = [40., 200., 40., 40., 200., 40., 0., 40.];
        let mut expected = [
            (Click, true),
            (Force, true),
            (Release, true),
            (Force, true),
            (Release, true),
            (Click, true),
        ];
        assert_eq!(events(&Feel::of(&pads[0], &s), &path), expected);
        // Without a force buzz the click's plays, if there was a click.
        let quiet = [("haptics.force_haptic", Value::Int(0))];
        s.set(&pads[0], Scope::All, &quiet).unwrap();
        for i in [1, 3, 4] {
            expected[i].1 = false;
        }
        assert_eq!(events(&Feel::of(&pads[0], &s), &path), expected);
    }

    #[test]
    fn a_press_straight_to_a_force_click_shows_no_click() {
        let (pads, mut s) = (demo::trackpads(), demo::settings());
        let direct = [("force.direct_rise", Value::Int(15))];
        s.set(&pads[0], Scope::All, &direct).unwrap();
        let feel = Feel::of(&pads[0], &s);
        assert_eq!((feel.direct, feel.force), (Some(70.), Some(160.)));
        let run = |reports: &[(f64, Option<&str>)]| -> Vec<Event> {
            let mut press = Press::default();
            let mut events = vec![];
            for (i, (pressure, pressed)) in reports.iter().enumerate() {
                press.touch(1, Some(*pressure), *pressed, &feel);
                press.report(i as f64 * 11.);
                events.extend(press.advance(11., &feel).unwrap());
            }
            // Drawn from the line again, it is the same.
            let mut level = Level::default();
            let drawn = press.trace.iter().flat_map(|s| level.step(*s, &feel));
            assert!(drawn.eq(events.iter().copied()));
            events.into_iter().map(|e| e.0).collect()
        };
        let (click, force) = (Some("click"), Some("force"));
        use Event::*;
        // It ends well above the click, which does not come back.
        let straight = [
            (20., None),
            (45., None),
            (80., force),
            (120., force),
            (60., None),
            (5., None),
        ];
        assert_eq!(run(&straight), [Force, Release]);
        // Kept back, but then it was a click after all.
        let late = [(20., None), (45., None), (50., click), (10., None)];
        assert_eq!(run(&late), [Click, Release]);
        // A slow press goes through both, as always.
        let slow = [
            (20., None),
            (31., click),
            (100., click),
            (165., force),
            (80., click),
            (5., None),
        ];
        assert_eq!(run(&slow), [Click, Force, Ease, Release]);
        let mut level = Level::default();
        let shown = example(&feel)
            .into_iter()
            .flat_map(|at| level.step(at, &feel));
        assert_eq!(shown.map(|e| e.0).collect::<Vec<_>>(), [Force, Release]);
    }

    #[test]
    fn a_long_press_still_knows_that_its_click_ended() {
        let (pads, mut s) = (demo::trackpads(), demo::settings());
        let all = [("force.release_mode", Value::text("all"))];
        s.set(&pads[0], Scope::All, &all).unwrap();
        let feel = Feel::of(&pads[0], &s);
        let mut press = Press::default();
        for (pressure, pressed, steps) in [
            (200., Some("force"), 20),
            (100., None, 2 * WINDOW_MS as usize / 10),
        ] {
            press.touch(1, Some(pressure), pressed, &feel);
            (0..steps).for_each(|_| drop(press.advance(10., &feel)));
        }
        assert!(press.level.ended && press.before.ended);
        assert!(press.trace.iter().all(|s| s.1 == 100.));
    }

    #[test]
    fn a_force_click_ends_where_the_driver_ends_it() {
        let (pads, mut s) = (demo::trackpads(), demo::settings());
        use Event::*;
        // At the limit, not only below it.
        let feel = Feel::of(&pads[0], &s);
        assert_eq!(events(&feel, &[200., 156.]).len(), 2);
        assert_eq!(events(&feel, &[200., 155.])[2].0, Ease);
        // Not in the moment it starts.
        s.set(&pads[0], Scope::All, &[("click.margin", Value::Int(0))])
            .unwrap();
        assert_eq!(events(&Feel::of(&pads[0], &s), &[160.]).len(), 2);
        assert_eq!(events(&Feel::of(&pads[0], &s), &[30.]), [(Click, true)]);
        s.undo();
        // Never as low as where the click ends. Without a force buzz, the
        // click's one plays.
        let near = [
            ("force.force_offset", Value::Int(1)),
            ("haptics.force_haptic", Value::Int(0)),
        ];
        s.set(&pads[0], Scope::All, &near).unwrap();
        let feel = Feel::of(&pads[0], &s);
        assert_eq!(events(&feel, &[31., 27.]).len(), 2);
        let all = [
            (Click, true),
            (Force, false),
            (Ease, false),
            (Release, true),
        ];
        assert_eq!(events(&feel, &[31., 26., 0.]), all);
    }

    #[test]
    fn a_force_level_out_of_reach_is_off() {
        let (pads, mut s) = (demo::trackpads(), demo::settings());
        let deep = [("click.sensitivity", Value::Int(200))];
        s.set(&pads[0], Scope::All, &deep).unwrap();
        assert_eq!(Feel::of(&pads[0], &s).force, None);
    }

    #[test]
    fn other_pads_use_their_own_units() {
        let (pads, s) = (demo::trackpads(), demo::settings());
        let by_id = |id| pads.iter().find(|p| p.id == id).unwrap();
        assert!(Feel::of(by_id("laptop"), &s).switch);
        assert!(Feel::of(by_id("laptop-pressure"), &s).switch);
        let haptic = Feel::of(by_id("laptop-haptic"), &s);
        assert_eq!((haptic.click, haptic.release), (130., 105.));
        assert!(haptic.click_buzz.is_some() && !haptic.switch);
    }

    #[test]
    fn a_quick_tap_still_clicks() {
        let (pads, s) = (demo::trackpads(), demo::settings());
        let feel = Feel::of(&pads[0], &s);
        let mut press = Press::default();
        press.hold(&feel);
        press.advance(10., &feel);
        press.release();
        let steps = (0..200).filter_map(|_| press.advance(10., &feel));
        let events: Vec<_> = steps.flatten().map(|e| e.0).collect();
        assert_eq!(events, [Event::Click, Event::Release]);
    }

    #[test]
    fn a_held_press_clicks_without_forcing_and_can_be_replayed() {
        let (pads, s) = (demo::trackpads(), demo::settings());
        for pad in &pads {
            let feel = Feel::of(pad, &s);
            let mut press = Press::default();
            let run = |press: &mut Press, ms: usize| -> Vec<Event> {
                let steps = (0..ms / 10).filter_map(|_| press.advance(10., &feel));
                steps.flatten().map(|e| e.0).collect()
            };
            press.hold(&feel);
            assert_eq!(run(&mut press, 1000), [Event::Click], "{}", pad.id);
            press.release();
            assert_eq!(run(&mut press, 2000), [Event::Release]);
            press.play();
            assert_eq!(run(&mut press, 3000), [Event::Click, Event::Release]);
            assert!(press.advance(10., &feel).is_none());
        }
    }

    #[test]
    fn the_line_has_every_report_when_it_came() {
        let (pads, s) = (demo::trackpads(), demo::settings());
        let feel = Feel::of(&pads[0], &s);
        let mut press = Press::default();
        let report = |press: &mut Press, at, pressure, pressed| {
            press.touch((pressure > 0.) as u8, Some(pressure), pressed, &feel);
            press.report(at);
        };
        report(&mut press, 5000., 10., None);
        press.advance(16., &feel);
        // A click and its end, all in one frame.
        report(&mut press, 5009., 40., Some("click"));
        report(&mut press, 5018., 70., Some("click"));
        report(&mut press, 5027., 12., None);
        let events = press.advance(20., &feel).unwrap();
        let names: Vec<_> = events.into_iter().map(|e| e.0).collect();
        assert_eq!(names, [Event::Click, Event::Release]);
        let line = [(16., 10.), (18., 40.), (27., 70.), (36., 12.)].map(|s| (s.0, s.1, false));
        assert_eq!(press.trace, line);
        assert_eq!((press.time, press.peak), (36., 70.));
        // Never back in time, also when several come late, and nothing twice.
        report(&mut press, 5036., 13., None);
        report(&mut press, 5080., 14., None);
        press.advance(8., &feel);
        press.advance(8., &feel);
        assert_eq!(press.trace[4..], [(36., 13., false), (44., 14., false)]);
        // The finger lifted since: the line still gets to where it was.
        report(&mut press, 5090., 35., Some("click"));
        report(&mut press, 5099., 0., None);
        press.advance(8., &feel);
        assert_eq!(press.trace.last(), Some(&(54., 35., false)));
        assert_eq!((press.time, press.touching), (60., 0));
    }

    #[test]
    fn tells_which_number_of_fingers_the_user_tries() {
        let (pads, s) = (demo::trackpads(), demo::settings());
        let feel = Feel::of(&pads[0], &s);
        let mut press = Press::default();
        let mut touch = |fingers, pressed| press.touch(fingers, Some(10.), pressed, &feel);
        // Pointing, clicking, scrolling and swiping.
        assert_eq!(touch(1, None), None);
        assert_eq!(touch(1, Some("click")), None);
        assert_eq!(touch(2, None), None);
        assert_eq!(touch(4, None), None);
        assert_eq!(touch(3, Some("slide")), None);
        // Once for each press, however the fingers lift.
        assert_eq!(touch(3, Some("click")), Some(3));
        assert_eq!(touch(3, Some("force")), None);
        assert_eq!(touch(2, Some("click")), None);
        assert_eq!(touch(2, None), None);
        assert_eq!(touch(2, Some("click")), Some(2));
    }

    #[test]
    fn follows_the_trackpad_and_what_the_driver_saw() {
        let (pads, s) = (demo::trackpads(), demo::settings());
        let feel = Feel::of(&pads[0], &s);
        let mut press = Press::default();
        press.show_example(&feel);
        let mut step = |fingers, pressure, pressed| -> Vec<Event> {
            press.touch(fingers, pressure, pressed, &feel);
            // The mouse button this makes must not start another press.
            press.hold(&feel);
            press.release();
            let events = press.advance(16., &feel).unwrap();
            events.into_iter().map(|e| e.0).collect()
        };
        assert_eq!(step(1, Some(12.), None), []);
        assert_eq!(step(1, Some(28.), Some("click")), [Event::Click]);
        assert_eq!(step(1, Some(27.), Some("click")), []);
        assert_eq!(step(1, Some(150.), Some("force")), [Event::Force]);
        assert_eq!(step(1, Some(9.), None), [Event::Ease, Event::Release]);
        step(0, None, None);
        assert_eq!(press.touching, 0);
        while press.advance(16., &feel).is_some() {}
        assert_eq!(press.pressure, 0.);

        let feel = Feel::of(&pads[2], &s);
        let mut press = Press::default();
        press.touch(1, None, Some("click"), &feel);
        press.advance(16., &feel);
        assert!(press.level.click);
    }
}
