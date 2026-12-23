# scripts

Developer scripts, run from anywhere (they `cd` to the repo root). Usage is in each script's header.

- `build.sh`: `cargo tauri build` with the version of the most recent release tag; the release workflow uses it too
- `install-desktop-entry.sh`: installs `clutch.desktop` and icons for a dev build, so Wayland desktops show the taskbar icon (it matches the app ID `clutch`); `--uninstall` removes them. It points at one binary (default `target/debug/clutch`): a pinned taskbar entry runs that binary, not an installed AppImage, so remove it when using a release build.
- `ui-mock.sh`: serves the UI with placeholder data (see `tools/ui-mock/CLAUDE.md`).
