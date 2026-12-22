//! WireGuard profiles: the config's public parts are saved in settings.json, the private key in
//! the OS keyring (or, if the user chose it because no keyring was running, in `keys.json`).

use crate::settings::{settings_view, Settings, SettingsView};
use crate::vpn::disconnect;
use crate::{blocking, AppState};
use ini::Ini;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::net::{Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use tauri::State;

const KEYRING_SERVICE: &str = "clutch";

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Debug)]
#[serde(rename_all = "camelCase")]
pub enum KeyStore {
    Keyring,
    /// `keys.json` next to settings.json, readable only by the user.
    File,
}

/// What the bridge needs from a config (see `bridge/src/config.rs` and `wireguard.rs`), except the private key.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Profile {
    /// Random; names the key's keyring entry, so names can repeat.
    pub id: String,
    pub name: String,
    /// `[Interface]` Address and DNS as written (may list IPv6 entries; the bridge uses the
    /// first IPv4 one).
    pub address: String,
    pub dns: String,
    /// `[Peer]`: the server.
    pub public_key: String,
    pub endpoint: String,
    pub key_store: KeyStore,
}

/// Why a key couldn't be saved.
pub enum KeyError {
    /// No keyring is running or it can't be reached; the user may choose the file instead.
    KeyringUnavailable(String),
    Other(String),
}

impl Profile {
    /// Parse a WireGuard config into a profile (not yet stored) and its private key. Checks what
    /// the bridge would otherwise panic on.
    pub fn parse(name: String, text: &str) -> Result<(Profile, String), String> {
        let conf = Ini::load_from_str(text).map_err(|e| format!("not a WireGuard config: {e}"))?;
        let get = |section: &str, key: &str| {
            conf.get_from(Some(section), key)
                .map(|v| v.trim().to_string())
                .ok_or_else(|| format!("the config has no [{section}] {key}"))
        };
        let private_key = get("Interface", "PrivateKey")?;
        let profile = Profile {
            id: format!("{:032x}", rand::random::<u128>()),
            name,
            address: get("Interface", "Address")?,
            dns: get("Interface", "DNS")?,
            public_key: get("Peer", "PublicKey")?,
            endpoint: get("Peer", "Endpoint")?,
            key_store: KeyStore::Keyring,
        };
        for (key, value) in [
            ("PrivateKey", &private_key),
            ("PublicKey", &profile.public_key),
        ] {
            native::config::decode_key(value).map_err(|e| format!("invalid {key}: {e}"))?;
        }
        for (key, value) in [("Address", &profile.address), ("DNS", &profile.dns)] {
            let has_ipv4 = value.split(',').any(|e| {
                e.trim()
                    .split('/')
                    .next()
                    .unwrap()
                    .parse::<Ipv4Addr>()
                    .is_ok()
            });
            if !has_ipv4 {
                return Err(format!("[Interface] {key} has no IPv4 address"));
            }
        }
        profile.endpoint.parse::<SocketAddr>().map_err(|_| {
            format!(
                "[Peer] Endpoint {} is not an ip:port address",
                profile.endpoint
            )
        })?;
        Ok((profile, private_key))
    }

    /// The config for `Bridge::start`.
    pub fn to_ini(&self, private_key: &str) -> Ini {
        let mut conf = Ini::new();
        conf.with_section(Some("Interface"))
            .set("PrivateKey", private_key)
            .set("Address", &self.address)
            .set("DNS", &self.dns);
        conf.with_section(Some("Peer"))
            .set("PublicKey", &self.public_key)
            .set("Endpoint", &self.endpoint);
        conf
    }

    /// The same server; with the same private key too, the same config imported twice.
    pub fn same_server(&self, other: &Profile) -> bool {
        self.public_key == other.public_key && self.endpoint == other.endpoint
    }

    /// Blocking: the keyring may wait for the user to unlock it.
    pub fn save_key(&self, private_key: &str, keys_file: &Path) -> Result<(), KeyError> {
        match self.key_store {
            KeyStore::Keyring => keyring_entry(&self.id)
                .and_then(|entry| entry.set_password(private_key))
                .map_err(|e| match e {
                    keyring::Error::NoDefaultStore
                    | keyring::Error::NoStorageAccess(_)
                    | keyring::Error::PlatformFailure(_) => {
                        KeyError::KeyringUnavailable(e.to_string())
                    }
                    e => KeyError::Other(format!("couldn't save the key in the keyring: {e}")),
                }),
            KeyStore::File => {
                let mut keys = read_keys(keys_file).map_err(KeyError::Other)?;
                keys.insert(self.id.clone(), private_key.to_string());
                write_keys(keys_file, &keys).map_err(KeyError::Other)
            }
        }
    }

    /// Blocking, like `save_key`.
    pub fn load_key(&self, keys_file: &Path) -> Result<String, String> {
        match self.key_store {
            KeyStore::Keyring => keyring_entry(&self.id)
                .and_then(|entry| entry.get_password())
                .map_err(|e| {
                    format!(
                        "couldn't read the key of {} from the keyring: {e}",
                        self.name
                    )
                }),
            KeyStore::File => read_keys(keys_file)?.remove(&self.id).ok_or_else(|| {
                format!(
                    "the key of {} is missing from {}",
                    self.name,
                    keys_file.display()
                )
            }),
        }
    }

