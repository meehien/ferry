//! Archives: pack files into one, and extract one, on this computer or on a
//! server. The programs there do the work (`tar`, `gzip`, `zip`…), so nothing
//! goes over the network. Windows has not all of them, so that ShellShip does it there.
//!
//! An archive can come from anybody. Its list is read first, and one with a
//! name that leads out of the folder is refused. The rest goes into a new
//! folder that is only for the user, and from there to its place in one step.

#[cfg(any(windows, test))]
mod here;

use std::collections::HashSet;
use std::path::Path;
use std::sync::Arc;

use anyhow::{Result, bail};

use crate::shell::{quote_path, run_here, run_lines};
use crate::ssh::Master;
use crate::transfer::Progress;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Zip,
    Gzip,
    Xz,
    Zstd,
    Bzip2,
    Tar,
}

impl Format {
    /// With the endings of their names; the first one is for new archives.
    const ALL: [(Format, &'static [&'static str]); 6] = [
        (Format::Zip, &[".zip"]),
        (Format::Gzip, &[".tar.gz", ".tgz"]),
        (Format::Xz, &[".tar.xz", ".txz"]),
        (Format::Zstd, &[".tar.zst", ".tzst"]),
        (Format::Bzip2, &[".tar.bz2", ".tbz2", ".tbz"]),
        (Format::Tar, &[".tar"]),
    ];

    pub fn ending(self) -> &'static str {
        Self::ALL.iter().find(|f| f.0 == self).map_or("", |f| f.1[0])
    }

    /// Of a file with this name, and the name without the ending.
    pub fn of(name: &str) -> Option<(Format, &str)> {
        let fits = |end: &str| {
            let at = name.len().checked_sub(end.len()).filter(|at| *at > 0 && name.is_char_boundary(*at))?;
            name[at..].eq_ignore_ascii_case(end).then_some(&name[..at])
        };
        Self::ALL.iter().find_map(|(f, ends)| ends.iter().find_map(|e| fits(e)).map(|stem| (*f, stem)))
    }

    /// Does the work on it tell how far it is, in bytes of what it reads?
    pub fn counts(self) -> bool {
        self != Format::Zip
    }

    /// The program for the stream, with what it needs to pack and to extract.
    fn program(self) -> Option<(&'static str, &'static str, &'static str)> {
        match self {
            Format::Gzip => Some(("gzip", "-c", "-dc")),
            Format::Xz => Some(("xz", "-T0 -c", "-dc")),
            Format::Zstd => Some(("zstd", "-T0 -q -c", "-q -dc")),
            Format::Bzip2 => Some(("bzip2", "-c", "-dc")),
            Format::Zip | Format::Tar => None,
        }
    }
}

/// What the script has said.
#[derive(Default)]
struct Answers {
    id: String,
    /// Lines with our mark, without the mark.
    said: Vec<String>,
    /// Messages of the programs.
    text: Vec<String>,
}

impl Answers {
    fn line(&mut self, line: &str, progress: &Progress) {
        match line.strip_prefix(&self.id).and_then(|l| l.strip_prefix(' ')) {
            Some(rest) => match rest.strip_prefix("+ ") {
                Some(n) => progress.add(n.parse().unwrap_or(0)),
                None => self.said.push(rest.into()),
            },
            // "Exiting with failure status due to previous errors" adds nothing.
            None if !line.trim().is_empty() && !line.contains("due to previous errors") && self.text.len() < 200 => self.text.push(line.trim().into()),
            None => {}
        }
    }

    fn has(&self, word: &str) -> bool {
        self.said.iter().any(|s| s == word)
    }

    fn why(self) -> anyhow::Error {
        match self.text.len() {
            0 => anyhow::anyhow!("it did not work, and the programs gave no reason"),
            _ => anyhow::anyhow!("{}", self.text.into_iter().take(5).collect::<Vec<_>>().join("\n")),
        }
    }
}

fn word(m: Option<&Master>, path: &Path) -> Vec<u8> {
    match m {
        Some(m) => m.quote(&path.to_string_lossy()),
        None => quote_path(path.as_os_str().as_encoded_bytes()),
    }
}

