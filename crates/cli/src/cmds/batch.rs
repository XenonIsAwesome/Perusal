//! `perusal-cli batch`: walk the review one batch at a time, like the floating bar of the desktop app.
//!
//! A batch is one file, a manual group, or an automatic group (the grouping rules, when `group_related` is on). The batches are those of the
//! saved view (`review view`). The position is saved with the review, so the app and the next command continue where this one stopped.
use crate::ctx::Ctx;
use crate::error::{CliError, CliResult};
use crate::opened::{open, session_err, thousands, Opened};
use crate::output::{render_table, Col, Paint, Row};
use crate::row;
use clap::{Arg, ArgAction, ArgMatches, Command};
use perusal_session::grouping;
use perusal_session::local::OpenOptions;
use perusal_session::select::{batches_of, match_paths};
use serde_json::{json, Value};

pub fn command() -> Command {
    use crate::meta::CommandMetaExt;
    Command::new("batch")
        .about("Walk the review one batch at a time")
        .guide("files")
        .subcommand_required(true)
        .arg_required_else_help(true)
        .subcommand(
            Command::new("list")
                .about("List the batches of the saved view: one file, a manual group, or an automatic group each")
                .arg(Arg::new("group").long("group").value_name("on|off").value_parser(["on", "off"]).help("Override the grouping setting for this call")),
        )
        .subcommand(
            Command::new("show")
                .about("Show one batch: its files and stats (default: the current batch)")
                .arg(Arg::new("n").value_name("N").value_parser(clap::value_parser!(usize)).help("Batch number, from `batch list`")),
        )
        .subcommand(
            Command::new("next")
                .about("Move to the next batch of the saved view, wrapping at the end; the position is saved")
                .arg(Arg::new("mark").long("mark").action(ArgAction::SetTrue).help("Mark the batch you are leaving as viewed first"))
                .arg(Arg::new("unviewed").long("unviewed").action(ArgAction::SetTrue).help("Skip batches that are already fully viewed")),
        )
        .subcommand(Command::new("back").about("Go back one batch (covers a forgotten comment)"))
        .subcommand(
            Command::new("group")
                .about("Make a manual batch out of two or more files; files already in another manual batch leave it")
                .arg(Arg::new("paths").value_name("PATH").num_args(1..).required(true).help("Paths or quoted globs")),
        )
        .subcommand(
            Command::new("ungroup")
                .about("Dissolve the manual batch of each path (default: the current batch)")
                .arg(Arg::new("paths").value_name("PATH").num_args(0..).help("Paths or quoted globs"))
                .arg(Arg::new("all").long("all").action(ArgAction::SetTrue).conflicts_with("paths").help("Dissolve every manual batch")),
        )
}

pub fn run(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    match m.subcommand() {
        Some(("list", s)) => list(ctx, s),
        Some(("show", s)) => show(ctx, s),
        Some(("next", s)) => step(ctx, s, true),
        Some(("back", s)) => step(ctx, s, false),
        Some(("group", s)) => group(ctx, s),
        Some(("ungroup", s)) => ungroup(ctx, s),
        _ => Err(CliError::invalid_input("batch needs a subcommand")),
    }
}

fn open_nav(ctx: &mut Ctx, group: Option<bool>) -> CliResult<Opened> {
    let mut op = open(ctx, None, &OpenOptions::default())?;
    op.navigation(ctx, group)?;
    Ok(op)
}

fn kind_name(op: &Opened, b: &[usize]) -> &'static str {
    grouping::kind_of(&op.local.vm, b).as_str()
}

/// One batch as a list row.
fn batch_row(op: &Opened, n: usize, of: usize, b: &[usize], current: bool) -> Row {
    let files = &op.local.vm.files;
    let paths: Vec<&str> = b.iter().map(|&i| files[i].path.as_str()).collect();
    row! {
        "batch" => n,
        "of" => of,
        "current" => current,
        "kind" => kind_name(op, b),
        "files" => b.len(),
        "additions" => b.iter().map(|&i| u64::from(files[i].additions)).sum::<u64>(),
        "deletions" => b.iter().map(|&i| u64::from(files[i].deletions)).sum::<u64>(),
        "viewed" => b.iter().filter(|&&i| files[i].viewed).count(),
        "paths" => paths,
    }
}

