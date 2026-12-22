//! All-time uploaded bytes per torrent, for the ratio column. librqbit only counts uploads while
//! a torrent is live, and starts again from 0 after a pause, a restart of the app, or a restart
//! of the session (a new forwarded port); so Clutch keeps the totals, by info hash, in
//! `uploads.json`. The ratio limit (stop seeding) is here too, as it works from those totals.

use librqbit::{ManagedTorrent, Session, TorrentStatsState};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// At most this much uploading is lost if the app is killed.
const SAVE_INTERVAL: Duration = Duration::from_secs(10);

pub struct Uploads {
    path: PathBuf,
    inner: Mutex<Inner>,
}

struct Inner {
    totals: HashMap<String, u64>,
    /// librqbit's counter at the last `record`, per info hash.
    last_seen: HashMap<String, u64>,
    unsaved_since: Option<Instant>,
}

impl Uploads {
    pub fn load(path: PathBuf) -> Self {
        let totals = load(&path);
        Self {
            path,
            inner: Mutex::new(Inner {
                totals,
                last_seen: HashMap::new(),
                unsaved_since: None,
            }),
        }
    }

    /// Add what `info_hash` uploaded since the last call, given librqbit's counter (0 when not
    /// live), and return its all-time total. Only `track` may call it: a second caller with an
    /// older counter would look like a restart, and count everything again.
    // shortcut: a counter that restarted and already passed the last value before this call is
    // taken as a continuation (some bytes uncounted); `track` runs every second, so it's rare.
    fn record(&self, info_hash: &str, counter: u64) -> u64 {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let last = inner
            .last_seen
            .insert(info_hash.to_string(), counter)
            .unwrap_or(0);
        // Lower than last time: librqbit started counting again from 0.
        let added = if counter >= last {
            counter - last
        } else {
            counter
        };
        let total = inner.totals.entry(info_hash.to_string()).or_insert(0);
        *total += added;
        let total = *total;
        if added > 0 {
            inner.unsaved_since.get_or_insert_with(Instant::now);
        }
        if inner
            .unsaved_since
            .is_some_and(|t| t.elapsed() >= SAVE_INTERVAL)
        {
            match save(&self.path, &inner.totals) {
                Ok(()) => inner.unsaved_since = None,
                Err(e) => eprintln!("{e}"), // retried at the next call
            }
        }
        total
    }

    /// The all-time total, as of the last `track`.
    pub fn total(&self, info_hash: &str) -> u64 {
        let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.totals.get(info_hash).copied().unwrap_or(0)
    }
}

/// Uploaded ÷ size; `None` while the size is unknown (magnet links before metadata).
pub fn ratio(uploaded: u64, size: u64) -> Option<f64> {
    (size > 0).then(|| uploaded as f64 / size as f64)
}

/// Decides when a torrent has seeded enough. Each is stopped once, so one the user starts again
/// keeps seeding, until the limit changes.
pub struct RatioLimit {
    path: PathBuf,
    /// Per info hash, the limit it went over and was dealt with, so it's left alone. Saved, or a
    /// torrent the user started again would be stopped at the next start of the app.
    done: HashMap<String, f64>,
    unsaved: bool,
}

impl RatioLimit {
    pub fn load(path: PathBuf) -> Self {
        let done = load(&path);
        Self {
            path,
            done,
            unsaved: false,
        }
    }

    fn save(&mut self) {
        if self.unsaved {
            match save(&self.path, &self.done) {
                Ok(()) => self.unsaved = false,
                Err(e) => eprintln!("{e}"), // retried at the next call
            }
        }
    }

    fn should_stop(
        &mut self,
        info_hash: &str,
        limit: Option<f64>,
        ratio: f64,
        seeding: bool,
        paused: bool,
    ) -> bool {
        let Some(limit) = limit.filter(|limit| ratio >= *limit) else {
            self.unsaved |= self.done.remove(info_hash).is_some(); // the limit changed
            return false;
        };
        // One that's paused already needs no stop; starting it is the user's choice.
        if self.done.get(info_hash) == Some(&limit) || !(seeding || paused) {
            return false;
        }
        self.done.insert(info_hash.to_string(), limit);
        self.unsaved = true;
        seeding
    }
}

/// Count every torrent's uploads and pause those that reached the ratio limit. Run every second
/// by one task, not by the page: its timers slow down while the window is hidden.
pub async fn track(
    session: &Arc<Session>,
    uploads: &Uploads,
    limiter: &mut RatioLimit,
    limit: Option<f64>,
) {
    let torrents: Vec<Arc<ManagedTorrent>> =
        session.with_torrents(|torrents| torrents.map(|(_, t)| t.clone()).collect());
    for torrent in torrents {
        let stats = torrent.stats();
        let info_hash = torrent.info_hash().as_string();
        let uploaded = uploads.record(&info_hash, stats.uploaded_bytes);
        let Some(ratio) = ratio(uploaded, stats.total_bytes) else {
            continue;
        };
        let seeding = stats.finished && matches!(stats.state, TorrentStatsState::Live);
        let paused = matches!(stats.state, TorrentStatsState::Paused);
        if !limiter.should_stop(&info_hash, limit, ratio, seeding, paused) {
            continue;
        }
        if let Err(e) = session.pause(&torrent).await {
            eprintln!(
                "couldn't stop {:?} at the ratio limit: {e:#}",
                torrent.name()
            );
        }
    }
    limiter.save();
}

