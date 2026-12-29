use std::{collections::BTreeMap, fs, sync::LazyLock};

use serde_json::Value;
use tauri::AppHandle;

use crate::core;

/// Code and content of every file in `locales/`, listed by the build script.
const BUNDLED: &[(&str, &str)] = include!(concat!(env!("OUT_DIR"), "/locales.rs"));

/// The language every other one falls back to.
const FALLBACK: &str = "en";

static ENGLISH: LazyLock<Value> =
    LazyLock::new(|| bundled(FALLBACK).expect("locales/en.json is always bundled"));

/// The texts of one language, read from the same files the interface uses.
#[derive(Debug, Clone)]
pub(crate) struct Locale {
    texts: Value,
}

/// English, until the interface reports the user's choice.
impl Default for Locale {
    fn default() -> Self {
        Self {
            texts: ENGLISH.clone(),
        }
    }
}

impl Locale {
    /// Finds a language by its code, such as `uz`. A file the user added comes first.
    pub(crate) fn find(code: &str, app: &AppHandle) -> Option<Self> {
        let texts = added(app).remove(code).or_else(|| bundled(code))?;
        Some(Self { texts })
    }

    /// Looks up a dotted key such as `tray.quit`. A missing text is shown in English, and an
    /// unknown key unchanged.
    pub(crate) fn text<'a>(&'a self, key: &'a str) -> &'a str {
        find(&self.texts, key)
            .or_else(|| find(&ENGLISH, key))
            .unwrap_or(key)
    }
}

/// Reads the language files the user put into the app's `locales` folder. Unreadable ones are left
/// out.
pub(crate) fn added(app: &AppHandle) -> BTreeMap<String, Value> {
    let files = core::data_dir(app).and_then(|dir| fs::read_dir(dir.join("locales")));
    let files = files.into_iter().flatten().flatten();
    let languages = files.filter_map(|entry| {
        let path = entry.path();
        let code = path.file_stem()?.to_str()?.to_owned();
        let is_json = path
            .extension()
            .is_some_and(|extension| extension == "json");
        let texts = is_json.then(|| fs::read_to_string(&path).ok()).flatten()?;
        let texts: Value = serde_json::from_str(&texts).ok()?;
        texts.is_object().then_some((code, texts))
    });
    languages.collect()
}

fn bundled(code: &str) -> Option<Value> {
    let (_, json) = BUNDLED.iter().find(|(bundled, _)| *bundled == code)?;
    Some(serde_json::from_str(json).expect("bundled locale files are checked by tests"))
}

fn find<'a>(texts: &'a Value, key: &str) -> Option<&'a str> {
    let text = key.split('.').try_fold(texts, |node, part| node.get(part));
    text.and_then(Value::as_str)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_bundled_language_translates_the_tray() {
        for (code, _) in BUNDLED {
            let texts = bundled(code).unwrap();
            for key in crate::tray::TEXT_KEYS {
                assert!(find(&texts, key).is_some(), "{code} is missing {key}");
            }
        }
    }

    #[test]
    fn missing_texts_are_shown_in_english() {
        let texts = serde_json::json!({"tray": {"open": "Offnen"}});
        let locale = Locale { texts };
        assert_eq!(locale.text("tray.open"), "Offnen");
        assert_eq!(locale.text("tray.quit"), "Quit");
        assert_eq!(locale.text("tray.nope"), "tray.nope");
    }
}
