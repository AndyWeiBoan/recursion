"""Copy one chat of the Recursion in use into the dev one (`pnpm dev:isolated --from <chat>`).

A snapshot: its messages, outputs, recaps, the project's docs and the images it shows, and the
logins (accounts). Its agents start new CLI sessions there (sharing one with the chat in use would
spoil both), and its project opens on a worktree of its own, so dev agents never edit the real one.
Run while the dev daemon is stopped. Never writes to the Recursion in use.
"""
import json, os, re, shutil, subprocess, sys

real = os.path.expanduser("~/.recursion")
dev = os.environ["RECURSION_HOME"]
want = sys.argv[1]
assert os.path.realpath(dev) != os.path.realpath(real), "the dev home is the Recursion in use"

st = json.load(open(f"{real}/state.json"))
# The chat: by its id, or by its name (the first that has it).
panels = st["panels"]
chat = want if want in panels else next((p for p, v in panels.items() if v.get("kind") == "workspace" and v.get("title") == want), None)
if not chat:
    sys.exit(f"no chat {want!r} in {real}")
sess = next(s for s in st["sessions"] if any(chat in json.dumps(w["root"]) for w in s["windows"]))
proj = sess["id"]

def copytree(src, dst):
    if os.path.isdir(src):
        shutil.copytree(src, dst, dirs_exist_ok=True)

# Its project folder: a worktree of its own when it is a git repo (the real one's files untouched).
cwd = sess["cwd"]
sandbox = f"{dev}/projects/{os.path.basename(cwd.rstrip('/'))}"
if os.path.isdir(f"{cwd}/.git") or os.path.isfile(f"{cwd}/.git"):
    if not os.path.exists(sandbox):
        subprocess.run(["git", "-C", cwd, "worktree", "add", "--detach", sandbox, "origin/main"], check=True)
else:
    os.makedirs(sandbox, exist_ok=True)

# The chat, its agents on new sessions and at rest.
ws = json.load(open(f"{real}/workspaces/{chat}.json"))
for m in ws.get("members", []):
    for k in ("cli_session_id", "busy_at", "running_model", "running_effort"):
        m.pop(k, None)
    m["status"] = "idle"
os.makedirs(f"{dev}/workspaces", exist_ok=True)
json.dump(ws, open(f"{dev}/workspaces/{chat}.json", "w"), ensure_ascii=False)

# What it shows: the project's docs and recaps, knowledge, the images its messages name.
for d in (f"docs/{proj}", f"recaps/{proj}", "knowledge", "skills", "rules"):
    copytree(f"{real}/{d}", f"{dev}/{d}")
os.makedirs(f"{dev}/images", exist_ok=True)
raw = open(f"{real}/workspaces/{chat}.json").read()
for name in set(re.findall(r"images/([0-9a-f]+\.[a-z]+)", raw)):
    if os.path.exists(f"{real}/images/{name}"):
        shutil.copy2(f"{real}/images/{name}", f"{dev}/images/{name}")

# What its turns changed in files, and the files its agents shared from the project (not in git).
copytree(f"{real}/changes/{chat}", f"{dev}/changes/{chat}")
for m in ws.get("messages", []):
    if m.get("kind") != "tool" or not str(m.get("name", "")).endswith("file_share"):
        continue
    try:
        path = json.loads(m.get("detail") or "")["path"]
    except (ValueError, KeyError, TypeError):
        continue
    src = os.path.realpath(os.path.join(cwd, path))
    rel = os.path.relpath(src, os.path.realpath(cwd))
    if not rel.startswith("..") and os.path.isfile(src) and not os.path.exists(f"{sandbox}/{rel}"):
        os.makedirs(os.path.dirname(f"{sandbox}/{rel}"), exist_ok=True)
        shutil.copy2(src, f"{sandbox}/{rel}")

# The logins: the account list, and their folders linked (a Codex one's login is a file there; an
# added Claude account's is in the keychain under its folder's path, so it may ask to log in again).
shutil.copy2(f"{real}/accounts.json", f"{dev}/accounts.json")
if not os.path.lexists(f"{dev}/accounts"):
    os.symlink(f"{real}/accounts", f"{dev}/accounts")

# The project in the dev state: one window on the chat, the project at the sandbox.
try:
    dst = json.load(open(f"{dev}/state.json"))
except FileNotFoundError:
    dst = {k: st[k] for k in ("lang", "theme", "spells", "spells_seed", "auto_limits") if k in st}
    dst.update(sessions=[], panels={}, closed=[])
win = {"id": "devwin" + chat[:6], "name": "", "root": {"type": "leaf", "panel": chat}, "focus": chat}
s = {**sess, "cwd": sandbox, "windows": [win], "active_window": win["id"]}
dst["sessions"] = [x for x in dst.get("sessions", []) if x["id"] != proj] + [s]
dst.setdefault("panels", {})[chat] = panels[chat]
dst["active_session"] = proj
json.dump(dst, open(f"{dev}/state.json", "w"), ensure_ascii=False, indent=1)
print(f"copied chat {panels[chat].get('title')!r} ({chat}): {len(ws.get('messages', []))} messages; project at {sandbox}")
