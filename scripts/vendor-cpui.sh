#!/usr/bin/env bash
# crates/recursion-cpui/vendor/cpui: CPUI as published, with our patches: fetched once, checked, again when either changes.
set -euo pipefail
cd "$(dirname "$0")/.."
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
