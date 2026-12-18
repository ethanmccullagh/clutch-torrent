//! Incoming connections: asks the VPN server for a port with NAT-PMP (what `natpmpc` does),
//! keeps the mapping alive, and forwards incoming TCP connections to the port on 127.0.0.1 the
//! caller says its torrent client listens on, if any. Incoming UDP is delivered through the SOCKS5 UDP association
//! bound to `TUNNEL_PORT` (see `socks5.rs`).
//!
//! The server picks the public port (Proton: one per key, kept across reconnects) and sends
//! incoming traffic to the internal port we asked for, `TUNNEL_PORT`, inside the tunnel.

use crate::engine::message::{ConnectMessage, ProxyMessage, SocketReadChannel, WriteMessage};
use crate::socks5::relay;
use anyhow::{bail, Context, Result};
use bytes::Bytes;
use smoltcp::iface::SocketHandle;
use smoltcp::wire::{IpAddress, IpEndpoint};
use std::net::Ipv4Addr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpStream;
use tokio::sync::{mpsc, oneshot, watch};

/// Listening sockets kept ready; each accepts one connection, then is replaced.
const LISTENERS: usize = 8;

/// The internal port asked for: incoming traffic arrives on it inside the tunnel. Fixed, so the
/// server keeps giving the same public port. Below the engine's ephemeral range, so no clash.
pub const TUNNEL_PORT: u16 = 46881;

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Mapping {
    pub public_ip: Ipv4Addr,
    pub tcp_port: u16,
    pub udp_port: u16,
    /// Seconds the server keeps the mapping (Proton grants 60).
    pub lifetime: u32,
}

/// The current mapping, or why there is none (forwarding keeps retrying).
pub type Forwarding = Result<Mapping, String>;

/// Waits between failed NAT-PMP attempts; the last repeats. Proton's NAT-PMP sometimes doesn't
/// answer or refuses for a while, e.g. right after connecting.
const BACKOFF_SECS: [u64; 6] = [1, 2, 4, 8, 15, 30];

/// Ask the VPN server for a port (TCP and UDP) and forward incoming TCP connections to
/// 127.0.0.1:<`forward_to`>, in the background until the engine stops; while `forward_to` is
/// `None` they are closed. Never fails: the returned state is an error until the server grants a
/// port, and follows every change. `incoming` counts the connections handed to the client: proof
/// that peers can reach it.
pub fn start_port_forward(
    proxy_tx: mpsc::Sender<ProxyMessage>,
    incoming: Arc<AtomicU64>,
    forward_to: watch::Receiver<Option<u16>>,
) -> watch::Receiver<Forwarding> {
    let (state_tx, state) = watch::channel(Err("asking the VPN server for a port".to_string()));
    tokio::spawn(keep_mapping(proxy_tx.clone(), state_tx));
    for _ in 0..LISTENERS {
        tokio::spawn(accept_loop(
            proxy_tx.clone(),
            forward_to.clone(),
            incoming.clone(),
        ));
    }
    state
}

/// Map `TUNNEL_PORT` and keep it mapped: renew at half the lifetime (RFC 6886) and retry
/// failures with backoff. After a failed renewal the mapping stands until its lifetime ends.
async fn keep_mapping(proxy_tx: mpsc::Sender<ProxyMessage>, state: watch::Sender<Forwarding>) {
    let mut nat = match NatPmp::new(proxy_tx.clone()).await {
        Ok(nat) => nat,
        Err(e) => {
            let _ = state.send_replace(Err(format!("{e:#}"))); // only when the engine is gone
            return;
        }
    };
    let mut failures = 0;
    // When the current mapping lapses unless renewed.
    let mut expires: Option<tokio::time::Instant> = None;
    while !proxy_tx.is_closed() {
        let wait = match nat.map(TUNNEL_PORT).await {
            Ok(mapping) => {
                failures = 0;
                expires = Some(tokio::time::Instant::now() + secs(mapping.lifetime));
                state.send_if_modified(|current| {
                    let same = |m: &Mapping| {
                        (m.public_ip, m.tcp_port, m.udp_port)
                            == (mapping.public_ip, mapping.tcp_port, mapping.udp_port)
                    };
                    let changed = !current.as_ref().is_ok_and(same);
                    if changed {
                        println!("Port mapping: {mapping}");
                    }
                    *current = Ok(mapping);
                    changed
                });
                secs((mapping.lifetime / 2).max(1))
            }
            Err(e) => {
                let e = format!("{e:#}");
                eprintln!("NAT-PMP failed, retrying: {e}");
                if expires.is_none_or(|t| tokio::time::Instant::now() >= t) {
                    expires = None;
                    let _ = state.send_replace(Err(e));
                }
                let wait = BACKOFF_SECS[failures.min(BACKOFF_SECS.len() - 1)];
                failures += 1;
                Duration::from_secs(wait)
            }
        };
        tokio::time::sleep(wait).await;
    }
}

fn secs(s: u32) -> Duration {
    Duration::from_secs(s.into())
}

