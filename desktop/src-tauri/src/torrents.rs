//! The torrent engine: librqbit. In VPN mode, its traffic goes through the bridge's SOCKS5 proxy,
//! and it only runs while the VPN is connected; with VPN mode off, it runs like plain rqbit, from
//! the real IP (`Route`).
//!
//! Through the VPN, peer connections and HTTP(S) trackers go through the proxy over TCP; UDP
//! trackers and the DHT go through it with SOCKS5 UDP ASSOCIATE. That needs the librqbit fork in
//! `vendor/rqbit` (PR #747): librqbit from crates.io would send UDP trackers and the DHT from the
//! real IP. The `udp_tracker_*` and `dht_*` tests fail if anything goes around the proxy.
//!
//! Incoming peers through the VPN: with port forwarding, the session listens on a free port on
//! 127.0.0.1 (TCP only) and announces Proton's public port; the bridge relays incoming
//! connections to the listening port while `Engine::listening` holds it, and nowhere otherwise.
//! librqbit fixes the announced port when the session starts, so a new port restarts the
//! session (`Engine::run`). Off through the VPN, since they'd use the real IP or
//! only reach the local network: local service discovery, uTP and UPnP.

use anyhow::Context;
use librqbit::dht::DhtPersistenceConfig;
use librqbit::limits::LimitsConfig;
use librqbit::{
    AddTorrent, AddTorrentOptions, AddTorrentResponse, ConnectionOptions, DhtSessionConfig,
    ListenerMode, ListenerOptions, ManagedTorrent, Session, SessionOptions,
    SessionPersistenceConfig,
};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::num::NonZeroU32;
use std::ops::RangeInclusive;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::Mutex;

/// How the session reaches the network.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Route {
    /// VPN mode off: like plain rqbit, from the real IP.
    Direct,
    /// Through the bridge's SOCKS5 proxy on 127.0.0.1:`proxy_port`, which the app must hold for
    /// as long as the session lives (see `native::refuse_connections`). `forwarded_port`: the
    /// public port to announce; the session then listens on a free port on 127.0.0.1.
    Vpn {
        proxy_port: u16,
        forwarded_port: Option<u16>,
    },
}

/// The Torrents tab's settings, saved in settings.json.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TorrentSettings {
    /// For new torrents; `None`: the engine's default.
    pub download_folder: Option<PathBuf>,
    pub start_when_added: bool,
    /// Speed limits of all torrents together, in KB/s (1024 bytes); `None`: unlimited.
    download_limit: Option<u32>,
    upload_limit: Option<u32>,
    /// Per torrent.
    max_peers: usize,
    use_dht: bool,
    /// Stop seeding at uploaded ÷ size; `None`: never (see `uploads::RatioLimit`).
    ratio_limit: Option<f64>,
    /// Offered when adding a torrent, each a folder in the download folder (F15).
    pub categories: Vec<String>,
    /// Chosen when the Add dialog opens; one of `categories`, `None`: no category.
    pub default_category: Option<String>,
    /// The Add dialog picks a category from the torrent's name and files (in the frontend).
    smart_sorting: bool,
}

/// KB/s. librqbit fails on a limit below one 16 KB block; the top keeps bytes/s within a u32.
const SPEED_LIMITS: RangeInclusive<u32> = 64..=4_000_000;
const MAX_PEERS: RangeInclusive<usize> = 1..=1000;
const RATIO_LIMITS: RangeInclusive<f64> = 0.1..=100.0;

impl Default for TorrentSettings {
    fn default() -> Self {
        Self {
            download_folder: None,
            start_when_added: true,
            download_limit: None,
            upload_limit: None,
            max_peers: 128, // librqbit's default
            use_dht: true,
            ratio_limit: None,
            categories: ["Movies", "Shows", "Music", "Games", "Misc"]
                .map(String::from)
                .to_vec(),
            default_category: None,
            smart_sorting: true,
        }
    }
}

