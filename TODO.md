# TODO

Open work, unverified checks, known limitations, bugs and assumptions of this project. Each ID
matches a `TODO(<kind> ID)` block in the code unless its **Where** is `none`. Closed items are
deleted; git keeps their history. Managed per the `project-todos` skill.

**Next IDs:** A-001, T-017

## Open

### T-001 — TUN not run on macOS and Windows
- **Kind:** verify
- **Where:** none — needs macOS and Windows machines or CI runners
- **What:** TUN was proven on Linux only (`scripts/proofs/tun-linux.sh`).
- **Why:** milestone 2 builds the privileged service on the assumption that TUN starts everywhere.
- **Done when:** a request is captured by TUN on macOS and on Windows, and the network works after the core is killed.
- **Raised:** 2026-12-29

### T-002 — our engine changes are not offered to clash-rs
- **Kind:** task
- **Where:** none — `patches/clash-rs/`, whose files hold no comments of ours
- **What:** Hysteria 1 and saving a chosen server at once exist only as patches on top of clash-rs.
- **Why:** each new clash-rs version can break them, and the first one also restructures its Hysteria 2 code.
- **Done when:** both changes are proposed to clash-rs as pull requests, and its answer is known.
- **Raised:** 2026-12-29

### T-005 — Windows does not use its light and dark tray icons
- **Kind:** task
- **Where:** `src-tauri/src/tray/state.rs` (`TrayState::icon`)
- **What:** the light and dark icon sets are rendered but the coloured one is always shown.
- **Why:** the icon does not match the other icons on a Windows taskbar.
- **Done when:** the set follows the taskbar theme, and Settings offers the style choice.
- **Raised:** 2026-12-29

### T-007 — the new package workflow has not run
- **Kind:** verify
- **Where:** `.github/workflows/package.yml`
- **What:** the first installers were built for all six systems, but without the plugins; the workflow was split per system since then and has not run in that form.
- **Why:** the Intel Mac version is now built on an Apple silicon machine, which is untested.
- **Done when:** every job is green and each of the six systems has an installer that contains the plugins.
- **Raised:** 2026-12-29

### T-008 — the app has never been started on macOS
- **Kind:** verify
- **Where:** `scripts/build-app.sh`
- **What:** the app builds and passes its tests on GitHub's Mac, but nobody has opened it on one.
- **Why:** the menu bar icon, the Dock icon and the signature only show their real behaviour on a Mac.
- **Done when:** the built app opens, the menu bar icon is readable on light and dark bars, and a click on the Dock icon brings back the closed window.
- **Who:** the project owner, who has a Mac.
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

### T-013 — the system proxy has never run on macOS or Windows
- **Kind:** verify
- **Where:** `.github/workflows/app.yml` (`test`)
- **What:** the code compiles for both, but only GNOME and KDE settings were really changed and restored.
- **Why:** a mistake there leaves a user without internet after closing Karvon.
- **Done when:** the CI job passes with KARVON_TEST_SYSTEM_PROXY on macOS and Windows.
- **Raised:** 2026-12-29

### T-014 — the app has never been used on Windows
- **Kind:** verify
- **Where:** none — needs a person or a screen on Windows
- **What:** the window, the tray menu, closing and shutting down were tried on Linux only; for Windows they compile and pass the unit tests.
- **Why:** the tray menu is built differently there, and a missed shutdown would leave the system proxy on.
- **Done when:** every step of `scripts/proofs/desktop-linux.sh` was tried by hand on Windows, plus shutting down with the system proxy on.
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
