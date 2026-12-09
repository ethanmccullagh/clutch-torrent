# Clutch Torrent

A userspace WireGuard client that exposes the tunnel as a local SOCKS5 proxy. No root, no TUN device, no kernel module: traffic is encrypted with [boringtun](https://github.com/cloudflare/boringtun) and routed through a [smoltcp](https://github.com/smoltcp-rs/smoltcp) TCP/IP stack running entirely in-process.

## How it works

The bridge is the `native` crate in `bridge/` (code in `bridge/src/`).

```
app ──SOCKS5──> socks5.rs ──ProxyMessage──> event_driven_engine (smoltcp) ──IP packets──> boringthreads.rs (boringtun) ──UDP──> WireGuard peer
```

- **`setup.rs`** reads a standard WireGuard `.conf` file and builds the boringtun tunnel and smoltcp interface.
- **`boringthreads.rs`** runs async tasks that encrypt and decrypt packets and exchange them with the peer over UDP.
- **`event_driven_engine/`** is a tokio task that owns the smoltcp stack. It sleeps until a tunnel packet, a `ProxyMessage` (see `schema.rs`), a reader wake-up, or a smoltcp timer arrives, then moves data until nothing more can move. It manages TCP, UDP and ICMP sockets, queues TCP writes until the socket can send, holds received data while a reader's channel is full, and handles NAT-PMP port-mapping requests. A `None` on a socket's read channel means EOF; dropping the read channel closes the socket.
- **`socks5.rs`** is a SOCKS5 server on `127.0.0.1:1080` by default (`--socks-port` changes it) (CONNECT and UDP ASSOCIATE, IPv4 only, no auth) that turns client connections into engine sockets. Hostnames are resolved through the tunnel, so DNS doesn't leak.

## Usage

```sh
cargo run -- path/to/wireguard.conf   # defaults to cachy3-CA-1208.conf
```

Then point your client at the SOCKS5 proxy `127.0.0.1:1080`.

To accept incoming connections (seeding), pass `--forward`. The bridge asks the VPN server for a port with NAT-PMP (like `natpmpc`), keeps the mapping alive, forwards incoming TCP to `127.0.0.1:<public port>`, and delivers incoming UDP through the client's SOCKS5 UDP association. Set the client's listen and announced port to the public port it prints:

```sh
cargo run -- path/to/wireguard.conf --forward
``` Set `TRACE_PACKETS=1` to print every packet.

## Desktop app: Clutch

Clutch is a Tauri app in `desktop/src-tauri/` with a plain HTML/JS frontend in `desktop/ui/` (no npm build step): the base of a torrent client. It has a single torrent list, an add-torrent dialog (magnet link or .torrent file), and a settings page with two tabs: General (light/dark theme, proxy port) and VPN (starts and stops the bridge, with port forwarding on by default: the torrent engine listens on the port the VPN server gives and announces it); the status bar shows the VPN state, proxy address and announced port. There is no torrent engine yet, so the torrent list and add dialog don't do anything. Clutch keeps its proxy port (Settings, default 1080) reserved for as long as it runs, so no other program can take it, and refuses connections on it while the VPN is disconnected instead of letting them go direct.

```sh
cargo tauri dev      # run it (needs tauri-cli: cargo install tauri-cli)
cargo tauri build    # release binary; bundling is off until real icons and metadata exist
```

On Linux, the taskbar icon comes from an installed desktop entry, not from the app itself. For a dev build, install one (and remove it with `--uninstall`):

```sh
scripts/install-desktop-entry.sh          # entry runs target/debug/clutch; pass another path to change
```

The app icons in `desktop/src-tauri/icons/` are generated from the logo, `desktop/ui/icons/clutch-logo.svg`; after changing it, run `cargo tauri icon ../ui/icons/clutch-logo.svg` from `desktop/src-tauri/` (and delete the `android/` and `ios/` folders it also creates).

## Tests

```sh
cargo test
```

Tests read the WireGuard config from `$WG_CONFIG_PATH`, falling back to `cachy3-CA-1208.conf` in the repo root, and need network access. They share one tunnel and run one at a time, because parallel WireGuard sessions with the same key break each other.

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

Work in progress. The tunnel works, and TCP, UDP, ICMP and NAT-PMP have been tested through the engine. The SOCKS5 server supports CONNECT and UDP ASSOCIATE (so DHT, uTP and UDP trackers work); and `--forward` accepts incoming connections through a NAT-PMP port mapping.
