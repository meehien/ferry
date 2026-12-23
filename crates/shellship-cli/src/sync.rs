//! `shellship-cli HOST sync`: Compare and Sync of the window, once or for as long
//! as the program runs.

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use clap::{Args, ValueEnum};
use shellship_core::rules::Masks;
use shellship_core::ssh::Target;
use shellship_core::sync::{Action, By, Diff, Mode, Opts, Scope};
use shellship_core::transfer::Progress;
use shellship_model::exec::{Executor, LocalFuture};
use shellship_model::jobs::{self, Op};
use shellship_model::keeping::{self, State};
use shellship_model::sync::{self, Plan};
use shellship_model::vfs::{Location, Server};
use tokio::sync::Notify;

use crate::out::{Exit, Json, Out, code, plain};

#[derive(Clone, Copy, ValueEnum)]
enum Direction {
    /// The server gets what this computer has.
    ToServer,
    /// This computer gets what the server has.
    ToLocal,
    /// Both get what the other one has, and the newer file wins.
    Both,
}

#[derive(Clone, Copy, ValueEnum)]
enum Compare {
    /// Size and time.
    Time,
    Size,
    Checksum,
}

#[derive(Args)]
pub struct SyncArgs {
    /// The folder on this computer.
    local: PathBuf,
    /// The folder on the server.
    remote: String,
    #[arg(long, value_enum, default_value = "to-server")]
    direction: Direction,
    /// How to tell that two files are the same.
    #[arg(long, value_enum, default_value = "time")]
    compare: Compare,
    /// Delete what the source does not have. This does not use the trash.
    #[arg(long)]
    delete: bool,
    /// Only files that are on both sides.
    #[arg(long)]
    existing: bool,
    /// Only the files in the folder itself.
    #[arg(long)]
    no_subfolders: bool,
    /// Leave out names with a dot at the start.
    #[arg(long)]
    no_hidden: bool,
    /// Names to leave out, for example "*.log; .git/; /build".
    #[arg(long, value_name = "MASKS", default_value = "")]
    leave_out: String,
    /// Only say what would be done.
    #[arg(long)]
    dry_run: bool,
    /// Go on: do each change of the local folder on the server as well.
    #[arg(long, conflicts_with = "dry_run")]
    watch: bool,
}

/// Of the one sync that is kept going, for the log.
const NAME: &str = "shellship-cli";

/// The main loop of the model.
struct Loop;

impl Executor for Loop {
    fn spawn_local(&self, f: LocalFuture) {
        tokio::task::spawn_local(f);
    }
    fn after(&self, d: Duration, f: Box<dyn FnOnce()>) {
        tokio::task::spawn_local(async move {
            tokio::time::sleep(d).await;
            f();
        });
    }
    fn every(&self, d: Duration, mut f: Box<dyn FnMut() -> bool>) {
        tokio::task::spawn_local(async move {
            while f() {
                tokio::time::sleep(d).await;
            }
        });
    }
}

/// Returns the exit code.
pub async fn run(target: Target, args: &SyncArgs, out: &Rc<Out>, progress: &Arc<Progress>, stopped: impl Future<Output = ()>) -> Result<i32> {
    tokio::task::LocalSet::new().run_until(work(target, args, out, progress, stopped)).await
}

async fn work(target: Target, args: &SyncArgs, out: &Rc<Out>, progress: &Arc<Progress>, stopped: impl Future<Output = ()>) -> Result<i32> {
    shellship_model::settings::alone();
    shellship_model::exec::install(Loop);
    let usage = |text: &str| Exit(code::USAGE, text.into());
    let opts = Opts {
        mode: match args.direction {
            Direction::ToServer => Mode::ToRight,
            Direction::ToLocal => Mode::ToLeft,
            Direction::Both => Mode::Both,
        },
        by: match args.compare {
            Compare::Time => By::Time,
            Compare::Size => By::Size,
            Compare::Checksum => By::Content,
        },
        delete: args.delete,
        existing: args.existing,
    };
    if opts.delete && opts.mode == Mode::Both {
        return Err(usage("--delete needs one direction, because with both ways a deleted file looks like a new one").into());
    }
    let server = Server { host: target.host.clone(), port: target.port };
    shellship_model::conn::targets(move |_| target.clone());
    let mut plan = Plan {
        left: Location::Local(std::path::absolute(&args.local)?),
        right: Location::Remote { server: server.clone(), path: args.remote.clone() },
        scope: Scope { masks: Masks::parse(&args.leave_out), hidden: !args.no_hidden, subfolders: !args.no_subfolders, only: None },
        opts,
    };
    if let Some(why) = if args.watch { keeping::problem(&plan) } else { plan.problem() } {
        return Err(usage(why).into());
    }

    let all = async {
        let conn = shellship_model::conn::get(&server).await.map_err(|e| Exit(code::CONNECTION, e))?;
        if !args.remote.starts_with('/') {
            plan.right = Location::Remote { server: server.clone(), path: conn.home.clone() }.join(&args.remote);
        }
        drop(conn);
        if args.watch {
            keep(plan, out);
            std::future::pending().await
        } else {
            once(&plan, args.dry_run, out, progress).await
        }
    };
    tokio::select! {
        r = all => return r,
        () = stopped => {}
    }
    // The transfers remove what is not complete.
    let quiet = Rc::new(Notify::new());
    jobs::listen({
        let quiet = quiet.clone();
        move || {
            quiet.notify_one();
            true
        }
    });
    keeping::forget(NAME);
    for j in jobs::jobs() {
        jobs::stop(&j);
    }
    while jobs::busy() > 0 {
        quiet.notified().await;
    }
    // This is how a watch ends.
    Ok(if args.watch { code::DONE } else { code::STOPPED })
}