fn list(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    let group = m.get_one::<String>("group").map(|g| g == "on");
    let mut op = open_nav(ctx, group)?;
    let cur = op.local.vm.cursor;
    let batches = batches_of(&mut op.local.vm);
    let rows: Vec<Row> = batches
        .iter()
        .enumerate()
        .map(|(i, b)| batch_row(&op, i + 1, batches.len(), b, i == cur))
        .collect();
    fn dim_no(s: &str) -> Paint {
        if s == "no" {
            Paint::Dim
        } else {
            Paint::Plain
        }
    }
    ctx.out.rows(
        vec![
            Col::new("batch", "BATCH").right(),
            Col::new("current", "NOW").paint(dim_no),
            Col::new("kind", "KIND"),
            Col::new("files", "FILES").right(),
            Col::new("additions", "+ADD").right(),
            Col::new("deletions", "-DEL").right(),
            Col::new("viewed", "VIEWED").right(),
            Col::new("paths", "PATHS"),
        ],
        rows,
    );
    ctx.out.hint("perusal-cli batch show");
    Ok(())
}

/// The files of the current batch as a document and a table: what `show`, `next`, `back` and `group` print.
fn batch_doc(ctx: &Ctx, op: &Opened, extra: Value, headline: &str) -> (Value, String) {
    let vm = &op.local.vm;
    let b = vm.current_batch().to_vec();
    let (n, of) = (vm.cursor + 1, vm.batch_count());
    let rows = op.file_rows(&b);
    let cols = [
        Col::new("status", "STATUS"),
        Col::new("path", "PATH"),
        Col::new("additions", "+ADD").right(),
        Col::new("deletions", "-DEL").right(),
        Col::new("flags", "FLAGS"),
    ];
    let (adds, dels) = b.iter().fold((0u64, 0u64), |(a, d), &i| {
        (
            a + u64::from(vm.files[i].additions),
            d + u64::from(vm.files[i].deletions),
        )
    });
    let s = ctx.out.style();
    let head = format!(
        "{} {} / {}    {} file{}    {} {}   {}\n",
        s.bold("batch"),
        s.bold(&n.to_string()),
        thousands(of as u64),
        b.len(),
        if b.len() == 1 { "" } else { "s" },
        s.green(&format!("+{}", thousands(adds))),
        s.red(&format!("-{}", thousands(dels))),
        s.dim(kind_name(op, &b)),
    );
    let mut text = String::new();
    if !headline.is_empty() {
        text.push_str(headline);
        text.push('\n');
    }
    text.push_str(&head);
    text.push_str(&render_table(&cols, &rows, s));
    let mut data = batch_row(op, n, of, &b, true);
    data.insert(
        "rows".into(),
        Value::Array(rows.into_iter().map(Value::Object).collect()),
    );
    let mut v = Value::Object(data);
    if let (Some(o), Some(e)) = (v.as_object_mut(), extra.as_object()) {
        for (k, x) in e {
            o.insert(k.clone(), x.clone());
        }
    }
    (v, text)
}

fn show(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    let mut op = open_nav(ctx, None)?;
    if let Some(&n) = m.get_one::<usize>("n") {
        grouping::goto(&mut op.local.vm, n).map_err(session_err)?;
    } else if op.local.vm.batch_count() == 0 {
        return Err(
            CliError::not_found("no files in the saved view, so there are no batches")
                .hint("perusal-cli review view --clear"),
        );
    }
    let (data, text) = batch_doc(ctx, &op, json!({}), "");
    ctx.out.doc(data, text);
    Ok(())
}

