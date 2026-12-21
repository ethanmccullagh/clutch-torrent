// No extra console window on Windows release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod profiles;
mod torrents;
mod uploads;

use native::{bind_socks, refuse_connections, Bridge, DEFAULT_SOCKS_PORT};
use profiles::{KeyError, KeyStore, Profile};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::Arc;
use tauri::async_runtime::{JoinHandle, Mutex};
use tauri::{Manager, State};
use tauri_plugin_dialog::DialogExt;
use tokio::net::TcpListener;
use torrents::TorrentSettings;

/// Saved in `<app config dir>/settings.json`. The proxy port is read once at startup.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Settings {
    /// The bridge's SOCKS5 port on 127.0.0.1.
    proxy_port: u16,
    /// Torrents only run through the VPN (on), or directly, without the bridge and its proxy
    /// (off). Read once at startup, so one run never switches. `None`: saved before this setting
    /// (see `uses_vpn`).
    #[serde(default)]
    vpn_mode: Option<bool>,
    /// WireGuard profiles; their private keys are in the keyring (see `profiles`).
    profiles: Vec<Profile>,
    /// Profile and port forwarding choice from the last successful connect.
    active_profile: Option<String>,
    port_forwarding: bool,
    /// Before profiles: the config file of the last successful connect. Imported as a profile
    /// at startup, and dropped by the next successful connect.
    #[serde(skip_serializing_if = "String::is_empty")]
    config_path: String,
    /// The last port the VPN server forwarded; the torrent engine starts on it.
    forwarded_port: Option<u16>,
    /// "light" or "dark". Given to the page before it loads (see `main`), so there's no flash.
    theme: String,
    #[serde(flatten)]
    torrents: TorrentSettings,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            proxy_port: DEFAULT_SOCKS_PORT,
            vpn_mode: Some(true),
            profiles: Vec::new(),
            active_profile: None,
            port_forwarding: true,
            config_path: String::new(),
            forwarded_port: None,
            theme: "dark".into(),
            torrents: TorrentSettings::default(),
        }
    }
}

impl Settings {
    /// VPN mode; for settings saved before it existed, what they did then: use a VPN if one was
    /// set up.
    fn uses_vpn(&self) -> bool {
        self.vpn_mode
            .unwrap_or(!self.profiles.is_empty() || !self.config_path.is_empty())
    }

    /// Defaults if there's no file yet. One that can't be read is an error, never defaults: those
    /// have no VPN profiles, so torrents would run from the real IP, and the next save would
    /// overwrite the file.
    fn load(path: &PathBuf) -> Result<Self, String> {
        let error = |e: String| format!("can't read the settings in {}: {e}", path.display());
        match std::fs::read_to_string(path) {
            Ok(text) => serde_json::from_str(&text).map_err(|e| error(e.to_string())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(error(e.to_string())),
        }
    }

    fn save(&self, path: &PathBuf) -> Result<(), String> {
        let text = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        write_atomically(path, &text).map_err(|e| format!("couldn't save settings: {e}"))
    }

    /// Load, change and save, one change at a time: without the lock, two overlapping changes
    /// could each save their own copy and drop the other's (e.g. a just-imported profile).
    fn update(path: &PathBuf, change: impl FnOnce(&mut Settings)) -> Result<Settings, String> {
        static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let mut settings = Self::load(path)?;
        change(&mut settings);
        settings.save(path)?;
        Ok(settings)
    }
}

/// Write `text` to the file at `path`, readable only by the user: written beside it, then
/// swapped in, so a crash or a full disk can't leave half a file.
fn write_atomically(path: &std::path::Path, text: &str) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let new = path.with_extension("new");
    let _ = std::fs::remove_file(&new); // left by a crash; mode below only applies to new files
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(&new)?;
    std::io::Write::write_all(&mut file, text.as_bytes())?;
    file.sync_all()?;
    std::fs::rename(&new, path)
}

struct AppState {
    settings_path: PathBuf,
    /// Where torrents go unless the settings name another folder.
    download_dir: PathBuf,
    /// Private keys the user chose to keep in a file because no keyring was running.
    keys_path: PathBuf,
    /// The SOCKS5 listener, bound at startup and held until the app exits, or why it couldn't be
    /// bound (with VPN mode off, it isn't). While the bridge is stopped, `refuse_connections` keeps the port taken, so no other
    /// program can receive traffic meant for the proxy.
    socks: Result<Arc<TcpListener>, String>,
    /// The mode this run started in; the saved one may have changed since.
    vpn_mode: bool,
    /// Why the settings couldn't be read at startup. Nothing runs then: it isn't known whether a
    /// VPN was set up.
    settings_error: Option<String>,
    /// In an Arc so startup can lock it before any command runs (see `main`).
    bridge: Arc<Mutex<BridgeSlot>>,
}

/// Exactly one of these accepts on the SOCKS5 listener at a time.
#[derive(Default)]
struct BridgeSlot {
    running: Option<Bridge>,
    refuser: Option<JoinHandle<()>>,
    /// Why the VPN isn't running: the last connect failed, or the bridge did. Cleared by the next
    /// successful connect.
    vpn_error: Option<String>,
    /// When `keep_connected` may try again after a failure, and the wait before that (doubling).
    retry_at: Option<std::time::Instant>,
    retry_wait: std::time::Duration,
}

/// `keep_connected`'s waits after failures: from the first to the longest, then the longest.
const RETRY_FIRST: std::time::Duration = std::time::Duration::from_secs(2);
const RETRY_MAX: std::time::Duration = std::time::Duration::from_secs(60);

impl BridgeSlot {
    fn refuse(&mut self, socks: &Arc<TcpListener>) {
        self.refuser = Some(tauri::async_runtime::spawn(refuse_connections(
            socks.clone(),
        )));
    }

    /// A connect or the bridge failed: show why, and wait longer each time before retrying.
    fn failed(&mut self, error: String) {
        self.vpn_error = Some(error);
        self.retry_wait = (self.retry_wait * 2).clamp(RETRY_FIRST, RETRY_MAX);
        self.retry_at = Some(std::time::Instant::now() + self.retry_wait);
    }

