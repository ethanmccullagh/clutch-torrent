# Clutch frontend

The app's page: plain HTML, JS and CSS, no npm and no bundler. Tauri serves this folder as is; `../tools/ui-mock/` shows it in a browser.

## Files

- `index.html`: the whole page, loading the scripts and stylesheets in order
- `js/theme.js`: sets `data-theme` on `<html>` before the first paint (not deferred)
- `js/core.js`: `invoke` from `window.__TAURI__` (`withGlobalTauri`), `$`
- `js/list.js`: the torrent list, selection (`selectedIds`), sort orders, status line, formatters
- `js/toolbar.js`: Start/Stop and Remove for the selected torrents
- `js/details.js`: the details panel, and the shared `element`, `icon` and `dropdown` helpers
- `js/sort.js`: the sort menu in the app bar
- `js/dialogs.js`: the snackbar, dialog close buttons
- `js/categories.js`: the Add flow's category dialog, file preview, Smart Sorting, `openAdd` (also for magnet links opened from the OS), `fileKind` and `FILE_ICONS` (also the list's icons, from `largestFile`)
- `js/settings.js`: the settings page, tabs, theme, proxy port, VPN mode, the magnet links button
- `js/torrent-settings.js`: the Torrents and Categories tabs, the Add dialog
- `js/profiles.js`: WireGuard profiles (VPN tab)
- `js/updates.js`: the Update button and dialog, the Updates settings, the automatic check
- `js/connection.js`: the status bar, `every`, and startup (runs last)
- `css/`: one stylesheet per part, in the order `index.html` loads them; `css/theme.css` holds the colour roles and shapes
- `theme/material-theme.json`: the Material Theme Builder export `css/theme.css` was copied from

## Rules

- Scripts are classic `<script defer>` files sharing one global scope, run in the order of `index.html`. Functions are hoisted only within their own file: anything a file runs while loading must be defined in it or an earlier file. Top-level names must be unique across files.
- Stylesheets cascade in load order: a rule that overrides another must be in the same or a later file.
- Colours only from the CSS variables in `css/theme.css`, never literal colours: there are light and dark themes. Material 3 roles and state layers, as `css/theme.css` describes.
- The CSP (`../tauri.conf.json`) forbids inline `<script>` and `style=` attributes; set CSS custom properties through the CSSOM (`style.setProperty`).
- Torrent entries from `list_torrents` are `TorrentView` in `../src/torrents/commands.rs`, camelCase. `status` is a key of `STATUS_LABELS` in `js/list.js`.
- Polls use `every` (the next run starts when the previous one ends), never `setInterval`, so calls held up by a connect or engine restart don't pile up.
- The list is rebuilt every second: keep focus and scroll positions across rebuilds, and act on `pointerdown` in it, never `click` (a click is lost when its row is replaced between press and release).
- Focus rings show only after a navigation key, until the next click (`data-keyboard` on `<html>`, `js/core.js`). A new focus style that isn't an `outline` needs its own `html:not([data-keyboard])` rule, like the drop-down's.
- Drop-downs use `dropdown()`, not `<select>`: the native macOS menu doesn't match the app.
- Smart Sorting guesses a torrent's kind from its name and files only. Never look it up online: that tells a metadata site what's being downloaded.
- Category names are checked here for the message, but the backend's `check_folder_name` is the real check.
