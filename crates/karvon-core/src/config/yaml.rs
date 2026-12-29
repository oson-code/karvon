use std::collections::HashMap;

use serde_json::{Map, Number, Value};
use yaml_rust2::{
    parser::{Event, MarkedEventReceiver, Parser},
    scanner::{Marker, TScalarStyle},
};

/// More values than any real profile has. Aliases can multiply a small file into gigabytes.
const MAX_VALUES: usize = 2_000_000;
const MAX_DEPTH: usize = 64;

/// Why a text is not a usable profile.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum YamlError {
    /// The text breaks the YAML syntax.
    #[error("invalid YAML: {0}")]
    Syntax(String),
    /// The text is valid YAML but holds no settings, such as a list of share links.
    #[error("not a config: expected settings such as `proxies:`")]
    NotAConfig,
    /// The text expands to more than any real profile.
    #[error("the config is too large or nested too deeply")]
    TooLarge,
}

/// Reads one YAML mapping.
///
/// Text that only looks like a number to some parsers (`1e5`, `0123`, `1.50`) stays text, because
/// in a profile it is a password or a key. An empty text is an empty mapping.
pub(super) fn parse(text: &str) -> Result<Map<String, Value>, YamlError> {
    let mut builder = Builder::default();
    Parser::new_from_str(text)
        .load(&mut builder, false)
        .map_err(|error| YamlError::Syntax(error.to_string()))?;
    if let Some(error) = builder.error {
        return Err(error);
    }
    match builder.root {
        Some(Value::Object(config)) => Ok(config),
        None | Some(Value::Null) => Ok(Map::new()),
        Some(_) => Err(YamlError::NotAConfig),
    }
}

enum Frame {
    List {
        anchor: usize,
        items: Vec<Value>,
    },
    Mapping {
        anchor: usize,
        entries: Map<String, Value>,
        key: Option<String>,
        merged: Vec<Value>,
    },
}

#[derive(Default)]
struct Builder {
    open: Vec<Frame>,
    anchors: HashMap<usize, Value>,
    values: usize,
    root: Option<Value>,
    error: Option<YamlError>,
}

impl MarkedEventReceiver for Builder {
    fn on_event(&mut self, event: Event, _: Marker) {
        if self.error.is_none()
            && let Err(error) = self.accept(event)
        {
            // The parser cannot be stopped, but dropping the data keeps the memory bounded.
            self.open.clear();
            self.anchors.clear();
            self.error = Some(error);
        }
    }
}

impl Builder {
    fn accept(&mut self, event: Event) -> Result<(), YamlError> {
        match event {
            Event::Scalar(text, style, anchor, tag) => {
                let value = if style == TScalarStyle::Plain && tag.is_none() {
                    plain_scalar(text)
                } else {
                    Value::String(text)
                };
                self.finish(value, anchor)
            }
            Event::Alias(anchor) => {
                let value = self.anchors.get(&anchor).cloned().unwrap_or(Value::Null);
                self.count(size(&value))?;
                self.place(value)
            }
            Event::SequenceStart(anchor, _) => self.enter(Frame::List {
                anchor,
                items: Vec::new(),
            }),
            Event::MappingStart(anchor, _) => self.enter(Frame::Mapping {
                anchor,
                entries: Map::new(),
                key: None,
                merged: Vec::new(),
            }),
            Event::SequenceEnd | Event::MappingEnd => match self.open.pop() {
                Some(Frame::List { anchor, items }) => self.finish(Value::Array(items), anchor),
                Some(Frame::Mapping {
                    anchor,
                    entries,
                    merged,
                    ..
                }) => self.finish(Value::Object(merge(entries, merged)), anchor),
                None => Ok(()),
            },
            _ => Ok(()),
        }
    }

    fn enter(&mut self, frame: Frame) -> Result<(), YamlError> {
        if self.open.len() == MAX_DEPTH {
            return Err(YamlError::TooLarge);
        }
        self.open.push(frame);
        Ok(())
    }

    fn finish(&mut self, value: Value, anchor: usize) -> Result<(), YamlError> {
        self.count(1)?;
        // The parser numbers anchors from 1; 0 means there is none.
        if anchor > 0 {
            self.count(size(&value))?;
            self.anchors.insert(anchor, value.clone());
        }
        self.place(value)
    }

    fn count(&mut self, values: usize) -> Result<(), YamlError> {
        self.values = self.values.saturating_add(values);
        if self.values > MAX_VALUES {
            return Err(YamlError::TooLarge);
        }
        Ok(())
    }