    /// Connected, or the user chose what to connect with: no wait, and the waits start over.
    fn reset_retry(&mut self) {
        self.retry_at = None;
        self.retry_wait = std::time::Duration::ZERO;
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
    settings_error: Option<String>,
    vpn_error: Option<String>,
    /// The mode this run started in.
    vpn_mode: bool,
    /// Public address and ports to announce, when port forwarding is on and granted.
    public_ip: Option<String>,
    /// Why there is no port yet (forwarding keeps retrying).
    forwarding_error: Option<String>,
    public_tcp_port: Option<u16>,
    public_udp_port: Option<u16>,
    /// The status bar's globe (see `connection_state`) and why.
    connection: &'static str,
    connection_reason: String,
    /// Nodes in the DHT routing table: 0 until the DHT reaches the network, `None` with DHT off.
    dht_nodes: Option<usize>,
    /// Connections relayed in through the forwarded port since connecting; `None` without
    /// port forwarding.
    incoming_connections: Option<u64>,
    /// A profile is chosen, so in VPN mode Clutch is connected or connecting with it.
    has_profile: bool,
}

/// A live tunnel handshakes every 2 minutes (25 s keepalive); older than this, it's dead.
const HANDSHAKE_STALE: std::time::Duration = std::time::Duration::from_secs(180);

/// Like qBittorrent's globe: "online" once a peer has connected in, "firewalled" while we can
/// reach out but nobody has reached in yet, "disconnected" when the network can't be reached.
/// `vpn`: the running bridge's handshake age and incoming connection count. With VPN
/// mode off the engine runs directly and only DHT nodes tell whether the network works: "unknown"
/// with DHT off (`dht_nodes`: `None`).
fn connection_state(
    vpn: Option<(Option<std::time::Duration>, u64)>,
    vpn_mode: bool,
    dht_nodes: Option<usize>,
) -> (&'static str, String) {
    let Some((handshake_age, incoming)) = vpn else {
        return match (vpn_mode, dht_nodes) {
            (true, _) => ("disconnected", "The VPN is disconnected.".into()),
            (false, None) => (
                "unknown",
                "Not through a VPN. With DHT off, Clutch can't tell whether the network works."
                    .into(),
            ),
            (false, Some(0)) => (
                "disconnected",
                "No DHT nodes yet: can't reach the network.".into(),
            ),
            (false, Some(n)) => (
                "online",
                format!("Online directly, not through a VPN ({n} DHT nodes)."),
            ),
        };
    };
    match handshake_age {
        None => {
            return (
                "disconnected",
                "Waiting for the WireGuard handshake.".into(),
            )
        }
        Some(age) if age > HANDSHAKE_STALE => {
            let mins = age.as_secs() / 60;
            let reason =
                format!("No WireGuard handshake for {mins} min: the VPN server isn't answering.");
            return ("disconnected", reason);
        }
        Some(_) => {}
    }
    if dht_nodes == Some(0) {
        return (
            "firewalled",
            "The tunnel is up, but no DHT nodes yet.".into(),
        );
    }
    let dht = dht_nodes.map_or("DHT off".into(), |n| format!("{n} DHT nodes"));
    if incoming == 0 {
        let reason = format!(
            "No incoming connections yet: other peers may not be able to reach you ({dht})."
        );
        return ("firewalled", reason);
    }
    let reason = format!("{incoming} incoming connections, {dht}.");
    ("online", reason)
}

fn socks_port(state: &AppState) -> Option<u16> {
    let listener = state.socks.as_ref().ok()?;
    Some(listener.local_addr().ok()?.port())
}

async fn status(app: &tauri::AppHandle, state: &AppState, slot: &BridgeSlot) -> Status {
    let vpn = match &slot.running {
        Some(bridge) => Some((bridge.handshake_age().await, bridge.incoming_connections())),
        None => None,
    };
    let dht_nodes = match app.state::<torrents::Engine>().session().await {
        Some(session) => session.get_dht().map(|d| d.stats().routing_table_size),
        None => app.state::<torrents::Engine>().uses_dht().then_some(0),
    };
    let (connection, connection_reason) = connection_state(vpn, state.vpn_mode, dht_nodes);
    let forwarding = slot
        .running
        .as_ref()
        .and_then(|b| Some(b.mapping.as_ref()?.borrow().clone()));
    let mapping = forwarding.as_ref().and_then(|f| f.as_ref().ok());
    let incoming_connections = forwarding.as_ref().and(vpn.map(|(_, incoming)| incoming));
    Status {
        running: slot.running.is_some(),
        socks_addr: socks_port(state).map(|port| format!("127.0.0.1:{port}")),
        proxy_error: state
            .socks
            .as_ref()
            .err()
            .filter(|_| state.vpn_mode)
            .cloned(),
        settings_error: state.settings_error.clone(),
        vpn_error: slot.vpn_error.clone(),
        vpn_mode: state.vpn_mode,
        public_ip: mapping.map(|m| m.public_ip.to_string()),
        forwarding_error: forwarding.as_ref().and_then(|f| f.as_ref().err().cloned()),
        public_tcp_port: mapping.map(|m| m.tcp_port),
        public_udp_port: mapping.map(|m| m.udp_port),
        connection,
        connection_reason,
        dht_nodes,
        incoming_connections,
        has_profile: Settings::load(&state.settings_path)
            .is_ok_and(|s| s.active_profile.is_some()),
    }
}

/// Run blocking work (the keyring may wait for the user to unlock it) off the async threads.
async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(work)
        .await
        .map_err(|e| e.to_string())?
}

