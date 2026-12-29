use serde::Serialize;

use crate::{
    config::Mode,
    engine::{Proxies, Proxy},
};

/// The group that global mode uses. The engine makes it from everything in the profile.
const GLOBAL: &str = "GLOBAL";

/// The kind of group the user chooses from by hand; the engine decides for the others.
const SELECTOR: &str = "Selector";

/// A group of nodes to choose from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Group {
    pub name: String,
    pub kind: String,
    /// The member in use.
    pub now: Option<String>,
    /// Whether the user decides which member is used.
    pub selectable: bool,
    pub members: Vec<Member>,
}

/// A node, or another group, inside a group.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Member {
    pub name: String,
    pub kind: String,
    /// Milliseconds in the last latency test, 0 if there was no answer, nothing if it was never
    /// tested.
    pub delay: Option<u64>,
}

/// Lists the groups named in `order`, which the engine itself does not keep.
pub(super) fn collect(proxies: &Proxies, order: &[String], mode: Mode) -> Vec<Group> {
    let global = (mode == Mode::Global).then_some(GLOBAL);
    global
        .into_iter()
        .chain(order.iter().map(String::as_str))
        .filter_map(|name| group(name, proxies))
        .collect()
}

fn group(name: &str, proxies: &Proxies) -> Option<Group> {
    let proxy = proxies.get(name).filter(|proxy| !proxy.hidden)?;
    let members = proxy.all.as_ref()?.iter().filter_map(|name| {
        Some(Member {
            name: name.clone(),
            kind: proxies.get(name)?.kind.clone(),
            delay: delay(name, proxies),
        })
    });
    Some(Group {
        name: name.to_owned(),
        kind: proxy.kind.clone(),
        now: proxy.now.clone(),
        selectable: proxy.kind == SELECTOR,
        members: members.collect(),
    })
}

/// The latency of a node, or of the node that a group uses.
fn delay(name: &str, proxies: &Proxies) -> Option<u64> {
    let mut proxy: &Proxy = proxies.get(name)?;
    // Groups can hold groups; the engine refuses circles, and the limit makes sure of it.
    for _ in 0..proxies.len() {
        match &proxy.now {
            Some(now) => proxy = proxies.get(now)?,
            None => break,
        }
    }
    proxy.history.last().map(|test| test.delay)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn proxies() -> Proxies {
        serde_json::from_value(json!({
            "GLOBAL": {"type": "Selector", "all": ["B", "n1"], "now": "n1"},
            "B": {"type": "Selector", "all": ["A", "n1", "gone"], "now": "A"},
            "A": {"type": "URLTest", "all": ["n1", "n2"], "now": "n2"},
            "Secret": {"type": "Selector", "all": ["n1"], "now": "n1", "hidden": true},
            "n1": {"type": "Vless", "history": [{"delay": 80}, {"delay": 0}]},
            "n2": {"type": "Trojan", "history": [{"delay": 120}]},
        }))
        .unwrap()
    }

    #[test]
    fn groups_keep_the_profiles_order_and_show_the_latest_test() {
        let order = ["B", "A", "Secret"].map(String::from);
        let groups = collect(&proxies(), &order, Mode::Rule);

        let names: Vec<&str> = groups.iter().map(|group| group.name.as_str()).collect();
        assert_eq!(names, ["B", "A"]);
        assert!(groups[0].selectable && !groups[1].selectable);
        let delays: Vec<_> = groups[0].members.iter().map(|node| node.delay).collect();
        assert_eq!(
            delays,
            [Some(120), Some(0)],
            "a group has the delay of its node"
        );
    }

    #[test]
    fn global_mode_shows_its_own_group_first() {
        let groups = collect(&proxies(), &["A".into()], Mode::Global);
        assert_eq!(groups[0].name, GLOBAL);
    }
}
