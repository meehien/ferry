#!/bin/sh
# Install ShellShip from a source checkout.
#   scripts/install.sh                 → ~/.local (no root)
#   sudo scripts/install.sh /usr       → system-wide
#   DESTDIR=pkg scripts/install.sh /usr  (packaging)
# Build first: cargo build --release -p shellship-app, and for the Qt front end
# cmake -S crates/shellship-qt/cpp -B build-qt -G Ninja -DCMAKE_BUILD_TYPE=Release && cmake --build build-qt
set -eu
PREFIX=${1:-$HOME/.local}
D=${DESTDIR:-}
SRC=$(cd "$(dirname "$0")/.." && pwd)
install -Dm755 "$SRC/target/release/shellship" "$D$PREFIX/bin/shellship"
# The Qt front end, when built: `shellship` hands over to it on Plasma and LXQt.
if [ -x "$SRC/build-qt/shellship-qt" ]; then
    install -Dm755 "$SRC/build-qt/shellship-qt" "$D$PREFIX/bin/shellship-qt"
fi
install -Dm644 "$SRC/packaging/io.github.meehien.ShellShip.desktop" "$D$PREFIX/share/applications/io.github.meehien.ShellShip.desktop"
install -Dm644 "$SRC/packaging/io.github.meehien.ShellShip.metainfo.xml" "$D$PREFIX/share/metainfo/io.github.meehien.ShellShip.metainfo.xml"
install -Dm644 "$SRC/packaging/icons/io.github.meehien.ShellShip.svg" "$D$PREFIX/share/icons/hicolor/scalable/apps/io.github.meehien.ShellShip.svg"
install -Dm644 "$SRC/packaging/icons/io.github.meehien.ShellShip-symbolic.svg" "$D$PREFIX/share/icons/hicolor/symbolic/apps/io.github.meehien.ShellShip-symbolic.svg"
install -Dm644 "$SRC/packaging/shellship-open.desktop" "$D$PREFIX/share/kio/servicemenus/shellship-open.desktop"
install -Dm644 "$SRC/packaging/shellship-nautilus.py" "$D$PREFIX/share/nautilus-python/extensions/shellship-nautilus.py"
# D-Bus activation needs the absolute path of the binary.
mkdir -p "$D$PREFIX/share/dbus-1/services"
sed "s|/usr/bin/shellship|$PREFIX/bin/shellship|" "$SRC/packaging/io.github.meehien.ShellShip.service" > "$D$PREFIX/share/dbus-1/services/io.github.meehien.ShellShip.service"
if [ -z "$D" ]; then
    command -v update-desktop-database >/dev/null && update-desktop-database -q "$PREFIX/share/applications" || true
    command -v gtk-update-icon-cache >/dev/null && gtk-update-icon-cache -qtf "$PREFIX/share/icons/hicolor" || true
fi
echo "Installed ShellShip to $D$PREFIX"