/// Start the bridge if it isn't running, and remember the profile and port forwarding choice
/// once it is.
async fn connect(
    app: &tauri::AppHandle,
    slot: &mut BridgeSlot,
    profile_id: String,
    port_forwarding: bool,
) -> Result<(), String> {
    let state = app.state::<AppState>();
    let socks = state.socks.clone()?;
    if slot.running.is_some() {
        return Ok(());
    }
    let profile = Settings::load(&state.settings_path)?
        .profiles
        .into_iter()
        .find(|p| p.id == profile_id)
        .ok_or("that profile no longer exists")?;
    let keys_path = state.keys_path.clone();
    let p = profile.clone();
    let conf = profile.to_ini(&blocking(move || p.load_key(&keys_path)).await?);
    if let Some(refuser) = slot.refuser.take() {
        refuser.abort(); // the bridge's SOCKS5 server takes over the listener
    }
    // A malformed config panics in the bridge; in its own task that becomes an error, not a crash.
    let listener = socks.clone();
    let forward_to = port_forwarding.then(|| app.state::<torrents::Engine>().listening());
    let started =
        tauri::async_runtime::spawn(async move { Bridge::start(conf, forward_to, listener).await })
            .await
            .map_err(|_| "invalid WireGuard config (setup panicked, see the log)".to_string())
            .and_then(|r| r.map_err(|e| format!("{e:#}")));
    match started {
        Ok(bridge) => {
            let mapping = bridge.mapping.clone();
            slot.running = Some(bridge);
            slot.vpn_error = None;
            slot.reset_retry();
            let settings = Settings::update(&state.settings_path, |s| {
                s.active_profile = Some(profile_id);
                s.config_path.clear();
                s.port_forwarding = port_forwarding;
            })
            .unwrap_or_else(|e| {
                eprintln!("{e}"); // connected anyway; only the remembered values are lost
                Settings::load(&state.settings_path).unwrap_or_default()
            });
            // The torrent engine starts now. Before the task below, which may restart it on a newer forwarded port.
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
    // Renewals report the same port: only a new one is written.
    let saved = Settings::load(&state.settings_path).map(|s| s.forwarded_port);
    if saved != Ok(Some(port)) {
        if let Err(e) = Settings::update(&state.settings_path, |s| s.forwarded_port = Some(port)) {
            eprintln!("{e}"); // only the next start's port is lost
        }
    }
    let Some(proxy_port) = socks_port(&state) else {
        return; // no proxy, so no VPN engine
    };
    // Held until the engine runs: a disconnect stops the engine, and this mustn't start it again.
    let slot = state.bridge.lock().await;
    if slot.running.is_none() {
        return;
    }
    let route = torrents::Route::Vpn {
        proxy_port,
        forwarded_port: Some(port),
    };
    if let Err(e) = app.state::<torrents::Engine>().run(route).await {
        eprintln!("torrent engine: {e:#}");
    }
}

/// Use this profile and port forwarding choice from now on: saved, then a reconnect with them.
/// With VPN mode off they are only saved.
#[tauri::command]
async fn choose_vpn_profile(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    profile_id: String,
    port_forwarding: bool,
) -> Result<Status, String> {
    if let Some(e) = &state.settings_error {
        return Err(e.clone());
    }
    let mut slot = state.bridge.lock().await;
    Settings::update(&state.settings_path, |s| {
        s.active_profile = Some(profile_id.clone());
        s.port_forwarding = port_forwarding;
    })?;
    if state.socks.is_ok() {
        disconnect(&app, &mut slot).await;
        slot.reset_retry();
        if let Err(e) = connect(&app, &mut slot, profile_id, port_forwarding).await {
            slot.failed(format!("Couldn't connect the VPN: {e}. Retrying…"));
        }
    }
    Ok(status(&app, &state, &slot).await)
}

/// Stop torrents, then the bridge (in that order, so trackers can still be told), and hold the
/// proxy port again.
async fn disconnect(app: &tauri::AppHandle, slot: &mut BridgeSlot) {
    let Some(running) = slot.running.take() else {
        return;
    };
    app.state::<torrents::Engine>().stop().await;
    running.stop().await;
    if let Ok(socks) = &app.state::<AppState>().socks {
        slot.refuse(socks);
    }
}

/// In VPN mode, keep the VPN connected with the chosen profile: connect when it isn't (after a
/// failed connect, once the wait is over), and when a part of the bridge stops by itself, stop
/// everything and connect again. A tunnel that only lost its server isn't that: nothing gets
/// through until it recovers, so torrents may wait for it. With no profile chosen it waits.
async fn keep_connected(app: tauri::AppHandle) {
    let state = app.state::<AppState>();
    if state.socks.is_err() || state.settings_error.is_some() {
        return; // VPN mode off, no proxy port, or unreadable settings: nothing may connect
    }
    loop {
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
        let mut slot = state.bridge.lock().await;
        if let Some(bridge) = slot.running.as_mut() {
            let Some(part) = bridge.failed() else {
                continue;
            };
            eprintln!("the VPN bridge failed: {part} stopped");
            disconnect(&app, &mut slot).await;
            slot.failed(format!(
                "The VPN stopped working ({part}), so all torrents were stopped. Reconnecting…"
            ));
            continue;
        }
        if slot.retry_at.is_some_and(|at| std::time::Instant::now() < at) {
            continue;
        }
        let Ok(settings) = Settings::load(&state.settings_path) else {
            continue; // can't be read now: tried again next time
        };
        let Some(profile_id) = settings.active_profile else {
            continue;
        };
        if let Err(e) = connect(&app, &mut slot, profile_id, settings.port_forwarding).await {
            eprintln!("connecting the VPN failed: {e}");
            slot.failed(format!("Couldn't connect the VPN: {e}. Retrying…"));
        }
    }
}

#[tauri::command]
async fn bridge_status(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
) -> Result<Status, String> {
    let slot = state.bridge.lock().await;
    Ok(status(&app, &state, &slot).await)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SettingsView {
    /// Saved port; used from the next start.
    proxy_port: u16,
    /// Saved mode, used from the next start.
    vpn_mode: bool,
    profiles: Vec<Profile>,
    active_profile: Option<String>,
    port_forwarding: bool,
    default_download_folder: PathBuf,
    #[serde(flatten)]
    torrents: TorrentSettings,
}

fn settings_view(state: &AppState) -> Result<SettingsView, String> {
    let settings = Settings::load(&state.settings_path)?;
    Ok(SettingsView {
        proxy_port: settings.proxy_port,
        vpn_mode: settings.uses_vpn(),
        profiles: settings.profiles,
        active_profile: settings.active_profile,
        port_forwarding: settings.port_forwarding,
        default_download_folder: state.download_dir.clone(),
        torrents: settings.torrents,
    })
}

#[tauri::command]
fn get_settings(state: State<'_, AppState>) -> Result<SettingsView, String> {
    settings_view(&state)
}

/// Save the proxy port. It takes effect at the next start, since the port is held from startup.
#[tauri::command]
fn set_proxy_port(state: State<'_, AppState>, port: u16) -> Result<SettingsView, String> {
    if port < 1024 {
        return Err("use a port from 1024 to 65535 (lower ones need root)".into());
    }
    Settings::update(&state.settings_path, |s| s.proxy_port = port)?;
    settings_view(&state)
}

/// Save the VPN mode. It takes effect at the next start.
#[tauri::command]
fn set_vpn_mode(state: State<'_, AppState>, on: bool) -> Result<(), String> {
    Settings::update(&state.settings_path, |s| s.vpn_mode = Some(on)).map(|_| ())
}

/// Save the Torrents tab's settings and apply them. Some restart the torrent engine.
#[tauri::command]
async fn set_torrent_settings(
    state: State<'_, AppState>,
    engine: State<'_, torrents::Engine>,
    settings: TorrentSettings,
) -> Result<(), String> {
    settings
        .check()
        .and_then(|()| Settings::update(&state.settings_path, |s| s.torrents = settings.clone()))
        .map_err(|e| format!("Couldn't change the torrent settings: {e}"))?;
    engine.set_settings(settings).await.map_err(|e| {
        format!("The settings are saved, but the torrent engine had a problem restarting: {e:#}")
    })
}

/// The download folder new torrents go to.
fn download_folder(state: &AppState) -> Result<PathBuf, String> {
    let saved = Settings::load(&state.settings_path)?
        .torrents
        .download_folder;
    Ok(saved.unwrap_or_else(|| state.download_dir.clone()))
}

/// The subfolders of a category's folder, sorted, for the Add dialog to suggest as
/// subcategories (F15). None if it has no folder yet.
#[tauri::command]
fn subcategories(state: State<'_, AppState>, category: String) -> Result<Vec<String>, String> {
    let category = torrents::check_folder_name(&category).map_err(|e| e.to_string())?;
    let Ok(entries) = std::fs::read_dir(download_folder(&state)?.join(category)) else {
        return Ok(Vec::new()); // nothing added to it yet
    };
    let mut names: Vec<String> = entries
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|name| !name.starts_with('.'))
        .collect();
    names.sort_by_key(|name| name.to_lowercase());
    Ok(names)
}

/// Let the user choose a download folder; `None` if they cancel. Nothing is saved yet.
#[tauri::command]
async fn pick_download_folder(
    window: tauri::WebviewWindow,
    state: State<'_, AppState>,
) -> Result<Option<PathBuf>, String> {
    let current = Settings::load(&state.settings_path)?
        .torrents
        .download_folder
        .unwrap_or_else(|| state.download_dir.clone());
    let (tx, rx) = tokio::sync::oneshot::channel();
    window
        .dialog()
        .file()
        .set_parent(&window)
        .set_title("Download folder")
        .set_directory(current)
        .pick_folder(move |folder| drop(tx.send(folder)));
    let folder = rx.await.map_err(|e| e.to_string())?;
    folder
        .map(|f| f.into_path().map_err(|e| e.to_string()))
        .transpose()
}

/// Why `import_profile` failed. `keyringUnavailable`: the frontend offers to save the key in a
/// file instead (`use_file`).
#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum ImportError {
    KeyringUnavailable { message: String },
    Failed { message: String },
}

fn failed(message: String) -> ImportError {
    ImportError::Failed { message }
}

/// Save a WireGuard config (its text) as a profile: the private key in the keyring, or in
/// `keys.json` with `use_file`. The same config twice is refused.
#[tauri::command]
async fn import_profile(
    state: State<'_, AppState>,
    name: String,
    text: String,
    use_file: bool,
) -> Result<SettingsView, ImportError> {
    let (mut profile, key) = Profile::parse(name, &text).map_err(failed)?;
    if use_file {
        profile.key_store = KeyStore::File;
    }
    let same_server: Vec<Profile> = Settings::load(&state.settings_path)
        .map_err(failed)?
        .profiles
        .into_iter()
        .filter(|p| p.same_server(&profile))
        .collect();
    let keys_path = state.keys_path.clone();
    let p = profile.clone();
    tauri::async_runtime::spawn_blocking(move || {
        for other in same_server {
            if other.load_key(&keys_path).map_err(KeyError::Other)? == key {
                let name = other.name;
                return Err(KeyError::Other(format!(
                    "this config is already saved as {name}"
                )));
            }
        }
        p.save_key(&key, &keys_path)
    })
    .await
    .map_err(|e| failed(e.to_string()))?
    .map_err(|e| match e {
        KeyError::KeyringUnavailable(message) => ImportError::KeyringUnavailable { message },
        KeyError::Other(message) => failed(message),
    })?;

    // With none chosen (the first, or the chosen one was deleted), this one is: keep_connected
    // connects with it.
    let added = profile.clone();
    let update = Settings::update(&state.settings_path, |s| {
        if s.active_profile.is_none() {
            s.active_profile = Some(added.id.clone());
        }
        s.profiles.push(added);
    });
    if let Err(e) = update {
        let keys_path = state.keys_path.clone();
        if let Err(e) = blocking(move || profile.delete_key(&keys_path)).await {
            eprintln!("{e}"); // the key stays behind
        }
        return Err(failed(e));
    }
    settings_view(&state).map_err(failed)
}

/// Delete a profile and its private key. The one in use too: the VPN disconnects (torrents
/// first), and stays so until another profile is chosen.
#[tauri::command]
async fn delete_profile(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    id: String,
) -> Result<SettingsView, String> {
    let mut slot = state.bridge.lock().await; // no connect in the meantime
    let settings = Settings::load(&state.settings_path)?;
    let Some(profile) = settings.profiles.into_iter().find(|p| p.id == id) else {
        return settings_view(&state);
    };
    if settings.active_profile.as_ref() == Some(&id) {
        disconnect(&app, &mut slot).await;
        slot.vpn_error = None; // not a failure: nothing to connect with until one is chosen
        slot.reset_retry();
    }
    // The key first: if that fails the profile stays, so no key is ever left without one.
    let keys_path = state.keys_path.clone();
    blocking(move || profile.delete_key(&keys_path)).await?;
    Settings::update(&state.settings_path, |s| {
        s.profiles.retain(|p| p.id != id);
        if s.active_profile.as_ref() == Some(&id) {
            s.active_profile = None;
        }
    })?;
    settings_view(&state)
}

/// Import the config file saved before profiles existed. Kept on failure (and the engine then
/// waits for a connect rather than running directly); the next successful connect drops it.
fn import_old_config(
    settings: &mut Settings,
    settings_path: &PathBuf,
    keys_path: &PathBuf,
) -> Result<(), String> {
    let path = std::path::Path::new(&settings.config_path);
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let name = path
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    let (profile, key) = Profile::parse(name, &text)?;
    profile.save_key(&key, keys_path).map_err(|e| match e {
        KeyError::KeyringUnavailable(e) => format!("no keyring: {e}"),
        KeyError::Other(e) => e,
    })?;
    settings.active_profile = Some(profile.id.clone());
    settings.profiles.push(profile.clone());
    settings.config_path.clear();
    settings.save(settings_path).inspect_err(|_| {
        let _ = profile.delete_key(keys_path);
        settings.profiles.pop();
        settings.active_profile = None;
    })
}

#[tauri::command]
fn set_theme(state: State<'_, AppState>, theme: String) -> Result<(), String> {
    if theme != "light" && theme != "dark" {
        return Err(format!("unknown theme {theme}"));
    }
    Settings::update(&state.settings_path, |s| s.theme = theme).map(|_| ())
}

/// Add a magnet link or .torrent file (its bytes) from the add dialog.
#[tauri::command]
async fn add_torrent(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    magnet: Option<String>,
    torrent_file: Option<Vec<u8>>,
    category: Option<String>,
    subcategory: Option<String>,
) -> Result<(), String> {
    let settings = Settings::load(&state.settings_path)?.torrents;
    let start = settings.start_when_added;
    // Only a category from the list, so a renamed or removed one can't make a stray folder.
    if let Some(category) = &category {
        if !settings.categories.contains(category) {
            return Err(format!("there is no category {category:?} any more"));
        }
    }
    let subcategory = subcategory.filter(|s| !s.trim().is_empty());
    loop {
        let session = session(&app).await?;
        let add = match (&magnet, &torrent_file) {
            (Some(magnet), _) => librqbit::AddTorrent::from_url(magnet),
            (None, Some(bytes)) => librqbit::AddTorrent::from_bytes(bytes.clone()),
            (None, None) => return Err("no magnet link or .torrent file".into()),
        };
        let (category, subcategory) = (category.as_deref(), subcategory.as_deref());
        match torrents::add_to(&session, add, start, category, subcategory).await {
            Ok(_) => return Ok(()),
            // The engine restarted meanwhile: add it to the new session, if there is one.
            Err(_) if session.cancellation_token().is_cancelled() => continue,
            Err(e) => return Err(format!("{e:#}")),
        }
    }
}

/// What the category dialog shows of a torrent before it's added (F15).
#[derive(Serialize)]
struct TorrentPreview {
    name: String,
    files: Vec<FileView>,
}

/// The name and files of a magnet link or .torrent file, without adding it. A magnet link's
/// metadata comes from peers: given up on after `PREVIEW_TIMEOUT`.
#[tauri::command]
async fn preview_torrent(
    app: tauri::AppHandle,
    magnet: Option<String>,
    torrent_file: Option<Vec<u8>>,
) -> Result<TorrentPreview, String> {
    const PREVIEW_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(60);
    let session = session(&app).await?;
    let add = match magnet {
        Some(magnet) => librqbit::AddTorrent::from_url(magnet),
        None => {
            librqbit::AddTorrent::from_bytes(torrent_file.ok_or("no magnet link or .torrent file")?)
        }
    };
    let (name, files) = tokio::time::timeout(PREVIEW_TIMEOUT, torrents::preview(&session, add))
        .await
        .map_err(|_| "no peers sent its file list in time".to_string())?
        .map_err(|e| format!("{e:#}"))?;
    let files = files
        .into_iter()
        .map(|(name, size)| FileView {
            name,
            size,
            done: 0,
        })
        .collect();
    Ok(TorrentPreview { name, files })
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
    /// Seeders and leechers in the whole swarm, as the trackers report them (the highest count
    /// of any tracker); `None` until a tracker has answered (or with no trackers, e.g. DHT only).
    seeds: Option<u32>,
    leeches: Option<u32>,
    /// All time (see `uploads`), and divided by the torrent's size; `None` while the size is
    /// unknown (magnet links before metadata).
    uploaded: u64,
    ratio: Option<f64>,
}

async fn session(app: &tauri::AppHandle) -> Result<Arc<librqbit::Session>, String> {
    if let Some(session) = app.state::<torrents::Engine>().session().await {
        return Ok(session);
    }
    let state = app.state::<AppState>();
    if let Some(e) = &state.settings_error {
        return Err(format!(
            "Torrents are off: {e}. Fix the file, then restart Clutch."
        ));
    }
    if !state.vpn_mode {
        return Err("The torrent engine isn't running. Restart Clutch.".into());
    }
    if Settings::load(&state.settings_path).is_ok_and(|s| s.profiles.is_empty()) {
        return Err(
            "Torrents need a VPN: import a WireGuard config in the VPN tab in Settings. To use Clutch \
             without one, turn off VPN mode in the VPN tab."
                .into(),
        );
    }
    Err("Torrents are off until the VPN connects.".into())
}

#[tauri::command]
async fn list_torrents(
    app: tauri::AppHandle,
    uploads: State<'_, uploads::Uploads>,
) -> Result<Vec<TorrentView>, String> {
    Ok(session(&app).await?.with_torrents(|torrents| {
        torrents
            .map(|(id, t)| {
                let stats = t.stats();
                let live = stats.live.as_ref();
                let uploaded = uploads.total(&t.info_hash().as_string());
                let trackers = t.trackers();
                TorrentView {
                    id,
                    name: t.name().unwrap_or_else(|| format!("Torrent {id}")),
                    size: stats.total_bytes,
                    progress: if stats.total_bytes == 0 {
                        0.0
                    } else {
                        stats.progress_bytes as f64 / stats.total_bytes as f64
                    },
                    status: status_key(&stats),
                    error: stats.error,
                    down: live.map_or(0, |l| l.download_speed.as_bytes()),
                    up: live.map_or(0, |l| l.upload_speed.as_bytes()),
                    peers: live.map_or(0, |l| l.snapshot.peer_stats.live),
                    seeds: trackers.iter().filter_map(|t| t.seeders).max(),
                    leeches: trackers.iter().filter_map(|t| t.leechers).max(),
                    uploaded,
                    ratio: uploads::ratio(uploaded, stats.total_bytes),
                }
            })
            .collect()
    }))
}

/// A key of `STATUS_LABELS` in `ui/main.js`.
fn status_key(stats: &librqbit::TorrentStats) -> &'static str {
    use librqbit::TorrentStatsState as S;
    match stats.state {
        S::Initializing { .. } => "checking",
        S::Live if stats.finished => "seeding",
        S::Live => "downloading",
        S::Paused => "paused",
        S::Error => "error",
    }
}

