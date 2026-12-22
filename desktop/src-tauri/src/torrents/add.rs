use anyhow::Context;
use librqbit::{AddTorrent, AddTorrentOptions, AddTorrentResponse, ManagedTorrent, Session};
use std::sync::Arc;

/// Add a magnet link or .torrent file, paused unless `start`, into the session's folder (see
/// `add_to`).
#[cfg(test)]
pub async fn add(
    session: &Arc<Session>,
    add: AddTorrent<'_>,
    start: bool,
) -> anyhow::Result<Arc<ManagedTorrent>> {
    add_to(session, add, start, None, None).await
}

/// Add a magnet link or .torrent file, paused unless `start`, into `<session folder>/<category>`
/// or `<category>/<subcategory>` (F15); without a category, into the session's folder. With a
/// subcategory a multi-file torrent's files go straight into it; with only a category (and
/// without one) they get a folder named after the torrent, so nothing spills loose. Fails if
/// the session is stopped meanwhile (a magnet link can wait long for its metadata): the torrent
/// would go to a session that's gone, which would also overwrite the list the next session saves.
/// What a torrent holds, before it's added: its name, and each file's path in it and size.
/// For a magnet link this fetches the metadata from peers, so it can take a while.
pub async fn preview(
    session: &Arc<Session>,
    add: AddTorrent<'_>,
) -> anyhow::Result<(String, Vec<(String, u64)>)> {
    let listing = AddTorrentOptions {
        list_only: true,
        ..Default::default()
    };
    let response = session
        .cancellation_token()
        .run_until_cancelled(session.add_torrent(add, Some(listing)))
        .await
        .context("the torrent engine stopped")??;
    let AddTorrentResponse::ListOnly(listed) = response else {
        anyhow::bail!("torrent was added, not listed");
    };
    let files = listed
        .info
        .iter_file_details()
        .filter(|f| !f.attrs().padding)
        .map(|f| {
            (
                f.filename.to_pathbuf().to_string_lossy().into_owned(),
                f.len,
            )
        })
        .collect();
    let name = listed.info.name().unwrap_or_default().into_owned();
    Ok((name, files))
}

pub async fn add_to(
    session: &Arc<Session>,
    mut add: AddTorrent<'_>,
    start: bool,
    category: Option<&str>,
    subcategory: Option<&str>,
) -> anyhow::Result<Arc<ManagedTorrent>> {
    let run = |add, options| async move {
        session
            .cancellation_token()
            .run_until_cancelled(session.add_torrent(add, Some(options)))
            .await
            .context("the torrent engine stopped")?
    };
    // Re-adding a torrent (after Remove, which keeps files, or a restart) finds its files
    // already there; overwrite checks their pieces and resumes instead of failing.
    let mut options = AddTorrentOptions {
        overwrite: true,
        paused: !start,
        ..Default::default()
    };
    if let Some(category) = category {
        let category = check_folder_name(category)?;
        options.sub_folder = Some(match subcategory {
            Some(sub) => format!("{category}/{}", check_folder_name(sub)?),
            None => {
                // The folder librqbit would give it without one: only multi-file torrents have
                // their own, named after the torrent (librqbit checks the name for traversal).
                // For a magnet link this fetches the metadata; the bytes, which keep its
                // trackers, and the peers found are then added without fetching it again.
                let listing = AddTorrentOptions {
                    list_only: true,
                    ..Default::default()
                };
                let listed = match run(add, listing).await? {
                    AddTorrentResponse::ListOnly(listed) => listed,
                    AddTorrentResponse::Added(_, t) | AddTorrentResponse::AlreadyManaged(_, t) => {
                        return Ok(t); // already in the list, wherever it is
                    }
                };
                let own = (listed.info.iter_file_details().count() > 1)
                    .then(|| listed.output_folder.file_name())
                    .flatten();
                add = AddTorrent::from_bytes(listed.torrent_bytes);
                options.initial_peers = Some(listed.seen_peers);
                options.only_files = listed.only_files;
                match own {
                    Some(own) => format!("{category}/{}", own.to_string_lossy()),
                    None => category.to_string(),
                }
            }
        });
    }
    match run(add, options).await? {
        AddTorrentResponse::Added(_, torrent) | AddTorrentResponse::AlreadyManaged(_, torrent) => {
            Ok(torrent)
        }
        AddTorrentResponse::ListOnly(_) => anyhow::bail!("torrent was only listed, not added"),
    }
}

/// A category or subcategory name (F15), trimmed, or why it can't be one: names become folders,
/// so nothing that could leave the downloads folder or that Windows refuses.
pub fn check_folder_name(name: &str) -> anyhow::Result<&str> {
    let name = name.trim();
    if name.is_empty() {
        anyhow::bail!("a category name can't be empty");
    }
    if name.chars().count() > 100 {
        anyhow::bail!("{name:?} is longer than 100 characters");
    }
    if let Some(c) = name
        .chars()
        .find(|c| c.is_control() || r#"/\:*?"<>|"#.contains(*c))
    {
        anyhow::bail!("{name:?} can't contain {c:?}");
    }
    if name.starts_with('.') || name.ends_with('.') {
        anyhow::bail!("{name:?} can't start or end with a dot");
    }
    Ok(name)
}
