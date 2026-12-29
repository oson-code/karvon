//! What the menu says, as plain data.

use karvon_core::{
    config::Mode,
    session::{Group, Status, TunState},
};

use super::{
    action::{Action, Change},
    state::TrayState,
};
use crate::locale::Locale;

/// Every translated text in the tray menu.
#[cfg(test)]
pub(crate) const TEXT_KEYS: [&str; 15] = [
    "tray.open",
    "tray.quit",
    "tray.more",
    "tray.servers",
    "status.off",
    "status.proxy",
    "status.tun",
    "status.problem",
    "proxy.title",
    "tun.title",
    "mode.title",
    "mode.rule",
    "mode.global",
    "mode.direct",
    "menu.profiles",
];

const MODES: [(Mode, &str); 3] = [
    (Mode::Rule, "mode.rule"),
    (Mode::Global, "mode.global"),
    (Mode::Direct, "mode.direct"),
];

/// How many entries a submenu shows. The others are in the window, because longer menus do not
/// fit on a screen.
const LIMIT: usize = 25;

/// One line of a menu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Entry {
    /// Something to read.
    Text(String),
    Line,
    Item {
        label: String,
        action: Action,
    },
    Check {
        label: String,
        action: Action,
        is_checked: bool,
        is_enabled: bool,
    },
    Menu {
        label: String,
        entries: Vec<Self>,
    },
}

/// Everything the menu depends on.
#[derive(Debug, Clone, Default)]
pub(super) struct View {
    pub(super) locale: Locale,
    pub(super) state: TrayState,
    pub(super) status: Option<Status>,
    pub(super) groups: Vec<Group>,
}

impl View {
    /// The whole menu.
    pub(super) fn entries(&self) -> Vec<Entry> {
        let mut entries = vec![
            Entry::Text(self.text(self.state.text_key())),
            Entry::Line,
            self.proxy(),
        ];
        entries.extend(self.tun());
        entries.extend([
            self.modes(),
            self.servers(),
            self.profiles(),
            Entry::Line,
            self.item("tray.open", Action::Open),
            Entry::Line,
            self.item("tray.quit", Action::Quit),
        ]);
        entries
    }

    fn proxy(&self) -> Entry {
        let status = self.status.as_ref();
        Entry::Check {
            label: self.text("proxy.title"),
            action: Action::Change(Change::ToggleProxy),
            is_checked: status.is_some_and(|status| status.system_proxy),
            is_enabled: status.is_some_and(Status::is_running),
        }
    }

    /// Nothing where Karvon has no TUN.
    fn tun(&self) -> Option<Entry> {
        let status = self.status.as_ref()?;
        (status.tun != TunState::Unsupported).then(|| Entry::Check {
            label: self.text("tun.title"),
            action: Action::Change(Change::ToggleTun),
            is_checked: status.tun == TunState::On,
            is_enabled: status.is_running(),
        })
    }

    fn modes(&self) -> Entry {
        let now = self.status.as_ref().map(|status| status.mode);
        let entries = MODES.map(|(mode, key)| {
            let action = Action::Change(Change::Mode(mode));
            choice(self.text(key), action, now == Some(mode))
        });
        Entry::Menu {
            label: self.text("mode.title"),
            entries: entries.into(),
        }
    }

    /// One submenu for each group the user chooses from.
    fn servers(&self) -> Entry {
        let groups = self.groups.iter().filter(|group| group.selectable);
        Entry::Menu {
            label: self.text("tray.servers"),
            entries: self.limited(groups.map(|group| self.group(group)).collect()),
        }
    }

    fn group(&self, group: &Group) -> Entry {
        let entries = group.members.iter().map(|member| {
            let node = Change::Node {
                group: group.name.clone(),
                member: member.name.clone(),
            };
            let is_chosen = group.now.as_deref() == Some(&member.name);
            choice(member.name.clone(), Action::Change(node), is_chosen)
        });
        Entry::Menu {
            label: match &group.now {
                Some(now) => format!("{}: {now}", group.name),
                None => group.name.clone(),
            },
            entries: self.limited(entries.collect()),
        }
    }

    fn profiles(&self) -> Entry {
        let entries = self.status.iter().flat_map(|status| {
            status.profiles.iter().map(|profile| {
                let action = Action::Change(Change::Profile(profile.id));
                let is_active = status.active == Some(profile.id);
                choice(profile.name.clone(), action, is_active)
            })
        });
        Entry::Menu {
            label: self.text("menu.profiles"),
            entries: self.limited(entries.collect()),
        }
    }

    fn limited(&self, mut entries: Vec<Entry>) -> Vec<Entry> {
        if entries.len() > LIMIT {
            entries.truncate(LIMIT);
            entries.push(self.item("tray.more", Action::Open));
        }
        entries
    }

    fn item(&self, key: &str, action: Action) -> Entry {
        Entry::Item {
            label: self.text(key),
            action,
        }
    }

    fn text(&self, key: &str) -> String {
        self.locale.text(key).to_owned()
    }
}

fn choice(label: String, action: Action, is_checked: bool) -> Entry {
    Entry::Check {
        label,
        action,
        is_checked,
        is_enabled: true,
    }
}

#[cfg(test)]
mod tests {
    use karvon_core::session::Member;

    use super::*;

    fn group(name: &str, now: &str, members: usize) -> Group {
        let member = |number| Member {
            name: format!("n{number}"),
            kind: "Trojan".into(),
            delay: None,
        };
        Group {
            name: name.into(),
            kind: "Selector".into(),
            now: Some(now.into()),
            selectable: true,
            members: (0..members).map(member).collect(),
        }
    }

    fn submenu(entry: &Entry) -> (&str, &[Entry]) {
        match entry {
            Entry::Menu { label, entries } => (label, entries),
            other => panic!("not a submenu: {other:?}"),
        }
    }

    #[test]
    fn a_group_shows_and_checks_the_node_it_uses() {
        let mut automatic = group("Auto", "n0", 2);
        automatic.selectable = false;
        let view = View {
            groups: vec![automatic, group("Main", "n1", 2)],
            ..View::default()
        };
        let servers = view.servers();
        let (_, groups) = submenu(&servers);
        assert_eq!(groups.len(), 1, "nobody chooses in an automatic group");
        let (label, nodes) = submenu(&groups[0]);
        assert_eq!(label, "Main: n1");
        let is_checked =
            |entry: &Entry| matches!(entry, Entry::Check { is_checked, .. } if *is_checked);
        assert!(!is_checked(&nodes[0]) && is_checked(&nodes[1]));
    }

    #[test]
    fn a_long_list_ends_with_a_way_to_the_rest() {
        let view = View {
            groups: vec![group("Main", "n1", 500)],
            ..View::default()
        };
        let servers = view.servers();
        let (_, nodes) = submenu(&submenu(&servers).1[0]);
        assert_eq!(nodes.len(), LIMIT + 1);
        assert_eq!(nodes[LIMIT], view.item("tray.more", Action::Open));
    }

    #[test]
    fn without_an_engine_the_proxy_cannot_be_turned_on() {
        let expected = Entry::Check {
            label: "System proxy".into(),
            action: Action::Change(Change::ToggleProxy),
            is_checked: false,
            is_enabled: false,
        };
        assert_eq!(View::default().proxy(), expected);
    }
}
