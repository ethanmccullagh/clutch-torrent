# CLAUDE.md

See README.md for what the app is (user-facing) and DEVELOPMENT.md for how it is built, run and tested.

docs/ROADMAP.md is the only issue tracker, and holds open work only: bugs, improvements, planned features and manual checks. Record review findings there, and write a feature's plan there before implementing it. Follow its three rules: add an entry when you find a problem or plan a feature; when it's done, delete the entry and tell me its ID for my commit message; when a feature ships, delete its plan and move any rule it set up into CLAUDE.md.

## Working with me

- I make every commit myself. Never commit, and don't ask whether to; when a change is ready, say so and give the roadmap IDs it finishes.
- When a dependency or platform can't do what's needed (e.g. a library that can't send DNS or UDP through the proxy), stop and tell me before making systemic changes to work around a small problem: what's missing, the options (newer version, upstream fix, a different library, dropping the feature, a workaround and what it costs to maintain), and which you'd pick. Don't vendor, fork or patch a dependency, or add a layer around one, without asking first.

## Build

- Root `cargo build`/`cargo test` build only the bridge library (`bridge/`, CLI in `bridge/src/main.rs`). The app Clutch (`desktop/src-tauri/`, crate `clutch`): `cargo build -p clutch`, `cargo tauri dev`, `cargo test -p clutch`.
- The Linux app ID is the crate name `clutch`; Wayland finds the taskbar icon through `clutch.desktop` (dev builds: `scripts/install-desktop-entry.sh`). Don't rename the crate.
- librqbit builds from the `vendor/rqbit` submodule (your fork of ikatson/rqbit, branch `socks5-udp-trackers`) via `[patch.crates-io]` in the root `Cargo.toml`; all its crates are patched together, and it is `exclude`d from the workspace (it is its own). After a commit in it, the submodule pointer here needs committing too (remind me). Changes there are meant to go upstream: follow `vendor/rqbit/CLAUDE.md` when working in it, and its `AI_POLICY.md` (AI use must be disclosed).

## Clutch

- VPN mode (settings.json `vpnMode`, on by default; read once at startup, so one run never switches): on, torrents only ever run through the bridge; off, no bridge and no proxy port, and the engine runs directly. Unreadable settings count as on, with nothing running: never fall back to defaults or to `Route::Direct`.
- Kill switch (VPN mode): the app binds the SOCKS5 port (settings.json, default 1080) once at startup and holds it until exit. Exactly one of the bridge's SOCKS5 server and `native::refuse_connections` accepts on it at a time (`BridgeSlot`). Never point anything at a proxy port the app doesn't hold.
- Port forwarding (on by default): the torrent session listens on a free port on 127.0.0.1 (TCP only) and announces Proton's public port; `Engine::listening` tells the bridge the listening port while a VPN session runs, and is `None` otherwise, so the bridge never relays peers to a port another program might hold. librqbit fixes the announced port at session start, so a new port restarts the session (`torrents::Engine::run`); the last port is saved in settings.json so a normal start needs no restart.
- Torrent engine routes (`torrents::Route`): with VPN mode off it runs like plain rqbit (real IP, UPnP, local discovery) from startup; with it on, it starts only once the VPN connects, through the proxy, and stops when a part of the bridge fails, until `keep_connected` reconnects. `Engine::run` stops the old session before starting the new one, so direct and VPN sessions never overlap.
- `Bridge::start` must return user-fixable problems as errors, and runs in its own task so a panic on a malformed config (`config.rs`, `wireguard.rs`) becomes an error.
- Categories: `check_folder_name` in the backend is the trust boundary (names become paths); the UI shows the same message first. A torrent's category isn't stored: it's its folder relative to the download folder.
- Smart Sorting guesses a torrent's kind from its name and files only. Never look it up online: that tells a metadata site what's being downloaded.
- Frontend (`desktop/ui/`): plain files, `window.__TAURI__`, no npm. Use the CSS variables in `css/theme.css`, never literal colours (light and dark themes). The CSP forbids inline `<script>` and `style=`.

## Tests

- All tests use the real WireGuard tunnel and network. Config: `$WG_CONFIG_PATH`, else `cachy3-CA-1208.conf` in the repo root (private key, gitignored; never commit it).
- The server keeps one session per key: any second handshake breaks every other tunnel (`InvalidAeadTag`, random failures). So never open a second tunnel in a test (use `test_env()` in `bridge/src/tests.rs`, `.vpn`/`.tap` for raw packets), and never run tests alongside the app, `cargo run`, or the config in wg-quick. Bridge tests also use port 1080.
- Tests run sequentially in name order (`RUST_TEST_THREADS=1`, plus `lock_tunnel()`). Don't send `ProxyMessage::Close` (stops the shared engine); drop the read channel to close a socket.
- Targets: TCP echo `45.79.112.203:4242`, DNS `8.8.8.8:53`, NAT-PMP `10.2.0.1:5351`. Not `8.8.8.8:80` (no HTTP).
- `nat_pmp_tests::udp_mapping` and `port_forward_tests::inbound_tcp_and_udp` create real mappings (Proton grants 60 s). The latter sends traffic from outside the tunnel and must run before `socks5_tests` (so keep the file names in that order) so its UDP association binds the forwarded port.

## Engine (`engine.rs` and `engine/` in `bridge/src/`)

- Spawn `run_engine` as a tokio task, never on a blocking thread. It is event-driven only (no polling). `engine.rs` holds `Engine`, its setup and the event loop; socket handling, messages and the smoltcp device are in `engine/`. No `mod.rs` files: module `x` is `x.rs` beside its folder `x/`.
- Read channel: `Some((data, from))` is data (`from` port 0 for ICMP), `None` is EOF (closed, reset, or connect failed). Dropping it closes the socket.
- Check every `WriteMessage` against the socket's recorded `Kind`: `SocketSet::get_mut` panics on a mismatch and kills the engine.
- IPv4 only: smoltcp panics sending from IPv6. Refuse IPv6 remotes and `.local` names (mDNS) on every path.
- Resolve hostnames only in the engine (`ProxyMessage::Resolve`, A records, config DNS server). Never use the host resolver (`to_socket_addrs`, `lookup_host`): it leaks DNS.
- Outgoing TCP connects reply after the handshake (`None` on reset or 60 s timeout). TCP listen (`connect: false`) replies when a peer connects; one connection per listening socket. TCP writes queue until sendable.
- ICMP sockets bind to the ident of their first write; echo requests (including the server's MTU probes after a handshake) never reach readers.
- Keep UDP sockets at 32 packets each way (`UDP_PACKETS`); fewer drops bursts (`tests::socks5_tests::udp_associate_burst`).
- UDP ASSOCIATE: one 127.0.0.1 relay socket and one engine socket per association, ended with the control connection; the first relay sender is the client; fragments and IPv6 destinations dropped.
- Port forwarding (`--forward`): NAT-PMP asks for internal port `TUNNEL_PORT` (46881), where incoming traffic arrives in the tunnel; Proton picks the public port: the same while renewed, often a new one after the mapping lapses. Proton's NAT-PMP is flaky (no reply or errors for a while), so it never fails `Bridge::start`: it retries in the background with backoff, renews at half the lifetime, keeps a mapping until its lifetime ends if renewals fail, and `Bridge.mapping` is a watch of `Result<Mapping, String>`. Incoming TCP is relayed to the port on 127.0.0.1 in `Bridge::start`'s `forward_to` watch (closed while `None`; the CLI uses the public port); incoming UDP goes to the first UDP association. Incoming connections come from the gateway 10.2.0.1, not the peer.
- Ports the engine picks (`local_port: 0`) never collide; fixed ports aren't checked.
- Packet tracing: `TRACE_PACKETS` (always on in tests).

## Proton server quirks

- It completes every TCP handshake itself and never RSTs a failed upstream connect: a dead destination looks like a successful CONNECT then silence. Don't test for refused connects.
- It answers a client's FIN with RST, so the SOCKS server doesn't forward half-close.
