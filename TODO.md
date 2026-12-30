# TODO

Open work, unverified checks, known limitations, bugs and assumptions of this project. Each ID
matches a `TODO(<kind> ID)` block in the code unless its **Where** is `none`. Closed items are
deleted; git keeps their history. Managed per the `project-todos` skill.

**Next IDs:** A-001, T-022

## Open

### T-001 — TUN has never run on Windows
- **Kind:** verify
- **Where:** none — `scripts/proofs/tun-app-windows.sh` needs a Windows machine of GitHub
- **What:** the helper for Windows compiles, but no part of it has run yet.
- **Why:** TUN may not turn on, or may leave the network broken.
- **Done when:** `scripts/proofs/tun-app-windows.sh` passes on GitHub.
- **Raised:** 2026-12-29

### T-002 — our engine changes are not offered to clash-rs
- **Kind:** task
- **Where:** none — `patches/clash-rs/`, whose files hold no comments of ours
- **What:** Hysteria 1, saving a chosen server at once, and keeping other VPNs working with TUN exist only as patches on top of clash-rs.
- **Why:** each new clash-rs version can break them, and the first one also restructures its Hysteria 2 code.
- **Done when:** all of them are proposed to clash-rs as pull requests, and its answer is known.
- **Raised:** 2026-12-29

### T-005 — Windows does not use its light and dark tray icons
- **Kind:** task
- **Where:** `src-tauri/src/tray/state.rs` (`TrayState::icon`)
- **What:** the light and dark icon sets are rendered but the coloured one is always shown.
- **Why:** the icon does not match the other icons on a Windows taskbar.
- **Done when:** the set follows the taskbar theme, and Settings offers the style choice.
- **Raised:** 2026-12-29

### T-010 — ShadowsocksR over http_* can wait for the client
- **Kind:** debt
- **Where:** `plugins/ssr/src/obfs/http.rs` (`MIN_DATA`)
- **What:** with cipher `none`, protocol `origin` and an `http_*` obfs, nothing is sent to an IPv4 target until the client has sent 6 bytes.
- **Why:** connections where the server speaks first, such as SSH or SMTP, hang with that combination.
- **Done when:** the header is sent without waiting, or the reference server is shown to refuse that.
- **Raised:** 2026-12-29

### T-011 — Mieru downloads over UDP are slow on fast links
- **Kind:** debt
- **Where:** none — the engine's `bind_udp` for plugins, which needs a patch in `patches/clash-rs/`
- **What:** with `transport: UDP`, a 300 Mbit/s link gave about 5 MB/s where the official client gets 14 to 20; TCP is not affected.
- **Why:** the engine opens plugin sockets with a small receive buffer, so packets are lost and sent again.
- **Done when:** the engine asks for a buffer of about 4 MB, and `scripts/proofs/plugin-mieru.sh` shows a clearly faster UDP download.
- **Raised:** 2026-12-29

### T-012 — some old proxy settings are not restored exactly
- **Kind:** debt
- **Where:** `crates/karvon-core/src/system_proxy/desktop.rs` (`DesktopProxy`)
- **What:** separate HTTP and SOCKS proxies become one, and Windows forgets an address that was switched off.
- **Why:** someone with such a setup has to enter it again after using Karvon.
- **Done when:** every protocol's own address is saved and restored on each system.
- **Raised:** 2026-12-29

### T-014 — the app has never been used on Windows
- **Kind:** verify
- **Where:** none — needs a person or a screen on Windows
- **What:** the window, the tray menu, closing and shutting down were tried on Linux only; for Windows they compile and pass the unit tests.
- **Why:** the tray menu is built differently there, and a missed shutdown would leave the system proxy on.
- **Done when:** every step of `scripts/proofs/desktop-linux.sh` was tried by hand on Windows, plus turning TUN on, which shows Windows' question for permission, uninstalling the app, and shutting down with the system proxy on.
- **Raised:** 2026-12-29

### T-015 — lists of share links are not read
- **Kind:** debt
- **Where:** `crates/karvon-core/src/config/mod.rs` (`provider_nodes`)
- **What:** a subscription or server list made of `vless://` or `ss://` links is refused; only Clash profiles work.
- **Why:** some providers offer nothing else, and mihomo reads such lists in proxy providers.
- **Done when:** a list of share links, plain or in base64, gives the same servers as in mihomo.
- **Raised:** 2026-12-29

### T-016 — server lists of a profile from a file stay as they were
- **Kind:** debt
- **Where:** `crates/karvon-core/src/session/mod.rs` (`Session::update`)
- **What:** the lists behind a profile's links are downloaded when it is added; without a subscription link there is no way to update them.
- **Why:** old servers stop working, and the user has to add the file again.
- **Done when:** such a profile can be updated by hand, and by itself after the interval in the profile.
- **Raised:** 2026-12-29

### T-017 — TUN loads nothing with a name server on the same computer
- **Kind:** debt
- **Where:** `crates/karvon-core/src/config/adapter/dns.rs` (`adapt`)
- **What:** if the system asks a server such as dnsmasq on 127.0.0.1, and the profile names no servers, TUN catches what that server asks and answers it with fake addresses.
- **Why:** no page loads until TUN is off again. systemd-resolved is not affected.
- **Done when:** a page loads with TUN, dnsmasq and such a profile in `scripts/proofs/tun-app-linux.sh`.
- **Raised:** 2026-12-29

### T-018 — the helper trusts the files next to the app
- **Kind:** debt
- **Where:** `crates/karvon-service/src/setup/mod.rs` (`install`)
- **What:** it copies the engine and the plugins without checking that they are ours.
- **Why:** a harmful program could change an app in the user's own folder, such as an AppImage, and wait until the user allows the next installation.
- **Done when:** only files with the hashes of the same release are installed.
- **Raised:** 2026-12-29

### T-019 — the helper was never installed on a computer with SELinux
- **Kind:** verify
- **Where:** `crates/karvon-service/src/setup/mod.rs` (`copy_programs`)
- **What:** it was tested on Debian only; the labels for Fedora were never tried.
- **Why:** SELinux may keep the service from starting, so that TUN cannot be turned on.
- **Done when:** TUN was turned on in the app on Fedora with SELinux enforcing.
- **Raised:** 2026-12-29

### T-020 — macOS has no IPv6 while TUN is on
- **Kind:** debt
- **Where:** `crates/karvon-service/src/network/macos.rs` (`EngineDns::set`)
- **What:** the engine cannot send its own IPv6 traffic around TUN if the router has a local address, which is usual, so the helper blocks IPv6 instead.
- **Why:** servers that only have an IPv6 address cannot be reached.
- **Done when:** a page loads over IPv6 with TUN on a Mac, directly and through a server.
- **Raised:** 2026-12-29

### T-021 — nobody has installed the helper on a Mac from the app
- **Kind:** verify
- **Where:** none — needs a person with a Mac, because GitHub's machines cannot type a password
- **What:** the password question comes from `osascript` and was never shown; `scripts/proofs/tun-app-macos.sh` installs the helper with `sudo` instead.
- **Why:** if the question fails, TUN cannot be turned on in the app at all.
- **Done when:** TUN was turned on and off in the app on a Mac, and the helper was deleted in Settings.
- **Who:** the project owner, who has a Mac.
- **Raised:** 2026-12-29
