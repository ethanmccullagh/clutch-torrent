# CLAUDE.md

Clutch is a desktop torrent client (Tauri) that sends all its traffic through a userspace WireGuard tunnel. README.md: what it is, for users. docs/DEVELOPMENT.md: setup, running, releases. docs/PACKET_FLOW.md: how a packet travels.

## Layout

One Cargo workspace: the root `Cargo.toml` lists the members and holds every dependency's version (`[workspace.dependencies]`); crates opt in with `name.workspace = true`. One `Cargo.lock` and one `target/`.

The root is the app Clutch (crate `clutch`, a workspace member too):
- `Cargo.toml`: the app's package, the workspace and the librqbit patch
- `build.rs`, `tauri.conf.json` (window `"create": false`, CSP, bundling), `capabilities/` (the frontend's permissions), `icons/` (generated from `ui/icons/clutch-logo.svg`, see docs/DEVELOPMENT.md)
- `src/`: the app backend; `ui/`: its frontend
- `bridge/`: crate `clutch-bridge`, WireGuard as a local SOCKS5 proxy (library and CLI), used by the app
- `tools/ui-mock/`: the frontend in a browser with placeholder data
- `scripts/`: dev scripts; `vendor/rqbit/`: the librqbit fork (submodule)
- `docs/`: ROADMAP.md (the issue tracker), DEVELOPMENT.md, PACKET_FLOW.md

Each folder with code has a CLAUDE.md: its files, then the rules and traps for that code. A module `x.rs` sits beside its folder `x/` (no `mod.rs` files), and `x/CLAUDE.md` covers `x.rs` too: read it before editing `x.rs`.

## Roadmap

docs/ROADMAP.md is the only issue tracker, and holds open work only: bugs, improvements, planned features and manual checks. Record review findings there, and write a feature's plan there before implementing it. Follow its three rules: add an entry when you find a problem or plan a feature; when it's done, delete the entry and tell me its ID for my commit message; when a feature ships, delete its plan and move any rule it set up into the right CLAUDE.md.

## Working with me

- I make every commit myself. Never commit, and don't ask whether to; when a change is ready, say so and give the roadmap IDs it finishes.
- When a dependency or platform can't do what's needed (e.g. a library that can't send DNS or UDP through the proxy), stop and tell me before making systemic changes to work around a small problem: what's missing, the options (newer version, upstream fix, a different library, dropping the feature, a workaround and what it costs to maintain), and which you'd pick. Don't vendor, fork or patch a dependency, or add a layer around one, without asking first.

## Build

- `cargo build`, `cargo run`, `cargo test` and `cargo tauri dev` act on the app. The bridge: `-p clutch-bridge` (its CLI: `cargo run -p clutch-bridge -- <conf>`); both: `--workspace`.
- The Linux app ID is the crate name `clutch`; Wayland finds the taskbar icon through `clutch.desktop` (dev builds: `scripts/install-desktop-entry.sh`). Don't rename the crate.
- librqbit builds from the `vendor/rqbit` submodule (your fork of ikatson/rqbit, branch `socks5-udp-trackers`) via `[patch.crates-io]` in the root `Cargo.toml`; all its crates are patched together, and it is `exclude`d from the workspace (it is its own). After a commit in it, the submodule pointer here needs committing too (remind me). Follow `vendor/rqbit/CLAUDE.md` when working in it, and its `AI_POLICY.md` (AI use must be disclosed).

## Tests

- Tests that touch the network use the real WireGuard tunnel. Config: `$WG_CONFIG_PATH`, else `cachy3-CA-1208.conf` in the repo root (private key, gitignored; never commit it).
- The server keeps one session per key: any second handshake breaks every other tunnel (`InvalidAeadTag`, random failures). Never run tests alongside the app, the bridge CLI, the config in wg-quick, or each other (the bridge and app suites one after the other). Check that Clutch isn't running first.

## Notes and comments

- A folder's CLAUDE.md: one or two lines on what it's for, its files one line each, then rules and traps an agent would get wrong, with the reason. Aim for 20–60 lines. Each rule lives in one note, the deepest folder it applies to; other notes point to it.
- A change that breaks, adds or moves a rule updates its note in the same change, and a new or renamed file updates the file list.
- Comments only for a reason tied to one line (a workaround, a non-obvious constant, a `shortcut:`), one line each. Never restate the code; rules go in the note. `///` only on items other modules use, when the name and types aren't enough. A test's name says what it checks.
