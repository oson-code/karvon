use serde::{Deserialize, Serialize};
use sysproxy::{Autoproxy, Sysproxy};

// TODO(debt T-012): some old proxy settings are not restored exactly
//   What:      separate HTTP and SOCKS proxies become one, and Windows forgets an address that was switched off.
//   Why:       someone with such a setup has to enter it again after using Karvon.
//   Done when: every protocol's own address is saved and restored on each system.
/// The proxy settings of the desktop, including those that are switched off.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DesktopProxy {
    /// Whether everything but the addresses in `bypass` goes through `host`.
    pub enabled: bool,
    pub host: String,
    pub port: u16,
    /// Addresses that need no proxy, in the system's own format.
    pub bypass: String,
    /// The script that decides for each address, if one is in use.
    pub script: Option<String>,
}

/// Reads and changes the proxy settings of a desktop.
pub trait Desktop {
    /// Reads the settings.
    ///
    /// # Errors
    ///
    /// Fails if this desktop is not supported.
    fn read(&self) -> Result<DesktopProxy, sysproxy::Error>;

    /// Replaces the settings. Success does not mean that the desktop accepted them.
    ///
    /// # Errors
    ///
    /// Fails if this desktop is not supported, or needs more rights.
    fn write(&self, settings: &DesktopProxy) -> Result<(), sysproxy::Error>;
}

/// The desktop this computer runs.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemDesktop;

impl Desktop for SystemDesktop {
    fn read(&self) -> Result<DesktopProxy, sysproxy::Error> {
        let proxy = Sysproxy::get_system_proxy()?;
        let script = Autoproxy::get_auto_proxy()?;
        Ok(DesktopProxy {
            enabled: proxy.enable,
            host: proxy.host,
            port: proxy.port,
            bypass: proxy.bypass,
            script: script.enable.then_some(script.url),
        })
    }

    fn write(&self, settings: &DesktopProxy) -> Result<(), sysproxy::Error> {
        // On some systems, turning the script off turns everything off, so that comes first.
        let script = Autoproxy::get_auto_proxy()?;
        if script.enable && settings.script.is_none() {
            let off = Autoproxy {
                enable: false,
                ..script
            };
            off.set_auto_proxy()?;
        }
        write_manual(&Sysproxy {
            host: settings.host.clone(),
            port: settings.port,
            bypass: settings.bypass.clone(),
            enable: settings.enabled,
        })?;
        if let Some(url) = &settings.script {
            let on = Autoproxy {
                url: url.clone(),
                enable: true,
            };
            on.set_auto_proxy()?;
        }
        Ok(())
    }
}

/// The library skips the addresses if the proxy is off, but ours must not stay there.
#[cfg(target_os = "linux")]
fn write_manual(proxy: &Sysproxy) -> Result<(), sysproxy::Error> {
    if !proxy.enable {
        proxy.set_enable()?;
        proxy.set_http()?;
        proxy.set_https()?;
        proxy.set_socks()?;
        return proxy.set_bypass();
    }
    proxy.set_system_proxy()
}

#[cfg(target_os = "macos")]
fn write_manual(proxy: &Sysproxy) -> Result<(), sysproxy::Error> {
    /// How `networksetup` calls a list without entries.
    const NO_ENTRIES: &str = "Empty";

    let mut proxy = proxy.clone();
    if proxy.bypass.is_empty() {
        proxy.bypass = NO_ENTRIES.into();
    }
    proxy.set_system_proxy()
}

#[cfg(windows)]
fn write_manual(proxy: &Sysproxy) -> Result<(), sysproxy::Error> {
    proxy.set_system_proxy()
}
