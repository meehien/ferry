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
#   sftponly    OpenSSH that allows SFTP and no commands (permissions, links, copies on the server)
#   login       prompts, keys, certificates, agent, jump hosts
#   badnetwork  a slow, distant or breaking network between (scripts/network/bad-network.py); 30 minutes, so only when asked for
# ENGINES picks the SSH engines (default: openssh builtin).
# Two runs at the same time need their own ITEST_DIR (default /itest), ITEST_USER
# (default dev, made if missing) and ITEST_PORT (default 2223, the first of 12).
set -euo pipefail
SRC=${SRC:-$(cd "$(dirname "$0")/.." && pwd)}
KINDS=${KINDS:-openssh scp nosubsystem shell busybox sftponly login}
ENGINES=${ENGINES:-openssh builtin}
ARGS="${*:-}"
U=${ITEST_USER:-dev}
D=${ITEST_DIR:-/itest}
P=${ITEST_PORT:-2223}
SFTP_SERVER=/usr/lib/ssh/sftp-server
rm -rf "${D:?}"/data/run "${D:?}"/data-*   # nothing of an earlier run that stopped
id "$U" >/dev/null 2>&1 || useradd -m -s /bin/bash "$U"
mkdir -p $D/data/run && chown $U $D $D/data $D/data/run && chmod 755 $D
ssh-keygen -A >/dev/null
groupadd -f shellshiptest && usermod -aG shellshiptest $U
usermod -p "*" $U   # useradd leaves the account locked ("!"), which sshd refuses
cd "$SRC"
for t in core/sftp_server core/login model/queue model/bad_network cli/scripts; do
    TEST=$(cargo test --release -p "shellship-${t%/*}" --test "${t#*/}" --no-run 2>&1 | tee /dev/stderr | sed -n 's/^ *Executable .*(\(.*\))$/\1/p')
    install -m 755 "$TEST" "$D/${t#*/}"
done
cargo build --release -p shellship-cli
install -m 755 "${CARGO_TARGET_DIR:-target}/release/shellship-cli" $D/shellship-cli
pids=()
cleanup() {
    [ "${#pids[@]}" = 0 ] || kill "${pids[@]}" 2>/dev/null || true
    [ ! -e $SFTP_SERVER.off ] || mv $SFTP_SERVER.off $SFTP_SERVER
}
trap cleanup EXIT

in_table() { # port: the kernel's table has a server on it
    grep -q "$(printf ':%04X 00000000:0000 0A' "$1")" /proc/net/tcp
}
free() { # port: with another server there, the tests would talk to the wrong one
    ! in_table "$1" || { echo "port $1 is in use" >&2; exit 2; }
}
listening() { # port: wait for the server
    until in_table "$1"; do kill -0 "${pids[-1]}"; done
}
openssh() { # port, extra configuration
    # The first value counts, so the extra configuration goes first.
    printf '%s\n' "Port $1" "ListenAddress 127.0.0.1" "$2" "PasswordAuthentication no" "KbdInteractiveAuthentication no" \
        "UsePAM no" "PidFile none" "MaxStartups 100" "PerSourcePenalties no" > "$D/sshd_$1"
    free "$1"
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
    printf 'Host itest-%s\n  Port %s\n  User %s\n' "$1" "$2" "$5" >> "$home/.ssh/config"
    install -d -o "$5" "$D/data-$5"
    for engine in $ENGINES; do
        echo "=== $1, $engine"
        su $U -c "XDG_RUNTIME_DIR=$D/data/run SHELLSHIP_TEST_HOST=itest-$1 SHELLSHIP_TEST_USER=$5 SHELLSHIP_TEST_DIR=$D/data-$5 SHELLSHIP_TEST_PORT=$2 \
            SHELLSHIP_TEST_PROTOCOL=$3 SHELLSHIP_TEST_EXPECT=$4 SHELLSHIP_TEST_ENGINE=$engine $D/sftp_server --test-threads=1 $ARGS"
        case $1 in openssh | shell)
            su $U -c "XDG_RUNTIME_DIR=$D/data/run SHELLSHIP_TEST_HOST=itest-$1 SHELLSHIP_TEST_DIR=$D/data-$5 SHELLSHIP_TEST_ENGINE=$engine SHELLSHIP_CLI=$D/shellship-cli $D/scripts --test-threads=1 $ARGS" ;;
        esac
        [ "$1" != openssh ] || queue "$2" "$engine"
    done
}

queue() { # port, engine: the transfer queue, which takes the engine from ShellShip's settings. The tests share one connection
    printf '[general]\nssh-engine=%s\n' "$2" > "$D/settings-$2.ini"
    su $U -c "SHELLSHIP_SETTINGS=$D/settings-$2.ini XDG_RUNTIME_DIR=$D/data/run SHELLSHIP_TEST_HOST=itest-openssh SHELLSHIP_TEST_DIR=$D/data-$U SHELLSHIP_TEST_PORT=$1 $D/queue --test-threads=1 $ARGS"
}

