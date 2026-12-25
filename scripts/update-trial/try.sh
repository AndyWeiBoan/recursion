#!/bin/bash
# try.sh DIR deb|rpm|appimage OLD NEW NEWER: in a container of deb.Dockerfile or rpm.Dockerfile, as root, to
# begin with. The old app is installed and updates itself to CPUI, which then does to the next by its button.
# deb and rpm: as someone who isn't root, whose password polkit asks for.
D=$1 K=$2 OLD=$3 NEW=$4 NEWER=$5 O=$1/out-$2
here=$(cd "$(dirname "$0")" && pwd)
if [ "$(id -u)" = 0 ]; then
  rm -rf "$O"; mkdir -p "$O" /feed /run/dbus; chmod 777 "$O" /feed
  dbus-uuidgen --ensure; dbus-daemon --system --fork
  for p in /usr/lib/polkit-1/polkitd /usr/libexec/polkitd; do [ -x $p ] && { $p --no-debug > /dev/null 2>&1 & }; done
  case $K in deb) dpkg -i "$D/old-$OLD"/*.deb > /dev/null;; rpm) rpm -i --nodeps "$D/old-$OLD"/*.rpm;; appimage) install -o me -m 755 "$D/old-$OLD"/*.AppImage /home/me/Recursion.AppImage;; esac || exit 1
  exec su me -c "bash '$here/try.sh' '$D' $K $OLD $NEW $NEWER"
fi
exec > >(tee "$O/log") 2>&1
cd; export DISPLAY=:9 RECURSION_TRIAL_ALONE=1 LIBGL_ALWAYS_SOFTWARE=1 WEBKIT_DISABLE_DMABUF_RENDERER=1 WEBKIT_DISABLE_SANDBOX_THIS_IS_DANGEROUS=1 XDG_RUNTIME_DIR=/tmp/run-me
mkdir -p -m700 $XDG_RUNTIME_DIR
Xvfb :9 -screen 0 1280x820x24 > /dev/null 2>&1 &
# Types the password when polkit asks this session for it, once for each update.
cat > ~/agent.exp <<'X'
set timeout -1
spawn pkttyagent --process [lindex $argv 0]
expect {
  -re "assword: " { send_user "ASKED\n"; send "trial\r"; exp_continue }
  eof
}
X
feed() {
  rm -f /feed/*; python3 - "$1" "$D" "$K" <<'P'
import json, os, platform, shutil, sys
v, d, k = sys.argv[1:]; b = f"{d}/new-{v}/"
f = next(f for f in os.listdir(b) if f.lower().endswith("." + k))
shutil.copy(b + f, "/feed/" + f)
e = {"signature": open(b + f + ".sig").read(), "url": "http://127.0.0.1:18765/" + f}
json.dump({"version": v, "platforms": {f"linux-{platform.machine()}-{k}": e}}, open("/feed/latest.json", "w"))
P
}
ex() { ls -l /proc/[0-9]*/exe 2>/dev/null | grep -E "/$1( \(deleted\))?$" | sed -E 's,.*/proc/([0-9]+)/exe.*,\1,'; }
dv() { python3 -c "import json;print(json.load(open('$HOME/.recursion/daemon.json'))['version'])" 2>/dev/null; }
until_() { for _ in $(seq $(($1 * 5))); do eval "$2" && { echo "OK   $3"; return 0; }; sleep .2; done; echo "FAIL $3"; return 1; }
is() { if eval "$1"; then echo "OK   $2"; else echo "FAIL $2"; fi; }
shot() { import -window root "$O/$1.png" 2>/dev/null; }
open_app() { if [ $K = appimage ]; then ~/Recursion.AppImage > "$O/$1.log" 2>&1 & else recursion-app > "$O/$1.log" 2>&1 & fi; P=$!; [ $K = appimage ] || answer $1 $P & }
# This container has no login session, so an agent is had for one process: the old app, which asks by itself,
# or the updater that the CPUI window starts for it.
answer() { if [ $1 = old ]; then sleep .5; P=$2; else until P=$(ex recursion-updater | head -1); [ -n "$P" ]; do sleep .02; done; fi; expect ~/agent.exp $P > "$O/$1-password.log" 2>&1; }
feed "$NEW"; python3 "$here/feed.py" /feed "$O/feed.log" &
mkdir -p ~/.recursion/workspaces
echo '{"sessions":[{"id":"s","name":"Demo","cwd":"/tmp","group":"","windows":[{"id":"w1","name":"","root":{"type":"leaf","panel":"p"},"focus":"p"}],"active_window":"w1","docs":[]}],"panels":{"p":{"id":"p","kind":"workspace","title":"dev"}},"active_session":"s"}' > ~/.recursion/state.json
echo '{"members":[],"messages":[{"id":"a1","seq":1,"ts":1790000000000,"from":"you","kind":"text","text":"KEEP ME"}]}' > ~/.recursion/workspaces/p.json
open_app old
until_ 20 '[ "$(dv)" = '$OLD' ]' "the old app's own daemon $OLD runs"
until_ 40 '[ -n "$(ex recursion-cpui)" ]' "the old app put CPUI in its place and started it"
until_ 30 '[ "$(dv)" = '$NEW' ]' "its daemon was changed for $NEW"
sleep 2; shot after-old
is '[ -z "$(ex recursion-app)" ]' "no old window"
is '[ $(ex recursiond | wc -l) = 1 ]' "one daemon"
is 'grep -q "KEEP ME" ~/.recursion/workspaces/p.json' "the chat is there"
feed "$NEWER"
# A new start asks at once.
kill $(ex recursion-cpui); sleep 1; open_app new; sleep 4; shot there
xdotool mousemove 1002 110 click 1; sleep 1; shot about
xdotool mousemove 970 340 click 1; sleep .5; shot coming
until_ 40 '[ "$(dv)" = '$NEWER' ]' "CPUI updated itself, and its daemon, to $NEWER"
sleep 2; shot after-new
is '[ $(ex recursion-cpui | wc -l) = 1 ]' "one window"
is '[ $(ex recursiond | wc -l) = 1 ]' "one daemon"
[ $K = appimage ] || is 'grep -q ASKED $O/old-password.log && grep -q ASKED $O/new-password.log' "the password was asked for, both times"