impl TorrentSettings {
    /// Why these can't be used, if so.
    pub fn check(&self) -> Result<(), String> {
        if self
            .download_folder
            .as_ref()
            .is_some_and(|f| !f.is_absolute())
        {
            return Err("the download folder must be a full path".into());
        }
        let limits = [self.download_limit, self.upload_limit];
        if limits.iter().flatten().any(|l| !SPEED_LIMITS.contains(l)) {
            let (min, max) = SPEED_LIMITS.into_inner();
            return Err(format!("use a speed limit from {min} to {max} KB/s"));
        }
        for (i, name) in self.categories.iter().enumerate() {
            if check_folder_name(name).map_err(|e| e.to_string())? != name {
                return Err(format!("{name:?} has spaces at the start or end"));
            }
            // Case too: on macOS and Windows "Movies" and "movies" are the same folder.
            if self.categories[..i]
                .iter()
                .any(|c| c.eq_ignore_ascii_case(name))
            {
                return Err(format!("there is already a category {name:?}"));
            }
        }
        if let Some(name) = &self.default_category {
            if !self.categories.contains(name) {
                return Err(format!("the default category {name:?} isn't a category"));
            }
        }
        if !MAX_PEERS.contains(&self.max_peers) {
            let (min, max) = MAX_PEERS.into_inner();
            return Err(format!("use {min} to {max} peers per torrent"));
        }
        if self.ratio_limit.is_some_and(|r| !RATIO_LIMITS.contains(&r)) {
            let (min, max) = RATIO_LIMITS.into_inner();
            return Err(format!("use a ratio from {min} to {max}"));
        }
        Ok(())
    }

    /// For librqbit. Clamped, as is `peer_limit`: settings.json may have been edited by hand.
    fn limits(&self) -> LimitsConfig {
        let bps = |limit: Option<u32>| {
            let kb = limit?.clamp(*SPEED_LIMITS.start(), *SPEED_LIMITS.end());
            NonZeroU32::new(kb * 1024)
        };
        LimitsConfig {
            download_bps: bps(self.download_limit),
            upload_bps: bps(self.upload_limit),
        }
    }

    fn peer_limit(&self) -> usize {
        self.max_peers.clamp(*MAX_PEERS.start(), *MAX_PEERS.end())
    }
}

/// The torrent session: not running until started, and replaced when its route changes.
pub struct Engine {
    /// No session: starting it failed, and the next `run` or change of settings tries again.
    current: Mutex<Option<(Route, Option<Arc<Session>>)>>,
    /// Unless the settings name another folder.
    download_dir: PathBuf,
    /// Where the torrent list is kept between sessions (None: not kept).
    saved_dir: Option<PathBuf>,
    /// Also for the next session. Only changed while `current` is locked.
    settings: std::sync::Mutex<TorrentSettings>,
    /// The port on 127.0.0.1 a VPN session listens on for forwarded peers, while it runs.
    listening: tokio::sync::watch::Sender<Option<u16>>,
}

impl Engine {
    /// An engine with no session yet (see `run`).
    pub fn new(
        download_dir: PathBuf,
        saved_dir: Option<PathBuf>,
        settings: TorrentSettings,
    ) -> Self {
        Self {
            current: Mutex::new(None),
            download_dir,
            saved_dir,
            settings: std::sync::Mutex::new(settings),
            listening: tokio::sync::watch::Sender::new(None),
        }
    }

    /// Where the bridge may relay forwarded peers (`native::Bridge::start`'s `forward_to`).
    pub fn listening(&self) -> tokio::sync::watch::Receiver<Option<u16>> {
        self.listening.subscribe()
    }

    /// Use `new` settings, now and for later sessions. Speed limits change in the running
    /// session; librqbit fixes the rest when a session starts, so those restart it, on the same
    /// route. Never starts an engine that was stopped or not run yet, only one that failed to.
    pub async fn set_settings(&self, new: TorrentSettings) -> anyhow::Result<()> {
        let mut current = self.current.lock().await;
        let old = std::mem::replace(&mut *self.settings.lock().unwrap(), new.clone());
        let Some((route, session)) = current.as_ref() else {
            return Ok(());
        };
        // The folder too: librqbit puts a torrent with several files in a subfolder of the session's
        // folder, but not of one given per torrent.
        let fixed = |s: &TorrentSettings| (s.peer_limit(), s.use_dht, s.download_folder.clone());
        let session = match session {
            Some(session) if fixed(&old) == fixed(&new) => session,
            _ => {
                let route = *route;
                return self.restart(&mut current, route).await;
            }
        };
        let limits = new.limits();
        session.ratelimits.set_download_bps(limits.download_bps);
        session.ratelimits.set_upload_bps(limits.upload_bps);
        Ok(())
    }

