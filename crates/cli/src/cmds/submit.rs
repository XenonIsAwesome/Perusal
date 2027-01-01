//! `perusal-cli submit`: finish a review.
//!
//! A local branch review writes the Markdown export to stdout or `--out FILE`; a remote pull or merge request is posted to
//! its host. Either way the drafts are deleted unless `--keep-drafts` and the review is marked `submitted`.
//!
//! The rules (verdicts, the draft counts, what a submit changes and in which order) are in `perusal_session::submit`;
//! this file parses the options, resolves the review and prints.
//!
//! Confirmation: a local export never leaves the machine, so it asks for nothing and `--yes` has no effect on it. A remote
//! post goes through `ctx.confirm` (exit 7 without a terminal unless `--yes`), after `--dry-run` has stopped.
use crate::ctx::Ctx;
use crate::error::{CliError, CliResult, Code};
use crate::meta::{ArgMeta, CommandMetaExt};
use crate::opened::{self, session_err};
use crate::target::{self, Target};
use clap::{Arg, ArgAction, ArgMatches, Command};
use perusal_core::store::Store;
use perusal_providers::Kind;
use perusal_session::local::{self, OpenOptions};
use perusal_session::submit::{self, Preflight, Verdict};
use perusal_session::{DiffIndex, Error as SessionError};
use serde_json::{json, Value};
use std::io::Read;
use std::path::PathBuf;

pub fn command() -> Command {
    Command::new("submit")
        .about("Send the review: a local branch writes the Markdown export; a pull or merge request is posted to its host (asks first)")
        .posts_to_host()
        .guide("submit")
        .arg(
            Arg::new("verdict")
                .long("verdict")
                .value_name("VERDICT")
                .value_parser(["comment", "approve", "request-changes"])
                .default_value("comment")
                .help("comment (needs a summary or a draft), approve, or request-changes (needs a summary)"),
        )
        .arg(
            Arg::new("summary")
                .long("summary")
                .value_name("TEXT")
                .accepts_stdin()
                .help("The review summary; `-` reads stdin"),
        )
        .arg(
            Arg::new("summary_file")
                .long("summary-file")
                .value_name("FILE")
                .value_parser(clap::value_parser!(PathBuf))
                .conflicts_with("summary")
                .help("Read the summary from a file"),
        )
        .arg(
            Arg::new("keep_drafts")
                .long("keep-drafts")
                .action(ArgAction::SetTrue)
                .help("Do not delete the drafts after submitting"),
        )
        .arg(
            Arg::new("out")
                .long("out")
                .value_name("FILE")
                .value_parser(clap::value_parser!(PathBuf))
                .help("Local reviews: write the Markdown here instead of stdout"),
        )
}

