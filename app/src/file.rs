//! The settings file: reading it, and changing single settings in it without
//! touching the rest, comments included.

use crate::settings::{different, Catalog, Layer, Layers, Section, Value};
use serde_json::{json, Value as Json};
use std::io::Write;
use std::path::Path;
use toml_edit::{Array, ArrayOfTables, DocumentMut, InlineTable, Item, Table, TableLike};

pub fn read_doc(text: &str) -> Result<DocumentMut, String> {
    text.parse()
        .map_err(|e: toml_edit::TomlError| e.message().to_string())
}

/// What a file sets, without the values the driver would not take.
pub fn parse(text: &str, catalog: &Catalog) -> Result<Layers, String> {
    let mut doc = read_doc(text)?;
    let mut layers = Layers::default();
    collect(doc.as_table(), "", catalog, &mut layers.shared);
    for section in sections(&mut doc) {
        let ids = ids(section);
        let mut values = Layer::new();
        collect(section, "", catalog, &mut values);
        layers.sections.push(Section { ids, values });
    }
    layers.sections.retain(|s| !s.values.is_empty());
    Ok(layers)
}

fn collect(table: &dyn TableLike, prefix: &str, catalog: &Catalog, out: &mut Layer) {
    for (name, item) in table.iter() {
        let key = format!("{prefix}{name}");
        if catalog.specs.contains_key(&key) {
            if let Some(value) = catalog.value(&key, &json_of(item)) {
                out.insert(key, value);
            }
        } else if let Some(inner) = item.as_table_like() {
            collect(inner, &format!("{key}."), catalog, out);
        }
    }
}

fn json_of(item: &Item) -> Json {
    if let Some(table) = item.as_table_like() {
        return table
            .iter()
            .map(|(k, v)| (k.to_string(), json_of(v)))
            .collect();
    }
    match item.as_value() {
        Some(toml_edit::Value::String(s)) => json!(s.value()),
        Some(toml_edit::Value::Integer(i)) => json!(i.value()),
        Some(toml_edit::Value::Boolean(b)) => json!(b.value()),
        _ => Json::Null,
    }
}

fn sections(doc: &mut DocumentMut) -> Vec<&mut dyn TableLike> {
    match doc.get_mut("trackpad") {
        Some(Item::ArrayOfTables(all)) => all.iter_mut().map(|t| t as &mut dyn TableLike).collect(),
        Some(Item::Value(toml_edit::Value::Array(all))) => {
            let tables = all.iter_mut().filter_map(|v| v.as_inline_table_mut());
            tables.map(|t| t as &mut dyn TableLike).collect()
        }
        _ => vec![],
    }
}

fn ids(section: &dyn TableLike) -> Vec<String> {
    match section.get("id") {
        Some(Item::Value(toml_edit::Value::Array(all))) => {
            let all = all.iter().filter_map(|id| id.as_str());
            all.map(String::from).collect()
        }
        Some(id) => id.as_str().map(String::from).into_iter().collect(),
        None => vec![],
    }
}

/// `text` changed so that it sets exactly `to`, as far as the app knows it.
pub fn render(text: &str, to: &Layers, catalog: &Catalog) -> Result<String, String> {
    let from = parse(text, catalog)?;
    if from == *to {
        return Ok(text.to_string());
    }
    let mut doc = read_doc(text)?;
    if text.trim().is_empty() {
        doc["schema_version"] = toml_edit::value(1);
    }
    let root = doc.as_table_mut();
    for key in different(&from.shared, &to.shared) {
        match to.shared.get(&key) {
            Some(value) => put(root, &key, value),
            None => remove(root, &key),
        }
    }
    if from.sections != to.sections {
        render_sections(&mut doc, &to.sections, catalog);
    }
    let out = doc.to_string();
    match parse(&out, catalog) {
        Ok(layers) if layers == *to => Ok(out),
        _ => Err(tr!("The settings file is written in a way the app cannot change.").into()),
    }
}

