use fancy_regex::Regex;

use super::super::{Notice, Report, Section};
use super::nodes::Node;
use super::text;

/// Picks nodes by name and type, as the `filter` options of groups and providers do.
#[derive(Debug, Default)]
pub(super) struct Filter {
    /// Several patterns also set the order: all matches of the first one come first.
    include: Vec<Regex>,
    exclude: Vec<Regex>,
    excluded_types: Vec<String>,
}

impl Filter {
    pub(super) fn new(options: &Section, report: &mut Report) -> Self {
        let excluded_types = options.get("exclude-type").and_then(text);
        Self {
            include: patterns(options, "filter", report),
            exclude: patterns(options, "exclude-filter", report),
            excluded_types: excluded_types
                .iter()
                .flat_map(|types| types.split('|'))
                .map(|kind| kind.trim().to_lowercase())
                .collect(),
        }
    }

    /// Applies only `filter`, in the order of its patterns.
    pub(super) fn included<'a>(&self, nodes: &[&'a Node]) -> Vec<&'a Node> {
        if self.include.is_empty() {
            return nodes.to_vec();
        }
        let mut chosen: Vec<&Node> = Vec::new();
        for pattern in &self.include {
            for node in nodes {
                let known = chosen.iter().any(|other| other.name() == node.name());
                if !known && matches(pattern, node.name()) {
                    chosen.push(node);
                }
            }
        }
        chosen
    }

    /// Applies `exclude-filter` and `exclude-type`.
    pub(super) fn excludes(&self, name: &str, kind: Option<&str>) -> bool {
        self.exclude.iter().any(|pattern| matches(pattern, name))
            || kind.is_some_and(|kind| self.excludes_type(kind))
    }

    fn excludes_type(&self, kind: &str) -> bool {
        let written_as = match kind {
            "ss" => "shadowsocks",
            "ssr" => "shadowsocksr",
            other => other,
        };
        self.excluded_types
            .iter()
            .any(|excluded| excluded == kind || excluded == written_as)
    }
}

/// A pattern that takes too long to match counts as no match.
fn matches(pattern: &Regex, name: &str) -> bool {
    pattern.is_match(name).unwrap_or(false)
}

fn patterns(options: &Section, key: &str, report: &mut Report) -> Vec<Regex> {
    let Some(text) = options.get(key).and_then(text) else {
        return Vec::new();
    };
    let mut patterns = Vec::new();
    for pattern in text.split('`').filter(|pattern| !pattern.is_empty()) {
        match Regex::new(pattern) {
            Ok(regex) => patterns.push(regex),
            Err(_) => report.add(Notice::FilterInvalid {
                filter: pattern.into(),
            }),
        }
    }
    patterns
}