/// The details sidebar's view of one torrent (F14).
#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
struct TorrentDetails {
    name: String,
    /// E.g. "Movies / Dune"; `None` outside the categories (F15).
    category: Option<String>,
    status: &'static str,
    error: Option<String>,
    folder: String,
    info_hash: String,
    /// 0 until the metadata is known.
    size: u64,
    done: u64,
    /// This session, and all time (see `uploads`).
    downloaded: u64,
    uploaded: u64,
    ratio: Option<f64>,
    /// Bytes per second.
    down: u64,
    up: u64,
    /// While running: e.g. "1h 2m", and milliseconds.
    time_remaining: Option<String>,
    piece_time_ms: Option<u128>,
    /// While running.
    peers: Option<PeerCounts>,
    trackers: Vec<TrackerView>,
    /// Empty until the metadata is known.
    files: Vec<FileView>,
}

#[derive(Serialize, Debug)]
struct PeerCounts {
    connected: u32,
    seen: u32,
    connecting: u32,
}

#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
struct TrackerView {
    url: String,
    /// "NotContacted", "Updating", "Working" or "Error".
    state: librqbit::TrackerState,
    seeds: Option<u32>,
    leeches: Option<u32>,
    completed: Option<u32>,
    /// The last error, or else a warning.
    message: Option<String>,
    /// Seconds from now; `None` if not planned.
    next_announce: Option<u64>,
}