fn words(d: &Diff) -> (&'static str, &'static str) {
    match d.action {
        Action::CopyRight => ("copy", "server"),
        Action::CopyLeft => ("copy", "local"),
        Action::DeleteRight => ("delete", "server"),
        Action::DeleteLeft => ("delete", "local"),
        Action::MoveRight => ("move", "server"),
        Action::MoveLeft => ("move", "local"),
        Action::Conflict => ("conflict", ""),
    }
}

fn say(out: &Out, d: &Diff) {
    let (action, on) = words(d);
    let text = || {
        let slash = if d.is_dir { "/" } else { "" };
        let name = match &d.from {
            Some(from) => format!("{from}{slash} -> {}{slash}", d.rel),
            None => format!("{}{slash}", d.rel),
        };
        plain(&format!("{action:<8} {on:<6}  {name}"))
    };
    let json = || {
        Json::event("change")
            .text("action", action)
            .maybe(Some(on).filter(|o| !o.is_empty()), |j, on| j.text("on", on))
            .text("path", &d.rel)
            .maybe(d.from.as_ref(), |j, from| j.text("from", from))
            .on("folder", d.is_dir)
            .count("size", d.size)
            .text("reason", d.reason)
    };
    out.say(text, json);
}

async fn once(plan: &Plan, dry_run: bool, out: &Rc<Out>, progress: &Arc<Progress>) -> Result<i32> {
    let server = plan.right.server().expect("it is on the server");
    let lost = || shellship_model::conn::peek(server).is_none();
    let failed = |text: String| Exit(if lost() { code::CONNECTION } else { code::FAILED }, text);
    let seen = sync::look(plan, progress, |_| ()).await.map_err(failed)?;
    if seen.deletes_all(&plan.opts) {
        return Err(failed(sync::EMPTY.into()).into());
    }
    let mut diffs = seen.compare(&plan.opts);
    diffs.iter().for_each(|d| say(out, d));
    let before = diffs.len();
    diffs.retain(|d| d.action != Action::Conflict);
    let conflicts = before - diffs.len();

    let (mut files, mut bytes, mut errors) = (0, 0, 0);
    if !dry_run {
        for w in sync::work(plan, &diffs) {
            // What could not be copied can be the only copy that is left.
            if w.op == Op::Delete && errors > 0 {
                out.error("Nothing was deleted, because of the errors before");
                break;
            }
            let end = jobs::quietly(w.op, w.items, w.dest, false, w.rules).await;
            files += if w.op == Op::Copy { end.files } else { 0 };
            bytes += end.bytes;
            errors += end.errors.len();
            end.errors.iter().for_each(|e| out.error(e));
            if end.why.is_some() && lost() {
                return Ok(code::CONNECTION);
            }
        }
    }
    let of = |op: &str| diffs.iter().filter(|d| words(d).0 == op).count() as u64;
    out.object(|| {
        Json::event("summary")
            .on("dry_run", dry_run)
            .count("copy", of("copy"))
            .count("move", of("move"))
            .count("delete", of("delete"))
            .count("conflicts", conflicts as u64)
            .count("errors", errors as u64)
            .count("files_copied", files)
            .count("bytes_copied", bytes)
    });
    Ok(match (errors, conflicts) {
        (0, 0) => code::DONE,
        (0, _) => code::CONFLICTS,
        _ => code::FAILED,
    })
}

/// Until the program ends.
fn keep(plan: Plan, out: &Rc<Out>) {
    // What is done has its line in the log.
    let (o, last) = (out.clone(), Cell::new(0));
    let done = move || {
        for l in shellship_core::log::TRANSFERS.after(last.get()) {
            last.set(l.number);
            let error = l.level == shellship_core::log::Level::Error;
            o.say(|| l.text.lines().map(plain).collect::<Vec<_>>().join("\n"), || Json::event("transfer").on("error", error).text("text", &l.text));
        }
        true
    };
    shellship_model::log::follow(shellship_model::log::Kind::Transfers, done);
    let out = out.clone();
    keeping::alone(NAME, plan, move |state| {
        let (name, text) = match state {
            State::Working => ("working", ""),
            State::InSync(but) => ("in-sync", but.as_str()),
            State::Problem(e) => ("problem", e.as_str()),
        };
        out.object(|| Json::event("state").text("state", name).maybe(Some(text).filter(|t| !t.is_empty()), |j, t| j.text("text", t)));
        match state {
            State::Working => {}
            State::InSync(but) if but.is_empty() => out.note("in sync"),
            State::InSync(but) => out.note(&format!("in sync, {but}")),
            State::Problem(e) => out.note(&format!("not in sync: {}", plain(e))),
        }
    });
}
