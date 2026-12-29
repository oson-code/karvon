use std::collections::BTreeSet;

use serde_json::json;

use super::{Prepared, Section};

/// Finds the nodes that make the engine refuse `prepared`.
///
/// `accepts` is asked about small configs that hold some of the nodes and nothing else. Halving
/// the list needs few questions, because usually one or two nodes of hundreds are at fault.
/// Returns an empty set if the nodes are not the reason.
///
/// # Errors
///
/// Passes on the first error of `accepts`, such as an engine that cannot be started.
pub fn find_rejected_nodes<E>(
    prepared: &Prepared,
    mut accepts: impl FnMut(&str) -> Result<bool, E>,
) -> Result<BTreeSet<String>, E> {
    let nodes: Vec<&Section> = prepared.nodes().collect();
    let plugins = prepared.config.get("plugins");
    let mut rejected = BTreeSet::new();
    let mut suspects = vec![nodes.as_slice()];
    while let Some(part) = suspects.pop() {
        // A node reached through another one is only valid next to it, so the link is left out.
        let proxies: Vec<Section> = part.iter().map(|node| without_link(node)).collect();
        let mut config = json!({"proxies": proxies, "rules": ["MATCH,DIRECT"]});
        if let Some(plugins) = plugins {
            config["plugins"] = plugins.clone();
        }
        if part.is_empty() || accepts(&config.to_string())? {
            continue;
        }
        match part {
            [node] => rejected.extend(
                node.get("name")
                    .and_then(|name| name.as_str())
                    .map(Into::into),
            ),
            _ => {
                let (left, right) = part.split_at(part.len() / 2);
                suspects.extend([left, right]);
            }
        }
    }
    Ok(rejected)
}

fn without_link(node: &Section) -> Section {
    let mut node = node.clone();
    node.shift_remove("dialer-proxy");
    node
}
