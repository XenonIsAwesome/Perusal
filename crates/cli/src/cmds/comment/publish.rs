//! `comment publish` (post drafts now) and `comment relocate` (give a draft a new anchor). The rules (which drafts a host
//! takes, the current-head check) are in `perusal_session::threads`; this file parses, asks and prints.
use super::{clean_path, db, find, lines_of, open, place_text, side_name, Opened};
use crate::cmds::thread::gate;
use crate::ctx::Ctx;
use crate::error::{CliError, CliResult};
use crate::meta::CommandMetaExt;
use crate::opened::{self, session_err};
use clap::{Arg, ArgAction, ArgMatches, Command};
use perusal_providers::NewComment;
use perusal_session::{threads, DiffIndex, Placement};
use serde_json::{json, Value};

fn draft_id() -> Arg {
    Arg::new("id")
        .value_name("ID")
        .required(true)
        .value_parser(clap::value_parser!(i64).range(1..))
        .help("Draft number (see `comment list`)")
}

pub(super) fn publish_command() -> Command {
    Command::new("publish")
        .about("Post drafts now as single comments, outside the review (posts at once)")
        .posts_to_host()
        .guide("comments")
        .arg(draft_id().num_args(1..))
}

pub(super) fn relocate_command() -> Command {
    Command::new("relocate")
        .about("Give a draft a new anchor, e.g. after `review update` left it stale (local)")
        .guide("comments")
        .arg(draft_id())
        .arg(
            Arg::new("path")
                .long("path")
                .value_name("PATH")
                .help("New file (default: the draft's)"),
        )
        .arg(
            Arg::new("line")
                .long("line")
                .value_name("N")
                .value_parser(clap::value_parser!(u32).range(1..))
                .conflicts_with("lines")
                .help("New line"),
        )
        .arg(
            Arg::new("lines")
                .long("lines")
                .value_name("A-B")
                .required_unless_present_any(["line", "whole_file"])
                .help("New range, e.g. 15-17"),
        )
        .arg(
            Arg::new("whole_file")
                .long("whole-file")
                .action(ArgAction::SetTrue)
                .conflicts_with_all(["line", "lines", "old"])
                .help("No lines: make it a comment on the whole file"),
        )
        .arg(
            Arg::new("old")
                .long("old")
                .action(ArgAction::SetTrue)
                .help("The lines are old-side (a removed line)"),
        )
}

pub(super) fn publish(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    let mut ids: Vec<i64> = vec![];
    for i in m.get_many::<i64>("id").expect("required") {
        if !ids.contains(i) {
            ids.push(*i);
        }
    }
    let mr = opened::resolve_mr(ctx, None)?;
    let o = open(ctx)?;
    let drafts = ids
        .iter()
        .map(|&i| find(&o, i))
        .collect::<CliResult<Vec<_>>>()?;
    ctx.require_network("comment publish")?;
    let head = o.store.pinned_head(o.id).map_err(db)?;
    let (repo, base) = threads::review_code(&ctx.data_dir(), &mr, &head).ok_or_else(|| {
        CliError::not_found("the code of this request is not in the cache").hint(format!(
            "perusal-cli review open {}",
            perusal_session::canonical(&mr)
        ))
    })?;
    // every draft is checked before the first one is posted
    let comments = drafts
        .iter()
        .map(|d| threads::comment_of(d, &repo, &base, &head).map_err(session_err))
        .collect::<CliResult<Vec<_>>>()?;
    threads::require_current_head(&mr, &head).map_err(session_err)?;
    let me = threads::me(&mr).map_err(session_err)?;
    let url = perusal_session::canonical(&mr);
    // the side comes from the comment that will be sent, so the preview cannot disagree with the post
    let side = |c: &NewComment| match c {
        NewComment::Inline(c) if !c.is_file() => Some(side_name(c.old_side)),
        _ => None,
    };
    let preview: Vec<Value> = drafts
        .iter()
        .zip(&comments)
        .map(|(d, c)| {
            json!({"id": d.id, "path": d.file, "start_line": d.start_line, "end_line": d.end_line, "side": side(c), "body": d.body})
        })
        .collect();
    let text = drafts
        .iter()
        .zip(&comments)
        .map(|(d, c)| {
            let mut place = place_text(d.file.as_deref(), lines_of(d), d.old_side);
            if d.file.is_some() && matches!(c, NewComment::General(_)) {
                place += " (posted as a general comment)";
            }
            format!("  #{}  {place}\n{}\n", d.id, indent(&d.body))
        })
        .collect::<String>();
    let n = drafts.len();
    let what = format!("{n} comment{}", if n == 1 { "" } else { "s" });
    if !gate(
        ctx,
        &format!("Post {what} to {url} as {me}"),
        json!({"action": "publish", "to": url, "as": me, "comments": preview}),
        format!("dry run: would post {what} to {url} as {me}\n{text}"),
    )? {
        return Ok(());
    }
    let mut done: Vec<i64> = vec![];
    for (d, c) in drafts.iter().zip(&comments) {
        if let Err(e) = threads::post(&mr, &head, c) {
            let mut e = session_err(e);
            e.message = format!(
                "draft #{} was not posted and is kept: {}{}",
                d.id,
                e.message,
                if done.is_empty() {
                    String::new()
                } else {
                    format!(" (already posted and removed: {done:?})")
                }
            );
            return Err(e);
        }
        done.push(d.id);
        // only now that the host accepted it
        o.store.delete_draft_in(o.id, d.id).map_err(db)?;
    }
    ctx.out.doc(
        json!({"posted": done, "to": url, "as": me}),
        format!(
            "{} posted {what} to {url} as {me}\n",
            ctx.out.style().green("✓")
        ),
    );
    Ok(())
}

