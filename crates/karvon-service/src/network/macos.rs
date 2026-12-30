use std::{io, sync::mpsc, thread};

use system_configuration::{
    core_foundation::{
        array::CFArray,
        base::{CFType, TCFType as _},
        dictionary::CFDictionary,
        string::CFString,
    },
    dynamic_store::{SCDynamicStore, SCDynamicStoreBuilder},
};
use tokio::sync::oneshot;

use super::succeeds;
use crate::tun;

/// The name of our entry among the system's network services.
const SERVICE: &str = "State:/Network/Service/io.github.oson-code.karvon";

/// The addresses of the public IPv6 internet. Local ones keep working.
const PUBLIC_IPV6: &str = "2000::/3";

/// The system asks the engine for names as long as this exists. macOS also forgets it by itself
/// when the helper ends, in whatever way.
#[derive(Debug)]
pub(crate) struct EngineDns {
    _until_dropped: mpsc::Sender<()>,
}

impl EngineDns {
    /// Makes macOS ask the engine. It would ask the router otherwise, which is reached without the
    /// engine because it is in the local network.
    ///
    /// Also blocks the public IPv6 internet, which would go around the engine. Programs then use
    /// IPv4.
    // TODO(debt T-020): macOS has no IPv6 while TUN is on
    //   What:      the engine cannot send its own IPv6 traffic around TUN if the router has a local
    //              address, which is usual, so the helper blocks IPv6 instead.
    //   Why:       servers that only have an IPv6 address cannot be reached.
    //   Done when: a page loads over IPv6 with TUN on a Mac, directly and through a server.
    pub(crate) async fn set() -> io::Result<Self> {
        let (until_dropped, dropped) = mpsc::channel();
        let (tell, told) = oneshot::channel();
        // The entry belongs to a connection that cannot move between threads.
        thread::spawn(move || {
            let store = add_service();
            let _ = tell.send(store.is_some());
            // Fails as soon as the other end is dropped, which is what this waits for.
            let _ = dropped.recv();
            drop(store);
        });
        if told.await != Ok(true) {
            return Err(io::Error::other("macOS refused the DNS settings"));
        }
        block_ipv6().await;
        forget_answers().await;
        Ok(Self {
            _until_dropped: until_dropped,
        })
    }
}

/// Removes what a helper leaves behind when it is killed, and the answers of the engine.
pub(crate) async fn clean_up() {
    let unblock = [
        "-n",
        "delete",
        "-inet6",
        "-net",
        PUBLIC_IPV6,
        "::1",
        "-reject",
    ];
    succeeds("/sbin/route", &unblock).await;
    forget_answers().await;
}

/// Describes the card to macOS as a network service with a name server for every name.
fn add_service() -> Option<SCDynamicStore> {
    let store = SCDynamicStoreBuilder::<()>::new("Karvon")
        .session_keys(true)
        .build()?;
    let address = [
        ("Addresses", list("198.18.0.1")),
        ("InterfaceName", CFString::new(tun::DEVICE).as_CFType()),
    ];
    let dns = [
        ("ServerAddresses", list(tun::DNS[0])),
        // The empty domain stands for all of them.
        ("SupplementalMatchDomains", list("")),
    ];
    let is_added = store.set(format!("{SERVICE}/IPv4").as_str(), dictionary(&address))
        && store.set(format!("{SERVICE}/DNS").as_str(), dictionary(&dns));
    is_added.then_some(store)
}

fn list(text: &str) -> CFType {
    CFArray::from_CFTypes(&[CFString::new(text)]).as_CFType()
}

fn dictionary(entries: &[(&'static str, CFType)]) -> CFDictionary {
    let entries: Vec<(CFString, CFType)> = entries
        .iter()
        .map(|(key, value)| (CFString::new(key), value.clone()))
        .collect();
    CFDictionary::from_CFType_pairs(&entries).into_untyped()
}

/// A Mac without IPv6 has nothing to block, and refuses the route.
async fn block_ipv6() {
    let block = ["-n", "add", "-inet6", "-net", PUBLIC_IPV6, "::1", "-reject"];
    succeeds("/sbin/route", &block).await;
}

/// Old answers would be used for as long as their servers allowed.
async fn forget_answers() {
    succeeds("/usr/bin/dscacheutil", &["-flushcache"]).await;
    succeeds("/usr/bin/killall", &["-HUP", "mDNSResponder"]).await;
}
