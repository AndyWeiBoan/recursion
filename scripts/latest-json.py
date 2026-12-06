#!/usr/bin/env python3
"""latest.json for a release: what installed apps check to update themselves.
  python3 scripts/latest-json.py <version> <dir with the packages and their .sig files>
The macOS update is Recursion.app.tar.gz; every Linux package found (AppImage, rpm, deb, both
architectures) gets an entry of its own, as the updater looks for <os>-<arch>-<how it was
installed>, then <os>-<arch>."""
import datetime, json, os, sys

REPO = "AndyWeiBoan/recursion-releases"
ver, out = sys.argv[1], sys.argv[2]
base = f"https://github.com/{REPO}/releases/download/v{ver}"
sig = lambda f: open(os.path.join(out, f + ".sig")).read().strip()
platforms = {}
if os.path.exists(os.path.join(out, "Recursion.app.tar.gz")):
    platforms["darwin-aarch64"] = {"signature": sig("Recursion.app.tar.gz"), "url": f"{base}/Recursion.app.tar.gz"}
for f in sorted(os.listdir(out)):
    kind = f.rsplit(".", 1)[-1].lower()
    if kind not in ("appimage", "rpm", "deb"):
        continue
    arch = "x86_64" if ("x86_64" in f or "amd64" in f) else "aarch64"
    entry = {"signature": sig(f), "url": f"{base}/{f}"}
    platforms[f"linux-{arch}-{kind}"] = entry
    if kind == "appimage":
        platforms[f"linux-{arch}"] = entry
missing = {"darwin-aarch64", "linux-aarch64", "linux-x86_64"} - platforms.keys()
if missing:
    sys.exit(f"latest.json: no package for {', '.join(sorted(missing))}")
json.dump({"version": ver, "pub_date": datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"), "platforms": platforms}, open(os.path.join(out, "latest.json"), "w"), indent=2)
print("\n".join(sorted(platforms)))
