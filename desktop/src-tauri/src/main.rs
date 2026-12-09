// No extra console window on Windows release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod torrents;
mod udp_trackers;

use native::{bind_socks, refuse_connections, Bridge, DEFAULT_SOCKS_PORT};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::Arc;
use tauri::async_runtime::{JoinHandle, Mutex};
use tauri::{Manager, State};
use tokio::net::TcpListener;

/// Saved in `<app config dir>/settings.json`. The proxy port is read once at startup.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Settings {
    /// The bridge's SOCKS5 port on 127.0.0.1.
    proxy_port: u16,
    /// WireGuard config and port forwarding choice from the last successful connect.
    config_path: String,
    port_forwarding: bool,
    /// The last port the VPN server forwarded; the torrent engine starts on it.
    forwarded_port: Option<u16>,
    /// "light" or "dark". Given to the page before it loads (see `main`), so there's no flash.
    theme: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            proxy_port: DEFAULT_SOCKS_PORT,
            config_path: String::new(),
            port_forwarding: true,
            forwarded_port: None,
            theme: "dark".into(),
        }
    }
}

impl Settings {
    fn load(path: &PathBuf) -> Self {
        let Ok(text) = std::fs::read_to_string(path) else {
            return Self::default(); // first run
        };
        serde_json::from_str(&text).unwrap_or_else(|e| {
            eprintln!("ignoring unreadable {}: {e}", path.display());
            Self::default()
        })
    }

    fn save(&self, path: &PathBuf) -> Result<(), String> {
        let text = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("couldn't save settings: {e}"))?;
        }
        std::fs::write(path, text).map_err(|e| format!("couldn't save settings: {e}"))
    }
}

struct AppState {
    settings_path: PathBuf,
    /// The SOCKS5 listener, bound at startup and held until the app exits, or why it couldn't be
    /// bound. While the bridge is stopped, `refuse_connections` keeps the port taken, so no other
    /// program can receive traffic meant for the proxy.
    socks: Result<Arc<TcpListener>, String>,
    /// In an Arc so startup can lock it before any command runs (see `main`).
    bridge: Arc<Mutex<BridgeSlot>>,
}

/// Exactly one of these accepts on the SOCKS5 listener at a time.
#[derive(Default)]
struct BridgeSlot {
    running: Option<Bridge>,
    refuser: Option<JoinHandle<()>>,
    /// Why connecting at startup failed; cleared by the next successful connect.
    auto_connect_error: Option<String>,
}

impl BridgeSlot {
    fn refuse(&mut self, socks: &Arc<TcpListener>) {
        self.refuser = Some(tauri::async_runtime::spawn(refuse_connections(
            socks.clone(),
        )));
    }
}

/// What the frontend shows; sent back by every bridge command.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Status {
    running: bool,
    /// The held proxy address, or `None` if the port couldn't be bound (see `proxy_error`).
    socks_addr: Option<String>,
    proxy_error: Option<String>,
    auto_connect_error: Option<String>,
    /// Public address and ports to announce, when port forwarding is on and granted.
    public_ip: Option<String>,
    /// Why there is no port yet (forwarding keeps retrying).
    forwarding_error: Option<String>,
    public_tcp_port: Option<u16>,
    public_udp_port: Option<u16>,
}

fn socks_port(state: &AppState) -> Option<u16> {
    let listener = state.socks.as_ref().ok()?;
    Some(listener.local_addr().ok()?.port())
}

fn status(state: &AppState, slot: &BridgeSlot) -> Status {
    let forwarding = slot
        .running
        .as_ref()
        .and_then(|b| Some(b.mapping.as_ref()?.borrow().clone()));
    let mapping = forwarding.as_ref().and_then(|f| f.as_ref().ok());
    Status {
        running: slot.running.is_some(),
        socks_addr: socks_port(state).map(|port| format!("127.0.0.1:{port}")),
        proxy_error: state.socks.as_ref().err().cloned(),
        auto_connect_error: slot.auto_connect_error.clone(),
        public_ip: mapping.map(|m| m.public_ip.to_string()),
        forwarding_error: forwarding.as_ref().and_then(|f| f.as_ref().err().cloned()),
        public_tcp_port: mapping.map(|m| m.tcp_port),
        public_udp_port: mapping.map(|m| m.udp_port),
    }
}

