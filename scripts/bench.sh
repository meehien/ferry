#!/bin/bash
# ShellShip transfer benchmark against sftp, scp, scp -O and rsync.
#
# Runs as root inside the dev container (needs --cap-add NET_ADMIN for tc):
#   docker run --rm --cap-add NET_ADMIN -v "$PWD:/src" shellship-dev /src/scripts/bench.sh [scenario...]
# Scenarios: local lan wan50 wan150 (default: all). Results: Markdown on stdout.
#
# Every run starts cold (new SSH connection), output of ShellShip runs is
# checksum-verified, and the loopback link is shaped with netem (MTU 1500).
set -euo pipefail

SRC=${SRC:-$(cd "$(dirname "$0")/.." && pwd)}
SHELLSHIP=${SHELLSHIP:-$SRC/target/release/shellship-cli}
B=/bench
U=dev
TIMEOUT=${TIMEOUT:-60}
SHELLSHIP_ONLY=${SHELLSHIP_ONLY:-}  # set to 1 to skip the reference tools

log() { echo "$*" >&2; }

setup_sshd() {
    mkdir -p $B/remote $B/local && chown -R $U $B
    ssh-keygen -A >/dev/null
    usermod -p "*" $U  # useradd leaves the account locked ("!"), which sshd refuses
    cat > $B/sshd_config <<EOF
Port 2222
ListenAddress 127.0.0.1
PasswordAuthentication no
KbdInteractiveAuthentication no
UsePAM no
PidFile $B/sshd.pid
Subsystem sftp /usr/lib/ssh/sftp-server
EOF
    /usr/sbin/sshd -f $B/sshd_config
    su $U -c 'mkdir -p ~/.ssh && chmod 700 ~/.ssh && rm -f ~/.ssh/id_ed25519* && ssh-keygen -q -t ed25519 -N "" -f ~/.ssh/id_ed25519 &&
              cp ~/.ssh/id_ed25519.pub ~/.ssh/authorized_keys &&
              printf "Host bench\n  HostName 127.0.0.1\n  Port 2222\n  StrictHostKeyChecking accept-new\n  UserKnownHostsFile ~/.ssh/known_hosts\n" > ~/.ssh/config'
    su $U -c 'ssh -o BatchMode=yes bench true'
}

