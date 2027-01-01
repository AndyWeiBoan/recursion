#!/usr/bin/env bash
# The window for a browser (crates/recursion-cpui as WebAssembly) into target/web/, by names that change
# with what is in them. Needs a Rust with wasm32-unknown-unknown and wasm-bindgen of Cargo.lock's version.
#
#   bash scripts/build-web.sh           # as released
#   bash scripts/build-web.sh --quick   # larger and slower, built in far less time
set -euo pipefail
cd "$(dirname "$0")/.."
app=crates/recursion-cpui out=$PWD/target/web
bash scripts/vendor-cpui.sh
quick=()
[ "${1:-}" != --quick ] || quick=(--config 'profile.release.lto=false' --config 'profile.release.codegen-units=8')
(cd $app && cargo build --quiet --release --config 'profile.release.opt-level="s"' --target wasm32-unknown-unknown ${quick[@]+"${quick[@]}"})
built=${CARGO_TARGET_DIR:-$PWD/$app/target}/wasm32-unknown-unknown/release/recursion-cpui.wasm
rm -rf "$out" && mkdir -p "$out"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
wasm-bindgen --target web --no-typescript --out-name window --out-dir "$tmp" "$built"
named() { # <file> <name> <ending>: put where it is served, its new name said
  local sum
  sum=$( (sha256sum "$1" 2>/dev/null || shasum -a 256 "$1") | cut -c1-12)
  cp "$1" "$out/$2-$sum.$3" && echo "$2-$sum.$3"
}
# wasm-bindgen's own pieces of script, by the folder they are imported from.
[ ! -d "$tmp/snippets" ] || cp -r "$tmp/snippets" "$out/"
js=$(named "$tmp/window.js" window js)
wasm=$(named "$tmp/window_bg.wasm" window wasm)
fonts=
for f in mono.otf common.otf emoji.ttf; do
  asset=$(named "$app/web/fonts/$f" "${f%.*}" "${f##*.}")
  fonts="$fonts\"./$asset\","
done
extra=$(named "$app/web/fonts/extra.otf" extra otf)
cp "$app/web/fonts/OFL.txt" "$out/"
sed -e "s#\./window\.js#./$js#; s#\./window\.wasm#./$wasm#; s#FONTS\.map#[${fonts%,}].map#; s#\./extra\.otf#./$extra#" "$app/web/index.html" >"$out/index.html"
du -ch "$out"/* | tail -1