/// `$d` is the folder and `$t` a new one in it, for this work alone. `finish`
/// ends the work, and takes `$t` away. Names are UTF-8 in most archives, and
/// some programs change them in another locale.
const HEAD: &str = r#"
unset CDPATH; trap '' PIPE; exec 3>&1; COPYFILE_DISABLE=1; export COPYFILE_DISABLE
t=$d/.shellship-$id
gone() { rm -rf "$t" 2>/dev/null || { chmod -R u+rwx "$t"; rm -rf "$t"; } 2>/dev/null; }
trap 'gone; exit 1' TERM HUP INT
finish() { gone; exit 0; }
has() { command -v "$1" >/dev/null 2>&1; }
needs() { has "$1" || { echo "“$1” is not installed there"; finish; }; }
say() { echo "$id $*" >&3; }
if has locale; then
for l in C.UTF-8 C.utf8 en_US.UTF-8; do
case "$(LC_ALL=$l locale charmap 2>/dev/null)" in UTF-8) LC_ALL=$l; break ;; esac
done
else LC_ALL=C.UTF-8; fi
b=
if has bsdtar; then b=bsdtar; else case "$(tar --version 2>/dev/null)" in *bsdtar*) b=tar ;; esac; fi
T=tar; has tar || T=${b:-tar}
count() {
has dd || { cat; return; }
{ while n=$(dd bs=65536 count=256 2>&1 >&4); do
case "$n" in 0+0*) return 0 ;; esac
set -- ${n##*out}; [ -z "$1" ] || say + "$1"
done
case "$n" in *"roken pipe"*) ;; *) echo "$n" >&2 ;; esac; return 1; } 4>&1
}
(umask 077; mkdir "$t") || exit 0
"#;

/// Run `body` after [`HEAD`], for the folder `dir`. Each of `more` is a variable.
async fn run(m: Option<&Master>, dir: &Path, more: &[(&str, Vec<u8>)], body: &[u8], progress: &Progress) -> Result<Answers> {
    let mut a = Answers { id: format!("{:016x}", rand::random::<u64>()), ..Answers::default() };
    let mut script = format!("( id={}; d=", a.id).into_bytes();
    script.extend(word(m, dir));
    for (name, value) in more {
        script.extend([b"; ", name.as_bytes(), b"=", value].concat());
    }
    script.extend([HEAD.as_bytes(), body, b"\nfinish )\n"].concat());
    match m {
        Some(m) => {
            if let Some(why) = run_lines(m, &script, progress, |l| a.line(l, progress)).await? {
                return Err(why.context("Only a server that runs commands can work on archives. Do it on this computer, and copy the result"));
            }
        }
        None => run_here(&script, progress, |l| a.line(l, progress)).await?,
    }
    Ok(a)
}

