//! The torrent engine: librqbit. With a VPN configured, its traffic goes through the bridge's
//! SOCKS5 proxy, and it only starts once the VPN is connected; without one, it runs like plain
//! rqbit, from the real IP (`Route`).
//!
//! Through the VPN, peer connections and HTTP(S) trackers go through the proxy over TCP; UDP
//! trackers and the DHT go through it with SOCKS5 UDP ASSOCIATE. That needs the librqbit fork in
//! `vendor/rqbit` (PR #747): librqbit from crates.io would send UDP trackers and the DHT from the
//! real IP. The `udp_tracker_*` and `dht_*` tests fail if anything goes around the proxy.
//!
//! Incoming peers through the VPN: with port forwarding, the bridge relays connections to
//! Proton's public port to 127.0.0.1:<that port>, where the session listens (TCP only) and which
//! it announces. librqbit fixes the announced port when the session starts, so a new port
//! restarts the session (`Engine::run`). Off through the VPN, since they'd use the real IP or
//! only reach the local network: local service discovery, uTP and UPnP.

use librqbit::dht::DhtPersistenceConfig;
use librqbit::{
    AddTorrent, AddTorrentOptions, AddTorrentResponse, ConnectionOptions, DhtSessionConfig,
    ListenerMode, ListenerOptions, ManagedTorrent, Session, SessionOptions,
    SessionPersistenceConfig,
};
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::Mutex;

/// How the session reaches the network.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Route {
    /// No VPN configured: like plain rqbit, from the real IP.
    Direct,
    /// Through the bridge's SOCKS5 proxy on 127.0.0.1:`proxy_port`, which the app must hold for
    /// as long as the session lives (see `native::refuse_connections`). `forwarded_port`: listen
    /// on 127.0.0.1:<port> and announce it.
    Vpn {
        proxy_port: u16,
        forwarded_port: Option<u16>,
    },
}

/// The torrent session: not running until started, and replaced when its route changes.
pub struct Engine {
    current: Mutex<Option<(Route, Arc<Session>)>>,
    download_dir: PathBuf,
    /// Where the torrent list is kept between sessions (None: not kept).
    saved_dir: Option<PathBuf>,
}

impl Engine {
    /// An engine with no session yet (see `run`).
    pub fn new(download_dir: PathBuf, saved_dir: Option<PathBuf>) -> Self {
        Self {
            current: Mutex::new(None),
            download_dir,
            saved_dir,
        }
    }

    /// The session, if running.
    pub async fn session(&self) -> Option<Arc<Session>> {
        Some(self.current.lock().await.as_ref()?.1.clone())
    }

    /// Run the session on `route`: starts it, or restarts it if it runs on another route. The
    /// old session is stopped first, so a direct one never runs alongside a VPN one. Torrents
    /// resume where they were (stopping doesn't save them as paused). If the forwarded port
    /// can't be bound, the session runs without a listener and the error is returned.
    pub async fn run(&self, route: Route) -> anyhow::Result<()> {
        let mut current = self.current.lock().await;
        if current
            .as_ref()
            .is_some_and(|(running, _)| *running == route)
        {
            return Ok(());
        }
        if let Some((_, old)) = current.take() {
            old.stop().await;
        }
        let open = |route| {
            Session::new_with_opts(
                self.download_dir.clone(),
                session_options(self.saved_dir.clone(), route),
            )
        };
        match (open(route).await, route) {
            (Ok(session), _) => *current = Some((route, session)),
            (
                Err(e),
                Route::Vpn {
                    proxy_port,
                    forwarded_port: Some(port),
                },
            ) => {
                let fallback = Route::Vpn {
                    proxy_port,
                    forwarded_port: None,
                };
                *current = Some((fallback, open(fallback).await?));
                return Err(e.context(format!("can't listen for peers on 127.0.0.1:{port}")));
            }
            (Err(e), _) => return Err(e),
        }
        Ok(())
    }
}

/// Add a magnet link or .torrent file.
pub async fn add(
    session: &Arc<Session>,
    add: AddTorrent<'_>,
) -> anyhow::Result<Arc<ManagedTorrent>> {
    // let add = crate::udp_trackers::strip(add)?;
    // Re-adding a torrent (after Remove, which keeps files, or a restart) finds its files
    // already there; overwrite checks their pieces and resumes instead of failing.
    let options = AddTorrentOptions {
        overwrite: true,
        ..Default::default()
    };
    match session.add_torrent(add, Some(options)).await? {
        AddTorrentResponse::Added(_, torrent) | AddTorrentResponse::AlreadyManaged(_, torrent) => {
            Ok(torrent)
        }
        AddTorrentResponse::ListOnly(_) => anyhow::bail!("torrent was only listed, not added"),
    }
}

