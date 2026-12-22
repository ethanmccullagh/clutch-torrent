//! The bridge as a library, used by the CLI (`main.rs`) and the Tauri app (`desktop/src-tauri/`).
//! `Bridge::start` runs the tunnel, engine, SOCKS5 server and optional port forwarding;
//! dropping the `Bridge` stops them all.
//!
//! The caller binds the SOCKS5 listener (`bind_socks`) and keeps it. While the bridge is stopped,
//! `refuse_connections` holds the port, so no other program can take it and receive traffic
//! meant for the VPN (the kill switch relies on that).

pub mod config;
mod engine;
pub mod port_forward;
mod socks5;
#[cfg(test)]
mod tests;
mod wireguard;

use anyhow::{Context, Result};
use engine::message::ProxyMessage;
use ini::Ini;
use port_forward::Forwarding;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpListener;
use tokio::sync::{mpsc, watch, Mutex};
use tokio::task::{AbortHandle, JoinSet};

pub const DEFAULT_SOCKS_PORT: u16 = 1080;

pub async fn bind_socks(port: u16) -> Result<Arc<TcpListener>> {
    let listener = TcpListener::bind(("127.0.0.1", port))
        .await
        .with_context(|| format!("proxy port {port} on 127.0.0.1 is unavailable"))?;
    Ok(Arc::new(listener))
}

/// Holds the port while the bridge is stopped: clients fail at once instead of hanging, and no
/// other program can bind it. Abort it before starting a bridge on the same listener.
pub async fn refuse_connections(listener: Arc<TcpListener>) {
    loop {
        if let Ok((stream, _)) = listener.accept().await {
            drop(stream);
        }
    }
}

pub struct Bridge {
    tasks: JoinSet<&'static str>,
    tunnel_tasks: Vec<AbortHandle>,
    /// The torrent client must announce its `tcp_port`.
    pub mapping: Option<watch::Receiver<Forwarding>>,
    tunn: Arc<Mutex<boringtun::noise::Tunn>>,
    incoming: Arc<AtomicU64>,
}

impl Bridge {
    /// Incoming TCP goes to the 127.0.0.1 port in `forward_to` (closed while `None`): set it only
    /// while the torrent client listens there. Port forwarding problems go to `mapping`, not the
    /// result, as it keeps retrying. A malformed config panics.
    pub async fn start(
        conf: Ini,
        forward_to: Option<watch::Receiver<Option<u16>>>,
        socks: Arc<TcpListener>,
    ) -> Result<Bridge> {
        let port_forwarding = forward_to.is_some();
        let (vpn_sender, vpn_receiver) = mpsc::unbounded_channel::<Vec<u8>>();
        let (device_sender, device_receiver) = mpsc::channel::<Vec<u8>>(100);
        let (control_sender, control_receiver) = mpsc::channel::<ProxyMessage>(100);

        let (tunn, endpoint) = wireguard::setup_tunnel(conf.clone());
        let tunn = Arc::new(Mutex::new(tunn));
        let tunnel_tasks =
            wireguard::spawn_boring_threads(tunn.clone(), endpoint, vpn_receiver, device_sender)
                .await
                .context("failed to bind UDP socket for the WireGuard tunnel")?
                .iter()
                .map(|task| task.abort_handle())
                .collect();

        // From here on, an early return drops the Bridge, which stops what was started.
        let mut bridge = Bridge {
            tasks: JoinSet::new(),
            tunnel_tasks,
            mapping: None,
            tunn,
            incoming: Arc::default(),
        };
        bridge.tasks.spawn(async move {
            engine::run_engine(conf, device_receiver, vpn_sender, control_receiver).await;
            "engine"
        });
        bridge.mapping = forward_to.map(|forward_to| {
            port_forward::start_port_forward(
                control_sender.clone(),
                bridge.incoming.clone(),
                forward_to,
            )
        });
        let inbound_port = port_forwarding.then_some(port_forward::TUNNEL_PORT);
        bridge.tasks.spawn(async move {
            if let Err(e) = socks5::serve(socks, control_sender, inbound_port).await {
                eprintln!("SOCKS5 server failed: {e}");
            }
            "SOCKS5 server"
        });
        Ok(bridge)
    }

    /// Returns once nothing accepts on the SOCKS5 listener. Dropping stops it in the background.
    pub async fn stop(mut self) {
        for task in &self.tunnel_tasks {
            task.abort();
        }
        self.tasks.shutdown().await;
    }

    /// A live tunnel handshakes every 2 minutes (25 s keepalive): much older means it's dead.
    pub async fn handshake_age(&self) -> Option<Duration> {
        self.tunn.lock().await.stats().0
    }

    pub fn incoming_connections(&self) -> u64 {
        self.incoming.load(Ordering::Relaxed)
    }

    /// A part that stopped by itself: the bridge can't work any more.
    pub fn failed(&mut self) -> Option<&'static str> {
        if self.tunnel_tasks.iter().any(|task| task.is_finished()) {
            return Some("WireGuard tunnel");
        }
        self.tasks
            .try_join_next()
            .map(|task| task.unwrap_or("a task (panicked)"))
    }

    pub async fn wait(&mut self) -> &'static str {
        match self.tasks.join_next().await {
            Some(Ok(name)) => name,
            Some(Err(_)) => "a task (panicked)",
            None => "nothing (no tasks)",
        }
    }
}

impl Drop for Bridge {
    // The JoinSet aborts the engine and server itself. Port forwarding and SOCKS5 connection
    // tasks end on their own once the engine's control channel closes.
    fn drop(&mut self) {
        for task in &self.tunnel_tasks {
            task.abort();
        }
    }
}

#[cfg(test)]
mod socks_port_tests {
    use super::*;
    use tokio::io::AsyncReadExt;

    /// The peer is a dead local port, so no handshake disturbs the shared tunnel.
    #[tokio::test]
    async fn a_stopped_part_is_reported() {
        let key = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAE=";
        let conf = Ini::load_from_str(&format!(
            "[Interface]\nPrivateKey = {key}\nAddress = 10.2.0.2/32\nDNS = 10.2.0.1\n\
             [Peer]\nPublicKey = {key}\nEndpoint = 127.0.0.1:9\n"
        ))
        .unwrap();
        for part in 0..2 {
            let socks = bind_socks(0).await.unwrap();
            let mut bridge = Bridge::start(conf.clone(), None, socks).await.unwrap();
            tokio::time::sleep(Duration::from_millis(100)).await;
            assert_eq!(bridge.failed(), None);
            match part {
                0 => bridge.tunnel_tasks[0].abort(),
                _ => bridge.tasks.abort_all(),
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
            assert!(bridge.failed().is_some());
            bridge.stop().await;
        }
    }

    #[tokio::test]
    async fn refused_port_is_held_and_closes_connections() {
        let listener = bind_socks(0).await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let refuser = tokio::spawn(refuse_connections(listener.clone()));

        assert!(
            bind_socks(port).await.is_err(),
            "another listener could take the port"
        );

        let mut client = tokio::net::TcpStream::connect(("127.0.0.1", port))
            .await
            .unwrap();
        let mut buf = [0u8; 1];
        let read = tokio::time::timeout(std::time::Duration::from_secs(2), client.read(&mut buf))
            .await
            .expect("connection hung instead of being closed");
        assert!(
            matches!(read, Ok(0) | Err(_)),
            "connection was served: {read:?}"
        );
        refuser.abort();
    }
}
