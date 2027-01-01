#!/usr/bin/env bash
# crates/recursion-cpui/vendor/: CPUI and the terminal's emulator as published, with our patches
# (`cpui-*.patch`, `alacritty-*.patch`): fetched once, checked, again when either changes.
set -euo pipefail
cd "$(dirname "$0")/.."
app=crates/recursion-cpui
# name, version, its sum, our patches' names
vendor() {
  local name=$1 version=$2 sum=$3 ours=$4 want tmp got p
  want="$version $(cat "$app/$ours"-*.patch | cksum)"
  [ "$(cat "$app/vendor/$name/.fetched" 2>/dev/null)" != "$want" ] || return 0
  tmp=$(mktemp -d)
  curl -fsSL -A recursion-dev "https://static.crates.io/crates/$name/$name-$version.crate" -o "$tmp/$name.crate"
  got=$( (sha256sum "$tmp/$name.crate" 2>/dev/null || shasum -a 256 "$tmp/$name.crate") | cut -d' ' -f1)
  [ "$got" = "$sum" ] || { echo "$name $version isn't the one expected ($got)" >&2; exit 1; }
  tar xzf "$tmp/$name.crate" -C "$tmp"
  for p in "$app/$ours"-*.patch; do patch -s -p1 -d "$tmp/$name-$version" <"$p"; done
  echo "$want" >"$tmp/$name-$version/.fetched"
  rm -rf "$app/vendor/$name"
  mkdir -p "$app/vendor"
  mv "$tmp/$name-$version" "$app/vendor/$name"
  rm -rf "$tmp"
}
vendor cpui 0.4.3 0b3466031864764c2d591821e232f716909dae43a9414613b539726e42946acc cpui
vendor alacritty_terminal 0.26.0 bda177466b9524d59f1b12f0dd30b68696788e9992a7e959021c4a0ed96fcf59 alacritty