    /// Stop the session, if running: no torrent traffic until the next `run`.
    pub async fn stop(&self) {
        let mut current = self.current.lock().await;
        self.listening.send_replace(None);
        if let Some((_, Some(session))) = current.take() {
            session.stop().await;
        }
    }

    /// Clamped, like the other limits.
    pub fn ratio_limit(&self) -> Option<f64> {
        let limit = self.settings.lock().unwrap().ratio_limit?;
        Some(limit.clamp(*RATIO_LIMITS.start(), *RATIO_LIMITS.end()))
    }

    pub fn uses_dht(&self) -> bool {
        self.settings.lock().unwrap().use_dht
    }

    /// The session, if running.
    pub async fn session(&self) -> Option<Arc<Session>> {
        self.current.lock().await.as_ref()?.1.clone()
    }

    /// Run the session on `route`: starts it, or restarts it if it runs on another route. The
    /// old session is stopped first, so a direct one never runs alongside a VPN one. Torrents
    /// resume where they were (stopping doesn't save them as paused).
    pub async fn run(&self, route: Route) -> anyhow::Result<()> {
        let mut current = self.current.lock().await;
        if current
            .as_ref()
            .is_some_and(|(running, session)| *running == route && session.is_some())
        {
            return Ok(());
        }
        self.restart(&mut current, route).await
    }

    /// Stop the session, if running, and start one on `route` (see `run`).
    async fn restart(
        &self,
        current: &mut Option<(Route, Option<Arc<Session>>)>,
        route: Route,
    ) -> anyhow::Result<()> {
        self.listening.send_replace(None);
        if let Some((_, Some(old))) = current.replace((route, None)) {
            old.stop().await;
        }
        let settings = self.settings.lock().unwrap().clone();
        let open = |route| {
            Session::new_with_opts(
                settings
                    .download_folder
                    .clone()
                    .unwrap_or_else(|| self.download_dir.clone()),
                session_options(self.saved_dir.clone(), route, &settings),
            )
        };
        let session = open(route).await?;
        if let Route::Vpn {
            forwarded_port: Some(_),
            ..
        } = route
        {
            self.listening
                .send_replace(session.listen_addr().map(|a| a.port()));
        }
        *current = Some((route, Some(session)));
        Ok(())
    }
}

/// Add a magnet link or .torrent file, paused unless `start`, into the session's folder (see
/// `add_to`).
#[cfg(test)]
pub async fn add(
    session: &Arc<Session>,
    add: AddTorrent<'_>,
    start: bool,
) -> anyhow::Result<Arc<ManagedTorrent>> {
    add_to(session, add, start, None, None).await
}

/// Add a magnet link or .torrent file, paused unless `start`, into `<session folder>/<category>`
/// or `<category>/<subcategory>` (F15); without a category, into the session's folder. With a
/// subcategory a multi-file torrent's files go straight into it; with only a category (and
/// without one) they get a folder named after the torrent, so nothing spills loose. Fails if
/// the session is stopped meanwhile (a magnet link can wait long for its metadata): the torrent
/// would go to a session that's gone, which would also overwrite the list the next session saves.
/// What a torrent holds, before it's added: its name, and each file's path in it and size.
/// For a magnet link this fetches the metadata from peers, so it can take a while.
pub async fn preview(
    session: &Arc<Session>,
    add: AddTorrent<'_>,
) -> anyhow::Result<(String, Vec<(String, u64)>)> {
    let listing = AddTorrentOptions {
        list_only: true,
        ..Default::default()
    };
    let response = session
        .cancellation_token()
        .run_until_cancelled(session.add_torrent(add, Some(listing)))
        .await
        .context("the torrent engine stopped")??;
    let AddTorrentResponse::ListOnly(listed) = response else {
        anyhow::bail!("torrent was added, not listed");
    };
    let files = listed
        .info
        .iter_file_details()
        .filter(|f| !f.attrs().padding)
        .map(|f| {
            (
                f.filename.to_pathbuf().to_string_lossy().into_owned(),
                f.len,
            )
        })
        .collect();
    let name = listed.info.name().unwrap_or_default().into_owned();
    Ok((name, files))
}

