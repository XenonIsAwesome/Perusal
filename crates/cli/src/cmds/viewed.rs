//! `perusal-cli viewed`: mark files viewed or unviewed, list them, and show progress.
//!
//! Files are chosen with the shared selecting options (`crate::select`). With nothing named, `mark` and `unmark` act on the current batch
//! (what the eye checkbox of the floating bar does), and `list` on every file.
use crate::ctx::Ctx;
use crate::error::CliResult;
use crate::meta::CommandMetaExt;
use crate::opened::{self, open, progress_text};
use crate::output::Col;
use crate::select;
use clap::{Arg, ArgAction, ArgMatches, Command};
use perusal_session::local::OpenOptions;
use perusal_session::select::Fallback;
use serde_json::json;

fn marking(name: &'static str, about: &'static str) -> Command {
    select::args(Command::new(name).about(about)).arg(
        Arg::new("sync")
            .long("sync")
            .action(ArgAction::SetTrue)
            .help("Also tell the host (GitHub keeps viewed marks per pull request); GitLab and local branches keep marks on this machine and only warn"),
    )
}

pub fn command() -> Command {
    Command::new("viewed")
        .about("Viewed marks and progress")
        .guide("files")
        .subcommand_required(true)
        .arg_required_else_help(true)
        .subcommand(marking(
            "mark",
            "Mark files viewed (with no PATH: the current batch)",
        ))
        .subcommand(marking(
            "unmark",
            "Clear viewed marks (same selectors as mark)",
        ))
        .subcommand(select::args(
            Command::new("list").about("Print viewed paths, or with --unviewed the remaining ones"),
        ))
        .subcommand(
            Command::new("progress")
                .about("Viewed count over total (exit code 0 always)")
                .arg(
                    Arg::new("exclude_noisy")
                        .long("exclude-noisy")
                        .action(ArgAction::SetTrue)
                        .help("Do not count noisy files, as the progress bar can"),
                ),
        )
}

pub fn run(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    match m.subcommand() {
        Some(("mark", s)) => mark(ctx, s, true),
        Some(("unmark", s)) => mark(ctx, s, false),
        Some(("list", s)) => list(ctx, s),
        Some(("progress", s)) => progress(ctx, s),
        _ => Err(crate::error::CliError::invalid_input(
            "viewed needs a subcommand",
        )),
    }
}

