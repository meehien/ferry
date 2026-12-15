#!/bin/sh
# Install Ferry from a source checkout.
#   scripts/install.sh                 → ~/.local (no root)
#   sudo scripts/install.sh /usr       → system-wide
#   DESTDIR=pkg scripts/install.sh /usr  (packaging)
# Build first: cargo build --release -p ferry-app
set -eu
PREFIX=${1:-$HOME/.local}
D=${DESTDIR:-}
SRC=$(cd "$(dirname "$0")/.." && pwd)
install -Dm755 "$SRC/target/release/ferry" "$D$PREFIX/bin/ferry"
install -Dm644 "$SRC/packaging/io.github.meehien.Ferry.desktop" "$D$PREFIX/share/applications/io.github.meehien.Ferry.desktop"
install -Dm644 "$SRC/packaging/io.github.meehien.Ferry.metainfo.xml" "$D$PREFIX/share/metainfo/io.github.meehien.Ferry.metainfo.xml"
install -Dm644 "$SRC/packaging/icons/io.github.meehien.Ferry.svg" "$D$PREFIX/share/icons/hicolor/scalable/apps/io.github.meehien.Ferry.svg"
install -Dm644 "$SRC/packaging/icons/io.github.meehien.Ferry-symbolic.svg" "$D$PREFIX/share/icons/hicolor/symbolic/apps/io.github.meehien.Ferry-symbolic.svg"
install -Dm644 "$SRC/packaging/ferry-open.desktop" "$D$PREFIX/share/kio/servicemenus/ferry-open.desktop"
install -Dm644 "$SRC/packaging/ferry-nautilus.py" "$D$PREFIX/share/nautilus-python/extensions/ferry-nautilus.py"
# D-Bus activation needs the absolute path of the binary.
mkdir -p "$D$PREFIX/share/dbus-1/services"
sed "s|/usr/bin/ferry|$PREFIX/bin/ferry|" "$SRC/packaging/io.github.meehien.Ferry.service" > "$D$PREFIX/share/dbus-1/services/io.github.meehien.Ferry.service"
if [ -z "$D" ]; then
    command -v update-desktop-database >/dev/null && update-desktop-database -q "$PREFIX/share/applications" || true
    command -v gtk-update-icon-cache >/dev/null && gtk-update-icon-cache -qtf "$PREFIX/share/icons/hicolor" || true
fi
echo "Installed Ferry to $D$PREFIX"
