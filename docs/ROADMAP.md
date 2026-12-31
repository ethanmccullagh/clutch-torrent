# Roadmap

Open work only; git keeps what's done.

- Found a problem or an idea? Add a line with the next ID: B9, C6, F20 (B bug, C cleanup, F feature).
- Done? Delete its line and say its ID, for the commit message.

## Bugs

- **B8** When the VPN server completes the handshake but passes no traffic (no DNS either), Clutch only shows port forwarding "Retrying: no NAT-PMP reply". Say that the VPN itself passes nothing.

## Cleanup

- **C1** Bridge: a UDP ASSOCIATE resolves hostnames inside its relay loop (`socks5.rs`), so one slow DNS lookup stalls every datagram of that association. Resolve in a separate task.
- **C3** Bridge: `wireguard.rs` prints "wrong endpoint" for every stray packet. Print it only with `TRACE_PACKETS`.
- **C4** App: `keep_connected` polls every second for a failed bridge part. `Bridge::wait` could make it event-driven.
- **C5** Bridge: the engine→tunnel channel is unbounded, so memory grows if UDP sends stall. A bounded channel would drop packets when full, since smoltcp can't wait for room; update the rule in `bridge/src/engine/CLAUDE.md`.

## Features

Roughly in priority order.

- **F3** Torrent details: choose which files to download.
- **F19** Torrent details: a peer list (it shows only counts now).
- **F4** Filter and search the torrent list.
- **F5** Open `.torrent` files from the OS, and drag and drop onto the window.
- **F6** System tray: close to tray, start on login.
- **F7** Auto-update and code-signed builds, for Windows.
  - What the user sees: the same Update button and Updates settings as on macOS (`src/updates.rs`, `ui/js/updates.js`).
  - What changes: `supported` in `src/updates.rs`, an update package and its `latest.json` entry in `release.yml`, a Windows certificate. The installer closes the app itself, so stop the torrents in the updater's `on_before_exit`.
  - Tests: update an installed copy of the previous release.
- **F8** Notify when a download finishes.
- **F9** Download folder per torrent in the Add dialog.
- **F10** WireGuard endpoints given as hostnames (refused at import now).
- **F11** Try port forwarding with other NAT-PMP providers; update the README's table.
- **F12** Speed schedule: other limits at set times.
- **F13** IPv6 through the tunnel (smoltcp panics sending from IPv6, so it needs care).

## Manual checks

To try in the running app; delete each once it passes.

- Start a torrent in the error state: it rechecks its files and resumes.
- Torrent icons: video, audio, disc image, book and other each show theirs; a magnet still fetching metadata shows the generic one.
- Magnet links, on each OS with another client installed: Settings shows that client until the button is pressed; then a link opens the Add dialog, with Clutch closed and running, and never a second Clutch.
- VPN mode: turn it off and restart ("VPN: Off"), then on and restart (it connects).
- Switch profile while a torrent runs: it pauses, then resumes. Delete the profile in use: torrents stay off. Cut the network: "Connecting…", then it reconnects.
- Add a magnet, then change Maximum peers while it loads: it still appears.
- Set a ratio limit below a finished torrent's ratio: it stops, and keeps seeding if started again.
- Remove: Cancel and Escape keep the torrent; unchecked keeps the files; checked deletes them but leaves other files in the folder.
- Categories: add, reject bad and duplicate names, remove; the Add dialog's category and subcategory pick the right folder on disk.
- Multi-select and sort: Ctrl+click, Shift+click, Shift+Up/Down and Ctrl+A select (Up/Down alone move the selection, Ctrl+Up/Down then Ctrl+Space add one); Start/Stop and Remove act on all of them; each sort order (speeds reorder live); the sort is remembered after a restart.
- Update on a Mac, from the first release with updates to the next one: the Update button appears, the download shows progress, Clutch restarts as the new version, the VPN reconnects on the same proxy port and torrents resume. Also with the VPN disconnected: checking says so and nothing goes out.
- Torrent list and details panel: narrow and wide windows, light and dark themes, keyboard selection, collapse remembered after restart.
- Details panel height: drag the handle on its top edge (and Up/Down when it's focused); resize the window smaller and larger: the header and tabs never scroll away, the list keeps some room, and the height comes back after a restart.
