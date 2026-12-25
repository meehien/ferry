#!/bin/bash
# Does a version still look as the reference says? Every window is opened once, and all that is in it is written down with
# its text, its state, its place and its size: scripts/reference/gtk.txt and qt.txt. (tests/reference.rs of shellship-desktop
# does the same for Windows and macOS.) As root in the dev container, like press-everything.sh:
#   scripts/reference.sh gtk|qt PROGRAM            says PASS or FAIL, and what is different
#   scripts/reference.sh gtk|qt PROGRAM accept     the present state is the reference from now on; the commit shows what changed
set -u -o pipefail
here=$(cd "$(dirname "$0")" && pwd) kind=$1 new=$(mktemp)
trap 'rm -f "$new"' EXIT
REFERENCE=$new "$here/press-everything.sh" "$kind" "$2" > "$new.log" 2>&1
grep -q '^== ' "$new" || { echo "FAIL  reference of $kind: nothing was written down"; tail -n 5 "$new.log"; rm -f "$new.log"; exit 1; }
rm -f "$new.log"
of="$here/reference/$kind.txt"
if [ "${3:-}" = accept ]; then mkdir -p "$here/reference" && cat "$new" > "$of" && echo "accepted: $(grep -c '^== ' "$of") windows of $kind"; exit; fi
if python3 -I "$here/reference.py" "$of" "$new" > "$new.diff"; then echo "PASS  reference of $kind: $(grep -c '^== ' "$of") windows, $(grep -cv '^$\|^==' "$of") elements"; r=0
else echo "FAIL  reference of $kind: $(grep -c ' [-+] ' "$new.diff") lines are different"; head -n "${LINES_OF_DIFF:-80}" "$new.diff" | sed 's/^/      /'; r=1; fi
[ -z "${KEEP_DIFF:-}" ] || cp "$new" "$KEEP_DIFF"
rm -f "$new.diff"; exit $r
