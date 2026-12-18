#!/usr/bin/env bash
# A dev Recursion apart from the one in use: its own daemon and data (~/.recursion-dev, never
# ~/.recursion), a test project to open, and the UI at http://localhost:1421 joined to that daemon
# only (built into the page: it never falls back to another daemon). Ctrl+C stops both.
#
#   pnpm dev:isolated
#   pnpm dev:isolated --from issue     # first a copy of that chat (name or id), its logins too
set -euo pipefail
cd "$(dirname "$0")/.."

export RECURSION_HOME="${RECURSION_HOME:-$HOME/.recursion-dev}"
case "$RECURSION_HOME" in
  "$HOME/.recursion" | "$HOME/.recursion/") echo "RECURSION_HOME is the Recursion in use: pick another folder" >&2; exit 1 ;;
esac
PORT="${DEV_PORT:-1421}"
mkdir -p "$RECURSION_HOME/projects/demo"
from=""
[ "${1:-}" = "--from" ] && from="${2:?--from needs a chat name or id}"

cargo build -q -p recursiond
[ -n "$from" ] && python3 -I scripts/dev-from-chat.py "$from"
rm -f "$RECURSION_HOME/daemon.json"
target/debug/recursiond >"$RECURSION_HOME/daemon.log" 2>&1 &
daemon=$!
trap 'kill $daemon 2>/dev/null || true' EXIT INT TERM
for _ in $(seq 100); do
  [ -s "$RECURSION_HOME/daemon.json" ] && break
  kill -0 $daemon 2>/dev/null || { echo "the dev daemon stopped: see $RECURSION_HOME/daemon.log" >&2; exit 1; }
  sleep 0.2
done
[ -s "$RECURSION_HOME/daemon.json" ] || { echo "the dev daemon didn't start: see $RECURSION_HOME/daemon.log" >&2; exit 1; }
pair=$(python3 -c 'import json,sys; d=json.load(open(sys.argv[1])); print(str(d["port"]) + ":" + d["token"])' "$RECURSION_HOME/daemon.json")

echo "dev Recursion: http://localhost:$PORT  (data: $RECURSION_HOME, test project: $RECURSION_HOME/projects/demo)"
VITE_DEV_DAEMON="$pair" npx vite --port "$PORT" --strictPort
