//! The settings file: reading it, and changing single settings in it without
//! touching the rest, comments included.

use crate::settings::{all_ids, different, Catalog, Layer, Layers, Section, Value};
use serde_json::{json, Value as Json};
use std::io::Write;
use std::path::Path;
use toml_edit::{Array, DocumentMut, InlineTable, Item, Table, TableLike};

fn read_doc(text: &str) -> Result<DocumentMut, String> {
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
        // Later ones win, so two about the same trackpads work like one there.
        if let Some(at) = layers.sections.iter().position(|s| s.ids == ids) {
            let mut all = layers.sections.remove(at).values;
            all.extend(values);
            values = all;
        }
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
    let empty = Layer::new();
    for of in all_ids(&from, to) {
        let find = |l: &'_ Layers| -> Layer {
            let found = l.sections.iter().find(|s| s.ids == *of);
            found.map_or_else(|| empty.clone(), |s| s.values.clone())
        };
        let (was, now) = (find(&from), find(to));
        let keys = different(&was, &now);
        if keys.is_empty() {
            continue;
        }
        if !sections(&mut doc).iter().any(|s| ids(*s) == *of) {
            let mut section = Table::new();
            section["id"] = match of.as_slice() {
                [one] => toml_edit::value(one),
                all => toml_edit::value(all.iter().collect::<Array>()),
            };
            let all = doc
                .entry("trackpad")
                .or_insert(Item::ArrayOfTables(Default::default()));
            // Otherwise the check below reports it.
            if let Some(all) = all.as_array_of_tables_mut() {
                all.push(section);
            }
        }
        for key in keys {
            let mut all = sections(&mut doc);
            all.retain(|s| ids(*s) == *of);
            let last = all.pop();
            all.iter_mut().for_each(|s| remove(*s, &key));
            match (last, now.get(&key)) {
                (Some(section), Some(value)) => put(section, &key, value),
                (Some(section), None) => remove(section, &key),
                (None, _) => {}
            }
        }
        let all = doc.get_mut("trackpad");
        if let Some(all) = all.and_then(Item::as_array_of_tables_mut) {
            all.retain(|s| ids(s) != *of || s.len() > 1);
            if all.is_empty() {
                doc.remove("trackpad");
            }
        }
    }
    let out = doc.to_string();
    match parse(&out, catalog) {
        Ok(layers) if same(&layers, to) => Ok(out),
        _ => Err("The settings file is written in a way the app cannot change.".into()),
    }
}

/// The order of sections about other trackpads does not matter.
fn same(a: &Layers, b: &Layers) -> bool {
    a.shared == b.shared
        && a.sections.len() == b.sections.len()
        && a.sections.iter().all(|s| b.sections.contains(s))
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
pub fn save(path: &Path, text: &str) -> std::io::Result<()> {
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
        std::fs::rename(&new, &target)
    };
    write().inspect_err(|_| drop(std::fs::remove_file(&new)))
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
id = ["magic-usb-c", "aa:bb"] # desk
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
        assert_eq!(layers.sections[0].ids, ["magic-usb-c", "aa:bb"]);
        assert_eq!(layers.sections[0].values["pointer.speed"], Value::Int(80));
        assert!(parse("x = ", &catalog).is_err());
        // The driver's own file sets every setting to its default.
        let shipped = parse(include_str!("../../config/default.toml"), &catalog).unwrap();
        for (key, spec) in &catalog.specs {
            let known = shipped.shared.get(key);
            assert!(
                known == Some(&spec.default) || key.starts_with("spoof."),
                "{key}"
            );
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
        assert_eq!(layers.shared["haptics.haptic"], Value::Int(9));
        let back = change(&new, |s| s.drop_own(&pads[1], None));
        assert!(!back.contains("trackpad"), "{back}");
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
        save(&path, "a").unwrap();
        let real = dir.join("real.toml");
        std::fs::rename(&path, &real).unwrap();
        std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o600)).unwrap();
        std::os::unix::fs::symlink(&real, &path).unwrap();
        save(&path, "b").unwrap();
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
