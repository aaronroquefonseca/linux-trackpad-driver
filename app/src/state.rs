//! What is on screen: the trackpads, the chosen one, and the settings.

use crate::demo;
use crate::press::{Feel, Press};
use crate::settings::{Scope, Settings, Value};
use crate::trackpad::{Finish, Trackpad};
use std::collections::{HashMap, HashSet};

pub struct State {
    pub pads: Vec<Trackpad>,
    connected: HashSet<&'static str>,
    current: usize,
    pub scope: Scope,
    pub settings: Settings,
    pub press: Press,
    finishes: HashMap<&'static str, Finish>,
    /// The number of fingers shown on the Actions page.
    pub fingers: u8,
    /// The setting being touched, to point at it in a picture.
    pub highlight: &'static str,
    /// The window is too narrow for things side by side.
    pub narrow: bool,
}

impl State {
    pub fn demo() -> Self {
        let mut state = State {
            pads: demo::trackpads(),
            connected: demo::CONNECTED.into(),
            current: 0,
            scope: Scope::All,
            settings: demo::settings(),
            press: Press::default(),
            finishes: [("magic-usb-c", Finish::Black)].into(),
            fingers: 1,
            highlight: "",
            narrow: false,
        };
        state.press.show_example(&state.feel());
        state
    }

    pub fn pad(&self) -> &Trackpad {
        &self.pads[self.current]
    }

    pub fn is_connected(&self, pad: &Trackpad) -> bool {
        self.connected.contains(pad.id)
    }

    pub fn connected(&self) -> impl Iterator<Item = &Trackpad> {
        self.pads.iter().filter(|p| self.is_connected(p))
    }

    pub fn select(&mut self, id: &str) {
        let Some(i) = self.pads.iter().position(|p| p.id == id) else {
            return;
        };
        if i == self.current {
            return;
        }
        self.current = i;
        self.fingers = self.fingers.min(self.pad().fingers);
        self.press.forget(&self.feel());
    }

    /// Plugs a trackpad in or out. The last one stays.
    pub fn connect(&mut self, id: &'static str, on: bool) {
        if on {
            self.connected.insert(id);
        } else if self.connected.len() > 1 {
            self.connected.remove(id);
            if self.pad().id == id {
                let next = self.connected().next().map(|p| p.id);
                next.into_iter().for_each(|id| self.select(id));
            }
        }
        if self.connected.len() == 1 {
            self.scope = Scope::All;
        }
    }

    pub fn finish(&self, pad: &Trackpad) -> Finish {
        let first = pad.model.finishes().first().copied();
        *self
            .finishes
            .get(pad.id)
            .unwrap_or(&first.unwrap_or(Finish::White))
    }

    pub fn set_finish(&mut self, finish: Finish) {
        self.finishes.insert(self.pad().id, finish);
    }

    pub fn feel(&self) -> Feel {
        Feel::of(self.pad(), &self.settings)
    }

    /// Whether the driver handles this trackpad, or Linux does by itself.
    pub fn is_on(&self, pad: &Trackpad) -> bool {
        self.settings.bool(pad, "enhanced_clicks")
            && (pad.model.is_magic()
                || self.settings.keys(pad, "touchpad.device") == pad.kernel_name)
    }

    pub fn set(&mut self, values: &[(&str, Value)]) -> Result<(), String> {
        let pad = self.pad().clone();
        self.settings.set(&pad, self.scope, values)?;
        self.press.show_example(&self.feel());
        Ok(())
    }

    /// The connected trackpads a change to `key` reaches.
    pub fn reach(&self, key: &str) -> Vec<&Trackpad> {
        match self.scope {
            Scope::ThisOne => vec![self.pad()],
            Scope::All => self
                .connected()
                .filter(|p| p.id == self.pad().id || !self.settings.is_own(p, key))
                .filter(|p| p.supports(key) && self.is_on(p))
                .collect(),
        }
    }

