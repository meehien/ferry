# Build/test/benchmark image for ShellShip:
#   docker build -t shellship-dev docker/
FROM archlinux:latest
RUN pacman -Syu --noconfirm --needed base-devel git rust clang mold pkgconf \
      gtk4 libadwaita openssh rsync tar iproute2 python \
      xorg-server-xvfb xdotool imagemagick noto-fonts adwaita-icon-theme breeze-icons \
      gnome-keyring xcompmgr weston
ARG UID=1001
ARG GID=1001
RUN groupadd -g $GID dev && useradd -m -u $UID -g $GID dev
