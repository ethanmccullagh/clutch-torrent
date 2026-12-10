use super::message::SocketReadChannel;
use super::{Engine, TRACE_PACKETS};
use bytes::Bytes;
use smoltcp::iface::SocketHandle;
use smoltcp::socket::tcp::State;
use smoltcp::socket::Socket;
use smoltcp::wire::{IpAddress, IpEndpoint};
use tokio::sync::mpsc::error::TrySendError;

const READ_CHUNK: usize = 2048;

impl Engine {
    /// Called when a reader made room in, or dropped, its channel.
    pub fn unblock(&mut self, handle: SocketHandle) {
        if let Some(task) = self
            .connections
            .get_mut(&handle)
            .and_then(|c| c.blocked.take())
        {
            task.abort();
        }
    }

    /// Forward received data to readers, send EOFs, and close sockets whose reader is gone.
    pub(super) fn drain_reads(&mut self) -> bool {
        let mut moved = false;
        let mut dead = Vec::new();
        let mut buf = [0u8; READ_CHUNK];

        for (handle, socket) in self.sockets.iter_mut() {
            let Some(conn) = self.connections.get_mut(&handle) else {
                continue;
            };

            if conn.read.is_closed() {
                if let Socket::Tcp(sock) = socket {
                    // Graceful FIN; the socket is removed once smoltcp finishes closing it.
                    sock.close();
                    if sock.is_open() {
                        continue;
                    }
                }
                dead.push(handle);
                continue;
            }
            if conn.blocked.is_some() {
                continue;
            }

            let full = loop {
                // Reserve before reading so a full channel never loses data already taken from smoltcp.
                let permit = match conn.read.try_reserve() {
                    Ok(permit) => permit,
                    Err(e) => break matches!(e, TrySendError::Full(())),
                };
                let Some(item) = receive(socket, &mut conn.eof_sent, &mut buf) else {
                    break false;
                };
                permit.send(item);
                moved = true;
            };
            if full {
                conn.block(handle, &self.wake);
            }
        }

        for handle in dead {
            self.remove(handle);
        }
        moved
    }

    fn remove(&mut self, handle: SocketHandle) {
        if *TRACE_PACKETS {
            eprintln!("Socket {handle} reader gone, pruned");
        }
        self.sockets.remove(handle);
        if let Some(port) = self
            .connections
            .remove(&handle)
            .and_then(|c| c.reserved_port)
        {
            self.used_ports.remove(&port);
        }
    }
}

/// The socket's next item for its reader (`Some(None)` is EOF, sent once), or `None` if it has
/// nothing right now.
fn receive(socket: &mut Socket, eof_sent: &mut bool, buf: &mut [u8]) -> Option<SocketReadChannel> {
    match socket {
        Socket::Tcp(sock) if sock.can_recv() => {
            let from = sock
                .remote_endpoint()
                .unwrap_or(IpEndpoint::new(IpAddress::v4(0, 0, 0, 0), 0));
            let n = sock.recv_slice(buf).ok()?;
            Some(Some((Bytes::copy_from_slice(&buf[..n]), from)))
        }
        Socket::Tcp(sock) => {
            let handshaking = matches!(
                sock.state(),
                State::Listen | State::SynSent | State::SynReceived
            );
            if *eof_sent || sock.may_recv() || handshaking {
                return None;
            }
            *eof_sent = true;
            Some(None)
        }
        Socket::Udp(sock) => {
            let (n, meta) = sock.recv_slice(buf).ok()?;
            Some(Some((Bytes::copy_from_slice(&buf[..n]), meta.endpoint)))
        }
        Socket::Icmp(sock) => loop {
            let (data, addr) = sock.recv().ok()?;
            // Skip echo requests (e.g. the server's MTU probes): smoltcp answers them itself.
            if data.first() != Some(&8) {
                let from = IpEndpoint::new(addr, 0);
                return Some(Some((Bytes::copy_from_slice(data), from)));
            }
        },
        _ => None,
    }
}
