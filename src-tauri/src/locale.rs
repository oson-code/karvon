use serde_json::Value;

/// Code and content of every file in `locales/`, listed by the build script.
const BUNDLED: &[(&str, &str)] = include!(concat!(env!("OUT_DIR"), "/locales.rs"));

/// The language every other one falls back to.
const FALLBACK: &str = "en";

/// The texts of one language, read from the same files the interface uses.
#[derive(Debug, Clone)]
pub(crate) struct Locale {
    texts: Value,
}

impl Locale {
    /// Finds a bundled language by its code, such as `uz`.
    pub(crate) fn find(code: &str) -> Option<Self> {
        let (_, json) = BUNDLED.iter().find(|(bundled, _)| *bundled == code)?;
        Some(Self::parse(json))
    }

    /// The language used until the interface reports the user's choice.
    pub(crate) fn fallback() -> Self {
        Self::find(FALLBACK).expect("locales/en.json is always bundled")
    }

    /// Looks up a dotted key such as `tray.quit`; an unknown key is returned unchanged.
    pub(crate) fn text<'a>(&'a self, key: &'a str) -> &'a str {
        key.split('.')
            .try_fold(&self.texts, |node, part| node.get(part))
            .and_then(Value::as_str)
            .unwrap_or(key)
    }

    fn parse(json: &str) -> Self {
        Self {
            texts: serde_json::from_str(json).expect("bundled locale files are checked by tests"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_bundled_language_translates_the_tray() {
        for (code, _) in BUNDLED.iter().copied() {
            let locale = Locale::find(code).unwrap();
            for key in crate::tray::TEXT_KEYS {
                assert_ne!(locale.text(key), key, "{code} is missing {key}");
            }
        }
    }

    #[test]
    fn unknown_keys_stay_visible() {
        assert_eq!(Locale::fallback().text("tray.nope"), "tray.nope");
    }
}
