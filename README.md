# Karvon

A desktop proxy client for macOS, Linux and Windows. It reads Clash configs, and runs
[clash-rs](https://github.com/oxi-proxy/clash-rs) as its engine.
Website: <https://karvon.osoncode.uz/>

**Download:** <https://karvon.osoncode.uz/#download>, or [all releases](https://github.com/oson-code/karvon/releases).

> Early test version: subscriptions, choosing servers and the system proxy work. They pass automatic
> tests on all three systems, but nobody has used the Windows app by hand yet. TUN is not in it yet.
> Open work is listed in [TODO.md](TODO.md).

## Build on a Mac

Install the tools once: Apple's compiler, [Homebrew](https://brew.sh) packages, and Rust.

```bash
xcode-select --install
brew install cmake jq node protobuf
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
```

Then open a new terminal, and in the project folder run:

```bash
scripts/build-app.sh
open target/release/bundle/macos/Karvon.app
```

The first build compiles the engine too, so it is slow; later builds reuse it. The `.dmg` is in
`target/release/bundle/dmg`. An app you build yourself opens normally. One downloaded from GitHub is
not notarized yet, so macOS blocks it until you allow it under System Settings > Privacy & Security.

For live reload while you change the code, run `npx tauri dev` after the first build.

`scripts/build-app.sh` also works on Linux and Windows (Git Bash) if the tools it asks for and the
[Tauri prerequisites](https://v2.tauri.app/start/prerequisites/) are installed.

## Build on Linux with Docker

You only need Docker. The first command builds the toolchain image, so it takes a while.

```bash
scripts/dev.sh scripts/build-core.sh --fast   # the engine; leave out --fast for the release build
scripts/dev.sh scripts/build-plugins.sh       # extra protocols
scripts/dev.sh npm ci
scripts/dev.sh npx tauri build --debug --no-bundle
target/debug/karvon                           # needs WebKitGTK 4.1 on your system
```

## Packages

GitHub Actions builds installers for all three systems, for Intel/AMD and ARM:

- **Every push to `main`:** open the run under Actions > Packages. The installers are kept for 30 days.
- **A version tag** such as `v0.1.0`, equal to `version` in `src-tauri/tauri.conf.json`: they are also
  attached to a draft release with a `SHA256SUMS` file. Check it, then publish it by hand.

## Checks

```bash
scripts/dev.sh cargo clippy --workspace --all-targets -- -D warnings
scripts/dev.sh cargo test --workspace -- --include-ignored   # leave out the flag to skip the engine
scripts/dev.sh npm run typecheck              # also: lint, test

scripts/dev.sh scripts/proofs/plugin-http.sh  # traffic through the HTTP plugin; also: -mieru, -snell, -ssr
scripts/dev.sh scripts/proofs/hysteria1.sh    # traffic through a Hysteria 1 server
scripts/proofs/tun-linux.sh                   # TUN, in a container with its own network
docker build -t karvon-desktop-test docker/desktop-test
scripts/proofs/desktop-linux.sh               # the debug app, used like a person would; screenshots in .cache/desktop
```

## Layout

| Path | What it holds |
|---|---|
| `src/` | Interface (React) |
| `src-tauri/` | Desktop shell: window, tray, commands |
| `crates/karvon-core/` | Engine control, and the adapter that makes mihomo profiles load; independent of the interface |
| `patches/clash-rs/` | Our own changes to the engine, applied by `scripts/build-core.sh` |
| `plugins/` | Protocols the engine lacks, as WebAssembly |
| `locales/` | One file per language |
| `icons/src/` | Source of the logo and tray icons; run `scripts/dev.sh scripts/render-icons.sh` after a change |
| `site/` | Landing page; `node site/build.mjs` builds it into `site/dist` |
| `core.lock.json` | The exact engine version we build |

## Add a language

Copy `locales/en.json` to `locales/<code>.json` and translate the values. The interface and the tray
menu both find the file at the next build. The tests check that no text is missing.

It also works without a build: put the file into the `locales` folder of the installed app and start
it again. Texts that are missing there are shown in English.

| System | Folder |
|---|---|
| macOS | `~/Library/Application Support/io.github.oson-code.karvon/locales` |
| Linux | `~/.local/share/io.github.oson-code.karvon/locales` |
| Windows | `%LOCALAPPDATA%\io.github.oson-code.karvon\locales` |

The landing page works the same way with `site/locales/`.

## Licence

GPL-3.0-only. The engine, and `plugins/wit/plugin.wit` which comes from it, are licensed under Apache-2.0.
The fonts in `site/assets/fonts/` are under the SIL Open Font License 1.1.
