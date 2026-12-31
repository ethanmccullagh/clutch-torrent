# Clutch app backend (crate `clutch`)

Tauri backend: VPN profiles, the bridge, settings, and the torrent engine. Frontend: `../ui/`; config and icons: the root note.

## Files

- `main.rs`: `AppState`, startup, `blocking`, the list of Tauri commands
- `settings.rs`: `Settings` (settings.json), `write_atomically`, settings commands
- `vpn.rs`: `BridgeSlot`, connect/disconnect, `keep_connected`, `Status` for the status bar
- `profiles.rs`: WireGuard profiles and their keys, import/delete commands
- `updates.rs`: checks GitHub for a new release, installs it and restarts (macOS and the Linux AppImage)
- `magnet.rs`: magnet links from the OS for the Add dialog (with a notification), and making Clutch their default app (per OS)
- `uploads.rs`: all-time upload totals (`uploads.json`), the ratio limit (`ratio-limit.json`)
- `torrents.rs` + `torrents/`: the librqbit engine (rules: `torrents/CLAUDE.md`)

## Rules

- VPN mode (settings.json `vpnMode`, on by default; read once at startup, so one run never switches): on, torrents only ever run through the bridge; off, no bridge and no proxy port, and the engine runs directly. Unreadable settings count as on, with nothing running: never fall back to defaults or to `Route::Direct`.
- Kill switch (VPN mode): the app binds the SOCKS5 port (settings.json, default 1080) once at startup as a `ProxyPort` (`bridge/CLAUDE.md`) in `BridgeSlot`, and holds it until exit (an update's restart lets go just before, with the engine stopped, or the new process couldn't bind it). Start and stop the bridge only through it. Never point anything at a proxy port the app doesn't hold.
- `disconnect` stops torrents before the bridge, so trackers can still be told.
- `keep_connected` reconnects with backoff (2 s doubling to 60 s) after a failed connect or a part of the bridge failing, with the chosen profile; with none chosen it waits. Choosing a profile or port forwarding reconnects at once.
- Startup takes the bridge lock before `AppState` is managed and before the auto-connect task runs, so the page's first `bridge_status` waits for the result.
- settings.json: `Settings::load` errors on an unreadable file, never defaults (no profiles means the real IP, and the next save would overwrite it). Change it only with `Settings::update`, which serialises load, change and save. Every saved file uses `write_atomically` (mode 0600, no half files).
- Private keys: the OS keyring (service `clutch`, account = profile id), or `keys.json` if the user chooses it when no keyring runs. Keyring calls can block on an unlock prompt: run them with `blocking`. Delete the key before the profile, so no key is left without one.
- Updates: in VPN mode the check and the download go through the proxy port like everything else, never around it. An update must be signed with the private half of `tauri.conf.json`'s `pubkey` (docs/DEVELOPMENT.md): changing that key strands every installed copy.
- The app's version is `app.package_info().version`, not `CARGO_PKG_VERSION`: `scripts/build.sh` sets it from the git tag.
- One Clutch at a time (`tauri-plugin-single-instance`, the first plugin): a second would make its own WireGuard handshake and break the first one's tunnel. It hands its arguments (a magnet link on Windows and Linux) to the running one and exits. Only arguments: on Linux `magnet::token_to_args` first moves the Wayland focus token there, or the running one couldn't take focus.
- Magnet links: Clutch never makes itself their default app except from the Settings button (`make_magnet_default`). So `magnet` isn't in a `deep-link` plugin config, which would make the Windows installer take it over; macOS lists it in `../Info.plist` at rank Alternate. Links are only ever filled into the Add dialog, never added unasked: any web page can open one.
- The window is built in `main` so the saved theme is set (`__CLUTCH_THEME__`) before any page script runs.
- librqbit counts uploads only while a torrent is live, from 0 after a pause or restart: totals are kept by info hash in `uploads.json`. Only `uploads::track` (one task, every second, not the page: its timers slow down while hidden) records them. A torrent stopped at the ratio limit is stopped once; started again by the user, it keeps seeding until the limit changes.

## Tests

`cargo test`. The `torrents::tests` use the real VPN; the rest run without network or behind a refusing proxy.
