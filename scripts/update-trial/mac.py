"""mac.py DIR OLD NEW NEWER: on a Mac with a screen, the app from before CPUI updates itself to CPUI, which then does to
the next by its buttons (it moves the pointer for a moment). In folders of its own; the packages are build.sh's."""
import json, os, shutil, signal, subprocess as sp, sys, time
D, OLD, NEW, NEWER = os.path.abspath(sys.argv[1]), *sys.argv[2:5]
here = os.path.dirname(os.path.abspath(__file__))
H, RUN, FEED = D + "/home", D + "/run", D + "/feed"
APP = RUN + "/Recursion.app"
ENV = {**os.environ, "RECURSION_HOME": H}
assert os.path.realpath(H) != os.path.realpath(os.path.expanduser("~/.recursion"))
good = True
for d in (H, RUN, FEED):
    shutil.rmtree(d, ignore_errors=True)
    os.makedirs(d)
open(D + "/feed.log", "w").close()
def load(p):
    try: return json.load(open(p))
    except Exception: return {}
version = lambda: load(H + "/daemon.json").get("version")
def of(name): return [int(l.split()[0]) for l in sp.run(["ps", "-axo", "pid=,comm="], capture_output=True, text=True).stdout.splitlines() if D in l and l.endswith("/" + name)]
def told(ok, what):
    global good
    good &= bool(ok)
    print("OK  " if ok else "FAIL", what, flush=True)
def until(s, f, what):
    end = time.time() + s
    while time.time() < end:
        if f(): return told(True, what)
        time.sleep(.2)
    told(False, f"{what}: {version()} {load(H + '/update.json')}")
open(D + "/hand.swift", "w").write('''import CoreGraphics
import Foundation
// hand PID [X Y [FILE]]: that window's place; a click at X, Y in it; a picture of it alone.
let a = CommandLine.arguments, pid = Int(a[1])!
for w in CGWindowListCopyWindowInfo([.optionOnScreenOnly], kCGNullWindowID) as! [[String: Any]] where w["kCGWindowOwnerPID"] as? Int == pid && w["kCGWindowLayer"] as? Int == 0 {
  let b = CGRect(dictionaryRepresentation: w["kCGWindowBounds"] as! CFDictionary)!
  print(w["kCGWindowNumber"]!, b.width, b.height)
  if a.count > 3 {
    let x = Double(a[2])!, p = CGPoint(x: x < 0 ? b.maxX + x : b.minX + x, y: b.minY + Double(a[3])!)
    for t in [CGEventType.mouseMoved, .leftMouseDown, .leftMouseUp] { CGEvent(mouseEventSource: nil, mouseType: t, mouseCursorPosition: p, mouseButton: .left)!.post(tap: .cghidEventTap); usleep(120000) }
  }
  break
}
''')
sp.run(["swiftc", "-o", D + "/hand", D + "/hand.swift"], check=True)
def hand(*a):
    w = of("recursion-cpui")
    return sp.run([D + "/hand", str(w[0]), *map(str, a)], capture_output=True, text=True).stdout.split() if w else []
def shot(n):
    w = hand()
    if w: sp.run(["screencapture", "-x", "-o", "-l", w[0], f"{D}/shot-{n}.png"])
def feed(v):
    f = f"{D}/new-{v}/Recursion.app.tar.gz"
    shutil.copy(f, FEED)
    json.dump({"version": v, "platforms": {"darwin-aarch64": {"signature": open(f + ".sig").read(), "url": "http://127.0.0.1:18765/Recursion.app.tar.gz"}}}, open(FEED + "/latest.json", "w"))
os.makedirs(H + "/workspaces")
json.dump({"sessions": [{"id": "s", "name": "Demo", "cwd": RUN, "group": "", "windows": [{"id": "w1", "name": "", "root": {"type": "leaf", "panel": "p"}, "focus": "p"}], "active_window": "w1", "docs": []}], "panels": {"p": {"id": "p", "kind": "workspace", "title": "dev"}}, "active_session": "s"}, open(H + "/state.json", "w"))
json.dump({"members": [], "messages": [{"id": "a1", "seq": 1, "ts": 1790000000000, "from": "you", "kind": "text", "text": "KEEP ME"}]}, open(H + "/workspaces/p.json", "w"))
server = sp.Popen([sys.executable, here + "/feed.py", FEED, D + "/feed.log"])
try:
    sp.run(["tar", "xzf", f"{D}/old-{OLD}/Recursion.app.tar.gz", "-C", RUN], check=True)
    feed(NEW)
    sp.Popen([APP + "/Contents/MacOS/recursion-app"], env=ENV, stdout=sp.DEVNULL, stderr=sp.DEVNULL)
    until(20, lambda: "SAY daemon " + OLD in open(D + "/feed.log").read(), f"the old app's own daemon {OLD} runs")
    until(40, lambda: of("recursion-cpui"), "the old app put CPUI in its place and opened it")
    until(30, lambda: version() == NEW and not of("recursion-app"), f"window and daemon are {NEW}")
    time.sleep(2); shot("old-to-cpui")
    feed(NEWER)
    for p in of("recursion-cpui"): os.kill(p, signal.SIGTERM)
    time.sleep(1)
    sp.Popen(["open", "-n", APP], env=ENV)
    time.sleep(5); print("     window", hand()); shot("there")
    hand(640, 24); time.sleep(.5)  # The first press only brings it to the front.
    hand(-278, 122); time.sleep(1); shot("about")
    size = hand()
    hand(float(size[1]) / 2 + 342, (float(size[2]) - 620) / 2 + 249)
    until(40, lambda: version() == NEWER, f"by its button, window and daemon are {NEWER}")
    time.sleep(2); shot("by-button")
    told(len(of("recursion-cpui")) == 1 and len(of("recursiond")) == 1, "one window, one daemon")
    told("KEEP ME" in open(H + "/workspaces/p.json").read(), "the chat is there")
finally:
    for p in of("recursion-cpui") + of("recursion-app") + of("recursiond"): os.kill(p, signal.SIGTERM)
    server.terminate(); time.sleep(1)
    sp.run(["/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister", "-u", APP])
    print("left", of("recursion-cpui"), of("recursion-app"), of("recursiond"), "ALL GOOD" if good else "NOT GOOD")
