use super::connection::{Connection, Kind};
use super::device::MTU;
use super::message::ConnectMessage;
use super::Engine;
use smoltcp::iface::SocketHandle;
use smoltcp::socket::tcp::State;
use smoltcp::socket::{icmp, tcp, udp};
use smoltcp::time::Duration;
use smoltcp::wire::{IpAddress, IpEndpoint, IpListenEndpoint};

// The receive buffer is the advertised window (smoltcp scales it), so it caps each connection's
// download at about size / round trip: 64 KiB held a connection to ~4.5 MB/s at 15 ms. Bigger
// costs memory per connection (up to 128 peers per torrent), so 512 KiB.
const TCP_RX_BUFFER_SIZE: usize = 512 * 1024;
// Caps each connection's upload the same way.
const TCP_TX_BUFFER_SIZE: usize = 64 * 1024;
// Without a timeout, a closing socket whose peer vanished retransmits its FIN forever and is never pruned.
const TCP_TIMEOUT: Duration = Duration::from_secs(60);
// Fewer drops all but the first packets of a burst (e.g. DHT replies).
const UDP_PACKETS: usize = 32;
// UDP/ICMP buffers must hold full-MTU packets; smaller ones silently drop bigger datagrams.
const UDP_BUFFER_SIZE: usize = UDP_PACKETS * MTU;
const ICMP_BUFFER_SIZE: usize = MTU;
const EPHEMERAL_PORTS: std::ops::RangeInclusive<u16> = 49152..=65535;

/// The new socket and its local port (ICMP has none), or why it couldn't be opened.
type Opened = Result<(SocketHandle, Option<u16>), String>;

impl Engine {
    pub fn connect(&mut self, msg: ConnectMessage) {
        let (opened, resp, read, kind) = match msg {
            ConnectMessage::UDP {
                local_port,
                resp,
                read,
            } => (self.open_udp(local_port), resp, read, Kind::Udp),
            ConnectMessage::TCP {
                remote,
                local_port,
                connect,
                resp,
                read,
            } => (
                self.open_tcp(remote, local_port, connect),
                resp,
                read,
                Kind::Tcp,
            ),
            ConnectMessage::ICMP { resp, read } => (self.open_icmp(), resp, read, Kind::Icmp),
        };
        let (handle, port) = match opened {
            Ok(opened) => opened,
            Err(e) => {
                eprintln!("{e}");
                let _ = resp.send(None);
                return;
            }
        };

        // A fixed port that is already in use stays owned by the first socket.
        let reserved = port.filter(|p| self.used_ports.insert(*p));
        let mut conn = Connection::new(read, handle, &self.wake, reserved, kind);
        if kind == Kind::Tcp {
            conn.connecting = Some(resp); // answered by finish_connects
        } else {
            let _ = resp.send(Some(handle));
        }
        self.connections.insert(handle, conn);
    }

    fn open_udp(&mut self, local_port: u16) -> Opened {
        let buffer = || {
            udp::PacketBuffer::new(
                vec![udp::PacketMetadata::EMPTY; UDP_PACKETS],
                vec![0; UDP_BUFFER_SIZE],
            )
        };
        let mut socket = udp::Socket::new(buffer(), buffer());
        let port = self.pick_port(local_port)?;
        socket
            .bind(IpListenEndpoint {
                addr: self.iface.ipv4_addr().map(IpAddress::Ipv4),
                port,
            })
            .map_err(|e| format!("smoltcp UDP bind error: {e}"))?;
        Ok((self.sockets.add(socket), Some(port)))
    }

    fn open_tcp(&mut self, remote: IpEndpoint, local_port: u16, connect: bool) -> Opened {
        // The interface has no IPv6 address; smoltcp panics if asked to send from one.
        if !matches!(remote.addr, IpAddress::Ipv4(_)) {
            return Err(format!(
                "TCP connect to {remote} refused: only IPv4 is supported"
            ));
        }
        let buffer = |size| tcp::SocketBuffer::new(vec![0; size]);
        let mut socket = tcp::Socket::new(buffer(TCP_RX_BUFFER_SIZE), buffer(TCP_TX_BUFFER_SIZE));
        socket.set_timeout(Some(TCP_TIMEOUT));
        let port = self.pick_port(local_port)?;
        if connect {
            socket
                .connect(self.iface.context(), remote, port)
                .map_err(|e| format!("smoltcp TCP connect error: {e}"))?;
        } else {
            socket
                .listen(port)
                .map_err(|e| format!("smoltcp TCP listen error: {e}"))?;
        }
        Ok((self.sockets.add(socket), Some(port)))
    }

    fn open_icmp(&mut self) -> Opened {
        let buffer = || {
            icmp::PacketBuffer::new(vec![icmp::PacketMetadata::EMPTY], vec![0; ICMP_BUFFER_SIZE])
        };
        let socket = icmp::Socket::new(buffer(), buffer());
        Ok((self.sockets.add(socket), None))
    }

    /// `requested`, or a free ephemeral port if it is 0.
    fn pick_port(&self, requested: u16) -> Result<u16, String> {
        if requested != 0 {
            return Ok(requested);
        }
        if self.used_ports.len() >= EPHEMERAL_PORTS.len() {
            return Err("no free ephemeral port".into());
        }
        loop {
            let port = rand::random_range(EPHEMERAL_PORTS);
            if !self.used_ports.contains(&port) {
                return Ok(port);
            }
        }
    }

    /// Answer TCP connects and listens whose handshake finished: the handle if it was
    /// established, `None` if it was refused or timed out.
    pub(super) fn finish_connects(&mut self) -> bool {
        let mut moved = false;
        for (handle, conn) in self.connections.iter_mut() {
            if conn.connecting.is_none() {
                continue;
            }
            let result = match self.sockets.get::<tcp::Socket>(*handle).state() {
                State::Listen | State::SynSent | State::SynReceived => continue,
                State::Closed => None,
                // Established, or already closing after the peer sent data and a FIN.
                _ => Some(*handle),
            };
            if let Some(resp) = conn.connecting.take() {
                let _ = resp.send(result);
                moved = true;
            }
        }
        moved
    }
}
