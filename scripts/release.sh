#!/usr/bin/env bash
# Publish a release, built on GitHub (.github/workflows/release.yml): macOS, Linux arm64 and
# x86_64 built alongside, uploaded to AndyWeiBoan/recursion-releases, the version bump committed
# to main. This only starts it and follows it.
#   bash scripts/release.sh              # next patch version (0.1.3 -> 0.1.4), from origin/main
#   bash scripts/release.sh 0.2.0        # a given version
#   bash scripts/release.sh --dry-run    # build everything there, publish nothing
set -euo pipefail
cd "$(dirname "$0")/.."
SRC_REPO=AndyWeiBoan/recursion
publish=true
ver=
for a in "$@"; do
  case "$a" in
    --dry-run) publish=false ;;
    -*) echo "unknown option $a" >&2; exit 2 ;;
    *) ver=$a ;;
  esac
done
command -v gh >/dev/null || { echo "release: needs gh" >&2; exit 1; }
git fetch -q origin main
cur=$(git show origin/main:Cargo.toml | python3 -c 'import re,sys; print(re.search(r"^version = \"(.*)\"", sys.stdin.read(), re.M).group(1))')
[ -n "$ver" ] || ver=$(echo "$cur" | awk -F. '{print $1"."$2"."$3+1}')
echo "== $cur -> $ver$($publish || echo ' (build only)') from origin/main"
# Linux x86_64 on 111 when it is awake and free: a job for a runner that isn't there waits for it.
x86=$(gh api "repos/$SRC_REPO/actions/runners" -q '[.runners[]|select(.name=="111" and .status=="online" and (.busy|not))]|if length>0 then "111" else "github" end' 2>/dev/null) || x86=github
echo "== Linux x86_64 on $x86"
gh workflow run release.yml --repo "$SRC_REPO" -f version="$ver" -f ref=main -f publish="$publish" -f x86="$x86"
sleep 5
run=$(gh run list --repo "$SRC_REPO" --workflow release.yml --limit 1 --json databaseId -q '.[0].databaseId')
echo "== building on GitHub: https://github.com/$SRC_REPO/actions/runs/$run"
gh run watch "$run" --repo "$SRC_REPO" --exit-status --interval 30 >/dev/null || { echo "release: failed: https://github.com/$SRC_REPO/actions/runs/$run" >&2; exit 1; }
$publish && echo "== published v$ver: https://github.com/AndyWeiBoan/recursion-releases/releases/tag/v$ver" || echo "== built v$ver (nothing published)"