/// Rewrites the sections to be `to`, in that order. The caller checks the
/// result.
fn render_sections(doc: &mut DocumentMut, to: &[Section], catalog: &Catalog) {
    let update = |section: &mut dyn TableLike, now: &Layer| {
        let mut was = Layer::new();
        collect(section, "", catalog, &mut was);
        for key in different(&was, now) {
            match now.get(&key) {
                Some(value) => put(section, &key, value),
                None => remove(section, &key),
            }
        }
    };
    let nothing = Layer::new();
    let all = doc
        .entry("trackpad")
        .or_insert(Item::ArrayOfTables(Default::default()));
    let Some(all) = all.as_array_of_tables_mut() else {
        // Written in one line: only values can change.
        let is_known = |s: &dyn TableLike| {
            let mut values = Layer::new();
            collect(s, "", catalog, &mut values);
            !values.is_empty()
        };
        let all = sections(doc);
        // An undo brings back sections that were cleared before.
        let mut cleared = to
            .len()
            .saturating_sub(all.iter().filter(|s| is_known(**s)).count());
        let mut to = to.iter().peekable();
        for section in all {
            let known = is_known(section);
            if !known && cleared == 0 {
                continue;
            }
            let next = to.next_if(|t| t.ids == ids(section));
            cleared -= (!known && next.is_some()) as usize;
            update(section, next.map_or(&nothing, |t| &t.values));
        }
        return;
    };
    let mut old: Vec<Table> = std::mem::take(all).into_iter().collect();
    let mut new: Vec<Table> = vec![];
    // One the app wants gone stays when it has something the app does not know.
    let clean = |mut section: Table| {
        update(&mut section, &nothing);
        (section.len() > 1).then_some(section)
    };
    for (n, section) in to.iter().enumerate() {
        let mut table = match first_match(&old, &to[n..], catalog) {
            Some(at) => {
                let skipped: Vec<_> = old.drain(..at).collect();
                new.extend(skipped.into_iter().filter_map(clean));
                old.remove(0)
            }
            None => {
                let mut table = Table::new();
                table["id"] = match section.ids.as_slice() {
                    [one] => toml_edit::value(one),
                    all => toml_edit::value(all.iter().collect::<Array>()),
                };
                // Tables are written by position: right before the next one.
                table.set_position(old.first().and_then(Table::position));
                table
            }
        };
        update(&mut table, &section.values);
        new.push(table);
    }
    new.extend(old.into_iter().filter_map(clean));
    if new.is_empty() {
        doc.remove("trackpad");
    } else {
        *all = new.into_iter().collect::<ArrayOfTables>();
    }
}

/// Which of the tables in `old` becomes the first section of `to`, so that as
/// many as possible keep what they are, comments included.
fn first_match(old: &[Table], to: &[Section], catalog: &Catalog) -> Option<usize> {
    let alike = |table: &Table, section: &Section| {
        let mut values = Layer::new();
        collect(table, "", catalog, &mut values);
        match ids(table) == section.ids {
            true => 1 + (values == section.values) as usize,
            false => 0,
        }
    };
    // best[t][o]: how alike the rest is, from section `t` and table `o` on.
    let mut best = vec![vec![0; old.len() + 1]; to.len() + 1];
    for t in (0..to.len()).rev() {
        for o in (0..old.len()).rev() {
            let both = match alike(&old[o], &to[t]) {
                0 => 0,
                n => n + best[t + 1][o + 1],
            };
            best[t][o] = both.max(best[t + 1][o]).max(best[t][o + 1]);
        }
    }
    (0..old.len()).find(|&o| {
        let n = alike(&old[o], &to[0]);
        n > 0 && n + best[1][o + 1] == best[0][0]
    })
}

fn put(table: &mut dyn TableLike, key: &str, value: &Value) {
    if let Some((first, rest)) = key.split_once('.') {
        if table.get(first).and_then(Item::as_table_like).is_none() {
            let mut new = Table::new();
            // Its header only appears when it has values itself.
            new.set_implicit(true);
            table.insert(first, Item::Table(new));
        }
        if let Some(inner) = table.get_mut(first).and_then(Item::as_table_like_mut) {
            put(inner, rest, value);
        }
        return;
    }
    let mut value = match value {
        Value::Int(v) => toml_edit::Value::from(*v),
        Value::Bool(v) => (*v).into(),
        Value::Text(v) | Value::Action(v, None) => v.into(),
        Value::Action(keys, Some(ms)) => {
            let mut both = InlineTable::new();
            both.insert("action", keys.into());
            both.insert("stagger_ms", (*ms).into());
            both.into()
        }
    };
    match table.get_mut(key).and_then(Item::as_value_mut) {
        Some(old) => {
            // Keeps a comment behind it.
            *value.decor_mut() = old.decor().clone();
            *old = value;
        }
        None => {
            table.insert(key, Item::Value(value));
        }
    }
}

