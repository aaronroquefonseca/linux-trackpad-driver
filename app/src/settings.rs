//! Settings in layers: defaults, then the system file, then the user's. In each
//! file, values for one trackpad win over those for all.

use crate::trackpad::Trackpad;
use serde::Deserialize;
use serde_json::Value as Json;
use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

/// Where `force.direct_rise` starts when it is turned on: what `docs/CONFIG.md` suggests to try.
pub const STRAIGHT: i64 = 15;

#[derive(Clone, PartialEq, Debug)]
pub enum Value {
    Int(i64),
    Bool(bool),
    Text(String),
    /// Key names joined by `+`, and an optional pause before the mouse button.
    Action(String, Option<i64>),
}

impl Value {
    pub fn text(s: &str) -> Self {
        Value::Text(s.into())
    }
    pub fn action(s: &str) -> Self {
        Value::Action(s.into(), None)
    }
}

#[derive(Clone, Debug)]
pub enum Rule {
    Bool,
    /// A number in the range, or one of the other values.
    Number(i64, i64, Vec<Value>),
    Choice(Vec<String>),
    AnyText,
    Action,
}

#[derive(Clone, Debug)]
pub struct Spec {
    pub default: Value,
    pub rule: Rule,
    /// Can differ between trackpads. The driver has the others only once.
    pub per_trackpad: bool,
}

/// Every setting the driver has, with its limits.
pub struct Catalog {
    pub specs: BTreeMap<String, Spec>,
    /// One name for each key.
    pub key_names: Vec<String>,
    /// Every name the driver takes, and the one the app uses.
    aliases: BTreeMap<String, String>,
}

/// The driver's answer to `schema`: see `docs/CONTROL.md`.
#[derive(Deserialize)]
pub struct Schema {
    settings: Vec<Described>,
    keys: Vec<Key>,
}

#[derive(Deserialize)]
struct Described {
    key: String,
    r#type: String,
    #[serde(default)]
    min: i64,
    #[serde(default)]
    max: i64,
    #[serde(default)]
    also: Vec<Json>,
    #[serde(default)]
    choices: Vec<String>,
    default: Json,
    scope: String,
}

#[derive(Deserialize)]
struct Key {
    name: String,
    same_as: String,
}