login() {
    local L=$D/login-data k
    rm -rf $L && install -d -m 700 -o $U $L
    printf '%s\n' '#!/bin/sh' '# Answers with the next line of $ANSWERS/answers; "-" is Cancel.' \
        'printf "%s\n" "$1" >> "$ANSWERS/asked"' 'a=$(head -n 1 "$ANSWERS/answers"); sed -i 1d "$ANSWERS/answers"' \
        '[ "$a" != - ] && [ -n "$a" ] && printf "%s\n" "$a"' > $L/askpass
    chmod 755 $L/askpass
    su $U -c "cd $L && for t in ed25519 rsa ecdsa; do ssh-keygen -q -t \$t -N '' -f \$t; done
        for k in ca signed other agent_only; do ssh-keygen -q -t ed25519 -N '' -f \$k; done
        ssh-keygen -q -t ed25519 -N 'key pass' -f locked
        ssh-keygen -q -t ed25519 -N 'key pass' -f other_locked
        ssh-keygen -q -t rsa -b 2048 -m PEM -N 'key pass' -f locked_pem
        ssh-keygen -q -s ca -I shellship-user -n $U signed.pub
        cat ed25519.pub rsa.pub ecdsa.pub locked.pub locked_pem.pub agent_only.pub >> ~/.ssh/authorized_keys
        printf 'Host itest-jump\n  Port $P\n  User $U\n' >> ~/.ssh/config"
    rm -f $D/host_ed25519*
    ssh-keygen -q -t ed25519 -N '' -f $D/host_ed25519
    ssh-keygen -q -s $L/ca -I shellship-host -h -n 127.0.0.1 $D/host_ed25519.pub
    usermod -p "$(openssl passwd -6 shellship-test-pw)" $U
    openssh $((P + 3)) "$(printf 'PasswordAuthentication yes\nMaxSessions 1\nSubsystem sftp %s' $SFTP_SERVER)"
    openssh $((P + 4)) "$(printf 'PasswordAuthentication yes\nAuthenticationMethods publickey,password\nSubsystem sftp %s' $SFTP_SERVER)"
    openssh $((P + 5)) "$(printf 'KbdInteractiveAuthentication yes\nUsePAM yes\nSubsystem sftp %s' $SFTP_SERVER)"
    openssh $((P + 6)) "$(printf 'HostKey %s\nHostCertificate %s\nTrustedUserCAKeys %s\nAuthorizedKeysFile none\nSubsystem sftp %s' \
        $D/host_ed25519 $D/host_ed25519-cert.pub $L/ca.pub $SFTP_SERVER)"
    for engine in $ENGINES; do
        echo "=== login, $engine"
        su $U -c "eval \$(ssh-agent) >/dev/null && ssh-add -q $L/agent_only && mv $L/agent_only $L/agent_only.hidden && echo \$SSH_AUTH_SOCK > $L/agent
            XDG_RUNTIME_DIR=$D/data/run SHELLSHIP_LOGIN_DIR=$L SHELLSHIP_TEST_ENGINE=$engine $D/login --test-threads=1 $ARGS; r=\$?
            mv $L/agent_only.hidden $L/agent_only; ssh-agent -k >/dev/null; exit \$r"
    done
    usermod -p "*" $U
}

badnetwork() {
    install -m 755 scripts/network/bad-network.py $D/bad-network.py
    printf 'Host itest-direct\n  Port %s\nHost itest-bad\n  Port %s\nHost itest-quick\n  Port %s\n  ServerAliveInterval 1\n  ServerAliveCountMax 3\n  ConnectTimeout 5\n' \
        "$P" $((P + 8)) $((P + 9)) >> "$home/.ssh/config"
    for p in 8 9 10 11; do free $((P + p)); done
    install -d -o $U $D/data-$U
    for engine in $ENGINES; do
        for protocol in ${PROTOCOLS:-sftp scp}; do
            echo "=== badnetwork, $engine, $protocol"
            su $U -c "XDG_RUNTIME_DIR=$D/data/run SHELLSHIP_TEST_DIR=$D/data-$U SHELLSHIP_TEST_PORT=$P SHELLSHIP_TEST_ENGINE=$engine SHELLSHIP_TEST_PROTOCOL=$protocol \
                SHELLSHIP_TEST_RELAY=$D/bad-network.py SHELLSHIP_TEST_RELAY_PORT=$((P + 8)) $D/bad_network --test-threads=1 $ARGS"
        done
    done
}

openssh $P "Subsystem sftp $SFTP_SERVER"
openssh $((P + 1)) ""
for kind in $KINDS; do
    case $kind in
    openssh) run openssh $P auto SFTP $U ;;
    scp) run scp $P scp SCP $U ;;
    nosubsystem) run nosubsystem $((P + 1)) auto SFTP $U ;;
    shell)
        mv $SFTP_SERVER $SFTP_SERVER.off
        run shell $((P + 1)) auto SCP $U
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
        usermod -p "*" -aG shellshiptest router
        install -d -m 700 -o router ~router/.ssh
        install -m 600 -o router "$home/.ssh/id_ed25519.pub" ~router/.ssh/authorized_keys
        [ -f $D/dropbear_key ] || dropbearkey -t ed25519 -f $D/dropbear_key >/dev/null 2>&1
        free $((P + 2))
        dropbear -F -E -s -p 127.0.0.1:$((P + 2)) -r $D/dropbear_key -P $D/dropbear.pid 2>$D/dropbear.log & pids+=($!)
        listening $((P + 2))
        mv $SFTP_SERVER $SFTP_SERVER.off
        run busybox $((P + 2)) auto SCP router
        mv $SFTP_SERVER.off $SFTP_SERVER
        ;;
    sftponly)
        openssh $((P + 7)) "$(printf 'Subsystem sftp internal-sftp\nForceCommand internal-sftp')"
        ARGS="permissions_and_owners copies_on_the_server finds_files new_files_and_links links_in_folders archives sizes_of_folders" run sftponly $((P + 7)) sftp SFTP $U
        ;;
    login) login ;;
    badnetwork) badnetwork ;;
    *) echo "unknown kind $kind" >&2; exit 2 ;;
    esac
done
