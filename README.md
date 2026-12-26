# ShellShip

A fast, dual-pane SFTP/SCP file manager for Linux, Windows and macOS, written in Rust. On Linux it looks native on your desktop: Qt 6 on KDE Plasma and LXQt, GTK 4 with libadwaita elsewhere. On Windows and macOS its windows are made with [Slint](https://slint.dev). All of them share one model (`crates/shellship-model`).

**Status: M0–M8 done (version 0.1.0).** Two tabbed panes for local folders and SFTP servers, a transfer queue, compare and sync, terminal and edit-in-VS-Code, SSH key management, an Arch package, and build scripts for Windows and macOS. See Install below and the roadmap.

**Front ends.** On Linux `shellship` starts the Qt version on Plasma and LXQt and the GTK version elsewhere; Settings > General > Interface (or `SHELLSHIP_FRONTEND=gtk|qt`) chooses. Both have the same features, settings, favorites, workspaces and saved passwords. The Qt version takes its colours from the desktop until you choose a theme in Settings > Appearance; the GTK version always has a theme. The version for Windows and macOS (`crates/shellship-desktop`) has the same features and draws all its windows itself. `crates/shellship-model/tests/same_in_all_front_ends.rs` compares the options and actions of all of them.

## What it does
- **Layout:** two panes with tabs (list, icon and column views, with a ".." row for the enclosing folder) and several servers open at once. Window controls follow the desktop's settings on KDE and GNOME.
- **List columns:** Size, Modified, Created, Accessed, Kind, Extension, Tags, Permissions, Octal, Owner, Group and Owner:Group. Choose and order them in Settings > Columns, by dragging headers, or from a header's right-click menu; local folders and servers each have their own set. The line between two titles changes the width of the column on its left, and each pane has its own widths.
- **Groups:** a list can be grouped by kind, date or size (View > Group By). A click on the title of a group closes or opens it, as well as Space on the keyboard.
- **View options (Ctrl+J):** view, order, groups, folders first, hidden files, sizes of folders, row height and columns. They are the same for all folders until a folder gets its own, with or without its subfolders. A button returns it to the general options, and Apply to All Folders makes the options of this folder the general ones. A click on a header changes the order only in that tab.
- **Look:** dark by default, with themes (ShellShip Dark, Flat, Midnight, Light, Nord, Automatic), an accent colour, a colour for each part of the window and a text size for the lists.
- **Top of the window:** the toolbar or the menu bar is also the title bar. Settings > Toolbar brings the desktop's title bar back, and hides the toolbar or the menu bar (Ctrl+M; ☰ at the right end of the toolbar always has the menus). The status bar can be hidden too.
- **Toolbar:** a right click on it adds, moves and removes items, separators, spaces and flexible spaces (as many as you like), and chooses text beside or under the icons, icons only or text only, for all or for one button. Customize Toolbar does the same by drag and drop. The toolbar can be at any edge of the window.
- **Search field in the toolbar:** typing narrows the list of the active pane down, Return looks in all folders below it, and Escape shows everything again.
- **Tabs** can be dragged to another place or into the other pane. A tab can have a color, which a server keeps with its connection for all of its tabs. Settings > Appearance shows it as a bar at the edge or a frame, each also with a tint.
- **Icons:** a connection, a favorite or a tab can have one of 80 icons (e.g. firewall, NAS, NVR or access point). It has the color of the connection in the sidebar, the tabs, the menus and the lists.
- **Panes and tabs:**
  - a double click on the divider makes both panes equal;
  - the panes are side by side, one above the other, or only one is shown (View > Panes, or Settings > Appearance). Swap Panes (Ctrl+U) exchanges them;
  - a tab can have a name, a colour and a pin (right-click on it), and the session and workspaces keep them. A pinned tab can't be closed. The tabs share the whole width of the pane when Settings > Appearance says so (in the flat theme they do from the start);
  - folders open in a new tab (Ctrl+Return) or in the other pane (Ctrl+Shift+O), and the back and forward buttons of a mouse work;
  - Mark Differences (Ctrl+Shift+M) shows in both lists which files are newer, older, of another size, or not in the other pane;
  - the line under a pane has the free space, also for servers that can tell it.
- **Typing in a list** shows only the names with that text (or with a pattern like `*.log`), and Escape shows all of them again. Settings > Files can make it jump to the name instead.
- **Settings (Ctrl+,):** pages at the left with a search over all of them. Each option that differs from its default has a reset button, and changes are active at once. They are the general options and the defaults for all connections. All settings can be exported to a file and imported on another computer.
- **Shortcuts:** Settings > Shortcuts changes the keys of every action. ShellShip asks before it takes keys from another action or command.
- **Confirmations:** Settings > General lists what ShellShip asks before it does something (e.g. delete, or quit during transfers), and each can be turned off. What happens when a file already exists at the target is in Settings > Transfers. The question before a permanent delete always stays, because that cannot be undone.
- **Portable mode:** with a folder `shellship-data` beside the program, the settings, the queue and the key store are kept in it. On Windows ShellShip makes this folder at the first start and takes over the settings from the profile, except below `Program Files` or where it can't write. Keys are only stored encrypted there, and saved passwords stay in the computer's own password store. On a removable drive (and in portable mode on Linux and macOS) `~/.ssh/config` is not changed, so there only ShellShip uses the key store.
- **Connections:** Connect to Server (Ctrl+K) is a small window with host, port, user and SSH key. Connections > Manage Connections opens a window that lists the saved connections in a tree of groups that open and close (`Work/Web` is a group in a group), and the hosts from `~/.ssh/config`. Everything about a server is set there:
  - name, address, user, SSH key, icon, color, note, and the folders that open on the server and in the other pane;
  - protocol, SSH engine, file-name encoding, compression, keepalive, jump host, proxy (SOCKS 5 or HTTP), IPv4 or IPv6, and the command that answers SFTP (for example with `sudo -n`). An option that is not set follows Settings or `~/.ssh/config`;
  - a connection offers any of your keys to its server, or only the one that is chosen here. The keys that are named in `~/.ssh/config` for a host are used for it as they are there. A relative path starts at ShellShip's folder, i.e. beside the program in portable mode;
  - the Connections menu, also in ☰ and on the toolbar, has the pinned ones, and the most used ones until there are five. All Connections lists all of them in their groups (shaded names, a tree or blocks, in Settings > Appearance), and the pin at the end of each line puts a connection in the menu itself (in the menu bar of macOS with the Option key);
  - the "+" beside the tabs has Duplicate Connection, Connect to Server and the same connections as the Connections menu: the pinned ones and the most used ones;
  - ShellShip keeps these values in its own settings and leaves the hosts in `~/.ssh/config` as they are;
  - Import reads connections from WinSCP, PuTTY and FileZilla. Passwords are left out;
  - Server Information in the menu shows what the server can do, the ciphers in use and the fingerprint of its key.
- **SSH through the system's OpenSSH or built in:** Settings > Connections has Automatic, OpenSSH and Built-in. Automatic uses OpenSSH, or the built-in SSH (the Rust library [russh](https://github.com/Eugeny/russh)) where OpenSSH is not installed.
  - with OpenSSH everything in `~/.ssh/config` works (aliases, ProxyJump, agents, FIDO keys, certificates);
  - the built-in SSH reads the same `~/.ssh` files: `config` (with Include, Match, ProxyJump and ProxyCommand), keys, certificates, the agent and `known_hosts`. FIDO keys work through an agent, and GSSAPI logins need OpenSSH;
  - one login per server is shared by all tabs, transfers and the terminal;
  - password, passphrase and host-key prompts appear as ShellShip dialogs, and passwords can be kept in the keyring;
  - servers without the SFTP subsystem are reached through their `sftp-server` program.
- **SCP for servers without SFTP** (small routers, BusyBox with Dropbear, stripped-down sshd): `scp` or `cat` moves the files and shell commands list, rename and delete them. ShellShip changes to it by itself. Each connection can also be set to SFTP or SCP.
- **Fast transfers:** pipelined requests, files of 64 MiB or more spread over up to 4 SSH connections (with SFTP and with SCP, and only where the further logins need no question), many small files in flight, an optional tar stream. A queue with pause, resume, stop, retry, speed limits and a limit on how many run at once.
- **The queue:** waiting transfers can be moved up and down, and one transfer can have a speed limit of its own. After a restart (or a crash) the unfinished ones are back, paused, and large files go on where they broke off. Only changes of permissions and owners are not kept. When all are done ShellShip can show a notification, disconnect, or let the computer sleep or shut down. The last two are chosen for one time only, and there is a minute to say no.
- **Log** (Ctrl+Shift+L): what was copied and what failed, and what happened on the connections, at four levels of detail. It stays in memory unless you save it. Passwords, passphrases, keys and the text of your own commands are never in it, see `docs/security.md`.
- **On Windows and macOS:**
  - the terminal button opens Windows Terminal (a tab or a window) or the default terminal of the Mac, in the current folder and already logged in. On the Mac there is no local shell in between with Terminal, iTerm and Ghostty, if ShellShip is allowed to control them (macOS asks once);
  - passwords are kept in the Credential Manager or the Keychain, and deleted local files go to the Recycle Bin or the Trash;
  - Automatic uses the built-in SSH on Windows, because OpenSSH for Windows can't share one login between connections;
  - Windows can't have some characters in names, so `a:b` is stored as `a%3Ab` there;
  - if two names in a folder differ only in upper and lower case and the disk takes them for the same, then the second one gets a number (`readme 2.txt`).
- **Safe transfers:** a file has a hidden temporary name (`.name.….shellship-part`) in the same folder until it is complete, and only then takes the place of the old one. So a transfer that breaks leaves the old file as it was.
  - After a lost connection ShellShip connects again and goes on with what is already there. A server that says nothing for 80 seconds counts as lost too, unless `ServerAliveInterval` is in `~/.ssh/config` or in the options of the connection, and one that does not answer a new connection for 30 seconds (`ConnectTimeout`). A transfer gets 10 more tries (Settings > Transfers), and only the tries that copy nothing are counted;
  - it does the same for files of 4 MiB or more when it was closed or killed, if the source still has the same size and time;
  - links, files with several names (hard links), files of another owner and files in a folder where you can't create new ones are written in place, because a replacement would break them;
  - symbolic links inside a folder stay links. A downloaded link that can lead out of the folder is left out and listed as failed, and a move then keeps the source;
  - Settings > Transfers turns the temporary names off, and each connection can have its own choice.
- **What is copied:** Settings > Transfers can leave out names (`*.log; .git/; docs/**/*.tmp`), hidden files and empty folders, give uploads fixed permissions, keep the dates of folders, and store names that Windows can't have (`a:b` as `a%3Ab`). Copy With Options (Shift+F5) sets all of this for one copy, and also which files it replaces: all, older or different ones. A move always takes everything, because it deletes what it came from.
- **Copies on one server** stay on the server, with `cp` or the copy-data extension of SFTP, and a move is a rename. Only a server which has neither sends the files through this computer. Duplicate (Ctrl+Shift+D) makes a copy in the same folder in this way.
- **Checksums** (Ctrl+Shift+I): SHA-256, SHA-512, SHA-1 or MD5 of the selected files, beside those of the files with the same names in the other pane, and a field to compare with a sum from elsewhere. The server calculates them if it has a command for it. Otherwise the files are read, which takes as long as a download.
  - Check each copy (Settings > Transfers, a connection, or one copy) compares the sums of both sides after each copy, and lists the files that differ as failed.
- **Files:** copy and move in every direction (F5, F6, drag and drop), with Replace / Replace Older / Keep Both / Skip; delete (to the Trash locally), rename, new folder, Preview (Space), Quick Open (Ctrl+P), select by pattern, colour tags, file-name encodings for legacy servers.
- **Copy To and Move To** (Ctrl+F5, Ctrl+F6): into a folder that you type or choose from open tabs, favorites and recent folders. One file can get a new name on the way.
- **Open With** lists the programs of this computer that can open the file, or takes a command. Files from a server are uploaded again when they are saved.
- **Sizes of folders** in the list (Settings > Files, or the view options of one folder). They come in after the list, and the order by size uses them. On a server they need one that runs commands.
- **Rename Many** (F2 with several files): find and replace (also with a regular expression), text before and after, a number, upper or lower case and the date. A name can also have what is in a photo, song or video: the date when it was taken, camera, width, height, title, artist, album and track number, for example `{taken:%Y-%m-%d} {camera} {nnn}`. This works for files on a server too, and only the part of a file that has it is read. Files without it keep their names. The window shows the new names before anything is renamed, and the ones that are taken.
- **Find Files** (Ctrl+F): by name pattern, text in the file, size, date and kind, below the folder of the pane. On a server that runs commands `find` and `grep` do it there. A result opens in its folder.
- **Archives:** Compress packs the selected files into a zip, tar.gz, tar.xz, tar.zst, tar.bz2 or tar, and Extract unpacks one. On a server this is done by its own programs, so nothing is sent over the network. An archive with a name or a link that leads out of the folder is refused before anything is extracted.
- **More for files:** New File, New Folder With Selection, New Symbolic Link, Change Target of Link and Show Original (which goes to the target of a link). Copy, cut and paste work with other file managers too. Copy Name, Path or URL, and Ctrl+V with a path or URL in the clipboard goes there. Compare Files opens two files in an external program such as Meld or KDiff3, also when one of them is on a server.
- **Permissions and owners:** Get Info (Ctrl+I) changes user, group and all twelve permission bits for the whole selection. Tick the boxes or write it as for chmod (`640`, `u+rwX,go-w`), where `X` is Execute for folders and for files that have it already. Bits that differ between the items stay as they are until you choose. The content of folders can be changed too, with a different mode for the files and for the folders. On a server that runs commands one command does the work there, and on others many SFTP requests are on their way at once (100,000 files take less than a second on a fast network). It runs in the transfers with progress, Stop and a list of what could not be changed.
- **Compare and sync** two folders (Ctrl+Shift+Y): in one direction or both ways, by time and size, size, or checksum.
  - The list can be filtered by kind, each line can be left out or turned round, and a file with a new name or place is shown as moved;
  - names can be left out with masks. What is left out is never deleted on the other side;
  - it can be limited to files that exist on both sides, or to what is selected in the pane.
- **Saved syncs and searches** (Ctrl+Alt+S) have a name and run again with their folders and options. A sync from a folder of this computer can also be kept going: the system tells ShellShip what changed, and only that is copied, renamed or deleted on the other side. The status bar shows whether it is in sync.
- **Terminal button:** opens in the current folder, already logged in. **Edit** server files in VS Code or any editor; every save is uploaded, with a check that the server copy hasn't changed. A double click opens files in the text editor, or in the default application if Settings > Editor and Terminal says so. The right-click menu has both. **Open in VS Code** uses Remote-SSH.
  - The editor, each terminal, the comparison and VS Code have a complete command line with options, for example `kate -n {files}`, `konsole --profile Work --workdir {dir} -e {cmd}` or `code --profile Work {dir}`. Options for `ssh` in the terminal have their own field. Settings shows what it becomes. File types can have an editor of their own (`*.md *.txt`).
- **Your own commands** run on this computer or on the server, for each selected file (`{file}`) or once for all (`{files}`). `{dir}`, `{path}`, `{server}`, `{user}` and `{port}` are the folder, the path on the server and its login. The output can open in a window with Stop, and each command can have a shortcut and a toolbar button. Names are quoted for the shell, whatever is in them. Where that is not possible (for example `tmux new "vi {file}"`), a command does not start with a name that has special characters.
- **SSH keys:** one window for all keys and the connections that they are offered to. Import key files of OpenSSH or PuTTY, save their passphrases in the keyring, create keys, add them to the agent, change passphrases, install them on servers; manage known_hosts and forget changed host keys. With Offer to All Connections turned off, only the connections that choose a key offer it. ShellShip's agent also hides it from `ssh` in a terminal and from VS Code. If a server hangs up because of too many keys, ShellShip connects again, at most twice, and goes on with the next ones.
- **Encrypted key store (optional):** private keys under one master password, set up in Settings > Keys and Encryption. They are ordinary OpenSSH key files in ShellShip's own folder (`~/.local/share/shellship/keys`, or `shellship-data/keys` in portable mode), and the same page moves them to another folder. The master password is their passphrase, so `ssh`, `ssh-add` and `ssh-keygen` can use them too.
  - While ShellShip runs, it asks for the master password once, when a server accepts one of the keys. This includes `ssh` in a terminal and Open in VS Code, because ShellShip adds an Include line at the end of `~/.ssh/config` which points them to its ssh-agent. The store stays unlocked until Lock or until ShellShip quits;
  - when ShellShip does not run, `ssh` and VS Code ask for the passphrase themselves;
  - keys can be created in the store, imported from a file and exported with another passphrase. A key in the folder can have its own passphrase;
  - a host with `IdentitiesOnly yes` or its own `IdentityAgent` needs an `IdentityFile` line with the key from the store's folder. FIDO keys can't be stored.
- **Favorites** (Ctrl+D): a folder for each pane, or only one folder, on this computer or on servers, with a name of your choice. The menu of the star in the toolbar edits and removes them, also the ones of the system.
- **Workspaces**, Sync Browsing, a Keyboard Shortcuts window (Ctrl+?).

## Install
Arch Linux:

    mkdir shellship-pkg && cd shellship-pkg
    curl -LO https://raw.githubusercontent.com/meehien/shellship/main/arch/PKGBUILD
    makepkg -si

Other Linux distributions: install Rust, GTK 4 (≥ 4.20) and libadwaita (≥ 1.7) development files, and for the Qt version Qt 6 (≥ 6.5) with Qt SVG, CMake and Ninja, then:

    cargo build --release -p shellship-app
    cmake -S crates/shellship-qt/cpp -B build-qt -G Ninja -DCMAKE_BUILD_TYPE=Release && cmake --build build-qt
    scripts/install.sh            # into ~/.local; or: sudo scripts/install.sh /usr

Then:
- `shellship [PATH | sftp://user@host:port/path | shellship://alias/path]` opens tabs; a running ShellShip (either version) takes them over D-Bus.
- `shellship --connect` opens the connection window.
- Dolphin and Files (with python-nautilus) offer "Open in ShellShip".

Windows (x86-64), built in a container on any computer with Podman:

    scripts/build-windows.sh      # writes dist/ShellShip.exe and dist/shellship-cli.exe

Keep the two files in the same folder, because the terminal button starts `shellship-cli.exe`. They need no installation.

macOS (Apple Silicon), on the Mac, with Podman and the Command Line Tools:

    git archive HEAD | sh scripts/build-macos.sh /Applications

Both take folders and `sftp://user@host:port/path` on the command line and open each in a tab.

## Layout
| Path | What |
|---|---|
| `crates/shellship-core` | The engine, with no UI. `ssh`: connections, over an OpenSSH ControlMaster or `native`. `native`: the built-in SSH (configuration, known_hosts, logins, keys, channels). `keystore`: the encrypted key store (a folder of OpenSSH keys). `agent`: the ssh-agent that offers its keys. `sftp`: SFTP v3 client. `shell`: scp and shell commands for servers without SFTP. `onserver`: copies within one server. `sums`: checksums. `transfer`: pipelined file and tree transfers over several channels and connections. `ranges`: the same for large files over scp and shell commands. `place`: temporary names and what a new file takes over from the old one. `parts`: records of unfinished transfers, in `~/.local/state/shellship/parts`. `log`: what happened, with no secrets. `tarstream`: tar over ssh. `serverinfo`: ciphers and server key of a connection |
| `crates/shellship-model` | The application model, with no GUI toolkit (no GTK, GLib or GIO): locations and listings, settings (GKeyFile format), saved connections and their import, shared connections, the transfer queue, compare and sync, folders that are kept in sync, themes, places, Quick Open, file-operation decisions, edit sessions, askpass. A front end installs its main loop (`exec`) and desktop services (`platform`, `secrets::SecretStore`, `askpass::Prompts`, `edit::EditUi`) |
| `crates/shellship-ui` | The application itself, for all versions: what every window shows and what everything does when it is pressed, with no GUI toolkit. The versions below only draw it, see `docs/architecture.md` |
| `crates/shellship-app` | `shellship`, the GTK 4 / libadwaita version |
| `crates/shellship-qt` | `shellship-qt`, the Qt 6 Widgets version for Plasma and LXQt. `src/`: the Rust half, from which `cbindgen` makes the C++ header; `cpp/`: the Qt application (CMake) |
| `crates/shellship-desktop` | The version for Windows and macOS, in Slint. `ui/`: how each part looks, `src/system/`: what differs between the two systems. `shellship-shots` (feature `shots`) makes pictures of all windows without a display, and `tests/layout.rs` checks them at eight sizes and scales of the screen. Both also run on Linux |
| `vendor/softbuffer` | [softbuffer](https://github.com/rust-windowing/softbuffer) 0.4.8, which brings the picture into the window on Windows and macOS, with one change for each: on Windows it keeps its memory when the window gets another size, and on macOS two pictures that the system shows without a copy take turns |
| `vendor/parley`, `vendor/parley_engine` | [parley](https://github.com/linebender/parley) 0.12.0, which places the letters of a text, with one change: fonts that have other letters and distances for small texts, as the one of macOS, are used with those for the size of the text |
| `vendor/slint-renderer-software` | The part of [Slint](https://github.com/slint-ui/slint) 1.19.1 that draws the window, with one change: the operating system draws the letters, Core Text on macOS and DirectWrite on Windows, so that they look as in its own programs. See `fonts/native.rs` |
| `packaging/`, `arch/PKGBUILD`, `scripts/install.sh` | Desktop entry, icons, metainfo, D-Bus service, Dolphin and Nautilus integration; Arch package; installer; containers for the Windows and macOS builds |
| `crates/shellship-cli` | `shellship-cli`, the engine and syncs from the command line (scripts, testing, benchmarks) |
| `scripts/bench.sh` | Benchmark against `sftp`, `scp`, `scp -O` and `rsync`, with latency shaping |
| `scripts/test-integration.sh` | Integration tests against throwaway servers: OpenSSH with and without SFTP, Dropbear with BusyBox, and logins of every kind, each with both SSH engines. `KINDS=badnetwork` puts a slow or breaking network between (30 minutes) |
| `docs/architecture.md` | How the three versions share one application, where to change something, and what makes sure that it stays like this |
| `docs/layout.md`, `scripts/layout-check/` | How windows get their sizes, names and menus from one place, and the check that finds cut text, overlaps and edges that are not aligned |
| `docker/Dockerfile` | Build/test image (Arch: Rust, GTK4, libadwaita, OpenSSH, Dropbear, BusyBox, rsync) |

## Build
    cargo build --release
    target/release/shellship-cli <host> get /remote/file ./file --stats

The Qt front end (Qt 6 Widgets, CMake; it runs cargo itself):

    cmake -S crates/shellship-qt/cpp -B build-qt -G Ninja -DCMAKE_BUILD_TYPE=Release && cmake --build build-qt
    build-qt/shellship-qt

`<host>` is anything `ssh` accepts. Run `shellship-cli --help` for `ls`, `get`, `put`, `get-dir`, `put-dir` (`--tar`), `sync` and `info`, `--protocol` for SFTP or SCP, `--engine` for OpenSSH or the built-in SSH, and for the tuning options (`--requests`, `--chunk`, `--channels`, `--files`, `--in-place`).

## Scripts
`shellship-cli <host> sync LOCAL REMOTE` makes two folders the same, with the options of the Compare and Sync window:

    shellship-cli web sync --delete --leave-out "*.log; .git/" ./site /srv/www/site
    shellship-cli web sync --dry-run --json ./site /srv/www/site
    shellship-cli web sync --watch ./site /srv/www/site     # goes on until Ctrl+C or SIGTERM

The default direction is to the server (`--direction to-local` and `both` are the others). Deleted files do not go to the trash. If the source folder is empty then `--delete` does nothing and the exit code is 1, because the folder can be a disk that is not mounted. The settings of the windows are not used.

| Exit code | Meaning |
|---|---|
| 0 | Done (also when a watch is ended) |
| 1 | Some of it, or all, could not be done |
| 2 | The command line is wrong |
| 3 | No connection, no login, or the connection was lost |
| 4 | Done, except for names that are a file on one side and a folder on the other |
| 130 | Stopped with Ctrl+C or SIGTERM |

- `--json` prints one object per line. `event` says what it is: `entry` (`ls`), `info`, `change` (what a sync does), `transfer` and `state` (`--watch`), `error`, `summary`, and always `end` with the exit code as the last one. A wrong command line is only explained on stderr.
- `--log FILE` adds what happens on the connection and in the transfers to a file that only you can read. There are no secrets in it. `--log-level details` has every command.
- Without a terminal nothing is ever asked: a login that needs a password ends with 3. `--batch` does the same in a terminal.

## Tests and benchmarks
    scripts/check.sh [static|all]      # everything after a change, see docs/testing.md
    docker build -t shellship-dev docker/
    docker run --rm -v "$PWD:/src" -w /src shellship-dev scripts/test-integration.sh
    docker run --rm --cap-add NET_ADMIN -v "$PWD:/src" -w /src shellship-dev scripts/bench.sh [local lan wan50 wan150]

Benchmark results are in `docs/bench/`. If the processors at both ends have AES instructions, `Ciphers aes128-gcm@openssh.com` for the host in `~/.ssh/config` makes transfers faster where the processor is the limit.

## Security

[docs/security.md](docs/security.md) lists what ShellShip promises, who could attack it and what is not checked. `scripts/security-check.sh` tests each promise in the dev container and prints PASS or FAIL for it.

## Roadmap
| | |
|---|---|
| M0 | Engine and benchmark (done) |
| M1 | GTK app (done): dual pane with tabs, local and SFTP browsing, servers from `~/.ssh/config`, host-key, password and passphrase dialogs (ssh askpass), keyring (Secret Service), themes and colour editor, customisable toolbar |
| M2 | Transfer queue (done): copy/move in every direction (F5/F6, drag and drop), delete (Trash locally), new folder, rename, conflict dialog (Replace/Keep Both/Skip), pause/resume/stop/retry, auto-retry, transfers at once, speed limits, tar mode for folders. SCP fallback moved to M6 |
| M3 | Done: terminal button (local, or ssh over the shared connection into the same folder; 11 terminals or a custom command), edit in VS Code or any editor with upload on save and a server-changed check, Open in VS Code (Remote-SSH) |
| M4 | Done: SSH Keys window (Ctrl+Shift+K): keys in ~/.ssh with fingerprints, passphrase and agent status; New Key (Ed25519, RSA 4096, ECDSA; Ed25519-SK via ssh-keygen); change passphrase; add to or remove from ssh-agent; install on a server (idempotent, shell or SFTP-only); known_hosts list with search and removal; Forget Old Key when a server's key changed |
| M5 | Done: compare and sync (both directions or mirror, delete orphans, conflicts), Sync Browsing, Get Info with permissions, right-click menu, Quick Open (Ctrl+P), Select by Pattern, Preview (Space), workspaces, icon and column views, colour tags (user.xdg.tags), per-server file-name encodings |
| M6 | Done: arch/PKGBUILD and scripts/install.sh, desktop entry, icon, metainfo, D-Bus activation, `shellship PATH|sftp://|shellship://`, Open in ShellShip (Dolphin, Files), Keyboard Shortcuts window, General settings, quit confirmation, SFTP fallback through sftp-server for servers without the subsystem |
| M7 | Done: one model (`shellship-model`), a Qt front end for Plasma and LXQt and a GTK one elsewhere with the same features, `shellship` choosing by desktop, one package with both |
| M8 | Done: SCP for servers without SFTP and a protocol choice per server, a built-in SSH as an alternative to OpenSSH, an optional encrypted key store, faster transfers of large files |
| M9 | In work: temporary names and transfers that go on after a break (done), one window for each connection's settings (done), a properties editor (done), command lines for editors and terminals and your own commands (done), groups and view options for each folder (done), rules for what a copy takes (done), a queue that outlives a restart, and a log (done), file tools: renaming many, find, sizes of folders, archives and links (done), saved syncs and folders that are kept in sync (done), your own shortcuts and a portable mode (done), syncs, JSON and exit codes in `shellship-cli` (done), a client for Windows and macOS (done) |

## License
Copyright © 2026 Mihai Ordean. GPL-3.0-or-later (see `LICENSE`).

The window-button glyphs in `crates/shellship-app/data/window-controls/` come from KDE's [breeze-gtk](https://invent.kde.org/plasma/breeze-gtk) (`src/assets`), which is licensed under BSD-3-Clause and CC0-1.0. Most icons in `crates/shellship-model/src/ui/icons.rs` come from [Lucide](https://lucide.dev), which is licensed under ISC (see `scripts/icons/`).