fn remove(table: &mut dyn TableLike, key: &str) {
    let Some((first, rest)) = key.split_once('.') else {
        table.remove(key);
        return;
    };
    let Some(inner) = table.get_mut(first).and_then(Item::as_table_like_mut) else {
        return;
    };
    remove(inner, rest);
    if inner.is_empty() {
        table.remove(first);
    }
}

/// How the driver names a text it has read: 64-bit FNV-1a.
pub fn hash(text: &str) -> String {
    let hash = text.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3)
    });
    format!("{hash:016x}")
}

/// The file's text, empty when there is none.
pub fn load(path: &Path) -> std::io::Result<String> {
    match std::fs::read_to_string(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        other => other,
    }
}

/// Replaces the file in one step, so that a crash cannot leave half of it.
/// Does nothing and returns `false` when it does not have the text `old`.
pub fn save(path: &Path, text: &str, old: Option<&str>) -> std::io::Result<bool> {
    let dir = path.parent().unwrap_or(Path::new("/"));
    std::fs::create_dir_all(dir)?;
    // Keeps a link, such as one into a folder of dotfiles.
    let target = match std::fs::symlink_metadata(path) {
        Ok(m) if m.is_symlink() => path.canonicalize()?,
        _ => path.to_path_buf(),
    };
    let new = target.with_extension(format!("toml.{}.new", std::process::id()));
    let write = || {
        let mut file = std::fs::File::create(&new)?;
        if let Ok(old) = std::fs::metadata(&target) {
            file.set_permissions(old.permissions())?;
        }
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
        // shortcut: a write between this and the rename is lost, which is a
        // moment too short for a person. Swap the files if programs write it.
        if old.is_some_and(|old| load(&target).ok().as_deref() != Some(old)) {
            return Ok(false);
        }
        std::fs::rename(&new, &target).map(|()| true)
    };
    let saved = write();
    if !matches!(saved, Ok(true)) {
        let _ = std::fs::remove_file(&new);
    }
    saved
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::demo;
    use crate::settings::{Scope, Settings};

    const FILE: &str = r#"# My settings
schema_version = 1

[click]
sensitivity = 40 # softer
click_3 = { action = "Cmd+left", stagger_ms = 20 }

[spoof.slide]
5 = 1

[[trackpad]]
id = "magic-usb-c" # desk
pointer.speed = 80
"#;

    fn change(text: &str, edit: impl Fn(&mut Settings)) -> String {
        let catalog = demo::catalog();
        let user = parse(text, &catalog).unwrap();
        let mut s = Settings::new(demo::catalog(), Layers::default(), user);
        edit(&mut s);
        render(text, s.now(), &catalog).unwrap()
    }

    #[test]
    fn reads_every_form_of_a_value() {
        let catalog = demo::catalog();
        let layers = parse(FILE, &catalog).unwrap();
        let action = Value::Action("super+left".into(), Some(20));
        assert_eq!(layers.shared["click.click_3"], action);
        assert_eq!(layers.shared["spoof.slide.5"], Value::Int(1));
        assert_eq!(layers.sections[0].ids, ["magic-usb-c"]);
        assert_eq!(layers.sections[0].values["pointer.speed"], Value::Int(80));
        assert!(parse("x = ", &catalog).is_err());
        // The driver's own file sets non-sparse settings to their defaults.
        let shipped = parse(include_str!("../../config/default.toml"), &catalog).unwrap();
        for (key, spec) in &catalog.specs {
            let known = shipped.shared.get(key);
            match known {
                None if key.starts_with("spoof.") => assert_eq!(spec.default, Value::Int(0)),
                None if key.starts_with("force.transitions.") => {
                    assert_eq!(spec.default, Value::text("default"))
                }
                _ => assert_eq!(known, Some(&spec.default), "{key}"),
            }
        }
    }

    #[test]
    fn a_change_leaves_the_rest_alone() {
        let pads = demo::trackpads();
        assert_eq!(change(FILE, |_| ()), FILE);
        let new = change(FILE, |s| {
            let values = [("click.sensitivity", Value::Int(64))];
            s.set(&pads[1], Scope::All, &values).unwrap();
            let values = [("pointer.speed", Value::Int(90))];
            s.set(&pads[0], Scope::ThisOne, &values).unwrap();
        });
        let expected = FILE
            .replace("= 40 #", "= 64 #")
            .replace("speed = 80", "speed = 90");
        assert_eq!(new, expected);
    }

    #[test]
    fn adds_and_removes_whole_sections() {
        let pads = demo::trackpads();
        let own = [
            ("pointer.speed", Value::Int(90)),
            ("spoof.click.3", Value::Int(2)),
            ("force.transitions.1", Value::text("continuous")),
        ];
        let new = change(FILE, |s| {
            s.set(&pads[1], Scope::ThisOne, &own).unwrap();
            s.drop_own(&pads[0], None);
            let shared = [("haptics.haptic", Value::Int(9))];
            s.set(&pads[1], Scope::All, &shared).unwrap();
        });
        assert!(!new.contains("magic-usb-c"), "{new}");
        let layers = parse(&new, &demo::catalog()).unwrap();
        assert_eq!(layers.sections.len(), 1);
        assert_eq!(layers.sections[0].ids, ["magic-lightning"]);
        assert_eq!(
            layers.sections[0].values["force.transitions.1"],
            Value::text("continuous")
        );
        assert_eq!(layers.shared["haptics.haptic"], Value::Int(9));
        let back = change(&new, |s| s.drop_own(&pads[1], None));
        assert!(!back.contains("trackpad"), "{back}");
    }

    #[test]
    fn keeps_the_order_that_decides_between_sections() {
        let text = r#"
[[trackpad]] # both
id = ["magic-usb-c", "magic-lightning"]
pointer.speed = 80

[[trackpad]] # from a newer driver
id = "other"
unknown = 1

[[trackpad]] # one
id = "magic-usb-c"
[trackpad.pointer]
speed = 90

[[trackpad]]
id = ["magic-usb-c", "magic-lightning"]
click.sensitivity = 50

[pointer]
speed = 70
"#;
        let catalog = demo::catalog();
        let all = parse(text, &catalog).unwrap();
        assert_eq!(all.sections.len(), 3);
        // Take the first section out, then put it back.
        let mut without = all.clone();
        without.sections.remove(0);
        let gone = render(text, &without, &catalog).unwrap();
        assert!(
            !gone.contains("# both") && gone.contains("unknown = 1"),
            "{gone}"
        );
        let back = render(&gone, &all, &catalog).unwrap();
        assert_eq!(parse(&back, &catalog).unwrap(), all);
        assert!(
            back.contains("# one") && back.contains("unknown = 1"),
            "{back}"
        );
        // One more behind all others.
        let mut more = all.clone();
        more.sections.push(all.sections[1].clone());
        more.sections.push(all.sections[0].clone());
        let new = render(text, &more, &catalog).unwrap();
        assert_eq!(parse(&new, &catalog).unwrap(), more);
    }

    #[test]
    fn changes_sections_written_in_one_line() {
        let text = "trackpad = [{ id = \"magic-usb-c\", pointer.speed = 80 }, { id = \"magic-lightning\", pointer.speed = 90 }]\n";
        let pads = demo::trackpads();
        let new = change(text, |s| s.drop_own(&pads[0], None));
        assert!(!new.contains("80") && new.contains("speed = 90"), "{new}");
        // An undo of that.
        let catalog = demo::catalog();
        let was = parse(text, &catalog).unwrap();
        let back = render(&new, &was, &catalog).unwrap();
        assert_eq!(parse(&back, &catalog).unwrap(), was, "{back}");
    }

    #[test]
    fn starts_a_file_that_is_not_there() {
        let pads = demo::trackpads();
        let values = [("enhanced_clicks", Value::Bool(false))];
        let new = change("", |s| s.set(&pads[0], Scope::All, &values).unwrap());
        assert_eq!(new, "schema_version = 1\nenhanced_clicks = false\n");
    }

    #[test]
    fn saves_through_a_link_and_keeps_its_permissions() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("ltd-app-file-{}", std::process::id()));
        let path = dir.join("config/config.toml");
        assert!(save(&path, "a", Some("")).unwrap());
        let real = dir.join("real.toml");
        std::fs::rename(&path, &real).unwrap();
        std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o600)).unwrap();
        std::os::unix::fs::symlink(&real, &path).unwrap();
        assert!(!save(&path, "c", Some("other")).unwrap());
        assert!(save(&path, "b", Some("a")).unwrap());
        assert_eq!(std::fs::read_to_string(&real).unwrap(), "b");
        assert!(std::fs::symlink_metadata(&path).unwrap().is_symlink());
        let mode = std::fs::metadata(&real).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(load(&path).unwrap(), "");
    }

    #[test]
    fn hashes_like_the_driver() {
        assert_eq!(hash(""), "cbf29ce484222325");
        assert_eq!(hash("a"), "af63dc4c8601ec8c");
    }
}
