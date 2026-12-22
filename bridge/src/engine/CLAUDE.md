# engine

A tokio task that owns the smoltcp stack and connects it to the tunnel and to clients. Also covers `../engine.rs`.

## Files

- `../engine.rs`: `Engine`, its setup and the event loop, `TRACE_PACKETS`
- `message.rs`: `ProxyMessage`, `WriteMessage`, `ConnectMessage`, the read channel type
- `device.rs`: the smoltcp device backed by channels, `MTU`
- `connection.rs`: per-socket state, `Kind`
- `connect.rs`: opens TCP/UDP/ICMP sockets, picks ports, buffer sizes
- `read.rs`: received data to readers, EOFs, closes sockets
- `write.rs`: writes, pings, NAT-PMP requests, queued TCP writes
- `dns.rs`: hostname lookups

## Rules

- Spawn `run_engine` as a tokio task, never on a blocking thread. It is event-driven only, no polling: it sleeps until a tunnel packet, a control message, a reader wake-up (room made in, or dropped, read channel) or smoltcp's next timer, then moves data until nothing more can move.
- Read channel: `Some((data, from))` is data (`from` port 0 for ICMP), `None` is EOF (closed, reset, or connect failed). Dropping it closes the socket. Reserve room before reading from smoltcp, so a full channel never loses data.
- Check every `WriteMessage` against the socket's recorded `Kind`: `SocketSet::get_mut` panics on a mismatch or a removed handle and kills the engine.
- IPv4 only: smoltcp panics sending from IPv6. Refuse IPv6 remotes and `.local` names (mDNS, sent to an IPv6 multicast address) on every path.
- Resolve hostnames only in the engine (`ProxyMessage::Resolve`, A records, the config's DNS server). Never use the host resolver (`to_socket_addrs`, `lookup_host`): it leaks DNS.
- Outgoing TCP connects reply after the handshake (`None` on reset or the 60 s timeout). TCP listen (`connect: false`) replies when a peer connects; one connection per listening socket. TCP writes queue until sendable.
- ICMP sockets bind to the ident of their first write; echo requests (including the server's MTU probes after a handshake) never reach readers.
- Keep UDP sockets at 32 packets each way (`UDP_PACKETS`): fewer drops bursts (`socks5_tests::udp_associate_burst`). UDP/ICMP buffers must hold full-MTU packets.
- The TCP receive buffer is the advertised window, so it caps each connection's download at about size ÷ round trip: 512 KiB, a trade against memory per peer.
- Ports the engine picks (`local_port: 0`) never collide; fixed ports aren't checked.
- The engine→tunnel channel is unbounded: smoltcp can't wait for room (C5 in the roadmap).
