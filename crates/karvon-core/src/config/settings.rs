use serde_json::{Map, Value, json};

pub use crate::engine::Mode;

/// Who may use the local proxy port.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum LanAccess {
    /// Only programs on this computer.
    #[default]
    ThisComputer,
    /// Every device on the network.
    Network,
}

/// Whose traffic the engine gets.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Traffic {
    /// Programs that use the local port, by themselves or because of the system proxy.
    #[default]
    LocalPort,
    /// Every program, through a virtual network card. Only the privileged helper can create it, so
    /// it adds that part of the config itself.
    Tun,
}

/// How much the engine writes to its log.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum LogLevel {
    Debug,
    #[default]
    Info,
    Warning,
    Error,
}

/// What the app decides, whatever the profile says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    /// The local port for HTTP and SOCKS.
    pub mixed_port: u16,
    pub lan_access: LanAccess,
    pub traffic: Traffic,
    pub mode: Mode,
    pub log_level: LogLevel,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            mixed_port: 7890,
            lan_access: LanAccess::default(),
            traffic: Traffic::default(),
            mode: Mode::default(),
            log_level: LogLevel::default(),
        }
    }
}

impl Settings {
    /// Profile keys that these settings replace, or that would open a door into the app.
    pub(super) const OWNED_KEYS: [&'static str; 27] = [
        "allow-lan",
        "bind-address",
        "external-controller",
        "external-controller-cors",
        "external-controller-ipc",
        "external-controller-pipe",
        "external-controller-tls",
        "external-controller-unix",
        "external-doh-server",
        "external-ui",
        "external-ui-name",
        "external-ui-url",
        "interface-name",
        "log-level",
        "mixed-port",
        "mode",
        "plugins",
        "port",
        "profile",
        "redir-port",
        "routing-mark",
        "secret",
        "skip-auth-prefixes",
        "socks-port",
        "tls",
        "tproxy-port",
        "tun",
    ];

    pub(super) fn apply(&self, config: &mut Map<String, Value>) {
        let (allow_lan, bind_address) = match self.lan_access {
            LanAccess::ThisComputer => (false, "127.0.0.1"),
            LanAccess::Network => (true, "*"),
        };
        let log_level = match self.log_level {
            LogLevel::Debug => "debug",
            LogLevel::Info => "info",
            LogLevel::Warning => "warning",
            LogLevel::Error => "error",
        };
        let own = [
            ("mixed-port", json!(self.mixed_port)),
            ("allow-lan", json!(allow_lan)),
            ("bind-address", json!(bind_address)),
            ("mode", json!(self.mode.name())),
            ("log-level", json!(log_level)),
            // The engine remembers the chosen node of each group between runs.
            (
                "profile",
                json!({"store-selected": true, "store-fake-ip": true}),
            ),
        ];
        for (key, value) in own {
            config.insert(key.into(), value);
        }
        if self.traffic == Traffic::Tun {
            answer_dns(config);
        }
    }
}

/// Programs that know nothing of the engine look up names by themselves and then only use the
/// address. The engine has to give them these answers to know which name an address stands for;
/// the profile's rules are about names.
fn answer_dns(config: &mut Map<String, Value>) {
    /// Names that only the local network knows, and one that Windows expects a certain answer for.
    const REAL_ANSWERS: [&str; 3] = ["+.lan", "+.local", "+.msftncsi.com"];

    let dns = config.entry("dns").or_insert_with(|| json!({}));
    if let Value::Object(dns) = dns {
        dns.insert("enable".into(), json!(true));
        dns.entry("enhanced-mode").or_insert(json!("fake-ip"));
        dns.entry("fake-ip-filter").or_insert(json!(REAL_ANSWERS));
    }
}
