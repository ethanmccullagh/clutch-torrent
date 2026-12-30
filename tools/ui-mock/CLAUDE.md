# UI mock

Shows `../../ui/` in a plain browser with placeholder data instead of the Tauri backend, to check layout and colours without running Clutch. Not part of the app (Tauri bundles only `ui/`). Run it with `scripts/ui-mock.sh [query]`.

## Files

- `serve.py`: serves `../../ui/` from disk, adding `mock.js` before `js/theme.js` in `index.html`; every response carries `X-Mtime`
- `mock.js`: a fake `window.__TAURI__.core.invoke` with placeholder torrents, settings and status, and the auto-reload

## Rules

- Query parameters: `theme=light` (default dark), `select` (details panel on the first torrent; with `collapsed`, collapsed, which stays saved in that browser), `settings` (with `tab=vpn`, `torrents` or `categories`), `add` (the Add dialog), `remove` (the Remove dialog on the first torrent), `multi` (the first three torrents selected), `sort` (the sort menu open), `empty` (no torrents), `off` (VPN disconnected), `update` (an update is available), `noupdates` (a system without in-app updates), `magnet` (opened from a magnet link; give one as its value, or get an example).
- `mock.js` is wrapped in a block: classic scripts share one global scope, and `js/list.js` declares `torrents` too.
- Auto-reload polls the `X-Mtime` of `index.html` and every script and stylesheet the page loads, once a second: a changed stylesheet is swapped in place, anything else reloads the page.
- A new backend command the page calls needs a fake in `mock.js`, or the mock throws "isn't available in the mockup".
