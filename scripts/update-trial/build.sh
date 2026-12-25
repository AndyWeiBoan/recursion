#!/usr/bin/env bash
# build.sh TREE OUT old|new VERSION KINDS...: packages of releases that aren't ones, for a trial of updating.
#   old: the app from before CPUI as TREE has it, its page one that updates at once.   new: CPUI.
# Signed with OUT/trial.key (made when there is none); the feed is http://127.0.0.1:18765.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd) tree=$1 out=$2 what=$3 ver=$4; shift 4
mkdir -p "$out"; out=$(cd "$out" && pwd)
T=${TAURI:-tauri}
[ -f "$out/trial.key" ] || $T signer generate --ci -p '' -w "$out/trial.key" >/dev/null
export TAURI_SIGNING_PRIVATE_KEY="$(cat "$out/trial.key")" TAURI_SIGNING_PRIVATE_KEY_PASSWORD= CI=true
export CARGO_PROFILE_RELEASE_LTO=off CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16
cd "$tree"
sed -i.bak "s/^version = \"[0-9.]*\"/version = \"$ver\"/" Cargo.toml && rm Cargo.toml.bak
if [ "$what" = new ]; then
  RECURSION_TRIAL_FEED=http://127.0.0.1:18765/latest.json RECURSION_TRIAL_KEY=$(cat "$out/trial.key.pub") TAURI=$T bash scripts/pack-cpui.sh "$@"
else
  sed -i.bak "s/\"version\": \"[0-9.]*\"/\"version\": \"$ver\"/" src-tauri/tauri.conf.json && rm src-tauri/tauri.conf.json.bak
  triple=$(rustc -vV | sed -n 's/^host: //p')
  mkdir -p dist src-tauri/binaries && cp "$here/old.html" dist/index.html
  for p in recursiond recursion-rules recursion-agent recursion-stt; do cp "$PREBUILT/$p" "src-tauri/binaries/$p-$triple"; done
  cat > trial.json <<J
{"build":{"beforeBuildCommand":"","frontendDist":"../dist"},"bundle":{"macOS":{"signingIdentity":"-"},"linux":{"appimage":{"bundleMediaFramework":false}}},
 "plugins":{"updater":{"dangerousInsecureTransportProtocol":true,"pubkey":"$(cat "$out/trial.key.pub")","endpoints":["http://127.0.0.1:18765/latest.json"]}}}
J
  $T build --bundles "$(IFS=,; echo "$*")" --config trial.json
fi
mkdir -p "$out/$what-$ver"
find target/release/bundle \( -name "*$ver*" -o -name '*.app.tar.gz*' \) -type f -not -path '*/data/*' -exec cp {} "$out/$what-$ver/" \;
ls -l "$out/$what-$ver"