/// Pack the items `names` of the folder `dir` into `target`, a new file in it.
/// The result is what could not be read, and is missing in the archive.
/// `m`: the server, or this computer.
pub async fn pack(m: Option<&Master>, dir: &Path, names: &[&Path], target: &Path, format: Format, progress: &Arc<Progress>) -> Result<Vec<String>> {
    #[cfg(windows)]
    if m.is_none() {
        return here::pack(dir, names, target, format, progress).await;
    }
    let zip = format == Format::Zip;
    let mut body = b"cd \"$d\" || finish\nset --".to_vec();
    for n in names {
        body.push(b' ');
        // “-x” is an option, and “@x” an archive to bsdtar.
        if zip || matches!(n.as_os_str().as_encoded_bytes().first(), Some(b'-' | b'@')) {
            body.extend(word(m, Path::new(&format!("./{}", n.display()))));
        } else {
            body.extend(word(m, n));
        }
    }
    body.push(b'\n');
    if zip {
        // It only warns about a name that is not there.
        body.extend(
            b"for f; do [ -e \"$f\" ] || [ -h \"$f\" ] || { echo \"$f: No such file or directory\"; say part; }; done\n\
              if has zip; then zip -r -y \"$t/a.zip\" \"$@\" >\"$t/z\" 2>&1; r=$?\n\
              [ $r = 0 ] || sed -n -e 's/.*zip warning: //p' -e 's/.*zip error: //p' \"$t/z\" | grep -v -e '^Permission denied' -e '^Not all files'\n\
              [ $r != 18 ] || { say part; r=0; }\n\
              elif [ -n \"$b\" ]; then $b --format=zip -cf \"$t/a.zip\" \"$@\"; r=$?\n\
              [ $r = 0 ] || { $b -tf \"$t/a.zip\" >/dev/null 2>&1 && say part && r=0; }\n\
              else needs zip; fi\n[ $r = 0 ] && mv \"$t/a.zip\" \"$t/a\" || finish\n",
        );
    } else {
        let (needs, stream) = format.program().map_or((String::new(), "cat".into()), |(p, how, _)| (format!("needs {p}; "), format!("{p} {how}")));
        body.extend(
            format!(
                "{needs}needs $T\n{{ $T -cf - -- \"$@\"; echo $? >\"$t/s\"; }} | count | {stream} >\"$t/a\" || finish\n\
                 read -r r <\"$t/s\"; [ \"$r\" = 0 ] || say part\n"
            )
            .bytes(),
        );
    }
    body.extend("if [ -e \"$p\" ] || [ -h \"$p\" ]; then echo \"“${p##*/}” is there already\"; finish; fi\nmv \"$t/a\" \"$p\" && say done".bytes());
    let a = run(m, dir, &[("p", word(m, target))], &body, progress).await?;
    if !a.has("done") {
        return Err(a.why());
    }
    Ok(match (a.has("part"), a.text.is_empty()) {
        (false, _) => Vec::new(),
        (true, false) => a.text,
        (true, true) => vec!["some files could not be read".into()],
    })
}

/// Commands that write the names in the archive `$a` to `$t/n`, and longer lines
/// about the same to `$t/v`. They set `r` to 0 when all went well.
fn listing(format: Format) -> String {
    if format == Format::Zip {
        // The password keeps the programs from asking for one.
        return "if [ -n \"$b\" ]; then $b --passphrase none -tf \"$a\" >\"$t/n\" && $b --passphrase none -tvf \"$a\" >\"$t/v\"; r=$?\n\
                elif unzip -Z1 \"$t/a.zip\" >\"$t/n\" 2>/dev/null; then unzip -Z -s \"$t/a.zip\" >\"$t/v\"; r=$?; say zip\n\
                else echo '“unzip” is not installed there, or it cannot read this file'; finish; fi\n"
            .into();
    }
    let (needs, stream) = unpacker(format);
    // The file is read once: `tee` gives it to both.
    format!(
        "{needs}needs $T\nmkfifo \"$t/f\" || finish\n\
         {{ $T -tf - 2>/dev/null; echo $? >\"$t/1\"; cat >/dev/null; }} <\"$t/f\" >\"$t/n\" &\n\
         {{ {stream}; echo $? >\"$t/0\"; }} | tee \"$t/f\" | {{ $T -tvf - 2>\"$t/e\"; echo $? >\"$t/2\"; cat >/dev/null; }} >\"$t/v\"\n\
         wait; r=$(cat \"$t/0\" \"$t/1\" \"$t/2\" | tr -d '\\n'); [ \"$r\" != 000 ] || r=0; cat \"$t/e\"\n"
    )
}

/// What it needs, and the command that gives the tar in `$a`.
fn unpacker(format: Format) -> (String, String) {
    match format.program() {
        // The status of a pipe is that of its last part.
        Some((p, _, how)) => (format!("needs {p}; "), format!("count <\"$a\" | {p} {how}")),
        None => (String::new(), "count <\"$a\"".into()),
    }
}