fn session_options(saved_dir: Option<PathBuf>, route: Route) -> SessionOptions {
    let fastresume = saved_dir.is_some();
    // ---- The same on both routes ----
    let common = SessionOptions {
        // DHT routing table saved next to the torrent list; the default would be an rqbit folder
        // outside the app.
        dht: Some(DhtSessionConfig {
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
        // Not set: limits, identity, block/allow lists, storage, runtime and tracing settings.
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
        // Incoming peers, only with port forwarding: the bridge relays them to this port on
        // 127.0.0.1. Loopback only (never the real IP), TCP only (incoming UDP isn't relayed to
        // the listener), and UPnP off (it would open a port on the real router).
        listen: forwarded_port.map(|port| ListenerOptions {
            mode: ListenerMode::TcpOnly,
            listen_addr: ([127, 0, 0, 1], port).into(),
            enable_upnp_port_forwarding: false,
            // librqbit doesn't announce a loopback listener's port unless told to.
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

/// These tests use the real VPN: they need the WireGuard config, network access, and nothing
/// else using the key at the same time (not the app, not the bridge tests). They fetch Ubuntu's
/// .torrent file directly (outside the VPN); only the torrent traffic itself is under test.
///
/// One bridge (one tunnel, one handshake), session and torrent are shared by every test, started
/// once by `env()`, and each test holds `LOCK` so they run one at a time even with
/// `--test-threads`.
#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::LazyLock;
    use std::time::Duration;
    use tokio::runtime::Runtime;
    use tokio::sync::{Mutex, MutexGuard, OnceCell};

    /// The shared bridge and session run here, not on a test's runtime, which is shut down (with
    /// every task spawned on it) when that test ends.
    static RUNTIME: LazyLock<Runtime> =
        LazyLock::new(|| Runtime::new().expect("failed to build the shared test runtime"));
    static ENV: OnceCell<Env> = OnceCell::const_new();
    static LOCK: Mutex<()> = Mutex::const_new(());

    struct Env {
        _bridge: native::Bridge,
        _session: Arc<Session>,
        torrent: Arc<ManagedTorrent>,
        /// The WireGuard server, `ip:port`.
        endpoint: String,
        /// The bridge's SOCKS5 port.
        proxy_port: u16,
        /// Ubuntu's .torrent file, as downloaded.
        file: Vec<u8>,
    }

    /// The shared environment and the lock that keeps tests one at a time.
    async fn env() -> (MutexGuard<'static, ()>, &'static Env) {
        let guard = LOCK.lock().await;
        let env = ENV
            .get_or_init(|| async { RUNTIME.spawn(start()).await.expect("test setup failed") })
            .await;
        (guard, env)
    }

    /// Start a bridge on a free port, a session through it, and add Ubuntu's server ISO
    /// torrent (HTTPS tracker only).
    async fn start() -> Env {
        let config = std::env::var("WG_CONFIG_PATH")
            .unwrap_or_else(|_| "../../cachy3-CA-1208.conf".to_string());
        let socks = native::bind_socks(0).await.unwrap();
        let proxy_port = socks.local_addr().unwrap().port();
        let conf = ini::Ini::load_from_file(&config).unwrap();
        let endpoint = conf["Peer"]["Endpoint"].to_string();
        let bridge = native::Bridge::start(conf, false, socks).await.unwrap();

        let base = "https://releases.ubuntu.com/24.04/";
        let curl = |url: &str| {
            std::process::Command::new("curl")
                .args(["-sf", url])
                .output()
                .unwrap()
                .stdout
        };
        let listing = String::from_utf8(curl(base)).unwrap();
        let name = listing
            .split('"')
            .filter(|s| s.starts_with("ubuntu-") && s.ends_with("-live-server-amd64.iso.torrent"))
            .max() // newest point release
            .expect("no server ISO torrent in Ubuntu's listing");
        let file = curl(&format!("{base}{name}"));

        // DHT off: the tracker tests count on trackers being the only source of peers.
        let session = test_session("clutch-test", proxy_port, false).await;
        let torrent = add(&session, AddTorrent::from_bytes(file.clone()))
            .await
            .unwrap();
        Env {
            _bridge: bridge,
            _session: session,
            torrent,
            endpoint,
            proxy_port,
            file,
        }
    }

    impl Env {
        /// Poll the torrent's peer stats once a second until `done` or `secs` pass.
        async fn wait_for(
            &self,
            secs: u64,
            done: impl Fn(&librqbit::TorrentStats) -> bool,
        ) -> bool {
            wait_for(&self.torrent, secs, done).await
        }
    }

    async fn wait_for(
        torrent: &ManagedTorrent,
        secs: u64,
        done: impl Fn(&librqbit::TorrentStats) -> bool,
    ) -> bool {
        for _ in 0..secs {
            tokio::time::sleep(Duration::from_secs(1)).await;
            if done(&torrent.stats()) {
                return true;
            }
        }
        false
    }

    fn peers_seen(stats: &librqbit::TorrentStats) -> u32 {
        stats
            .live
            .as_ref()
            .map_or(0, |l| l.snapshot.peer_stats.seen)
    }

    /// Public UDP trackers that track any info hash. Several, in case one is down.
    const UDP_TRACKERS: [&str; 3] = [
        "udp://tracker.opentrackr.org:1337/announce",
        "udp://open.stealth.si:80/announce",
        "udp://tracker.torrent.eu.org:451/announce",
    ];

    /// `file` with its trackers replaced by `UDP_TRACKERS` (same info dict, so same info hash).
    fn udp_only(file: &[u8]) -> Vec<u8> {
        let parsed = librqbit::torrent_from_bytes(file).unwrap();
        // Bencode: keys in sorted order, "announce-list" < "info"; one tracker per tier.
        let mut out = b"d13:announce-listl".to_vec();
        for tracker in UDP_TRACKERS {
            out.extend_from_slice(format!("l{}:{}e", tracker.len(), tracker).as_bytes());
        }
        out.extend_from_slice(b"e4:info");
        out.extend_from_slice(parsed.info.raw_bytes.0);
        out.push(b'e');
        out
    }

    /// A session with the app's options (nothing saved) through `proxy_port`, downloading to a
    /// fixed temp dir that's cleared first: sessions are never stopped, so files outlive a run.
    async fn test_session(dir_name: &str, proxy_port: u16, dht: bool) -> Arc<Session> {
        let dir = std::env::temp_dir().join(dir_name);
        let _ = std::fs::remove_dir_all(&dir);
        let mut options = session_options(
            None,
            Route::Vpn {
                proxy_port,
                forwarded_port: None,
            },
        );
        if !dht {
            options.dht = None;
        }
        Session::new_with_opts(dir, options).await.unwrap()
    }

    /// A new session through `proxy_port` (DHT off) with Ubuntu's torrent, announced only to
    /// UDP trackers.
    async fn udp_only_session(
        env: &Env,
        name: &str,
        proxy_port: u16,
    ) -> (Arc<Session>, Arc<ManagedTorrent>) {
        let session = test_session(name, proxy_port, false).await;
        let options = AddTorrentOptions {
            overwrite: true,
            ..Default::default()
        };
        let added = session
            .add_torrent(AddTorrent::from_bytes(udp_only(&env.file)), Some(options))
            .await
            .unwrap();
        let torrent = added.into_handle().expect("torrent was only listed");
        (session, torrent)
    }

    /// The engine's lifecycle: nothing runs until started; switching from direct to the VPN
    /// stops the direct session first; a new forwarded port restarts the session, which then
    /// listens on 127.0.0.1:<port>, announces it, and still has its torrents, not paused; the
    /// same route again changes nothing.
    #[tokio::test(flavor = "multi_thread")]
    async fn engine_routes_and_restarts() {
        let (_guard, env) = env().await;
        let dir = std::env::temp_dir().join("clutch-test-engine");
        let _ = std::fs::remove_dir_all(&dir);
        let engine = Engine::new(dir.join("downloads"), Some(dir.join("saved")));
        assert!(engine.session().await.is_none(), "running before started");
        let vpn = |forwarded_port| Route::Vpn {
            proxy_port: env.proxy_port,
            forwarded_port,
        };

        // No torrents while direct: they'd download from the real IP.
        engine.run(Route::Direct).await.unwrap();
        let direct = engine.session().await.unwrap();
        engine.run(vpn(None)).await.unwrap();
        assert!(
            direct.cancellation_token().is_cancelled(),
            "the direct session still runs alongside the VPN one"
        );

        add(
            &engine.session().await.unwrap(),
            AddTorrent::from_bytes(env.file.clone()),
        )
        .await
        .unwrap();
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();

        engine.run(vpn(Some(port))).await.unwrap();
        let session = engine.session().await.unwrap();
        assert_eq!(session.announce_port(), Some(port));
        tokio::net::TcpStream::connect(("127.0.0.1", port))
            .await
            .expect("the restarted session isn't listening");
        let paused = session.with_torrents(|t| t.map(|(_, t)| t.is_paused()).collect::<Vec<_>>());
        assert_eq!(paused, [false], "the torrent didn't come back running");

        engine.run(vpn(Some(port))).await.unwrap();
        assert!(
            Arc::ptr_eq(&session, &engine.session().await.unwrap()),
            "restarted for the same route"
        );
        session.stop().await;

        // Starting straight on a forwarded port listens from the first session.
        let engine = Engine::new(dir.join("downloads"), Some(dir.join("saved")));
        engine.run(vpn(Some(port))).await.unwrap();
        let session = engine.session().await.unwrap();
        assert_eq!(session.announce_port(), Some(port));
        tokio::net::TcpStream::connect(("127.0.0.1", port))
            .await
            .expect("a session started with a port isn't listening");
        session.stop().await;
    }

    /// With DHT off and no HTTP trackers, peers can only come from a UDP tracker, reached
    /// through the bridge's SOCKS5 UDP ASSOCIATE.
    #[tokio::test(flavor = "multi_thread")]
    async fn udp_tracker_finds_peers_through_vpn() {
        let (_guard, env) = env().await;
        let (_session, torrent) = udp_only_session(env, "clutch-test-udp", env.proxy_port).await;
        let found = wait_for(&torrent, 60, |s| peers_seen(s) > 0).await;
        assert!(found, "no peers from any UDP tracker within 60 s");
        println!("{} peers from UDP trackers", peers_seen(&torrent.stats()));
    }

    /// The same session pointed at a port where only the kill switch listens (accepts and
    /// closes every connection, as while the VPN is off) must learn no peers: anything sent
    /// around the proxy would get some within seconds.
    #[tokio::test(flavor = "multi_thread")]
    async fn udp_tracker_fails_closed_without_vpn() {
        let (_guard, env) = env().await;
        let refuser = native::bind_socks(0).await.unwrap();
        let port = refuser.local_addr().unwrap().port();
        let _refusing = tokio::spawn(native::refuse_connections(refuser));
        let (_session, torrent) = udp_only_session(env, "clutch-test-udp-closed", port).await;
        let leaked = wait_for(&torrent, 30, |s| peers_seen(s) > 0).await;
        assert!(
            !leaked,
            "peers found with the proxy refusing: traffic went around it"
        );
    }

    /// The HTTPS tracker answers through the VPN: with DHT off, every peer the torrent knows
    /// about came from a tracker announce sent through the proxy.
    #[tokio::test(flavor = "multi_thread")]
    async fn tracker_reachable_through_vpn() {
        let (_guard, env) = env().await;
        let reached = env
            .wait_for(60, |s| {
                s.live
                    .as_ref()
                    .is_some_and(|l| l.snapshot.peer_stats.seen > 0)
            })
            .await;
        assert!(reached, "no peers from the tracker within 60 s");
    }

    /// Download until a peer sends data, then check that the process has no connected sockets
    /// to anything but localhost and the WireGuard server, and no direct peer connections.
    /// Limit: `ss` only lists connected sockets, so UDP sent from an unconnected socket (a UDP
    /// tracker announce, say) wouldn't show up here.
    #[tokio::test(flavor = "multi_thread")]
    async fn downloads_through_vpn_without_leaks() {
        let (_guard, env) = env().await;
        let downloaded = env
            .wait_for(90, |s| {
                s.progress_bytes > 0
                    && s.live
                        .as_ref()
                        .is_some_and(|l| l.snapshot.peer_stats.live_socks > 0)
            })
            .await;
        // (through the proxy, direct TCP, direct uTP)
        let peers = env.torrent.stats().live.map(|l| {
            let p = l.snapshot.peer_stats;
            (p.live_socks, p.live_tcp, p.live_utp)
        });

        let pid = format!("pid={},", std::process::id());
        let sockets = String::from_utf8(
            std::process::Command::new("ss")
                .args(["-tunpH"])
                .output()
                .unwrap()
                .stdout,
        )
        .unwrap();
        let ours: Vec<&str> = sockets.lines().filter(|l| l.contains(&pid)).collect();
        let leaks: Vec<&str> = ours
            .iter()
            .copied()
            .filter(|line| {
                let peer = line.split_whitespace().nth(5).unwrap_or("");
                !(peer.starts_with("127.0.0.1:")
                    || peer.starts_with("[::1]:")
                    || peer == env.endpoint)
            })
            .collect();

        assert!(downloaded, "no data from any peer within 90 s");
        let (socks, tcp, utp) = peers.unwrap();
        assert_eq!((tcp, utp), (0, 0), "direct peer connections");
        assert!(!ours.is_empty(), "ss shows no sockets for this process");
        assert!(
            leaks.is_empty(),
            "sockets outside the VPN:\n{}",
            leaks.join("\n")
        );
        println!(
            "{} sockets checked, {} peers through the proxy",
            ours.len(),
            socks
        );
    }

    /// Ubuntu's torrent as a magnet link with no trackers: only the DHT can find its peers.
    fn trackerless_magnet(env: &Env) -> String {
        let hash = librqbit::torrent_from_bytes(&env.file).unwrap().info_hash;
        format!("magnet:?xt=urn:btih:{}", hash.as_string())
    }

    /// The VPN's exit address, asked of Cloudflare through the bridge.
    fn vpn_exit_ip(proxy_port: u16) -> std::net::Ipv4Addr {
        let proxy = format!("socks5h://127.0.0.1:{proxy_port}");
        let out = std::process::Command::new("curl")
            .args(["-sf", "-x", &proxy, "https://cloudflare.com/cdn-cgi/trace"])
            .output()
            .unwrap();
        let trace = String::from_utf8(out.stdout).unwrap();
        let ip = trace.lines().find_map(|l| l.strip_prefix("ip="));
        ip.expect("no ip= in Cloudflare's trace").parse().unwrap()
    }

    /// A magnet link with no trackers resolves through the DHT, and the DHT nodes see the VPN's
    /// exit address (BEP 42), not the real one.
    #[tokio::test(flavor = "multi_thread")]
    async fn dht_finds_peers_through_vpn() {
        let (_guard, env) = env().await;
        let session = test_session("clutch-test-dht", env.proxy_port, true).await;
        let magnet = AddTorrent::from_url(trackerless_magnet(env));
        let added = tokio::time::timeout(Duration::from_secs(180), add(&session, magnet)).await;
        let dht = session.get_dht().expect("DHT not running");
        let nodes = dht.stats().routing_table_size;
        added
            .unwrap_or_else(|_| panic!("no metadata through the DHT within 180 s ({nodes} nodes)"))
            .unwrap();

        // Nodes report the address they see once enough of them agree.
        let mut seen_as = None;
        for _ in 0..60 {
            seen_as = dht.stats().external_ip_v4;
            if seen_as.is_some() {
                break;
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
        let seen_as = seen_as.expect("DHT nodes never reported our address within 60 s");
        assert_eq!(
            seen_as,
            vpn_exit_ip(env.proxy_port),
            "DHT nodes see a non-VPN address"
        );
        println!("DHT: {nodes} nodes, seen as {seen_as}");
    }

    /// The same with only the kill switch on the proxy port: no DHT node may ever answer.
    #[tokio::test(flavor = "multi_thread")]
    async fn dht_fails_closed_without_vpn() {
        let (_guard, env) = env().await;
        let refuser = native::bind_socks(0).await.unwrap();
        let port = refuser.local_addr().unwrap().port();
        let _refusing = tokio::spawn(native::refuse_connections(refuser));
        let session = test_session("clutch-test-dht-closed", port, true).await;
        let magnet = AddTorrent::from_url(trackerless_magnet(env));
        let added = tokio::time::timeout(Duration::from_secs(30), add(&session, magnet)).await;
        let stats = session.get_dht().expect("DHT not running").stats();
        assert!(added.is_err(), "metadata found with the proxy refusing");
        assert_eq!(
            (stats.routing_table_size, stats.external_ip_v4),
            (0, None),
            "DHT nodes answered with the proxy refusing: traffic went around it"
        );
    }
}