#[derive(Serialize, Debug)]
struct FileView {
    name: String,
    size: u64,
    done: u64,
}

/// "Movies / Dune" for a torrent in `<downloads>/Movies/Dune`, if Movies is a category (F15).
/// `own`: a multi-file torrent's name, as added with only a category it's in a folder of its own
/// (`Movies/<name>`), which isn't a subcategory.
fn category_of(
    folder: &std::path::Path,
    downloads: &std::path::Path,
    categories: &[String],
    own: Option<&str>,
) -> Option<String> {
    let mut parts: Vec<String> = folder
        .strip_prefix(downloads)
        .ok()?
        .iter()
        .map(|part| part.to_string_lossy().into_owned())
        .collect();
    if !categories.contains(parts.first()?) {
        return None;
    }
    if parts.len() > 1 && own.is_some_and(|own| parts.last().is_some_and(|last| last == own)) {
        parts.pop();
    }
    Some(parts.join(" / "))
}

fn details(
    t: &librqbit::ManagedTorrent,
    id: usize,
    uploaded: u64,
    category: Option<String>,
) -> TorrentDetails {
    let stats = t.stats();
    let live = stats.live.as_ref();
    let files = t
        .with_metadata(|m| {
            m.file_infos
                .iter()
                .zip(stats.file_progress.iter().chain(std::iter::repeat(&0)))
                .filter(|(f, _)| !f.attrs.padding)
                .map(|(f, &done)| FileView {
                    name: f.relative_filename.to_string_lossy().into_owned(),
                    size: f.len,
                    done,
                })
                .collect()
        })
        .unwrap_or_default(); // a magnet link still fetching metadata
    TorrentDetails {
        name: t.name().unwrap_or_else(|| format!("Torrent {id}")),
        category,
        status: status_key(&stats),
        error: stats.error.clone(),
        folder: t.output_folder().to_string_lossy().into_owned(),
        info_hash: t.info_hash().as_string(),
        size: stats.total_bytes,
        done: stats.progress_bytes,
        downloaded: live.map_or(0, |l| l.snapshot.fetched_bytes),
        uploaded,
        ratio: uploads::ratio(uploaded, stats.total_bytes),
        down: live.map_or(0, |l| l.download_speed.as_bytes()),
        up: live.map_or(0, |l| l.upload_speed.as_bytes()),
        time_remaining: live.and_then(|l| Some(l.time_remaining.as_ref()?.to_string())),
        piece_time_ms: live.and_then(|l| Some(l.average_piece_download_time?.as_millis())),
        peers: live.map(|l| {
            let p = &l.snapshot.peer_stats;
            PeerCounts {
                connected: p.live,
                seen: p.seen,
                connecting: p.connecting,
            }
        }),
        trackers: t
            .trackers()
            .into_iter()
            .map(|tr| TrackerView {
                url: tr.url,
                state: tr.state,
                seeds: tr.seeders,
                leeches: tr.leechers,
                completed: tr.downloaded,
                message: tr.last_error.or(tr.warning),
                next_announce: tr.next_announce.map(|at| {
                    at.duration_since(std::time::SystemTime::now())
                        .map_or(0, |d| d.as_secs())
                }),
            })
            .collect(),
        files,
    }
}

