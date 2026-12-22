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

mod add;
pub mod commands;
mod session;
mod settings;

#[cfg(test)]
pub use add::add;
pub use add::{add_to, check_folder_name, preview};
pub use settings::TorrentSettings;

use librqbit::Session;
use session::session_options;
use settings::RATIO_LIMITS;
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

/// These tests use the real VPN: they need the WireGuard config, network access, and nothing
/// else using the key at the same time (not the app, not the bridge tests). They fetch Ubuntu's
/// .torrent file directly (outside the VPN); only the torrent traffic itself is under test.
///
/// One bridge (one tunnel, one handshake), session and torrent are shared by every test, started
/// once by `env()`, and each test holds `LOCK` so they run one at a time even with
/// `--test-threads`.
#[cfg(test)]
mod tests;
