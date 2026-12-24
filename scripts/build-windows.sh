#!/bin/sh
# Builds ShellShip.exe and shellship-cli.exe for Windows (x86-64) in a container: scripts/build-windows.sh [FOLDER]
# Each of them is one file that needs nothing else. The compiler's files are kept in the volumes shellship-windows-cargo and
# shellship-windows-target. ENGINE is the container program (default: podman), BUILD_OPTIONS and RUN_OPTIONS are for it.
set -e
cd "$(dirname "$0")/.."
OUT=${1:-dist}
E=${ENGINE:-podman}
# shellcheck disable=SC2086
$E build -q $BUILD_OPTIONS -t shellship-windows-build -f packaging/windows/Containerfile packaging/windows >&2
mkdir -p "$OUT"
# The sources and the result go through a pipe, so that the container needs no folder of this computer.
# The files get new times (-m). Cargo compares only these, so it could take what it made from other sources for new.
# shellcheck disable=SC2086
git ls-files -co --exclude-standard | while read -r f; do if [ -f "$f" ]; then echo "$f"; fi; done | tar -cf - -T - |
  $E run --rm -i $RUN_OPTIONS -v shellship-windows-cargo:/usr/local/cargo/registry -v shellship-windows-target:/target shellship-windows-build sh -c '
    set -e
    tar -xmf - -C /src
    cargo build --locked --release --target x86_64-pc-windows-gnu -p shellship-desktop -p shellship-cli >&2
    cd /target/x86_64-pc-windows-gnu/release
    mkdir -p out && cp shellship-desktop.exe out/ShellShip.exe && cp shellship-cli.exe out/
    x86_64-w64-mingw32-strip out/*.exe
    # Only what every Windows has.
    for f in out/*.exe; do
      if x86_64-w64-mingw32-objdump -p "$f" | grep -i "DLL Name: lib" >&2; then echo "$f needs a library of the compiler" >&2; exit 1; fi
    done
    tar -C out -cf - ShellShip.exe shellship-cli.exe' | tar -xf - -C "$OUT"
ls -l "$OUT/ShellShip.exe" "$OUT/shellship-cli.exe"
