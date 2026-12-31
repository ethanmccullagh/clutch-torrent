use crate::settings::Settings;
use crate::{blocking, torrents, vpn, AppState};
use serde::Serialize;
use std::time::Duration;
use tauri::async_runtime::Mutex;
use tauri::ipc::Channel;
use tauri::utils::{config::BundleType, platform::bundle_type};
use tauri::{AppHandle, Manager, Runtime, State};
use tauri_plugin_updater::{Update, Updater, UpdaterExt};

/// Only the Mac app and the AppImage are packaged for updating (`release.yml`).
fn supported() -> bool {
    match bundle_type() {
        Some(BundleType::App) => true,
        // $APPIMAGE is the file to replace. Alone it proves nothing: a dev build started from
        // another AppImage's terminal inherits that one's.
        Some(BundleType::AppImage) => std::env::var_os("APPIMAGE").is_some(),
        _ => false,
    }
}

/// The update found by the last check.
#[derive(Default)]
pub struct Found(Mutex<Option<Update>>);

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateSettings {
    supported: bool,
    version: String,
    check_for_updates: bool,
}

#[tauri::command]
pub fn update_settings(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<UpdateSettings, String> {
    Ok(UpdateSettings {
        supported: supported(),
        version: app.package_info().version.to_string(),
        check_for_updates: Settings::load(&state.settings_path)?.check_for_updates,
    })
}

#[tauri::command]
pub fn set_check_for_updates(state: State<'_, AppState>, on: bool) -> Result<(), String> {
    Settings::update(&state.settings_path, |s| s.check_for_updates = on).map(|_| ())
}

/// The proxy to go through; `None` with VPN mode off.
async fn proxy(state: &AppState) -> Result<Option<u16>, String> {
    if !state.vpn_mode {
        return Ok(None);
    }
    let port = state.proxy_port.clone()?;
    let slot = state.bridge.lock().await;
    if slot.port.as_ref().and_then(|p| p.bridge()).is_none() {
        return Err("the VPN isn't connected".into());
    }
    Ok(Some(port))
}

fn updater<R: Runtime>(app: &AppHandle<R>, proxy: Option<u16>) -> Result<Updater, String> {
    let mut builder = app
        .updater_builder()
        .timeout(Duration::from_secs(30)) // the check only
        .configure_client(|client| client.read_timeout(Duration::from_secs(60)));
    if let Some(port) = proxy {
        let url = format!("socks5h://127.0.0.1:{port}");
        builder = builder.proxy(url.parse().map_err(|e| format!("{e}"))?);
    }
    builder.build().map_err(|e| e.to_string())
}

/// The new version, if there is one.
#[tauri::command]
pub async fn check_for_update(
    app: AppHandle,
    state: State<'_, AppState>,
    found: State<'_, Found>,
) -> Result<Option<String>, String> {
    if !supported() {
        return Err("this build can't update itself".into());
    }
    let update = updater(&app, proxy(&state).await?)?
        .check()
        .await
        .map_err(|e| e.to_string())?;
    let version = update.as_ref().map(|u| u.version.clone());
    *found.0.lock().await = update;
    Ok(version)
}

/// Installs the update found last and restarts Clutch. `progress` gets whole percents.
#[tauri::command]
pub async fn install_update(
    app: AppHandle,
    state: State<'_, AppState>,
    found: State<'_, Found>,
    progress: Channel<u64>,
) -> Result<(), String> {
    let found = found.0.lock().await;
    let update = found.clone().ok_or("there is no update to install")?;
    proxy(&state).await?; // for its message; the update keeps the proxy it was found through
    let (mut done, mut shown) = (0, 0);
    let bytes = update
        .download(
            |chunk, total| {
                done += chunk as u64;
                let percent = done * 100 / total.unwrap_or(u64::MAX).max(1);
                if percent > shown {
                    shown = percent;
                    let _ = progress.send(percent);
                }
            },
            || {},
        )
        .await
        .map_err(|e| e.to_string())?;
    blocking(move || update.install(bytes).map_err(|e| e.to_string())).await?;
    restart(&app, &state).await
}

async fn restart(app: &AppHandle, state: &AppState) -> ! {
    // Held until the exit, so nothing reconnects.
    let mut slot = state.bridge.lock().await;
    vpn::disconnect(app, &mut slot).await;
    app.state::<torrents::Engine>().stop().await;
    // The new process binds the same port, and may start before this one has exited.
    drop(slot.port.take());
    tokio::time::sleep(Duration::from_millis(200)).await; // the refuser lets go in the background
    app.restart()
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    /// No tunnel needed: the "proxy" only records what it is asked for, then hangs up.
    #[tokio::test]
    async fn check_goes_through_the_proxy_and_never_around_it() {
        let proxy = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = proxy.local_addr().unwrap().port();
        let asked = tokio::spawn(async move {
            let (mut client, _) = proxy.accept().await.unwrap();
            let mut head = [0u8; 2];
            client.read_exact(&mut head).await.unwrap();
            let mut methods = vec![0u8; head[1] as usize];
            client.read_exact(&mut methods).await.unwrap();
            client.write_all(&[5, 0]).await.unwrap();
            let mut request = [0u8; 5];
            client.read_exact(&mut request).await.unwrap();
            let mut host = vec![0u8; request[4] as usize];
            client.read_exact(&mut host).await.unwrap();
            (request[3], String::from_utf8(host).unwrap())
        });
        let app = tauri::test::mock_builder()
            .plugin(tauri_plugin_updater::Builder::new().build())
            .build(tauri::generate_context!(test = true))
            .unwrap();
        let result = updater(app.handle(), Some(port)).unwrap().check().await;
        assert!(result.is_err(), "answered without the proxy");
        // 3: a hostname, so it is resolved in the tunnel.
        assert_eq!(asked.await.unwrap(), (3, "github.com".into()));
    }
}
