//! Settings in layers: defaults, then values for every trackpad, then values
//! one trackpad has for itself.

use crate::trackpad::Trackpad;
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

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
    Int(i64, i64),
    Bool,
    /// A number in the range, or one of the words.
    IntOr(i64, i64, &'static [&'static str]),
    Choice(&'static [&'static str]),
    AnyText,
    Action,
}

#[derive(Clone, Debug)]
pub struct Spec {
    pub default: Value,
    pub rule: Rule,
}

/// Every setting the driver has, with its limits.
pub struct Catalog {
    pub specs: BTreeMap<String, Spec>,
    pub key_names: Vec<String>,
}

impl Catalog {
    pub fn check(&self, key: &str, value: &Value) -> Result<(), String> {
        let spec = self
            .specs
            .get(key)
            .ok_or_else(|| format!("{key} is not a setting"))?;
        let ok = match (&spec.rule, value) {
            (Rule::Int(a, b), Value::Int(v)) => (a..=b).contains(&v),
            (Rule::IntOr(a, b, _), Value::Int(v)) => (a..=b).contains(&v),
            (Rule::IntOr(_, _, words) | Rule::Choice(words), Value::Text(t)) => {
                words.contains(&t.as_str())
            }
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

/// Settings the driver has only once, not for each trackpad.
fn for_whole_driver(key: &str) -> bool {
    key == "enhanced_clicks" || key.starts_with("touchpad.")
}

type Layer = BTreeMap<String, Value>;

#[derive(Clone, PartialEq, Default, Debug)]
struct Layers {
    shared: Layer,
    own: BTreeMap<String, Layer>,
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
    /// The trackpad's id, or none when it is a shared value.
    pub pad: Option<String>,
    pub key: String,
    pub from: Value,
    pub to: Value,
}

pub struct Settings {
    pub catalog: Catalog,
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
    pub fn new(catalog: Catalog, start: &[(&str, Value)]) -> Self {
        let mut now = Layers::default();
        for (key, value) in start {
            catalog.check(key, value).expect("starting settings");
            now.shared.insert(key.to_string(), value.clone());
        }
        Settings {
            catalog,
            before: now.clone(),
            now,
            showing_before: false,
            undo: vec![],
            redo: vec![],
            last: None,
        }
    }

    fn view(&self) -> &Layers {
        if self.showing_before {
            &self.before
        } else {
            &self.now
        }
    }

    fn find<'a>(&'a self, layers: &'a Layers, pad: Option<&str>, key: &str) -> &'a Value {
        pad.and_then(|p| layers.own.get(p)?.get(key))
            .or_else(|| layers.shared.get(key))
            .unwrap_or_else(|| &self.catalog.specs[key].default)
    }

    pub fn get(&self, pad: &Trackpad, key: &str) -> &Value {
        self.find(self.view(), Some(pad.id), key)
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
        let own = &self.view().own;
        own.get(pad.id).is_some_and(|l| l.contains_key(key))
    }

    /// The settings this trackpad has its own value for.
    pub fn own_keys(&self, pad: &Trackpad) -> Vec<String> {
        let own = self.view().own.get(pad.id);
        own.map_or(vec![], |l| l.keys().cloned().collect())
    }

    fn edit(&mut self, name: &str, change: impl FnOnce(&mut Layers, &Catalog)) {
        self.showing_before = false;
        let was = self.now.clone();
        change(&mut self.now, &self.catalog);
        self.now.own.retain(|_, layer| !layer.is_empty());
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
    /// screen would not move. Other trackpads keep theirs: see `holders`.
    pub fn set(
        &mut self,
        pad: &Trackpad,
        scope: Scope,
        values: &[(&str, Value)],
    ) -> Result<(), String> {
        for (key, value) in values {
            self.catalog.check(key, value)?;
        }
        let name = format!("{:?} {scope:?} {}", values.first().map(|v| v.0), pad.id);
        self.edit(&name, |layers, catalog| {
            for (key, value) in values {
                if scope == Scope::ThisOne && !for_whole_driver(key) {
                    let own = layers.own.entry(pad.id.into()).or_default();
                    own.insert(key.to_string(), value.clone());
                    continue;
                }
                if let Some(own) = layers.own.get_mut(pad.id) {
                    own.remove(*key);
                }
                if value == &catalog.specs[*key].default {
                    layers.shared.remove(*key);
                } else {
                    layers.shared.insert(key.to_string(), value.clone());
                }
            }
        });
        Ok(())
    }

    /// Makes a trackpad follow the shared value again, for one key or for all.
    pub fn drop_own(&mut self, pad: &str, key: Option<&str>) {
        self.edit(&format!("drop {pad} {key:?}"), |layers, _| match key {
            Some(key) => {
                if let Some(own) = layers.own.get_mut(pad) {
                    own.remove(key);
                }
            }
            None => {
                layers.own.remove(pad);
            }
        });
    }

    /// Ids of other trackpads that keep their own value for `key`.
    pub fn holders(&self, pad: &Trackpad, key: &str) -> Vec<String> {
        let own = self.now.own.iter();
        own.filter(|(id, layer)| *id != pad.id && layer.contains_key(key))
            .map(|(id, _)| id.clone())
            .collect()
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

    pub fn show_before(&mut self, on: bool) {
        self.showing_before = on;
    }

    pub fn showing_before(&self) -> bool {
        self.showing_before
    }

    /// Makes the current settings the ones "Before" shows.
    pub fn accept(&mut self) {
        self.showing_before = false;
        self.before = self.now.clone();
    }

    pub fn undo_all(&mut self) {
        let before = self.before.clone();
        self.edit("undo all", |layers, _| *layers = before);
    }

    pub fn undo_change(&mut self, change: &Change) {
        fn layer<'a>(layers: &'a mut Layers, pad: &Option<String>) -> &'a mut Layer {
            match pad {
                Some(pad) => layers.own.entry(pad.clone()).or_default(),
                None => &mut layers.shared,
            }
        }
        let was = layer(&mut self.before.clone(), &change.pad)
            .get(&change.key)
            .cloned();
        self.edit("undo one", |layers, _| {
            let layer = layer(layers, &change.pad);
            match was {
                Some(value) => layer.insert(change.key.clone(), value),
                None => layer.remove(&change.key),
            };
        });
    }

    pub fn changes(&self) -> Vec<Change> {
        let empty = Layer::new();
        let mut out = vec![];
        let mut compare = |pad: Option<&String>, a: &Layer, b: &Layer| {
            let mut keys: Vec<_> = a.keys().chain(b.keys()).collect();
            keys.sort();
            keys.dedup();
            for key in keys.into_iter().filter(|k| a.get(*k) != b.get(*k)) {
                let id = pad.map(String::as_str);
                out.push(Change {
                    pad: pad.cloned(),
                    key: key.clone(),
                    from: self.find(&self.before, id, key).clone(),
                    to: self.find(&self.now, id, key).clone(),
                });
            }
        };
        compare(None, &self.before.shared, &self.now.shared);
        let mut pads: Vec<_> = self.before.own.keys().chain(self.now.own.keys()).collect();
        pads.sort();
        pads.dedup();
        for pad in pads {
            let get = |l: &'_ Layers| l.own.get(pad).cloned().unwrap_or_else(|| empty.clone());
            compare(Some(pad), &get(&self.before), &get(&self.now));
        }
        out
    }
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
        assert_eq!(s.holders(b, KEY), [a.id]);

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
        assert_eq!(s.changes().len(), 2);
        s.undo_all();
        assert_eq!((s.int(a, KEY), s.changes().len()), (30, 0));
        s.undo();
        assert_eq!(s.int(a, KEY), 70);
    }

    #[test]
    fn changes_undo_one_by_one() {
        let (pads, mut s) = (demo::trackpads(), demo::settings());
        let a = &pads[0];
        set(&mut s, a, Scope::All, 60);
        set(&mut s, a, Scope::ThisOne, 70);
        let own = s.changes().into_iter().find(|c| c.pad.is_some()).unwrap();
        assert_eq!((&own.from, &own.to), (&Value::Int(30), &Value::Int(70)));
        s.undo_change(&own);
        assert_eq!((s.int(a, KEY), s.changes().len()), (60, 1));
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
        assert!(s.changes().is_empty());
    }
}