pub fn run(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    let verdict =
        submit::parse_verdict(m.get_one::<String>("verdict").unwrap()).map_err(session_err)?;
    let summary = summary_text(m)?;
    let out = m.get_one::<PathBuf>("out");
    let keep = m.get_flag("keep_drafts");

    let src = opened::sources(ctx, None);
    let resolved = target::resolve(&src)?;
    let store = ctx.open_store()?;
    let remote = is_remote(ctx, &store, &resolved.target)?;
    drop(store);
    if remote {
        return run_remote(ctx, verdict, &summary, out.is_some(), keep);
    }

    let op = opened::open(ctx, None, &OpenOptions::default())?;
    let l = &op.local;
    let diff = DiffIndex::new(&l.repo, &l.base, &l.rev);
    let pre = submit::preflight_local(&op.store, l.id, Some(&diff)).map_err(session_err)?;
    // an invalid verdict is a usage error (exit 2) for a dry run too
    submit::check_verdict(verdict, &summary, pre.drafts.total).map_err(|e| {
        let ce = session_err(e);
        ce.hint("perusal-cli guide submit")
    })?;
    let vname = submit::verdict_name(verdict);
    let dry = ctx.g.dry_run;

    warnings(
        ctx,
        &pre,
        dry,
        "a host folds these into the summary; the local export keeps them in place",
    );

    let dest = match out {
        Some(p) => p.display().to_string(),
        None => "stdout".to_string(),
    };
    let base = json!({
        "kind": "local",
        "verdict": vname,
        "summary": summary,
        "preflight": preflight_json(&pre),
        "payload": {
            "verdict": vname,
            "has_summary": !summary.is_empty(),
            "comments": pre.drafts.total,
            "inline": pre.drafts.inline,
            "general": pre.drafts.general,
            "file": pre.drafts.on_file,
            "folded": pre.drafts.folded,
        },
    });
    let mut data = base.as_object().cloned().unwrap_or_default();

    if dry {
        data.insert("dry_run".into(), json!(true));
        data.insert("submitted".into(), json!(false));
        data.insert(
            "would".into(),
            json!({
                "write_export": dest,
                "delete_drafts": if keep { 0 } else { pre.drafts.total },
                "mark_review": "submitted",
            }),
        );
        let text = dry_run_text(ctx, &pre, vname, &dest, keep);
        ctx.out
            .hint(&format!("perusal-cli submit --verdict {vname}"));
        ctx.out.doc(Value::Object(data), text);
        return Ok(());
    }

    // local export: nothing leaves the machine, so no confirmation (the remote path asks here)
    let done = submit::submit_local(
        &op.store,
        l.id,
        Some(&diff),
        verdict,
        &summary,
        keep,
        &mut |md| match out {
            Some(p) => std::fs::write(p, md)
                .map_err(|e| SessionError::Internal(format!("cannot write {}: {e}", p.display()))),
            None => Ok(()),
        },
    )
    .map_err(|e| {
        let ce = session_err(e);
        if ce.code == Code::InvalidInput {
            ce.hint("perusal-cli guide submit")
        } else {
            ce
        }
    })?;

    data.insert("dry_run".into(), json!(false));
    data.insert("submitted".into(), json!(true));
    data.insert("state".into(), json!("submitted"));
    data.insert("drafts_deleted".into(), json!(done.deleted));
    data.insert("kept_drafts".into(), json!(keep));
    data.insert("out".into(), json!(out));
    if out.is_none() {
        data.insert("markdown".into(), json!(done.markdown));
    }
    let g = ctx.out.style().green("✓");
    let human = match out {
        // stdout is the export itself, like `comment export`; the news goes to stderr
        None => {
            ctx.out.progress(&format!(
                "submitted: {} draft{} exported, {}",
                done.counts.total,
                plural(done.counts.total),
                after(keep, done.deleted)
            ));
            done.markdown.clone()
        }
        Some(p) => format!(
            "{g} wrote the export of {} draft{} to {}; review marked submitted ({})\n",
            done.counts.total,
            plural(done.counts.total),
            p.display(),
            after(keep, done.deleted)
        ),
    };
    ctx.out.doc(Value::Object(data), human);
    Ok(())
}