/// Empty if there is no file yet, or (said in the log) if it can't be read.
fn load<T: serde::de::DeserializeOwned>(path: &std::path::Path) -> HashMap<String, T> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return HashMap::new(),
        Err(e) => {
            eprintln!("couldn't read {}, starting empty: {e}", path.display());
            return HashMap::new();
        }
    };
    serde_json::from_str(&text).unwrap_or_else(|e| {
        eprintln!("couldn't parse {}, starting empty: {e}", path.display());
        HashMap::new()
    })
}

fn save(
    path: &std::path::Path,
    per_torrent: &HashMap<String, impl serde::Serialize>,
) -> Result<(), String> {
    let text = serde_json::to_string(per_torrent).expect("a map of numbers serializes");
    crate::settings::write_atomically(path, &text)
        .map_err(|e| format!("couldn't save {}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn totals_survive_counter_restarts_and_reloads() {
        let path = std::env::temp_dir().join(format!("clutch-uploads-{}.json", std::process::id()));
        let uploads = Uploads::load(path.clone());
        assert_eq!(uploads.record("a", 100), 100);
        assert_eq!(uploads.record("a", 250), 250);
        assert_eq!(uploads.record("a", 0), 250); // paused
        assert_eq!(uploads.record("a", 40), 290); // live again, counting from 0
        assert_eq!(uploads.record("b", 7), 7);

        save(&path, &uploads.inner.lock().unwrap().totals).unwrap();
        let reloaded = Uploads::load(path.clone());
        std::fs::remove_file(&path).unwrap();
        assert_eq!(reloaded.record("a", 10), 300); // the new app's counter starts from 0
        assert_eq!(reloaded.record("b", 0), 7);
        assert_eq!(reloaded.total("a"), 300);
        assert_eq!(reloaded.total("new"), 0);
    }

    #[test]
    fn ratio_limit_stops_each_torrent_once() {
        let path = std::env::temp_dir().join(format!("clutch-ratio-{}.json", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let mut limiter = RatioLimit::load(path.clone());
        let mut seeding = |hash, limit, ratio| limiter.should_stop(hash, limit, ratio, true, false);
        assert!(!seeding("a", None, 5.0)); // no limit
        assert!(seeding("a", Some(2.0), 5.0)); // limit turned on while over it
        assert!(!seeding("a", Some(2.0), 5.1)); // started again: left alone
        assert!(seeding("a", Some(3.0), 5.1)); // new limit

        assert!(!seeding("b", Some(3.0), 2.9));
        assert!(seeding("b", Some(3.0), 3.0));
        assert!(seeding("c", Some(3.0), 4.0)); // over when first seen: the limit was set before

        limiter.save();
        let mut limiter = RatioLimit::load(path.clone()); // the app restarted
        std::fs::remove_file(&path).unwrap();
        assert!(!limiter.should_stop("a", Some(3.0), 5.2, true, false)); // started again before
        assert!(!limiter.should_stop("a", None, 5.2, true, false));
        assert!(limiter.should_stop("a", Some(3.0), 5.2, true, false)); // turned off and on

        let mut limiter = RatioLimit::load(path);
        let limit = Some(1.0);
        assert!(!limiter.should_stop("a", limit, 0.5, false, false)); // downloading
        assert!(!limiter.should_stop("a", limit, 1.5, false, false)); // over, not finished
        assert!(limiter.should_stop("a", limit, 1.5, true, false)); // finished
        assert!(!limiter.should_stop("b", limit, 0.5, false, true));
        assert!(!limiter.should_stop("b", Some(0.4), 0.5, false, true)); // paused, over
        assert!(!limiter.should_stop("b", Some(0.4), 0.5, true, false)); // the user started it
    }

    /// On a real torrent, with nothing on the network.
    #[tokio::test(flavor = "multi_thread")]
    async fn track_pauses_at_the_limit() {
        use librqbit::{AddTorrent, AddTorrentOptions, SessionOptions};
        let dir = std::env::temp_dir().join("clutch-test-ratio");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.txt"), "hello").unwrap();
        let options = SessionOptions {
            dht: None,
            disable_trackers: true,
            disable_local_service_discovery: true,
            ..Default::default()
        };
        let session = Session::new_with_opts(dir.clone(), options).await.unwrap();
        let mut file =
            b"d4:infod6:lengthi5e4:name5:a.txt12:piece lengthi16384e6:pieces20:".to_vec();
        file.extend_from_slice(
            b"\xaa\xf4\xc6\x1d\xdc\xc5\xe8\xa2\xda\xbe\xde\x0f\x3b\x48\x2c\xd9\xae\xa9\x43\x4d", // SHA-1 of "hello"
        );
        file.extend_from_slice(b"ee");
        let options = AddTorrentOptions {
            overwrite: true,
            ..Default::default()
        };
        let torrent = session
            .add_torrent(AddTorrent::from_bytes(file), Some(options))
            .await
            .unwrap()
            .into_handle()
            .unwrap();
        torrent.wait_until_completed().await.unwrap();

        let uploads = Uploads::load(dir.join("uploads.json"));
        uploads.record(&torrent.info_hash().as_string(), 10); // ratio 2
        let mut limiter = RatioLimit::load(dir.join("ratio-limit.json"));
        track(&session, &uploads, &mut limiter, Some(2.5)).await;
        assert!(!torrent.is_paused());
        track(&session, &uploads, &mut limiter, Some(2.0)).await;
        assert!(torrent.is_paused());

        session.unpause(&torrent).await.unwrap();
        track(&session, &uploads, &mut limiter, Some(2.0)).await;
        assert!(
            !torrent.is_paused(),
            "stopped again after the user started it"
        );
        let mut limiter = RatioLimit::load(dir.join("ratio-limit.json"));
        track(&session, &uploads, &mut limiter, Some(2.0)).await;
        assert!(!torrent.is_paused(), "stopped again after a restart");
        session.stop().await;
    }
}
