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
from=""
[ "${1:-}" = "--from" ] && from="${2:?--from needs a chat name or id}"

# CPUI as published, with our patches: fetched once, checked, again when either changes.
app=crates/recursion-cpui
version=0.4.3
sum=0b3466031864764c2d591821e232f716909dae43a9414613b539726e42946acc
want="$version $(cat "$app"/cpui-*.patch | cksum)"
if [ "$(cat "$app/vendor/cpui/.fetched" 2>/dev/null)" != "$want" ]; then
  tmp=$(mktemp -d)
  curl -fsSL -A recursion-dev "https://static.crates.io/crates/cpui/cpui-$version.crate" -o "$tmp/cpui.crate"
  got=$( (sha256sum "$tmp/cpui.crate" 2>/dev/null || shasum -a 256 "$tmp/cpui.crate") | cut -d' ' -f1)
  [ "$got" = "$sum" ] || { echo "cpui $version isn't the one expected ($got)" >&2; exit 1; }
  tar xzf "$tmp/cpui.crate" -C "$tmp"
  for p in "$app"/cpui-*.patch; do patch -s -p1 -d "$tmp/cpui-$version" <"$p"; done
  echo "$want" >"$tmp/cpui-$version/.fetched"
  rm -rf "$app/vendor/cpui"
  mkdir -p "$app/vendor"
  mv "$tmp/cpui-$version" "$app/vendor/cpui"
  rm -rf "$tmp"
fi

bin=$app/target/debug/recursion-cpui
# Its documents are drawn by a small program of its own (Blitz), begun by the window.
build() {
  cargo build -q --manifest-path crates/recursion-doc/Cargo.toml || return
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
  [ -n "$(find "$app/src" "$app/Cargo.toml" crates/recursion-doc/src -newer "$stamp" -print -quit)" ] || continue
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