/// The remote path: preflight, then (after `--dry-run` has stopped and the user said yes) the post.
fn run_remote(
    ctx: &mut Ctx,
    verdict: Verdict,
    summary: &str,
    has_out: bool,
    keep: bool,
) -> CliResult {
    if has_out {
        return Err(CliError::invalid_input(
            "--out is for local branch reviews; a pull or merge request is posted to its host",
        )
        .hint("perusal-cli comment export  writes the drafts as Markdown"));
    }
    ctx.require_network("submit")?;
    let op = opened::open(ctx, None, &OpenOptions::default())?;
    let mr = op.remote.as_ref().map(|r| r.mr.clone()).ok_or_else(|| {
        CliError::internal("a remote review was opened without its pull or merge request")
    })?;
    let l = &op.local;
    let code = (l.repo.as_path(), l.base.as_str(), l.rev.as_str());
    let fail = |e: SessionError| {
        let ce = session_err(e);
        match ce.code {
            Code::InvalidInput => ce.hint("perusal-cli guide submit"),
            Code::HostRefused if ce.message.contains("your own") => {
                ce.hint("use --verdict comment on your own pull request")
            }
            Code::Offline if ce.hint.is_none() => {
                ce.hint("check the request (perusal-cli thread list) before submitting again")
            }
            _ => ce,
        }
    };
    let vname = submit::verdict_name(verdict);
    // the verdict rules first: a usage error needs no network
    submit::check_host_verdict(mr.kind, verdict).map_err(fail)?;
    let drafts = op
        .store
        .drafts(l.id)
        .map_err(|e| CliError::internal(format!("database: {e}")))?;
    submit::check_verdict(verdict, summary, drafts.len()).map_err(fail)?;
    let rp = submit::preflight_remote(&op.store, l.id, &mr, code, verdict).map_err(fail)?;
    let pre = &rp.checks;
    let dry = ctx.g.dry_run;
    warnings(
        ctx,
        pre,
        dry,
        "they are folded into the summary (as are whole-file and stale ones)",
    );

    let url = perusal_session::canonical(&mr);
    let bang = if mr.kind == Kind::GitLab { "!" } else { "#" };
    let place = format!("{}/{} {bang}{}", mr.host, mr.project, mr.number);
    let d = pre.drafts;
    let mut preflight = preflight_json(pre);
    preflight["token"] = json!({"status": rp.token.status, "detail": rp.token.detail});
    preflight["own_pr"] = json!({"status": rp.own_pr.status, "detail": rp.own_pr.detail});
    let mut data = json!({
        "kind": "remote",
        "verdict": vname,
        "summary": summary,
        "to": url,
        "target": place,
        "as": rp.user,
        "preflight": preflight,
        "payload": {
            "verdict": vname,
            "has_summary": !summary.is_empty(),
            "comments": d.total,
            "inline": d.inline,
            "general": d.general,
            "file": d.on_file,
            "folded": d.folded,
        },
        "dry_run": dry,
        "submitted": false,
    });
    let what = format!(
        "--verdict {vname}: {} inline · {} on files · {} general · {} folded into the summary",
        d.inline, d.on_file, d.general, d.folded
    );
    if dry {
        data["would"] = json!({
            "post": if mr.kind == Kind::GitLab { "draft_notes_then_bulk_publish" } else { "one_review" },
            "delete_drafts": if keep { 0 } else { d.total },
            "mark_review": "submitted",
        });
        let ok = ctx.out.style().green("✓");
        let mut t = String::from("Preflight\n");
        t += &format!("  {ok} head_current  {}\n", pre.head_current.detail);
        t += &format!("  {ok} token         {}\n", rp.token.detail);
        t += &format!("  {ok} own_pr        {}\n", rp.own_pr.detail);
        t += &progress_line(ctx, pre);
        t += &format!(
            "\ndry run: would post to {place} as {}, {what}. Nothing was posted.\n",
            rp.user
        );
        ctx.out
            .hint(&format!("perusal-cli submit --verdict {vname}"));
        ctx.out.doc(data, t);
        return Ok(());
    }

    ctx.out.progress(&what);
    ctx.confirm(&format!("This posts to {place} as {}. Continue", rp.user))?;
    let done =
        submit::submit_remote(&op.store, l.id, &mr, code, verdict, summary, keep).map_err(fail)?;
    data["submitted"] = json!(true);
    data["state"] = json!("submitted");
    data["drafts_deleted"] = json!(done.deleted);
    data["kept_drafts"] = json!(keep);
    let human = format!(
        "{} posted the review to {place} as {} ({} comment{}); review marked submitted ({})\n",
        ctx.out.style().green("✓"),
        rp.user,
        done.counts.total,
        plural(done.counts.total),
        after(keep, done.deleted)
    );
    ctx.out.doc(data, human);
    Ok(())
}

