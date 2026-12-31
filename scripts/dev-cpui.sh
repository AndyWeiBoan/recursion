#!/usr/bin/env bash
# The CPUI chat window (crates/recursion-cpui, issue #73) with a daemon and data of its own
# (~/.recursion-dev-cpui, never ~/.recursion). Built and opened again on every save of its code.
# Closing the window, or Ctrl+C, stops both.
#
#   pnpm dev:cpui
#   pnpm dev:cpui --from dev     # first a copy of that chat (name or id) and its logins: its
#                                # agents are real, what is sent to them is answered and paid for
set -euo pipefail
cd "$(dirname "$0")/.."

export RECURSION_HOME="${RECURSION_HOME:-$HOME/.recursion-dev-cpui}"
case "$RECURSION_HOME" in
  "$HOME/.recursion" | "$HOME/.recursion/") echo "RECURSION_HOME is the Recursion in use: pick another folder" >&2; exit 1 ;;
esac
mkdir -p "$RECURSION_HOME/projects/demo"
# One at a time: a second daemon on the same data would take it from the first.
if ps -p "$(sed -n 's/.*"pid": *\([0-9]*\).*/\1/p' "$RECURSION_HOME/daemon.json" 2>/dev/null | head -1)" -o command= 2>/dev/null | grep -q recursiond; then
  echo "the dev Recursion is open already (data: $RECURSION_HOME)" >&2; exit 1
fi
from=""
[ "${1:-}" = "--from" ] && from="${2:?--from needs a chat name or id}"

app=crates/recursion-cpui
bash scripts/vendor-cpui.sh
bin=$app/target/debug/recursion-cpui
# Its documents are drawn by a small program of its own (Blitz), its web pages by another (the
# system's WebKit), begun by the window.
build() {
  cargo build -q --manifest-path crates/recursion-doc/Cargo.toml || return
  [ "$(uname)" = Darwin ] || cargo build -q --manifest-path crates/recursion-web/Cargo.toml || return
  # What the microphone beside send runs.
  cargo build -q --manifest-path tools/recursion-stt/Cargo.toml || return
  cargo build -q --manifest-path "$app/Cargo.toml"
}
build
cargo build -q -p recursiond
[ -n "$from" ] && python3 -I scripts/dev-from-chat.py "$from"
rm -f "$RECURSION_HOME/daemon.json"
target/debug/recursiond >"$RECURSION_HOME/daemon.log" 2>&1 &
daemon=$!
window=""
trap 'kill $window $daemon 2>/dev/null || true' EXIT INT TERM
for _ in $(seq 100); do
  [ -s "$RECURSION_HOME/daemon.json" ] && break
  kill -0 $daemon 2>/dev/null || { echo "the dev daemon stopped: see $RECURSION_HOME/daemon.log" >&2; exit 1; }
  sleep 0.2
done
[ -s "$RECURSION_HOME/daemon.json" ] || { echo "the dev daemon didn't start: see $RECURSION_HOME/daemon.log" >&2; exit 1; }

echo "dev CPUI window (data: $RECURSION_HOME). Its code is watched: $app/src"
stamp=$(mktemp)
"$bin" &
window=$!
while kill -0 $window 2>/dev/null; do
  sleep 0.5
  [ -n "$(find "$app/src" "$app/Cargo.toml" crates/recursion-doc/src crates/recursion-web/src -newer "$stamp" -print -quit)" ] || continue
  touch "$stamp"
  # One that doesn't build leaves the window that did.
  if build; then
    kill $window 2>/dev/null || true
    wait $window 2>/dev/null || true
    "$bin" &
    window=$!
    echo "opened again"
  fi
done
rm -f "$stamp"
