#!/bin/bash
# Publishes what scripts/release-build.sh built as a GitHub release, and pushes the tag if needed.
# Needs the GitHub CLI, signed in once with: gh auth login
#
# Usage: scripts/release-publish.sh            (the most recent tag)
#        TAG=v0.7.0 scripts/release-publish.sh
set -euo pipefail
cd "$(dirname "$0")/.."
. scripts/release/common.sh

package=Clutch_${version}_universal.app.tar.gz
files=(
  "Clutch_${version}_amd64.AppImage"
  "Clutch_${version}_amd64.AppImage.zsync"
  "Clutch_${version}_x64-setup.exe"
  "Clutch_${version}_universal.dmg"
  "$package"
)

command -v gh > /dev/null || die "The GitHub CLI isn't installed (https://cli.github.com)."
# All of them: installed copies look for updates in the latest release only.
for file in "${files[@]}" "$package.sig"; do
  [[ -s $out/$file ]] || die "$file is missing. Build it with scripts/release-build.sh"
done
if gh release view "$tag" --repo "$repo" > /dev/null 2>&1; then
  die "$tag is already published: https://github.com/$repo/releases/tag/$tag"
fi

git push origin "refs/tags/$tag"

# What installed copies read (tauri.conf.json's updater endpoint).
url=https://github.com/$repo/releases/download/$tag/$package
signature=$(tr -d '\n' < "$out/$package.sig")
platform="{\"url\": \"$url\", \"signature\": \"$signature\"}"
echo "{\"version\": \"$version\", \"platforms\": {\"darwin-aarch64\": $platform, \"darwin-x86_64\": $platform}}" \
  > "$out/latest.json"

cd "$out"
gh release create "$tag" "${files[@]}" latest.json --repo "$repo" --verify-tag --generate-notes
