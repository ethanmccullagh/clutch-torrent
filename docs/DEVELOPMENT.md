# Development

How Clutch is built, run and tested. For what it is and how to use it, see [README.md](../README.md);
for how a packet travels through the tunnel, [PACKET_FLOW.md](PACKET_FLOW.md); for where the code
lives and the rules it follows, the `CLAUDE.md` in each folder (start with the root one). Bugs and
plans are in [ROADMAP.md](ROADMAP.md).

Clutch has two parts: the **bridge** (`bridge/`, crate `clutch-bridge`), a userspace WireGuard client that
exposes the tunnel as a local SOCKS5 proxy, and the **app** (the repo root, crate `clutch`), a Tauri
torrent client that sends all its traffic through the bridge. No root, no TUN device, no kernel
module: traffic is encrypted with [boringtun](https://github.com/cloudflare/boringtun) and routed
through a [smoltcp](https://github.com/smoltcp-rs/smoltcp) TCP/IP stack running entirely in-process.

## Running the bridge on its own

```sh
cargo run -p clutch-bridge -- path/to/wireguard.conf   # defaults to cachy3-CA-1208.conf
```

Then point any client at the SOCKS5 proxy `127.0.0.1:1080` (`--socks-port` changes it).

To accept incoming connections (seeding), pass `--forward`. The bridge asks the VPN server for a port, keeps the mapping alive, forwards incoming TCP to `127.0.0.1:<public port>`, and delivers incoming UDP through the client's SOCKS5 UDP association. Set the client's listen and announced port to the public port it prints:

```sh
cargo run -p clutch-bridge -- path/to/wireguard.conf --forward
```

Set `TRACE_PACKETS=1` to print every packet (and routine socket events).

## The app

The frontend in `ui/` is plain HTML, JS and CSS: there is no npm build step.

```sh
cargo tauri dev                                   # run it (needs tauri-cli: cargo install tauri-cli)
cargo build                                       # build only
NO_STRIP=true scripts/build.sh --bundles appimage  # AppImage (NO_STRIP: linuxdeploy's strip fails on Arch libraries)
scripts/ui-mock.sh                                # the UI in a browser with placeholder data, no backend
```

On Linux, the taskbar icon comes from an installed desktop entry, not from the app itself. For a dev build, install one (and remove it with `--uninstall`). A taskbar pin made while it's installed runs that dev build, not an installed AppImage:

```sh
scripts/install-desktop-entry.sh          # entry runs target/debug/clutch; pass another path to change
```

The app icons in `icons/` are generated from the logo, `ui/icons/clutch-logo.svg`; after changing it, run `cargo tauri icon ui/icons/clutch-logo.svg` (and delete the `android/` and `ios/` folders it also creates).

The app keeps `settings.json` (and `keys.json`, only if chosen) in its config folder, and the torrent list, `uploads.json` and `ratio-limit.json` in its data folder. Private keys go in the OS keyring under service `clutch`.

## Releases

A release is a Linux AppImage, a Windows installer (`.exe`, for the current user) and a universal macOS `.dmg` (Apple Silicon and Intel) with its update package. All three are built on a Mac with Docker running:

```sh
git tag v0.8.0                # on the commit to release
scripts/release-build.sh      # into target/release-files/v0.8.0
scripts/release-publish.sh    # pushes the tag and creates the GitHub release
```

`release-build.sh` builds the tag's commit, not the working folder. Name platforms to build only those (`scripts/release-build.sh macos`), for example to repeat one that failed; on Linux it leaves macOS out. Linux and Windows build in Docker (`scripts/release/Dockerfile`), and macOS directly on the Mac, since Apple's tools don't run in Docker. The first run is slow; later ones reuse the images and the compiled dependencies, which stay in Docker volumes named `clutch-release-*`. Building for Windows downloads Microsoft's SDK, which accepts [its licence](https://go.microsoft.com/fwlink/?LinkId=2086102).

The Mac needs the Developer ID Application certificate in its login keychain, the Xcode command line tools, `cargo-tauri` and the [GitHub CLI](https://cli.github.com), signed in with `gh auth login`. The first macOS build asks for the Apple ID, its app-specific password and the update key (see below), and keeps them in the login keychain as `clutch-release`.

The Windows installer is unsigned, so Windows warns on first launch. There is no `.msi`: it can only be built on Windows.

### Building on GitHub instead

`.github/workflows/release.yml` builds the same files and an `.msi`, more slowly. It only runs by hand (Actions → Release → Run workflow): on a branch it keeps the files as downloadable artifacts, and on a tag it also publishes the release. Its **Build only macOS** box skips Linux and Windows. The workflow downloads a fixed version of the Tauri CLI; to update it, change `VERSION` in its "Install the Tauri CLI" step, and `tauri_cli` in `scripts/release-build.sh`.

On GitHub, the macOS build is signed with a Developer ID Application certificate and notarized by Apple when these repository secrets are set (Settings → Secrets and variables → Actions). With none of them it is unsigned; with only some, it fails and names the missing ones.

| Secret | Value |
|---|---|
| `APPLE_CERTIFICATE` | the certificate and its private key, exported as a `.p12` and base64-encoded |
| `APPLE_CERTIFICATE_PASSWORD` | the password of the `.p12` |
| `APPLE_ID` | the Apple developer account's email |
| `APPLE_PASSWORD` | an app-specific password for that account, not its normal password |
| `APPLE_TEAM_ID` | the developer team's ID |

### Updates

Clutch on macOS updates itself: it reads `latest.json` from the latest GitHub release, and installs the `.app.tar.gz` it points to if the signature matches the `pubkey` in `tauri.conf.json`. `release-build.sh` makes the package and `release-publish.sh` the `latest.json`. Pre-releases aren't offered, and Clutch 0.5.0 and older can't update themselves.

The signature needs the update key, the private half of that `pubkey` (it has no password). It is separate from Apple's certificate. On GitHub it is the secret `TAURI_SIGNING_PRIVATE_KEY`: a run on a tag fails without it, and a run on a branch only skips the update package. Keep a copy outside GitHub, which never shows a secret again, and outside the Mac's keychain: without it, installed copies can't be updated any more, only replaced by hand.

Versions come from git tags: a release uses its tag, and `scripts/build.sh` (test builds and runs on a branch) the most recent one. Build with it rather than `cargo tauri build`, which leaves the placeholder 0.0.0 from `tauri.conf.json`, so that Clutch would offer an "update" to any release.

## Tests

```sh
cargo test                  # the app
cargo test -p clutch-bridge # the bridge
```

Tests read the WireGuard config from `$WG_CONFIG_PATH`, falling back to `cachy3-CA-1208.conf` in the repo root, and need network access. They share one tunnel and run one at a time, because parallel WireGuard sessions with the same key break each other. Don't run them while the app is running, and run the two suites one after the other.

## librqbit submodule

Clutch builds librqbit from `vendor/rqbit`, a git submodule (a fork of [rqbit](https://github.com/ikatson/rqbit) carrying the SOCKS5 UDP changes that send UDP trackers and the DHT through the VPN). The root `Cargo.toml` points Cargo at it with `[patch.crates-io]`. This repo stores only which rqbit commit to use, not its files.

Clone with the submodule:

```sh
git clone --recursive <clutch-url>
# or, in an existing clone:
git submodule update --init
```

To commit a change to librqbit, commit and push it in the submodule first, then record the new commit here:

```sh
cd vendor/rqbit
git switch socks5-udp-trackers   # the submodule is often on a detached commit; commit on the branch
git add -A && git commit -m "..."
git push

cd ../..
git add vendor/rqbit             # records the new rqbit commit
git commit -m "Update librqbit"
git push
```

Push the submodule before this repo: a recorded commit that only exists on your machine can't be fetched by anyone else. Optional settings that help:

```sh
git config push.recurseSubmodules check   # refuse to push if the submodule commit isn't pushed
git config submodule.recurse true         # pull/checkout also update vendor/rqbit
git config status.submoduleSummary true   # git status lists the rqbit commits that changed
```

`git status` shows `vendor/rqbit (modified content)` for uncommitted edits inside it (not recorded by a commit here) and `vendor/rqbit (new commits)` when it's on a different commit than the one recorded.