impl Catalog {
    pub fn new(schema: Schema) -> Self {
        // The names people know, where the driver prefers others.
        const NAMES: [&str; 6] = [
            "super",
            "volumeup",
            "volumedown",
            "playpause",
            "previous",
            "lock",
        ];
        let known = |k: &&Key| NAMES.contains(&k.name.as_str());
        let ours: BTreeMap<_, _> = schema
            .keys
            .iter()
            .filter(known)
            .map(|k| (k.same_as.clone(), k.name.clone()))
            .collect();
        let mut catalog = Catalog {
            specs: BTreeMap::new(),
            key_names: vec![],
            aliases: BTreeMap::new(),
        };
        for Key { name, same_as } in schema.keys {
            let ours = ours.get(&same_as).unwrap_or(&same_as).clone();
            if !catalog.key_names.contains(&ours) {
                catalog.key_names.push(ours.clone());
            }
            catalog.aliases.insert(name, ours);
        }
        // Those of the system file do nothing in the user's.
        for d in schema.settings.into_iter().filter(|d| d.scope != "system") {
            let word = |v: Json| match v {
                Json::Number(n) => Value::Int(n.as_i64().unwrap_or(0)),
                v => Value::text(v.as_str().unwrap_or("")),
            };
            let rule = match d.r#type.as_str() {
                "switch" => Rule::Bool,
                "number" => Rule::Number(d.min, d.max, d.also.into_iter().map(word).collect()),
                "choice" => Rule::Choice(d.choices),
                "text" => Rule::AnyText,
                "action" => Rule::Action,
                // Of a newer driver.
                _ => continue,
            };
            let Some(default) = catalog.read(&rule, &d.default) else {
                continue;
            };
            let spec = Spec {
                default,
                rule,
                per_trackpad: d.scope == "trackpad",
            };
            catalog.specs.insert(d.key, spec);
        }
        catalog
    }

    /// The same settings with the limits and defaults of `newer`.
    pub fn updated(mut self, newer: Catalog) -> Self {
        self.specs.extend(newer.specs);
        Catalog {
            specs: self.specs,
            ..newer
        }
    }

    /// A value as a file or the driver writes it, if it has the right type.
    fn read(&self, rule: &Rule, value: &Json) -> Option<Value> {
        let keys = |v: &Json| {
            let names = v.as_str()?.split('+').map(|k| k.trim().to_lowercase());
            let ours = names.map(|k| self.aliases.get(&k).cloned().unwrap_or(k));
            Some(ours.collect::<Vec<_>>().join("+"))
        };
        Some(match (rule, value) {
            (Rule::Action, Json::Object(o)) => {
                let pause = o.get("stagger_ms").map(Json::as_i64);
                Value::Action(keys(o.get("action")?)?, pause.unwrap_or(None))
            }
            (Rule::Action, v) => Value::Action(keys(v)?, None),
            (_, Json::Bool(on)) => Value::Bool(*on),
            (_, Json::Number(n)) => Value::Int(n.as_i64()?),
            (_, Json::String(t)) => Value::text(t),
            _ => return None,
        })
    }

    /// The value of `key` as a file has it, if the driver takes it.
    pub fn value(&self, key: &str, value: &Json) -> Option<Value> {
        let value = self.read(&self.specs.get(key)?.rule, value)?;
        self.check(key, &value).ok().map(|()| value)
    }

    pub fn check(&self, key: &str, value: &Value) -> Result<(), String> {
        let spec = self
            .specs
            .get(key)
            .ok_or_else(|| format!("{key} is not a setting"))?;
        let ok = match (&spec.rule, value) {
            (Rule::Number(_, _, also), v) if also.contains(v) => true,
            (Rule::Number(a, b, _), Value::Int(v)) => (a..=b).contains(&v),
            (Rule::Choice(words), Value::Text(t)) => words.contains(t),
            (Rule::Bool, Value::Bool(_)) | (Rule::AnyText, Value::Text(_)) => true,
            (Rule::Action, Value::Action(keys, pause)) => {
                pause.is_none_or(|p| (0..=500).contains(&p))
                    && (keys == "none"
                        || keys == "empty"
                        || keys
                            .split('+')
                            .all(|k| self.key_names.iter().any(|n| n == k)))
            }
            _ => false,
        };
        ok.then_some(())
            .ok_or_else(|| format!("{key} cannot be {value:?}"))
    }
}

pub type Layer = BTreeMap<String, Value>;

/// What a file sets for the trackpads with one of these ids.
#[derive(Clone, PartialEq, Debug)]
pub struct Section {
    pub ids: Vec<String>,
    pub values: Layer,
}

/// What one file sets. Its sections are in the file's order, which decides
/// between two about the same trackpad.
#[derive(Clone, PartialEq, Default, Debug)]
pub struct Layers {
    pub shared: Layer,
    pub sections: Vec<Section>,
}

/// Whether a section with `ids` is about `pad`: 0 = no, 1 = by its name,
/// 2 = by its hardware id, which wins. As the driver decides it.
fn about(ids: &[String], pad: &Trackpad) -> u8 {
    let same = |a: &str, b: &str| a.trim().to_lowercase() == b.trim().to_lowercase();
    let mut found = pad.ids.iter().filter(|id| ids.iter().any(|i| same(i, id)));
    let best = found.next().map(|id| 1 + !same(id, &pad.kernel_name) as u8);
    best.unwrap_or(0)
}

/// Whether a section with `ids` is about `pad` and no other trackpad.
fn is_only_about(ids: &[String], pad: &Trackpad) -> bool {
    // One by name can be about several trackpads, so it is not enough for a
    // trackpad that has an id.
    let has_id = pad.ids.first().is_some_and(|id| *id != pad.kernel_name);
    let is_enough = |id| about(std::slice::from_ref(id), pad) > has_id as u8;
    !ids.is_empty() && ids.iter().all(is_enough)
}

impl Layers {
    fn own(&self, pad: &Trackpad, key: &str) -> Option<&Value> {
        let sections = self.sections.iter().enumerate();
        let mine = sections.filter_map(|(i, s)| {
            let quality = about(&s.ids, pad);
            Some(((quality, i), s.values.get(key).filter(|_| quality > 0)?))
        });
        mine.max_by_key(|m| m.0).map(|m| m.1)
    }

    fn own_keys(&self, pad: &Trackpad) -> Vec<String> {
        let mine = self.sections.iter().filter(|s| about(&s.ids, pad) > 0);
        let keys: BTreeSet<_> = mine.flat_map(|s| s.values.keys()).collect();
        keys.into_iter().cloned().collect()
    }