/// The details sidebar for torrent `id` (F14).
#[tauri::command]
async fn torrent_details(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    uploads: State<'_, uploads::Uploads>,
    id: usize,
) -> Result<TorrentDetails, String> {
    let torrent = session(&app)
        .await?
        .get(id.into())
        .ok_or("that torrent was removed")?;
    let uploaded = uploads.total(&torrent.info_hash().as_string());
    let multi_file = torrent.with_metadata(|m| m.file_infos.len() > 1);
    let own = multi_file
        .unwrap_or(false)
        .then(|| torrent.name())
        .flatten();
    let categories = Settings::load(&state.settings_path)?.torrents.categories;
    let downloads = download_folder(&state)?;
    let category = category_of(
        torrent.output_folder(),
        &downloads,
        &categories,
        own.as_deref(),
    );
    Ok(details(&torrent, id, uploaded, category))
}

/// Stop (pause) or start torrents from the toolbar.
#[tauri::command]
async fn set_paused(app: tauri::AppHandle, ids: Vec<usize>, paused: bool) -> Result<(), String> {
    let session = session(&app).await?;
    for id in ids {
        let Some(handle) = session.get(id.into()) else {
            continue; // removed in the meantime
        };
        let result = if paused {
            session.pause(&handle).await
        } else {
            session.unpause(&handle).await
        };
        result.map_err(|e| format!("{e:#}"))?;
    }
    Ok(())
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
    // macOS starts apps with 256 open files; peers, their SOCKS5 connections (two sockets each,
    // both in this process) and torrent files use that up at once, and the bridge's accept fails.
    if let Err(e) = librqbit::try_increase_nofile_limit() {
        eprintln!("can't raise the open file limit: {e:#}");
    }
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let settings_path = app.path().app_config_dir()?.join("settings.json");
            let keys_path = settings_path.with_file_name("keys.json");
            let (mut settings, settings_error) = match Settings::load(&settings_path) {
                Ok(settings) => (settings, None),
                Err(e) => {
                    eprintln!("{e}");
                    (Settings::default(), Some(e))
                }
            };
            let mut old_config_error = None;
            if !settings.config_path.is_empty() {
                if let Err(e) = import_old_config(&mut settings, &settings_path, &keys_path) {
                    eprintln!("couldn't import the old config as a profile: {e}");
                    old_config_error = Some(format!(
                        "Couldn't import {} as a profile ({e}). Import it in the VPN tab in Settings.",
                        settings.config_path
                    ));
                }
            }

            // The window is created here, not from tauri.conf.json ("create": false), so the
            // saved theme can be set before any page script runs (read by theme.js).
            let theme = serde_json::to_string(&settings.theme)?;
            tauri::WebviewWindowBuilder::from_config(app.handle(), &app.config().app.windows[0])?
                .initialization_script(format!("window.__CLUTCH_THEME__ = {theme};"))
                .build()?;

            // Unreadable settings: as if on, so nothing runs directly.
            let vpn_mode = settings_error.is_some() || settings.uses_vpn();
            if settings.vpn_mode.is_none() {
                // Saved, or deleting the last profile would turn it off.
                if let Err(e) = Settings::update(&settings_path, |s| s.vpn_mode = Some(vpn_mode)) {
                    eprintln!("{e}");
                }
            }
            let socks = if vpn_mode {
                tauri::async_runtime::block_on(bind_socks(settings.proxy_port))
                    .inspect_err(|e| eprintln!("proxy port unavailable, so no VPN: {e:#}"))
                    .map_err(|e| format!("{e:#}"))
            } else {
                Err("VPN mode is off: turn it on in the VPN tab, then restart Clutch".into())
            };
            let mut slot = BridgeSlot {
                vpn_error: old_config_error,
                ..Default::default()
            };
            if let Ok(listener) = &socks {
                slot.refuse(listener); // hold the port until the bridge starts
            }
            // The torrent list is kept between sessions in `saved`. In VPN mode the engine starts
            // once it's connected (`connect`); otherwise now, like plain rqbit.
            let download_dir = app
                .path()
                .download_dir() // an error on Linux without a configured Downloads folder
                .or_else(|_| app.path().home_dir().map(|home| home.join("Downloads")))?
                .join("Clutch");
            let saved = app.path().app_data_dir()?.join("session");
            let engine =
                torrents::Engine::new(download_dir.clone(), Some(saved), settings.torrents);
            if !vpn_mode {
                tauri::async_runtime::block_on(engine.run(torrents::Route::Direct))?;
            }
            app.manage(engine);
            app.manage(uploads::Uploads::load(
                app.path().app_data_dir()?.join("uploads.json"),
            ));
            let mut limiter =
                uploads::RatioLimit::load(app.path().app_data_dir()?.join("ratio-limit.json"));
            let handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                let engine = handle.state::<torrents::Engine>();
                let uploads = handle.state::<uploads::Uploads>();
                loop {
                    if let Some(session) = engine.session().await {
                        let limit = engine.ratio_limit();
                        uploads::track(&session, &uploads, &mut limiter, limit).await;
                    }
                    tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                }
            });
            let socks_ok = socks.is_ok();
            let bridge = Arc::new(Mutex::new(slot));
            // Connect with the last profile that worked. The lock is taken before AppState is
            // managed, so no command holds it yet, and the page's first bridge_status waits for
            // the result.
            let auto_connect = settings
                .active_profile
                .filter(|_| socks_ok)
                .map(|id| (id, bridge.clone().try_lock_owned().expect("nothing holds it yet")));
            // Before the auto-connect task, which uses it (B4).
            app.manage(AppState {
                settings_path,
                download_dir,
                keys_path,
                socks,
                vpn_mode,
                settings_error,
                bridge,
            });
            if let Some((profile_id, mut slot)) = auto_connect {
                let app = app.handle().clone();
                tauri::async_runtime::spawn(async move {
                    let result =
                        connect(&app, &mut slot, profile_id, settings.port_forwarding).await;
                    if let Err(e) = result {
                        eprintln!("auto-connect failed: {e}");
                        slot.failed(format!("Couldn't connect the VPN: {e}. Retrying…"));
                    }
                });
            }
            tauri::async_runtime::spawn(keep_connected(app.handle().clone()));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            choose_vpn_profile,
            bridge_status,
            get_settings,
            set_proxy_port,
            set_theme,
            set_vpn_mode,
            set_torrent_settings,
            pick_download_folder,
            import_profile,
            delete_profile,
            add_torrent,
            list_torrents,
            torrent_details,
            subcategories,
            preview_torrent,
            remove_torrent,
            set_paused
        ])
        .run(tauri::generate_context!())
        .expect("error while running the Tauri app");
}

