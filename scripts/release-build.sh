#!/bin/bash
# Builds a release on this computer: Linux and Windows in Docker, macOS directly (only on a Mac).
# The files land in target/release-files/<tag>; scripts/release-publish.sh puts them on GitHub.
#
# Usage: scripts/release-build.sh [linux] [windows] [macos]   (default: all this computer can build)
#        TAG=v0.7.0 scripts/release-build.sh                   (default: the most recent tag)
#
# It builds the tag's own commit, from a separate copy, so uncommitted changes never get in.
set -euo pipefail
cd "$(dirname "$0")/.."
root=$PWD
. scripts/release/common.sh

tauri_cli=2.13.1 # the Docker images' version
work=$root/target/release-work
src=$work/src

if [[ $# == 0 ]]; then
  set -- linux windows
  if [[ $(uname) == Darwin ]]; then set -- macos "$@"; fi # first, as it may ask for the keys
fi
for platform in "$@"; do
  case $platform in
    linux | windows) docker info > /dev/null 2>&1 || die "Docker isn't running. Start it and try again." ;;
    macos) [[ $(uname) == Darwin ]] || die "The macOS app can only be built on a Mac." ;;
    *) die "Unknown platform: $platform (use linux, windows or macos)" ;;
  esac
done

# A clone of its own, updated in place, so cargo sees which files changed since the last release.
checkout() {
  git rev-parse -q --verify "$tag^{commit}" > /dev/null || die "There is no tag $tag here."
  [[ -d $src/.git ]] || git clone -q --no-checkout "$root" "$src"
  git -C "$src" fetch -q --force --tags origin
  git -C "$src" checkout -q --force "$tag"
  local rqbit
  rqbit=$(git -C "$src" rev-parse "$tag:vendor/rqbit")
  git -C vendor/rqbit cat-file -e "$rqbit^{commit}" 2> /dev/null ||
    die "vendor/rqbit doesn't have the commit $tag needs. Run: git submodule update --init"
  git -C "$src" config submodule.vendor/rqbit.url "$root/vendor/rqbit"
  git -C "$src" -c protocol.file.allow=always submodule --quiet update --init --force
}

build_in_docker() { # platform, docker --platform or "", build command
  local platform=$1 arch=$2 command=$3 image=clutch-release-$1
  docker build ${arch:+--platform "$arch"} --target "$platform" --tag "$image" \
    --build-arg "RUST_VERSION=$rust" --build-arg "TAURI_CLI_VERSION=$tauri_cli" \
    scripts/release
  # The volumes keep compiled dependencies for the next release.
  docker run --rm ${arch:+--platform "$arch"} \
    -v "$src:/src:ro" -v "$out:/out" \
    -v "$image-target:/target" -v "$image-registry:/root/.cargo/registry" \
    -e CARGO_TARGET_DIR=/target -e "GITHUB_REF=refs/tags/$tag" -e "OWNER=$(id -u):$(id -g)" \
    "$image" bash -euc "
      rm -rf /target/release/bundle /target/*/release/bundle
      cp -a /src /work && cd /work
      $command
      chown \"\$OWNER\" /out/*"
}

build_linux() {
  # UPDATE_INFORMATION is embedded in the AppImage for updaters such as Gear Lever, and makes the
  # .zsync, which appimagetool writes to the working directory.
  # shellcheck disable=SC2016
  build_in_docker linux linux/amd64 '
    export UPDATE_INFORMATION="gh-releases-zsync|'"${repo%/*}|${repo#*/}"'|latest|Clutch_*_amd64.AppImage.zsync"
    scripts/build.sh --bundles appimage
    cp /target/release/bundle/appimage/*.AppImage *.AppImage.zsync /out/'
}

build_windows() {
  build_in_docker windows "" '
    scripts/build.sh --runner cargo-xwin --target x86_64-pc-windows-msvc --bundles nsis
    cp /target/x86_64-pc-windows-msvc/release/bundle/nsis/*-setup.exe /out/'
}

build_macos() {
  . "$root/scripts/release/macos-keys.sh"
  rustup target add aarch64-apple-darwin x86_64-apple-darwin
  local target=$work/macos-target
  local bundle=$target/universal-apple-darwin/release/bundle
  rm -rf "$bundle"
  (
    cd "$src"
    CARGO_TARGET_DIR=$target GITHUB_REF=refs/tags/$tag scripts/build.sh \
      --bundles app,dmg --target universal-apple-darwin \
      --config '{"bundle": {"createUpdaterArtifacts": true}}'
  )
  check_macos "$bundle"
  cp "$bundle"/dmg/*.dmg "$out/"
  cp "$bundle/macos/Clutch.app.tar.gz" "$out/Clutch_${version}_universal.app.tar.gz"
  cp "$bundle/macos/Clutch.app.tar.gz.sig" "$out/Clutch_${version}_universal.app.tar.gz.sig"
}

# Tauri only warns about a failed staple (a first launch offline is then blocked) and about an
# update key that isn't the one in tauri.conf.json (installed copies then refuse the update).
check_macos() {
  local bundle=$1 tmp expected
  expected=$(sed -n 's/.*"pubkey": *"\([^"]*\)".*/\1/p' "$src/tauri.conf.json" | minisign_key_id)
  [[ $(minisign_key_id < "$bundle/macos/Clutch.app.tar.gz.sig") == "$expected" ]] ||
    die "The update key doesn't match the pubkey in tauri.conf.json. $forget_keys"
  tmp=$(mktemp -d)
  tar -xzf "$bundle/macos/Clutch.app.tar.gz" -C "$tmp"
  hdiutil attach -quiet -nobrowse -readonly -mountpoint "$tmp/dmg" "$bundle"/dmg/*.dmg
  local app ok=true
  for app in "$tmp/Clutch.app" "$tmp/dmg/Clutch.app"; do
    codesign --verify --deep --strict "$app" && xcrun stapler validate -q "$app" || ok=false
  done
  hdiutil detach -quiet "$tmp/dmg"
  rm -rf "$tmp"
  $ok || die "The macOS app isn't signed and notarized properly."
}

mkdir -p "$out"
checkout
# One Rust version for every platform: this computer's.
rust=$(rustc --version | cut -d' ' -f2)
for platform in "$@"; do
  echo "== Building $platform ($tag)"
  "build_$platform"
done
echo
echo "Built in $out:"
ls "$out"
echo "When every platform is there, publish with: scripts/release-publish.sh"
