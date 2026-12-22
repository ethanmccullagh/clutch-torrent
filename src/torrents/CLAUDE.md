# torrents

The torrent engine: librqbit. In VPN mode its traffic goes through the bridge's SOCKS5 proxy and it runs only while the VPN is connected; with VPN mode off it runs like plain rqbit, from the real IP. Also covers `../torrents.rs`.

## Files

- `../torrents.rs`: `Engine` (the session, restarts) and `Route`
- `settings.rs`: `TorrentSettings` (the Torrents tab), checks and clamping
- `session.rs`: librqbit `SessionOptions` for each route
- `add.rs`: adding and previewing torrents, category folders, `check_folder_name`
- `commands.rs`: torrent commands for the page: list, details, add, preview, pause, remove, subcategories
- `tests.rs`: engine tests through the real VPN

## Routes

- `Route::Direct` (VPN mode off) runs from startup: real IP, UPnP, local discovery. `Route::Vpn` starts once the VPN connects and stops when a part of the bridge fails, until `keep_connected` reconnects.
- `Engine::run` stops the old session before starting the new one, so direct and VPN sessions never overlap. Torrents resume where they were.
- Through the VPN, peers and HTTP(S) trackers go through the proxy over TCP, UDP trackers and the DHT over SOCKS5 UDP ASSOCIATE. That needs the librqbit fork (`vendor/rqbit`): librqbit from crates.io sends UDP trackers and the DHT from the real IP. `socks5h`, so trackers' and DHT nodes' hostnames resolve in the tunnel.
- Off through the VPN, as they'd use the real IP or only reach the local network: local service discovery, uTP, UPnP, IPv6, blocklist downloads.

## Port forwarding

- The VPN session listens on a free port on 127.0.0.1 (TCP only) and announces Proton's public port. `Engine::listening` tells the bridge the listening port while a VPN session runs, and is `None` otherwise, so the bridge never relays peers to a port another program might hold.
- librqbit fixes the announced port at session start, so a new port restarts the session. The last port is saved in settings.json, so a normal start needs no restart.

## Settings and adding

- `set_settings`: speed limits change the running session; everything else (peer limit, DHT, download folder) restarts it. It never starts an engine that was stopped or not run yet, only one that failed to start. Values are clamped again for librqbit, as settings.json may have been edited by hand.
- Categories: `check_folder_name` is the trust boundary (names become folders): nothing that could leave the download folder or that Windows refuses. Categories are unique ignoring case (macOS and Windows folders). `add_torrent` only accepts a category from the saved list.
- A torrent's category isn't stored: it's its folder relative to the download folder. With a subcategory a multi-file torrent's files go straight into it; with only a category it gets a folder named after the torrent, which isn't a subcategory.
- `remove_torrent` with `delete_files` deletes the files listed in the torrent and then the folders that leaves empty, the category or subcategory folder included (librqbit's `Session::delete`); never anything else. It deletes for good, not to the trash, and librqbit only logs a file it can't delete, still reporting success.
- `add_to` fails if the session stops meanwhile: adding to a gone session would overwrite the list the next session saves. `add_torrent` then retries on the new session. Re-adding uses `overwrite`, which rechecks existing files and resumes.

## Tests

- One bridge, session and torrent shared by every test (`env()`), one test at a time (`LOCK`). Ubuntu's .torrent file is fetched outside the VPN; only the torrent traffic is tested.
- The `udp_tracker_*` and `dht_*` tests fail if anything goes around the proxy. Tests marked as needing no tunnel run behind a proxy port that refuses everything.
