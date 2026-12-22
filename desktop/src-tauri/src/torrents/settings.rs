use super::check_folder_name;
use librqbit::limits::LimitsConfig;
use serde::{Deserialize, Serialize};
use std::num::NonZeroU32;
use std::ops::RangeInclusive;
use std::path::PathBuf;

/// The Torrents tab's settings, saved in settings.json.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TorrentSettings {
    /// For new torrents; `None`: the engine's default.
    pub download_folder: Option<PathBuf>,
    pub start_when_added: bool,
    /// Speed limits of all torrents together, in KB/s (1024 bytes); `None`: unlimited.
    pub(super) download_limit: Option<u32>,
    pub(super) upload_limit: Option<u32>,
    /// Per torrent.
    pub(super) max_peers: usize,
    pub(super) use_dht: bool,
    /// Stop seeding at uploaded ÷ size; `None`: never (see `uploads::RatioLimit`).
    pub(super) ratio_limit: Option<f64>,
    /// Offered when adding a torrent, each a folder in the download folder (F15).
    pub categories: Vec<String>,
    /// Chosen when the Add dialog opens; one of `categories`, `None`: no category.
    pub default_category: Option<String>,
    /// The Add dialog picks a category from the torrent's name and files (in the frontend).
    pub(super) smart_sorting: bool,
}

/// KB/s. librqbit fails on a limit below one 16 KB block; the top keeps bytes/s within a u32.
const SPEED_LIMITS: RangeInclusive<u32> = 64..=4_000_000;
const MAX_PEERS: RangeInclusive<usize> = 1..=1000;
pub(super) const RATIO_LIMITS: RangeInclusive<f64> = 0.1..=100.0;

impl Default for TorrentSettings {
    fn default() -> Self {
        Self {
            download_folder: None,
            start_when_added: true,
            download_limit: None,
            upload_limit: None,
            max_peers: 128, // librqbit's default
            use_dht: true,
            ratio_limit: None,
            categories: ["Movies", "Shows", "Music", "Games", "Misc"]
                .map(String::from)
                .to_vec(),
            default_category: None,
            smart_sorting: true,
        }
    }
}

impl TorrentSettings {
    /// Why these can't be used, if so.
    pub fn check(&self) -> Result<(), String> {
        if self
            .download_folder
            .as_ref()
            .is_some_and(|f| !f.is_absolute())
        {
            return Err("the download folder must be a full path".into());
        }
        let limits = [self.download_limit, self.upload_limit];
        if limits.iter().flatten().any(|l| !SPEED_LIMITS.contains(l)) {
            let (min, max) = SPEED_LIMITS.into_inner();
            return Err(format!("use a speed limit from {min} to {max} KB/s"));
        }
        for (i, name) in self.categories.iter().enumerate() {
            if check_folder_name(name).map_err(|e| e.to_string())? != name {
                return Err(format!("{name:?} has spaces at the start or end"));
            }
            // Case too: on macOS and Windows "Movies" and "movies" are the same folder.
            if self.categories[..i]
                .iter()
                .any(|c| c.eq_ignore_ascii_case(name))
            {
                return Err(format!("there is already a category {name:?}"));
            }
        }
        if let Some(name) = &self.default_category {
            if !self.categories.contains(name) {
                return Err(format!("the default category {name:?} isn't a category"));
            }
        }
        if !MAX_PEERS.contains(&self.max_peers) {
            let (min, max) = MAX_PEERS.into_inner();
            return Err(format!("use {min} to {max} peers per torrent"));
        }
        if self.ratio_limit.is_some_and(|r| !RATIO_LIMITS.contains(&r)) {
            let (min, max) = RATIO_LIMITS.into_inner();
            return Err(format!("use a ratio from {min} to {max}"));
        }
        Ok(())
    }

    /// For librqbit. Clamped, as is `peer_limit`: settings.json may have been edited by hand.
    pub(super) fn limits(&self) -> LimitsConfig {
        let bps = |limit: Option<u32>| {
            let kb = limit?.clamp(*SPEED_LIMITS.start(), *SPEED_LIMITS.end());
            NonZeroU32::new(kb * 1024)
        };
        LimitsConfig {
            download_bps: bps(self.download_limit),
            upload_bps: bps(self.upload_limit),
        }
    }

    pub(super) fn peer_limit(&self) -> usize {
        self.max_peers.clamp(*MAX_PEERS.start(), *MAX_PEERS.end())
    }
}
