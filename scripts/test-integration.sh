#!/bin/bash
# Run shellship-core's integration tests against a throwaway OpenSSH server.
# As root inside the dev container:
#   docker run --rm -v "$PWD:/src" -w /src shellship-dev scripts/test-integration.sh
set -euo pipefail
SRC=${SRC:-$(cd "$(dirname "$0")/.." && pwd)}
U=dev
D=/itest
mkdir -p $D/data && chown -R $U $D
ssh-keygen -A >/dev/null
usermod -p "*" $U   # useradd leaves the account locked ("!"), which sshd refuses
cat > $D/sshd_config <<EOF
Port 2223
ListenAddress 127.0.0.1
PasswordAuthentication no
KbdInteractiveAuthentication no
UsePAM no
PidFile $D/sshd.pid
Subsystem sftp /usr/lib/ssh/sftp-server
EOF
/usr/sbin/sshd -f $D/sshd_config
trap 'kill "$(cat $D/sshd.pid)" 2>/dev/null || true' EXIT
su $U -c 'mkdir -p ~/.ssh && chmod 700 ~/.ssh && [ -f ~/.ssh/id_ed25519 ] || ssh-keygen -q -t ed25519 -N "" -f ~/.ssh/id_ed25519;
          cat ~/.ssh/id_ed25519.pub >> ~/.ssh/authorized_keys;
          grep -q "^Host itest" ~/.ssh/config 2>/dev/null || printf "Host itest\n  HostName 127.0.0.1\n  Port 2223\n  StrictHostKeyChecking accept-new\n" >> ~/.ssh/config'
su $U -c "cd '$SRC' && SHELLSHIP_TEST_HOST=itest SHELLSHIP_TEST_DIR=$D/data SHELLSHIP_TEST_PORT=2223 cargo test --release -p shellship-core -- --test-threads=1 ${*:-}"
