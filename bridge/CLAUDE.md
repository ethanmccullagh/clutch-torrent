# bridge (crate `clutch-bridge`)

Userspace WireGuard (boringtun) with an in-process TCP/IP stack (smoltcp), served as a SOCKS5 proxy on 127.0.0.1. No root, no TUN device. A library for the app, and a CLI: `cargo run -p clutch-bridge -- <conf> [--forward] [--socks-port <port>]`.

```
client ──SOCKS5──> socks5.rs ──ProxyMessage──> engine (smoltcp) ──IP──> wireguard.rs (boringtun) ──UDP──> server
```

## Files (`src/`)

- `lib.rs`: `ProxyPort` (the kill switch), `Bridge::start`/`stop`/`failed`, `bind_socks`
- `main.rs`: the CLI
- `config.rs`: keys, addresses and DNS server from the WireGuard config
- `wireguard.rs`: the boringtun tunnel: encrypt/decrypt tasks, UDP to the server, timers
- `engine.rs` + `engine/`: the smoltcp engine (rules: `engine/CLAUDE.md`)
- `socks5.rs`: SOCKS5 server, CONNECT and UDP ASSOCIATE, no auth
- `port_forward.rs`: NAT-PMP mapping and the incoming-connection relay
- `tests.rs` + `tests/`: tests through the real tunnel (rules: `tests/CLAUDE.md`)

## Rules

- Kill switch: `ProxyPort` holds the SOCKS5 port from `bind` until dropped. Whenever no bridge runs on it, it accepts and closes every connection, so clients fail at once and no other program can take the port and receive traffic meant for the VPN. The refuser has finished before a bridge starts, so exactly one accepts at a time. `bind_socks` + `Bridge::start` without it are for the CLI and tests only.
- `Bridge::start` returns problems a user can fix as errors. A malformed config panics in `config.rs`/`wireguard.rs`; `ProxyPort::start` runs it in its own task so that becomes an error. Dropping a `Bridge` stops everything; `stop` returns once nothing accepts on the listener.
- `failed` reports a part that stopped by itself. A tunnel that only lost its server isn't failed: nothing gets through until it recovers.
- DNS only through the tunnel and IPv4 only, on every path (`engine/CLAUDE.md`). socks5.rs resolves with `ProxyMessage::Resolve`.
- UDP ASSOCIATE: one 127.0.0.1 relay socket and one engine socket per association, ended with the control connection. The first relay sender is the client unless the request declares one; fragments and IPv6 destinations are dropped.
- `TRACE_PACKETS=1` prints every packet and routine socket events (always on in tests).

## Port forwarding (`--forward`)

- NAT-PMP asks for internal port `TUNNEL_PORT` (46881), where incoming traffic arrives in the tunnel. Proton picks the public port: the same while renewed, often a new one after the mapping lapses.
- Proton's NAT-PMP is flaky (no reply or errors for a while, e.g. right after connecting), so it never fails `Bridge::start`: it retries in the background with backoff, renews at half the lifetime (RFC 6886), keeps a mapping until its lifetime ends if renewals fail, and `Bridge.mapping` is a watch of `Result<Mapping, String>`.
- Incoming TCP is relayed to the 127.0.0.1 port in `start`'s `forward_to` watch, and closed while it's `None`: never a port the client doesn't hold, or whatever listens there gets the peer. The CLI uses the public port.
- Incoming UDP goes to the first UDP association, which binds `TUNNEL_PORT` (later ones get an ephemeral port).
- Incoming connections come from the gateway 10.2.0.1, not the peer.

## Proton server quirks

- It completes every TCP handshake itself and never RSTs a failed upstream connect: a dead destination looks like a successful CONNECT, then silence. Don't test for refused connects.
- It answers a client's FIN with RST, so the SOCKS server doesn't forward half-close.
