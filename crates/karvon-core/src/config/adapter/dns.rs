use serde_json::{Map, Value, json};

use super::super::{Notice, Report, Section};
use super::targets::Targets;
use super::texts;

/// DNS options with the same meaning in the engine.
const SHARED_OPTIONS: [&str; 9] = [
    "enable",
    "fake-ip-filter",
    "fake-ip-range",
    "fake-ip-range6",
    "fallback-filter",
    "ipv6",
    "respect-rules",
    "use-hosts",
    "use-system-hosts",
];
const SERVER_LISTS: [&str; 4] = [
    "default-nameserver",
    "fallback",
    "nameserver",
    "proxy-server-nameserver",
];
const SCHEMES: [&str; 6] = ["dhcp", "https", "system", "tcp", "tls", "udp"];
/// The app decides these.
const OWNED_OPTIONS: [&str; 1] = ["listen"];

pub(super) fn adapt(mut dns: Section, targets: &Targets, report: &mut Report) -> Section {
    let mut adapted = Map::new();
    for option in SHARED_OPTIONS {
        if let Some(value) = dns.shift_remove(option) {
            adapted.insert(option.into(), value);
        }
    }
    // The engine has no `redir-host`; plain answers are what it does.
    if let Some(mode) = dns.shift_remove("enhanced-mode") {
        let is_fake = mode == json!("fake-ip");
        let mode = if is_fake { "fake-ip" } else { "normal" };
        adapted.insert("enhanced-mode".into(), json!(mode));
    }
    for list in SERVER_LISTS {
        let Some(servers) = dns.shift_remove(list) else {
            continue;
        };
        let servers = usable_servers(&servers, targets, report);
        if !servers.is_empty() {
            adapted.insert(list.into(), servers.into());
        }
    }
    // TODO(debt T-017): TUN loads nothing with a name server on the same computer
    //   What:      if the system asks a server such as dnsmasq on 127.0.0.1, and the profile names
    //              no servers, TUN catches what that server asks and answers it with fake addresses.
    //   Why:       no page loads until TUN is off again. systemd-resolved is not affected.
    //   Done when: a page loads with TUN, dnsmasq and such a profile in tun-app-linux.sh.
    // Without the second one, the engine would ask servers in China and at Google.
    for list in ["nameserver", "default-nameserver"] {
        adapted.entry(list).or_insert_with(|| json!(["system"]));
    }
    if let Some(Value::Object(policy)) = dns.shift_remove("nameserver-policy") {
        let policy = usable_policy(policy, targets, report);
        adapted.insert("nameserver-policy".into(), Value::Object(policy));
    }
    for option in dns.keys() {
        if !OWNED_OPTIONS.contains(&option.as_str()) {
            report.add(Notice::SettingIgnored {
                setting: format!("dns.{option}"),
            });
        }
    }
    adapted
}

fn usable_policy(policy: Section, targets: &Targets, report: &mut Report) -> Section {
    let mut usable = Map::new();
    for (domains, servers) in policy {
        // The engine matches domains and rule sets, but has no location lists here.
        if domains.starts_with("geosite:") {
            report.add(Notice::SettingIgnored {
                setting: format!("dns.nameserver-policy: {domains}"),
            });
            continue;
        }
        let servers = usable_servers(&servers, targets, report);
        if !servers.is_empty() {
            usable.insert(domains, servers.into());
        }
    }
    usable
}

fn usable_servers(servers: &Value, targets: &Targets, report: &mut Report) -> Vec<String> {
    let mut usable = Vec::new();
    for server in texts(Some(servers)) {
        match convert(&server, targets) {
            Some(server) => usable.push(server),
            None => report.add(Notice::DnsServerUnsupported { server }),
        }
    }
    usable
}

/// Returns the server as the engine writes it, or `None` if it cannot be used as the user meant.
fn convert(server: &str, targets: &Targets) -> Option<String> {
    let (address, options) = server.split_once('#').unwrap_or((server, ""));
    if let Some((scheme, _)) = address.split_once("://")
        && !SCHEMES.contains(&scheme)
    {
        return None;
    }
    // Only the proxy to use has an equivalent. Leaving it out would send the request directly.
    let proxy = options.split('&').find(|option| !option.contains('='));
    match proxy.filter(|proxy| !proxy.is_empty()) {
        None => Some(address.into()),
        Some(proxy) => Some(format!("{address}#{}", targets.resolve(proxy)?)),
    }
}