make_data() { # make_data <bigMiB> <nfiles>
    local big=$1 n=$2
    rm -rf $B/remote/* $B/local/*
    su $U -c "head -c ${big}M /dev/urandom > $B/remote/big.bin && cp $B/remote/big.bin $B/local/big.bin"
    # A source tree: n files of 1-64 KiB spread over directories.
    su $U -c "mkdir -p $B/remote/tree && cd $B/remote/tree && for i in \$(seq 1 $n); do d=d\$((i % 40)); mkdir -p \$d; head -c \$(( (RANDOM % 64 + 1) * 1024 )) /dev/urandom > \$d/f\$i; done && cp -a $B/remote/tree $B/local/tree"
    BIG_BYTES=$(stat -c %s $B/remote/big.bin)
    TREE_BYTES=$(du -sb $B/remote/tree | cut -f1)
    TREE_FILES=$n
    BIG_SUM=$(sha256sum < $B/remote/big.bin)
    TREE_SUM=$(cd $B/remote/tree && find . -type f -print0 | sort -z | xargs -0 sha256sum | sha256sum)
}

shape() { # shape <one-way delay ms> <rate or ""> ; empty delay = no shaping
    tc qdisc del dev lo root 2>/dev/null || true
    ip link set lo mtu 1500
    if [ -n "$1" ]; then
        tc qdisc add dev lo root netem delay "${1}ms" ${2:+rate $2} limit 200000
    fi
}

cold() { # drop shared connections so every tool starts from scratch
    su $U -c 'for s in ${XDG_RUNTIME_DIR:-/tmp}/shellship/cm-*; do [ -S "$s" ] && ssh -o ControlPath="$s" -O exit bench 2>/dev/null; done; true'
}

other() { [ -n "$SHELLSHIP_ONLY" ] || run "$@"; }

run() { # run <label> <bytes> <files> <verify:big|tree|none> <command...>
    local label=$1 bytes=$2 files=$3 verify=$4; shift 4
    rm -rf $B/out && su $U -c "mkdir -p $B/out" && su $U -c "rm -rf $B/remote/up && mkdir -p $B/remote/up"
    cold
    local t0 t1 status=ok
    t0=$(date +%s.%N)
    if ! timeout $TIMEOUT su $U -c "$*" >/dev/null 2>$B/err; then
        status="failed"
        [ $? -eq 124 ] || true
    fi
    t1=$(date +%s.%N)
    local secs; secs=$(echo "$t1 - $t0" | bc -l)
    if [ "$status" = ok ]; then
        case $verify in
            big-get)  [ "$(sha256sum < $B/out/big.bin)" = "$BIG_SUM" ] || status="BAD DATA" ;;
            big-put)  [ "$(sha256sum < $B/remote/up/big.bin)" = "$BIG_SUM" ] || status="BAD DATA" ;;
            tree-get) [ "$(cd $B/out/tree && find . -type f -print0 | sort -z | xargs -0 sha256sum | sha256sum)" = "$TREE_SUM" ] || status="BAD DATA" ;;
            tree-put) [ "$(cd $B/remote/up/tree && find . -type f -print0 | sort -z | xargs -0 sha256sum | sha256sum)" = "$TREE_SUM" ] || status="BAD DATA" ;;
        esac
    fi
    if (( $(echo "$secs >= $TIMEOUT - 1" | bc -l) )); then status="timeout"; fi
    local mibs; mibs=$(echo "$bytes / 1048576 / $secs" | bc -l)
    if [ "$status" = ok ]; then
        printf "| %s | %.2f | %.1f |\n" "$label" "$secs" "$mibs"
    else
        printf "| %s | %s | — |\n" "$label" "$status ($(head -c 80 $B/err | tr '\n' ' '))"
    fi
}

scenario() { # scenario <name> <delay> <rate> <bigMiB> <nfiles>
    local name=$1 delay=$2 rate=$3
    log "== $name"
    shape "" ""
    make_data "$4" "$5"
    shape "$delay" "$rate"
    local F="$SHELLSHIP bench" R=$B/remote L=$B/local O=$B/out
    echo
    echo "### $name: ${delay:-0} ms one-way delay${rate:+, $rate}; ${4} MiB file; tree of $TREE_FILES files ($(( TREE_BYTES / 1048576 )) MiB)"
    echo
    echo "| Download, one large file | seconds | MiB/s |"
    echo "|---|---|---|"
    run "shellship (4 channels)" $BIG_BYTES 1 big-get "$F get $R/big.bin $O/big.bin"
    run "shellship (1 channel)" $BIG_BYTES 1 big-get "$F get --channels 1 $R/big.bin $O/big.bin"
    run "shellship (4 TCP connections)" $BIG_BYTES 1 big-get "$F get --connections 4 $R/big.bin $O/big.bin"
    run "shellship (8 TCP connections)" $BIG_BYTES 1 big-get "$F get --channels 8 --connections 8 $R/big.bin $O/big.bin"
    other "sftp" $BIG_BYTES 1 big-get "sftp -q bench:$R/big.bin $O/big.bin"
    other "scp" $BIG_BYTES 1 big-get "scp -q bench:$R/big.bin $O/big.bin"
    other "scp -O (legacy)" $BIG_BYTES 1 big-get "scp -O -q bench:$R/big.bin $O/big.bin"
    other "rsync" $BIG_BYTES 1 big-get "rsync -a bench:$R/big.bin $O/big.bin"
    echo
    echo "| Upload, one large file | seconds | MiB/s |"
    echo "|---|---|---|"
    run "shellship (4 channels)" $BIG_BYTES 1 big-put "$F put $L/big.bin $R/up/big.bin"
    run "shellship (1 channel)" $BIG_BYTES 1 big-put "$F put --channels 1 $L/big.bin $R/up/big.bin"
    run "shellship (4 TCP connections)" $BIG_BYTES 1 big-put "$F put --connections 4 $L/big.bin $R/up/big.bin"
    run "shellship (8 TCP connections)" $BIG_BYTES 1 big-put "$F put --channels 8 --connections 8 $L/big.bin $R/up/big.bin"
    other "sftp" $BIG_BYTES 1 big-put "echo 'put $L/big.bin $R/up/big.bin' | sftp -q -b - bench"
    other "scp" $BIG_BYTES 1 big-put "scp -q $L/big.bin bench:$R/up/big.bin"
    other "scp -O (legacy)" $BIG_BYTES 1 big-put "scp -O -q $L/big.bin bench:$R/up/big.bin"
    other "rsync" $BIG_BYTES 1 big-put "rsync -a $L/big.bin bench:$R/up/big.bin"
    echo
    echo "| Download, tree of small files | seconds | MiB/s |"
    echo "|---|---|---|"
    run "shellship (sftp, 32 files in flight)" $TREE_BYTES $TREE_FILES tree-get "$F get-dir $R/tree $O/tree"
    run "shellship (sftp, 128 in flight, 4 connections)" $TREE_BYTES $TREE_FILES tree-get "$F get-dir --files 128 --connections 4 $R/tree $O/tree"
    run "shellship (tar stream)" $TREE_BYTES $TREE_FILES tree-get "$F get-dir --tar $R/tree $O/tree"
    other "sftp -r" $TREE_BYTES $TREE_FILES tree-get "sftp -q -r bench:$R/tree $O/tree"
    other "scp -r" $TREE_BYTES $TREE_FILES tree-get "scp -q -r bench:$R/tree $O/tree"
    other "rsync -a" $TREE_BYTES $TREE_FILES tree-get "rsync -a bench:$R/tree $O/"
    echo
    echo "| Upload, tree of small files | seconds | MiB/s |"
    echo "|---|---|---|"
    run "shellship (sftp, 32 files in flight)" $TREE_BYTES $TREE_FILES tree-put "$F put-dir $L/tree $R/up/tree"
    run "shellship (sftp, 128 in flight, 4 connections)" $TREE_BYTES $TREE_FILES tree-put "$F put-dir --files 128 --connections 4 $L/tree $R/up/tree"
    run "shellship (tar stream)" $TREE_BYTES $TREE_FILES tree-put "$F put-dir --tar $L/tree $R/up/tree"
    other "sftp -r" $TREE_BYTES $TREE_FILES tree-put "echo 'put -r $L/tree $R/up/tree' | sftp -q -b - bench"
    other "scp -r" $TREE_BYTES $TREE_FILES tree-put "scp -q -r $L/tree bench:$R/up/tree"
    other "rsync -a" $TREE_BYTES $TREE_FILES tree-put "rsync -a $L/tree bench:$R/up/"
    shape "" ""
}

command -v bc >/dev/null || pacman -S --noconfirm --needed bc >/dev/null 2>&1
setup_sshd
echo "## ShellShip M0 benchmark ($(date -u +%Y-%m-%d), $(ssh -V 2>&1), $(nproc) CPUs)"
for s in ${@:-local lan wan50 wan150}; do
    case $s in
        local)  scenario "local (no shaping)" "" "" 1024 4000 ;;
        lan)    scenario "LAN (1 ms RTT, 1 Gbit/s)" 0.5 1gbit 1024 4000 ;;
        wan50)  scenario "WAN (50 ms RTT, 1 Gbit/s)" 25 1gbit 256 1000 ;;
        wan150) scenario "far (150 ms RTT, 1 Gbit/s)" 75 1gbit 128 300 ;;
    esac
done
kill "$(cat $B/sshd.pid)" 2>/dev/null || true
