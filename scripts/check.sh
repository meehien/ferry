#!/bin/bash
# Checks ShellShip after a change, and says PASS or FAIL for each part (docs/testing.md). In the dev container
# (docker/Dockerfile), or anywhere with Rust and the libraries of the front ends:
#   scripts/check.sh           from the source, the unit tests, and everything in the window (about a minute)
#   scripts/check.sh static    only from the source: seconds
#   scripts/check.sh all       as root in the container: also the security check with its servers, and everything is
#                              pressed in the GTK and Qt versions $SHELLSHIP and $SHELLSHIP_QT (about 15 minutes)
set -u -o pipefail
cd "$(dirname "$0")/.." || exit 1
LOGS=$(mktemp -d)
trap 'rm -rf "$LOGS"' EXIT
failed=0 began=$SECONDS

build() { cargo test --locked --profile tests --no-run --message-format=json "$@" 2> "$LOGS/build" | sed -nE 's/.*"executable":"([^"]+)".*/\1/p'; }

# name, what counts in its output, program with arguments: several at the same time
declare -a names pids counts logs
n=0
run() {
    local log=$LOGS/$((++n))
    names+=("$1") counts+=("$2") logs+=("$log")
    # Each has its own folder for temporary files, as they are not alone.
    (t=$(date +%s%N); mkdir "$log.tmp"; ulimit -v 16777216; TMPDIR=$log.tmp "${@:3}" > "$log" 2>&1; r=$?; echo $((($(date +%s%N) - t) / 100000000)) > "$log.time"; exit $r) &
    pids+=($!)
}
results() {
    local i r t log
    for i in "${!pids[@]}"; do
        log=${logs[$i]}
        wait "${pids[$i]}"; r=$?; t=$(cat "$log.time")
        if [ $r = 0 ]; then echo "PASS  ${names[$i]} ($(grep -oE "${counts[$i]}" "$log" | tail -n 1), $((t / 10)).$((t % 10)) s)"
        else echo "FAIL  ${names[$i]}"; failed=1; grep -vE '^$|^running|^note:|\.\.\. ok$' "$log" | tail -n 60 | sed 's/^/      /'; fi
    done
    names=() pids=() counts=() logs=()
}
crate() { (cd "crates/$1" && "${@:2}"); }

static=$(build -p shellship-model --test from_source --test same_in_all_front_ends) || { cat "$LOGS/build"; exit 1; }
interface=$(build -p shellship-desktop --test interface | grep /interface-) || { cat "$LOGS/build"; exit 1; }
for t in $static; do run "source: $(basename "${t%-*}" | tr _ ' ')" '[0-9]+ passed' crate shellship-model "$t"; done
architecture=$(build -p shellship-ui --test architecture) || { cat "$LOGS/build"; exit 1; }
run "source: one interface, and the versions only draw it" '[0-9]+ passed' crate shellship-ui "$architecture"
run "source: the interface of Windows and macOS" '[0-9]+ passed' crate shellship-desktop "$interface"
run "source: nothing new that needs a security review" '^PASS' scripts/security-check.sh reviewed
results
if [ "${1:-}" != static ]; then
    units=$(build -p shellship-core -p shellship-model -p shellship-ui --lib) || { cat "$LOGS/build"; exit 1; }
    windows=$(build -p shellship-desktop --features shots --test everything --test layout --test clicks --test reference) || { cat "$LOGS/build"; exit 1; }
    for t in $units; do name=$(basename "${t%-*}"); run "unit tests: $name" '[0-9]+ passed' crate "${name//_/-}" "$t"; done
    for t in $windows; do
        case $t in
            *everything-*) run "window: everything is pressed" '^[0-9]+ elements, actions and shortcuts' crate shellship-desktop "$t" --nocapture ;;
            *layout-*) run "window: the layout of everything" '^[0-9]+ texts at [0-9]+ sizes' crate shellship-desktop "$t" --nocapture ;;
            *reference-*) run "window: every one looks as it did" '^[0-9]+ windows, [0-9]+ elements' crate shellship-desktop "$t" --nocapture ;;
            *clicks-*) run "window: what the pointer and the keys do" '[0-9]+ passed' crate shellship-desktop "$t" ;;
        esac
    done
    results
fi
if [ "${1:-}" = all ]; then
    for version in "gtk ${SHELLSHIP:-}" "qt ${SHELLSHIP_QT:-}"; do
        read -r kind program <<< "$version"
        if [ -x "$program" ]; then
            scripts/reference.sh "$kind" "$program" || failed=1
            scripts/press-everything.sh "$kind" "$program" || failed=1
            scripts/password-question.sh "$kind" "$program" || failed=1
        else echo "FAIL  $kind: there is no program to press, see \$SHELLSHIP and \$SHELLSHIP_QT"; failed=1; fi
    done
    scripts/security-check.sh || failed=1
fi
[ $failed = 0 ] && echo "All checks passed in $((SECONDS - began)) s." || echo "Not all checks passed."
exit $failed
