use super::{Route, TorrentSettings};
use librqbit::dht::DhtPersistenceConfig;
use librqbit::{
    ConnectionOptions, DhtSessionConfig, ListenerMode, ListenerOptions, SessionOptions,
    SessionPersistenceConfig,
};
use std::collections::HashSet;
use std::path::PathBuf;

pub(super) fn session_options(
    saved_dir: Option<PathBuf>,
    route: Route,
    settings: &TorrentSettings,
) -> SessionOptions {
    let fastresume = saved_dir.is_some();
    // ---- The same on both routes ----
    let common = SessionOptions {
        // DHT routing table saved next to the torrent list; the default would be an rqbit folder
        // outside the app.
        dht: settings.use_dht.then(|| DhtSessionConfig {
            persistence: saved_dir.as_ref().map(|dir| DhtPersistenceConfig {
                config_filename: Some(dir.join("dht.json")),
                ..Default::default()
            }),
            ..Default::default()
        }),
        // Trackers on, and no extra trackers added to every torrent.
        disable_trackers: false,
        trackers: HashSet::new(),
        // The torrent list (session.json plus each .torrent file), restored at startup.
        persistence: saved_dir.map(|folder| SessionPersistenceConfig::Json {
            folder: Some(folder),
        }),
        // Restore progress without rechecking every piece (needs persistence).
        fastresume,
        ratelimits: settings.limits(),
        peer_limit: Some(settings.peer_limit()),
        // Not set: identity, block/allow lists, storage, runtime and tracing settings.
        ..Default::default()
    };

    let Route::Vpn {
        proxy_port,
        forwarded_port,
    } = route
    else {
        // ---- Direct, like plain rqbit: the real IP ----
        // Listens on any free port, asks the router to forward it (UPnP), and finds peers on the
        // local network too (local service discovery is on by default).
        return SessionOptions {
            listen: Some(ListenerOptions {
                enable_upnp_port_forwarding: true,
                ..Default::default()
            }),
            ..common
        };
    };

    SessionOptions {
        // ---- Routing through the VPN ----
        // Every outgoing peer connection and tracker request goes through the proxy, and the DHT
        // (SOCKS5 UDP ASSOCIATE) with it. socks5h sends hostnames (trackers, DHT bootstrap nodes)
        // to the bridge, so DNS is resolved inside the tunnel.
        connect: Some(ConnectionOptions {
            proxy_url: Some(format!("socks5h://127.0.0.1:{proxy_port}")),
            ..Default::default()
        }),
        // The tunnel is IPv4 only, so IPv6 peers can't be reached through it.
        ipv4_only: true,
        // Binds sockets to a real network interface. The VPN is not an interface here (the
        // tunnel runs in user space), so this stays unset.
        bind_device_name: None,
        // Local service discovery: multicast on the local network, so off.
        disable_local_service_discovery: true,
        // Incoming peers, only with port forwarding: the bridge relays them to this listener
        // (`Engine::listening`). A free port, so no other program can hold it; loopback only
        // (never the real IP), TCP only (incoming UDP isn't relayed to the listener), and UPnP
        // off (it would open a port on the real router).
        listen: forwarded_port.map(|port| ListenerOptions {
            mode: ListenerMode::TcpOnly,
            listen_addr: ([127, 0, 0, 1], 0).into(),
            enable_upnp_port_forwarding: false,
            announce_port: Some(port),
            ipv4_only: true,
            ..Default::default()
        }),
        // Blocklists would be fetched over HTTP at startup, through the proxy.
        blocklist_url: None,
        allowlist_url: None,
        ..common
    }
}
