use crate::profiles::Profile;
use crate::torrents::{self, TorrentSettings};
use crate::AppState;
use native::DEFAULT_SOCKS_PORT;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use tauri::State;
use tauri_plugin_dialog::DialogExt;

/// Saved in `<app config dir>/settings.json`. The proxy port is read once at startup.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    /// The bridge's SOCKS5 port on 127.0.0.1.
    pub proxy_port: u16,
    /// Torrents only run through the VPN (on), or directly, without the bridge and its proxy
    /// (off). Read once at startup, so one run never switches. `None`: saved before this setting
    /// (see `uses_vpn`).
    #[serde(default)]
    pub vpn_mode: Option<bool>,
    /// WireGuard profiles; their private keys are in the keyring (see `profiles`).
    pub profiles: Vec<Profile>,
    /// Profile and port forwarding choice from the last successful connect.
    pub active_profile: Option<String>,
    pub port_forwarding: bool,
    /// Before profiles: the config file of the last successful connect. Imported as a profile
    /// at startup, and dropped by the next successful connect.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub config_path: String,
    /// The last port the VPN server forwarded; the torrent engine starts on it.
    pub forwarded_port: Option<u16>,
    /// "light" or "dark". Given to the page before it loads (see `main`), so there's no flash.
    pub theme: String,
    #[serde(flatten)]
    pub torrents: TorrentSettings,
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
    pub fn uses_vpn(&self) -> bool {
        self.vpn_mode
            .unwrap_or(!self.profiles.is_empty() || !self.config_path.is_empty())
    }

    /// Defaults if there's no file yet. One that can't be read is an error, never defaults: those
    /// have no VPN profiles, so torrents would run from the real IP, and the next save would
    /// overwrite the file.
    pub fn load(path: &PathBuf) -> Result<Self, String> {
        let error = |e: String| format!("can't read the settings in {}: {e}", path.display());
        match std::fs::read_to_string(path) {
            Ok(text) => serde_json::from_str(&text).map_err(|e| error(e.to_string())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(error(e.to_string())),
        }
    }

    pub fn save(&self, path: &PathBuf) -> Result<(), String> {
        let text = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        write_atomically(path, &text).map_err(|e| format!("couldn't save settings: {e}"))
    }

    /// Load, change and save, one change at a time: without the lock, two overlapping changes
    /// could each save their own copy and drop the other's (e.g. a just-imported profile).
    pub fn update(path: &PathBuf, change: impl FnOnce(&mut Settings)) -> Result<Settings, String> {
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
pub fn write_atomically(path: &std::path::Path, text: &str) -> std::io::Result<()> {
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

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsView {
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

pub fn settings_view(state: &AppState) -> Result<SettingsView, String> {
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
pub fn get_settings(state: State<'_, AppState>) -> Result<SettingsView, String> {
    settings_view(&state)
}

/// Save the proxy port. It takes effect at the next start, since the port is held from startup.
#[tauri::command]
pub fn set_proxy_port(state: State<'_, AppState>, port: u16) -> Result<SettingsView, String> {
    if port < 1024 {
        return Err("use a port from 1024 to 65535 (lower ones need root)".into());
    }
    Settings::update(&state.settings_path, |s| s.proxy_port = port)?;
    settings_view(&state)
}

/// Save the VPN mode. It takes effect at the next start.
#[tauri::command]
pub fn set_vpn_mode(state: State<'_, AppState>, on: bool) -> Result<(), String> {
    Settings::update(&state.settings_path, |s| s.vpn_mode = Some(on)).map(|_| ())
}

/// Save the Torrents tab's settings and apply them. Some restart the torrent engine.
#[tauri::command]
pub async fn set_torrent_settings(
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
pub fn download_folder(state: &AppState) -> Result<PathBuf, String> {
    let saved = Settings::load(&state.settings_path)?
        .torrents
        .download_folder;
    Ok(saved.unwrap_or_else(|| state.download_dir.clone()))
}

/// Let the user choose a download folder; `None` if they cancel. Nothing is saved yet.
#[tauri::command]
pub async fn pick_download_folder(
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

#[tauri::command]
pub fn set_theme(state: State<'_, AppState>, theme: String) -> Result<(), String> {
    if theme != "light" && theme != "dark" {
        return Err(format!("unknown theme {theme}"));
    }
    Settings::update(&state.settings_path, |s| s.theme = theme).map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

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
