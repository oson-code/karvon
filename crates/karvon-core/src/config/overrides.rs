use serde_json::{Map, Value};

/// Merges the user's changes into the profile.
///
/// Mappings are merged key by key and everything else is replaced. `prepend-rules` and
/// `append-rules` add to the profile's rules instead, so they survive its updates.
pub(super) fn apply(config: &mut Map<String, Value>, mut changes: Map<String, Value>) {
    let first = take_list(&mut changes, "prepend-rules");
    let last = take_list(&mut changes, "append-rules");
    merge(config, changes);
    if first.is_empty() && last.is_empty() {
        return;
    }
    let own = take_list(config, "rules");
    let rules = first.into_iter().chain(own).chain(last).collect();
    config.insert("rules".into(), Value::Array(rules));
}

fn merge(target: &mut Map<String, Value>, changes: Map<String, Value>) {
    for (key, change) in changes {
        match (target.get_mut(&key), change) {
            (Some(Value::Object(old)), Value::Object(new)) => merge(old, new),
            (_, change) => {
                target.insert(key, change);
            }
        }
    }
}

fn take_list(from: &mut Map<String, Value>, key: &str) -> Vec<Value> {
    match from.shift_remove(key) {
        Some(Value::Array(items)) => items,
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::yaml;
    use serde_json::json;

    fn merged(profile: &str, changes: &[&str]) -> Value {
        let mut config = yaml::parse(profile).expect("valid profile");
        for change in changes {
            apply(&mut config, yaml::parse(change).expect("valid override"));
        }
        Value::Object(config)
    }

    #[test]
    fn mappings_merge_and_other_values_are_replaced() {
        assert_eq!(
            merged(
                "{dns: {enable: false, nameserver: [a]}, mode: rule}",
                &["{dns: {enable: true, nameserver: [b]}}"]
            ),
            json!({"dns": {"enable": true, "nameserver": ["b"]}, "mode": "rule"})
        );
    }

    #[test]
    fn rules_are_added_around_the_profile_and_later_overrides_go_outside() {
        assert_eq!(
            merged(
                "rules: [own]",
                &[
                    "{prepend-rules: [global-first], append-rules: [global-last]}",
                    "prepend-rules: [profile-first]"
                ]
            ),
            json!({"rules": ["profile-first", "global-first", "own", "global-last"]})
        );
    }
}
