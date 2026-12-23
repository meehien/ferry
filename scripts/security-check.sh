#!/bin/bash
# Checks the security promises of docs/security.md and says PASS or FAIL for
# each. As root inside the dev container (see docker/Dockerfile), with the
# repository at /src:
#   scripts/security-check.sh           all checks
#   scripts/security-check.sh reviewed  only the list of reviewed code
#   scripts/security-check.sh accept    write that list again, after a review
#   SHELLSHIP_CLI=... scripts/security-check.sh hostile
#                                       only the hostile server, with that program
set -u -o pipefail
SRC=${SRC:-$(cd "$(dirname "$0")/.." && pwd)}
cd "$SRC" || exit 1
LIST=scripts/security/reviewed.txt
LOGS=$(mktemp -d)
failed=0

result() { # name, 0 = passed, log
    if [ "$2" = 0 ]; then echo "PASS  $1"; else echo "FAIL  $1"; failed=1; [ -z "${3:-}" ] || tail -n 25 "$3" | sed 's/^/      /'; fi
}

# Code that can do harm when it is wrong: programs that are started, shells,
# passphrase options, temporary folders, file modes, output, rich text. Lines
# without their numbers, so that only a new or changed one shows. Unsafe
# blocks are counted in each file. Test code is left out.
reviewed() {
    local f
    find crates \( -name '*.rs' -o -name '*.cpp' \) ! -path '*/tests/*' ! -path '*/examples/*' | LC_ALL=C sort | while read -r f; do
        sed -E '/^#\[cfg\((all\()?test[,)]/,$d' "$f" | awk -v f="$f" '
            /^[ \t]*\/\// { next }
            /(^|[^a-z_])unsafe([^a-z_]|$)/ { n++ }
            /Command::new|app_command\(|[^a-z_]tool\(["a-z]|os::shell\(|os::create\(|make_private|QProcess|"-c"|"-[NP]"|temp_dir\(\)|from_mode|set_permissions|\.mode\(|println!|set_markup|use_markup|RichText|danger/ {
                sub(/^[ \t]+/, ""); print f "\t" $0 }
            END { if (n) print f "\tunsafe: " n }'
    done
}

if [ "${1:-}" = accept ]; then
    reviewed > "$LIST"
    git diff --stat -- "$LIST"
    exit
fi
if [ "${1:-}" != hostile ]; then
diff -u "$LIST" <(reviewed) > "$LOGS/reviewed"
result "S9  no code that needs a review was added or changed" $? "$LOGS/reviewed"
! grep -nE 'new QMessageBox|QMessageBox::(question|warning|information|critical|about)\(|QMessageBox [a-z]+\(' crates/shellship-qt/cpp/*.cpp > "$LOGS/boxes"
result "S4  the desktop theme draws no question and picks no default button" $? "$LOGS/boxes"
[ "${1:-}" != reviewed ] || exit $failed

cargo audit > "$LOGS/audit" 2>&1
result "S8  no known vulnerability in the $(grep -c '^name = ' Cargo.lock) packages of Cargo.lock" $? "$LOGS/audit"

# Every ssh-keygen that is started writes its arguments down.
mkdir "$LOGS/bin"
printf '#!/bin/sh\necho "$*" >> %s\nexec /usr/bin/ssh-keygen "$@"\n' "$LOGS/arguments" > "$LOGS/bin/ssh-keygen"
chmod 755 "$LOGS/bin/ssh-keygen"
touch "$LOGS/arguments"
cargo test --locked --release -p shellship-core -p shellship-model --lib --no-run > "$LOGS/build" 2>&1 || result "the unit tests build" 1 "$LOGS/build"
(ulimit -v 16777216 && PATH=$LOGS/bin:$PATH cargo test --locked --release -p shellship-core -p shellship-model --lib) > "$LOGS/unit" 2>&1
result "S3  damaged answers and files are refused, and the other unit tests" $? "$LOGS/unit"
for t in damaged_replies damaged_listings damaged_lines damaged_media names_outside_the_folder links_out_of_the_folder server_copies_stay_in_the_cache only_for_the_user \
    passphrases_without_arguments command_lines_in_a_shell one_argument_each names_in_scripts programs_with_a_shell; do
    grep -q "$t \.\.\. ok" "$LOGS/unit" || result "the test $t ran" 1
done
grep -E '(^| )(first|second)( |$)|-P|-N [^ ]' "$LOGS/arguments" > "$LOGS/secrets"
result "S6  no passphrase in the arguments of a program" $((! $?)) "$LOGS/secrets"

cargo build --locked --release -p shellship-cli > "$LOGS/build" 2>&1 || result "shellship-cli builds" 1 "$LOGS/build"
fi

# The server that attacks, with both SSH engines.
CLI=${SHELLSHIP_CLI:-${CARGO_TARGET_DIR:-target}/release/shellship-cli}
W=$(mktemp -d) && chmod 755 "$W"
cp "$CLI" "$W/shellship-cli" && install -m 755 scripts/security/hostile-sftp.py "$W/hostile-sftp"
ssh-keygen -A > /dev/null
ssh-keygen -q -t ed25519 -N '' -f "$W/key" && chmod 644 "$W/key.pub"
printf '%s\n' 'Port 2290' 'ListenAddress 127.0.0.1' 'PermitRootLogin yes' "AuthorizedKeysFile $W/key.pub" 'PasswordAuthentication no' \
    'StrictModes no' 'UsePAM no' 'PidFile none' 'MaxStartups 100' 'PerSourcePenalties no' "Subsystem sftp $W/hostile-sftp" > "$W/sshd"
/usr/sbin/sshd -D -f "$W/sshd" & sshd=$!
# ssh reads the configuration in the home folder of the account, whatever HOME says.
mkdir -p ~/.ssh && chmod 700 ~/.ssh && touch ~/.ssh/config && chmod 600 ~/.ssh/config && cp ~/.ssh/config "$W/config"
clean_up() { kill $sshd 2>/dev/null; cat "$W/config" > ~/.ssh/config; rm -rf "$W"; }
trap clean_up EXIT
until grep -q "$(printf ':%04X 00000000:0000 0A' 2290)" /proc/net/tcp; do kill -0 $sshd || exit 1; done
export XDG_RUNTIME_DIR=$W/run
mkdir -p "$XDG_RUNTIME_DIR"
printf '%s\n' 'Host evil' '  HostName 127.0.0.1' '  Port 2290' '  User root' "  IdentityFile $W/key" '  IdentitiesOnly yes' \
    '  StrictHostKeyChecking no' '  UserKnownHostsFile /dev/null' '  LogLevel ERROR' > ~/.ssh/config
for engine in openssh builtin; do
    for attack in names links windows suid short toolong empty count length garbage cut nested; do
        rm -rf "$W/dl" "$W/asked" /tmp/escaped-*
        mkdir "$W/dl"
        # In 4 GiB of address space, in a minute, and never a panic (101) or a signal.
        (ulimit -v 4194304; timeout 60 "$W/shellship-cli" --engine $engine evil get-dir /$attack "$W/dl/chosen") > "$LOGS/hostile" 2>&1
        code=$?
        bad=0
        [ $code -lt 101 ] || bad=1
        grep -qx "/$attack" "$W/asked" || { bad=1; echo "the server was never asked for /$attack" >> "$LOGS/hostile"; }
        outside=$(find "$W/dl" -mindepth 1 -maxdepth 1 ! -name chosen; find /tmp -maxdepth 1 -name 'escaped-*')
        [ -z "$outside" ] || bad=1
        [ -z "$(find "$W/dl" -perm /7000 2>/dev/null)" ] || bad=1
        # Only the link that stays in the folder.
        [ $attack != links ] || [ "$(find "$W/dl" -type l -exec readlink {} +)" = good.txt ] || bad=1
        case $attack in names | links | windows | suid | short) [ "$(cat "$W/dl/chosen/good.txt" 2>/dev/null)" = 'written by the server' ] || bad=1 ;; *) [ $code != 0 ] || bad=1 ;; esac
        echo "exit code $code; outside the folder: ${outside:-nothing}" >> "$LOGS/hostile"
        [ "${1:-}" != hostile ] || [ $bad = 1 ] || sed 's/^/      /' "$LOGS/hostile" | cut -c1-160 | tail -n 4
        result "S1-S3 hostile server: $attack, $engine" $bad "$LOGS/hostile"
    done
done
kill $sshd
[ "${1:-}" != hostile ] || exit $failed
unset XDG_RUNTIME_DIR

(ulimit -v 16777216 && SRC=$SRC scripts/test-integration.sh) > "$LOGS/integration" 2>&1
result "S4-S7, S10, S11  host keys, logins, key store, odd names and the log on real servers" $? "$LOGS/integration"
for t in unknown_then_known_server untrusted_server changed_server_key key_store log_without_secrets; do
    [ "$(grep -c "^test $t \.\.\. ok" "$LOGS/integration")" = 2 ] || result "the test $t ran with both engines" 1
done
# This one runs on several kinds of servers.
[ "$(grep -c "^test archives \.\.\. ok" "$LOGS/integration")" -ge 2 ] || result "the test archives ran with both engines" 1

[ $failed = 0 ] && echo "All checks passed." || echo "Not all checks passed."
rm -rf "$LOGS"
exit $failed
