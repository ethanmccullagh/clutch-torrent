# scripts

Developer scripts, run from anywhere (they `cd` to the repo root). Usage is in each script's header.

- `build.sh`: `cargo tauri build` with the version of the most recent release tag; `release-build.sh` and the release workflow use it too
- `release-build.sh`: builds a tag's release files into `target/release-files/<tag>`: Linux and Windows in Docker, macOS on the Mac itself
- `release-publish.sh`: puts those files and `latest.json` on GitHub as a release
- `release/`: their parts: `Dockerfile` (one image per platform), `common.sh`, `macos-keys.sh` (signing keys, from the login keychain)
- `install-desktop-entry.sh`: installs `clutch.desktop` and icons for a dev build, so Wayland desktops show the taskbar icon (it matches the app ID `clutch`); `--uninstall` removes them. It points at one binary (default `target/debug/clutch`): a pinned taskbar entry runs that binary, not an installed AppImage, so remove it when using a release build.
- `ui-mock.sh`: serves the UI with placeholder data (see `tools/ui-mock/CLAUDE.md`).

## Releases

- The release scripts run on macOS's own bash 3.2 and BSD tools: no `mapfile`, `${x,,}` or GNU-only flags.
- A release needs every file, `latest.json` included: installed Macs and AppImage updaters read only the latest release.
- `release-publish.sh` and the workflow's `release` job name the files and write `latest.json` the same way: change both.
- The release workflow must not run on tag pushes: `release-publish.sh` pushes the tag, and both would publish it.
