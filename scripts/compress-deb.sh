#!/usr/bin/env bash
# Tauri 2.12 writes a gzip payload. Recompress its original tar stream, then sign
# the resulting package so the updater verifies the exact bytes it downloads.
set -euo pipefail

package="$1"
version="$2"
shift 2
package="$(cd "$(dirname "$package")" && pwd)/$(basename "$package")"
staging="$(mktemp -d "$(dirname "$package")/.compress-deb.XXXXXX")"
trap 'rm -rf -- "$staging"' EXIT

ar p "$package" debian-binary > "$staging/debian-binary"
ar p "$package" control.tar.gz > "$staging/control.tar.gz"
ar p "$package" data.tar.gz | gzip -dc | xz -6 -T2 > "$staging/data.tar.xz"

compressed="$staging/$(basename "$package")"
ar crD "$compressed" "$staging/debian-binary" "$staging/control.tar.gz" "$staging/data.tar.xz"
"$@" signer sign --app-version "$version" "$compressed"
mv -- "$compressed" "$package"
mv -- "$compressed.sig" "$package.sig"
