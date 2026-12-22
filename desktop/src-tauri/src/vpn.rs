use crate::settings::Settings;
use crate::{blocking, torrents, AppState};
use native::{refuse_connections, Bridge};
use serde::Serialize;
use std::sync::Arc;
use tauri::async_runtime::JoinHandle;
use tauri::{Manager, State};
use tokio::net::TcpListener;

/// Exactly one of these accepts on the SOCKS5 listener at a time.
#[derive(Default)]
pub struct BridgeSlot {
    running: Option<Bridge>,
    refuser: Option<JoinHandle<()>>,
    /// Why the VPN isn't running: the last connect failed, or the bridge did. Cleared by the next
    /// successful connect.
    pub vpn_error: Option<String>,
    /// When `keep_connected` may try again after a failure, and the wait before that (doubling).
    retry_at: Option<std::time::Instant>,
    retry_wait: std::time::Duration,
}

/// `keep_connected`'s waits after failures: from the first to the longest, then the longest.
const RETRY_FIRST: std::time::Duration = std::time::Duration::from_secs(2);
const RETRY_MAX: std::time::Duration = std::time::Duration::from_secs(60);

impl BridgeSlot {
    pub fn refuse(&mut self, socks: &Arc<TcpListener>) {
        self.refuser = Some(tauri::async_runtime::spawn(refuse_connections(
            socks.clone(),
        )));
    }

    /// A connect or the bridge failed: show why, and wait longer each time before retrying.
    pub fn failed(&mut self, error: String) {
        self.vpn_error = Some(error);
        self.retry_wait = (self.retry_wait * 2).clamp(RETRY_FIRST, RETRY_MAX);
        self.retry_at = Some(std::time::Instant::now() + self.retry_wait);
    }

    /// Connected, or the user chose what to connect with: no wait, and the waits start over.
    pub fn reset_retry(&mut self) {
        self.retry_at = None;
        self.retry_wait = std::time::Duration::ZERO;
    }
}

/// What the frontend shows; sent back by every bridge command.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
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
        has_profile: Settings::load(&state.settings_path).is_ok_and(|s| s.active_profile.is_some()),
    }
}

/// Start the bridge if it isn't running, and remember the profile and port forwarding choice
/// once it is.
pub async fn connect(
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
pub async fn choose_vpn_profile(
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
pub async fn disconnect(app: &tauri::AppHandle, slot: &mut BridgeSlot) {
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
pub async fn keep_connected(app: tauri::AppHandle) {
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
        if slot
            .retry_at
            .is_some_and(|at| std::time::Instant::now() < at)
        {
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
pub async fn bridge_status(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
) -> Result<Status, String> {
    let slot = state.bridge.lock().await;
    Ok(status(&app, &state, &slot).await)
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
