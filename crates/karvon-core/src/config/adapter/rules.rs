use serde_json::Value;

use super::super::{Notice, Report, Section};
use super::targets::Targets;
use super::text;

/// Rule types the engine and mihomo share.
const TYPES: [&str; 20] = [
    "DOMAIN",
    "DOMAIN-KEYWORD",
    "DOMAIN-REGEX",
    "DOMAIN-SUFFIX",
    "DST-PORT",
    "GEOIP",
    "GEOSITE",
    "IN-TYPE",
    "IN-USER",
    "IP-ASN",
    "IP-CIDR",
    "IP-CIDR6",
    "MATCH",
    "NETWORK",
    "PROCESS-NAME",
    "PROCESS-PATH",
    "RULE-SET",
    "SRC-IP-CIDR",
    "SRC-PORT",
    "DOMAIN-WILDCARD",
];
/// Rules that combine others, written as `AND,((DOMAIN,a),(NETWORK,udp)),target`.
const COMBINED_TYPES: [&str; 3] = ["AND", "NOT", "OR"];
/// The payload of these may contain commas, so options cannot follow the target.
const FREE_TEXT_TYPES: [&str; 1] = ["DOMAIN-REGEX"];
/// The only rules that look at the address, and so can be told not to look it up.
const ADDRESS_TYPES: [&str; 5] = ["GEOIP", "IP-ASN", "IP-CIDR", "IP-CIDR6", "RULE-SET"];

/// Why a rule is not in the engine's config.
enum Refusal {
    Unsupported,
    ProviderMissing,
    /// `PASS` means "go on with the next rule", which leaving the rule out also does.
    Pass,
}

struct Rule<'a> {
    kind: String,
    payload: String,
    target: &'a str,
    options: Vec<&'a str>,
}

pub(super) fn adapt(
    rules: Vec<Value>,
    targets: &Targets,
    providers: &Section,
    report: &mut Report,
) -> Vec<String> {
    let mut adapted = Vec::with_capacity(rules.len());
    for rule in rules.iter().filter_map(text) {
        match convert(&rule, targets, providers, report) {
            Ok(rule) => adapted.push(rule),
            Err(Refusal::Unsupported) => report.add(Notice::RuleUnsupported { rule }),
            Err(Refusal::ProviderMissing) => report.add(Notice::RuleProviderMissing { rule }),
            Err(Refusal::Pass) => {}
        }
    }
    adapted
}

fn convert(
    line: &str,
    targets: &Targets,
    providers: &Section,
    report: &mut Report,
) -> Result<String, Refusal> {
    let rule = parse(line).ok_or(Refusal::Unsupported)?;
    let rule = translate(rule, providers)?;
    if rule.target == "PASS" {
        return Err(Refusal::Pass);
    }
    let target = targets.resolve(rule.target).unwrap_or_else(|| {
        report.add(Notice::RuleBlocked {
            rule: line.into(),
            target: rule.target.into(),
        });
        "REJECT"
    });
    let mut parts = vec![rule.kind.as_str()];
    if rule.kind != "MATCH" {
        parts.push(&rule.payload);
    }
    parts.push(target);
    parts.extend(&rule.options);
    Ok(parts.join(","))
}

/// Splits a rule into its parts.
fn parse(line: &str) -> Option<Rule<'_>> {
    let (kind, rest) = line.split_once(',')?;
    let kind = kind.trim().to_uppercase();
    if kind == "MATCH" || kind == "FINAL" {
        let target = rest.split(',').next()?.trim();
        return Some(Rule {
            kind: "MATCH".into(),
            payload: String::new(),
            target,
            options: Vec::new(),
        });
    }
    if COMBINED_TYPES.contains(&kind.as_str()) || FREE_TEXT_TYPES.contains(&kind.as_str()) {
        let (payload, target) = rest.rsplit_once(',')?;
        return Some(Rule {
            kind,
            payload: payload.trim().into(),
            target: target.trim(),
            options: Vec::new(),
        });
    }
    let mut parts = rest.split(',').map(str::trim);
    let payload = parts.next()?;
    Some(Rule {
        kind,
        payload: payload.into(),
        target: parts.next()?,
        options: parts.filter(|option| !option.is_empty()).collect(),
    })
}

/// Rewrites the type, payload and options into what the engine knows.
fn translate<'a>(mut rule: Rule<'a>, providers: &Section) -> Result<Rule<'a>, Refusal> {
    if COMBINED_TYPES.contains(&rule.kind.as_str()) {
        let known = leaf_types(&rule.payload).all(|kind| {
            (TYPES.contains(&kind) && kind != "DOMAIN-WILDCARD") || COMBINED_TYPES.contains(&kind)
        });
        return if known {
            Ok(rule)
        } else {
            Err(Refusal::Unsupported)
        };
    }
    if !TYPES.contains(&rule.kind.as_str()) {
        return Err(Refusal::Unsupported);
    }
    if rule.kind == "RULE-SET" && !providers.contains_key(&rule.payload) {
        return Err(Refusal::ProviderMissing);
    }
    if rule.options.contains(&"src") {
        if !matches!(rule.kind.as_str(), "IP-CIDR" | "IP-CIDR6") {
            return Err(Refusal::Unsupported);
        }
        rule.kind = "SRC-IP-CIDR".into();
    }
    if rule.kind == "DOMAIN-WILDCARD" {
        rule.kind = "DOMAIN-REGEX".into();
        rule.payload = wildcard_to_regex(&rule.payload);
    }
    let looks_at_address = ADDRESS_TYPES.contains(&rule.kind.as_str());
    rule.options
        .retain(|option| *option == "no-resolve" && looks_at_address);
    rule.options.dedup();
    Ok(rule)
}

/// The types used inside a combined rule: every word that directly follows a bracket.
fn leaf_types(payload: &str) -> impl Iterator<Item = &str> {
    payload.split('(').skip(1).filter_map(|part| {
        let kind = part.split(',').next()?.trim();
        (!kind.is_empty()).then_some(kind)
    })
}

/// `*` stands for any text and `?` for one character.
fn wildcard_to_regex(pattern: &str) -> String {
    let mut regex = String::from("^");
    for character in pattern.chars() {
        match character {
            '*' => regex.push_str(".*"),
            '?' => regex.push('.'),
            letter if letter.is_alphanumeric() || letter == '-' => regex.push(letter),
            other => {
                regex.push('\\');
                regex.push(other);
            }
        }
    }
    regex.push('$');
    regex
}