    /// Blocking, like `save_key`. A key that is already gone is not an error.
    pub fn delete_key(&self, keys_file: &Path) -> Result<(), String> {
        match self.key_store {
            KeyStore::Keyring => {
                match keyring_entry(&self.id).and_then(|entry| entry.delete_credential()) {
                    Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
                    Err(e) => Err(format!("couldn't delete the key from the keyring: {e}")),
                }
            }
            KeyStore::File => {
                let mut keys = read_keys(keys_file)?;
                if keys.remove(&self.id).is_some() {
                    write_keys(keys_file, &keys)?;
                }
                Ok(())
            }
        }
    }
}

fn keyring_entry(id: &str) -> keyring::Result<keyring::Entry> {
    keyring::Entry::new(KEYRING_SERVICE, id)
}

fn read_keys(path: &Path) -> Result<HashMap<String, String>, String> {
    match std::fs::read_to_string(path) {
        Ok(text) => {
            serde_json::from_str(&text).map_err(|e| format!("unreadable {}: {e}", path.display()))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(HashMap::new()),
        Err(e) => Err(format!("couldn't read {}: {e}", path.display())),
    }
}

fn write_keys(path: &Path, keys: &HashMap<String, String>) -> Result<(), String> {
    let err = |e: std::io::Error| format!("couldn't save {}: {e}", path.display());
    if keys.is_empty() {
        return match std::fs::remove_file(path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(err(e)),
            _ => Ok(()),
        };
    }
    let text = serde_json::to_string_pretty(keys).expect("a string map serializes");
    crate::settings::write_atomically(path, &text).map_err(err)
}

/// Why `import_profile` failed. `keyringUnavailable`: the frontend offers to save the key in a
/// file instead (`use_file`).
#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ImportError {
    KeyringUnavailable { message: String },
    Failed { message: String },
}

fn failed(message: String) -> ImportError {
    ImportError::Failed { message }
}

/// Save a WireGuard config (its text) as a profile: the private key in the keyring, or in
/// `keys.json` with `use_file`. The same config twice is refused.
#[tauri::command]
pub async fn import_profile(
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
pub async fn delete_profile(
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
pub fn import_old_config(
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

#[cfg(test)]
mod tests {
    use super::*;

    const CONFIG: &str = "[Interface]
PrivateKey = yAnz5TF+lXXJte14tji3zlMNq+hd2rYUIgJBgB3fBmk=
Address = 10.2.0.2/32, 2a07:b944::2:2/128
DNS = 10.2.0.1, 2a07:b944::2:1

[Peer]
PublicKey = xTIBA5rboUvnH4htodjb6e697QjLERt1NAB4mZqp8Dg=
AllowedIPs = 0.0.0.0/0
Endpoint = 192.0.2.1:51820
";

    #[test]
    fn parse_and_rebuild() {
        let (profile, key) = Profile::parse("ca".into(), CONFIG).unwrap();
        assert_eq!(key, "yAnz5TF+lXXJte14tji3zlMNq+hd2rYUIgJBgB3fBmk=");
        assert_eq!(profile.endpoint, "192.0.2.1:51820");
        let conf = profile.to_ini(&key);
        assert_eq!(&conf["Interface"]["PrivateKey"], key);
        assert_eq!(
            &conf["Interface"]["Address"],
            "10.2.0.2/32, 2a07:b944::2:2/128"
        );
        assert_eq!(conf["Peer"]["PublicKey"], profile.public_key);

        let bad = CONFIG.replace("192.0.2.1:51820", "vpn.example:51820");
        assert!(Profile::parse("ca".into(), &bad)
            .unwrap_err()
            .contains("Endpoint"));
        let v6_only = CONFIG.replace("10.2.0.1, ", "");
        assert!(Profile::parse("ca".into(), &v6_only)
            .unwrap_err()
            .contains("DNS"));
    }

    #[test]
    fn file_keys_are_saved_and_deleted() {
        let path = std::env::temp_dir().join(format!("clutch-keys-{}.json", std::process::id()));
        let (mut profile, key) = Profile::parse("ca".into(), CONFIG).unwrap();
        profile.key_store = KeyStore::File;
        assert!(profile.save_key(&key, &path).is_ok());
        assert_eq!(profile.load_key(&path).unwrap(), key);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
        profile.delete_key(&path).unwrap();
        assert!(!path.exists()); // the last key removes the file
        profile.delete_key(&path).unwrap(); // already gone
    }

    /// Uses the real OS keyring; skipped when none is running.
    #[test]
    fn keyring_keys_are_saved_and_deleted() {
        let (profile, key) = Profile::parse("ca".into(), CONFIG).unwrap();
        let unused = Path::new("/nonexistent");
        match profile.save_key(&key, unused) {
            Err(KeyError::KeyringUnavailable(e)) => return eprintln!("no keyring, skipped: {e}"),
            Err(KeyError::Other(e)) => panic!("{e}"),
            Ok(()) => {}
        }
        assert_eq!(profile.load_key(unused).unwrap(), key);
        profile.delete_key(unused).unwrap();
        assert!(matches!(
            keyring_entry(&profile.id).unwrap().get_password(),
            Err(keyring::Error::NoEntry)
        ));
        profile.delete_key(unused).unwrap(); // already gone
    }
}