    /// Where to put `pad`'s own value for `key` so that it wins and reaches no
    /// other trackpad.
    fn own_mut(&mut self, pad: &Trackpad, key: &str) -> &mut Layer {
        let mine = self
            .sections
            .iter()
            .rposition(|s| is_only_about(&s.ids, pad));
        let wins = |i: &usize| {
            let best = about(&self.sections[*i].ids, pad);
            let mut later = self.sections[i + 1..].iter();
            !later.any(|s| s.values.contains_key(key) && about(&s.ids, pad) >= best)
        };
        let at = mine.filter(wins).unwrap_or_else(|| {
            self.sections.push(Section {
                ids: pad.ids.first().cloned().into_iter().collect(),
                values: Layer::new(),
            });
            self.sections.len() - 1
        });
        &mut self.sections[at].values
    }

    /// The values for `key` in the sections with exactly these ids, in order.
    fn set_by(&self, ids: &[String], key: &str) -> Vec<Option<&Value>> {
        let mine = self.sections.iter().filter(|s| s.ids == ids);
        let mut all: Vec<_> = mine.map(|s| s.values.get(key)).collect();
        while all.last().is_some_and(Option::is_none) {
            all.pop();
        }
        all
    }
}

/// Which trackpads a change is for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Scope {
    All,
    ThisOne,
}

/// One difference between the settings before and now.
#[derive(Clone, PartialEq, Debug)]
pub struct Change {
    /// The ids of the trackpads it is for, or none when it is a shared value.
    pub only: Option<Vec<String>>,
    pub key: String,
    pub from: Value,
    pub to: Value,
}

pub struct Settings {
    pub catalog: Catalog,
    /// The system file, which the app never changes.
    system: Layers,
    /// The user's file.
    now: Layers,
    before: Layers,
    showing_before: bool,
    undo: Vec<Layers>,
    redo: Vec<Layers>,
    last: Option<(String, Instant)>,
}

/// Changes to one setting within this time are a single undo step.
const SAME_EDIT: Duration = Duration::from_millis(800);

impl Settings {
    pub fn new(catalog: Catalog, system: Layers, user: Layers) -> Self {
        Settings {
            catalog,
            system,
            before: user.clone(),
            now: user,
            showing_before: false,
            undo: vec![],
            redo: vec![],
            last: None,
        }
    }

    pub fn now(&self) -> &Layers {
        &self.now
    }

    /// Something is changed and not saved.
    pub fn is_changed(&self) -> bool {
        self.now != self.before
    }

    pub fn set_system(&mut self, system: Layers) {
        self.system = system;
    }

    /// Takes over what something else wrote into the user's file.
    pub fn adopt(&mut self, user: Layers) {
        if self.now != user {
            let was = std::mem::replace(&mut self.now, user);
            // Changes that were not saved are nowhere else.
            if was != self.before {
                self.undo = vec![was];
            }
            (self.redo, self.last) = (vec![], None);
        }
        self.accept(self.now.clone());
    }

    /// Brings back changes that were not saved.
    pub fn restore(&mut self, unsaved: Layers) {
        self.edit("restore", |layers| *layers = unsaved);
    }

    fn view(&self) -> &Layers {
        if self.showing_before {
            &self.before
        } else {
            &self.now
        }
    }

    /// What applies to `key` when the user sets nothing for one trackpad.
    fn shared<'a>(&'a self, layers: &'a Layers, key: &str) -> &'a Value {
        let set = layers.shared.get(key).or(self.system.shared.get(key));
        set.unwrap_or_else(|| &self.catalog.specs[key].default)
    }

    pub fn get(&self, pad: &Trackpad, key: &str) -> &Value {
        self.value(self.view(), pad, key)
    }

    fn value<'a>(&'a self, user: &'a Layers, pad: &Trackpad, key: &str) -> &'a Value {
        user.own(pad, key)
            .unwrap_or_else(|| self.value_for_all(user, pad, key))
    }

    /// What applies to `pad` without a value of its own in the user's file.
    fn value_for_all<'a>(&'a self, user: &'a Layers, pad: &Trackpad, key: &str) -> &'a Value {
        let set = user.shared.get(key).or_else(|| self.system.own(pad, key));
        set.unwrap_or_else(|| self.shared(user, key))
    }

