//! What is on screen: the trackpads, the chosen one, and the settings.

use crate::demo;
use crate::press::{Feel, Press};
use crate::settings::{Scope, Settings, Value};
use crate::trackpad::{Finish, Told, Trackpad};
use std::collections::{HashMap, HashSet};

pub struct State {
    /// Those there are to show. Empty until the driver tells.
    pub pads: Vec<Trackpad>,
    /// The ones that are plugged in, for the examples.
    connected: Option<HashSet<String>>,
    current: usize,
    pub scope: Scope,
    pub settings: Settings,
    pub press: Press,
    finishes: HashMap<String, Finish>,
    /// The number of fingers shown on the Actions page.
    pub fingers: u8,
    /// The setting being touched, to point at it in a picture.
    pub highlight: &'static str,
    /// The window is too narrow for things side by side.
    pub narrow: bool,
}

impl State {
    pub fn new(pads: Vec<Trackpad>, settings: Settings) -> Self {
        State {
            pads,
            connected: None,
            current: 0,
            scope: Scope::All,
            settings,
            press: Press::default(),
            finishes: HashMap::new(),
            fingers: 1,
            highlight: "",
            narrow: false,
        }
    }

    pub fn demo() -> Self {
        let mut state = State::new(demo::trackpads(), demo::settings());
        state.connected = Some(demo::CONNECTED.map(String::from).into());
        state.press.show_example(&state.feel());
        state
    }

    pub fn is_demo(&self) -> bool {
        self.connected.is_some()
    }

    /// Takes over what the driver says is connected.
    pub fn update_pads(&mut self, mut pads: Vec<Trackpad>) {
        for pad in &mut pads {
            // Unknown while the driver takes it over again.
            let known = self.pads.iter().find(|p| p.id == pad.id);
            if let Some(known) = known.filter(|_| pad.native.is_some()) {
                (pad.size_mm, pad.pressure) = (known.size_mm, known.pressure);
            }
        }
        let shown = self.pads.get(self.current).map(|p| p.id.clone());
        self.pads = pads;
        let at = self.pads.iter().position(|p| Some(&p.id) == shown.as_ref());
        self.current = at.unwrap_or(0);
        if self.pads.len() < 2 {
            self.scope = Scope::All;
        }
        if at.is_none() && !self.pads.is_empty() {
            self.fingers = self.fingers.min(self.pad().fingers);
            self.press.forget(&self.feel());
        }
    }

    pub fn pad(&self) -> &Trackpad {
        &self.pads[self.current]
    }

