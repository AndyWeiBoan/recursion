"""mac_button.py DIR NEW NEWER TESTS: on a Mac whose screen is locked (mac.py needs the pointer), the CPUI app updates
itself by its button. TESTS is recursion-cpui's test program, built with the trial's feed, key and version."""
import json, os, shutil, signal, subprocess as sp, sys, time
O, NEW, NEWER, TESTS = os.path.abspath(sys.argv[1]), *sys.argv[2:5]
D = O + "/button"
H, RUN, FEED = D + "/home", D + "/run", D + "/feed"
assert os.path.realpath(H) != os.path.realpath(os.path.expanduser("~/.recursion"))
shutil.rmtree(D, ignore_errors=True)
for d in (H+"/workspaces", RUN, FEED): os.makedirs(d)
open(D+"/feed.log","w").close(); APP = RUN+"/Recursion.app"; env = {**os.environ, "RECURSION_HOME": H}
def load(p):
    try: return json.load(open(p))
    except Exception: return {}
def of(n): return [int(l.split()[0]) for l in sp.run(["ps","-axo","pid=,comm="],capture_output=True,text=True).stdout.splitlines() if D in l and l.endswith("/"+n)]
json.dump({"sessions":[{"id":"s","name":"Demo","cwd":RUN,"group":"","windows":[{"id":"w1","name":"","root":{"type":"leaf","panel":"p"},"focus":"p"}],"active_window":"w1","docs":[]}],"panels":{"p":{"id":"p","kind":"workspace","title":"dev"}},"active_session":"s"}, open(H+"/state.json","w"))
json.dump({"members":[],"messages":[{"id":"a1","seq":1,"ts":1790000000000,"from":"you","kind":"text","text":"KEEP ME"}]}, open(H+"/workspaces/p.json","w"))
sp.run(["tar","xzf",f"{O}/new-{NEW}/Recursion.app.tar.gz","-C",RUN],check=True)
f = f"{O}/new-{NEWER}/Recursion.app.tar.gz"; shutil.copy(f, FEED)
json.dump({"version":NEWER,"platforms":{"darwin-aarch64":{"signature":open(f+".sig").read(),"url":"http://127.0.0.1:18765/Recursion.app.tar.gz"}}}, open(FEED+"/latest.json","w"))
T = APP + "/Contents/MacOS/press"; shutil.copy(TESTS, T)
srv = sp.Popen([sys.executable, os.path.dirname(os.path.abspath(__file__)) + "/feed.py", FEED, D + "/feed.log"])
dm = sp.Popen([APP+"/Contents/MacOS/recursiond"], env=env, stdout=sp.DEVNULL, stderr=sp.DEVNULL)
try:
    time.sleep(3); print("before", load(H+"/daemon.json").get("version"))
    r = sp.run([T,"updates_itself_by_its_button","--ignored","--nocapture"],env=env,capture_output=True,text=True,timeout=60); print(r.stdout[-700:], r.stderr[-900:])
    e = time.time()+20
    while time.time()<e and not (load(H+"/daemon.json").get("version")==NEWER and of("recursion-cpui")): time.sleep(.3)
    print("after", load(H+"/daemon.json").get("version"), load(H+"/update.json"), "windows", len(of("recursion-cpui")), "daemons", len(of("recursiond")), "chat", "KEEP ME" in open(H+"/workspaces/p.json").read())
    print("app", sp.run(["defaults","read",APP+"/Contents/Info","CFBundleShortVersionString"],capture_output=True,text=True).stdout.strip())
finally:
    srv.terminate()
    for p in of("recursion-cpui")+of("recursiond")+of("press"): os.kill(p, signal.SIGTERM)
    time.sleep(1); print("left", of("recursion-cpui"), of("recursiond"))
