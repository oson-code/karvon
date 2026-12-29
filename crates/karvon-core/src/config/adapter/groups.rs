use std::collections::BTreeSet;

use serde_json::{Map, Value, json};

use super::super::{Notice, Report, Section};
use super::filter::Filter;
use super::nodes::Node;
use super::{coerce, is_true, targets, text, texts};

const TYPES: [&str; 6] = [
    "fallback",
    "load-balance",
    "relay",
    "select",
    "smart",
    "url-test",
];
/// Options that mean the same to the engine. The ones that pick members are worked out here.
const KEPT_OPTIONS: [&str; 6] = ["icon", "interval", "lazy", "strategy", "tolerance", "url"];

/// The values mihomo uses when a group that tests its members does not set them.
const TEST_URL: &str = "https://www.gstatic.com/generate_204";
const TEST_INTERVAL: u64 = 300;

pub(super) fn names(groups: &[Value]) -> BTreeSet<String> {
    groups
        .iter()
        .filter_map(|group| group.get("name").and_then(text))
        .collect()
}

/// Turns every group into one with a plain list of members.
pub(super) fn expand(groups: Vec<Value>, nodes: &[Node], report: &mut Report) -> Vec<Section> {
    let names = names(&groups);
    let mut seen = BTreeSet::new();
    let mut expanded = Vec::new();
    for (index, group) in groups.into_iter().enumerate() {
        let Value::Object(options) = group else {
            report.add(Notice::GroupIncomplete {
                position: index + 1,
            });
            continue;
        };
        let Some(name) = options.get("name").and_then(text) else {
            report.add(Notice::GroupIncomplete {
                position: index + 1,
            });
            continue;
        };
        if !seen.insert(name.clone()) {
            report.add(Notice::GroupNameTaken { group: name });
            continue;
        }
        let members = members(&options, &names, nodes, report);
        expanded.push(group_entry(name, options, members, report));
    }
    expanded
}

fn group_entry(
    name: String,
    mut options: Section,
    mut members: Vec<String>,
    report: &mut Report,
) -> Section {
    let kind = kind(&name, &options, report);
    if members.is_empty() {
        // mihomo would send the traffic directly, which exposes what the user wanted to proxy.
        report.add(Notice::GroupEmpty {
            group: name.clone(),
        });
        members.push("REJECT".into());
    }
    let mut group = Map::new();
    group.insert("name".into(), name.into());
    group.insert("type".into(), kind.clone().into());
    group.insert("proxies".into(), members.into());
    if is_true(&options, "disable-udp") {
        group.insert("udp".into(), false.into());
    }
    coerce::numbers(&mut options, &["interval", "tolerance"]);
    for key in KEPT_OPTIONS {
        if let Some(value) = options.shift_remove(key) {
            group.insert(key.into(), value);
        }
    }
    if matches!(
        kind.as_str(),
        "fallback" | "load-balance" | "smart" | "url-test"
    ) {
        add_test_defaults(&mut group);
    }
    group
}

fn kind(group: &str, options: &Section, report: &mut Report) -> String {
    let kind = options.get("type").and_then(text).unwrap_or_default();
    if TYPES.contains(&kind.as_str()) {
        return kind;
    }
    report.add(Notice::GroupUnsupported {
        group: group.into(),
        kind,
    });
    "select".into()
}

fn add_test_defaults(group: &mut Section) {
    let has_url = group
        .get("url")
        .and_then(Value::as_str)
        .is_some_and(|url| !url.is_empty());
    if !has_url {
        group.insert("url".into(), TEST_URL.into());
    }
    let has_interval = group
        .get("interval")
        .and_then(Value::as_u64)
        .is_some_and(|seconds| seconds > 0);
    if !has_interval {
        group.insert("interval".into(), json!(TEST_INTERVAL));
    }
}

/// Lists the members in mihomo's order: named ones, the profile's nodes, the providers' nodes.
fn members(
    options: &Section,
    group_names: &BTreeSet<String>,
    nodes: &[Node],
    report: &mut Report,
) -> Vec<String> {
    let filter = Filter::new(options, report);
    let kind_of = |name: &str| {
        let node = nodes.iter().find(|node| node.name() == name);
        node.map(|node| node.kind.as_str())
    };
    let named = texts(options.get("proxies"))
        .into_iter()
        .filter_map(|name| {
            if let Some(name) = targets::built_in(&name) {
                return Some(name.to_owned());
            }
            // A node that was left out is already in the report.
            (group_names.contains(&name) || kind_of(&name).is_some()).then_some(name)
        });
    let picked = picked(options, nodes);
    let picked = filter
        .included(&picked)
        .into_iter()
        .map(|node| node.name().to_owned());

    let mut seen = BTreeSet::new();
    named
        .chain(picked)
        .filter(|name| !filter.excludes(name, kind_of(name)))
        .filter(|name| seen.insert(name.clone()))
        .collect()
}

/// The nodes a group asks for by origin instead of by name.
fn picked<'a>(options: &Section, nodes: &'a [Node]) -> Vec<&'a Node> {
    let everything = is_true(options, "include-all");
    let own = everything || is_true(options, "include-all-proxies");
    let provided = everything || is_true(options, "include-all-providers");
    let used = texts(options.get("use"));
    nodes
        .iter()
        .filter(|node| match &node.provider {
            None => own,
            Some(provider) => provided || used.contains(provider),
        })
        .collect()
}
