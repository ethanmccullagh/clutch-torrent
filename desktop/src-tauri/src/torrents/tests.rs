use super::*;
use librqbit::limits::LimitsConfig;
use librqbit::{AddTorrent, AddTorrentOptions, ManagedTorrent};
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
    let config =
        std::env::var("WG_CONFIG_PATH").unwrap_or_else(|_| "../../cachy3-CA-1208.conf".to_string());
    let socks = native::bind_socks(0).await.unwrap();
    let proxy_port = socks.local_addr().unwrap().port();
    let conf = ini::Ini::load_from_file(&config).unwrap();
    let endpoint = conf["Peer"]["Endpoint"].to_string();
    let bridge = native::Bridge::start(conf, None, socks).await.unwrap();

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
    let torrent = add(&session, AddTorrent::from_bytes(file.clone()), true)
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
    async fn wait_for(&self, secs: u64, done: impl Fn(&librqbit::TorrentStats) -> bool) -> bool {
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
    let options = session_options(
        None,
        Route::Vpn {
            proxy_port,
            forwarded_port: None,
        },
        &TorrentSettings {
            use_dht: dht,
            ..Default::default()
        },
    );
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
/// announces it, listens on a port of its own (even with the forwarded one taken by another
/// program: B1) that it tells the bridge, and still has its torrents, not paused; the same
/// route again changes nothing; stopping tells the bridge nothing listens.
#[tokio::test(flavor = "multi_thread")]
async fn engine_routes_and_restarts() {
    let (_guard, env) = env().await;
    let dir = std::env::temp_dir().join("clutch-test-engine");
    let _ = std::fs::remove_dir_all(&dir);
    let engine = Engine::new(
        dir.join("downloads"),
        Some(dir.join("saved")),
        TorrentSettings::default(),
    );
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
        true,
    )
    .await
    .unwrap();
    // Another program holds the public port on 127.0.0.1.
    let other = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = other.local_addr().unwrap().port();
    let listening = engine.listening();
    assert_eq!(
        *listening.borrow(),
        None,
        "listening without a forwarded port"
    );

    engine.run(vpn(Some(port))).await.unwrap();
    let session = engine.session().await.unwrap();
    assert_eq!(session.announce_port(), Some(port));
    let own = session.listen_addr().expect("no listener").port();
    assert_ne!(own, port);
    assert_eq!(
        *listening.borrow(),
        Some(own),
        "the bridge isn't told the session's port"
    );
    tokio::net::TcpStream::connect(("127.0.0.1", own))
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
    let engine = Engine::new(
        dir.join("downloads"),
        Some(dir.join("saved")),
        TorrentSettings::default(),
    );
    engine.run(vpn(Some(port))).await.unwrap();
    let session = engine.session().await.unwrap();
    assert_eq!(session.announce_port(), Some(port));
    let own = *engine.listening().borrow();
    tokio::net::TcpStream::connect(("127.0.0.1", own.expect("not listening")))
        .await
        .expect("a session started with a port isn't listening");
    engine.stop().await;
    assert_eq!(*engine.listening().borrow(), None, "listening after stop");
}

/// F15: names that would leave the download folder, or that Windows refuses, aren't
/// categories; duplicate categories (in any case) aren't saved.
#[test]
fn category_names_are_checked() {
    assert_eq!(check_folder_name("  Dune (2021) ").unwrap(), "Dune (2021)");
    assert_eq!(check_folder_name("Café — 4K").unwrap(), "Café — 4K");
    for bad in [
        "",
        "  ",
        ".",
        "..",
        "../x",
        "a/b",
        r"a\b",
        "a:b",
        "x?",
        ".hidden",
        "end.",
        "tab\there",
    ] {
        assert!(check_folder_name(bad).is_err(), "{bad:?} accepted");
    }
    assert!(check_folder_name(&"x".repeat(101)).is_err());
    let with = |categories: &[&str]| TorrentSettings {
        categories: categories.iter().map(|c| c.to_string()).collect(),
        ..Default::default()
    };
    assert!(TorrentSettings::default().check().is_ok());
    assert!(with(&["Movies", "TV Shows"]).check().is_ok());
    assert!(with(&["Movies", "movies"]).check().is_err());
    assert!(with(&[" Movies"]).check().is_err());
    assert!(with(&["a/b"]).check().is_err());
    let default = |name: &str| TorrentSettings {
        default_category: Some(name.into()),
        ..with(&["Movies"])
    };
    assert!(default("Movies").check().is_ok());
    assert!(default("TV Shows").check().is_err());
}

