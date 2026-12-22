# Clutch app backend (crate `clutch`)

Tauri backend: VPN profiles, the bridge, settings, and the torrent engine. Frontend: `../ui/`.

## Files

- `tauri.conf.json`: window (`"create": false`), CSP, bundling; `capabilities/`: the frontend's permissions
- `icons/`: generated from `../ui/icons/clutch-logo.svg` (see docs/DEVELOPMENT.md)
- `src/main.rs`: `AppState`, startup, `blocking`, the list of Tauri commands
- `src/settings.rs`: `Settings` (settings.json), `write_atomically`, settings commands
- `src/vpn.rs`: `BridgeSlot`, connect/disconnect, `keep_connected`, `Status` for the status bar
- `src/profiles.rs`: WireGuard profiles and their keys, import/delete commands
- `src/uploads.rs`: all-time upload totals (`uploads.json`), the ratio limit (`ratio-limit.json`)
- `src/torrents.rs` + `src/torrents/`: the librqbit engine (rules: `src/torrents/CLAUDE.md`)

## Rules

- VPN mode (settings.json `vpnMode`, on by default; read once at startup, so one run never switches): on, torrents only ever run through the bridge; off, no bridge and no proxy port, and the engine runs directly. Unreadable settings count as on, with nothing running: never fall back to defaults or to `Route::Direct`.
- Kill switch (VPN mode): the app binds the SOCKS5 port (settings.json, default 1080) once at startup and holds it until exit. Exactly one of the bridge's SOCKS5 server and `native::refuse_connections` accepts on it at a time (`BridgeSlot`). Never point anything at a proxy port the app doesn't hold.
- `vpn::connect` runs `Bridge::start` in its own task, so a malformed config's panic becomes an error. `disconnect` stops torrents before the bridge, so trackers can still be told.
- `keep_connected` reconnects with backoff (2 s doubling to 60 s) after a failed connect or a part of the bridge failing, with the chosen profile; with none chosen it waits. Choosing a profile or port forwarding reconnects at once.
- Startup takes the bridge lock before `AppState` is managed and before the auto-connect task runs, so the page's first `bridge_status` waits for the result.
- settings.json: `Settings::load` errors on an unreadable file, never defaults (no profiles means the real IP, and the next save would overwrite it). Change it only with `Settings::update`, which serialises load, change and save. Every saved file uses `write_atomically` (mode 0600, no half files).
- Private keys: the OS keyring (service `clutch`, account = profile id), or `keys.json` if the user chooses it when no keyring runs. Keyring calls can block on an unlock prompt: run them with `blocking`. Delete the key before the profile, so no key is left without one.
- The window is built in `main` so the saved theme is set (`__CLUTCH_THEME__`) before any page script runs.
- librqbit counts uploads only while a torrent is live, from 0 after a pause or restart: totals are kept by info hash in `uploads.json`. Only `uploads::track` (one task, every second, not the page: its timers slow down while hidden) records them. A torrent stopped at the ratio limit is stopped once; started again by the user, it keeps seeding until the limit changes.

## Tests

`cargo test -p clutch`. The `torrents::tests` use the real VPN; the rest run without network or behind a refusing proxy.
