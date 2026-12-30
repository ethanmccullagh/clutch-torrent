# Sourced by release-build.sh and release-publish.sh, from the repo root.
repo=ethanmccullagh/clutch-torrent

die() {
  echo "error: $*" >&2
  exit 1
}

tag=${TAG:-$(git describe --tags --abbrev=0 --match 'v[0-9]*')}
version=${tag#v}
out=$PWD/target/release-files/$tag

# The id of the key in a base64 minisign file (a .sig or public key), from its second line.
minisign_key_id() { base64 --decode | sed -n 2p | base64 --decode | head -c 10 | tail -c 8 | od -An -tx1; }
