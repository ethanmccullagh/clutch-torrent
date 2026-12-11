# Code reviews

Findings from code reviews and what happened to them. Newest first.

## 2026-12-10: `/code-review high` of the `torrent-settings` branch

Covered `1112b13` (torrent settings page). Found 9 issues. All are fixed.

| # | Issue | Status |
|---|---|---|
| 1 | Unreadable `settings.json` fell back to defaults and dropped VPN profiles, so torrents could run directly from the real IP | Fixed in `33f72bd`, which made it VPN mode: unreadable settings count as VPN on, with nothing running and the file left alone. Settings are written atomically |
| 2 | The ratio limit skipped torrents already over it (limit set before the VPN connected, or over the limit while still downloading at restart) | Fixed in `df2b309`: stopped torrents are recorded in `ratio-limit.json` |
| 3 | A magnet link still fetching metadata during an engine restart reported success but never showed up | Fixed in `df2b309`: added again to the new session (error if VPN mode is off) |
| 4 | After a failed engine restart, changing a setting didn't retry; only reopening Clutch did | Fixed in `df2b309`: any torrent setting change retries |
| 5 | Each click on a number field's arrows (e.g. Maximum peers) restarted the engine | Fixed in `df2b309`: saves 0.8 s after the last change, or on leaving Settings |
| 6 | A change could be reported as failed when it had been saved | Fixed in `df2b309`: says the settings were saved but the engine had a problem |
| 7 | Status bar showed "DHT: 0" instead of "off" before the VPN connected | Fixed in `df2b309` |
| 8 | A hand-edited ratio limit wasn't clamped | Fixed in `df2b309`: kept between 0.1 and 100 |
| 9 | The download folder field could show a folder that wasn't saved | Fixed in `df2b309`: reverts to the saved one |
| – | Found along the way: crash at startup with no Downloads folder configured | Fixed in `df2b309`: uses `~/Downloads` |

The app tests passed afterwards (21, including the real-VPN ones).

### Not yet checked in the running app

- [ ] VPN mode: turn it off, restart, then on, restart. Status bar should say "VPN: Off", then connect.
- [ ] Disconnect the VPN with a torrent running: the list is replaced by a message saying why torrents are off.
- [ ] Add a magnet, then change Maximum peers while it loads: it still appears (#3, no test covers the retry).
- [ ] Set a ratio limit below a finished torrent's ratio: it stops, and keeps seeding if started again (#2).
- [ ] The bridge failing on its own stops torrents and shows a message. Hard to trigger by hand; if broken, the screen is confusing but the IP is not exposed (traffic has nowhere else to go).

### Still to do

- [ ] VPN mode (`33f72bd`) and the fixes (`df2b309`) came after this review: run `/code-review high` again before merging into `main`.

## 2026-12-09: `/ponytail-review` of `483fa37` (start/stop button)

Stopped partway; no full report was written.

| # | Issue | Status |
|---|---|---|
| 1 | Rows are rebuilt every second and focus went back to the row, so a keyboard user on a row's Remove button lost focus within a second | No longer applies: Start, Stop and Remove are now toolbar buttons outside the rebuilt rows |
| – | First reported as "pausing a torrent in the error state fails" | Not a bug: Stop is disabled for torrents in the error state |

Left unchecked: whether Start (unpause) works on a torrent in the error state.
