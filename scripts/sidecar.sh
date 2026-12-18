#!/usr/bin/env bash
# Build recursiond and place it where Tauri's externalBin expects it (name suffixed with the target triple).
set -euo pipefail
cd "$(dirname "$0")/.."
PROFILE="${1:-debug}"
TRIPLE="$(rustc -vV | sed -n 's/^host: //p')"
# The built-in agent (runs on a local model server) ships beside the daemon, which starts it.
if [ "$PROFILE" = "release" ]; then cargo build -p recursiond -p recursion-agent --release; else cargo build -p recursiond -p recursion-agent; fi
mkdir -p src-tauri/binaries
cp "target/$PROFILE/recursiond" "src-tauri/binaries/recursiond-$TRIPLE"
cp "target/$PROFILE/recursion-agent" "src-tauri/binaries/recursion-agent-$TRIPLE"
# Starlark rules: a program of its own (its own workspace and lockfile: built with the daemon, the
# starlark crate would change how the daemon reads JSON). Beside recursiond, which runs it.
if [ "$PROFILE" = "release" ]; then cargo build --manifest-path tools/recursion-rules/Cargo.toml --target-dir target --release; else cargo build --manifest-path tools/recursion-rules/Cargo.toml --target-dir target; fi
cp "target/$PROFILE/recursion-rules" "src-tauri/binaries/recursion-rules-$TRIPLE"
# Speech to text for dictation: a program of its own too (its own workspace and lockfile), as
# sherpa-onnx links a native library the others have no need of. Its build fetches that library
# from sherpa-onnx's GitHub releases, unless SHERPA_ONNX_ARCHIVE_DIR names a folder holding it.
if [ "$PROFILE" = "release" ]; then cargo build --manifest-path tools/recursion-stt/Cargo.toml --target-dir target --release; else cargo build --manifest-path tools/recursion-stt/Cargo.toml --target-dir target; fi
cp "target/$PROFILE/recursion-stt" "src-tauri/binaries/recursion-stt-$TRIPLE"
