# TODO

Open work, unverified checks, known limitations, bugs and assumptions of this project. Each ID
matches a `TODO(<kind> ID)` block in the code unless its **Where** is `none`. Closed items are
deleted; git keeps their history. Managed per the `project-todos` skill.

**Next IDs:** A-001, T-009

## Open

### T-001 — TUN not run on macOS and Windows
- **Kind:** verify
- **Where:** none — needs macOS and Windows machines or CI runners
- **What:** TUN was proven on Linux only (`scripts/proofs/tun-linux.sh`).
- **Why:** milestone 2 builds the privileged service on the assumption that TUN starts everywhere.
- **Done when:** a request is captured by TUN on macOS and on Windows, and the network works after the core is killed.
- **Raised:** 2026-12-29

### T-002 — Hysteria 1 needs a native implementation in the core
- **Kind:** task
- **Where:** none — change to clash-rs, planned for milestone 4
- **What:** Hysteria 1 will be added to clash-rs itself instead of running as a plugin.
- **Why:** QUIC inside a plugin moved 25 MB/s against 980 MB/s natively (client and server on one core).
- **Done when:** our core build connects to a Hysteria 1 server over TCP and UDP, and the change is offered upstream.
- **Raised:** 2026-12-29

### T-003 — the tray does not follow the engine yet
- **Kind:** task
- **Where:** `src-tauri/src/tray.rs` (`TrayState`)
- **What:** the icon and status line always show "off"; nothing calls `Tray::show`.
- **Why:** the tray says nothing about whether traffic is proxied.
- **Done when:** starting, stopping or crashing the engine changes the icon and the status line.
- **Raised:** 2026-12-29

### T-004 — closing hides the window even when there is no tray
- **Kind:** task
- **Where:** `src-tauri/src/lib.rs` (`run`)
- **What:** the window always hides on close, without checking that a tray exists.
- **Why:** on GNOME without the AppIndicator extension Karvon becomes unreachable.
- **Done when:** without a tray, closing asks whether to quit or minimize.
- **Raised:** 2026-12-29

### T-005 — Windows does not use its light and dark tray icons
- **Kind:** task
- **Where:** `src-tauri/src/tray.rs` (`TrayState::icon`)
- **What:** the light and dark icon sets are rendered but the coloured one is always shown.
- **Why:** the icon does not match the other icons on a Windows taskbar.
- **Done when:** the set follows the taskbar theme, and Settings offers the style choice.
- **Raised:** 2026-12-29

### T-007 — the GitHub workflows have never run
- **Kind:** verify
- **Where:** `.github/workflows/ci.yml`, `.github/workflows/package.yml`, `.github/workflows/pages.yml`
- **What:** the CI, package and site workflows pass actionlint but have not run, because nothing has been pushed to GitHub yet.
- **Why:** the engine has only ever been built on Linux x64, and the app only checked, not linked, for macOS and Windows.
- **Done when:** every job is green, each of the six systems has an installer, and the landing page is online.
- **Raised:** 2026-12-29

### T-008 — the app has never been started on macOS
- **Kind:** verify
- **Where:** `scripts/build-app.sh`
- **What:** the app's code passes the compiler for macOS, but nobody has built or opened it there.
- **Why:** the menu bar icon, the Dock icon and the signature only show their real behaviour on a Mac.
- **Done when:** the built app opens, the menu bar icon is readable on light and dark bars, and a click on the Dock icon brings back the closed window.
- **Who:** the project owner, who has a Mac.
- **Raised:** 2026-12-29
