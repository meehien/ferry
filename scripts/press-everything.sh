#!/bin/bash
# Runs ShellShip for GTK or Qt on a display of its own, does each action and presses everything that is shown, and looks at
# the layout of each window (scripts/layout-check, docs/testing.md). As root in the dev container (docker/Dockerfile):
#   scripts/press-everything.sh gtk|qt PROGRAM       says PASS or FAIL, and what is wrong
# It really deletes and moves files, and it can go to any folder. Therefore the program runs as the user nobody, who cannot
# change anything outside of the temporary home folder that is made here and removed at the end.
# KEEP=folder keeps the report and the log of the program. With DEBUG=1 gdb says where it crashed.
set -u -o pipefail
[ "$(id -u)" = 0 ] || { echo "FAIL  as root, so that the program can run as nobody"; exit 1; }
nobody=(setpriv --reuid=65534 --regid=65534 --clear-groups --no-new-privs)
kind=$1 program=$(readlink -f "$2") here=$(cd "$(dirname "$0")" && pwd)
# The folder that this is started in can be one that nobody may not read.
cd /
# The reference has the same name of the folder each time, because its width is written down.
if [ -n "${REFERENCE:-}" ]; then exec 8> /tmp/shellship-reference.lock; flock 8; T=/tmp/shellship-reference; mkdir -m 755 "$T" || exit 1; else T=$(mktemp -d /tmp/shellship-press.XXXXXX) || exit 1; fi
X=
clean_up() {
    if [ -n "${KEEP:-}" ]; then mkdir -p "$KEEP"; cp "$T/report" "$T/log" "$KEEP/" 2>/dev/null; fi
    [ -z "$X" ] || kill "$X" 2>/dev/null
    # What the desktop's libraries have started for the program, and only for this one.
    for p in $(pgrep -u 65534); do tr '\0' '\n' < "/proc/$p/environ" 2> /dev/null | grep -q "^HOME=$T/" && kill "$p"; done 2> /dev/null
    chmod -R u+rwX "${T:?}"
    rm -rf "${T:?}"
}
trap clean_up EXIT
mkdir -p "$T"/{home/.ssh,home/other,runtime,config/gtk-4.0,bin,first/folder}
chmod 700 "$T/runtime" "$T/home/.ssh"
# Other programs are not started, except those that ShellShip needs for itself.
for p in sh ssh ssh-keygen ssh-add ssh-agent hostname; do found=$(command -v "$p") && ln -s "$found" "$T/bin/$p"; done
for f in "a file.txt" two.txt photo.jpg pack.tar.gz "a rather long name of a file that has to fit somewhere.txt"; do echo "$f" > "$T/first/$f"; done
ln -s two.txt "$T/first/link"
# The files as they were, before each action.
cat > "$T/reset" << END
#!/bin/bash
PATH=$PATH
[ "\$(id -u)" = 65534 ] || exit 1
find "$T/home" -mindepth 1 -maxdepth 1 ! -name .ssh -exec rm -rf {} +
cp -a "$T/first/." "$T/home/"
mkdir "$T/home/other"
END
chmod 755 "$T/reset" "$T"
printf '%s\n' 'Host web' '  HostName 192.0.2.17' '  ConnectTimeout 1' > "$T/home/.ssh/config"
printf '%s\n' '[general]' settings-version=8 '[session]' "pane0=local|$T/home;" "pane1=local|$T/home/other;" \
    '[server:web]' favorite=true colour=green '[server:me@192.0.2.18]' saved=true name=Backup group=Work > "$T/settings.ini"
# All actions of the list. Quit would be the end.
sed -nE 's/^    a\([A-Z]+, "([^"]+)".*/\1/p' "$here/../crates/shellship-model/src/ui/actions.rs" | grep -vx quit > "$T/actions"
[ "$(wc -l < "$T/actions")" -gt 60 ] || { echo "FAIL  $kind: the list of the actions is not found"; exit 1; }
if [ "$kind" = gtk ]; then
    gcc -shared -fPIC -O1 -o "$T/check.so" "$here/layout-check/gtk.c" $(pkg-config --cflags --libs libadwaita-1) || exit 1
else
    g++ -std=c++20 -shared -fPIC -O1 -o "$T/check.so" "$here/layout-check/qt.cpp" $(pkg-config --cflags --libs Qt6Widgets) || exit 1
