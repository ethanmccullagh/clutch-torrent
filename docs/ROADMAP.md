# Roadmap and issue tracker

The single place for bugs, improvements, planned features and review history. GitHub issues
aren't used. Replaces `REVIEW.md`; its history is under [Closed](#closed).

## How to use this file

- **IDs** never change and are never reused: `B` bug, `C` code improvement or chore, `F`
  feature. Refer to them in commit messages (e.g. `Fix B2: write keys.json atomically`).
- **Bug status:** Open → Fixed (commit) or Won't fix (why). **Feature status:** Idea → Planned
  (has a plan below) → In progress → Done (commit).
- **Severity:** High: an IP leak, exposure or data loss that is likely. Medium: data loss or
  a wrong result in a realistic case. Low: rare, or only an annoyance.
- **Before building a feature,** move it to Planned and write its plan under
  [Feature plans](#feature-plans): what the user sees, what changes, what stays the same,
  and how it's tested. Implement only once the plan is agreed.
- Fixed bugs and finished features move to [Closed](#closed), newest first.

## Bugs

From the 2026-12-17 review of the whole app and bridge at `54f11f1`, unless noted.

| ID | Severity | Area | Issue | Fix idea | Status |
|---|---|---|---|---|---|
| B1 | High | Port forwarding | Incoming connections on the forwarded port go to `127.0.0.1:<public port>` (`port_forward.rs`, `accept_loop`), whatever is listening there. If the torrent engine can't bind that port because another program holds it, `Engine::restart` falls back to running without a listener, and the bridge keeps relaying internet traffic to that other program. The same happens briefly while the session restarts on a new port. | Listen on a free loopback port and announce the public port (`ListenerOptions` has separate `listen_addr` and `announce_port`). The app tells the bridge which local port to relay to, and nothing is relayed while no session is listening. | Fixed on branch `bug-1` (not committed yet) |
| B2 | Medium | Profiles | `keys.json` is overwritten in place (`write_keys`, truncate then write). A crash or full disk during the write loses every private key kept in the file. | Write next to it and rename, like `Settings::save`, keeping mode 0600. | Fixed on branch `bug-1` (not committed yet): `write_atomically` in `main.rs` |
| B3 | Low | Ratio | `uploads.json` and `ratio-limit.json` are overwritten in place, and an unreadable file loads as empty without a message. A crash during a save resets every all-time upload total, and torrents the user restarted past the ratio limit get stopped again. | Write and rename (share the helper with B2). Log when a file can't be parsed. | Fixed on branch `bug-1` (not committed yet) |
| B4 | Low | Startup | The startup auto-connect task calls `app.state::<AppState>()` (`connect`), but `AppState` is only managed a few lines after that task is spawned (`main.rs`, `setup`). If the task runs first it panics and the VPN just stays disconnected, with no message. | Call `app.manage(AppState { .. })` before spawning the task. | Fixed on branch `bug-1` (not committed yet). The bridge lock is taken before `AppState` is managed, so a page command can't take it first |
| B5 | Low | UI | `list_torrents` (every 1 s) and `bridge_status` (every 2 s) are polled with `setInterval`, without waiting for the previous call. While a connect or engine restart holds the locks, calls pile up and then all return at once. The `bridge_status` poll has no error handler. | Start the next poll when the previous one finishes, and catch its errors. | Fixed on branch `bug-1` (not committed yet): `every` in `main.js` |
| B6 | Low | Torrents | Unchecked since 2026-12-09: does Start (unpause) work on a torrent in the error state? | Check by hand (see [Manual checks](#manual-checks)). | Open. 2026-12-18: the code says yes. The UI enables Start for `error`, and librqbit's `start` on an errored torrent sets up its storage again, rechecks the files and runs it (`torrent_state/mod.rs`, `ManagedTorrentState::Error` arm). No test: a torrent can't easily be put in the error state (storage errors fail the add instead). Still to try by hand |

## Code improvements

| ID | Priority | Area | Improvement | Status |
|---|---|---|---|---|
| C1 | Medium | Bridge | A UDP ASSOCIATE resolves hostnames inside its relay loop (`socks5.rs`, `udp_associate`), so one slow DNS lookup holds up every datagram of that association (the DHT and UDP trackers share it) until smoltcp gives up. Resolve in a separate task, then send. | Idea |
| C2 | Low | Repo | `profile.json.gz`, a 95 KB profiler dump, was committed in `f1b156c`. Remove it and add it to `.gitignore`. | Idea |
| C3 | Low | Bridge | `wireguard.rs` still has commented-out debug `println!`s, and prints "wrong endpoint" on stdout for every stray packet. Delete the comments, and only print that line with `TRACE_PACKETS`. | Idea |
| C4 | Low | App | `keep_connected` checks every second whether a part of the bridge stopped. `Bridge::wait` could make it event-driven (the tunnel tasks would need to be awaited too). | Idea |
| C5 | Low | Bridge | The engine→tunnel channel (`vpn_sender`) is unbounded, so memory grows without limit if UDP sends stall. A bounded channel would drop packets instead, which TCP recovers from. | Idea |
| C6 | Low | Tests | `torrents::tests::downloads_through_vpn_without_leaks` lists sockets with `ss`, which is Linux only, so it always fails on macOS (found 2026-12-18). Use `lsof -i -n -P -a -p <pid>` on macOS. | Idea |

## Planned features

Priorities are a first guess, for you to reorder.

| ID | Priority | Feature | Why | Size | Status |
|---|---|---|---|---|---|
| F1 | High | Keep the VPN connected by itself in VPN mode: no Connect/Disconnect buttons, reconnect with backoff after a failed connect or a failed bridge, reconnect at once when the profile or port forwarding changes | Today a failure stops every torrent until the user reconnects in Settings, and VPN mode could be on with the VPN disconnected by hand | M | Done (not committed yet) |
| F2 | High | Remove a torrent and delete its files, with a confirmation | Remove keeps the files, and there is no way to delete them from Clutch | S | Idea |
| F3 | High | Torrent details controls: choose which files to download, file priority, per-peer list (builds on F14's panel) | No way to control what a torrent downloads | L | Idea |
| F4 | Medium | Select several torrents, sort by any column, filter and search | Clumsy with many torrents (one selection, no sorting) | M | Idea |
| F5 | Medium | Open `magnet:` links and `.torrent` files from the OS (URL scheme, file association), and drag and drop onto the window | Adding is copy and paste only | M | Idea |
| F6 | Medium | System tray: close to tray, start on login | Closing the window stops seeding | M | Idea |
| F7 | Medium | Auto-update (Tauri updater) and code-signed builds | Every release is downloaded by hand, and unsigned builds show warnings | M | Idea |
| F8 | Low | Notify when a download finishes | Long downloads need checking | S | Idea |
| F9 | Low | Download folder per torrent in the Add dialog | One folder for everything | S | Idea |
| F10 | Low | WireGuard endpoints given as hostnames | Configs with `Endpoint = host:port` are refused at import | S | Idea |
| F11 | Low | Check port forwarding with other providers that offer NAT-PMP, and update the README's table | The NAT-PMP code is generic, but only Proton has been tried | S | Idea |
| F12 | Low | Speed schedule (alternative limits at set times) | Common in other clients | M | Idea |
| F14 | High | Details panel for the selected torrent (read only): status, transfer, trackers, peers, files | The list shows one line per torrent; errors, tracker problems and where files go can't be seen | M | In progress: built on branch `bug-1` (not committed); manual checks left |
| F15 | High | Categories: pick one when adding a torrent (each a folder in the downloads folder), with subcategories typed on the fly (`Movies/Dune`) | Everything lands in one folder; sorting by hand afterwards | M | In progress |
| F16 | Medium | Compact torrent list like Transmission's: no columns; each torrent is a name, done of size and time left, a thick status-coloured bar, and status, peers and speeds | The ten-column table needs a wide window and scrolls sideways | S | Built; manual checks left |
| F13 | Later | IPv6 through the tunnel | IPv6-only peers are skipped; smoltcp panics when sending from IPv6, so it needs care | L | Idea |
| F17 | Medium | Material 3 styling across the whole UI, in the colours of `desktop/ui/theme/material-theme.json` | The UI mixed Material 2 parts (uppercase buttons, focus rings on fields) with ad-hoc colours | M | Done (not committed yet) |

## Feature plans

### F14: Details panel for the selected torrent

- **The user sees:** a panel below the list (the list shortens; 40% of the height) with the
  selected torrent's details. It appears when a torrent is selected and goes away when none
  is. A button in its header collapses it to a small tag on the bottom right, which expands it again
  (remembered between runs, expanded at first). Read only, refreshed every second while shown. One tab per section (arrow keys move between them; the
  chosen tab stays chosen when another torrent is selected; Trackers and Files show counts):
  - **General:** name, status (with the full error text if in error), save folder, info hash
    (with a Copy button), size, number of files.
  - **Transfer:** done (bytes and %), downloaded this session, uploaded all time, ratio, down and
    up speed, time remaining, average time per piece.
  - **Peers:** connected, seen, connecting, and incoming connections through the forwarded
    port (whole app, from the bridge; only with port forwarding).
  - **Trackers:** one row each: address, state, seeds / leeches / completed, last error or
    warning, next announce.
  - **Files:** name, size and progress of each file (no selection or priority: that's F3).
  - A torrent still fetching metadata: the panel says what's missing
    instead of showing empty fields.
- **Changes:**
  - `main.rs`: new command `torrent_details(id)` returning one struct with the above, built
    from `ManagedTorrent::stats()`, `trackers()`, `output_folder()`, `info_hash()` and
    `with_metadata` (file names and sizes). `list_torrents` stays as it is. (Built: `Status`
    also gained `incomingConnections`, which the panel reads, instead of a second bridge lock.)
  - `desktop/ui/index.html`, `main.js`, `styles.css`: an `<aside>` below the table in
    `torrents-view`; filled by a `renderDetails` polled with `every(1000, …)` only while shown;
    `selectedId` picks the torrent. CSS variables only, no inline styles (CSP). The toggle is
    an `aria-expanded` button in the panel header, so it works from the keyboard.
- **Stays the same:** VPN mode, the kill switch and routes (read only; no new network
  traffic). Toolbar actions, row selection and column resizing. No new dependencies.
- **Tests:** a Rust test for `torrent_details` on a torrent added to a session behind the
  refuser (like `settings_apply_to_the_engine`, no tunnel): fields filled, files listed, unknown
  id is an error. The panel itself is checked by hand (added to Manual checks): the toggle,
  remove while shown, light and dark themes, narrow window.
- **Open questions:**
  - Panel width: fixed (about 360 px), or resizable like the columns? Plan: fixed.
  - Should the panel stay open (empty) when the selection is cleared, or close? Decided
    2026-12-18: the app bar toggle decides; with nothing selected it says to select a torrent.

### F15: Categories

- **The user sees:**
  - **Adding**: with categories, the Add dialog's button is Next, and a second dialog follows
    (also "Add torrent"): the torrent's name; its file count, size and a small file tree from
    `preview_torrent` (a list-only add; a magnet link's come from peers, given up after 60 s;
    Add doesn't wait); under "Saving to…" a custom drop-down (not a native `<select>`, whose
    macOS menu doesn't match the app), a subcategory box and the folder; Back, Cancel (drops the
    torrent) and Add. With no categories, Add adds straight away.
  - **Subcategory autofill**: the box starts filled with the torrent's plain title (`plainTitle`
    in main.js: "Clayface (2026) [1080p]" → "Clayface"; an existing folder's spelling if one
    matches in any case) until the user types in it.
  - **Smart Sorting** (Settings → Categories, a switch, on by default; settings.json
    `smartSorting`): picks the category and fills in the subcategory. Off: the default category
    and an empty subcategory box.
    - Kinds, from the name and files only (no online lookup, which would tell a metadata site
      what's being downloaded), checked in this order: a show (S01E02, S01, 1x02, "Season 1", or
      several episode files); music (mostly audio files, or FLAC/MP3/kbps/discography/album in the
      name); a game (repacker and scene names such as FitGirl, GOG, CODEX, or a setup.exe); a movie
      (a year or resolution, and a video file if the files are known); anything else is misc (an
      ISO, software, books).
    - Each kind picks the category named like it: TV/Show/Series, Music/Audio, Game, Movie/Film,
      Misc/Other. No such category: the default one. Re-checked when the file list arrives,
      unless the user has chosen a category.
  - **Default categories**: Movies, Shows, Music, Games and Misc, for a settings.json without
    `categories` (new installs, and ones from before F15).
  - **Settings → Categories** (its own tab): a tree of the categories (e.g. Movies, TV Shows),
    each folding out to its subcategories (the folders in it on disk, read when opened), with
    Add and Remove for categories, and a star to make one the default (settings.json
    `defaultCategory`, chosen when the Add dialog opens; "No category" is last in its list).
    Removing one only takes it off the list: its folder and the torrents in it stay.
  - **Add dialog:** a Category menu (None, then the categories) and, once a category is chosen,
    a Subcategory field. The field suggests the subfolders already in that category's folder
    (Movies → Dune, Arrival…), and anything typed that isn't there yet is created on add. A
    line under them shows where the files will go, e.g. `~/Downloads/Clutch/Movies/Dune`.
  - **Where files go:** None: the downloads folder, as today. Category: `<downloads>/Movies`.
    Category and subcategory: `<downloads>/Movies/Dune`. Folders are made when needed.
    Multi-file torrents: see the open question.
  - **Details panel (F14), General tab:** a Category row, e.g. "Movies / Dune".
- **Changes:**
  - `main.rs`: `Settings.categories: Vec<String>` (serde default, so old settings.json files
    load). `add_torrent` takes `category` and `subcategory` (both optional) and passes
    `AddTorrentOptions::sub_folder`; `torrents::add` takes the options it needs. A new
    `subcategories(category)` command lists the folder's subfolders, sorted. A new
    `set_categories` command saves the list. `TorrentDetails` gains `category`, worked out
    from the torrent's folder relative to the downloads folder (nothing extra is stored:
    librqbit already keeps each torrent's folder in its session file).
  - One `check_folder_name` used for categories and subcategories, in the backend (the trust
    boundary, since names become paths): trimmed, not empty, at most 100 characters, none of
    `/ \ : * ? " < > |` or control characters, not `.` or `..`, not starting or ending with a
    dot or space. The dialog shows the same message before sending.
  - `index.html`, `main.js`, `styles.css`: the Add dialog fields (a `<select>` and an
    `<input>` with a `<datalist>`), the Settings list, the details row. CSS variables only.
- **Stays the same:** VPN mode, kill switch, routes and port forwarding (only the folder
  changes). Torrents added before this keep their folders. Changing the downloads folder later
  puts new categorised torrents under the new folder; older ones stay where they are (and show
  no category, as their folder is no longer inside the downloads folder). No new dependencies.
  F9 (folder per torrent in the Add dialog) stays separate.
- **Tests:** `check_folder_name` cases (traversal, separators, reserved names, spaces). Adding
  a one-file and a two-file torrent with a category and subcategory to a session behind the
  refuser puts their files in the right folders. `subcategories` lists folders only, sorted,
  and an empty list for a category with no folder yet. `torrent_details` reports the
  category. Old settings.json without `categories` still loads. Manual checks for the dialog
  and the Settings list.
- **Decided 2026-12-18:** multi-file torrents (c); new categories from Settings only; no
  Category column for now. (The questions as asked are kept below.)
- **As built:** the categories are part of `TorrentSettings` (saved and checked by the existing
  `set_torrent_settings`, no `set_categories` command; changing them doesn't restart the
  engine). With only a category, `torrents::add_to` uses librqbit's list-only add to learn a
  multi-file torrent's folder name, then adds the result (with its trackers and the peers
  found) into `<category>/<name>`. `add_torrent` accepts only a category on the saved list.
- **Open questions:**
  - **Multi-file torrents.** librqbit puts a multi-file torrent's files straight into the
    folder it's given. With a subcategory that's what you'd want (`Movies/Dune/<files>`); with
    only a category, a season pack would spill loose into `TV Shows/`. Options: (a) always
    straight into the chosen folder (simplest, spills without a subcategory); (b) like today
    without a category: multi-file torrents get their own folder named after the torrent,
    inside the chosen one (`Movies/Dune/Dune.2021.1080p/<files>`), which for magnet links
    means fetching the metadata first (librqbit's list-only add) and then adding the result;
    (c) a folder named after the torrent only when no subcategory is given. Plan: (c).
  - **New categories from the Add dialog**, or only from Settings? Plan: Settings only, as you
    described categories as a fixed set and subcategories as the on-the-fly part.
  - **A Category column in the torrent list?** Plan: not now; F4 (sort and filter) is where it
    would be useful.
  - Renaming a category (moving its folder and torrents): not in this feature.

### F16: Compact torrent list

- **The user sees:** no column headers; every other row tinted. Each torrent, laid out like
  Transmission's list (a generic file icon on the left for now, no buttons):
  - the name (cut off with an ellipsis, full name in the tooltip);
  - in grey, `2.2 of 3.12 GB (70.57%) - 1 min., 30 sec. remaining` (time left only while
    downloading); finished: `13.8 MB, uploaded 0 B`; still fetching metadata: `Magnetized
    transfer`;
  - a thick progress bar in the status colour (blue downloading, green seeding, grey
    paused/checking/fetching, red error), which is how the status mainly shows;
  - `Downloading from 56 peers`, `S: 300 L: 20` (connected peers; the swarm's seeders and
    leechers from the trackers, `–` until one answers), and `Ratio: 0.43` at the right end, under
    the bar's end (tooltip: how much was uploaded). The peer count and S/L have fixed widths, so
    nothing moves as the numbers change. Other states: `Seeding to 1 peer`, `Paused` (with
    S/L), `Checking`, `Fetching metadata…`, `Error: <message>` in red (cut off if it doesn't fit,
    full text in the tooltip).
  On the right, centred on the torrent: two fixed-width borderless columns, `↓ 10.3 MB/s` and
  `↑ 0.0 KB/s` (grey while 0). A thin strip at the top of the list (stays while it scrolls)
  shows each column's total over it; the speed totals moved there from the status bar (which
  keeps peers). Selecting and the keyboard (Tab, Enter/Space) work as before. Fits any window
  width: the name and status give way first.
- **Changes:** `desktop/ui/index.html` (the table loses its `<thead>`, one cell per row; the
  strip with the totals), `main.js` (`renderTorrents` builds each torrent; the column-resize
  code goes; `formatBytes` shows three significant figures), `styles.css` (header,
  resize-handle and column-width rules and the `--table-header*` variables go; the torrent
  grid and the strip).
- **Stays the same:** everything outside the list.
- **Tests:** manual (see Manual checks).
- **Open questions:** F4's "sort by any column" needs a sort menu instead of header clicks.

### F17: Material 3 styling

- **The user sees:** the same layout, styled as Material 3 in the theme file's colours. No icon backgrounds (no circles behind the torrent or toolbar icons).
  - Surfaces by role: list `surface`; app bar and status bar `surface-container`; details panel `surface-container-low`; menus `surface-container`; dialogs `surface-container-high`.
  - State layers on everything you can click: 8% on hover, 10% when pressed, in the content colour; 3px `secondary` focus rings.
  - Buttons: filled, outlined and text buttons in sentence case, fully rounded; icon buttons with a rounded-square hover layer.
  - Fields and drop-downs: outlined text fields (`outline`, `primary` and 2px when focused). Menus with elevation 2, the selected item `secondary-container`.
  - Settings navigation: drawer items, the active one `secondary-container`. Details tabs: primary tabs (`primary` label and a 3px indicator).
  - Switches at Material 3 size and colours; progress tracks `secondary-container`; dialogs with 28px corners and a 32% scrim; elevation shadows and the scrim from the theme's `shadow` and `scrim`.
- **Changes:** `desktop/ui/styles.css` only.
- **Stays the same:** layout, sizes of the torrent rows, status colours (green and orange are not in the theme file, kept), the collapsed details tag in `primary`.
- **Tests:** manual, with `scripts/ui-mock.sh` in both themes (list, details, settings, Add dialog).
- **Open questions:** none.

### F1: VPN connected by itself in VPN mode

- **The user sees:** no Connect or Disconnect buttons in Settings → VPN. In VPN mode Clutch is always connected or connecting; torrents stay stopped meanwhile (as now, the kill switch).
  - **Status bar:** Connected; Connecting… (with the last error in the snackbar); No profile (nothing to connect with); Off (VPN mode off).
  - **Profile:** choosing another profile reconnects with it at once. The first profile imported is chosen and connects. Deleting the profile in use is allowed: the VPN drops and the drop-down says "Choose a profile" until one is chosen.
  - **Port forwarding:** changing it reconnects at once.
- **Changes:**
  - `main.rs`: `watch_bridge` becomes `keep_connected`, which reconnects after a failed bridge or a failed connect, with growing waits (2 s doubling to 60 s, forever). The startup connect stays as it is, and its failure starts the waits.
  - `start_bridge` and `stop_bridge` give way to `choose_vpn_profile(profile_id, port_forwarding)`, which saves both, disconnects and connects at once.
  - `import_profile` makes the new profile active if none is. `delete_profile` may delete the active one, after disconnecting.
  - `Status` gains `has_profile`.
  - `desktop/ui`: buttons removed, the drop-down and checkbox call `choose_vpn_profile`, hints reworded. Also `desktop/mock/mock.js`, README.
- **Stays the same:**
  - VPN mode is read once at startup, and with it off nothing connects.
  - Kill switch: the proxy port is held, refused while not connected.
  - Unreadable settings: nothing connects.
  - `Engine::run` stops the old session first. Torrents stop before the bridge on every disconnect.
- **Tests:** `cargo build -p clutch`, `cargo test -p clutch`; manual (see Manual checks).
- **Open questions:** a stale handshake still counts as connected (nothing gets through, so it's safe); reconnecting on that too is left for later.

Copy this template when a feature moves to Planned:

```markdown
### F<n>: <name>

- **The user sees:**
- **Changes:** (files and modules)
- **Stays the same:** (VPN mode, kill switch, anything else from CLAUDE.md it touches)
- **Tests:**
- **Open questions:**
```

## Manual checks

Things no test covers, to try in the running app. Carried over from the 2026-12-10 review.

- [ ] VPN mode: turn it off and restart, then turn it on and restart. The status bar should say "VPN: Off", then connect.
- [ ] Choose another profile while a torrent runs: the list says why torrents are off, then they resume on the new connection. Delete the profile in use: torrents stay off, the drop-down says "Choose a profile". Cut the network: the status bar shows Connecting… and it reconnects when the network is back.
- [ ] Add a magnet, then change Maximum peers while it loads: it still appears (no test covers the retry).
- [ ] Set a ratio limit below a finished torrent's ratio: it stops, and keeps seeding if started again.
- [ ] Make the bridge fail on its own: torrents stop and a message is shown. Hard to trigger by hand. If this is broken the screen is confusing, but the IP is not exposed (traffic has nowhere else to go).
- [ ] B6: Start a torrent in the error state.
- [ ] F15: in Settings → Categories, add Movies and TV Shows (Enter or Add), try a bad name (`a/b`) and a duplicate (`movies`), remove one; fold a category out and in (mouse, and Enter/Space on the row) and see its subfolders, or "No subcategories yet". In the Add dialog: no category row until there's a category; choose Movies, the subcategory field enables and suggests existing folders; type a new one (Dune), the "Saved in" line follows; a bad subcategory keeps the dialog open with a message. Add a magnet with only a category (several files: own folder) and one with a subcategory, and check the folders on disk and the details panel's Category row.
- [ ] F16: in a narrow and a wide window (no sideways scroll; a long name and a long error end in an ellipsis, full text in the tooltip): each torrent shows the name, done of size (two-decimal percent, time left while downloading; size and uploaded when finished), the bar, and "Downloading from X peers"/"Seeding to X peers" with "S: … L: …" and the ratio at the right end; nothing on the status line moves as the counts change; the bar changes colour with the status (download, seed, pause, check, error); the ↓/↑ columns are centred on each torrent and line up under the strip's totals (also with a scrollbar); the strip stays while the list scrolls and hides with the list when Settings opens; a magnet still fetching metadata shows "Fetching metadata…" and "Magnetized transfer"; hover and selection show on tinted rows; select by click and by Tab + Enter/Space; open the details panel and collapse it (the tag sits over the list's bottom right); light and dark themes.
- [ ] F14: select a torrent: its details show below the list and refresh every second; unselect it (click again) and the panel goes away. The header's button collapses the panel to a tag on the bottom right (the arrow flips) that expands it, and collapsed is remembered after a restart; switch tabs by click and with Left/Right (the settings page's tabs still work); select another torrent (the tab stays); remove the selected one while open; light and dark themes; a short window (list and panel scroll on their own) and a narrow one (the tab strip scrolls); Copy puts the info hash on the clipboard.

## Closed

### 2026-12-17: review of the whole app and bridge at `54f11f1`

Read `desktop/src-tauri/src/`, `desktop/ui/main.js` and `bridge/src/` (not `vendor/rqbit`, and
not the tests in depth). Found B1–B5 and C1–C5. Nothing was run.

This review replaces the "run `/code-review high` again before merging into `main`" item from
2026-12-10: `torrent-settings` (VPN mode `33f72bd`, fixes `df2b309`) was merged without that
re-review, and this review covers the merged code.

### 2026-12-10: `/code-review high` of the `torrent-settings` branch

Covered `1112b13` (torrent settings page). Found 9 issues, all fixed. The app tests passed
afterwards (21, including the real-VPN ones).

| # | Issue | Status |
|---|---|---|
| 1 | Unreadable `settings.json` fell back to defaults and dropped VPN profiles, so torrents could run directly from the real IP | Fixed in `33f72bd`, which added VPN mode: unreadable settings count as VPN on, with nothing running and the file left alone. Settings are written atomically |
| 2 | The ratio limit skipped torrents already over it (limit set before the VPN connected, or over the limit while still downloading at restart) | Fixed in `df2b309`: stopped torrents are recorded in `ratio-limit.json` |
| 3 | A magnet link still fetching metadata during an engine restart reported success but never showed up | Fixed in `df2b309`: added again to the new session (error if VPN mode is off) |
| 4 | After a failed engine restart, changing a setting didn't retry; only reopening Clutch did | Fixed in `df2b309`: any torrent setting change retries |
| 5 | Each click on a number field's arrows (e.g. Maximum peers) restarted the engine | Fixed in `df2b309`: saves 0.8 s after the last change, or on leaving Settings |
| 6 | A change could be reported as failed when it had been saved | Fixed in `df2b309`: says the settings were saved but the engine had a problem |
| 7 | Status bar showed "DHT: 0" instead of "off" before the VPN connected | Fixed in `df2b309` |
| 8 | A hand-edited ratio limit wasn't clamped | Fixed in `df2b309`: kept between 0.1 and 100 |
| 9 | The download folder field could show a folder that wasn't saved | Fixed in `df2b309`: reverts to the saved one |
| – | Found along the way: crash at startup with no Downloads folder configured | Fixed in `df2b309`: uses `~/Downloads` |

### 2026-12-09: `/ponytail-review` of `483fa37` (start/stop button)

Stopped partway; no full report was written.

| # | Issue | Status |
|---|---|---|
| 1 | Rows are rebuilt every second and focus went back to the row, so a keyboard user on a row's Remove button lost focus within a second | No longer applies: Start, Stop and Remove are now toolbar buttons outside the rebuilt rows |
| – | First reported as "pausing a torrent in the error state fails" | Not a bug: Stop is disabled for torrents in the error state |
| – | Whether Start works on a torrent in the error state was left unchecked | Moved to B6 |
