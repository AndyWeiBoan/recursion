#!/usr/bin/env bash
# The CPUI Recursion as people install it: window, daemon, updater and their helpers in one package, of
# the names and in the places `tauri build` puts the app from before it, whose updater takes these.
#
#   bash scripts/pack-cpui.sh appimage rpm deb     # on Linux
#   bash scripts/pack-cpui.sh app dmg              # on a Mac
#
# Signed for the updater when TAURI_SIGNING_PRIVATE_KEY is set (as `tauri build` is told).
# PREBUILT=<folder>: programs found there are taken as they are, not built.
# ONLY="window" (or: daemon doc web small): only builds these, into target/prebuilt, and packs nothing: to
# share the building among computers, the last of which packs with PREBUILT=target/prebuilt.
# ONE_BY_ONE=1: not all at once, which is slower and leaves the computer to others.
set -euo pipefail
cd "$(dirname "$0")/.."
root=$PWD
ver=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
arch=$(uname -m)
B=$root/target/release/bundle
W=$root/target/pack
rm -rf "$W" && mkdir -p "$W/bin"
die() { echo "pack: $*" >&2; exit 1; }

# --- what goes in it
bash scripts/vendor-cpui.sh
# The daemon embeds target/web. Finish this before any parallel native builds.
case " ${ONLY:-daemon} " in
  *" daemon "*) if [ ! -f "${PREBUILT:-/nonexistent}/recursiond" ]; then bash scripts/build-web.sh; fi ;;
