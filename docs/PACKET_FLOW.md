# Packet flow

How traffic from a SOCKS5 client gets through the WireGuard tunnel and back. In Clutch the
client is the torrent engine (librqbit); the bridge treats it as a black box.

The whole path runs in one process, with no TUN device and no root: the TCP/IP stack is
smoltcp, running in user space, and the only socket on the real network is the WireGuard UDP
socket. Everything the client sends leaves as encrypted UDP to the VPN server.

## Overview

```mermaid
flowchart LR
    client["Torrent client"]
    socks["SOCKS5 server"]
    engine["Engine<br/>(smoltcp)"]
    wg["WireGuard"]
    server["Proton server"]

    client <-- "SOCKS5" --> socks
    socks <-- "channels" --> engine
    engine <-- "IPv4 packets" --> wg
    wg <-- "encrypted UDP" --> server
```

| Part | File | Does |
|---|---|---|
| SOCKS5 server | `socks5.rs` | Listens on 127.0.0.1:1080 (`--socks-port`, or Clutch's settings). One task per client connection; turns CONNECT and UDP ASSOCIATE into engine sockets. |
| Engine | `engine.rs`, `engine/` | smoltcp TCP, UDP, ICMP and DNS sockets; IPv4 only, MTU 1420. Takes requests on one control channel; each socket answers on its own read channel (`None` = EOF). |
| WireGuard | `wireguard.rs` | boringtun. Encrypts outgoing packets, decrypts incoming ones (dropping IPv6), and runs handshakes and keepalives on a 250 ms timer. Accepts packets only from the config's endpoint. |

## Outgoing TCP (SOCKS5 CONNECT)

```mermaid
sequenceDiagram
    participant C as Client
    participant S as SOCKS5 task
    participant E as Engine
    participant N as Internet (via tunnel)

    C->>S: CONNECT host:port
    opt host is a name
        S->>E: Resolve
        E->>N: DNS query
        N-->>E: A record
        E-->>S: IPv4 address
    end
    S->>E: Connect
    E->>N: SYN
    N-->>E: SYN/ACK
    E-->>S: socket handle
    S-->>C: SUCCEEDED
    loop until either side closes
        C->>S: data
        S->>E: Write
        E->>N: segments
        N-->>E: segments
        E-->>S: data
        S-->>C: data
    end
```

- The engine replies to Connect only after the handshake; a reset or a 60 s timeout gives
  HOST_UNREACHABLE. In practice the Proton server completes every handshake itself, so a dead
  destination gets SUCCEEDED and then silence.
- When the remote closes, the client's connection is shut down for writing. When the client
  closes, its read channel is dropped, which closes the engine socket. The client's half-close
  is not passed on, because the Proton server answers a FIN with a RST.
- IPv6 destinations get ADDRESS_TYPE_NOT_SUPPORTED; names that don't resolve get
  HOST_UNREACHABLE; commands other than CONNECT and UDP ASSOCIATE get COMMAND_NOT_SUPPORTED.

## Outgoing UDP (SOCKS5 UDP ASSOCIATE)

```mermaid
sequenceDiagram
    participant C as Client
    participant S as SOCKS5 task
    participant E as Engine
    participant N as Internet (via tunnel)

    C->>S: UDP ASSOCIATE (on the TCP connection)
    S->>E: Connect UDP
    E-->>S: socket handle
    S-->>C: SUCCEEDED + relay port
    loop until the TCP connection closes
        C->>S: datagram to the relay port
        S->>E: Write
        E->>N: packet
        N-->>E: reply
        E-->>S: data + sender
        S-->>C: datagram from the relay port
    end
```

- Each association has its own relay socket on 127.0.0.1 and one engine UDP socket (32 packets
  buffered each way). Both close when the client closes the TCP connection.
- The relay strips the SOCKS5 header from outgoing datagrams and adds one, naming the sender,
  to replies.
- The client is the address it gave in the request, or, if it gave none, the first sender on
  the relay. Datagrams from anyone else are ignored.
- Names are resolved once per association and cached. Datagrams to names that don't resolve,
  to IPv6 destinations, and fragmented ones are dropped.

## DNS

Hostnames from CONNECT requests and UDP datagrams are resolved by the engine's DNS socket
(A records only) against the DNS server in the WireGuard config, so lookups go through the
tunnel like any other packet. The host's resolver is never used. `.local` names are refused,
as smoltcp would send them as mDNS.

## Incoming (port forwarding, `--forward`)

```mermaid
flowchart LR
    peer["Peer"] -- "public port" --> server["Proton server"]
    server -- "port 46881" --> engine["Engine"]
    engine -- "TCP" --> listen["Listening socket"]
    listen -- "client's port" --> client["Torrent client"]
    engine -- "UDP" --> assoc["First UDP association"]
    assoc --> client
```

- The bridge asks the gateway (10.2.0.1:5351) for a mapping with NAT-PMP, from inside the
  tunnel, for internal port 46881 (`TUNNEL_PORT`). Proton picks the public port: the same one
  while the mapping is renewed (at half its lifetime), often a new one after it lapses.
- **TCP:** the engine keeps 8 sockets listening on 46881. Each connection it accepts is
  relayed to the port on 127.0.0.1 where the caller says the client listens, and closed while
  it says none. Clutch's session listens on a free port and announces the public one; with the
  CLI, the client listens on the public port.
- **UDP:** the first UDP association binds its engine socket to 46881, so unsolicited packets
  (DHT, uTP) reach the client through that association's relay. Later associations use any
  free port.
- Incoming connections appear to come from the gateway, not the real peer, because Proton
  rewrites the source address.

## In Clutch

```mermaid
flowchart LR
    rqbit["librqbit"] --> port["127.0.0.1:proxy port"]
    port -- "VPN connected" --> socks["Bridge SOCKS5 server"]
    port -- "VPN disconnected" --> refuse["Refuser:<br/>accept, close"]
```

- **VPN mode on** (the default): Clutch binds the proxy port at startup (the bridge's
  `ProxyPort`) and holds it until it exits. While the VPN is connected the bridge's SOCKS5 server
  accepts on it; otherwise the `ProxyPort` accepts and closes every connection on the same listener, so connections fail at once and no other
  program can take the port. The torrent engine runs only while the VPN is connected, and
  always through the proxy.
- **VPN mode off:** no bridge and no proxy port. librqbit connects directly, with the real IP.