pub async fn add_to(
    session: &Arc<Session>,
    mut add: AddTorrent<'_>,
    start: bool,
    category: Option<&str>,
    subcategory: Option<&str>,
) -> anyhow::Result<Arc<ManagedTorrent>> {
    let run = |add, options| async move {
        session
            .cancellation_token()
            .run_until_cancelled(session.add_torrent(add, Some(options)))
            .await
            .context("the torrent engine stopped")?
    };
    // Re-adding a torrent (after Remove, which keeps files, or a restart) finds its files
    // already there; overwrite checks their pieces and resumes instead of failing.
    let mut options = AddTorrentOptions {
        overwrite: true,
        paused: !start,
        ..Default::default()
    };
    if let Some(category) = category {
        let category = check_folder_name(category)?;
        options.sub_folder = Some(match subcategory {
            Some(sub) => format!("{category}/{}", check_folder_name(sub)?),
            None => {
                // The folder librqbit would give it without one: only multi-file torrents have
                // their own, named after the torrent (librqbit checks the name for traversal).
                // For a magnet link this fetches the metadata; the bytes, which keep its
                // trackers, and the peers found are then added without fetching it again.
                let listing = AddTorrentOptions {
                    list_only: true,
                    ..Default::default()
                };
                let listed = match run(add, listing).await? {
                    AddTorrentResponse::ListOnly(listed) => listed,
                    AddTorrentResponse::Added(_, t) | AddTorrentResponse::AlreadyManaged(_, t) => {
                        return Ok(t); // already in the list, wherever it is
                    }
                };
                let own = (listed.info.iter_file_details().count() > 1)
                    .then(|| listed.output_folder.file_name())
                    .flatten();
                add = AddTorrent::from_bytes(listed.torrent_bytes);
                options.initial_peers = Some(listed.seen_peers);
                options.only_files = listed.only_files;
                match own {
                    Some(own) => format!("{category}/{}", own.to_string_lossy()),
                    None => category.to_string(),
                }
            }
        });
    }
    match run(add, options).await? {
        AddTorrentResponse::Added(_, torrent) | AddTorrentResponse::AlreadyManaged(_, torrent) => {
            Ok(torrent)
        }
        AddTorrentResponse::ListOnly(_) => anyhow::bail!("torrent was only listed, not added"),
    }
}

/// A category or subcategory name (F15), trimmed, or why it can't be one: names become folders,
/// so nothing that could leave the downloads folder or that Windows refuses.
pub fn check_folder_name(name: &str) -> anyhow::Result<&str> {
    let name = name.trim();
    if name.is_empty() {
        anyhow::bail!("a category name can't be empty");
    }
    if name.chars().count() > 100 {
        anyhow::bail!("{name:?} is longer than 100 characters");
    }
    if let Some(c) = name
        .chars()
        .find(|c| c.is_control() || r#"/\:*?"<>|"#.contains(*c))
    {
        anyhow::bail!("{name:?} can't contain {c:?}");
    }
    if name.starts_with('.') || name.ends_with('.') {
        anyhow::bail!("{name:?} can't start or end with a dot");
    }
    Ok(name)
}

fn session_options(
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
        let torrent = b"d4:infod6:lengthi5e4:name5:a.txt12:piece lengthi16384e6:pieces20:aaaaaaaaaaaaaaaaaaaaee";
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
        let added =
            tokio::time::timeout(Duration::from_secs(180), add(&session, magnet, true)).await;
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
        let added =
            tokio::time::timeout(Duration::from_secs(30), add(&session, magnet, true)).await;
        let stats = session.get_dht().expect("DHT not running").stats();
        assert!(added.is_err(), "metadata found with the proxy refusing");
        assert_eq!(
            (stats.routing_table_size, stats.external_ip_v4),
            (0, None),
            "DHT nodes answered with the proxy refusing: traffic went around it"
        );
    }
}
