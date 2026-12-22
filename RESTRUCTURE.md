# Restructure plan: one root, one build target

Delete this file once the restructure is done.

## Goal

The repo root is the app: `cargo build`, `cargo run`, `cargo test` and `cargo tauri dev` all act
on Clutch from the root, with standard Rust layout. The bridge stays a separate library crate in
the same workspace. Behaviour doesn't change, except in step 3, which has its own tests.

## Why

- Two roots: the workspace root builds only the bridge (`default-members`), and the app sits
  three levels down in `desktop/src-tauri/` (`-p clutch`, `cargo tauri` from there).
- `src-tauri/` is a JavaScript-project convention (beside a `package.json`); with no npm it only
  adds a level, hence `../ui`, `../../bridge`, `../../cachy3-CA-1208.conf` and the workflow's
  `working-directory`.
- The bridge crate is called `native` in a folder called `bridge/`.
- The kill-switch invariant (exactly one of the bridge and the refuser accepts on the proxy port)
  is split across both crates: the bridge gives the pieces, the app's `BridgeSlot` swaps them.

## Target layout

```
Cargo.toml          [package] clutch + [workspace] members = ["bridge"], shared deps, librqbit patch
build.rs  tauri.conf.json  capabilities/  icons/
src/                the app (CLAUDE.md: the app's note)
ui/                 frontend
bridge/             crate clutch-bridge: library, CLI as its bin target
tools/ui-mock/      the UI mock
docs/  scripts/  vendor/rqbit/
```

Kept: the `x.rs` beside `x/` module style (the current Rust standard), the bridge's in-crate test
modules (they need private items), two crates. Not merging the bridge into the app: both test
suites would share one test binary and open two tunnels with the same key, every app change would
rebuild the bridge, and the CLI would pull in Tauri.

## Steps

Each step ends at a commit point (the user commits). Checks after each: `cargo build`,
`cargo clippy --workspace --all-targets` (no new warnings), `cargo test` and
`cargo test -p clutch-bridge` with the real tunnel and nothing else
using the key, the mock screenshots for UI-path changes, and `cargo tauri dev` starting.

### Step 1: the app moves to the root

Done. The Tauri CLI finds the root config; the app's note is `src/CLAUDE.md`, and the files at
the root (`tauri.conf.json`, `capabilities/`, `icons/`) are listed in the root note. The bridge's
CLI now runs with `cargo run -p native`, as plain `cargo run` runs the app.

1. `git mv`: `desktop/src-tauri/{src,build.rs,tauri.conf.json,capabilities,icons}` to the root,
   `desktop/ui` to `ui/`, `desktop/mock` to `tools/ui-mock/`. The app's note becomes
   `src/CLAUDE.md`. `desktop/` and Tauri's generated `gen/` go (it's regenerated).
2. Merge the app's `Cargo.toml` into the root one: `[package]`, its dependencies, the bridge as
   `path = "bridge"`. Drop `default-members` (a root package is the default).
3. Paths: `tauri.conf.json` `frontendDist`; the app tests' config fallback; both scripts and
   `serve.py`; the release workflow (no `working-directory`, the `.zsync` path); `.gitignore`
   (merge `desktop/src-tauri/.gitignore`).
4. Docs: every note's paths, the root note's layout and build sections, DEVELOPMENT.md,
   PACKET_FLOW.md, README.
5. First check that the Tauri CLI finds `tauri.conf.json` at the root (`cargo tauri info`).

### Step 2: rename the bridge crate

Done.

`native` becomes `clutch-bridge` (`clutch_bridge::` in code, about 19 paths), its CLI binary
`clutch-bridge`. Notes and docs follow.

### Step 3: one owner for the proxy port

Done.

The bridge gets a type that owns the SOCKS5 listener from startup to exit and is either refusing
or running a bridge, never both, so the kill-switch invariant lives in one crate. `BridgeSlot`
keeps only that type and the retry state. Plan the API before writing it (here), test that the
port is held and refused across start, stop, failed start and drop, and keep the existing tests.

API, in `bridge/src/lib.rs`:

```rust
pub struct ProxyPort { listener, state: Refusing(JoinHandle) | Running(Bridge) }
impl ProxyPort {
    pub async fn bind(port: u16) -> Result<ProxyPort>   // binds, starts refusing
    pub fn port(&self) -> u16
    pub fn bridge(&self) -> Option<&Bridge>; pub fn bridge_mut(&mut self) -> Option<&mut Bridge>
    pub async fn start(&mut self, conf, forward_to) -> Result<&mut Bridge> // Bridge::start in its own task; refuses again on error
    pub async fn stop(&mut self)                         // stops the bridge, refuses again
}
```

Drop aborts the refuser (a dropped `Bridge` stops itself). `refuse_connections` becomes private;
`bind_socks` and `Bridge::start` stay public for the CLI and tests, which need no kill switch.
App: `AppState.socks` becomes `proxy_port: Result<u16, String>`, and `BridgeSlot` holds
`port: Option<ProxyPort>` (None with VPN mode off or the port unavailable) instead of
`running`/`refuser`. Tests that want a refusing proxy use `ProxyPort::bind(0)`.

### Step 4: root clutter

Untrack `profile.json.gz` (a 95 KB profiler dump) and ignore it. `output.log` and
`wireshark_dumps/` are already ignored.

## Risks

- The Tauri CLI might not accept a root-level config: step 1.5 checks before anything else.
- Release builds only run on GitHub: the workflow change is checked by reading, and by a manual
  workflow run before the next tag.
- Large moves hide mistakes: `git mv` only, no edits mixed into the same files' moves beyond paths.
