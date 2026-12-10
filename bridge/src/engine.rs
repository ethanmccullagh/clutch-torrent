//! The engine: a tokio task that owns the smoltcp stack and bridges it to the tunnel and to clients.
//!
//! It sleeps until one of these happens, then moves data until nothing more can move:
//!   1. a packet arrives from the tunnel (`device_receiver`)
//!   2. a control message arrives (`control_receiver`)
//!   3. a reader made room in, or dropped, its read channel (`wake`)
//!   4. smoltcp's next timer fires (`poll_delay`: retransmits, keepalives, ...)

mod connect;
mod connection;
mod device;
mod dns;
pub mod message;
mod read;
mod write;

use crate::config::{dns_server, first_ipv4};
use connection::Connection;
use device::QueueDevice;
use ini::Ini;
use message::ProxyMessage;
use smoltcp::iface::{Config, Interface, SocketHandle, SocketSet};
use smoltcp::phy::{Device, Tracer};
use smoltcp::socket::dns as smoltcp_dns;
use smoltcp::time::{Duration, Instant};
use smoltcp::wire::{HardwareAddress, IpAddress, IpCidr, Ipv4Address, Ipv4Cidr};
use std::collections::{HashMap, HashSet};
use std::net::Ipv4Addr;
use std::sync::LazyLock;
use tokio::sync::{mpsc, oneshot};

/// Printing every packet is slow, so it's opt-in: set `TRACE_PACKETS`. Always on in tests, where
/// the trace is only shown for failures. Also shows routine socket events (sockets pruned).
static TRACE_PACKETS: LazyLock<bool> =
    LazyLock::new(|| cfg!(test) || std::env::var_os("TRACE_PACKETS").is_some());

pub async fn run_engine(
    conf: Ini,
    mut device_receiver: mpsc::Receiver<Vec<u8>>,
    vpn_sender: mpsc::UnboundedSender<Vec<u8>>,
    mut control_receiver: mpsc::Receiver<ProxyMessage>,
) {
    let (wake_tx, mut wake_rx) = mpsc::unbounded_channel();
    let mut engine = Engine::new(conf, vpn_sender, wake_tx);

    loop {
        engine.service();
        let timer = engine.poll_delay();

        tokio::select! {
            Some(packet) = device_receiver.recv() => {
                engine.push_packet(packet);
                // Take the rest of a burst so one service pass handles it.
                while let Ok(packet) = device_receiver.try_recv() {
                    engine.push_packet(packet);
                }
            }
            msg = control_receiver.recv() => match msg {
                Some(ProxyMessage::Connect { msg }) => engine.connect(msg),
                Some(ProxyMessage::Write { msg }) => engine.write(msg),
                Some(ProxyMessage::Resolve { name, resp }) => engine.resolve(&name, resp),
                Some(ProxyMessage::Close) | None => break,
            },
            Some(handle) = wake_rx.recv() => engine.unblock(handle),
            _ = sleep_for(timer) => {}
        }
    }
}

/// Sleep for smoltcp's requested delay, or forever if it has no pending timers.
async fn sleep_for(delay: Option<Duration>) {
    match delay {
        Some(d) => tokio::time::sleep(d.into()).await,
        None => std::future::pending().await,
    }
}

pub struct Engine {
    iface: Interface,
    device: Tracer<QueueDevice>,
    sockets: SocketSet<'static>,
    connections: HashMap<SocketHandle, Connection>,
    wake: mpsc::UnboundedSender<SocketHandle>,
    /// Local ports in use, so an engine-picked port never collides.
    used_ports: HashSet<u16>,
    /// The VPN gateway (the config's DNS server), which also answers NAT-PMP.
    gateway: Ipv4Address,
    dns: SocketHandle,
    dns_queries: Vec<(smoltcp_dns::QueryHandle, oneshot::Sender<Option<Ipv4Addr>>)>,
}

impl Engine {
    pub fn new(
        conf: Ini,
        vpn_sender: mpsc::UnboundedSender<Vec<u8>>,
        wake: mpsc::UnboundedSender<SocketHandle>,
    ) -> Self {
        let gateway = dns_server(&conf);
        let (iface, device, mut sockets) = setup_engine(conf, QueueDevice::new(vpn_sender));
        let dns = sockets.add(smoltcp_dns::Socket::new(
            &[IpAddress::Ipv4(gateway)],
            vec![],
        ));
        Self {
            iface,
            device,
            sockets,
            connections: HashMap::new(),
            wake,
            used_ports: HashSet::new(),
            gateway,
            dns,
            dns_queries: Vec::new(),
        }
    }

    pub fn push_packet(&mut self, packet: Vec<u8>) {
        self.device.get_mut().inbox.push_back(packet);
    }

    pub fn poll_delay(&mut self) -> Option<Duration> {
        self.iface.poll_delay(Instant::now(), &self.sockets)
    }

    /// Move data between smoltcp and the channels until nothing more can move.
    pub fn service(&mut self) {
        loop {
            // `|` not `||`: all must run every pass.
            let moved = self.flush_writes()
                | self.drain_reads()
                | self.finish_queries()
                | self.finish_connects();
            let changed = self
                .iface
                .poll(Instant::now(), &mut self.device, &mut self.sockets);
            if !moved && !changed {
                break;
            }
        }
    }
}

fn setup_engine<'a, D: Device>(conf: Ini, device: D) -> (Interface, Tracer<D>, SocketSet<'a>) {
    let config = Config::new(HardwareAddress::Ip);

    let mut tracer = Tracer::new(device, |timestamp, packet| {
        if !*TRACE_PACKETS {
            return;
        }
        let text = packet.to_string();
        // Packet's direction field is private; smoltcp prefixes Tx with "-> " and Rx with "<- ".
        let color = if text.starts_with("->") { "31" } else { "32" }; // red out, green in
        println!("\x1b[{color}m[{timestamp}] {}\x1b[0m", text.trim_end());
    });

    let vpn_ip: Ipv4Cidr = first_ipv4(&conf, "Address");

    let gateway_ip = dns_server(&conf);

    let mut iface = Interface::new(config, &mut tracer, Instant::now());

    iface.update_ip_addrs(|addrs| {
        addrs
            .push(IpCidr::new(vpn_ip.address().into(), 32))
            .expect("interface address list is full");
    });

    iface
        .routes_mut()
        .add_default_ipv4_route(gateway_ip)
        .expect("routing table is full, cannot add default route");

    iface.set_any_ip(true);

    let sockets = SocketSet::new(vec![]);

    (iface, tracer, sockets)
}
