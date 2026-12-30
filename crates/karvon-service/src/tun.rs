//! The virtual network card that every program's traffic goes through.

use serde_json::{Value, json};

/// What the system calls the card. macOS allows no other form.
pub(crate) const DEVICE: &str = if cfg!(target_os = "macos") {
    "utun1989"
} else {
    "karvon0"
};

/// Where the engine answers questions for names: the address after the card's own.
pub(crate) const DNS: [&str; 2] = ["198.18.0.2", "fdfe:dcba:9876::2"];

/// The engine's settings for the card.
pub(crate) fn section() -> Value {
    let mut section = json!({
        "enable": true,
        "device-id": format!("dev://{DEVICE}"),
        "gateway": "198.18.0.1/30",
        "auto-route": true,
        "auto-detect-interface": true,
        // Windows would also ask the servers of the real network card.
        "strict-route": cfg!(windows),
        "dns-hijack": ["any:53"],
    });
    if has_ipv6() {
        // Without this, IPv6 traffic would go around the engine.
        section["gateway-v6"] = json!("fdfe:dcba:9876::1/126");
    }
    section
}

/// Whether the card can have an IPv6 address. Some systems turn IPv6 off completely.
#[cfg(target_os = "linux")]
pub(crate) fn has_ipv6() -> bool {
    ["all", "default"].iter().all(|card| {
        let setting = format!("/proc/sys/net/ipv6/conf/{card}/disable_ipv6");
        std::fs::read_to_string(setting).is_ok_and(|value| value.trim() == "0")
    })
}

/// Whether the card can have an IPv6 address. On macOS, the engine's own IPv6 traffic would come
/// back to the card.
#[cfg(not(target_os = "linux"))]
pub(crate) fn has_ipv6() -> bool {
    !cfg!(target_os = "macos")
}
