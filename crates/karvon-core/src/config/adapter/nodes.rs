use std::collections::BTreeSet;

use fancy_regex::Regex;
use serde_json::{Value, json};

use super::super::{Notice, Report, Section, Source};
use super::filter::Filter;
use super::targets::BUILT_IN;
use super::{coerce, take_list, take_section, text};

/// Node types the engine speaks itself. Plugins add the others.
const NATIVE_TYPES: [&str; 14] = [
    "anytls",
    "direct",
    "hysteria",
    "hysteria2",
    "shadowquic",
    "socks5",
    "ss",
    "ssh",
    "tailscale",
    "trojan",
    "tuic",
    "vless",
    "vmess",
    "wireguard",
];

/// A proxy server the engine can use.
#[derive(Debug)]
pub(super) struct Node {
    pub(super) kind: String,
    /// The provider it came from, if it is not listed in the profile itself.
    pub(super) provider: Option<String>,
    pub(super) entry: Section,
}

impl Node {
    pub(super) fn name(&self) -> &str {
        self.entry
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or_default()
    }
}

/// Collects every usable node: first those in the profile, then those of its providers.
pub(super) fn collect(
    profile: &mut Section,
    group_names: &BTreeSet<String>,
    source: Source<'_>,
    report: &mut Report,
) -> Vec<Node> {
    let mut taken: BTreeSet<String> = BUILT_IN.iter().map(|name| (*name).to_owned()).collect();
    taken.extend(group_names.iter().cloned());

    let mut nodes = Vec::new();
    for (index, entry) in take_list(profile, "proxies").into_iter().enumerate() {
        let Some(node) = usable(entry, None, index + 1, source, report) else {
            continue;
        };
        if taken.insert(node.name().to_owned()) {
            nodes.push(node);
        } else {
            report.add(Notice::NodeNameTaken {
                node: node.name().to_owned(),
            });
        }
    }
    for (name, options) in take_section(profile, "proxy-providers") {
        let Value::Object(options) = options else {
            continue;
        };
        for mut node in provided(&name, options, source, report) {
            make_unique(&mut node, &name, &mut taken);
            nodes.push(node);
        }
    }
    drop_unreachable(nodes, group_names, report)
}

/// Returns the nodes of one provider, after its own filter and overrides.
fn provided(
    provider: &str,
    mut options: Section,
    source: Source<'_>,
    report: &mut Report,
) -> Vec<Node> {
    let entries = match source.provider_nodes.get(provider) {
        Some(entries) => entries.iter().cloned().map(Value::Object).collect(),
        None => take_list(&mut options, "payload"),
    };
    if entries.is_empty() {
        report.add(Notice::ProviderMissing {
            provider: provider.into(),
        });
    }
    let mut nodes = Vec::new();
    for (index, entry) in entries.into_iter().enumerate() {
        nodes.extend(usable(entry, Some(provider), index + 1, source, report));
    }
    let filter = Filter::new(&options, report);
    let kept: BTreeSet<String> = filter
        .included(&nodes.iter().collect::<Vec<_>>())
        .into_iter()
        .filter(|node| !filter.excludes(node.name(), Some(&node.kind)))
        .map(|node| node.name().to_owned())
        .collect();
    nodes.retain(|node| kept.contains(node.name()));

    let overrides = take_section(&mut options, "override");
    let renames = renames(&overrides, report);
    for node in &mut nodes {
        apply_overrides(node, &overrides, &renames);
    }
    nodes
}

/// Checks one entry and brings it into the form the engine accepts.
fn usable(
    entry: Value,
    provider: Option<&str>,
    position: usize,
    source: Source<'_>,
    report: &mut Report,
) -> Option<Node> {
    let Value::Object(mut entry) = entry else {
        report.add(Notice::NodeIncomplete { position });
        return None;
    };
    coerce::node(&mut entry);
    let (Some(name), Some(kind)) = (
        entry.get("name").and_then(text),
        entry.get("type").and_then(text),
    ) else {
        report.add(Notice::NodeIncomplete { position });
        return None;
    };
    if !NATIVE_TYPES.contains(&kind.as_str()) && !source.plugins.contains_key(&kind) {
        report.add(Notice::NodeUnsupported { node: name, kind });
        return None;
    }
    if source.rejected.contains(&name) {
        report.add(Notice::NodeRejected { node: name });
        return None;
    }
    if kind == "vmess" {
        entry.entry("alterId").or_insert(json!(0));
        entry.entry("cipher").or_insert(json!("auto"));
    }
    Some(Node {
        kind,
        provider: provider.map(Into::into),
        entry,
    })
}

/// Providers may use the same names; the engine needs each name once.
fn make_unique(node: &mut Node, provider: &str, taken: &mut BTreeSet<String>) {
    let name = node.name().to_owned();
    let mut unique = name.clone();
    let mut copy = 1;
    while !taken.insert(unique.clone()) {
        unique = match copy {
            1 => format!("{name} ({provider})"),
            _ => format!("{name} ({provider} {copy})"),
        };
        copy += 1;
    }
    node.entry.insert("name".into(), unique.into());
}

fn renames(overrides: &Section, report: &mut Report) -> Vec<(Regex, String)> {
    let Some(Value::Array(rules)) = overrides.get("proxy-name") else {
        return Vec::new();
    };
    let mut renames = Vec::new();
    for rule in rules {
        let (Some(pattern), Some(target)) = (
            rule.get("pattern").and_then(text),
            rule.get("target").and_then(text),
        ) else {
            continue;
        };
        match Regex::new(&pattern) {
            Ok(regex) => renames.push((regex, target)),
            Err(_) => report.add(Notice::FilterInvalid { filter: pattern }),
        }
    }
    renames
}

fn apply_overrides(node: &mut Node, overrides: &Section, renames: &[(Regex, String)]) {
    let mut name = node.name().to_owned();
    for (pattern, target) in renames {
        name = pattern.replace_all(&name, target.as_str()).into_owned();
    }
    let part = |key: &str| overrides.get(key).and_then(text).unwrap_or_default();
    let name = format!(
        "{}{name}{}",
        part("additional-prefix"),
        part("additional-suffix")
    );
    for (key, value) in overrides {
        if !matches!(
            key.as_str(),
            "additional-prefix" | "additional-suffix" | "proxy-name"
        ) {
            node.entry.insert(key.clone(), value.clone());
        }
    }
    node.entry.insert("name".into(), name.into());
}

/// Drops nodes that must be reached through a node that is missing.
///
/// Without the link they would be contacted directly, which the user did not ask for.
fn drop_unreachable(
    mut nodes: Vec<Node>,
    group_names: &BTreeSet<String>,
    report: &mut Report,
) -> Vec<Node> {
    loop {
        let known: BTreeSet<String> = nodes.iter().map(|node| node.name().to_owned()).collect();
        let before = nodes.len();
        nodes.retain(|node| {
            let Some(through) = node.entry.get("dialer-proxy").and_then(text) else {
                return true;
            };
            let reachable = through.is_empty()
                || known.contains(&through)
                || group_names.contains(&through)
                || BUILT_IN.contains(&through.as_str());
            if !reachable {
                report.add(Notice::NodeUnreachable {
                    node: node.name().to_owned(),
                    through,
                });
            }
            reachable
        });
        if nodes.len() == before {
            return nodes;
        }
    }
}
