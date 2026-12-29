//! Rewrites a mihomo-style config into the subset the bundled engine understands.

mod coerce;
mod dns;
mod filter;
mod groups;
mod nodes;
mod rules;
mod targets;

use serde_json::{Map, Value, json};

use super::{Notice, Report, Section, Settings, Source};
use targets::Targets;

/// Keys the engine and mihomo understand the same way.
const SHARED_KEYS: [&str; 4] = ["hosts", "ipv6", "rule-providers", "unified-delay"];

pub(super) fn adapt(mut profile: Section, source: Source<'_>) -> (Section, Report) {
    let mut report = Report::default();
    let raw_groups = take_list(&mut profile, "proxy-groups");
    let group_names = groups::names(&raw_groups);
    let nodes = nodes::collect(&mut profile, &group_names, source, &mut report);
    let groups = groups::expand(raw_groups, &nodes, &mut report);
    let targets = Targets::new(&nodes, &groups);
    let raw_rules = take_list(&mut profile, "rules");
    let rule_providers = rule_providers(&mut profile);
    let rules = rules::adapt(raw_rules, &targets, &rule_providers, &mut report);
    let dns = dns::adapt(take_section(&mut profile, "dns"), &targets, &mut report);

    let mut config = Map::new();
    config.insert("plugins".into(), plugins(&nodes, source));
    config.insert("dns".into(), Value::Object(dns));
    geo_databases(&mut profile, &mut config);
    for key in SHARED_KEYS {
        if let Some(value) = profile.shift_remove(key) {
            config.insert(key.into(), value);
        }
    }
    config.insert("rule-providers".into(), Value::Object(rule_providers));
    config.insert(
        "proxies".into(),
        nodes.into_iter().map(|node| node.entry).collect(),
    );
    config.insert("proxy-groups".into(), groups.into_iter().collect());
    config.insert("rules".into(), rules.into());
    report_leftovers(&profile, &mut report);
    (config, report)
}

/// Declares only the plugins that are used, because the engine compiles each one at start.
fn plugins(nodes: &[nodes::Node], source: Source<'_>) -> Value {
    nodes
        .iter()
        .filter_map(|node| {
            let path = source.plugins.get(&node.kind)?;
            Some((node.kind.clone(), json!({"path": path})))
        })
        .collect::<Map<_, _>>()
        .into()
}

/// The engine names the download addresses of the location databases differently.
fn geo_databases(profile: &mut Section, config: &mut Section) {
    let mut urls = take_section(profile, "geox-url");
    if let Some(url) = urls.shift_remove("mmdb") {
        config.insert("mmdb-download-url".into(), url);
    }
    if let Some(url) = urls.shift_remove("asn") {
        config.insert("asn-mmdb-download-url".into(), url);
    }
    if let Some(url) = urls.shift_remove("geosite") {
        config.insert("geosite-download-url".into(), json!([url]));
    }
}

/// Keeps each provider's file inside the engine's folder, whatever path the profile asks for.
fn rule_providers(profile: &mut Section) -> Section {
    let mut providers = take_section(profile, "rule-providers");
    for (index, provider) in providers.values_mut().enumerate() {
        if let Value::Object(provider) = provider
            && provider.get("type").and_then(Value::as_str) == Some("http")
        {
            provider.insert("path".into(), json!(format!("rule-providers/{index}")));
            coerce::numbers(provider, &["interval"]);
        }
    }
    providers
}

fn report_leftovers(profile: &Section, report: &mut Report) {
    for setting in profile.keys() {
        if !Settings::OWNED_KEYS.contains(&setting.as_str()) {
            report.add(Notice::SettingIgnored {
                setting: setting.clone(),
            });
        }
    }
}

fn take_list(from: &mut Section, key: &str) -> Vec<Value> {
    match from.shift_remove(key) {
        Some(Value::Array(items)) => items,
        _ => Vec::new(),
    }
}

fn take_section(from: &mut Section, key: &str) -> Section {
    match from.shift_remove(key) {
        Some(Value::Object(section)) => section,
        _ => Map::new(),
    }
}

/// Reads a list of texts; mihomo also takes a single one.
fn texts(value: Option<&Value>) -> Vec<String> {
    match value {
        Some(Value::Array(items)) => items.iter().filter_map(text).collect(),
        Some(single) => text(single).into_iter().collect(),
        None => Vec::new(),
    }
}

fn text(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        Value::Bool(flag) => Some(flag.to_string()),
        _ => None,
    }
}

fn is_true(section: &Section, key: &str) -> bool {
    section.get(key) == Some(&Value::Bool(true))
}