impl std::fmt::Display for Mapping {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "TCP {ip}:{} UDP {ip}:{} (lifetime {} s)",
            self.tcp_port,
            self.udp_port,
            self.lifetime,
            ip = self.public_ip
        )
    }
}

/// Keep one listening socket on `TUNNEL_PORT`; forward each accepted connection to the client
/// on 127.0.0.1:<`forward_to`>.
async fn accept_loop(
    proxy_tx: mpsc::Sender<ProxyMessage>,
    forward_to: watch::Receiver<Option<u16>>,
    incoming: Arc<AtomicU64>,
) {
    loop {
        let (resp, accepted) = oneshot::channel();
        let (read, read_rx) = mpsc::channel::<SocketReadChannel>(100);
        let listen = ProxyMessage::Connect {
            msg: ConnectMessage::TCP {
                remote: IpEndpoint::new(IpAddress::v4(0, 0, 0, 0), 0),
                local_port: TUNNEL_PORT,
                connect: false,
                resp,
                read,
            },
        };
        if proxy_tx.send(listen).await.is_err() {
            return; // engine stopped
        }
        let handle = match accepted.await {
            Ok(Some(handle)) => handle,
            Ok(None) => {
                // Listen failed, or the peer aborted mid-handshake; don't spin if it keeps failing.
                tokio::time::sleep(Duration::from_secs(1)).await;
                continue;
            }
            Err(_) => return, // engine stopped
        };
        // Never a port the client doesn't hold: whatever else listens there would get the peer.
        let Some(port) = *forward_to.borrow() else {
            continue; // the client isn't listening; dropping read_rx closes the connection
        };
        let proxy_tx = proxy_tx.clone();
        let incoming = incoming.clone();
        tokio::spawn(async move {
            match TcpStream::connect(("127.0.0.1", port)).await {
                Ok(stream) => {
                    incoming.fetch_add(1, Ordering::Relaxed);
                    if let Err(e) = relay(stream, handle, read_rx, proxy_tx).await {
                        eprintln!("incoming connection on port {port}: {e}");
                    }
                }
                // Dropping read_rx closes the engine socket, so the peer sees the connection end.
                Err(e) => eprintln!(
                    "incoming connection dropped, nothing listening on 127.0.0.1:{port}: {e}"
                ),
            }
        });
    }
}

/// NAT-PMP (RFC 6886) client talking to the gateway from an engine UDP socket.
struct NatPmp {
    proxy_tx: mpsc::Sender<ProxyMessage>,
    handle: SocketHandle,
    replies: mpsc::Receiver<SocketReadChannel>,
}

impl NatPmp {
    async fn new(proxy_tx: mpsc::Sender<ProxyMessage>) -> Result<Self> {
        let (resp, handle) = oneshot::channel();
        let (read, replies) = mpsc::channel(10);
        proxy_tx
            .send(ProxyMessage::Connect {
                msg: ConnectMessage::UDP {
                    local_port: 0,
                    resp,
                    read,
                },
            })
            .await?;
        let handle = handle
            .await?
            .context("engine could not create the NAT-PMP socket")?;
        Ok(Self {
            proxy_tx,
            handle,
            replies,
        })
    }

    /// Request (or renew) TCP and UDP mappings for `port`.
    async fn map(&mut self, port: u16) -> Result<Mapping> {
        let public = self.request(0, 0).await?;
        let udp = self.request(1, port).await?;
        let tcp = self.request(2, port).await?;
        Ok(Mapping {
            public_ip: Ipv4Addr::new(public[8], public[9], public[10], public[11]),
            udp_port: u16::from_be_bytes([udp[10], udp[11]]),
            tcp_port: u16::from_be_bytes([tcp[10], tcp[11]]),
            lifetime: u32::from_be_bytes([tcp[12], tcp[13], tcp[14], tcp[15]])
                .min(u32::from_be_bytes([udp[12], udp[13], udp[14], udp[15]])),
        })
    }

    /// Send one request; return its reply (checked: opcode, result code, length). UDP can lose
    /// packets, so it tries 3 times.
    async fn request(&mut self, opcode: u8, internal_port: u16) -> Result<Bytes> {
        let reply_len = if opcode == 0 { 12 } else { 16 };
        for _ in 0..3 {
            self.proxy_tx
                .send(ProxyMessage::Write {
                    msg: WriteMessage::NAT {
                        handle: self.handle,
                        opcode,
                        internal_port,
                    },
                })
                .await?;
            let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
            while let Ok(reply) = tokio::time::timeout_at(deadline, self.replies.recv()).await {
                let Some(Some((reply, _))) = reply else {
                    bail!("NAT-PMP socket closed");
                };
                if reply.len() < reply_len || reply[1] != 128 + opcode {
                    continue; // a late reply to an earlier request
                }
                let code = u16::from_be_bytes([reply[2], reply[3]]);
                if code != 0 {
                    bail!("NAT-PMP opcode {opcode} refused with result code {code}");
                }
                return Ok(reply);
            }
        }
        bail!("no NAT-PMP reply from the gateway for opcode {opcode}")
    }
}
