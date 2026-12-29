use serde::Serialize;

/// Something in the profile that Karvon changed or left out.
///
/// The interface shows a translated text for each `code`; the other fields fill it in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "code", rename_all = "kebab-case")]
#[non_exhaustive]
pub enum Notice {
    /// Neither the engine nor a plugin knows this type of node.
    NodeUnsupported { node: String, kind: String },
    /// The engine refused the node's settings.
    NodeRejected { node: String },
    /// The entry has no name or type.
    NodeIncomplete { position: usize },
    /// Another node or group already has this name.
    NodeNameTaken { node: String },
    /// The node has to be reached through one that was left out.
    NodeUnreachable { node: String, through: String },
    /// The provider's nodes have not been downloaded.
    ProviderMissing { provider: String },
    /// The group has an unknown type and lets the user choose instead.
    GroupUnsupported { group: String, kind: String },
    /// Another group already has this name.
    GroupNameTaken { group: String },
    /// The entry has no name.
    GroupIncomplete { position: usize },
    /// A filter is not a valid regular expression and was not used.
    FilterInvalid { filter: String },
    /// Nothing is left in the group, so it blocks its traffic instead of sending it directly.
    GroupEmpty { group: String },
    /// The engine does not know this type of rule.
    RuleUnsupported { rule: String },
    /// The rule's target was left out, so its traffic is blocked.
    RuleBlocked { rule: String, target: String },
    /// The rule refers to a rule provider that does not exist.
    RuleProviderMissing { rule: String },
    /// The engine cannot use this DNS server.
    DnsServerUnsupported { server: String },
    /// Karvon does not support this setting.
    SettingIgnored { setting: String },
}

/// Everything that was changed or left out, in the order it was found.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub struct Report {
    notices: Vec<Notice>,
}

impl Report {
    pub(super) fn add(&mut self, notice: Notice) {
        self.notices.push(notice);
    }

    /// The notices in the order they were found.
    #[must_use]
    pub fn notices(&self) -> &[Notice] {
        &self.notices
    }
}
