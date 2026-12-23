#!/bin/sh
# Builds ShellShip.app for Apple Silicon on a Mac, with the compiler in Podman: the Mac gets only the app.
# It takes the sources as a tar stream. In a checkout on the Mac:
#   git archive HEAD | sh scripts/build-macos.sh /Applications
# From a checkout on another computer:
#   ssh mac 'cat > "$TMPDIR/build-macos.sh"' < scripts/build-macos.sh
#   git archive HEAD | ssh mac 'sh "$TMPDIR/build-macos.sh" /Applications'
# It needs Podman with its machine, and the Command Line Tools (xcode-select --install). Apple allows their SDK only on
# Apple hardware, so the build is done in the Mac's own Podman machine. The image shellship-mac-build and the volumes
# shellship-mac-sdk, -src, -cargo and -target are kept. The machine is started if it is stopped, and stopped again at the end.
# PODMAN is the program (default: the one in PATH, else the usual places), OPTIONS is for its containers, volumes and image.
# shellcheck disable=SC2086
set -e
OUT=${1:?the folder for ShellShip.app}
P=${PODMAN:-$(command -v podman || ls /opt/homebrew/bin/podman /opt/podman/bin/podman /usr/local/bin/podman 2>/dev/null | head -1)}
[ -x "$P" ] || { echo "no podman found" >&2; exit 1; }
SDKS=$(xcode-select -p)/SDKs
[ -d "$SDKS" ] || SDKS=$(xcode-select -p)/Platforms/MacOSX.platform/Developer/SDKs
SDK=$(cd "$SDKS/MacOSX.sdk" 2>/dev/null && pwd -P) || { echo "no macOS SDK: xcode-select --install" >&2; exit 1; }
L=${OPTIONS:-}
tmp=$(mktemp -d)
started=
cleanup() {
  rm -rf "$tmp"
  [ -n "$started" ] && "$P" machine stop >/dev/null 2>&1 || true
}
trap cleanup EXIT
if ! "$P" info >/dev/null 2>&1; then
  "$P" machine start >/dev/null
  started=1
fi
cat > "$tmp/src.tar"
tar -xf "$tmp/src.tar" -C "$tmp" packaging/macos
"$P" build -q $L -t shellship-mac-build -f "$tmp/packaging/macos/Containerfile" "$tmp/packaging/macos" >/dev/null
for v in shellship-mac-sdk shellship-mac-src shellship-mac-cargo shellship-mac-target; do
  "$P" volume exists $v || "$P" volume create $L $v >/dev/null
done
# The SDK is copied again only when the Command Line Tools have another one.
if [ "$("$P" run --rm $L -v shellship-mac-sdk:/sdk:ro shellship-mac-build cat /sdk/.from 2>/dev/null)" != "$SDK" ]; then
  echo "copying $SDK into Podman"
  COPYFILE_DISABLE=1 tar -C "$SDK" -cf - . | "$P" run --rm -i $L -v shellship-mac-sdk:/sdk shellship-mac-build \
    sh -c "find /sdk -mindepth 1 -delete; tar -xf - -C /sdk 2>/dev/null; echo '$SDK' > /sdk/.from"
fi
# The files get new times (-m). Cargo compares only these, so it could take what it made from other sources for new.
"$P" run --rm -i $L -v shellship-mac-src:/src shellship-mac-build \
  sh -c 'find /src -mindepth 1 -delete; tar -xmf - -C /src' < "$tmp/src.tar"
mkdir "$tmp/app"
"$P" run --rm $L -v shellship-mac-src:/src -v shellship-mac-sdk:/sdk:ro -v shellship-mac-cargo:/usr/local/cargo/registry -v shellship-mac-target:/target shellship-mac-build sh -c '
    set -e
    cargo build --locked --release --target aarch64-apple-darwin -p shellship-desktop -p shellship-cli >&2
    A=/target/ShellShip.app/Contents
    rm -rf /target/ShellShip.app /target/ShellShip.iconset && mkdir -p $A/MacOS $A/Resources /target/ShellShip.iconset
    cp /target/aarch64-apple-darwin/release/shellship-desktop $A/MacOS/shellship
    cp /target/aarch64-apple-darwin/release/shellship-cli $A/MacOS/
    llvm-strip -x $A/MacOS/shellship $A/MacOS/shellship-cli
    # The icon on a tile, as macOS has them in the Dock: 824 of 1024 points, in the middle. In the program it stays without.
    { cat packaging/macos/icon-tile.svg; grep "<path" packaging/icons/io.github.meehien.ShellShip.svg; echo "</g></svg>"; } > /tmp/icon.svg
    draw() { rsvg-convert -w $1 -h $1 /tmp/icon.svg -o /target/ShellShip.iconset/icon_$2.png; }
    for w in 16 32 128 256 512; do draw $w ${w}x$w; draw $((2 * w)) ${w}x$w@2x; done
    V=$(sed -n "s/^version = \"\(.*\)\"/\1/p" Cargo.toml | head -1)
    sed "s/VERSION/$V/" packaging/macos/Info.plist > $A/Info.plist
    tar -C /target -cf - ShellShip.app ShellShip.iconset' | tar -xf - -C "$tmp/app"
iconutil -c icns -o "$tmp/app/ShellShip.app/Contents/Resources/ShellShip.icns" "$tmp/app/ShellShip.iconset"
# Signed for this computer. The requirement is the name only, so that the keychain knows the next build as the same app.
codesign --force --deep --sign - --identifier io.github.meehien.ShellShip --requirements '=designated => identifier "io.github.meehien.ShellShip"' "$tmp/app/ShellShip.app"
mkdir -p "$OUT"
rm -rf "$OUT/ShellShip.app"
mv "$tmp/app/ShellShip.app" "$OUT/"
echo "built $OUT/ShellShip.app (the command line: $OUT/ShellShip.app/Contents/MacOS/shellship-cli)"