/// F15: where `add_to` puts files. One file: straight into the category or subcategory.
/// Several files: straight into a subcategory, but into a folder named after the torrent
/// with only a category. Needs no tunnel: the proxy port refuses everything.
#[tokio::test(flavor = "multi_thread")]
async fn categories_choose_the_folder() {
    let refuser = native::bind_socks(0).await.unwrap();
    let proxy_port = refuser.local_addr().unwrap().port();
    let _refusing = tokio::spawn(native::refuse_connections(refuser));
    let dir = std::env::temp_dir().join("clutch-test-categories");
    let _ = std::fs::remove_dir_all(&dir);
    let engine = Engine::new(dir.clone(), None, TorrentSettings::default());
    let route = Route::Vpn {
        proxy_port,
        forwarded_port: None,
    };
    engine.run(route).await.unwrap();
    let session = engine.session().await.unwrap();
    // Different piece hashes, so different torrents.
    let one = |hash: &str| {
        format!("d4:infod6:lengthi5e4:name5:a.txt12:piece lengthi16384e6:pieces20:{hash}ee")
    };
    let two = |hash: &str| {
        format!("d4:infod5:filesld6:lengthi5e4:pathl5:a.txteed6:lengthi5e4:pathl5:b.txteee4:name4:pair12:piece lengthi16384e6:pieces20:{hash}ee")
    };
    let cases = [
        (
            one("a".repeat(20).as_str()),
            Some("Movies"),
            Some("Dune"),
            "Movies/Dune",
        ),
        (one("b".repeat(20).as_str()), Some("Movies"), None, "Movies"),
        (
            two("c".repeat(20).as_str()),
            Some("TV Shows"),
            Some("Show"),
            "TV Shows/Show",
        ),
        (
            two("d".repeat(20).as_str()),
            Some("TV Shows"),
            None,
            "TV Shows/pair",
        ),
        (two("e".repeat(20).as_str()), None, None, "pair"),
    ];
    for (torrent, category, subcategory, folder) in cases {
        let added = add_to(
            &session,
            AddTorrent::from_bytes(torrent.into_bytes()),
            false,
            category,
            subcategory,
        )
        .await
        .unwrap();
        assert_eq!(
            added.output_folder(),
            dir.join(folder),
            "{category:?} {subcategory:?}"
        );
    }
    assert!(add_to(
        &session,
        AddTorrent::from_bytes(one(&"f".repeat(20)).into_bytes()),
        false,
        Some("Movies"),
        Some("../x")
    )
    .await
    .is_err());
    // The preview lists a torrent's files without adding it.
    let fresh = AddTorrent::from_bytes(two(&"g".repeat(20)).into_bytes());
    let (name, files) = preview(&session, fresh).await.unwrap();
    assert_eq!(name, "pair");
    let expected = [("a.txt", 5), ("b.txt", 5)].map(|(n, l)| (n.to_string(), l));
    assert_eq!(files, expected);
    engine.stop().await;
}

/// An engine that failed to start tries again when a setting changes.
#[tokio::test(flavor = "multi_thread")]
async fn settings_restart_a_failed_engine() {
    let dir = std::env::temp_dir().join("clutch-test-failed");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let saved = dir.join("saved");
    std::fs::write(&saved, "").unwrap(); // a file where the folder should be
    let mut settings = TorrentSettings::default();
    let engine = Engine::new(dir.join("downloads"), Some(saved.clone()), settings.clone());
    // Nothing listens on port 9, and there are no torrents.
    let route = Route::Vpn {
        proxy_port: 9,
        forwarded_port: None,
    };
    assert!(engine.run(route).await.is_err());
    assert!(engine.session().await.is_none());

    settings.upload_limit = Some(100);
    assert!(engine.set_settings(settings.clone()).await.is_err());
    std::fs::remove_file(&saved).unwrap();
    engine.set_settings(settings).await.unwrap();
    assert!(engine.session().await.is_some());
    engine.stop().await;
}

