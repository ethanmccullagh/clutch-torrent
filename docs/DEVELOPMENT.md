# Development

How Clutch is built, run and tested. For what it is and how to use it, see [README.md](../README.md);
for where the code lives, the `CLAUDE.md` in each folder (start with the root one); for how a
packet travels through the tunnel, [PACKET_FLOW.md](PACKET_FLOW.md).

Clutch has two parts: the **bridge**, a userspace WireGuard client that exposes the tunnel as a
local SOCKS5 proxy, and the **app**, a Tauri torrent client that sends all its traffic through
the bridge. No root, no TUN device, no kernel module: traffic is encrypted with
[boringtun](https://github.com/cloudflare/boringtun) and routed through a
[smoltcp](https://github.com/smoltcp-rs/smoltcp) TCP/IP stack running entirely in-process.

## The bridge

The bridge is the `native` crate in `bridge/` (code in `bridge/src/`).

```
app ──SOCKS5──> socks5.rs ──ProxyMessage──> engine.rs (smoltcp) ──IP packets──> wireguard.rs (boringtun) ──UDP──> WireGuard peer
```

- **`config.rs`** reads keys, addresses and the DNS server from a parsed WireGuard config (`Ini`; the CLI loads a `.conf` file).
- **`wireguard.rs`** builds the boringtun tunnel and runs async tasks that encrypt and decrypt packets and exchange them with the peer over UDP.
- **`engine.rs`** (with `engine/`) is a tokio task that owns the smoltcp stack. It sleeps until a tunnel packet, a `ProxyMessage` (see `engine/message.rs`), a reader wake-up, or a smoltcp timer arrives, then moves data until nothing more can move. It manages TCP, UDP and ICMP sockets, queues TCP writes until the socket can send, holds received data while a reader's channel is full, and handles NAT-PMP port-mapping requests. A `None` on a socket's read channel means EOF; dropping the read channel closes the socket.
- **`socks5.rs`** is a SOCKS5 server on `127.0.0.1:1080` by default (`--socks-port` changes it) (CONNECT and UDP ASSOCIATE, IPv4 only, no auth) that turns client connections into engine sockets. Hostnames are resolved through the tunnel, so DNS doesn't leak.
- **`port_forward.rs`** asks the VPN server for a port with NAT-PMP (like `natpmpc`), retrying with backoff, renews it, and relays incoming TCP to the port on 127.0.0.1 its caller gives (the CLI gives the public port).

### Running the bridge on its own

```sh
cargo run -- path/to/wireguard.conf   # defaults to cachy3-CA-1208.conf
```

Then point any client at the SOCKS5 proxy `127.0.0.1:1080`.

To accept incoming connections (seeding), pass `--forward`. The bridge asks the VPN server for a port, keeps the mapping alive, forwards incoming TCP to `127.0.0.1:<public port>`, and delivers incoming UDP through the client's SOCKS5 UDP association. Set the client's listen and announced port to the public port it prints:

```sh
cargo run -- path/to/wireguard.conf --forward
```

Set `TRACE_PACKETS=1` to print every packet (and routine socket events).

## The app

Clutch is a Tauri app in `desktop/src-tauri/` (crate `clutch`) with a plain HTML/JS frontend in `desktop/ui/` (no npm build step). The torrent engine is librqbit (`torrents.rs`), with every peer connection, tracker request and DHT packet sent through the bridge's SOCKS5 proxy in VPN mode (the default); with VPN mode off it connects directly and no bridge runs. In VPN mode Clutch keeps its proxy port reserved for as long as it runs and refuses connections on it while the VPN is disconnected, so nothing can go around the VPN. With port forwarding on, the engine listens on a free port on 127.0.0.1, announces the port the VPN server gave, and tells the bridge where to relay incoming peers (nowhere while no session listens). WireGuard configs are imported as profiles (`profiles.rs`): the public parts in `settings.json`, the private key in the OS keyring (service `clutch`, account = profile id), or in `keys.json` (mode 0600) if the user chooses that when no keyring is running. Deleting a profile deletes its key first. The list's all-time ratio and uploaded bytes are kept by Clutch (`uploads.rs`, `uploads.json` in the app data folder, by info hash), because librqbit's upload counter restarts from 0 after a pause or a session restart. Torrents already stopped at the ratio limit are remembered in `ratio-limit.json` beside it.

```sh
cargo tauri dev                                   # run it (needs tauri-cli: cargo install tauri-cli)
cargo build -p clutch                             # build only
NO_STRIP=true cargo tauri build --bundles appimage # AppImage (NO_STRIP: linuxdeploy's strip fails on Arch libraries)
```

On Linux, the taskbar icon comes from an installed desktop entry, not from the app itself. For a dev build, install one (and remove it with `--uninstall`):

```sh
scripts/install-desktop-entry.sh          # entry runs target/debug/clutch; pass another path to change
```

The app icons in `desktop/src-tauri/icons/` are generated from the logo, `desktop/ui/icons/clutch-logo.svg`; after changing it, run `cargo tauri icon ../ui/icons/clutch-logo.svg` from `desktop/src-tauri/` (and delete the `android/` and `ios/` folders it also creates).

## Releases

`.github/workflows/release.yml` builds on GitHub: a Linux AppImage, Windows installers (NSIS `.exe` for the current user, `.msi` for all users) and a universal macOS `.dmg` (Apple Silicon and Intel). Pushing a tag like `v0.1.0` publishes all three as one GitHub Release once every platform has built; a manual run (Actions → Release → Run workflow) keeps them as downloadable artifacts. The builds are unsigned, so macOS and Windows warn on first launch. CI only builds: the tests need a private WireGuard config.

## Tests

```sh
cargo test           # the bridge
cargo test -p clutch # the app
```

Tests read the WireGuard config from `$WG_CONFIG_PATH`, falling back to `cachy3-CA-1208.conf` in the repo root, and need network access. They share one tunnel and run one at a time, because parallel WireGuard sessions with the same key break each other. Don't run them while the app is running.

## librqbit submodule

Clutch builds librqbit from `vendor/rqbit`, a git submodule (a fork of [rqbit](https://github.com/ikatson/rqbit) carrying the SOCKS5 UDP changes that send UDP trackers and the DHT through the VPN). The root `Cargo.toml` points Cargo at it with `[patch.crates-io]`. This repo stores only which rqbit commit to use, not its files.

Clone with the submodule:

```sh
git clone --recursive <clutch-url>
# or, in an existing clone:
git submodule update --init
```

To commit a change to librqbit, commit and push it in the submodule first, then record the new commit here:

```sh
cd vendor/rqbit
git switch socks5-udp-trackers   # the submodule is often on a detached commit; commit on the branch
git add -A && git commit -m "..."
git push

cd ../..
git add vendor/rqbit             # records the new rqbit commit
git commit -m "Update librqbit"
git push
```

Push the submodule before this repo: a recorded commit that only exists on your machine can't be fetched by anyone else. Optional settings that help:

```sh
git config push.recurseSubmodules check   # refuse to push if the submodule commit isn't pushed
git config submodule.recurse true         # pull/checkout also update vendor/rqbit
git config status.submoduleSummary true   # git status lists the rqbit commits that changed
```

`git status` shows `vendor/rqbit (modified content)` for uncommitted edits inside it (not recorded by a commit here) and `vendor/rqbit (new commits)` when it's on a different commit than the one recorded.

## Status

Work in progress. The tunnel works, and TCP, UDP, ICMP and NAT-PMP have been tested through the engine. The SOCKS5 server supports CONNECT and UDP ASSOCIATE, so UDP trackers and the DHT go through the VPN. Incoming peers work over TCP through Proton's port forwarding; incoming UDP (DHT, uTP) isn't delivered to the engine yet. Only Linux has been built and run.