/// Start the bridge if it isn't running, and remember the config and port forwarding choice once
/// it is.
async fn connect(
    app: &tauri::AppHandle,
    slot: &mut BridgeSlot,
    config_path: String,
    port_forwarding: bool,
) -> Result<(), String> {
    let state = app.state::<AppState>();
    let socks = state.socks.clone()?;
    if slot.running.is_some() {
        return Ok(());
    }
    if let Some(refuser) = slot.refuser.take() {
        refuser.abort(); // the bridge's SOCKS5 server takes over the listener
    }
    // A malformed config panics in setup.rs; in its own task that becomes an error, not a crash.
    let listener = socks.clone();
    let path = config_path.clone();
    let started = tauri::async_runtime::spawn(async move {
        Bridge::start(&path, port_forwarding, listener).await
    })
    .await
    .map_err(|_| "invalid WireGuard config (setup panicked, see the log)".to_string())
    .and_then(|r| r.map_err(|e| format!("{e:#}")));
    match started {
        Ok(bridge) => {
            let mapping = bridge.mapping.clone();
            slot.running = Some(bridge);
            slot.auto_connect_error = None;
            let mut settings = Settings::load(&state.settings_path);
            settings.config_path = config_path;
            settings.port_forwarding = port_forwarding;
            if let Err(e) = settings.save(&state.settings_path) {
                eprintln!("{e}"); // connected anyway; only the remembered values are lost
            }
            // The torrent engine starts now, or switches from direct to the VPN. Before the
            // task below, which may restart it on a newer forwarded port.
            let forwarded_port = settings.forwarded_port.filter(|_| port_forwarding);
            let route = torrents::Route::Vpn {
                proxy_port: socks.local_addr().map_err(|e| e.to_string())?.port(),
                forwarded_port,
            };
            if let Err(e) = app.state::<torrents::Engine>().run(route).await {
                eprintln!("torrent engine: {e:#}");
            }
            // After the save above: this task saves settings too.
            if let Some(mapping) = mapping {
                tauri::async_runtime::spawn(follow_forwarded_port(app.clone(), mapping));
            }
            Ok(())
        }
        Err(e) => {
            slot.refuse(&socks);
            Err(e)
        }
    }
}

/// Point the torrent engine at the forwarded port once granted and whenever it changes, until
/// the bridge stops (the mapping's sender goes with it).
async fn follow_forwarded_port(
    app: tauri::AppHandle,
    mut mapping: tokio::sync::watch::Receiver<native::port_forward::Forwarding>,
) {
    loop {
        let port = mapping
            .borrow_and_update()
            .as_ref()
            .ok()
            .map(|m| m.tcp_port);
        if let Some(port) = port {
            use_forwarded_port(&app, port).await;
        }
        if mapping.changed().await.is_err() {
            return;
        }
    }
}

/// Save `port` for the next start and point the torrent engine at it.
async fn use_forwarded_port(app: &tauri::AppHandle, port: u16) {
    let state = app.state::<AppState>();
    let mut settings = Settings::load(&state.settings_path);
    if settings.forwarded_port != Some(port) {
        settings.forwarded_port = Some(port);
        if let Err(e) = settings.save(&state.settings_path) {
            eprintln!("{e}"); // only the next start's port is lost
        }
    }
    let Some(proxy_port) = socks_port(&state) else {
        return; // no proxy, so no VPN engine
    };
    let route = torrents::Route::Vpn {
        proxy_port,
        forwarded_port: Some(port),
    };
    if let Err(e) = app.state::<torrents::Engine>().run(route).await {
        eprintln!("torrent engine: {e:#}");
    }
}

#[tauri::command]
async fn start_bridge(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    config_path: String,
    port_forwarding: bool,
) -> Result<Status, String> {
    let mut slot = state.bridge.lock().await;
    connect(&app, &mut slot, config_path, port_forwarding).await?;
    Ok(status(&state, &slot))
}

#[tauri::command]
async fn stop_bridge(state: State<'_, AppState>) -> Result<Status, String> {
    let mut slot = state.bridge.lock().await;
    if let Some(running) = slot.running.take() {
        running.stop().await;
        if let Ok(socks) = &state.socks {
            slot.refuse(socks);
        }
    }
    Ok(status(&state, &slot))
}

