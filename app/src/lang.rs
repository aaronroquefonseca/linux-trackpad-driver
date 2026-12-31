//! The languages of the app. The files in `lang/` give each text by its
//! English one. A `|` in an English text and what follows it are never shown:
//! they tell two uses of one word apart.

use gtk::glib;
use std::cell::Cell;
use std::collections::HashMap;
use std::fmt::Display;
use std::sync::OnceLock;

pub struct Language {
    pub code: &'static str,
    /// What its speakers call it.
    pub name: &'static str,
    file: &'static str,
}

const fn language(code: &'static str, name: &'static str, file: &'static str) -> Language {
    Language { code, name, file }
}

/// English first: it needs no file.
pub const LANGUAGES: [Language; 5] = [
    language("en", "English", ""),
    language("es", "Español", include_str!("../lang/es.toml")),
    language(
        "pt_BR",
        "Português (Brasil)",
        include_str!("../lang/pt_BR.toml"),
    ),
    language("zh_CN", "简体中文", include_str!("../lang/zh_CN.toml")),
    language("zh_TW", "繁體中文", include_str!("../lang/zh_TW.toml")),
];

/// The choice to use the system's language.
pub const SYSTEM: &str = "system";

type Texts = HashMap<String, String>;

thread_local! {
    /// The window lives on one thread, and so each test has its own.
    static NOW: Cell<usize> = const { Cell::new(0) };
}

/// A text in the app's language, with its `{names}` filled in.
macro_rules! tr {
    ($text:literal) => {
        $crate::lang::tr($text)
    };
    ($text:literal, $($name:ident = $value:expr),+ $(,)?) => {
        $crate::lang::fill($crate::lang::tr($text), &[$((stringify!($name), &$value)),+])
    };
}

fn texts(language: usize) -> &'static Texts {
    static ALL: [OnceLock<Texts>; LANGUAGES.len()] = [const { OnceLock::new() }; LANGUAGES.len()];
    ALL[language].get_or_init(|| {
        let doc: toml_edit::DocumentMut = LANGUAGES[language].file.parse().unwrap_or_default();
        let text = |(k, v): (&str, &toml_edit::Item)| Some((k.into(), v.as_str()?.into()));
        doc.iter().filter_map(text).collect()
    })
}

/// Use `tr!` for a text that is written in the code.
pub fn tr(text: &str) -> &str {
    match texts(NOW.get()).get(text) {
        Some(translated) => translated,
        None => text.split('|').next().unwrap_or(text),
    }
}

pub fn fill(text: &str, values: &[(&str, &dyn Display)]) -> String {
    let (mut out, mut rest) = (String::new(), text);
    while let Some((before, after)) = rest.split_once('{') {
        let (name, after) = after.split_once('}').unwrap_or((after, ""));
        out += before;
        if let Some((_, value)) = values.iter().find(|v| v.0 == name) {
            out += &value.to_string();
        }
        rest = after;
    }
    out + rest
}

/// The first of the system's languages that the app has.
fn detect<'a>(system: impl IntoIterator<Item = &'a str>) -> usize {
    let known = |name: &str| {
        let is_traditional = ["TW", "HK", "MO", "Hant"].iter().any(|t| name.contains(t));
        position(match name.split(['_', '.', '@']).next()? {
            "zh" if is_traditional => "zh_TW",
            "zh" => "zh_CN",
            "pt" => "pt_BR",
            other => other,
        })
    };
    system.into_iter().find_map(known).unwrap_or(0)
}

fn position(code: &str) -> Option<usize> {
    LANGUAGES.iter().position(|l| l.code == code)
}

/// Before GTK starts: it takes its own texts, and the shapes of Chinese
/// characters, from the environment.
pub fn start(choice: &str) {
    choose(choice);
    if position(choice).is_some() {
        std::env::set_var("LANGUAGE", choice);
    }
}