fn mark(ctx: &mut Ctx, m: &ArgMatches, viewed: bool) -> CliResult {
    let sel = select::from_matches(m);
    let sync = m.get_flag("sync");
    let mut op = open(ctx, None, &OpenOptions::default())?;
    // --sync only does something for a GitHub pull request; say so before changing anything
    let sync_to = match (&op.remote, sync) {
        (Some(r), true) if r.mr.kind == perusal_providers::Kind::GitHub => {
            ctx.require_network("viewed --sync")?;
            Some(r.mr.clone())
        }
        (Some(r), true) => {
            ctx.out.warn(
                "sync_not_supported",
                &format!(
                    "{} keeps no viewed state: the marks stay on this machine",
                    r.mr.host
                ),
            );
            None
        }
        (None, true) => {
            ctx.out.warn("sync_not_supported", "--sync tells the host which files are viewed, and a local branch has no host: the marks stay on this machine");
            None
        }
        _ => None,
    };
    let picked = op.select(ctx, &sel, Fallback::CurrentBatch)?;
    let dry = ctx.g.dry_run;
    let (mut changed, mut already) = (vec![], 0usize);
    for &i in &picked.idx {
        if op.local.vm.files[i].viewed == viewed {
            already += 1;
            continue;
        }
        changed.push(op.local.vm.files[i].path.clone());
        if !dry {
            let (vm, store) = (&mut op.local.vm, &op.store);
            vm.set_viewed(store, i, viewed);
        }
    }
    // local marks first (they are the source of truth); the host copy follows and a failure there does not undo them
    let mut synced = None;
    if let (Some(mr), false, false) = (&sync_to, dry, changed.is_empty()) {
        match perusal_session::remote_review::sync_viewed(mr, &changed, viewed) {
            Ok(n) => synced = Some(n),
            Err(e) => ctx.out.warn(
                "sync_failed",
                &format!(
                    "the marks are saved here but {} did not take them: {e}",
                    mr.host
                ),
            ),
        }
    }
    let (v, t) = op.progress(false);
    let (v, t) = if dry {
        let delta = if viewed {
            changed.len() as isize
        } else {
            -(changed.len() as isize)
        };
        ((v as isize + delta).max(0) as usize, t)
    } else {
        (v, t)
    };
    let word = if viewed { "viewed" } else { "unviewed" };
    let n = changed.len();
    let synced_note = match synced {
        Some(k) => format!(", synced {k} to the host"),
        None => String::new(),
    };
    let verb = if dry { "dry run: would mark" } else { "marked" };
    let already_note = format!(
        "{}{synced_note}",
        if already > 0 {
            format!(", {already} already {word}")
        } else {
            String::new()
        }
    );
    let mut human = format!(
        "{verb} {n} file{} {word} ({}){already_note}    progress {}",
        if n == 1 { "" } else { "s" },
        picked.described,
        progress_text(v, t),
    );
    if !dry {
        human = format!("{} {human}", ctx.out.style().green("✓"));
    }
    let mut doc = json!({"marked": changed.len(), "already": already, "viewed": viewed, "paths": changed, "selection": picked.described, "dry_run": dry, "progress": {"viewed": v, "total": t}});
    if sync_to.is_some() {
        doc["synced"] = json!(synced);
    }
    ctx.out.doc(doc, human);
    Ok(())
}

fn list(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    let sel = select::from_matches(m);
    let mut op = open(ctx, None, &OpenOptions::default())?;
    let picked = op.select(ctx, &sel, Fallback::All)?;
    let idx: Vec<usize> = picked
        .idx
        .iter()
        .copied()
        .filter(|&i| sel.unviewed || op.local.vm.files[i].viewed)
        .collect();
    let rows = op
        .file_rows(&idx)
        .into_iter()
        .map(|mut r| {
            for k in [
                "flags",
                "noisy",
                "generated",
                "binary",
                "whitespace_only",
                "comments",
                "unresolved",
                "ai",
                "hunks",
                "size",
                "ext",
                "language",
                "old_path",
            ] {
                r.shift_remove(k);
            }
            r
        })
        .collect();
    ctx.out.rows(
        vec![
            Col::new("path", "PATH"),
            Col::new("status", "STATUS"),
            Col::new("additions", "+ADD").right(),
            Col::new("deletions", "-DEL").right(),
            Col::new("viewed", "VIEWED"),
        ],
        rows,
    );
    Ok(())
}

fn progress(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    let op = open(ctx, None, &OpenOptions::default())?;
    let (v_all, t_all) = op.progress(false);
    let (v_q, t_q) = op.progress(true);
    let pct = |v: usize, t: usize| {
        if t == 0 {
            0.0
        } else {
            (v as f64 * 1000.0 / t as f64).round() / 10.0
        }
    };
    let human = if m.get_flag("exclude_noisy") {
        format!("{} (noisy files not counted)", progress_text(v_q, t_q))
    } else if t_q != t_all {
        format!(
            "{}       excluding noisy files: {} / {}",
            progress_text(v_all, t_all),
            opened::thousands(v_q as u64),
            opened::thousands(t_q as u64)
        )
    } else {
        progress_text(v_all, t_all)
    };
    let (v, t) = if m.get_flag("exclude_noisy") {
        (v_q, t_q)
    } else {
        (v_all, t_all)
    };
    ctx.out.doc(
        json!({
            "viewed": v, "total": t, "percent": pct(v, t),
            "excluding_noisy": {"viewed": v_q, "total": t_q, "percent": pct(v_q, t_q)},
        }),
        human,
    );
    Ok(())
}
