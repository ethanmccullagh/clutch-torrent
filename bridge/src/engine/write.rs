use super::connection::Kind;
use super::message::WriteMessage;
use super::{Engine, TRACE_PACKETS};
use smoltcp::iface::SocketHandle;
use smoltcp::phy::Device;
use smoltcp::socket::{icmp, tcp, udp};
use smoltcp::wire::{Icmpv4Packet, Icmpv4Repr, IpAddress, IpEndpoint, Ipv4Address};

const NAT_PMP_PORT: u16 = 5351;

impl Engine {
    pub fn write(&mut self, msg: WriteMessage) {
        let (handle, kind) = match &msg {
            WriteMessage::TCP { handle, .. } => (*handle, Kind::Tcp),
            WriteMessage::UDP { handle, .. } | WriteMessage::NAT { handle, .. } => {
                (*handle, Kind::Udp)
            }
            WriteMessage::ICMP { handle, .. } => (*handle, Kind::Icmp),
        };
        // SocketSet::get_mut panics on a removed handle or the wrong socket type.
        let Some(conn) = self.connections.get_mut(&handle) else {
            if *TRACE_PACKETS {
                // Routine: a write that raced its socket's close.
                eprintln!("Write to unknown socket {handle}, dropped");
            }
            return;
        };
        if conn.kind != kind {
            eprintln!("{kind:?} write to {:?} socket {handle}, dropped", conn.kind);
            return;
        }

        match msg {
            WriteMessage::TCP { data, .. } => conn.pending.push_back(data),
            WriteMessage::UDP {
                data,
                dst,
                dst_port,
                ..
            } => self.send_udp(handle, &data, Ipv4Address(dst), dst_port),
            WriteMessage::ICMP {
                dst, ident, seq, ..
            } => self.send_ping(handle, Ipv4Address(dst), ident, seq),
            WriteMessage::NAT {
                opcode,
                internal_port,
                ..
            } => {
                let port = internal_port.to_be_bytes();
                // Asks for an hour; the server decides (Proton grants 60 s), so renew from the reply.
                let data = [
                    //V  Op      Reserved  IntPort           ExtPort   Lifetime
                    0x0, opcode, 0x0, 0x0, port[0], port[1], 0x0, 0x0, 0x0, 0x0, 0x0E, 0x10,
                ];
                self.send_udp(handle, &data, self.gateway, NAT_PMP_PORT);
            }
        }
    }

    fn send_udp(&mut self, handle: SocketHandle, data: &[u8], dst: Ipv4Address, port: u16) {
        let socket = self.sockets.get_mut::<udp::Socket>(handle);
        if let Err(e) = socket.send_slice(data, IpEndpoint::new(dst.into(), port)) {
            eprintln!("UDP socket {handle} send error: {e}");
        }
    }

    fn send_ping(&mut self, handle: SocketHandle, dst: Ipv4Address, ident: u16, seq_no: u16) {
        let checksum = self.device.capabilities().checksum;
        let socket = self.sockets.get_mut::<icmp::Socket>(handle);
        // Bound to the first write's ident; replies to other idents won't reach this socket.
        if !socket.is_open() {
            if let Err(e) = socket.bind(icmp::Endpoint::Ident(ident)) {
                eprintln!("ICMP socket {handle} bind to ident {ident} failed: {e}");
                return;
            }
        }
        let repr = Icmpv4Repr::EchoRequest {
            ident,
            seq_no,
            data: &[],
        };
        match socket.send(repr.buffer_len(), IpAddress::Ipv4(dst)) {
            Ok(payload) => repr.emit(&mut Icmpv4Packet::new_unchecked(payload), &checksum),
            Err(e) => eprintln!("ICMP socket {handle} send error: {e}"),
        }
    }

    /// Push queued TCP writes into socket send buffers.
    pub(super) fn flush_writes(&mut self) -> bool {
        let mut moved = false;
        for (handle, conn) in self.connections.iter_mut() {
            if conn.pending.is_empty() {
                continue;
            }
            let sock = self.sockets.get_mut::<tcp::Socket>(*handle);
            if !sock.is_open() {
                // Connection failed or was reset; the reader gets EOF from drain_reads.
                conn.pending.clear();
                continue;
            }
            while let Some(front) = conn.pending.front_mut() {
                match sock.send_slice(front) {
                    Ok(0) | Err(_) => break, // buffer full, or not established yet
                    Ok(n) if n == front.len() => {
                        conn.pending.pop_front();
                    }
                    Ok(n) => {
                        let _ = front.split_to(n);
                    }
                }
                moved = true;
            }
        }
        moved
    }
}