    pub fn is_connected(&self, pad: &Trackpad) -> bool {
        let connected = self.connected.as_ref();
        connected.is_none_or(|c| c.contains(&pad.id))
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

    /// Plugs an example in or out. The last one stays.
    pub fn connect(&mut self, id: &str, on: bool) {
        let Some(connected) = &mut self.connected else {
            return;
        };
        if on {
            connected.insert(id.into());
        } else if connected.len() > 1 {
            connected.remove(id);
        }
        if connected.len() == 1 {
            self.scope = Scope::All;
        }
        if !self.is_connected(self.pad()) {
            let next = self.connected().next().map(|p| p.id.clone());
            next.into_iter().for_each(|id| self.select(&id));
        }
    }

    /// By id, because a page keeps an old copy of the trackpad, and it tells its
    /// color a moment after it connects.
    pub fn finish(&self, id: &str) -> Finish {
        if let Some(picked) = self.finishes.get(id) {
            return *picked;
        }
        match self.pads.iter().find(|p| p.id == id) {
            Some(pad) => match pad.color {
                Told::Known(finish) => finish,
                _ => *pad.model.finishes().first().unwrap_or(&Finish::White),
            },
            None => Finish::White,
        }
    }

    pub fn finishes(&self) -> &HashMap<String, Finish> {
        &self.finishes
    }

    pub fn set_finish(&mut self, id: String, finish: Finish) {
        self.finishes.insert(id, finish);
    }

    pub fn feel(&self) -> Feel {
        let mut feel = Feel::of(self.pad(), &self.settings);
        // Without an action there is no force click that could end the click
        // or come without it.
        let has_force = self.action_on(self.pad(), "force", self.press.fingers()) != "none";
        feel.force_ends_click &= has_force;
        feel.direct = feel.direct.filter(|_| has_force);
        feel
    }

    /// Whether the driver handles this trackpad, or Linux does by itself.
    pub fn is_on(&self, pad: &Trackpad) -> bool {
        let selected = match self.settings.keys(pad, "touchpad.device") {
            "" => false,
            "auto" => pad.connection == "Built in",
            name => name == pad.kernel_name,
        };
        self.settings.bool(pad, "enhanced_clicks")
            && !pad.is_unsupported()
            && (pad.model.is_magic() || selected)
    }

    pub fn set(&mut self, values: &[(&str, Value)]) -> Result<(), String> {
        let pad = self.pad().clone();
        self.settings.set(&pad, self.scope, values)?;
        self.press.show_example(&self.feel());
        Ok(())
    }

    /// Other connected trackpads that keep their own value for `key`.
    pub fn holders(&self, keys: &[&str]) -> Vec<Trackpad> {
        let others = self.connected().filter(|p| p.id != self.pad().id);
        others
            .filter(|p| keys.iter().any(|key| self.settings.is_own(p, key)))
            .cloned()
            .collect()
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
        let names: Vec<_> = self.reach(key).iter().map(|p| p.title()).collect();
        Some(match names.as_slice() {
            [] => return None,
            [one] => tr!("Changes here apply only to {trackpad}.", trackpad = one),
            all if all.len() == self.connected().count() => {
                tr!("Changes here apply to all your trackpads.").into()
            }
            [first @ .., last] => tr!(
                "Changes here apply to {trackpads} and {last}.",
                trackpads = first.join(tr!(", ")),
                last = last
            ),
        })
    }

    /// The trackpads that are on but have no way left to do a left click.
    pub fn without_left_click(&self) -> Vec<Trackpad> {
        let clicks = |p: &Trackpad| {
            let has_force = Feel::of(p, &self.settings).force.is_some();
            (1..=p.fingers).any(|n| {
                let is_left = |level| self.action_on(p, level, n) == "left";
                is_left("click") || (has_force && is_left("force"))
            })
        };
        let on = self.connected().filter(|p| self.is_on(p));
        on.filter(|p| !clicks(p)).cloned().collect()
    }

    /// The finger count whose action runs, and the count Linux sees.
    pub fn spoofed(&self, level: &str, n: u8) -> (u8, u8) {
        self.spoofed_on(self.pad(), level, n)
    }

    fn spoofed_on(&self, pad: &Trackpad, level: &str, n: u8) -> (u8, u8) {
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
        self.action_on(self.pad(), level, n)
    }

    pub fn force_transition_key(&self, fingers: u8) -> Option<&'static str> {
        const KEYS: [&str; 5] = [
            "force.transitions.1",
            "force.transitions.2",
            "force.transitions.3",
            "force.transitions.4",
            "force.transitions.5",
        ];
        let (binding, _) = self.spoofed("force", fingers);
        KEYS.get(usize::from(binding.checked_sub(1)?))
            .copied()
            .filter(|key| self.pad().supports(key))
    }

    pub fn force_transition_mode(&self, fingers: u8) -> &str {
        match self
            .force_transition_key(fingers)
            .map(|key| self.settings.keys(self.pad(), key))
        {
            None | Some("default") => self.settings.keys(self.pad(), "force.transition_mode"),
            Some(mode) => mode,
        }
    }

