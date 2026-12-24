# Security

This is the list of what ShellShip promises about security, and how each promise is checked. `scripts/security-check.sh` runs the checks and prints PASS or FAIL for each one. A pass is evidence that the promise holds for the cases that were tried. It is not a proof that ShellShip has no other faults.

## Who could attack

| Attacker | What they can do |
|---|---|
| A hostile server | Answers anything it likes after the login: names, sizes, file modes, broken packets |
| Somebody on the network | Reads and changes the traffic, or answers in the place of the server |
| Another user of the same computer | Sees the list of processes and the shared temporary folder |
| Whoever wrote the files | Picks file names with quotes, line breaks or formatting in them |
| A dependency | Has a published vulnerability |

ShellShip does not protect against a program that runs as the same user, or as root. Such a program can read the memory of ShellShip and the files of the user.

## Promises

| | Promise | Check |
|---|---|---|
| S1 | A download writes only inside the folder that the user picked. A link that can lead out of this folder is left out and reported, because a later download would write through it | `scripts/security/hostile-sftp.py` sends names and links that lead out of it, to both SSH engines; the unit tests `names_outside_the_folder`, `links_out_of_the_folder` and `server_copies_stay_in_the_cache` |
| S2 | A server can't make a program with the set-user-ID bit on this computer | The same server offers one |
| S3 | Broken or endless answers give an error. They never crash ShellShip or fill the memory, and a short answer never cuts a file | The same server sends wrong lengths, wrong counts, random bytes, half packets, too much data, empty data and a folder inside itself, with 4 GiB of address space and one minute for each; the `damaged_*` unit tests give 510,000 damaged inputs to the parsers of SFTP answers, shell listings, `known_hosts`, and photos, songs and videos (Rename Many reads their dates and titles, at most 32 MB of a file) |
| S4 | A server whose key changed is refused. An unknown one is refused until the user accepts it | Integration tests `changed_server_key`, `untrusted_server`, `unknown_then_known_server`. The question has Cancel as its default button: Qt draws it, and the check refuses code that lets the desktop theme draw it |
| S5 | File names never run as commands, on the server or here. This includes the names in your own commands and in the command lines of editors and terminals | The unit tests `command_lines_in_a_shell`, `one_argument_each`, `names_in_scripts` (a shell runs each script, with names that try to break out) and `programs_with_a_shell`, the integration test `commands_of_the_user`, and the other integration tests with odd names on five kinds of servers |
| S6 | Passphrases are never in the arguments of a program, where other users can read them | A wrapper writes down the arguments of each `ssh-keygen` during the unit tests; `passphrases_without_arguments` |
| S7 | Sockets, copies on the way between two servers and saved keys are only for the user. A new file is never open for more users than its source, also while it is being written | The unit tests `only_for_the_user` and `private_while_written`, the integration tests `key_store` and `files_are_replaced_in_one_step` |
| S8 | No dependency has a published vulnerability | `cargo audit` on `Cargo.lock` |
| S9 | Code that can break a promise is read before it is accepted | `scripts/security/reviewed.txt`, see below |
| S10 | The log has no passwords, passphrases, keys or texts of your own commands in it, also at its highest level | The integration test `log_without_secrets` logs in with each of them, and looks for them in the log and in the error texts |
| S11 | An archive writes only inside the new folder that it is extracted to, on this computer and on a server. It never makes a program with the set-user-ID bit | The unit test `what_gets_out`, and the integration test `archives` with archives that have such names, links and modes, on each kind of server |
| S12 | A key that is not for all connections is only offered to servers whose connection chooses it | The unit tests `keys_of_a_connection` and `both_agents_keys`, and the test `ssh_finds_the_keys_after_a_move` |

## Windows and macOS

The checks above run on Linux. Most of the code is the same on the other two systems. What differs:

- on Windows, S7 is kept with access lists: only the user, the system and the administrators can open the keys, the settings and the copies on their way. ShellShip's sockets are named pipes with the same list, and no other user's program can have their names. The unit tests of `crates/shellship-core/src/os/windows.rs` check this when they run on Windows;
- Windows has no set-user-ID bit, and what a server says of permissions is not used for local files;
- names that a path on Windows reads in another way (`a:b`, `con`, `..\x`) are changed before a download uses them, see `safe_name`;
- passwords are in the Credential Manager or the Keychain. There, too, a program of the same user can read them.

## The list of reviewed code

`scripts/security/reviewed.txt` holds each line that starts a program, uses a shell or the temporary folder, sets file modes, prints something or shows formatted text, and the number of `unsafe` in each file. The check fails when the code and the list differ. Then read the new lines and ask:

- Can a server, a file name or another user pick any part of it?
- Does a secret end up in an argument, a message or a file that others can read?
- For `unsafe`: is the pointer valid for the whole call, and who frees it?

When the answers are fine, `scripts/security-check.sh accept` writes the new list, which goes in the same commit as the code.

## When to run it

Before each release, when `Cargo.lock` changes, and after each change in `shellship-core`, `askpass.rs`, `keys.rs`, `keystore.rs`, `jobs.rs`, `log.rs` or `edit.rs`. S8 can fail without any change here, because new vulnerabilities are published all the time.

A security bug gets a check that fails with the bug and passes without it, before the fix is merged. To see that the attacks still find an old bug, run them with an old program: `SHELLSHIP_CLI=/path/to/old/shellship-cli scripts/security-check.sh hostile`.

## What is not checked

- The cryptography. It comes from OpenSSH, or from the library `russh` for the built-in engine, and only its published vulnerabilities are looked up.
- Windows and macOS, by `scripts/security-check.sh`, which runs on Linux only. The attacks of the hostile server were also run by hand with `shellship-cli` on Windows 11 and on macOS 15.
- The windows. That they show names from a server as plain text was read in the code, no test covers it.
- The `unsafe` code between Rust and Qt or GTK is counted and read, and no tool looks for memory errors in it.
- A hostile server that speaks SCP. The attack server speaks SFTP only, and for SCP the unit tests damage the listings.
- Every program that gives its arguments to a shell of its own. In your own commands ShellShip knows the usual ones (`ssh`, `sh -c`, `tmux`, `watch` and others) and refuses names with special characters there. With another program of this kind, use `{file}` outside of quotes and test it with a name that has a space.
- Timing, and what stays in memory or swap after a passphrase was used.
- Nobody from outside has reviewed ShellShip.
