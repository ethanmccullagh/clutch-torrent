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
    /// Cleared by the next successful connect.
    pub vpn_error: Option<String>,
    retry_at: Option<std::time::Instant>,
    retry_wait: std::time::Duration,
}

const RETRY_FIRST: std::time::Duration = std::time::Duration::from_secs(2);
const RETRY_MAX: std::time::Duration = std::time::Duration::from_secs(60);

impl BridgeSlot {
    pub fn refuse(&mut self, socks: &Arc<TcpListener>) {
        self.refuser = Some(tauri::async_runtime::spawn(refuse_connections(
            socks.clone(),
        )));
    }

    pub fn failed(&mut self, error: String) {
        self.vpn_error = Some(error);
        self.retry_wait = (self.retry_wait * 2).clamp(RETRY_FIRST, RETRY_MAX);
        self.retry_at = Some(std::time::Instant::now() + self.retry_wait);
    }

    pub fn reset_retry(&mut self) {
        self.retry_at = None;
        self.retry_wait = std::time::Duration::ZERO;
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    running: bool,
    socks_addr: Option<String>,
    proxy_error: Option<String>,
    settings_error: Option<String>,
    vpn_error: Option<String>,
    vpn_mode: bool,
    public_ip: Option<String>,
    forwarding_error: Option<String>,
    public_tcp_port: Option<u16>,
    public_udp_port: Option<u16>,
    connection: &'static str,
    connection_reason: String,
    /// `None` with DHT off.
    dht_nodes: Option<usize>,
    /// `None` without port forwarding.
    incoming_connections: Option<u64>,
    has_profile: bool,
}

/// A live tunnel handshakes every 2 minutes (25 s keepalive); older than this, it's dead.
const HANDSHAKE_STALE: std::time::Duration = std::time::Duration::from_secs(180);

/// Like qBittorrent's globe. Without the VPN only DHT nodes tell whether the network works.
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
        refuser.abort();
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
            // Before the task below, which may restart it on a newer forwarded port.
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

/// Until the bridge stops (the mapping's sender goes with it).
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

/// Torrents first, so trackers can still be told.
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

/// Reconnects when a part of the bridge stops by itself. A tunnel that only lost its server
/// isn't that: nothing gets through until it recovers, so torrents may wait for it.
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
