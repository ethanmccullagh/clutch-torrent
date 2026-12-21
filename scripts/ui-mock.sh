#!/bin/sh
# Open the app's page in a browser with placeholder data instead of the backend, to look at
# layout and colours without running Clutch (no VPN, no torrents). A local server
# (desktop/mock/serve.py, needs python3) serves desktop/ui as it is on disk, with
# desktop/mock/mock.js added; the page reloads itself when a file changes (a stylesheet change
# applies in place). The app's files are not changed. Stop with Ctrl+C.
#
# Usage: scripts/ui-mock.sh [query]   e.g. scripts/ui-mock.sh 'theme=light&select'
#   theme=light (default dark), select (details panel open), empty (no torrents),
#   off (VPN disconnected). Port: MOCK_PORT (default 8137).
set -eu
cd "$(dirname "$0")/.."

port="${MOCK_PORT:-8137}"
python3 desktop/mock/serve.py "$PWD/desktop/ui" "$PWD/desktop/mock/mock.js" "$port" &
server=$!
trap 'kill "$server" 2>/dev/null' EXIT INT TERM

url="http://127.0.0.1:$port/${1:+?$1}"
sleep 0.5 # let it bind first
kill -0 "$server" 2>/dev/null || { echo "the server didn't start (port $port taken? set MOCK_PORT)" >&2; exit 1; }
echo "$url  (Ctrl+C to stop)"
if command -v xdg-open >/dev/null; then xdg-open "$url"
elif command -v open >/dev/null; then open "$url"
fi
wait "$server"