fi
printf '[Settings]\ngtk-font-name=Noto Sans 10\n' > "$T/config/gtk-4.0/settings.ini"
[ -z "${REFERENCE:-}" ] || echo gtk-enable-animations=false >> "$T/config/gtk-4.0/settings.ini"
# As on Plasma, for which the Qt version is made.
{ cat /usr/share/color-schemes/BreezeDark.colors; printf '\n[General]\nColorScheme=BreezeDark\nfont=Noto Sans,10,-1,5,400,0,0,0,0,0,0,0,0,0,0,1\n\n[Icons]\nTheme=breeze-dark\n\n[KDE]\nwidgetStyle=Breeze\n'; } > "$T/config/kdeglobals" 2> /dev/null
touch "$T/began" "$T/report"
chown -R 65534:65534 "$T"
"${nobody[@]}" "$T/reset" || exit 1
# It says the number of its display when it is ready.
exec 3< <(exec "${nobody[@]}" Xvfb -displayfd 1 -screen 0 1500x920x24 2> /dev/null)
X=$!
read -r display <&3 || { echo "FAIL  $kind: no display"; exit 1; }
settings=(HOME="$T/home" USER=nobody PATH="$T/bin" DISPLAY=":$display" XDG_RUNTIME_DIR="$T/runtime" XDG_CONFIG_HOME="$T/config" XDG_CACHE_HOME="$T/cache"
    XDG_DATA_HOME="$T/data" XDG_STATE_HOME="$T/state" LANG=C.UTF-8 SHELLSHIP_SETTINGS="$T/settings.ini"
    LAYOUT_CHECK="$T/report" PRESS_ACTIONS="$T/actions" PRESS_RESET="$T/reset" LD_PRELOAD="$T/check.so"
    GSK_RENDERER=cairo GSETTINGS_BACKEND=memory G_DEBUG=fatal-criticals NO_AT_BRIDGE=1 QT_QPA_PLATFORM=xcb QT_FORCE_STDERR_LOGGING=1)
[ -z "${REFERENCE:-}" ] || settings+=(REFERENCE="$T/reference")
[ -z "${PICTURES:-}" ] || { mkdir -p "$T/pictures"; chown 65534 "$T/pictures"; settings+=(PICTURES="$T/pictures"); }
[ "$kind" = gtk ] || settings+=(XDG_CURRENT_DESKTOP=KDE KDE_SESSION_VERSION=6 KDE_FULL_SESSION=true)
start=("$program")
[ -z "${DEBUG:-}" ] || start=("$(command -v gdb)" -q -batch -ex run -ex 'bt 40' "$program")
# One that never ends is stopped.
(ulimit -v 16777216; cd "$T" && timeout "${LIMIT:-240}" "${nobody[@]}" dbus-run-session -- \
    sh -c 'exec env -i DBUS_SESSION_BUS_ADDRESS="$DBUS_SESSION_BUS_ADDRESS" "$@"' sh "${settings[@]}" "${start[@]}") > "$T/log" 2>&1
code=$?
bad=$(grep -vP '\t(press|pressed|measured|disabled)\t' "$T/report" | sort -u)
if ! grep -qP '^all\tpressed\t' "$T/report"; then
    bad="$bad
ended with $code after: $(grep -P '\tpress\t' "$T/report" | tail -n 1)
$(grep -vE 'dbus-daemon|portal|MESA|DRI3' "$T/log" | tail -n 6)"
fi
pictures=$(grep -ho 'no picture .*' "$T/log" | sort -u)
[ -z "$pictures" ] || bad="$bad
$pictures"
# The sockets of the display and of ShellShip are in /tmp.
outside=$(find / -xdev -newer "$T/began" -uid 65534 ! -path "$T*" ! -path '/proc/*' ! -path '/tmp/.X*' ! -path '/tmp/shellship-65534*' 2> /dev/null)
[ -z "$outside" ] || bad="$bad
changed outside of its folder: $outside"
[ -z "${REFERENCE:-}" ] || cp "$T/reference" "$REFERENCE" || exit 1
[ -z "${PICTURES:-}" ] || { mkdir -p "$PICTURES" && cp "$T"/pictures/*.png "$PICTURES/"; }
if [ -z "$bad" ]; then
    echo "PASS  $kind: $(grep -P '^all\tpressed' "$T/report" | cut -f3)"
else
    echo "FAIL  $kind: $(grep -cP '\tpress\t' "$T/report") pressed"
    echo "$bad" | sed 's/^/      /' | cut -c1-400
    exit 1
fi