/// Extract the archive `file` into the folder `dir`. What is in it gets a name
/// that is free there: its own when it is one item, and else a new folder with
/// the name `stem`. The result is what could not be made, and is missing.
pub async fn extract(m: Option<&Master>, file: &Path, dir: &Path, stem: &str, format: Format, progress: &Arc<Progress>) -> Result<Vec<String>> {
    #[cfg(windows)]
    if m.is_none() {
        return here::extract(file, dir, stem, format, progress).await;
    }
    let vars = [("a", word(m, file)), ("n", word(m, Path::new(stem)))];
    // `unzip` takes a name with [ ] for several files.
    let begin = "[ -r \"$a\" ] || { echo \"“${a##*/}” cannot be read\"; finish; }\nln -s \"$a\" \"$t/a.zip\" || finish\n";
    let list = format!(
        "{begin}{}[ \"$r\" = 0 ] || finish\n\
         grep -n -e '^[lh]' -e ' link to ' -e ' -> ' \"$t/v\" >\"$t/l\"; sed \"s/^/$id l /\" \"$t/l\" >&3\n\
         say names $(wc -l <\"$t/n\") $(wc -l <\"$t/v\")\n\
         if [ -s \"$t/l\" ]; then cat \"$t/n\"; else grep -E '^/|(^|/)\\.\\.(/|$)' \"$t/n\"; fi | sed \"s/^/$id n /\" >&3\nsay done",
        listing(format)
    );
    let a = run(m, dir, &vars, list.as_bytes(), progress).await?;
    if !a.has("done") {
        return Err(a.why());
    }
    // GNU tar and BusyBox leave out the beginning of such a name, and say so.
    if a.text.iter().any(|t| t.to_ascii_lowercase().contains("removing leading")) {
        bail!("A name in the archive leads out of the folder. Nothing was extracted");
    }
    check(&a.said)?;

    let work = if format == Format::Zip {
        "if [ -n \"$b\" ]; then $b --passphrase none -xof \"$a\"; r=$?\n\
         else unzip -q -o -P none ../a.zip >../o 2>&1; r=$?; cat ../o\n\
         [ $r != 1 ] || grep -q skipping: ../o || r=0; fi\n"
            .to_string()
    } else {
        let (_, stream) = unpacker(format);
        format!(
            "o=; ! $T --help 2>&1 | grep -q no-same-permissions || o=--no-same-permissions\n\
             {{ {stream}; echo $? >../0; }} | {{ $T -xo $o -f - && cat >/dev/null; }}; r=$?\nread -r s <../0; [ $r != 0 ] || r=$s\n"
        )
    };
    let rest = format!(
        "{begin}mkdir \"$t/x\" && cd \"$t/x\" || finish\n{work}[ \"$r\" = 0 ] || finish\n\
         find . -type f \\( -perm -4000 -o -perm -2000 \\) -exec chmod ug-s {{}} + 2>/dev/null\n\
         set --\nfor f in * .[!.]* ..?*; do\n[ -e \"$f\" ] || [ -h \"$f\" ] || continue\nset -- \"$@\" \"$f\"; [ $# -lt 2 ] || break\ndone\n\
         case $# in 0) echo 'the archive is empty'; finish ;; 1) s=$t/x/$1; n=$1 ;; *) s=$t/x ;; esac\n\
         cd \"$d\" || finish\ne=; k=$n\nif [ ! -d \"$s\" ]; then case \"$n\" in ?*.*) e=.${{n##*.}}; k=${{n%.*}} ;; esac; fi\n\
         i=1; q=$d/$n\nwhile [ -e \"$q\" ] || [ -h \"$q\" ]; do i=$((i + 1)); q=\"$d/$k $i$e\"; done\n\
         mv \"$s\" \"$q\" 2>/dev/null || {{ chmod u+w \"$s\" && mv \"$s\" \"$q\" && chmod u-w \"$q\"; }} && say done"
    );
    let a = run(m, dir, &vars, rest.as_bytes(), progress).await?;
    if a.has("done") { Ok(Vec::new()) } else { Err(a.why()) }
}

