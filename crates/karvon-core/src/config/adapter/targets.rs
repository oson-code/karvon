use std::collections::BTreeSet;

use serde_json::Value;

use super::super::Section;
use super::nodes::Node;

/// Names that mean something to mihomo without being defined in the profile.
pub(super) const BUILT_IN: [&str; 6] = [
    "COMPATIBLE",
    "DIRECT",
    "GLOBAL",
    "PASS",
    "REJECT",
    "REJECT-DROP",
];

/// Translates a built-in target to the engine's name for it.
///
/// `PASS` has none: it means "go on with the next rule".
pub(super) fn built_in(name: &str) -> Option<&'static str> {
    match name {
        "DIRECT" | "COMPATIBLE" => Some("DIRECT"),
        "REJECT" | "REJECT-DROP" => Some("REJECT"),
        "GLOBAL" => Some("GLOBAL"),
        _ => None,
    }
}

/// Every place traffic can be sent to.
#[derive(Debug)]
pub(super) struct Targets {
    names: BTreeSet<String>,
}

impl Targets {
    pub(super) fn new(nodes: &[Node], groups: &[Section]) -> Self {
        let nodes = nodes.iter().map(|node| node.name().to_owned());
        let groups = groups
            .iter()
            .filter_map(|group| group.get("name").and_then(Value::as_str))
            .map(ToOwned::to_owned);
        Self {
            names: nodes.chain(groups).collect(),
        }
    }

    /// Returns the engine's name for `target`, or `None` if it does not exist.
    pub(super) fn resolve<'a>(&self, target: &'a str) -> Option<&'a str> {
        built_in(target).or_else(|| self.names.contains(target).then_some(target))
    }
}
