#!/bin/bash
# Does a version ask for a password when ssh wants one, and does ssh get what was typed? The ssh here is a script that asks as
# the real one does, so no server is needed. As root in the dev container, like press-everything.sh:
#   scripts/password-question.sh gtk|qt PROGRAM
set -u -o pipefail
kind=${1:?gtk or qt} program=$(realpath "${2:?the program}") T=$(mktemp -d /tmp/shellship-question.XXXXXX) X=
nobody=(setpriv --reuid 65534 --regid 65534 --clear-groups --no-new-privs)
clean_up() {
    for p in $(pgrep -u 65534); do tr '\0' '\n' < "/proc/$p/environ" 2> /dev/null | grep -q "^HOME=$T/" && kill "$p"; done 2> /dev/null
    [ -z "$X" ] || kill "$X" 2> /dev/null
    rm -rf "$T"
}
trap clean_up EXIT
mkdir -p "$T"/{home/.ssh,runtime,config,bin}; chmod 700 "$T/runtime" "$T/home/.ssh"; mkfifo "$T/answer"
real=$(command -v ssh)
cat > "$T/bin/ssh" << END
#!/bin/bash
case " \$* " in *" -V "* | *" -G "* | *" -O "*) exec $real "\$@" ;; esac
"\$SSH_ASKPASS" "me@192.0.2.17's password: " > "$T/typed" && cat "$T/typed" > "$T/answer"
exit 255
END
chmod 755 "$T/bin/ssh" "$T"
printf '%s\n' '[general]' settings-version=8 '[session]' "pane0=local|$T/home;" 'pane1=sftp|me@192.0.2.17|22|/;' > "$T/settings.ini"
chown -R 65534:65534 "$T"
exec 3< <(exec "${nobody[@]}" Xvfb -displayfd 1 -screen 0 1500x920x24 2> /dev/null)
X=$!
read -r display <&3 || { echo "FAIL  $kind: no display"; exit 1; }
settings=(HOME="$T/home" USER=nobody PATH="$T/bin:/usr/bin" DISPLAY=":$display" XDG_RUNTIME_DIR="$T/runtime" XDG_CONFIG_HOME="$T/config" XDG_CACHE_HOME="$T/cache"
    XDG_DATA_HOME="$T/data" XDG_STATE_HOME="$T/state" LANG=C.UTF-8 SHELLSHIP_SETTINGS="$T/settings.ini" GSK_RENDERER=cairo GSETTINGS_BACKEND=memory NO_AT_BRIDGE=1 QT_QPA_PLATFORM=xcb)
[ "$kind" = gtk ] || settings+=(XDG_CURRENT_DESKTOP=KDE KDE_SESSION_VERSION=6 KDE_FULL_SESSION=true)
# No keyring is started: it would ask for a password itself.
"${nobody[@]}" env -i PATH=/usr/bin HOME="$T/home" XDG_DATA_DIRS="$T/none" timeout 90 dbus-run-session -- sh -c 'exec env -i DBUS_SESSION_BUS_ADDRESS="$DBUS_SESSION_BUS_ADDRESS" "$@"' sh "${settings[@]}" "$program" > "$T/log" 2>&1 &
export DISPLAY=":$display"
# GTK's question is a part of the window, so nobody says when it is there: a letter and Return until ssh has an answer.
(window=$(timeout 60 xdotool search --sync --onlyvisible --name '^ShellShip$' | head -n 1)
while kill -0 $$ 2> /dev/null && [ ! -s "$T/typed" ]; do
    [ "$kind" = gtk ] || window=$(timeout 60 xdotool search --sync --onlyvisible --name '^Password for' | tail -n 1)
    [ -n "$window" ] && xdotool windowfocus "$window" key --delay 100 x Return
    read -r -t 1 _ <&3
done) 2> /dev/null &
if read -r -t 75 typed <> "$T/answer" && [[ $typed =~ ^x+$ ]]; then echo "PASS  $kind: the password goes to ssh"
else echo "FAIL  $kind: ssh got no password"; tail -n 5 "$T/log" | sed 's/^/      /'; exit 1; fi