#[tauri::command]
async fn bridge_status(state: State<'_, AppState>) -> Result<Status, String> {
    let slot = state.bridge.lock().await;
    Ok(status(&state, &slot))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SettingsView {
    /// Saved port; used from the next start.
    proxy_port: u16,
    /// Port in use now, if it could be bound.
    active_proxy_port: Option<u16>,
    config_path: String,
    port_forwarding: bool,
}

fn settings_view(state: &AppState) -> SettingsView {
    let settings = Settings::load(&state.settings_path);
    SettingsView {
        proxy_port: settings.proxy_port,
        active_proxy_port: socks_port(state),
        config_path: settings.config_path,
        port_forwarding: settings.port_forwarding,
    }
}

#[tauri::command]
fn get_settings(state: State<'_, AppState>) -> SettingsView {
    settings_view(&state)
}

/// Save the proxy port. It takes effect at the next start, since the port is held from startup.
#[tauri::command]
fn set_proxy_port(state: State<'_, AppState>, port: u16) -> Result<SettingsView, String> {
    if port < 1024 {
        return Err("use a port from 1024 to 65535 (lower ones need root)".into());
    }
    let mut settings = Settings::load(&state.settings_path);
    settings.proxy_port = port;
    settings.save(&state.settings_path)?;
    Ok(settings_view(&state))
}

#[tauri::command]
fn set_theme(state: State<'_, AppState>, theme: String) -> Result<(), String> {
    if theme != "light" && theme != "dark" {
        return Err(format!("unknown theme {theme}"));
    }
    let mut settings = Settings::load(&state.settings_path);
    settings.theme = theme;
    settings.save(&state.settings_path)
}

/// Add a magnet link or .torrent file (its bytes) from the add dialog.
#[tauri::command]
async fn add_torrent(
    app: tauri::AppHandle,
    magnet: Option<String>,
    torrent_file: Option<Vec<u8>>,
) -> Result<(), String> {
    let session = session(&app).await?;
    let add = match (magnet, torrent_file) {
        (Some(magnet), _) => librqbit::AddTorrent::from_url(magnet),
        (None, Some(bytes)) => librqbit::AddTorrent::from_bytes(bytes),
        (None, None) => return Err("no magnet link or .torrent file".into()),
    };
    torrents::add(&session, add)
        .await
        .map(|_| ())
        .map_err(|e| format!("{e:#}"))
}

/// A row in the torrent list.
#[derive(Serialize)]
struct TorrentView {
    id: usize,
    name: String,
    size: u64,
    progress: f64,
    /// A key of `STATUS_LABELS` in `ui/main.js`.
    status: &'static str,
    error: Option<String>,
    /// Bytes per second.
    down: u64,
    up: u64,
    peers: u32,
}

async fn session(app: &tauri::AppHandle) -> Result<Arc<librqbit::Session>, String> {
    // With a VPN configured, the engine starts once it's connected (see `connect`).
    app.state::<torrents::Engine>()
        .session()
        .await
        .ok_or_else(|| "The torrent engine starts once the VPN is connected.".into())
}

#[tauri::command]
async fn list_torrents(app: tauri::AppHandle) -> Result<Vec<TorrentView>, String> {
    use librqbit::TorrentStatsState as S;
    Ok(session(&app).await?.with_torrents(|torrents| {
        torrents
            .map(|(id, t)| {
                let stats = t.stats();
                let live = stats.live.as_ref();
                TorrentView {
                    id,
                    name: t.name().unwrap_or_else(|| format!("Torrent {id}")),
                    size: stats.total_bytes,
                    progress: if stats.total_bytes == 0 {
                        0.0
                    } else {
                        stats.progress_bytes as f64 / stats.total_bytes as f64
                    },
                    status: match stats.state {
                        S::Initializing { .. } => "checking",
                        S::Live if stats.finished => "seeding",
                        S::Live => "downloading",
                        S::Paused => "paused",
                        S::Error => "error",
                    },
                    error: stats.error,
                    down: live.map_or(0, |l| l.download_speed.as_bytes()),
                    up: live.map_or(0, |l| l.upload_speed.as_bytes()),
                    peers: live.map_or(0, |l| l.snapshot.peer_stats.live),
                }
            })
            .collect()
    }))
}

/// Remove a torrent; its downloaded files are kept.
#[tauri::command]
async fn remove_torrent(app: tauri::AppHandle, id: usize) -> Result<(), String> {
    session(&app)
        .await?
        .delete(id.into(), false)
        .await
        .map_err(|e| format!("{e:#}"))
}

fn main() {
    // librqbit reports tracker and peer problems only through `tracing`, tracker errors at debug
    // (rare: one announce per interval). Override with RUST_LOG, e.g. RUST_LOG=librqbit=debug
    // for every peer connection.
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "warn,librqbit=info,librqbit_tracker_comms=debug".into()),
        )
        .init();
    tauri::Builder::default()
        .setup(|app| {
            let settings_path = app.path().app_config_dir()?.join("settings.json");
            let settings = Settings::load(&settings_path);

            // The window is created here, not from tauri.conf.json ("create": false), so the
            // saved theme can be set before any page script runs (read by theme.js).
            let theme = serde_json::to_string(&settings.theme)?;
            tauri::WebviewWindowBuilder::from_config(app.handle(), &app.config().app.windows[0])?
                .initialization_script(format!("window.__CLUTCH_THEME__ = {theme};"))
                .build()?;

            let socks = tauri::async_runtime::block_on(bind_socks(settings.proxy_port))
                .map_err(|e| format!("{e:#}"));
            let mut slot = BridgeSlot::default();
            match &socks {
                Ok(listener) => slot.refuse(listener), // hold the port until the bridge starts
                Err(e) => eprintln!("proxy port unavailable, the VPN can't be used: {e}"),
            }
            // The torrent list is kept between sessions in `saved`. With a VPN configured, the
            // engine starts once it's connected (`connect`); without one, now, like plain rqbit.
            let download_dir = app.path().download_dir()?.join("Clutch");
            let saved = app.path().app_data_dir()?.join("session");
            let engine = torrents::Engine::new(download_dir, Some(saved));
            if settings.config_path.is_empty() {
                tauri::async_runtime::block_on(engine.run(torrents::Route::Direct))?;
            }
            app.manage(engine);
            let socks_ok = socks.is_ok();
            let bridge = Arc::new(Mutex::new(slot));
            // Connect with the last config that worked. The lock is taken here, before any
            // command can run, so the page's first bridge_status waits for the result.
            if socks_ok && !settings.config_path.is_empty() {
                let mut slot = bridge
                    .clone()
                    .try_lock_owned()
                    .expect("nothing else holds it yet");
                let app = app.handle().clone();
                tauri::async_runtime::spawn(async move {
                    let result = connect(
                        &app,
                        &mut slot,
                        settings.config_path,
                        settings.port_forwarding,
                    )
                    .await;
                    if let Err(e) = result {
                        eprintln!("auto-connect failed: {e}");
                        slot.auto_connect_error = Some(e);
                    }
                });
            }
            app.manage(AppState {
                settings_path,
                socks,
                bridge,
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            start_bridge,
            stop_bridge,
            bridge_status,
            get_settings,
            set_proxy_port,
            set_theme,
            add_torrent,
            list_torrents,
            remove_torrent
        ])
        .run(tauri::generate_context!())
        .expect("error while running the Tauri app");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_round_trip_and_old_files_load() {
        let path =
            std::env::temp_dir().join(format!("clutch-settings-{}.json", std::process::id()));
        std::fs::write(&path, r#"{ "proxyPort": 1081 }"#).unwrap(); // written before these fields
        let mut settings = Settings::load(&path);
        assert_eq!(settings.proxy_port, 1081);
        assert_eq!(settings.config_path, "");
        assert!(settings.port_forwarding);
        assert_eq!(settings.forwarded_port, None);

        settings.config_path = "/etc/wg.conf".into();
        settings.port_forwarding = false;
        settings.forwarded_port = Some(42351);
        settings.save(&path).unwrap();
        let loaded = Settings::load(&path);
        std::fs::remove_file(&path).unwrap();
        assert_eq!(loaded.proxy_port, 1081);
        assert_eq!(loaded.config_path, "/etc/wg.conf");
        assert!(!loaded.port_forwarding);
        assert_eq!(loaded.forwarded_port, Some(42351));
    }
}