    fn place(&mut self, value: Value) -> Result<(), YamlError> {
        match self.open.last_mut() {
            None => self.root = Some(value),
            Some(Frame::List { items, .. }) => items.push(value),
            Some(Frame::Mapping {
                entries,
                key,
                merged,
                ..
            }) => match key.take() {
                None => *key = Some(key_text(value)?),
                Some(name) if name == "<<" => merged.push(value),
                Some(name) => {
                    entries.insert(name, value);
                }
            },
        }
        Ok(())
    }
}

fn key_text(value: Value) -> Result<String, YamlError> {
    match value {
        Value::String(text) => Ok(text),
        Value::Array(_) | Value::Object(_) => {
            Err(YamlError::Syntax("a key has to be a single value".into()))
        }
        other => Ok(other.to_string()),
    }
}

/// Adds the entries of `<<` mappings that are not set directly; an earlier one wins.
fn merge(mut entries: Map<String, Value>, merged: Vec<Value>) -> Map<String, Value> {
    let sources = merged.into_iter().flat_map(|value| match value {
        Value::Array(items) => items,
        single => vec![single],
    });
    for source in sources {
        let Value::Object(source) = source else {
            continue;
        };
        for (key, value) in source {
            entries.entry(key).or_insert(value);
        }
    }
    entries
}

fn size(value: &Value) -> usize {
    match value {
        Value::Array(items) => 1 + items.iter().map(size).sum::<usize>(),
        Value::Object(entries) => 1 + entries.values().map(size).sum::<usize>(),
        _ => 1,
    }
}

fn plain_scalar(text: String) -> Value {
    match text.as_str() {
        "" | "~" | "null" | "Null" | "NULL" => return Value::Null,
        "true" | "True" | "TRUE" => return Value::Bool(true),
        "false" | "False" | "FALSE" => return Value::Bool(false),
        _ => {}
    }
    match number(&text) {
        Some(number) => Value::Number(number),
        None => Value::String(text),
    }
}

/// Accepts only numbers that are written back exactly as the user typed them.
fn number(text: &str) -> Option<Number> {
    let number = if let Ok(whole) = text.parse::<i64>() {
        Number::from(whole)
    } else if let Ok(whole) = text.parse::<u64>() {
        Number::from(whole)
    } else {
        Number::from_f64(text.parse().ok()?)?
    };
    (number.to_string() == text).then_some(number)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn parsed(text: &str) -> Value {
        Value::Object(parse(text).expect("valid test YAML"))
    }

    #[test]
    fn numbers_that_would_lose_their_spelling_stay_text() {
        assert_eq!(
            parsed("{a: 1e5, b: 0123, c: 1.50, d: 0x1F, e: 99999999999999999999, f: +1, g: .5}"),
            json!({"a": "1e5", "b": "0123", "c": "1.50", "d": "0x1F", "e": "99999999999999999999", "f": "+1", "g": ".5"})
        );
    }

    #[test]
    fn plain_values_get_their_type_and_quoted_ones_stay_text() {
        assert_eq!(
            parsed("{a: 443, b: true, c: ~, d: 1.5, e: \"443\", f: 'true', g: yes, h: -3}"),
            json!({"a": 443, "b": true, "c": null, "d": 1.5, "e": "443", "f": "true", "g": "yes", "h": -3})
        );
    }

    #[test]
    fn anchors_and_merge_keys_are_expanded() {
        let text = "
base: &base {type: http, interval: 60}
extra: &extra {interval: 1, lazy: true}
one: {<<: *base, interval: 5}
two:
  <<: [*base, *extra]
  url: x
";
        let config = parsed(text);
        assert_eq!(config["one"], json!({"type": "http", "interval": 5}));
        assert_eq!(
            config["two"],
            json!({"type": "http", "interval": 60, "lazy": true, "url": "x"})
        );
    }

    #[test]
    fn a_list_of_share_links_is_not_a_config() {
        assert_eq!(parse("dmxlc3M6Ly9hYmM="), Err(YamlError::NotAConfig));
        assert_eq!(parse("- a\n- b"), Err(YamlError::NotAConfig));
        assert!(matches!(parse("a: [1"), Err(YamlError::Syntax(_))));
    }

    #[test]
    fn an_empty_override_changes_nothing() {
        assert_eq!(parse(""), Ok(Map::new()));
        assert_eq!(parse("# only a comment\n"), Ok(Map::new()));
    }

    #[test]
    fn an_alias_bomb_is_refused() {
        let mut text = String::from("a0: &a0 [x, x, x, x, x, x, x, x, x, x]\n");
        for level in 1..12 {
            let previous = vec![format!("*a{}", level - 1); 10].join(", ");
            text.push_str(&format!("a{level}: &a{level} [{previous}]\n"));
        }
        assert_eq!(parse(&text), Err(YamlError::TooLarge));
        assert_eq!(
            parse(&format!("a: {}{}", "[".repeat(100), "]".repeat(100))),
            Err(YamlError::TooLarge)
        );
    }
}