#[cfg(test)]
mod tests {
    use super::*;

    /// F15: the category shown for a torrent's folder.
    #[test]
    fn category_comes_from_the_folder() {
        let downloads = std::path::Path::new("/dl");
        let categories = ["Movies".to_string(), "TV Shows".to_string()];
        let of = |folder: &str, own| {
            category_of(std::path::Path::new(folder), downloads, &categories, own)
        };
        assert_eq!(of("/dl/Movies", None).as_deref(), Some("Movies"));
        assert_eq!(
            of("/dl/Movies/Dune", None).as_deref(),
            Some("Movies / Dune")
        );
        // A multi-file torrent added with only a category has a folder of its own.
        assert_eq!(
            of("/dl/TV Shows/pair", Some("pair")).as_deref(),
            Some("TV Shows")
        );
        assert_eq!(
            of("/dl/TV Shows/Show", Some("pair")).as_deref(),
            Some("TV Shows / Show")
        );
        assert_eq!(of("/dl", None), None);
        assert_eq!(of("/dl/Other/x", None), None);
        assert_eq!(of("/elsewhere/Movies", None), None);
    }

    /// F14: the details of a torrent with two files, in a session behind a refusing proxy (no
    /// tunnel needed): everything known is filled in, and the files are listed.
    #[tokio::test(flavor = "multi_thread")]
    async fn torrent_details_are_filled() {
        let refuser = bind_socks(0).await.unwrap();
        let proxy_port = refuser.local_addr().unwrap().port();
        let _refusing = tokio::spawn(refuse_connections(refuser));
        let dir = std::env::temp_dir().join("clutch-test-details");
        let _ = std::fs::remove_dir_all(&dir);
        let engine = torrents::Engine::new(dir.clone(), None, TorrentSettings::default());
        let route = torrents::Route::Vpn {
            proxy_port,
            forwarded_port: None,
        };
        engine.run(route).await.unwrap();
        let session = engine.session().await.unwrap();
        let two_files = b"d8:announce22:http://127.0.0.1:9/ann4:infod5:filesld6:lengthi5e4:pathl5:a.txteed6:lengthi7e4:pathl5:b.txteee4:name4:pair12:piece lengthi16384e6:pieces20:aaaaaaaaaaaaaaaaaaaaee";
        let torrent = torrents::add(
            &session,
            librqbit::AddTorrent::from_bytes(two_files.as_slice()),
            false,
        )
        .await
        .unwrap();
        torrent.wait_until_initialized().await.unwrap();

        let d = details(&torrent, 7, 3, Some("Movies".into()));
        assert_eq!(d.name, "pair");
        assert_eq!(d.status, "paused");
        assert_eq!(d.folder, dir.join("pair").to_string_lossy());
        assert_eq!(d.info_hash.len(), 40);
        assert_eq!((d.size, d.uploaded), (12, 3));
        assert_eq!(d.ratio, uploads::ratio(3, 12));
        assert!(d.peers.is_none(), "peers while paused");
        let files: Vec<_> = d.files.iter().map(|f| (f.name.as_str(), f.size)).collect();
        assert_eq!(files, [("a.txt", 5), ("b.txt", 7)]);
        let urls: Vec<_> = d.trackers.iter().map(|t| t.url.as_str()).collect();
        assert_eq!(urls, ["http://127.0.0.1:9/ann"]);
        engine.stop().await;
    }

