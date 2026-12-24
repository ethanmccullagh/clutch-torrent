use crate::settings::{download_folder, Settings};
use crate::{torrents, uploads, AppState};
use serde::Serialize;
use std::sync::Arc;
use tauri::{Manager, State};

#[tauri::command]
pub fn subcategories(state: State<'_, AppState>, category: String) -> Result<Vec<String>, String> {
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

#[tauri::command]
pub async fn add_torrent(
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

#[derive(Serialize)]
pub struct TorrentPreview {
    name: String,
    files: Vec<FileView>,
}

/// A magnet link's metadata comes from peers: given up on after `PREVIEW_TIMEOUT`.
#[tauri::command]
pub async fn preview_torrent(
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

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TorrentView {
    id: usize,
    name: String,
    size: u64,
    progress: f64,
    /// A key of `STATUS_LABELS` in `ui/js/list.js`.
    status: &'static str,
    error: Option<String>,
    /// Bytes per second.
    down: u64,
    up: u64,
    peers: u32,
    /// The swarm, as the trackers report it; `None` until one answers.
    seeds: Option<u32>,
    leeches: Option<u32>,
    /// All time (see `uploads`).
    uploaded: u64,
    ratio: Option<f64>,
    /// Its extension picks the list's icon; `None` until the metadata is known.
    largest_file: Option<String>,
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
pub async fn list_torrents(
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
                    largest_file: t
                        .with_metadata(|m| {
                            let f = m.file_infos.iter().max_by_key(|f| f.len)?;
                            Some(f.relative_filename.to_string_lossy().into_owned())
                        })
                        .ok()
                        .flatten(),
                }
            })
            .collect()
    }))
}

/// A key of `STATUS_LABELS` in `ui/js/list.js`.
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

#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct TorrentDetails {
    name: String,
    /// E.g. "Movies / Dune".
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

/// `own`: a multi-file torrent's name. Added with only a category it's in a folder of its own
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

#[tauri::command]
pub async fn torrent_details(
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

#[tauri::command]
pub async fn set_paused(
    app: tauri::AppHandle,
    ids: Vec<usize>,
    paused: bool,
) -> Result<(), String> {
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

/// With `delete_files`, deletes only the torrents' own files, then the folders they leave empty.
/// One failure doesn't stop the rest; every failure is reported.
#[tauri::command]
pub async fn remove_torrent(
    app: tauri::AppHandle,
    ids: Vec<usize>,
    delete_files: bool,
) -> Result<(), String> {
    let session = session(&app).await?;
    let mut errors = Vec::new();
    for id in ids {
        if let Err(e) = session.delete(id.into(), delete_files).await {
            errors.push(format!("{e:#}"));
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join("; "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::torrents::TorrentSettings;
    use clutch_bridge::ProxyPort;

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

    /// Behind a refusing proxy: no tunnel needed.
    #[tokio::test(flavor = "multi_thread")]
    async fn torrent_details_are_filled() {
        let refuser = ProxyPort::bind(0).await.unwrap();
        let proxy_port = refuser.port();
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

    /// Behind a refusing proxy: no tunnel needed.
    #[tokio::test(flavor = "multi_thread")]
    async fn removing_deletes_only_the_torrents_own_files() {
        let refuser = ProxyPort::bind(0).await.unwrap();
        let dir = std::env::temp_dir().join("clutch-test-remove");
        let _ = std::fs::remove_dir_all(&dir);
        let folder = dir.join("pair");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("a.txt"), "aaaaa").unwrap();
        std::fs::write(folder.join("b.txt"), "bbbbbbb").unwrap();
        std::fs::write(folder.join("mine.txt"), "not the torrent's").unwrap();
        let engine = torrents::Engine::new(dir.clone(), None, TorrentSettings::default());
        let route = torrents::Route::Vpn {
            proxy_port: refuser.port(),
            forwarded_port: None,
        };
        engine.run(route).await.unwrap();
        let session = engine.session().await.unwrap();
        let two_files = b"d8:announce22:http://127.0.0.1:9/ann4:infod5:filesld6:lengthi5e4:pathl5:a.txteed6:lengthi7e4:pathl5:b.txteee4:name4:pair12:piece lengthi16384e6:pieces20:aaaaaaaaaaaaaaaaaaaaee";
        let add = || async {
            let torrent = torrents::add(
                &session,
                librqbit::AddTorrent::from_bytes(two_files.as_slice()),
                false,
            )
            .await
            .unwrap();
            torrent.wait_until_initialized().await.unwrap();
            torrent.id()
        };
        let exists = |name: &str| folder.join(name).exists();

        session.delete(add().await.into(), false).await.unwrap();
        assert!(exists("a.txt") && exists("b.txt") && exists("mine.txt"));

        session.delete(add().await.into(), true).await.unwrap();
        assert!(
            !exists("a.txt") && !exists("b.txt"),
            "the torrent's files are kept"
        );
        assert!(exists("mine.txt"), "a file not in the torrent was deleted");

        std::fs::remove_file(folder.join("mine.txt")).unwrap();
        std::fs::write(folder.join("a.txt"), "aaaaa").unwrap();
        session.delete(add().await.into(), true).await.unwrap();
        assert!(!folder.exists(), "the emptied folder is kept");
        assert!(dir.exists(), "the download folder was deleted");
        engine.stop().await;
    }
}
