// No extra console window on Windows release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod magnet;
mod profiles;
mod settings;
mod torrents;
mod updates;
mod uploads;
mod vpn;

use clutch_bridge::ProxyPort;
use settings::Settings;
use std::path::PathBuf;
use std::sync::Arc;
use tauri::async_runtime::Mutex;
use tauri::Manager;
use vpn::BridgeSlot;

struct AppState {
    settings_path: PathBuf,
    download_dir: PathBuf,
    keys_path: PathBuf,
    /// Held until exit (kill switch). An error with VPN mode off.
    /// The SOCKS5 port held by `BridgeSlot::port`, or why there is none.
    proxy_port: Result<u16, String>,
    /// This run's mode; the saved one may have changed since.
    vpn_mode: bool,
    /// Nothing runs then: it isn't known whether a VPN was set up.
    settings_error: Option<String>,
    /// In an Arc so startup can lock it before any command runs (see `main`).
    bridge: Arc<Mutex<BridgeSlot>>,
}

/// The keyring may block, waiting for the user to unlock it.
async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(work)
        .await
        .map_err(|e| e.to_string())?
}

fn main() {
    #[cfg(all(unix, not(target_os = "macos")))]
    // First: it restarts the process.
    magnet::token_to_args();

    // librqbit reports tracker errors only through `tracing`, at debug. Override with RUST_LOG.
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "warn,librqbit=info,librqbit_tracker_comms=debug".into()),
        )
        .init();
    // macOS allows 256 open files; peers (two sockets each, via SOCKS5) use that up at once.
    if let Err(e) = librqbit::try_increase_nofile_limit() {
        eprintln!("can't raise the open file limit: {e:#}");
    }
    let app = tauri::Builder::default()
        // First: a second Clutch would make its own WireGuard handshake and break this one's tunnel.
        .plugin(tauri_plugin_single_instance::init(|app, args, _cwd| {
            magnet::open(app, args.into_iter().skip(1));
        }))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(updates::Found::default())
        .manage(magnet::Opened::default())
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
                if let Err(e) = profiles::import_old_config(&mut settings, &settings_path, &keys_path) {
                    eprintln!("couldn't import the old config as a profile: {e}");
                    old_config_error = Some(format!(
                        "Couldn't import {} as a profile ({e}). Import it in the VPN tab in Settings.",
                        settings.config_path
                    ));
                }
            }

            // Created here ("create": false) so the theme is set before any page script runs.
            let theme = serde_json::to_string(&settings.theme)?;
            tauri::WebviewWindowBuilder::from_config(app.handle(), &app.config().app.windows[0])?
                .initialization_script(format!("window.__CLUTCH_THEME__ = {theme};"))
                .build()?;
            magnet::open(app.handle(), std::env::args().skip(1)); // Windows and Linux

            // Unreadable settings: as if on, so nothing runs directly.
            let vpn_mode = settings_error.is_some() || settings.uses_vpn();
            if settings.vpn_mode.is_none() {
                // Saved, or deleting the last profile would turn it off.
                if let Err(e) = Settings::update(&settings_path, |s| s.vpn_mode = Some(vpn_mode)) {
                    eprintln!("{e}");
                }
            }
            let socks = if vpn_mode {
                tauri::async_runtime::block_on(ProxyPort::bind(settings.proxy_port))
                    .inspect_err(|e| eprintln!("proxy port unavailable, so no VPN: {e:#}"))
                    .map_err(|e| format!("{e:#}"))
            } else {
                Err("VPN mode is off: turn it on in the VPN tab, then restart Clutch".into())
            };
            let proxy_port = socks.as_ref().map(|p| p.port()).map_err(Clone::clone);
            let mut slot = BridgeSlot::default();
            slot.vpn_error = old_config_error;
            slot.port = socks.ok();
            // In VPN mode the engine starts once connected (`vpn::connect`).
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
            let socks_ok = proxy_port.is_ok();
            let bridge = Arc::new(Mutex::new(slot));
            // Locked before AppState is managed, so the page's first bridge_status waits for this.
            let auto_connect = settings
                .active_profile
                .filter(|_| socks_ok)
                .map(|id| (id, bridge.clone().try_lock_owned().expect("nothing holds it yet")));
            // Before the auto-connect task, which uses it.
            app.manage(AppState {
                settings_path,
                download_dir,
                keys_path,
                proxy_port,
                vpn_mode,
                settings_error,
                bridge,
            });
            if let Some((profile_id, mut slot)) = auto_connect {
                let app = app.handle().clone();
                tauri::async_runtime::spawn(async move {
                    let result =
                        vpn::connect(&app, &mut slot, profile_id, settings.port_forwarding).await;
                    if let Err(e) = result {
                        eprintln!("auto-connect failed: {e}");
                        slot.failed(format!("Couldn't connect the VPN: {e}. Retrying…"));
                    }
                });
            }
            tauri::async_runtime::spawn(vpn::keep_connected(app.handle().clone()));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            vpn::choose_vpn_profile,
            vpn::bridge_status,
            settings::get_settings,
            settings::set_proxy_port,
            settings::set_theme,
            settings::set_vpn_mode,
            settings::set_torrent_settings,
            settings::pick_download_folder,
            updates::update_settings,
            updates::set_check_for_updates,
            updates::check_for_update,
            updates::install_update,
            profiles::import_profile,
            profiles::delete_profile,
            torrents::commands::add_torrent,
            torrents::commands::list_torrents,
            torrents::commands::torrent_details,
            torrents::commands::subcategories,
            torrents::commands::preview_torrent,
            torrents::commands::remove_torrent,
            torrents::commands::set_paused,
            magnet::take_magnet_links,
            magnet::magnet_handler,
            magnet::make_magnet_default
        ])
        .build(tauri::generate_context!())
        .expect("error while running the Tauri app");
    app.run(|app, event| {
        #[cfg(target_os = "macos")]
        if let tauri::RunEvent::Opened { urls } = event {
            magnet::open(app, urls.into_iter().map(String::from));
        }
        #[cfg(not(target_os = "macos"))]
        let _ = (app, event);
    });
}
