#!/bin/bash
# Run shellship-core's integration tests against throwaway servers of several
# kinds. As root inside the dev container (see docker/Dockerfile), with the
# repository at /src:
#   scripts/test-integration.sh [test arguments]
# KINDS picks some of them (default: all):
#   openssh     OpenSSH with SFTP
#   scp         the same server, SCP chosen
#   nosubsystem OpenSSH without the SFTP subsystem, sftp-server installed
#   shell       OpenSSH without any SFTP: ShellShip falls back to SCP
#   busybox     Dropbear and BusyBox as on a small router: no SFTP, scp or stat
set -euo pipefail
SRC=${SRC:-$(cd "$(dirname "$0")/.." && pwd)}
KINDS=${KINDS:-openssh scp nosubsystem shell busybox}
ARGS="${*:-}"
U=dev
D=/itest
SFTP_SERVER=/usr/lib/ssh/sftp-server
mkdir -p $D/data/run && chown $U $D $D/data $D/data/run && chmod 755 $D
ssh-keygen -A >/dev/null
usermod -p "*" $U   # useradd leaves the account locked ("!"), which sshd refuses
cd "$SRC"
TEST=$(cargo test --release -p shellship-core --test sftp_server --no-run 2>&1 | tee /dev/stderr | sed -n 's/^ *Executable .*(\(.*\))$/\1/p')
install -m 755 "$TEST" $D/sftp_server
pids=()
cleanup() {
    [ "${#pids[@]}" = 0 ] || kill "${pids[@]}" 2>/dev/null || true
    [ ! -e $SFTP_SERVER.off ] || mv $SFTP_SERVER.off $SFTP_SERVER
}
trap cleanup EXIT

listening() { # port: wait until the kernel's table shows the server
    local hex
    hex=$(printf ':%04X 00000000:0000 0A' "$1")
    until grep -q "$hex" /proc/net/tcp; do kill -0 "${pids[-1]}"; done
}
openssh() { # port, extra configuration
    printf '%s\n' "Port $1" "ListenAddress 127.0.0.1" "PasswordAuthentication no" "KbdInteractiveAuthentication no" \
        "UsePAM no" "PidFile none" "$2" > "$D/sshd_$1"
    /usr/sbin/sshd -D -f "$D/sshd_$1" & pids+=($!)
    listening "$1"
}

keys_and_config='mkdir -p ~/.ssh && chmod 700 ~/.ssh
[ -f ~/.ssh/id_ed25519 ] || ssh-keygen -q -t ed25519 -N "" -f ~/.ssh/id_ed25519
cat ~/.ssh/id_ed25519.pub > ~/.ssh/authorized_keys
printf "Host itest-*\n  HostName 127.0.0.1\n  StrictHostKeyChecking no\n  UserKnownHostsFile /dev/null\n  LogLevel ERROR\n" > ~/.ssh/config'
su $U -c "$keys_and_config"
home=$(getent passwd $U | cut -d: -f6)

run() { # kind, port, protocol, expected protocol, login user
    echo "=== $1"
    printf 'Host itest-%s\n  Port %s\n  User %s\n' "$1" "$2" "$5" >> "$home/.ssh/config"
    install -d -o "$5" "$D/data-$5"
    su $U -c "XDG_RUNTIME_DIR=$D/data/run SHELLSHIP_TEST_HOST=itest-$1 SHELLSHIP_TEST_USER=$5 SHELLSHIP_TEST_DIR=$D/data-$5 SHELLSHIP_TEST_PORT=$2 \
        SHELLSHIP_TEST_PROTOCOL=$3 SHELLSHIP_TEST_EXPECT=$4 $D/sftp_server --test-threads=1 $ARGS"
}

openssh 2223 "Subsystem sftp $SFTP_SERVER"
openssh 2224 ""
for kind in $KINDS; do
    case $kind in
    openssh) run openssh 2223 auto SFTP $U ;;
    scp) run scp 2223 scp SCP $U ;;
    nosubsystem) run nosubsystem 2224 auto SFTP $U ;;
    shell)
        mv $SFTP_SERVER $SFTP_SERVER.off
        run shell 2224 auto SCP $U
        mv $SFTP_SERVER.off $SFTP_SERVER
        ;;
    busybox)
        # A user whose shell finds nothing but BusyBox, and prints a greeting.
        rm -rf $D/bin && mkdir -p $D/bin
        for a in $(busybox --list); do
            case $a in stat|scp|busybox) ;; *) ln -s /usr/bin/busybox $D/bin/"$a" ;; esac
        done
        printf '#!%s/bin/ash\nPATH=%s/bin; export PATH\necho Welcome to the router\nexec %s/bin/ash "$@"\n' $D $D $D > $D/router-shell
        chmod 755 $D/router-shell
        grep -q $D/router-shell /etc/shells || echo $D/router-shell >> /etc/shells
        id router >/dev/null 2>&1 || useradd -m -s $D/router-shell router
        usermod -p "*" router
        install -d -m 700 -o router ~router/.ssh
        install -m 600 -o router "$home/.ssh/id_ed25519.pub" ~router/.ssh/authorized_keys
        [ -f $D/dropbear_key ] || dropbearkey -t ed25519 -f $D/dropbear_key >/dev/null 2>&1
        dropbear -F -E -s -p 127.0.0.1:2225 -r $D/dropbear_key -P $D/dropbear.pid 2>$D/dropbear.log & pids+=($!)
        listening 2225
        mv $SFTP_SERVER $SFTP_SERVER.off
        run busybox 2225 auto SCP router
        mv $SFTP_SERVER.off $SFTP_SERVER
        ;;
    *) echo "unknown kind $kind" >&2; exit 2 ;;
    esac
done
