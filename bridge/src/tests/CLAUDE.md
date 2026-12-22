# bridge tests

Tests through the real WireGuard tunnel (see the root CLAUDE.md for the config and the one-session-per-key rule). Also covers `../tests.rs`.

## Files

- `../tests.rs`: `test_env()` (the shared tunnel, engine and SOCKS5 server), `lock_tunnel()`, helpers
- `tunnel_tests.rs`: raw packets through boringtun, no engine
- `icmp_tests.rs`, `tcp_tests.rs`, `udp_tests.rs`, `nat_pmp_tests.rs`: engine sockets driven by `ProxyMessage`s
- `port_forward_tests.rs`: real inbound TCP and UDP from this machine's network to the VPN's public address
- `socks5_tests.rs`: the SOCKS5 server on 127.0.0.1:1080

## Rules

- Never open a second tunnel: use `test_env()`, and `.vpn`/`.tap` for raw packets. The shared tasks run on their own runtime, as each `#[tokio::test]` runtime dies with its test.
- Tests run one at a time in name order (`RUST_TEST_THREADS=1`, plus `lock_tunnel()`): they reuse ports such as 5000, and port 1080.
- Don't send `ProxyMessage::Close`: it stops the shared engine for every later test. Drop the read channel to close a socket.
- Targets: TCP echo `45.79.112.203:4242` (line based), DNS `8.8.8.8:53`, NAT-PMP `10.2.0.1:5351`. Not `8.8.8.8:80` (no HTTP).
- `nat_pmp_tests::udp_mapping` and `port_forward_tests::inbound_tcp_and_udp` create real mappings (Proton grants 60 s).
- `port_forward_tests` sends traffic from outside the tunnel and must run before `socks5_tests` (keep the file names in that order), so its UDP association is the first and binds the forwarded port.
- Proton never refuses a connect (see `../../CLAUDE.md`), so there are no refused-connect tests.
