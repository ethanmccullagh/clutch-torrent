//! All-time uploaded bytes per torrent, for the ratio column. librqbit only counts uploads while
//! a torrent is live, and starts again from 0 after a pause, a restart of the app, or a restart
//! of the session (a new forwarded port); so Clutch keeps the totals, by info hash, in
//! `uploads.json`.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;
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
        let totals = std::fs::read_to_string(&path)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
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
    /// live), and return its all-time total. Called for every torrent on each list refresh.
    // shortcut: a counter that restarted and already passed the last value before this call is
    // taken as a continuation (some bytes uncounted); refreshes are every second, so it's rare.
    pub fn record(&self, info_hash: &str, counter: u64) -> u64 {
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
                Err(e) => eprintln!("{e}"), // retried at the next refresh
            }
        }
        total
    }
}

fn save(path: &PathBuf, totals: &HashMap<String, u64>) -> Result<(), String> {
    let err = |e: std::io::Error| format!("couldn't save {}: {e}", path.display());
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(err)?;
    }
    let text = serde_json::to_string(totals).expect("a map of numbers serializes");
    std::fs::write(path, text).map_err(err)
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
    }
}
