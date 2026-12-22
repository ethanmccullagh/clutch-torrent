# Roadmap and issue tracker

The single place for open work: bugs, code improvements, planned features and manual checks.
GitHub issues aren't used. Finished work isn't kept here; git has it.

## Rules

1. **Add an entry** when you find a problem or plan a feature. IDs never change and are never
   reused: `B` bug, `C` code improvement or chore, `F` feature (the next ones are B7, C8, F18).
2. **When the work is done, delete the entry.** The user makes every commit, so don't commit:
   say which IDs the change finishes, so the user can put them in the commit message
   (`Fix B2: write keys.json atomically`). Git then keeps the history (`git log --grep B2`).
3. **When a feature ships, delete its plan.** Any rule it set up that the code must keep goes in
   the `CLAUDE.md` of the folder it applies to.

- **Severity** (bugs): High: an IP leak, exposure or data loss that is likely. Medium: data loss
  or a wrong result in a realistic case. Low: rare, or only an annoyance.
- **Feature status:** Idea → Planned (has a plan under [Feature plans](#feature-plans)) → In
  progress. Implement only once the plan is agreed.

## Bugs

| ID | Severity | Area | Issue | Fix idea | Status |
|---|---|---|---|---|---|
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
| C7 | Medium | Repo | Restructure for agent context: a small `CLAUDE.md` per folder instead of large project-wide files, minimal code comments, and big files split by topic. Plan in `RESTRUCTURE.md` (root). | Planned |

## Planned features

Priorities are a first guess, for you to reorder.

| ID | Priority | Feature | Why | Size | Status |
|---|---|---|---|---|---|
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
| F13 | Later | IPv6 through the tunnel | IPv6-only peers are skipped; smoltcp panics when sending from IPv6, so it needs care | L | Idea |

## Feature plans

None right now. Copy this template when a feature moves to Planned:

```markdown
### F<n>: <name>

- **The user sees:**
- **Changes:** (files and modules)
- **Stays the same:** (VPN mode, kill switch, anything else from CLAUDE.md it touches)
- **Tests:**
- **Open questions:**
```

## Manual checks

Things no test covers, to try in the running app. Delete a check once it passes; a failure becomes a bug.

- VPN mode: turn it off and restart, then turn it on and restart. The status bar should say "VPN: Off", then connect.
- Choose another profile while a torrent runs: the list says why torrents are off, then they resume on the new connection. Delete the profile in use: torrents stay off, the drop-down says "Choose a profile". Cut the network: the status bar shows Connecting… and it reconnects when the network is back.
- Add a magnet, then change Maximum peers while it loads: it still appears (no test covers the retry).
- Set a ratio limit below a finished torrent's ratio: it stops, and keeps seeding if started again.
- Make the bridge fail on its own: torrents stop and a message is shown. Hard to trigger by hand. If this is broken the screen is confusing, but the IP is not exposed (traffic has nowhere else to go).
- B6: Start a torrent in the error state.
- Categories (F15): in Settings → Categories, add Movies and TV Shows (Enter or Add), try a bad name (`a/b`) and a duplicate (`movies`), remove one; fold a category out and in (mouse, and Enter/Space on the row) and see its subfolders, or "No subcategories yet". In the Add dialog: no category row until there's a category; choose Movies, the subcategory field enables and suggests existing folders; type a new one (Dune), the "Saved in" line follows; a bad subcategory keeps the dialog open with a message. Add a magnet with only a category (several files: own folder) and one with a subcategory, and check the folders on disk and the details panel's Category row.
- Compact list (F16): in a narrow and a wide window (no sideways scroll; a long name and a long error end in an ellipsis, full text in the tooltip): each torrent shows the name, done of size (two-decimal percent, time left while downloading; size and uploaded when finished), the bar, and "Downloading from X peers"/"Seeding to X peers" with "S: … L: …" and the ratio at the right end; nothing on the status line moves as the counts change; the bar changes colour with the status (download, seed, pause, check, error); the ↓/↑ columns are centred on each torrent and line up under the strip's totals (also with a scrollbar); the strip stays while the list scrolls and hides with the list when Settings opens; a magnet still fetching metadata shows "Fetching metadata…" and "Magnetized transfer"; hover and selection show on tinted rows; select by click and by Tab + Enter/Space; open the details panel and collapse it (the tag sits over the list's bottom right); light and dark themes.
- Details panel (F14): select a torrent: its details show below the list and refresh every second; unselect it (click again) and the panel goes away. The header's button collapses the panel to a tag on the bottom right (the arrow flips) that expands it, and collapsed is remembered after a restart; switch tabs by click and with Left/Right (the settings page's tabs still work); select another torrent (the tab stays); remove the selected one while open; light and dark themes; a short window (list and panel scroll on their own) and a narrow one (the tab strip scrolls); Copy puts the info hash on the clipboard.
