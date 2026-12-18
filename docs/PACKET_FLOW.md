# Packet flow

How traffic from a SOCKS5 client (here a torrent client, treated as a black box) gets through
the WireGuard tunnel and back. Everything runs in one process with no TUN device and no root;
the TCP/IP stack is smoltcp, running in user space.

## Overview

```mermaid
flowchart TB
    client["<b>Torrent client</b> (black box)"]

    socks["<b>SOCKS5 server</b> (socks5.rs), one task per client connection<br/>CONNECT → relay(): client TcpStream ⇄ engine TCP socket<br/>UDP ASSOCIATE → relay UdpSocket ⇄ engine UDP socket<br/>hostnames → ProxyMessage::Resolve (never the host resolver)"]

    engine["<b>Engine task</b> (engine.rs): smoltcp Interface + SocketSet<br/>TCP, UDP, ICMP and DNS sockets; IPv4 only; MTU 1420<br/>address and DNS server from the WireGuard config<br/>wakes on: tunnel packet, control message, reader wake-up, timer"]

    wg["<b>WireGuard tasks</b> (wireguard.rs), one boringtun Tunn<br/>transmit: encapsulate → send_to(endpoint)<br/>receive: recv_from (endpoint only) → decapsulate → engine<br/>(IPv6 packets from the tunnel are dropped)<br/>timers: every 250 ms: handshakes, keepalives, rekeys"]

    server["<b>Proton WireGuard server</b> → internet<br/>(source = the VPN's public IP)"]

    client -- "TCP to 127.0.0.1:1080" --> socks
    client -- "UDP datagrams with SOCKS5 UDP header<br/>to 127.0.0.1:&lt;relay port from UDP ASSOCIATE reply&gt;" --> socks
    socks -- "control channel (mpsc, 100):<br/>ProxyMessage::Connect / Write / Resolve" --> engine
    engine -- "per-socket read channel (mpsc, 100):<br/>Some((data, from)) | None = EOF" --> socks
    engine -- "raw IPv4 packets<br/>(QueueDevice → vpn_sender, unbounded)" --> wg
    wg -- "raw IPv4 packets<br/>(device_receiver, mpsc 100)" --> engine
    wg <-- "one UDP socket 0.0.0.0:&lt;ephemeral&gt;,<br/>encrypted, to the config's Endpoint" --> server
```

The only socket that touches the real network is the WireGuard UDP socket. Everything the
client sends leaves as encrypted UDP to the VPN server.

## Outgoing TCP (SOCKS5 CONNECT)

```mermaid
sequenceDiagram
    participant C as Client
    participant S as SOCKS5 task
    participant E as Engine
    participant P as Tunnel → server → peer

    C->>S: greeting (no auth)
    C->>S: CONNECT host:port
    opt hostname
        S->>E: Resolve
        E->>P: DNS query (A)
        P-->>E: answer
        E-->>S: IPv4 address
    end
    S->>E: Connect TCP
    E->>P: SYN
    P-->>E: SYN/ACK
    E-->>S: handle
    Note over S,E: reply only after the handshake<br/>(None on reset or 60 s timeout)
    S-->>C: SUCCEEDED
    loop data
        C->>S: data
        S->>E: Write TCP
        E->>P: segments
        P-->>E: segments
        E-->>S: Some((data, from))
        S-->>C: data
    end
    C->>S: close
    S->>E: drop read channel
    E->>P: FIN / close
```

- The client's half-close is not passed on: the Proton server answers a FIN with a RST.
- The Proton server completes every handshake itself, so a dead destination still gets
  SUCCEEDED, followed by silence.
- IPv6 destinations get ADDRESS_TYPE_NOT_SUPPORTED; unresolvable names get HOST_UNREACHABLE.

## Outgoing UDP (SOCKS5 UDP ASSOCIATE)

```mermaid
sequenceDiagram
    participant C as Client
    participant S as SOCKS5 task
    participant E as Engine → tunnel

    C->>S: UDP ASSOCIATE (over TCP)
    Note over S: bind relay 127.0.0.1:#lt;ephemeral#gt;
    S->>E: Connect UDP
    Note over E: new UDP socket<br/>(32 packets each way)
    S-->>C: SUCCEEDED + relay address
    loop datagrams
        C->>S: datagram + SOCKS5 header (to the relay port)
        Note over S: strip header, resolve name<br/>(cached per association)
        S->>E: Write UDP
        Note over E: packet out through the tunnel
        E-->>S: Some((data, from)) for each reply packet
        S-->>C: datagram + SOCKS5 header
    end
    C->>S: close the TCP connection
    Note over S,E: association ends, both sockets dropped
```

- The first sender on the relay is taken as the client; datagrams from anyone else are ignored.
- Fragmented datagrams and IPv6 destinations are dropped.

## DNS

Hostnames from CONNECT requests and UDP datagrams are resolved by the engine's smoltcp DNS
socket (A records only) against the DNS server in the WireGuard config, so lookups go through
the tunnel like any other packet. The host's resolver is never used.

## Incoming (with port forwarding, `--forward`)

```mermaid
flowchart LR
    peer["Peer"] --> pub["VPN public IP:<br/>&lt;public port&gt;"]
    pub --> server["Proton server"]
    server -- "tunnel, to internal port<br/>TUNNEL_PORT (46881)" --> engine["Engine"]

    engine -- TCP --> listen["one of 8 engine<br/>listening sockets accepts"]
    listen --> relay["TcpStream to<br/>127.0.0.1:&lt;public port&gt;<br/>→ relay()"]
    relay --> client["Client"]

    engine -- UDP --> usock["engine UDP socket bound to<br/>TUNNEL_PORT by the first<br/>UDP ASSOCIATE"]
    usock --> urelay["that association's relay"]
    urelay --> client
```

- The mapping is made with NAT-PMP to the gateway (10.2.0.1:5351), from an engine UDP socket
  inside the tunnel, for internal port `TUNNEL_PORT`. Proton picks the public port: the same
  one while the mapping is renewed (at half the granted lifetime), often a new one after it
  lapses.
- Incoming connections appear to come from the gateway, not the real peer (Proton rewrites
  the source address).
- For incoming TCP, the client (black box) must listen on 127.0.0.1:<public port>.

## While the VPN is disconnected (Clutch)

```mermaid
flowchart LR
    client["Client"] --> port["127.0.0.1:&lt;proxy port&gt;"]
    port --> refuse["refuse_connections:<br/>accept, then close at once"]
```

Clutch holds the proxy port from startup until exit. When the bridge stops, the refuser takes
over the same listener, so the client's connections fail immediately and no other program can
bind the port. Nothing reaches the network until the bridge starts again.
