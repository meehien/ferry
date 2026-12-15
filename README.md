# ShellShip

A fast, dual-pane SFTP/SCP file manager for Linux, written in Rust with GTK4 and libadwaita.

**Status: M2 done.** ShellShip browses local folders and SFTP servers in two tabbed panes and copies, moves and deletes through a transfer queue. The terminal and editor buttons (M3) come next. See the roadmap below.

## What it will be
- **Layout:** dual pane with tabs, plus several remote sessions in parallel.
- **Look:** a dark, high-resolution UI. Window controls follow the desktop's configuration on KDE and GNOME.
- **SFTP and SCP over the system's OpenSSH:**
  - everything in `~/.ssh/config` works (aliases, ProxyJump, agents, FIDO keys, certificates);
  - one login per host is shared by all tabs, transfers and the terminal button.
- **Fast transfers:** deep request pipelining, large files split over several SSH channels, many small files in flight at once, and an optional tar-stream mode.
- **SSH key and known_hosts management.**
- **Terminal button** that opens at the current remote folder.
- **Edit remote files in any editor** (e.g. VS Code), with automatic upload on save and conflict detection. Plus an "Open in VS Code Remote-SSH" button.
- **Compare and sync folders,** using rsync when available.

## Layout
| Path | What |
|---|---|
| `crates/shellship-core` | The engine, with no UI. `ssh`: OpenSSH ControlMaster handling. `sftp`: SFTP v3 client. `transfer`: pipelined and multi-channel file and tree transfers. `tarstream`: tar over ssh |
| `crates/shellship-cli` | `shellship-cli`, the engine from the command line (testing, scripting, benchmarks) |
| `scripts/bench.sh` | Benchmark against `sftp`, `scp`, `scp -O` and `rsync`, with latency shaping |
| `scripts/test-integration.sh` | Integration tests against a throwaway `sshd` |
| `docker/Dockerfile` | Build/test image (Arch: Rust, GTK4, libadwaita, OpenSSH, rsync) |

## Build
    cargo build --release
    target/release/shellship-cli <host> get /remote/file ./file --stats

`<host>` is anything `ssh` accepts. Run `shellship-cli --help` for `ls`, `get`, `put`, `get-dir`, `put-dir` (`--tar`) and `info`, and for the tuning options (`--requests`, `--chunk`, `--channels`, `--files`).

## Tests and benchmarks
    docker build -t shellship-dev docker/
    docker run --rm -v "$PWD:/src" -w /src shellship-dev scripts/test-integration.sh
    docker run --rm --cap-add NET_ADMIN -v "$PWD:/src" -w /src shellship-dev scripts/bench.sh [local lan wan50 wan150]

Benchmark results are in `docs/bench/`.

## Roadmap
| | |
|---|---|
| M0 | Engine and benchmark (done) |
| M1 | GTK app (done): dual pane with tabs, local and SFTP browsing, servers from `~/.ssh/config`, host-key, password and passphrase dialogs (ssh askpass), keyring (Secret Service), themes and colour editor, customisable toolbar |
| M2 | Transfer queue (done): copy/move in every direction (F5/F6, drag and drop), delete (Trash locally), new folder, rename, conflict dialog (Replace/Keep Both/Skip), pause/resume/stop/retry, auto-retry, transfers at once, speed limits, tar mode for folders. SCP fallback moved to M6 |
| M3 | Terminal button, edit in an external editor with sync back on save, VS Code Remote-SSH |
| M4 | SSH key and known_hosts manager |
| M5 | Compare and sync, Sync Browsing, workspaces, favorites, permissions, preview |
| M6 | Settings, shortcuts, packaging |

## License
GPL-3.0-or-later
