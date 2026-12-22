# Build/test/benchmark image for ShellShip:
#   docker build -t shellship-dev docker/
FROM archlinux:latest
RUN pacman -Syu --noconfirm --needed base-devel git rust clang mold pkgconf \
      cargo-audit gtk4 libadwaita openssh dropbear busybox rsync tar zip unzip iproute2 python \
      xorg-server-xvfb xdotool imagemagick noto-fonts adwaita-icon-theme breeze-icons \
      gnome-keyring xcompmgr weston
# The Qt front end: Qt 6 Widgets and D-Bus, CMake; Breeze (style and icons) to see it as on Plasma.
RUN pacman -Syu --noconfirm --needed qt6-base qt6-svg qt6-wayland cmake ninja breeze
ARG UID=1001
ARG GID=1001
RUN groupadd -g $GID dev && useradd -m -u $UID -g $GID dev