esac
# recursion-web needs the computer's own WebKit, which no package carries or asks for: the window offers
# to install it where it isn't there. On the Mac the window draws them itself (src/mac.rs).
web=recursion-web
[ "$(uname)" != Darwin ] || web=
want=(recursion-cpui recursion-doc $web recursion-updater recursiond recursion-agent recursion-stt)
missing() { [ ! -f "${PREBUILT:-/nonexistent}/$1" ]; }
built() { for d in "$@"; do [ -f "$d/$p" ] && { echo "$d/$p"; return; }; done; die "$p wasn't built"; }
# Each has a folder of its own to build in. Most of the time goes to linking (LTO), which takes one
# core whatever there is: side by side they take little longer than the longest.
one() { ! missing "$1" || cargo build --release --manifest-path "$2/$1/Cargo.toml" --target-dir "$2/$1/target"; }
# Together: apart, what both use would be built twice.
daemon() { ! { missing recursiond || missing recursion-agent; } || cargo build --release -p recursiond -p recursion-agent; }
window() { one recursion-cpui crates; }
doc() { one recursion-doc crates; }
web() { [ -z "$web" ] || one recursion-web crates; }
small() {
  one recursion-updater crates
  # Its build fetches a library; a download whose library is gone isn't fetched again (seen on the
  # Mac runner: lib/ there, empty): both afresh.
  local lib
  for lib in tools/recursion-stt/target/sherpa-onnx-prebuilt/*/lib; do
    if [ -d "$lib" ] && ! ls "$lib"/libsherpa-onnx-c-api.* >/dev/null 2>&1; then rm -rf tools/recursion-stt/target; fi
  done
  one recursion-stt tools
  case " $* " in *" deb "* | *" rpm "*) cargo build --release --manifest-path tools/recursion-pack/Cargo.toml ;; esac
}
going=()
for g in ${ONLY:-daemon window doc web small}; do
  if [ -n "${ONE_BY_ONE:-}" ]; then
    $g "$@"
  else
    # In a shell of its own that stops at the first thing to fail.
    (set -e; s=$SECONDS; $g "$@"; echo "== $g: $((SECONDS - s)) s") &
    going+=($!)
  fi
done
bad=
for g in ${going[@]+"${going[@]}"}; do wait "$g" || bad=1; done
[ -z "$bad" ] || die "not all of it was built"
if [ -n "${ONLY:-}" ]; then
  mkdir -p target/prebuilt
  for g in $ONLY; do
    case $g in
      daemon) ps="recursiond recursion-agent" ;;
      window) ps=recursion-cpui ;;
      doc) ps=recursion-doc ;;
      web) ps=$web ;;
      small) ps="recursion-updater recursion-stt" ;;
      *) die "nothing is called $g" ;;
    esac
    for p in $ps; do cp "$(built "crates/$p/target/release" "tools/$p/target/release" target/release)" target/prebuilt/; done
  done
  exit 0
fi
for p in "${want[@]}"; do
  if missing "$p"; then cp "$(built "crates/$p/target/release" "tools/$p/target/release" target/release)" "$W/bin/"; else cp "$PREBUILT/$p" "$W/bin/"; fi
done
chmod 755 "$W"/bin/*
said=$(RECURSION_HOME=$W/none "$W/bin/recursiond" --version)
[ "${said%% protocol*}" = "recursiond $ver" ] || die "the daemon is $said, not $ver"

tauri=()
sign() {
  [ -n "${TAURI_SIGNING_PRIVATE_KEY:-}" ] || return 0
  if [ ${#tauri[@]} = 0 ]; then
    if [ -n "${TAURI:-}" ]; then tauri=("$TAURI"); elif cargo tauri --version >/dev/null 2>&1; then tauri=(cargo tauri); else tauri=(npx tauri); fi
  fi
  rm -f "$1.sig"
  # The version is in what is signed: an old package can't be passed off as a new one.
  (cd "$root" && "${tauri[@]}" signer sign --app-version "$ver" "$1" >/dev/null)
  [ -f "$1.sig" ] || die "$1 wasn't signed"
}

# --- Linux
desktop() {
  cat <<EOF
[Desktop Entry]
Name=Recursion
Comment=Chats with several AI agents at once, in your projects
Exec=recursion-app
Icon=recursion-app
StartupWMClass=Recursion
Categories=Development;
Terminal=false
Type=Application
EOF
}

# The folder as it is under /, for a package of kind $1.
tree() {
  local r=$W/$1
  mkdir -p "$r/usr/bin" "$r/usr/share/applications" "$r/usr/lib/recursion"
  install -m 755 "$W"/bin/* "$r/usr/bin/"
  # What the updater of the app from before CPUI starts again.
  ln -s recursion-cpui "$r/usr/bin/recursion-app"
  desktop > "$r/usr/share/applications/Recursion.desktop"
  echo "$1" > "$r/usr/lib/recursion/package"
  local s f
  for s in 32x32:32x32 128x128:128x128 256x256@2:128x128@2x 512x512:icon; do
    f=$r/usr/share/icons/hicolor/${s%%:*}/apps
    mkdir -p "$f"
    install -m 644 "packaging/icons/${s##*:}.png" "$f/recursion-app.png"
  done
}

package() {
  cargo build --quiet --release --manifest-path tools/recursion-pack/Cargo.toml
  tree "$1"
  mkdir -p "$B/$1"
  tools/recursion-pack/target/release/recursion-pack "$1" "$W/$1" "$2" "$ver"
  sign "$2"
}

appimage() {
  # What mounts and starts it; needs no FUSE library of the computer's. A dated release, checked.
  local tag=20251108 sum
  case $arch in
    aarch64) sum=00cbdfcf917cc6c0ff6d3347d59e0ca1f7f45a6df1a428a0d6d8a78664d87444 ;;
    x86_64) sum=2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d ;;
    *) die "no AppImage runtime for $arch" ;;
  esac
  local run=$root/target/appimage-runtime-$tag-$arch
  if ! echo "$sum  $run" | sha256sum -c --status 2>/dev/null; then
    curl -fsSL "https://github.com/AppImage/type2-runtime/releases/download/$tag/runtime-$arch" -o "$run"
    echo "$sum  $run" | sha256sum -c --status || die "the AppImage runtime isn't the one expected"
  fi
  tree appimage
  local r=$W/appimage out=$B/appimage/Recursion_${ver}_$([ "$arch" = x86_64 ] && echo amd64 || echo "$arch").AppImage
  ln -s usr/bin/recursion-cpui "$r/AppRun"
  ln -s usr/share/applications/Recursion.desktop "$r/Recursion.desktop"
  cp packaging/icons/icon.png "$r/recursion-app.png"
  ln -s recursion-app.png "$r/.DirIcon"
  mkdir -p "$B/appimage"
  mksquashfs "$r" "$W/fs" -root-owned -noappend -quiet -no-progress -comp zstd -Xcompression-level 19
  cat "$run" "$W/fs" > "$out"
  chmod 755 "$out"
  sign "$out"
}

# --- macOS
app() {
  [ -d "$W/Recursion.app" ] && return
  local c=$W/Recursion.app/Contents
  mkdir -p "$c/MacOS" "$c/Resources"
  install -m 755 "$W"/bin/* "$c/MacOS/"
  cp packaging/icons/icon.icns "$c/Resources/"
  # The app's own, with what `tauri build` adds.
  cp packaging/Info.plist "$c/Info.plist"
  local k
  for k in CFBundleExecutable=recursion-cpui CFBundleIdentifier=dev.recursion.app CFBundleName=Recursion CFBundleDisplayName=Recursion \
    CFBundlePackageType=APPL CFBundleIconFile=icon.icns CFBundleShortVersionString="$ver" CFBundleVersion="$ver" \
    CFBundleInfoDictionaryVersion=6.0 LSMinimumSystemVersion=11.0; do
    plutil -replace "${k%%=*}" -string "${k#*=}" "$c/Info.plist"
  done
  plutil -replace NSHighResolutionCapable -bool true "$c/Info.plist"
  # Ad hoc (no Apple identity yet), the programs before what holds them.
  local id=${APPLE_SIGNING_IDENTITY:--} p
  for p in "$c"/MacOS/*; do codesign --force --options runtime --entitlements packaging/Entitlements.plist -s "$id" "$p"; done
  codesign --force --options runtime --entitlements packaging/Entitlements.plist -s "$id" "$W/Recursion.app"
  codesign --verify --deep --strict "$W/Recursion.app"
}

pack() {
  case $1 in
    deb) package deb "$B/deb/Recursion_${ver}_$([ "$arch" = aarch64 ] && echo arm64 || echo amd64).deb" ;;
    rpm) package rpm "$B/rpm/Recursion-$ver-1.$arch.rpm" ;;
    appimage) appimage ;;
    app)
      app
      mkdir -p "$B/macos"
      # Without the Mac's own files beside each (._name).
      COPYFILE_DISABLE=1 tar czf "$B/macos/Recursion.app.tar.gz" -C "$W" Recursion.app
      sign "$B/macos/Recursion.app.tar.gz"
      ;;
    dmg)
      app
      mkdir -p "$B/dmg" "$W/dmg"
      cp -R "$W/Recursion.app" "$W/dmg/"
      ln -s /Applications "$W/dmg/Applications"
      hdiutil create -quiet -ov -volname Recursion -srcfolder "$W/dmg" -format UDZO "$B/dmg/Recursion_${ver}_aarch64.dmg"
      ;;
    *) die "no such package: $1" ;;
  esac
}
# Side by side: most of it is compressing, on one core each. What they share is made before.
case " $* " in *" app "* | *" dmg "*) app ;; esac
going=()
for k in "$@"; do
  if [ -n "${ONE_BY_ONE:-}" ]; then
    pack "$k"
  else
    (set -e; s=$SECONDS; pack "$k"; echo "== $k: $((SECONDS - s)) s") &
    going+=($!)
  fi
done
for g in ${going[@]+"${going[@]}"}; do wait "$g" || bad=1; done
[ -z "$bad" ] || die "not all of it was packed"
rm -rf "$W"
ls -l "$B"/*/*"$ver"* "$B"/macos/*.gz 2>/dev/null || true
