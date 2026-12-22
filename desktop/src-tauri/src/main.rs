// No extra console window on Windows release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod profiles;
mod settings;
mod torrents;
mod uploads;
mod vpn;

use native::bind_socks;
use settings::Settings;
use std::path::PathBuf;
use std::sync::Arc;
use tauri::async_runtime::Mutex;
use tauri::Manager;
use tokio::net::TcpListener;
use vpn::BridgeSlot;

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

/// Run blocking work (the keyring may wait for the user to unlock it) off the async threads.
async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(work)
        .await
        .map_err(|e| e.to_string())?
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
                if let Err(e) = profiles::import_old_config(&mut settings, &settings_path, &keys_path) {
                    eprintln!("couldn't import the old config as a profile: {e}");
                    old_config_error = Some(format!(
                        "Couldn't import {} as a profile ({e}). Import it in the VPN tab in Settings.",
                        settings.config_path
                    ));
                }
            }

            // The window is created here, not from tauri.conf.json ("create": false), so the
            // saved theme can be set before any page script runs (read by js/theme.js).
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
            let mut slot = BridgeSlot::default();
            slot.vpn_error = old_config_error;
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
            profiles::import_profile,
            profiles::delete_profile,
            torrents::commands::add_torrent,
            torrents::commands::list_torrents,
            torrents::commands::torrent_details,
            torrents::commands::subcategories,
            torrents::commands::preview_torrent,
            torrents::commands::remove_torrent,
            torrents::commands::set_paused
        ])
        .run(tauri::generate_context!())
        .expect("error while running the Tauri app");
}