fn step(ctx: &mut Ctx, m: &ArgMatches, forward: bool) -> CliResult {
    let mut op = open_nav(ctx, None)?;
    let dry = ctx.g.dry_run;
    let mark = forward && m.get_flag("mark");
    let only = forward && m.get_flag("unviewed");
    let mv = if forward {
        grouping::next(&mut op.local.vm, &op.store, mark, only, dry)
    } else {
        grouping::back(&mut op.local.vm, &op.store, dry)
    }
    .map_err(session_err)?;
    if mv.all_viewed {
        ctx.out.warn("all_viewed", "every batch is already viewed: nowhere to go (without --unviewed, `batch next` still walks them)");
    } else if mv.at_start {
        ctx.out
            .warn("at_first_batch", "this is already the first batch");
    } else if mv.stayed {
        ctx.out.warn("only_one_batch", "there is only one batch");
    }
    if mv.wrapped {
        ctx.out.warn(
            "wrapped",
            "went past the last batch and came back to the first",
        );
    }
    let headline = match (dry, mv.marked.len()) {
        (true, 0) => "dry run: nothing is saved".to_string(),
        (true, n) => format!(
            "dry run: would mark {n} file{} viewed, nothing is saved",
            if n == 1 { "" } else { "s" }
        ),
        (false, 0) => String::new(),
        (false, n) => format!("marked {n} file{} viewed", if n == 1 { "" } else { "s" }),
    };
    let extra = json!({"from": mv.from + 1, "moved": !mv.stayed, "wrapped": mv.wrapped, "marked": mv.marked, "dry_run": dry});
    let (data, text) = batch_doc(ctx, &op, extra, &headline);
    ctx.out.doc(data, text);
    Ok(())
}

/// The files the paths name, each pattern having to match something.
fn members(op: &Opened, patterns: &[String]) -> CliResult<Vec<usize>> {
    let (idx, missed) = match_paths(&op.local.vm.files, patterns);
    if let Some(m) = missed.first() {
        return Err(
            CliError::not_found(format!("'{m}' matches no file of this review"))
                .hint("perusal-cli files --all lists the files"),
        );
    }
    Ok(idx)
}

fn group(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    let patterns: Vec<String> = m
        .get_many::<String>("paths")
        .expect("required")
        .cloned()
        .collect();
    let mut op = open_nav(ctx, None)?;
    let idx = members(&op, &patterns)?;
    let g =
        grouping::group(&mut op.local.vm, &op.store, idx, ctx.g.dry_run).map_err(session_err)?;
    if g.visible < 2 {
        ctx.out.warn("not_in_view", "fewer than two of these files are in the saved view, so no batch shows until the view changes");
    }
    let headline = format!(
        "{}made a manual batch of {} files",
        if ctx.g.dry_run {
            "dry run: would have "
        } else {
            ""
        },
        g.members.len()
    );
    let (data, text) = batch_doc(
        ctx,
        &op,
        json!({"grouped": g.members.len(), "dry_run": ctx.g.dry_run}),
        &headline,
    );
    ctx.out.doc(data, text);
    Ok(())
}

fn ungroup(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    let mut op = open_nav(ctx, None)?;
    let dry = ctx.g.dry_run;
    let (what, dissolved) = if m.get_flag("all") {
        let n = grouping::ungroup_all(&mut op.local.vm, &op.store, dry).map_err(session_err)?;
        (
            format!("{n} manual batch{}", if n == 1 { "" } else { "es" }),
            n,
        )
    } else {
        let patterns: Vec<String> = m
            .get_many::<String>("paths")
            .map(|v| v.cloned().collect())
            .unwrap_or_default();
        let idx = if patterns.is_empty() {
            op.local.vm.current_batch().to_vec()
        } else {
            members(&op, &patterns)?
        };
        let gone =
            grouping::ungroup(&mut op.local.vm, &op.store, &idx, dry).map_err(session_err)?;
        (
            format!(
                "the manual batch of {} file{}",
                gone.len(),
                if gone.len() == 1 { "" } else { "s" }
            ),
            gone.len(),
        )
    };
    if dissolved == 0 {
        ctx.out.warn(
            "no_manual_batch",
            "none of these files is in a manual batch",
        );
    }
    let human = format!(
        "{}dissolved {what}",
        if dry { "dry run: would have " } else { "" }
    );
    let batches = op.local.vm.batch_count();
    ctx.out.doc(
        json!({"dissolved": dissolved, "batches": batches, "dry_run": dry}),
        human,
    );
    Ok(())
}