    fn action_on(&self, pad: &Trackpad, level: &str, n: u8) -> &str {
        let n = self.spoofed_on(pad, level, n).0;
        self.settings.keys(pad, &format!("{level}.{level}_{n}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn force_transition_uses_the_selected_binding_or_the_default() {
        let mut s = State::demo();
        s.set(&[
            ("force.transition_mode", Value::text("cut")),
            ("force.transitions.1", Value::text("continuous")),
            ("spoof.force.2", Value::Int(1)),
        ])
        .unwrap();
        assert_eq!(s.force_transition_mode(1), "continuous");
        assert_eq!(s.force_transition_mode(2), "cut");
        s.set(&[("spoof.actions_follow_spoof", Value::Bool(true))])
            .unwrap();
        assert_eq!(s.force_transition_key(2), Some("force.transitions.1"));
        assert_eq!(s.force_transition_mode(2), "continuous");
        s.set(&[("force.transitions.1", Value::text("default"))])
            .unwrap();
        assert_eq!(s.force_transition_mode(1), "cut");

        s.pads[s.current].used.remove("force.transitions.1");
        assert_eq!(s.force_transition_key(1), None, "older driver");
        assert_eq!(s.force_transition_mode(1), "cut");
    }

    #[test]
    fn a_picked_color_wins_over_what_the_trackpad_says() {
        let mut s = State::demo();
        let id = s.pad().id.clone();
        for (number, shown) in [
            (None, Finish::White),
            (Some(0), Finish::White),
            (Some(34), Finish::Black),
        ] {
            s.pads[s.current].color = Told::from_number(number);
            assert_eq!(s.finish(&id), shown);
        }
        s.set_finish(id.clone(), Finish::White);
        assert_eq!(s.finish(&id), Finish::White);
    }

    #[test]
    fn external_touchpads_require_selection_by_name() {
        let mut s = State::demo();
        s.select("laptop");
        s.scope = Scope::All;
        s.set(&[("touchpad.device", Value::text("auto"))]).unwrap();
        assert!(s.is_on(s.pad()));
        let mut external = s.pad().clone();
        external.connection = "USB";
        external.kernel_name = "USB Touchpad".into();
        assert!(!s.is_on(&external));
        s.set(&[("touchpad.device", Value::text(&external.kernel_name))])
            .unwrap();
        assert!(s.is_on(&external));
        assert!(!s.is_on(s.pad()));
    }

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
        let names = |s: &State| -> Vec<String> {
            let lost = s.without_left_click().into_iter();
            lost.map(|p| p.name).collect()
        };
        assert_eq!(names(&s), [""; 0]);
        s.scope = Scope::ThisOne;
        let gone = [("click.click_1", Value::action("none"))];
        s.set(&gone).unwrap();
        assert_eq!(names(&s), ["Magic Trackpad"]);
        s.set(&[("click.click_3", Value::action("left"))]).unwrap();
        assert_eq!(names(&s), [""; 0]);
        // Three fingers now do what one finger does, which is nothing.
        let follow = [
            ("spoof.click.3", Value::Int(1)),
            ("spoof.actions_follow_spoof", Value::Bool(true)),
        ];
        s.set(&follow).unwrap();
        assert_eq!(names(&s), ["Magic Trackpad"]);
        s.set(&[("spoof.actions_follow_spoof", Value::Bool(false))])
            .unwrap();
        // A trackpad Linux handles by itself does not count.
        s.set(&[("click.click_3", Value::action("none"))]).unwrap();
        s.set(&[("enhanced_clicks", Value::Bool(false))]).unwrap();
        assert_eq!(names(&s), [""; 0]);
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

    #[test]
    fn the_shown_trackpad_stays_while_others_come_and_go() {
        let all = demo::trackpads();
        let mut s = State::new(vec![], demo::settings());
        s.update_pads(all[..2].to_vec());
        s.select("magic-lightning");
        s.scope = Scope::ThisOne;
        s.update_pads(all[1..].to_vec());
        assert_eq!(
            (s.pad().id.as_str(), s.scope),
            ("magic-lightning", Scope::ThisOne)
        );
        s.update_pads(vec![all[4].clone()]);
        assert_eq!(
            (s.pad().id.as_str(), s.scope),
            ("laptop-haptic", Scope::All)
        );
        // While the driver takes it over again, its range is unknown.
        let mut again = all[4].clone();
        again.pressure = crate::trackpad::Pressure::Own {
            max: 255,
            unit: "",
            default: (0, 0),
        };
        again.native = Some(crate::trackpad::Native {
            unsupported: false,
            detail: String::new(),
        });
        s.update_pads(vec![again]);
        assert_eq!(s.pad().pressure, all[4].pressure);
        s.update_pads(vec![]);
        assert_eq!(s.connected().count(), 0);
    }

    #[test]
    fn a_change_for_all_names_who_keeps_their_own() {
        let mut s = State::demo();
        s.scope = Scope::ThisOne;
        s.set(&[("pointer.speed", Value::Int(50))]).unwrap();
        assert!(s.holders(&["pointer.speed"]).is_empty());
        s.select("laptop");
        assert_eq!(s.holders(&["pointer.speed"])[0].id, "magic-usb-c");
        // Not only the first of several.
        let both = ["click.margin", "pointer.speed"];
        assert_eq!(s.holders(&both)[0].id, "magic-usb-c");
    }

    #[test]
    fn only_a_force_click_with_an_action_ends_the_click() {
        let mut s = State::demo();
        let none = ("force.force_2", Value::action("none"));
        s.set(&[("force.release_mode", Value::text("all")), none])
            .unwrap();
        assert!(s.feel().force_ends_click);
        let feel = s.feel();
        s.press.touch(2, Some(20.), None, &feel);
        assert!(!s.feel().force_ends_click);
        // Lifting one finger after the other does not change what it was.
        s.press.touch(1, Some(20.), None, &feel);
        s.press.touch(0, None, None, &feel);
        assert!(!s.feel().force_ends_click);
        s.press.touch(1, Some(20.), None, &feel);
        assert!(s.feel().force_ends_click);
    }
}