    /// B2, B3: a save replaces the file whole, readable only by the user, even over a file with
    /// wider permissions or a leftover from a crash, and leaves nothing beside it.
    #[test]
    fn write_atomically_replaces_the_file() {
        let dir = std::env::temp_dir().join("clutch-test-atomic");
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("keys.json");
        write_atomically(&path, "old").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
            std::fs::write(dir.join("keys.new"), "half a file").unwrap();
            write_atomically(&path, "new").unwrap();
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "new");
        let files: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(files, ["keys.json"]);
    }

    #[test]
    fn settings_round_trip_and_old_files_load() {
        let path =
            std::env::temp_dir().join(format!("clutch-settings-{}.json", std::process::id()));
        std::fs::write(&path, r#"{ "proxyPort": 1081 }"#).unwrap(); // written before these fields
        let mut settings = Settings::load(&path).unwrap();
        assert_eq!(settings.proxy_port, 1081);
        assert!(settings.profiles.is_empty());
        assert_eq!(settings.active_profile, None);
        assert!(settings.port_forwarding);
        assert_eq!(settings.forwarded_port, None);
        assert_eq!(settings.torrents, TorrentSettings::default());

        settings.active_profile = Some("abc".into());
        settings.port_forwarding = false;
        settings.forwarded_port = Some(42351);
        settings.torrents = serde_json::from_str(
            r#"{ "downloadFolder": "/data", "startWhenAdded": false, "downloadLimit": 500, "uploadLimit": null, "maxPeers": 50, "useDht": false, "ratioLimit": 1.5 }"#,
        )
        .unwrap();
        assert_ne!(settings.torrents, TorrentSettings::default());
        settings.save(&path).unwrap();
        let loaded = Settings::load(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert_eq!(loaded.proxy_port, 1081);
        assert_eq!(loaded.active_profile.as_deref(), Some("abc"));
        assert_eq!(loaded.config_path, ""); // not written when empty
        assert!(!loaded.port_forwarding);
        assert_eq!(loaded.forwarded_port, Some(42351));
        assert_eq!(loaded.torrents, settings.torrents);
    }

    #[test]
    fn vpn_mode_defaults() {
        let path = std::env::temp_dir().join(format!("clutch-mode-{}.json", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let uses_vpn = |text: &str| {
            std::fs::write(&path, text).unwrap();
            Settings::load(&path).unwrap().uses_vpn()
        };
        let profile = r#""profiles": [{ "id": "a", "name": "a", "address": "", "dns": "",
            "publicKey": "", "endpoint": "", "keyStore": "file" }]"#;
        // Saved before the setting: keep doing what they did.
        assert!(!uses_vpn("{}"));
        assert!(uses_vpn(&format!("{{ {profile} }}")));
        assert!(uses_vpn(r#"{ "configPath": "/old.conf" }"#));
        // Chosen: whatever the profiles.
        assert!(uses_vpn(r#"{ "vpnMode": true }"#));
        assert!(!uses_vpn(&format!(r#"{{ "vpnMode": false, {profile} }}"#)));
        std::fs::remove_file(&path).unwrap();
        assert!(Settings::load(&path).unwrap().uses_vpn()); // new install
    }

    /// Defaults would drop the VPN profiles and run torrents from the real IP.
    #[test]
    fn unreadable_settings_are_an_error_and_kept() {
        let path = std::env::temp_dir().join(format!("clutch-bad-{}.json", std::process::id()));
        for bad in [
            "",
            r#"{ "proxyPort": 1081, "#,
            r#"{ "downloadLimit": 5000000000 }"#,
            r#"{ "maxPeers": -1 }"#,
        ] {
            std::fs::write(&path, bad).unwrap();
            assert!(Settings::load(&path).is_err(), "{bad}");
            assert!(Settings::update(&path, |s| s.proxy_port = 2000).is_err());
            assert_eq!(std::fs::read_to_string(&path).unwrap(), bad);
        }
        std::fs::remove_file(&path).unwrap();
        assert!(Settings::load(&path).is_ok()); // first run
    }

    #[test]
    fn connection_states() {
        use std::time::Duration;
        let state = |vpn, configured, dht| connection_state(vpn, configured, dht).0;
        let fresh = Some(Duration::from_secs(30));
        assert_eq!(state(None, true, Some(50)), "disconnected"); // VPN profile, not connected
        assert_eq!(state(None, false, Some(0)), "disconnected"); // direct, no network
        assert_eq!(state(None, false, Some(50)), "online"); // direct
        assert_eq!(state(Some((None, 0)), true, Some(0)), "disconnected"); // no handshake yet
        let stale = Some(Duration::from_secs(400));
        assert_eq!(state(Some((stale, 5)), true, Some(50)), "disconnected");
        assert_eq!(state(Some((fresh, 5)), true, Some(0)), "firewalled"); // no DHT nodes
        assert_eq!(state(Some((fresh, 0)), true, Some(50)), "firewalled"); // nobody reached in
        assert_eq!(state(Some((fresh, 3)), true, Some(50)), "online");
        // DHT off
        assert_eq!(state(None, false, None), "unknown");
        assert_eq!(state(Some((fresh, 0)), true, None), "firewalled");
        assert_eq!(state(Some((fresh, 3)), true, None), "online");
    }

    #[test]
    fn concurrent_updates_are_all_kept() {
        let path = std::env::temp_dir().join(format!("clutch-update-{}.json", std::process::id()));
        Settings::update(&path, |s| s.proxy_port = 2000).unwrap();
        let threads: Vec<_> = (0..50)
            .map(|_| {
                let path = path.clone();
                std::thread::spawn(move || Settings::update(&path, |s| s.proxy_port += 1).unwrap())
            })
            .collect();
        for t in threads {
            t.join().unwrap();
        }
        let port = Settings::load(&path).unwrap().proxy_port;
        std::fs::remove_file(&path).unwrap();
        assert_eq!(port, 2050);
    }
}
