//! Turns a mihomo-style profile into a config the bundled engine accepts.
//!
//! The engine refuses a whole config for one entry it does not know. [`prepare`] rewrites what it
//! can, leaves out what it cannot, and lists every such change in a [`Report`] for the user.

mod adapter;
mod isolate;
mod overrides;
mod report;
mod settings;
mod yaml;

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Map, Value};

pub use isolate::find_rejected_nodes;
pub use report::{Notice, Report};
pub use settings::{LanAccess, LogLevel, Mode, Settings, Traffic};
pub use yaml::YamlError;

/// A YAML mapping, in the order the user wrote it.
pub type Section = Map<String, Value>;

/// Where the config comes from.
#[derive(Debug, Clone, Copy)]
pub struct Source<'a> {
    /// The subscription as it was downloaded.
    pub profile: &'a str,
    /// The user's own changes as YAML, applied in order.
    pub overrides: &'a [&'a str],
    /// The downloaded nodes of each proxy provider, by provider name.
    pub provider_nodes: &'a BTreeMap<String, Vec<Section>>,
    /// The plugin file for each node type the engine lacks, relative to its working directory.
    pub plugins: &'a BTreeMap<String, String>,
    /// Nodes the engine has refused before; they are left out.
    pub rejected: &'a BTreeSet<String>,
}

/// A config for the engine, and what had to change to get there.
#[derive(Debug, Clone, PartialEq)]
pub struct Prepared {
    config: Section,
    report: Report,
}

impl Prepared {
    /// The config as the engine reads it. JSON is valid YAML, and leaves no doubt about whether a
    /// value such as `1e5` is text or a number.
    #[must_use]
    pub fn to_json(&self) -> String {
        Value::Object(self.config.clone()).to_string()
    }

    /// The nodes that made it into the config.
    pub fn nodes(&self) -> impl Iterator<Item = &Section> {
        self.config
            .get("proxies")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_object)
    }

    /// The names of the groups, in the profile's order.
    pub fn groups(&self) -> impl Iterator<Item = &str> {
        self.config
            .get("proxy-groups")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|group| group.get("name")?.as_str())
    }

    /// What was changed or left out.
    #[must_use]
    pub fn report(&self) -> &Report {
        &self.report
    }
}

/// Whether a profile lists any nodes, itself or through providers.
///
/// # Errors
///
/// Fails if the profile is not a YAML mapping.
pub fn has_nodes(profile: &str) -> Result<bool, YamlError> {
    let profile = yaml::parse(profile)?;
    let nodes = profile.get("proxies").and_then(Value::as_array);
    let providers = profile.get("proxy-providers").and_then(Value::as_object);
    Ok(nodes.is_some_and(|nodes| !nodes.is_empty())
        || providers.is_some_and(|providers| !providers.is_empty()))
}

/// The address of every proxy provider that has to be downloaded, by provider name.
///
/// # Errors
///
/// Fails if the profile is not a YAML mapping.
pub fn provider_links(profile: &str) -> Result<BTreeMap<String, String>, YamlError> {
    let mut profile = yaml::parse(profile)?;
    let Some(Value::Object(providers)) = profile.shift_remove("proxy-providers") else {
        return Ok(BTreeMap::new());
    };
    let links = providers.into_iter().filter_map(|(name, options)| {
        let is_http = options.get("type").and_then(Value::as_str) == Some("http");
        let url = options.get("url").and_then(Value::as_str)?;
        is_http.then(|| (name, url.to_owned()))
    });
    Ok(links.collect())
}

/// Reads the nodes of a downloaded proxy provider.
///
/// # Errors
///
/// Fails if the text is not a YAML mapping. Lists of share links are not supported.
pub fn provider_nodes(text: &str) -> Result<Vec<Section>, YamlError> {
    // TODO(debt T-015): lists of share links are not read
    //   What:      a subscription or server list made of `vless://` or `ss://` links is refused; only
    //              Clash profiles work.
    //   Why:       some providers offer nothing else, and mihomo reads such lists in proxy providers.
    //   Done when: a list of share links, plain or in base64, gives the same servers as in mihomo.
    let Some(Value::Array(nodes)) = yaml::parse(text)?.shift_remove("proxies") else {
        return Ok(Vec::new());
    };
    let nodes = nodes.into_iter().filter_map(|node| match node {
        Value::Object(node) => Some(node),
        _ => None,
    });
    Ok(nodes.collect())
}

/// Builds the engine's config from a profile, the user's overrides and the app's settings.
///
/// # Errors
///
/// Fails if the profile or an override is not a YAML mapping.
pub fn prepare(source: Source<'_>, settings: &Settings) -> Result<Prepared, YamlError> {
    let mut config = yaml::parse(source.profile)?;
    for text in source.overrides {
        overrides::apply(&mut config, yaml::parse(text)?);
    }
    let (mut config, report) = adapter::adapt(config, source);
    settings.apply(&mut config);
    Ok(Prepared { config, report })
}