/// Is there nothing in the archive that gets out of the folder it is extracted
/// to: a name, or a link that a later name goes through? `said`: by the script
/// above. "l 7:lrwxrwxrwx…" is line 7 of the long list and "n …" a name.
/// Without links only the bad names are there.
fn check(said: &[String]) -> Result<()> {
    let names: Vec<&str> = said.iter().filter_map(|s| s.strip_prefix("n ")).collect();
    if let Some(bad) = names.iter().find(|n| leaves(n)) {
        bail!("“{bad}” in the archive leads out of the folder. Nothing was extracted");
    }
    let lines: Vec<(usize, &str)> = said.iter().filter_map(|s| s.strip_prefix("l ")?.split_once(':')).filter_map(|(n, l)| Some((n.parse().ok()?, l))).collect();
    if lines.is_empty() {
        return Ok(());
    }
    // The long list of `unzip` has other lines too, so that a name is looked for.
    let zip = said.iter().any(|s| s == "zip");
    let counts: Vec<&str> = said.iter().filter_map(|s| s.strip_prefix("names ")).flat_map(str::split_whitespace).collect();
    let same = matches!(counts.as_slice(), [a, b] if a == b && a.parse() == Ok(names.len()));
    if !zip && !same {
        bail!("The names in the archive have line breaks, so that they can't be checked. Nothing was extracted");
    }
    let mut links = HashSet::new();
    let mut targets = Vec::new();
    for (n, line) in lines {
        if zip {
            if line.starts_with('l') {
                links.extend(names.iter().filter(|name| line.strip_suffix(**name).is_some_and(|l| l.ends_with(' '))).map(|n| plain(n)));
            }
            continue;
        }
        let Some(name) = n.checked_sub(1).and_then(|n| names.get(n)) else { bail!("The list of the archive can't be read") };
        if line.starts_with('l') {
            links.insert(plain(name));
        } else if let Some(target) = [" link to ", " -> "].iter().find_map(|s| line.split_once(&format!("{name}{s}"))) {
            // Another name of a file: it can be written through that.
            targets.push(target.1);
        }
    }
    if let Some(bad) = targets.iter().find(|t| leaves(t)) {
        bail!("A link in the archive leads to “{bad}”, out of the folder. Nothing was extracted");
    }
    let through = |n: &str| {
        let n = plain(n);
        n.match_indices('/').any(|(at, _)| links.contains(&n[..at]))
    };
    if let Some(bad) = names.iter().chain(&targets).find(|n| through(n)) {
        bail!("“{bad}” in the archive goes through a link. Nothing was extracted");
    }
    let mut seen = HashSet::new();
    if let Some(bad) = names.iter().map(|n| plain(n)).find(|n| !seen.insert(n.clone()) && links.contains(n)) {
        bail!("“{bad}” is a link in the archive, and is in it a second time. Nothing was extracted");
    }
    Ok(())
}

fn leaves(name: &str) -> bool {
    name.starts_with('/') || name.split('/').any(|p| p == "..")
}