fn indent(body: &str) -> String {
    body.lines()
        .map(|l| format!("      {l}"))
        .collect::<Vec<_>>()
        .join("\n")
}

/// The diff to validate a new anchor against: the one `open` built, else one read from the request's cache.
fn diff_of(ctx: &mut Ctx, o: &mut Opened) -> CliResult<DiffIndex> {
    if let Some(d) = o.diff.take() {
        return Ok(d);
    }
    let mr = opened::resolve_mr(ctx, None)?;
    let head = o.store.pinned_head(o.id).map_err(db)?;
    threads::review_code(&ctx.data_dir(), &mr, &head)
        .map(|(repo, base)| DiffIndex::new(&repo, &base, &head))
        .ok_or_else(|| {
            CliError::not_found(
                "the code of this review is not on this machine, so the lines cannot be checked",
            )
            .hint(format!(
                "perusal-cli review open {}",
                perusal_session::canonical(&mr)
            ))
        })
}

pub(super) fn relocate(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    let id = *m.get_one::<i64>("id").expect("required");
    let lines = match (m.get_one::<u32>("line"), m.get_one::<String>("lines")) {
        (Some(n), _) => Some((*n, *n)),
        (None, Some(r)) => Some(
            perusal_session::parse_lines(r)
                .map_err(|e| CliError::invalid_input(format!("--lines: {e}")))?,
        ),
        // clap requires one of the three
        (None, None) => None,
    };
    let old = m.get_flag("old");
    let path = m
        .get_one::<String>("path")
        .map(|p| clean_path(p))
        .transpose()?;
    let mut o = open(ctx)?;
    let d = find(&o, id)?;
    let path = path.or_else(|| d.file.clone()).ok_or_else(|| {
        CliError::invalid_input(format!(
            "draft #{id} is a general comment; name the file with --path"
        ))
    })?;
    if old && d.body.contains("```suggestion") {
        return Err(CliError::invalid_input(
            "this draft has a suggestion, which replaces lines of the new code; it cannot go on the old side",
        ));
    }
    if lines.is_none() && d.body.contains("```suggestion") {
        return Err(CliError::invalid_input(
            "this draft has a suggestion, which replaces lines; it cannot go on a whole file",
        ));
    }
    let what = place_text(Some(&path), lines, old);
    match diff_of(ctx, &mut o)?.place(&path, lines, old) {
        Placement::Commentable => {}
        _ => {
            return Err(CliError::invalid_input(format!(
                "{what} is not part of the diff; draft #{id} was not moved"
            ))
            .hint(format!("perusal-cli diff '{path}'")))
        }
    }
    let data = json!({"id": id, "path": path, "start_line": lines.map(|l| l.0), "end_line": lines.map(|l| l.1), "side": lines.map(|_| side_name(old)), "relocated": !ctx.g.dry_run});
    if ctx.g.dry_run {
        ctx.out
            .doc(data, format!("dry run: would move draft #{id} to {what}\n"));
        return Ok(());
    }
    o.store
        .relocate_draft(o.id, id, &path, lines, old)
        .map_err(db)?;
    ctx.out.doc(
        data,
        format!(
            "{} draft #{id} is now on {what}\n",
            ctx.out.style().green("✓")
        ),
    );
    Ok(())
}