/// Takes a language's code, or `SYSTEM`.
pub fn choose(choice: &str) {
    // As it was before `start` changed it.
    static SYSTEMS: OnceLock<usize> = OnceLock::new();
    let system = *SYSTEMS.get_or_init(|| {
        let names = glib::language_names();
        detect(names.iter().map(|n| n.as_str()))
    });
    NOW.set(position(choice).unwrap_or(system));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actions::{key_name, COMMON, KEYBOARD};
    use crate::demo;
    use crate::record::{DAYS, FILES};
    use crate::trackpad::Finish;
    use std::collections::BTreeSet;
    use std::path::Path;

    fn in_code(path: &Path, out: &mut BTreeSet<String>) {
        if path.is_dir() {
            for entry in std::fs::read_dir(path).unwrap() {
                in_code(&entry.unwrap().path(), out);
            }
            return;
        }
        let code = std::fs::read_to_string(path).unwrap();
        for (at, call) in code.match_indices("tr!(") {
            if code[..at].ends_with('s') {
                continue; // `include_str!(`
            }
            // The same escapes as in JSON. Others are not texts, like here.
            let after = code[at + call.len()..].trim_start();
            let mut text = serde_json::Deserializer::from_str(after).into_iter();
            if let Some(Ok(text)) = text.next() {
                out.insert(text);
            }
        }
    }

    /// Those that `tr` gets from a list or from the driver.
    fn from_lists() -> BTreeSet<String> {
        let catalog = demo::catalog();
        let keys = catalog.key_names.iter().map(|k| key_name(k));
        let keyboard = KEYBOARD.iter().flat_map(|row| row.iter());
        let finishes = [Finish::White, Finish::Black, Finish::SpaceGray];
        let others = [
            "USB",
            "Bluetooth",
            "Built in",
            "MacBook trackpad",
            "Laptop touchpad",
        ];
        let pads = demo::trackpads().into_iter();
        let pads = pads.filter(|p| !p.model.is_magic()).map(|p| p.name);
        let is_word = |k: &String| k.chars().filter(|c| c.is_alphabetic()).count() > 1;
        keys.chain(keyboard.map(|k| k.1.to_string()))
            .filter(is_word)
            .chain(COMMON.iter().map(|c| c.0.to_string()))
            .chain(finishes.map(|f| f.name().to_string()))
            .chain(others.map(String::from))
            .chain(FILES.iter().chain(&DAYS).map(|name| name.to_string()))
            .chain(pads)
            .collect()
    }

    fn names(text: &str) -> BTreeSet<&str> {
        let names = text.split('{').skip(1);
        names.map(|t| t.split_once('}').unwrap().0).collect()
    }

    #[test]
    fn every_language_has_every_text() {
        let mut wanted = from_lists();
        in_code(Path::new("src"), &mut wanted);
        assert!(wanted.len() > 300);
        for (i, Language { code, file, .. }) in LANGUAGES.iter().enumerate().skip(1) {
            file.parse::<toml_edit::DocumentMut>().unwrap();
            let has: BTreeSet<_> = texts(i).keys().cloned().collect();
            let missing: Vec<_> = wanted.difference(&has).collect();
            let unused: Vec<_> = has.difference(&wanted).collect();
            assert!(missing.is_empty(), "{code} needs {missing:#?}");
            assert!(unused.is_empty(), "{code} has unused {unused:#?}");
            for (english, text) in texts(i) {
                assert!(!text.trim().is_empty(), "{code}: {english}");
                assert_eq!(names(english), names(text), "{code}: {english}");
                // Some widgets would read these as markup.
                assert!(!text.contains(['&', '<']), "{code}: {text}");
                let shortcuts = |t: &str| t.matches('_').count();
                assert_eq!(shortcuts(english), shortcuts(text), "{code}: {text}");
            }
        }
    }

    #[test]
    fn the_first_known_language_of_the_system_wins() {
        for (system, code) in [
            (&["es_MX.UTF-8", "es_MX", "es", "C"][..], "es"),
            (&["pt_PT.UTF-8", "pt_PT", "pt", "C"], "pt_BR"),
            (&["zh_CN.UTF-8", "zh_CN", "zh", "C"], "zh_CN"),
            (&["zh_SG", "zh", "C"], "zh_CN"),
            (&["zh_HK.UTF-8", "zh_HK", "zh", "C"], "zh_TW"),
            (&["de_DE.UTF-8", "de", "es", "C"], "es"),
            (&["en_IE.UTF-8", "en_IE", "en", "es", "C"], "en"),
            (&["fr", "C"], "en"),
            (&["C"], "en"),
        ] {
            assert_eq!(
                LANGUAGES[detect(system.iter().copied())].code,
                code,
                "{system:?}"
            );
        }
    }

    #[test]
    fn values_go_where_the_text_wants_them() {
        let values: [(&str, &dyn Display); 2] = [("a", &"{b}"), ("b", &2)];
        assert_eq!(fill("{b}: {a}.", &values), "2: {b}.");
        assert_eq!(tr("Off|buzz"), "Off");
        assert_eq!(tr("Not in any file"), "Not in any file");
    }
}