fn warnings(ctx: &mut Ctx, pre: &Preflight, dry: bool, then: &str) {
    if pre.drafts.folded > 0 {
        ctx.out.warn(
            "outside_diff",
            &format!(
                "{} comment{} on lines outside the diff: {then}",
                pre.drafts.folded,
                if pre.drafts.folded == 1 {
                    " is"
                } else {
                    "s are"
                }
            ),
        );
    }
    // the human dry-run text already lists the progress line; do not say it twice on a terminal
    if let (Some(w), true) = (pre.progress_warning(), !dry || ctx.out.is_json()) {
        ctx.out.warn("progress", &format!("{w} (allowed)"));
    }
}

/// The drafts and progress lines of the human preflight.
fn progress_line(ctx: &Ctx, p: &Preflight) -> String {
    let s = ctx.out.style();
    let ok = s.green("✓");
    let d = &p.drafts;
    let mut t = format!(
        "  {ok} drafts        {} → {} inline · {} on files · {} general · {} folded into the summary\n",
        d.total, d.inline, d.on_file, d.general, d.folded
    );
    match p.progress_warning() {
        Some(w) => t += &format!("  {} progress      {w} (allowed)\n", s.yellow("!")),
        None => t += &format!("  {ok} progress      all {} files viewed\n", p.files),
    }
    t
}

fn plural(n: usize) -> &'static str {
    if n == 1 {
        ""
    } else {
        "s"
    }
}

fn after(keep: bool, deleted: usize) -> String {
    if keep {
        "drafts kept".into()
    } else {
        format!("{deleted} draft{} deleted", plural(deleted))
    }
}

fn preflight_json(p: &Preflight) -> Value {
    json!({
        "head_current": {"status": p.head_current.status, "detail": p.head_current.detail},
        "drafts": {
            "total": p.drafts.total, "inline": p.drafts.inline, "general": p.drafts.general,
            "file": p.drafts.on_file, "folded": p.drafts.folded, "ai": p.drafts.ai,
        },
        "progress": {
            "status": if p.progress_warning().is_some() { "warn" } else { "ok" },
            "viewed": p.viewed, "files": p.files,
        },
    })
}

/// The human `--dry-run` text, in the layout of the design (`✓` passed, `!` a warning that does not block).
fn dry_run_text(ctx: &Ctx, p: &Preflight, verdict: &str, dest: &str, keep: bool) -> String {
    let ok = ctx.out.style().green("✓");
    let d = &p.drafts;
    let mut t = String::from("Preflight\n");
    t += &format!("  {ok} head_current  n/a, {}\n", p.head_current.detail);
    t += &progress_line(ctx, p);
    t += &format!(
        "\ndry run: --verdict {verdict} would write the Markdown export to {dest}, {}, and mark the review submitted. Nothing was changed.\n",
        if keep {
            "keep the drafts".to_string()
        } else {
            format!("delete {} draft{}", d.total, plural(d.total))
        }
    );
    t
}

/// `--summary TEXT`, `--summary -` (stdin) or `--summary-file FILE`; empty when none was given.
fn summary_text(m: &ArgMatches) -> CliResult<String> {
    let text = match (
        m.get_one::<String>("summary"),
        m.get_one::<PathBuf>("summary_file"),
    ) {
        (Some(s), _) if s == "-" => {
            let mut buf = String::new();
            std::io::stdin()
                .read_to_string(&mut buf)
                .map_err(|e| CliError::invalid_input(format!("cannot read standard input: {e}")))?;
            buf
        }
        (Some(s), _) => s.clone(),
        (None, Some(p)) => crate::cmds::comment::read_file(p)?,
        (None, None) => String::new(),
    };
    Ok(text.trim().to_string())
}

fn is_remote(ctx: &Ctx, store: &Store, t: &Target) -> CliResult<bool> {
    Ok(match t {
        Target::Remote(_) => true,
        Target::Saved(_) | Target::Last => {
            local::is_remote_key(&opened::row_of(ctx, store, t)?.key)
        }
        Target::Local { .. } => false,
    })
}