    pub fn int(&self, pad: &Trackpad, key: &str) -> i64 {
        match self.get(pad, key) {
            Value::Int(v) => *v,
            _ => 0,
        }
    }

    pub fn bool(&self, pad: &Trackpad, key: &str) -> bool {
        self.get(pad, key) == &Value::Bool(true)
    }

    pub fn keys(&self, pad: &Trackpad, key: &str) -> &str {
        match self.get(pad, key) {
            Value::Action(keys, _) | Value::Text(keys) => keys,
            _ => "none",
        }
    }

    /// Whether this trackpad has its own value instead of the shared one.
    pub fn is_own(&self, pad: &Trackpad, key: &str) -> bool {
        self.view().own(pad, key).is_some()
    }

    /// The settings this trackpad has its own value for.
    pub fn own_keys(&self, pad: &Trackpad) -> Vec<String> {
        self.view().own_keys(pad)
    }

    /// What the user's file would have with `values` for `pad` alone.
    pub fn with(&self, pad: &Trackpad, values: &[(&str, Value)]) -> Layers {
        let mut next = self.now.clone();
        for (key, value) in values {
            next.own_mut(pad, key)
                .insert(key.to_string(), value.clone());
        }
        next
    }

    fn edit(&mut self, name: &str, change: impl FnOnce(&mut Layers)) {
        self.showing_before = false;
        let was = self.now.clone();
        change(&mut self.now);
        self.now.sections.retain(|s| !s.values.is_empty());
        if self.now == was {
            return;
        }
        let now = Instant::now();
        let same = matches!(&self.last, Some((k, t)) if k == name && now - *t < SAME_EDIT);
        if !same {
            self.undo.push(was);
        }
        self.redo.clear();
        self.last = Some((name.to_string(), now));
    }

    /// Changes settings for all trackpads or only for `pad`.
    ///
    /// A change for all also drops `pad`'s own value. Otherwise the control on
    /// screen would not move. Other trackpads keep theirs.
    pub fn set(
        &mut self,
        pad: &Trackpad,
        scope: Scope,
        values: &[(&str, Value)],
    ) -> Result<(), String> {
        for (key, value) in values {
            self.catalog.check(key, value)?;
        }
        // A value that applies anyway needs no line in the user's file.
        let needed = |(key, value): &(&str, Value)| {
            let in_section = |s: &Section| s.values.contains_key(*key);
            self.system.sections.iter().any(in_section)
                || value != self.shared(&Layers::default(), key)
        };
        let values: Vec<_> = values
            .iter()
            .map(|v| {
                (
                    v.0,
                    v.1.clone(),
                    needed(v),
                    self.catalog.specs[v.0].per_trackpad,
                )
            })
            .collect();
        let name = format!("{:?} {scope:?} {}", values.first().map(|v| v.0), pad.id);
        let mut next = self.now.clone();
        for (key, value, needed, per_trackpad) in values {
            if scope == Scope::ThisOne && per_trackpad {
                next.own_mut(pad, key).insert(key.to_string(), value);
                continue;
            }
            if needed {
                next.shared.insert(key.to_string(), value);
            } else {
                next.shared.remove(key);
            }
            self.share(&mut next, pad, key);
        }
        self.edit(&name, |layers| *layers = next);
        Ok(())
    }

    /// Makes `pad` use the shared value in `layers`, and no other trackpad
    /// change.
    fn share(&self, layers: &mut Layers, pad: &Trackpad, key: &str) {
        for section in &mut layers.sections {
            if is_only_about(&section.ids, pad) {
                section.values.remove(key);
            }
        }
        let shared = self.shared(layers, key).clone();
        // A section it has in common with others, or one of the system file,
        // can still decide. Then it needs the shared value as its own.
        if *self.value(layers, pad, key) != shared {
            layers.own_mut(pad, key).insert(key.into(), shared);
        }
    }