/// Speed limits change the running session; the peer limit and DHT restart it on the same
/// route, with its torrents. Needs no tunnel: the proxy port refuses everything.
#[tokio::test(flavor = "multi_thread")]
async fn settings_apply_to_the_engine() {
    let refuser = native::bind_socks(0).await.unwrap();
    let proxy_port = refuser.local_addr().unwrap().port();
    let _refusing = tokio::spawn(native::refuse_connections(refuser));
    let dir = std::env::temp_dir().join("clutch-test-settings");
    let _ = std::fs::remove_dir_all(&dir);
    let mut settings = TorrentSettings {
        download_limit: Some(100),
        ..Default::default()
    };
    let engine = Engine::new(
        dir.join("downloads"),
        Some(dir.join("saved")),
        settings.clone(),
    );
    engine.set_settings(settings.clone()).await.unwrap();
    assert!(engine.session().await.is_none(), "settings started it");

    let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = free.local_addr().unwrap().port();
    drop(free);
    let route = Route::Vpn {
        proxy_port,
        forwarded_port: Some(port),
    };
    engine.run(route).await.unwrap();
    let first = engine.session().await.unwrap();
    assert_eq!(first.ratelimits.get_config(), settings.limits());
    assert!(first.get_dht().is_some());
    let torrent =
        b"d4:infod6:lengthi5e4:name5:a.txt12:piece lengthi16384e6:pieces20:aaaaaaaaaaaaaaaaaaaaee";
    add(&first, AddTorrent::from_bytes(torrent.as_slice()), true)
        .await
        .unwrap();

    settings.download_limit = None;
    settings.upload_limit = Some(200);
    engine.set_settings(settings.clone()).await.unwrap();
    assert!(Arc::ptr_eq(&first, &engine.session().await.unwrap()));
    assert_eq!(first.ratelimits.get_config(), settings.limits());

    settings.use_dht = false;
    engine.set_settings(settings.clone()).await.unwrap();
    assert!(first.cancellation_token().is_cancelled(), "still running");
    let second = engine.session().await.unwrap();
    assert!(second.get_dht().is_none());
    assert_eq!(second.ratelimits.get_config(), settings.limits());
    assert_eq!(second.announce_port(), Some(port), "changed route");
    let paused = second.with_torrents(|t| t.map(|(_, t)| t.is_paused()).collect::<Vec<_>>());
    assert_eq!(paused, [false], "the torrent didn't come back running");

    settings.max_peers = 5;
    engine.set_settings(settings.clone()).await.unwrap();
    let third = engine.session().await.unwrap();
    assert!(!Arc::ptr_eq(&second, &third), "didn't restart");
    assert_eq!(session_options(None, route, &settings).peer_limit, Some(5));

    // A new folder: new torrents go there (several files in a subfolder, paused if asked);
    // the old torrent stays.
    settings.download_folder = Some(dir.join("elsewhere"));
    engine.set_settings(settings).await.unwrap();
    let fourth = engine.session().await.unwrap();
    let two_files = b"d4:infod5:filesld6:lengthi5e4:pathl5:a.txteed6:lengthi5e4:pathl5:b.txteee4:name4:pair12:piece lengthi16384e6:pieces20:aaaaaaaaaaaaaaaaaaaaee";
    let pair = add(&fourth, AddTorrent::from_bytes(two_files.as_slice()), false)
        .await
        .unwrap();
    pair.wait_until_initialized().await.unwrap();
    assert!(pair.is_paused());
    assert_eq!(pair.output_folder(), dir.join("elsewhere/pair"));
    let folders = fourth.with_torrents(|t| {
        t.map(|(_, t)| t.output_folder().to_owned())
            .collect::<Vec<_>>()
    });
    assert!(folders.contains(&dir.join("downloads")), "{folders:?}");

    // A magnet link still waiting for its metadata ends with its session.
    let session = fourth.clone();
    let adding = tokio::spawn(async move {
        // With a tracker to wait for, as DHT is off: without either it fails at once.
        let hash = "a".repeat(40);
        let magnet = format!("magnet:?xt=urn:btih:{hash}&tr=http://127.0.0.1:9/announce");
        add(&session, AddTorrent::from_url(magnet), true).await
    });
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(!adding.is_finished());

    engine.stop().await;
    assert!(adding.await.unwrap().is_err());
    assert!(fourth.cancellation_token().is_cancelled());
    assert!(engine.session().await.is_none());
}

#[test]
fn settings_limits() {
    let settings = |download_limit, max_peers| TorrentSettings {
        download_limit,
        max_peers,
        ..Default::default()
    };
    assert!(settings(None, 128).check().is_ok());
    assert_eq!(settings(None, 128).limits(), LimitsConfig::default()); // unlimited
    assert!(settings(Some(64), 1).check().is_ok());
    assert!(settings(Some(63), 1).check().is_err());
    assert!(settings(None, 0).check().is_err());
    let ratio = |ratio| TorrentSettings {
        ratio_limit: Some(ratio),
        ..Default::default()
    };
    assert!(ratio(2.0).check().is_ok());
    assert!(ratio(0.0).check().is_err());
    assert!(ratio(f64::NAN).check().is_err());
    let folder = TorrentSettings {
        download_folder: Some("relative".into()),
        ..Default::default()
    };
    assert!(folder.check().is_err());
    // Edited by hand: clamped, not passed on.
    let bps = |s: TorrentSettings| s.limits().download_bps.unwrap().get();
    assert_eq!(bps(settings(Some(1), 128)), 64 * 1024);
    assert_eq!(bps(settings(Some(u32::MAX), 128)), 4_000_000 * 1024);
    assert_eq!(settings(None, 0).peer_limit(), 1);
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
            !(peer.starts_with("127.0.0.1:") || peer.starts_with("[::1]:") || peer == env.endpoint)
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
    let added = tokio::time::timeout(Duration::from_secs(180), add(&session, magnet, true)).await;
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
    let added = tokio::time::timeout(Duration::from_secs(30), add(&session, magnet, true)).await;
    let stats = session.get_dht().expect("DHT not running").stats();
    assert!(added.is_err(), "metadata found with the proxy refusing");
    assert_eq!(
        (stats.routing_table_size, stats.external_ip_v4),
        (0, None),
        "DHT nodes answered with the proxy refusing: traffic went around it"
    );
}
