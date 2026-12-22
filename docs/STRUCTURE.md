# Project structure

One Cargo workspace with two crates, the bridge and the app. The root `Cargo.toml` is only the
workspace: it lists the members and holds every dependency's version (`[workspace.dependencies]`);
the crates opt in with `name.workspace = true`. One `Cargo.lock` and one `target/` for both.

```
.
├── Cargo.toml            workspace: members, dependency versions
├── bridge/               the bridge (crate `native`): userspace WireGuard exposed as a SOCKS5 proxy
│   ├── Cargo.toml
│   └── src/
│       ├── lib.rs            `Bridge::start`/`stop`, `bind_socks`, `refuse_connections`
│       ├── main.rs           CLI (`cargo run -- <conf> [--forward]`)
│       ├── config.rs         reads the WireGuard config: keys, addresses, DNS server
│       ├── wireguard.rs      boringtun tunnel: encrypt/decrypt tasks, UDP to the WireGuard server
│       ├── engine.rs         `Engine`: its setup and event loop (smoltcp stack, one tokio task)
│       ├── engine/
│       │   ├── message.rs    `ProxyMessage`, `WriteMessage` and other engine messages
│       │   ├── device.rs     smoltcp device backed by channels
│       │   ├── connection.rs per-socket state
│       │   ├── connect.rs    opens TCP/UDP/ICMP sockets, picks ports
│       │   ├── read.rs       received data to readers, closes sockets
│       │   ├── write.rs      writes, pings, NAT-PMP requests
│       │   └── dns.rs        hostname lookups
│       ├── socks5.rs         SOCKS5 server (CONNECT, UDP ASSOCIATE)
│       ├── port_forward.rs   NAT-PMP mapping and incoming-connection relay
│       ├── tests.rs          test setup: one shared real tunnel, helpers
│       └── tests/            `*_tests.rs`, one per protocol or feature, run in name order
├── desktop/              the desktop app Clutch
│   ├── src-tauri/        Tauri backend (crate `clutch`, don't rename)
│   │   ├── Cargo.toml
│   │   ├── tauri.conf.json   window, CSP, bundling
│   │   ├── capabilities/     Tauri permissions for the frontend
│   │   ├── icons/            generated from desktop/ui/icons/clutch-logo.svg
│   │   └── src/
│   │       ├── main.rs       `AppState`, startup, the list of Tauri commands
│   │       ├── settings.rs   settings.json (`Settings`), `write_atomically`, settings commands
│   │       ├── vpn.rs        `BridgeSlot`: connect, disconnect, `keep_connected`, status
│   │       ├── profiles.rs   WireGuard profiles and their keys, import/delete commands
│   │       ├── uploads.rs    all-time upload totals, ratio limit
│   │       ├── torrents.rs   `Engine` and `Route`: the librqbit session, proxied through the bridge
│   │       └── torrents/
│   │           ├── settings.rs   `TorrentSettings` (the Torrents tab)
│   │           ├── session.rs    librqbit `SessionOptions` for each route
│   │           ├── add.rs        adding and previewing torrents, category folders
│   │           ├── commands.rs   torrent commands: list, details, add, pause, remove
│   │           └── tests.rs      engine tests through the real VPN
│   ├── ui/               frontend: plain HTML/JS/CSS, no npm
│   │   ├── index.html
│   │   ├── js/               classic scripts sharing one global scope, loaded in order
│   │   │                     (index.html): theme.js first, then core.js … connection.js
│   │   └── css/              stylesheets, loaded in order; theme.css holds the colour variables
│   └── mock/             the UI with placeholder data in a browser (scripts/ui-mock.sh)
├── scripts/              install-desktop-entry.sh (Linux taskbar icon for dev builds)
├── README.md             what it is, for users
├── DEVELOPMENT.md        how to build, run and test it
├── PACKET_FLOW.md        how a packet gets from the torrent client to the WireGuard server
└── CLAUDE.md             rules for working on the code
```

## Building

| Command | Builds |
|---|---|
| `cargo build` / `cargo test` | the bridge only (`default-members`) |
| `cargo build -p clutch` / `cargo test -p clutch` | the app |
| `cargo tauri dev` | runs the app |

The app depends on the bridge as a library (`native = { path = "../../bridge" }`).