    /// Gives a trackpad the shared value again, for one key or for all.
    ///
    /// It follows later changes of it, too, unless a section it has in common
    /// with others sets the key: a file cannot say that for one of them.
    pub fn drop_own(&mut self, pad: &Trackpad, key: Option<&str>) {
        let keys = key.map_or_else(|| self.now.own_keys(pad), |key| vec![key.into()]);
        let mut next = self.now.clone();
        for key in &keys {
            self.share(&mut next, pad, key);
        }
        self.edit(&format!("drop {} {key:?}", pad.id), |layers| *layers = next);
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn undo(&mut self) {
        if let Some(was) = self.undo.pop() {
            self.redo.push(std::mem::replace(&mut self.now, was));
        }
        self.showing_before = false;
        self.last = None;
    }

    pub fn redo(&mut self) {
        if let Some(next) = self.redo.pop() {
            self.undo.push(std::mem::replace(&mut self.now, next));
        }
        self.showing_before = false;
        self.last = None;
    }

    /// Leaves `declined` for the settings right before it. That is not always
    /// `undo`: it can come from an undo, or be part of a longer step.
    pub fn go_back(&mut self, declined: &Layers, was: Layers) {
        // Something else, such as another program, may have replaced it.
        if self.now == *declined {
            self.revert(was);
        }
    }

    /// Returns to `to`, by undoing or redoing if it is one of those steps.
    pub fn revert(&mut self, to: Layers) {
        if self.redo.contains(&to) {
            while self.now != to {
                self.redo();
            }
        } else if self.undo.contains(&to) {
            while self.now != to {
                self.undo();
            }
        }
        self.now = to;
        (self.showing_before, self.last) = (false, None);
    }

    pub fn show_before(&mut self, on: bool) {
        self.showing_before = on;
    }

    pub fn showing_before(&self) -> bool {
        self.showing_before
    }

    /// Makes what was saved the settings "Before" shows.
    pub fn accept(&mut self, saved: Layers) {
        self.showing_before = false;
        self.before = saved;
    }

    pub fn undo_all(&mut self) {
        let before = self.before.clone();
        self.edit("undo all", |layers| *layers = before);
    }

    pub fn undo_change(&mut self, change: &Change) {
        let Change { only, key, .. } = change;
        let before = &self.before;
        let mut next = self.now.clone();
        let Some(ids) = only else {
            match before.shared.get(key) {
                Some(value) => next.shared.insert(key.clone(), value.clone()),
                None => next.shared.remove(key),
            };
            return self.edit("undo one", |layers| *layers = next);
        };
        for section in next.sections.iter_mut().filter(|s| s.ids == *ids) {
            section.values.remove(key);
        }
        // Each value back into its own section: the order decides who wins.
        for (n, was) in before.set_by(ids, key).into_iter().enumerate() {
            let Some(was) = was else { continue };
            let nth = |layers: &Layers| {
                let all = layers.sections.iter().enumerate();
                let mut mine = all.filter(|(_, s)| s.ids == *ids).map(|(i, _)| i);
                mine.nth(n)
            };
            let at = nth(&next).unwrap_or_else(|| {
                let after = nth(before).map_or(0, |i| i + 1);
                let after = &before.sections[after..];
                let is_after = |s: &Section| after.iter().any(|a| a.ids == s.ids);
                let place = next.sections.iter().position(is_after);
                let place = place.unwrap_or(next.sections.len());
                let (ids, values) = (ids.clone(), Layer::new());
                next.sections.insert(place, Section { ids, values });
                place
            });
            next.sections[at].values.insert(key.clone(), was.clone());
        }
        self.edit("undo one", |layers| *layers = next);
    }

    /// What differs from before. `pads` tells what a section replaces.
    pub fn changes(&self, pads: &[Trackpad]) -> Vec<Change> {
        let (before, now) = (&self.before, &self.now);
        let mut out = vec![];
        for key in different(&before.shared, &now.shared) {
            out.push(Change {
                only: None,
                from: self.shared(before, &key).clone(),
                to: self.shared(now, &key).clone(),
                key,
            });
        }
        let sections = || before.sections.iter().chain(&now.sections);
        let mut seen = BTreeSet::new();
        for (ids, key) in sections().flat_map(|s| s.values.keys().map(|k| (&s.ids, k))) {
            let (was, is) = (before.set_by(ids, key), now.set_by(ids, key));
            if was == is || !seen.insert((ids, key)) {
                continue;
            }
            let pad = pads.iter().find(|p| about(ids, p) > 0);
            let value = |layers, set: Vec<Option<&Value>>| match pad {
                Some(pad) => self.value(layers, pad, key).clone(),
                None => match set.last() {
                    Some(Some(value)) => (*value).clone(),
                    _ => self.shared(layers, key).clone(),
                },
            };
            out.push(Change {
                only: Some(ids.clone()),
                key: key.clone(),
                from: value(before, was),
                to: value(now, is),
            });
        }
        out
    }
}

/// The keys two layers do not agree on.
pub fn different(a: &Layer, b: &Layer) -> Vec<String> {
    let keys: BTreeSet<_> = a.keys().chain(b.keys()).collect();
    let keys = keys.into_iter().filter(|k| a.get(*k) != b.get(*k));
    keys.cloned().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::demo;

    const KEY: &str = "click.sensitivity";

    fn set(s: &mut Settings, pad: &Trackpad, scope: Scope, v: i64) {
        s.last = None;
        s.set(pad, scope, &[(KEY, Value::Int(v))]).unwrap();
    }

    #[test]
    fn scope_decides_who_changes() {
        let (pads, mut s) = (demo::trackpads(), demo::settings());
        let (a, b) = (&pads[0], &pads[1]);
        set(&mut s, a, Scope::ThisOne, 60);
        assert_eq!((s.int(a, KEY), s.int(b, KEY)), (60, 30));
        assert!(s.is_own(a, KEY) && !s.is_own(b, KEY));

        // From b, a change for all leaves a's own value, and says so.
        set(&mut s, b, Scope::All, 40);
        assert_eq!((s.int(a, KEY), s.int(b, KEY)), (60, 40));
        assert!(s.is_own(a, KEY));

        // From a, a change for all replaces a's own value.
        set(&mut s, a, Scope::All, 50);
        assert_eq!((s.int(a, KEY), s.int(b, KEY)), (50, 50));
        assert!(!s.is_own(a, KEY));
    }

    #[test]
    fn driver_wide_settings_never_belong_to_one_trackpad() {
        let (pads, mut s) = (demo::trackpads(), demo::settings());
        let values = [
            ("touchpad.press_pressure", Value::Int(90)),
            ("enhanced_clicks", Value::Bool(false)),
            (KEY, Value::Int(60)),
        ];
        s.set(&pads[3], Scope::ThisOne, &values).unwrap();
        assert_eq!(s.own_keys(&pads[3]), [KEY]);
        assert_eq!(s.int(&pads[4], "touchpad.press_pressure"), 90);
    }

    #[test]
    fn undo_redo_and_before() {
        let (pads, mut s) = (demo::trackpads(), demo::settings());
        let a = &pads[0];
        set(&mut s, a, Scope::All, 60);
        set(&mut s, a, Scope::ThisOne, 70);
        s.show_before(true);
        assert_eq!(s.int(a, KEY), 30);
        s.show_before(false);
        s.undo();
        assert_eq!(s.int(a, KEY), 60);
        s.redo();
        assert_eq!(s.int(a, KEY), 70);
        assert_eq!(s.changes(&pads).len(), 2);
        s.undo_all();
        assert_eq!((s.int(a, KEY), s.changes(&pads).len()), (30, 0));
        s.undo();
        assert_eq!(s.int(a, KEY), 70);
    }

    #[test]
    fn going_back_returns_to_the_settings_right_before() {
        let (pads, mut s) = (demo::trackpads(), demo::settings());
        let a = &pads[0];
        let decline = |s: &mut Settings, step: &dyn Fn(&mut Settings)| {
            let was = s.now().clone();
            step(s);
            let declined = s.now().clone();
            assert_ne!(declined, was);
            s.go_back(&declined, was.clone());
            assert_eq!(*s.now(), was);
        };
        decline(&mut s, &|s| set(s, a, Scope::All, 60));
        set(&mut s, a, Scope::All, 40);
        // Two quick changes to one setting are a single step.
        decline(&mut s, &|s| set(s, a, Scope::All, 50));
        // An undo that leaves nothing more to undo.
        decline(&mut s, &|s| s.undo());
        decline(&mut s, &|s| s.undo());
        // Several steps back to what was saved, or forward.
        let saved = s.now().clone();
        for speed in [60, 70] {
            set(&mut s, a, Scope::All, speed);
            set(&mut s, a, Scope::ThisOne, speed);
        }
        s.revert(saved.clone());
        assert_eq!(*s.now(), saved);
        s.undo();
        s.undo();
        s.revert(saved.clone());
        assert_eq!(*s.now(), saved);
        // Something else replaced the settings meanwhile.
        let now = s.now().clone();
        s.go_back(&Layers::default(), Layers::default());
        assert_eq!(*s.now(), now);
    }

    #[test]
    fn changes_that_were_not_saved_survive_a_reload() {
        let (pads, mut s) = (demo::trackpads(), demo::settings());
        let a = &pads[0];
        let mut file = s.now().clone();
        set(&mut s, a, Scope::All, 60);
        let mine = s.now().clone();
        assert!(s.is_changed());
        file.shared.insert(KEY.into(), Value::Int(40));
        s.adopt(file.clone());
        assert_eq!((s.int(a, KEY), s.is_changed()), (40, false));
        // Also when the file changes once more.
        file.shared.insert(KEY.into(), Value::Int(45));
        s.adopt(file.clone());
        assert_eq!((s.int(a, KEY), s.is_changed()), (45, false));
        s.undo();
        assert_eq!((s.int(a, KEY), s.is_changed()), (60, true));
        // After connecting again.
        s.adopt(file);
        s.restore(mine);
        assert_eq!((s.int(a, KEY), s.changes(&pads).len()), (60, 1));
        s.undo();
        assert!(!s.is_changed());
    }

    #[test]
    fn changes_undo_one_by_one() {
        let (pads, mut s) = (demo::trackpads(), demo::settings());
        let a = &pads[0];
        set(&mut s, a, Scope::All, 60);
        set(&mut s, a, Scope::ThisOne, 70);
        let own = s
            .changes(&pads)
            .into_iter()
            .find(|c| c.only.is_some())
            .unwrap();
        assert_eq!((&own.from, &own.to), (&Value::Int(30), &Value::Int(70)));
        s.undo_change(&own);
        assert_eq!((s.int(a, KEY), s.changes(&pads).len()), (60, 1));
    }

    #[test]
    fn a_dragged_slider_is_one_undo_step() {
        let (pads, mut s) = (demo::trackpads(), demo::settings());
        for v in 40..60 {
            s.set(&pads[0], Scope::All, &[(KEY, Value::Int(v))])
                .unwrap();
        }
        s.undo();
        assert_eq!(s.int(&pads[0], KEY), 30);
    }

    #[test]
    fn bad_values_change_nothing() {
        let (pads, mut s) = (demo::trackpads(), demo::settings());
        for (key, value) in [
            (KEY, Value::Int(0)),
            (KEY, Value::Bool(true)),
            ("click.click_1", Value::action("ctrl+nokey")),
            ("nope", Value::Int(1)),
        ] {
            let both = [("pointer.speed", Value::Int(50)), (key, value)];
            assert!(s.set(&pads[0], Scope::All, &both).is_err());
        }
        assert!(s.changes(&pads).is_empty());
    }

    #[test]
    fn a_users_shared_value_wins_over_the_whole_system_file() {
        let pads = demo::trackpads();
        let (a, b) = (&pads[0], &pads[1]);
        let int = |v| Layer::from([(KEY.to_string(), Value::Int(v))]);
        let system = Layers {
            shared: int(50),
            sections: vec![Section {
                ids: a.ids.clone(),
                values: int(90),
            }],
        };
        let mut s = Settings::new(demo::catalog(), system, Layers::default());
        assert_eq!((s.int(a, KEY), s.int(b, KEY)), (90, 50));
        set(&mut s, a, Scope::All, 50);
        assert_eq!((s.int(a, KEY), s.int(b, KEY)), (50, 50));
        assert_eq!(s.changes(&pads)[0].from, Value::Int(50));

        // A default has to be written when the system file differs.
        s.set_system(Layers {
            shared: int(50),
            sections: vec![],
        });
        set(&mut s, a, Scope::All, 30);
        assert_eq!(s.now().shared, int(30));
        set(&mut s, a, Scope::All, 50);
        assert_eq!(s.now().shared, Layer::new());
    }

    #[test]
    fn a_section_by_name_is_not_used_for_one_of_several() {
        let mut pad = demo::trackpads()[0].clone();
        pad.ids = vec!["SERIAL".into(), "Magic".into()];
        pad.kernel_name = "Magic".into();
        let mut twin = pad.clone();
        twin.ids[0] = "OTHER".into();
        let mut layers = Layers {
            shared: Layer::new(),
            sections: vec![Section {
                ids: vec!["magic".into()],
                values: Layer::from([(KEY.to_string(), Value::Int(80))]),
            }],
        };
        assert_eq!(layers.own(&pad, KEY), Some(&Value::Int(80)));
        layers.own_mut(&pad, KEY).insert(KEY.into(), Value::Int(10));
        layers.sections.reverse();
        assert_eq!(layers.own(&pad, KEY), Some(&Value::Int(10)));
        assert_eq!(layers.own(&twin, KEY), Some(&Value::Int(80)));
    }

    #[test]
    fn a_section_about_several_keeps_its_values_for_the_others() {
        let pads = demo::trackpads();
        let (a, b) = (&pads[0], &pads[1]);
        let section = |ids: &[&Trackpad], v| Section {
            ids: ids.iter().map(|p| p.ids[0].clone()).collect(),
            values: Layer::from([(KEY.to_string(), Value::Int(v))]),
        };
        let both = Layers {
            shared: Layer::new(),
            sections: vec![section(&[a], 70), section(&[a, b], 80)],
        };
        let mut s = Settings::new(demo::catalog(), Layers::default(), both.clone());
        // The later section wins, so a's old one is not the place for it.
        set(&mut s, a, Scope::ThisOne, 60);
        assert_eq!((s.int(a, KEY), s.int(b, KEY)), (60, 80));
        set(&mut s, a, Scope::All, 50);
        assert_eq!((s.int(a, KEY), s.int(b, KEY)), (50, 80));
        s.drop_own(b, None);
        assert_eq!((s.int(a, KEY), s.int(b, KEY)), (50, 50));

        // Undoing the removal of a section brings back its place, too.
        let both = Layers {
            shared: Layer::new(),
            sections: vec![section(&[b], 80), section(&[a, b], 90)],
        };
        let mut s = Settings::new(demo::catalog(), Layers::default(), both.clone());
        s.edit("", |l| drop(l.sections.remove(0)));
        let change = s.changes(&pads).remove(0);
        s.undo_change(&change);
        assert_eq!(s.now, both);
    }

    #[test]
    fn a_change_that_a_later_section_hid_is_seen_and_undone() {
        let pads = demo::trackpads();
        let (a, b) = (&pads[0], &pads[1]);
        let section = |ids: &[&Trackpad], v| Section {
            ids: ids.iter().map(|p| p.ids[0].clone()).collect(),
            values: Layer::from([(KEY.to_string(), Value::Int(v))]),
        };
        let user = Layers {
            shared: Layer::new(),
            sections: vec![section(&[a], 60), section(&[a, b], 80)],
        };
        let mut s = Settings::new(demo::catalog(), Layers::default(), user.clone());
        set(&mut s, a, Scope::ThisOne, 60);
        let changes = s.changes(&pads);
        assert_eq!(changes.len(), 1);
        assert_eq!(
            (&changes[0].from, &changes[0].to),
            (&Value::Int(80), &Value::Int(60))
        );
        s.undo_change(&changes[0]);
        assert_eq!(s.now, user);

        // "Share all" is about the settings now, not the ones shown.
        set(&mut s, b, Scope::ThisOne, 70);
        s.set(b, Scope::ThisOne, &[("pointer.speed", Value::Int(50))])
            .unwrap();
        s.show_before(true);
        s.drop_own(b, None);
        assert_eq!((s.int(b, KEY), s.int(b, "pointer.speed")), (30, 100));
    }

    #[test]
    fn the_shared_value_replaces_one_of_the_system_file() {
        let pads = demo::trackpads();
        let a = &pads[0];
        let system = Layers {
            shared: Layer::new(),
            sections: vec![Section {
                ids: a.ids.clone(),
                values: Layer::from([(KEY.to_string(), Value::Int(90))]),
            }],
        };
        let mut s = Settings::new(demo::catalog(), system, Layers::default());
        set(&mut s, a, Scope::ThisOne, 60);
        assert_eq!(s.changes(&pads)[0].from, Value::Int(90));
        s.drop_own(a, Some(KEY));
        assert_eq!(s.int(a, KEY), 30);
    }

    #[test]
    fn keys_get_one_name_no_matter_how_a_file_spells_them() {
        let c = demo::catalog();
        for (text, ours) in [
            ("Cmd + left", "super+left"),
            ("F13", "f13"),
            ("volup", "volumeup"),
        ] {
            let value = c.value("force.force_1", &text.into());
            assert_eq!(value, Some(Value::action(ours)));
        }
        assert_eq!(c.value("force.force_1", &"nokey".into()), None);
        assert_eq!(c.value("pointer.speed", &5000.into()), None);
    }
}
