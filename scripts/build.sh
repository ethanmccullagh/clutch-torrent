#!/bin/sh
# `cargo tauri build` with the version of the most recent release tag (v0.5.0 -> 0.5.0), so the
# app and the file names show it. In a release build on GitHub, that is the tag being released.
#
# Usage: scripts/build.sh [cargo tauri build options]   e.g. scripts/build.sh --bundles app,dmg
set -eu
cd "$(dirname "$0")/.."

case "${GITHUB_REF:-}" in
  refs/tags/v*) tag=${GITHUB_REF#refs/tags/} ;;
  *) tag=$(git describe --tags --abbrev=0 --match 'v[0-9]*') || {
    echo "no release tag found: run git fetch --tags" >&2
    exit 1
  } ;;
esac
echo "Building Clutch ${tag#v}"

# Keep Cargo.toml on the same version; cargo then updates Cargo.lock during the build.
if ! grep -q "^version = \"${tag#v}\"" Cargo.toml; then
  sed -i.bak "s/^version = .*/version = \"${tag#v}\"/" Cargo.toml
  rm Cargo.toml.bak
fi

exec cargo tauri build "$@" --config "{\"version\": \"${tag#v}\"}"