    /// Says which trackpads a page's settings reach; none with one trackpad.
    pub fn reach_text(&self, key: &str) -> Option<String> {
        if self.connected().count() < 2 {
            return None;
        }
        let names: Vec<_> = self.reach(key).iter().map(|p| p.name).collect();
        let list = match names.as_slice() {
            [] => return None,
            [one] => format!("only to {one}"),
            all if all.len() == self.connected().count() => "to all your trackpads".into(),
            [first @ .., last] => format!("to {} and {last}", first.join(", ")),
        };
        Some(format!("Changes here apply {list}."))
    }

    /// Names a trackpad that is on but has no way left to do a left click.
    pub fn without_left_click(&self) -> Option<&'static str> {
        let s = &self.settings;
        let clicks = |p: &&Trackpad| {
            (1..=p.fingers).any(|n| {
                let force = Feel::of(p, s).force.is_some();
                s.keys(p, &format!("click.click_{n}")) == "left"
                    || (force && s.keys(p, &format!("force.force_{n}")) == "left")
            })
        };
        self.connected()
            .filter(|p| self.is_on(p))
            .find(|p| !clicks(p))
            .map(|p| p.name)
    }

    /// The finger count whose action runs, and the count Linux sees.
    pub fn spoofed(&self, level: &str, n: u8) -> (u8, u8) {
        let pad = self.pad();
        let seen = match self.settings.int(pad, &format!("spoof.{level}.{n}")) {
            0 => n,
            seen => seen as u8,
        };
        if self.settings.bool(pad, "spoof.actions_follow_spoof") {
            (seen, seen)
        } else {
            (n, seen)
        }
    }

    pub fn action(&self, level: &str, n: u8) -> &str {
        let n = self.spoofed(level, n).0;
        self.settings
            .keys(self.pad(), &format!("{level}.{level}_{n}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reach_names_only_trackpads_that_change() {
        let mut s = State::demo();
        let text = |s: &State, key| s.reach_text(key).unwrap();
        assert_eq!(
            text(&s, "pointer.speed"),
            "Changes here apply to all your trackpads."
        );
        assert_eq!(
            text(&s, "click.sensitivity"),
            "Changes here apply to Magic Trackpad and Magic Trackpad 2."
        );
        s.scope = Scope::ThisOne;
        s.set(&[("pointer.speed", Value::Int(50))]).unwrap();
        assert_eq!(
            text(&s, "pointer.speed"),
            "Changes here apply only to Magic Trackpad."
        );
        s.select("laptop");
        s.scope = Scope::All;
        assert_eq!(
            text(&s, "pointer.speed"),
            "Changes here apply to Magic Trackpad 2 and Laptop touchpad."
        );
    }

    #[test]
    fn unplugging_moves_on_and_drops_the_scope() {
        let mut s = State::demo();
        s.scope = Scope::ThisOne;
        s.fingers = 5;
        s.connect("magic-usb-c", false);
        assert_eq!(s.pad().id, "magic-lightning");
        s.connect("laptop", false);
        assert_eq!(s.scope, Scope::All);
        assert_eq!(s.reach_text("pointer.speed"), None);
        s.connect("magic-lightning", false);
        assert_eq!(s.connected().count(), 1);
    }

    #[test]
    fn losing_the_last_left_click_is_noticed_on_any_trackpad() {
        let mut s = State::demo();
        assert_eq!(s.without_left_click(), None);
        s.scope = Scope::ThisOne;
        let gone = [("click.click_1", Value::action("none"))];
        s.set(&gone).unwrap();
        assert_eq!(s.without_left_click(), Some("Magic Trackpad"));
        s.set(&[("click.click_3", Value::action("left"))]).unwrap();
        assert_eq!(s.without_left_click(), None);
        // A trackpad Linux handles by itself does not count.
        s.set(&[("click.click_3", Value::action("none"))]).unwrap();
        s.set(&[("enhanced_clicks", Value::Bool(false))]).unwrap();
        assert_eq!(s.without_left_click(), None);
    }

    #[test]
    fn spoofing_can_take_the_action_along() {
        let mut s = State::demo();
        assert_eq!(
            (s.spoofed("slide", 5), s.action("slide", 5)),
            ((5, 1), "super+left")
        );
        s.set(&[("spoof.actions_follow_spoof", Value::Bool(true))])
            .unwrap();
        assert_eq!(
            (s.spoofed("slide", 5), s.action("slide", 5)),
            ((1, 1), "none")
        );
    }
}
