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
│       ├── setup.rs          reads the WireGuard .conf, builds the tunnel and smoltcp interface
│       ├── boringthreads.rs  boringtun encrypt/decrypt tasks, UDP to the WireGuard server
│       ├── event_driven_engine/
│       │   ├── mod.rs        the event loop (smoltcp stack, one tokio task)
│       │   ├── sockets.rs    TCP/UDP/ICMP socket bookkeeping
│       │   └── device.rs     smoltcp device backed by channels
│       ├── schema.rs         `ProxyMessage`, `WriteMessage` and other engine messages
│       ├── socks5.rs         SOCKS5 server (CONNECT, UDP ASSOCIATE)
│       ├── port_forward.rs   NAT-PMP mapping and incoming-connection relay
│       ├── helper.rs         packet building/parsing helpers
│       └── tests/            tests over the real tunnel (one shared tunnel, run in order)
├── desktop/              the desktop app Clutch
│   ├── src-tauri/        Tauri backend (crate `clutch`, don't rename)
│   │   ├── Cargo.toml
│   │   ├── tauri.conf.json   window, CSP, bundling
│   │   ├── capabilities/     Tauri permissions for the frontend
│   │   ├── icons/            generated from desktop/ui/icons/clutch-logo.svg
│   │   └── src/
│   │       ├── main.rs       Tauri commands: bridge start/stop, settings, torrents
│   │       ├── torrents.rs   librqbit session, proxied through the bridge
│   │       └── udp_trackers.rs  strips udp:// trackers before adding a torrent
│   └── ui/               frontend: plain HTML/JS/CSS, no npm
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