/// Without "./" and "/" at the end.
fn plain(name: &str) -> String {
    name.split('/').filter(|p| !p.is_empty() && *p != ".").collect::<Vec<_>>().join("/")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use std::process::Command;

    #[test]
    fn formats() {
        assert_eq!(Format::of("a.b.TAR.gz"), Some((Format::Gzip, "a.b")));
        assert_eq!(Format::of("ü.zip"), Some((Format::Zip, "ü")));
        assert_eq!((Format::of(".zip"), Format::of("a.gz"), Format::of("ü")), (None, None, None));
        assert_eq!(Format::Xz.ending(), ".tar.xz");
    }

    #[test]
    fn what_gets_out() {
        let ask = |said: &[&str]| check(&said.iter().map(|s| s.to_string()).collect::<Vec<_>>()).map_err(|e| e.to_string());
        assert!(ask(&["names 2 2"]).is_ok());
        for bad in ["/etc/x", "../x", "a/../../x", "a/.."] {
            assert!(ask(&["names 1 1", &format!("n {bad}")]).unwrap_err().contains("out of the folder"), "{bad}");
        }
        let two = |name: &str, line: &str, second: &str| ask(&["names 2 2", &format!("l 1:{line}"), &format!("n {name}"), &format!("n {second}")]);
        assert!(two("a", "lrwxrwxrwx u/g 0 2026-01-01 00:00 a -> /etc", "ab/x").is_ok());
        assert!(two("./a", "lrwxrwxrwx u/g 0 2026-01-01 00:00 ./a -> /etc", "a/x").unwrap_err().contains("through a link"));
        assert!(two("a", "lrwxrwxrwx u/g 0 2026-01-01 00:00 a -> /etc", "./a").unwrap_err().contains("second time"));
        assert!(two("a", "hrw-r--r-- u/g 0 2026-01-01 00:00 a link to b", "b").is_ok());
        assert!(two("a", "hrw-r--r-- u/g 0 2026-01-01 00:00 a link to ../b", "b").unwrap_err().contains("../b"));
        assert!(two("a", "-rw-r--r-- u/g 0 2026-01-01 00:00 a -> /etc/passwd", "b").unwrap_err().contains("/etc/passwd"));
        assert!(two("x -> /y", "-rw-r--r-- u/g 0 2026-01-01 00:00 x -> /y", "b").is_ok());
        // A line break makes two lines of a name, in one of the lists.
        assert!(ask(&["names 3 2", "l 1:lrwx a -> b", "n a", "n b", "n c"]).is_err());
        assert!(ask(&["zip", "names 2 4", "l 2:lrwxrwxrwx  3.0 unx 4 bx stor 26-Jan-01 00:00 a", "n a", "n a/b"]).unwrap_err().contains("through a link"));
    }

    #[cfg(unix)]
    fn sh(dir: &Path, script: &str) {
        assert!(Command::new("sh").arg("-ec").arg(script).current_dir(dir).status().unwrap().success(), "{script}");
    }

    #[cfg(unix)]
    fn list(dir: &Path) -> Vec<String> {
        let mut all: Vec<_> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        all.sort();
        all
    }

    /// With the programs of this computer, as far as they are there.
    #[cfg(unix)]
    #[tokio::test]
    async fn here() {
        let base = crate::private::new_temp_dir("shellship-archive").unwrap();
        let progress = Arc::new(Progress::default());
        sh(&base, "mkdir 'a b' && echo one >'a b/ü.txt' && echo two >'a b/.hidden' && ln -s /etc 'a b/link' && echo 3 >-dash && echo 4 >@at");
        for (format, program) in [(Format::Tar, "tar"), (Format::Gzip, "gzip"), (Format::Xz, "xz"), (Format::Zstd, "zstd"), (Format::Zip, "bsdtar")] {
            if !Command::new("sh").args(["-c", "command -v \"$0\" >/dev/null", program]).status().unwrap().success() {
                continue;
            }
            let file = base.join(format!("it's $HOME [1]{}", format.ending()));
            let names: Vec<&Path> = ["a b", "-dash", "@at"].iter().map(Path::new).collect();
            assert_eq!(pack(None, &base, &names, &file, format, &progress).await.unwrap(), Vec::<String>::new());
            assert!(pack(None, &base, &names, &file, format, &progress).await.unwrap_err().to_string().contains("there already"));
            let out = base.join("out");
            std::fs::create_dir(&out).unwrap();
            extract(None, &file, &out, "stem", format, &progress).await.unwrap();
            extract(None, &file, &out, "stem", format, &progress).await.unwrap();
            assert_eq!(list(&out), ["stem", "stem 2"], "{format:?}");
            assert_eq!(list(&out.join("stem")), ["-dash", "@at", "a b"], "{format:?}");
            // Some programs of macOS write the letter in two parts, which is the same name there.
            let names: Vec<String> = list(&out.join("stem/a b")).iter().map(|n| n.replace("u\u{308}", "ü")).collect();
            assert_eq!(names, [".hidden", "link", "ü.txt"], "{format:?}");
            assert_eq!(std::fs::read_link(out.join("stem/a b/link")).unwrap(), Path::new("/etc"));
            std::fs::remove_dir_all(&out).unwrap();
            std::fs::remove_file(&file).unwrap();
        }
        assert_eq!(list(&base), ["-dash", "@at", "a b"]);
        std::fs::remove_dir_all(&base).unwrap();
    }
}
