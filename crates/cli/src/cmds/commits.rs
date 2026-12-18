//! `perusal-cli commits list | files | scope`: the commit graph of a review and the commit scope.
//!
//! The scope is the commit range the Commits panel of the desktop app remembers with the review. It narrows files and diffs only when a
//! command is told to use it (`--saved`); nothing applies it behind your back.
use crate::ctx::Ctx;
use crate::error::{CliError, CliResult};
use crate::meta::CommandMetaExt;
use crate::opened::{open, session_err, Opened};
use crate::output::{Col, Paint, Row};
use clap::{Arg, ArgAction, ArgMatches, Command};
use perusal_session::local::OpenOptions;
use perusal_session::reading::{self, Scope};
use serde_json::{json, Value};

pub fn command() -> Command {
    Command::new("commits")
        .about("Commit graph of the request and commit scope")
        .guide("diff")
        .subcommand_required(true)
        .arg_required_else_help(true)
        .subcommand(
            Command::new("list")
                .about("The commits of the review, newest first, with target-branch context below them")
                .arg(
                    Arg::new("context")
                        .long("context")
                        .value_name("N")
                        .value_parser(clap::value_parser!(usize))
                        .default_value("3")
                        .help("Commits of the target branch to show below the review's"),
                ),
        )
        .subcommand(
            Command::new("files")
                .about("The files one commit, or a range of commits, changes")
                .arg(Arg::new("spec").value_name("SHA|OLD..NEW").required(true).help("A commit of the review, or OLD..NEW with both ends included")),
        )
        .subcommand(
            Command::new("scope")
                .about("Show, set or clear the saved commit scope (the commit range of the Commits panel)")
                .arg(Arg::new("spec").value_name("SHA|OLD..NEW").help("Set the scope to this commit or range; without it the scope is shown"))
                .arg(Arg::new("clear").long("clear").action(ArgAction::SetTrue).conflicts_with("spec").help("Remove the saved scope")),
        )
}

pub fn run(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    match m.subcommand() {
        Some(("list", s)) => list(ctx, s),
        Some(("files", s)) => files(ctx, s),
        Some(("scope", s)) => scope(ctx, s),
        _ => unreachable!("subcommand_required"),
    }
}

fn short(sha: &str) -> String {
    sha.chars().take(8).collect()
}

/// The saved `(newest, oldest)` pair, if any.
fn saved(op: &Opened) -> CliResult<Option<(String, String)>> {
    Ok(op
        .store
        .position(op.local.id)
        .map_err(|e| CliError::internal(format!("database: {e}")))?
        .and_then(|(_, range)| range))
}

fn review_head(op: &Opened) -> String {
    reading::resolve_commit(&op.local.repo, &op.local.rev).unwrap_or_else(|_| op.local.rev.clone())
}

fn list(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    let context = *m.get_one::<usize>("context").expect("default");
    let op = open(ctx, None, &OpenOptions::default())?;
    let l = &op.local;
    let head = review_head(&op);
    let graph =
        perusal_gitops::graph(&l.repo, &l.base, &head, context).map_err(CliError::internal)?;
    let in_scope: Vec<String> = match saved(&op)? {
        Some((newest, oldest)) => {
            let all = reading::review_commits(&l.repo, &l.base, &head).map_err(session_err)?;
            let (a, b) = (
                all.iter().position(|c| *c == oldest),
                all.iter().position(|c| *c == newest),
            );
            match (a, b) {
                (Some(a), Some(b)) if a <= b => all[a..=b].to_vec(),
                _ => vec![],
            }
        }
        None => vec![],
    };
    let rows: Vec<Row> = graph
        .iter()
        .map(|g| {
            crate::row! {
                "graph" => if g.in_mr { "*" } else { "o" },
                "sha" => short(&g.sha),
                "subject" => g.subject,
                "author" => g.author,
                "full_sha" => g.sha,
                "parents" => g.parents,
                "email" => g.email,
                "in_review" => g.in_mr,
                "lane" => g.lane,
                "scoped" => in_scope.contains(&g.sha),
            }
        })
        .collect();
    if !in_scope.is_empty() {
        ctx.out.hint("perusal-cli diff --saved");
    }
    ctx.out.rows(
        vec![
            Col::new("graph", ""),
            Col::new("sha", "COMMIT").paint(|_| Paint::Yellow),
            Col::new("subject", "SUBJECT"),
            Col::new("author", "AUTHOR"),
        ],
        rows,
    );
    Ok(())
}

fn files(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    let spec = m.get_one::<String>("spec").expect("required");
    let op = open(ctx, None, &OpenOptions::default())?;
    let l = &op.local;
    let head = review_head(&op);
    let scope = scope_for(&op, &head, spec)?;
    let files = reading::scope_files(&l.repo, &scope).map_err(session_err)?;
    let rows: Vec<Row> = files
        .iter()
        .map(|f| {
            crate::row! {
                "status" => f.status.as_str(),
                "path" => f.path,
                "additions" => f.additions,
                "deletions" => f.deletions,
                "old_path" => f.old_path,
                "binary" => f.binary,
            }
        })
        .collect();
    ctx.out.hint(&format!(
        "perusal-cli diff --{} '{spec}'",
        if spec.contains("..") {
            "range"
        } else {
            "commit"
        }
    ));
    ctx.out.rows(
        vec![
            Col::new("status", "STATUS"),
            Col::new("path", "PATH"),
            Col::new("additions", "+ADD").right(),
            Col::new("deletions", "-DEL").right(),
        ],
        rows,
    );
    Ok(())
}

/// The scope of `SHA` or `OLD..NEW`, both of the review.
fn scope_for(op: &Opened, head: &str, spec: &str) -> CliResult<Scope> {
    let l = &op.local;
    let (commit, range) = if spec.contains("..") {
        (None, Some(spec))
    } else {
        (Some(spec), None)
    };
    reading::resolve_scope(&l.repo, &l.base, head, commit, range, None).map_err(session_err)
}

fn scope(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    let op = open(ctx, None, &OpenOptions::default())?;
    let head = review_head(&op);
    let id = op.local.id;
    let current_file = op
        .store
        .position(id)
        .map_err(|e| CliError::internal(format!("database: {e}")))?
        .and_then(|(f, _)| f);
    let target = match (m.get_one::<String>("spec"), m.get_flag("clear")) {
        (Some(spec), _) => Some(Some(scope_for(&op, &head, spec)?)),
        (None, true) => Some(None),
        (None, false) => None,
    };
    if let Some(new) = target {
        let pair = new.as_ref().and_then(|s| s.commits.clone());
        let (what, verb) = match &pair {
            Some((n, o)) if n == o => (format!("commit {}", short(n)), "set the commit scope to"),
            Some((n, o)) => (
                format!("commits {}..{}", short(o), short(n)),
                "set the commit scope to",
            ),
            None => (
                "the whole review".to_string(),
                "clear the commit scope: back to",
            ),
        };
        if ctx.g.dry_run {
            ctx.out.doc(json!({"dry_run": true, "scope": pair.as_ref().map(|p| json!({"newest": p.0, "oldest": p.1}))}), format!("would {verb} {what} (dry run: nothing saved)"));
            return Ok(());
        }
        op.store
            .set_position(
                id,
                current_file.as_deref(),
                pair.as_ref().map(|p| (p.0.as_str(), p.1.as_str())),
            )
            .map_err(|e| CliError::internal(format!("database: {e}")))?;
        ctx.out.hint("perusal-cli diff --saved");
    }
    show(ctx, &op, &head)
}

fn show(ctx: &mut Ctx, op: &Opened, head: &str) -> CliResult {
    let l = &op.local;
    let Some((newest, oldest)) = saved(op)? else {
        ctx.out.doc(
            json!({"scope": Value::Null}),
            "no commit scope: files and diffs cover the whole review",
        );
        return Ok(());
    };
    let all = reading::review_commits(&l.repo, &l.base, head).map_err(session_err)?;
    let at = |s: &str| all.iter().position(|c| c == s);
    let (Some(a), Some(b)) = (at(&oldest), at(&newest)) else {
        ctx.out.warn(
            "scope_gone",
            "the saved commit scope names commits that are no longer in the review; it is ignored",
        );
        ctx.out.doc(
            json!({"scope": Value::Null, "stale": {"newest": newest, "oldest": oldest}}),
            "no usable commit scope",
        );
        return Ok(());
    };
    let commits: Vec<String> = all[a..=b.max(a)].to_vec();
    let spec = if oldest == newest {
        newest.clone()
    } else {
        format!("{oldest}..{newest}")
    };
    let scope = scope_for(op, head, &spec)?;
    let files = reading::scope_files(&l.repo, &scope).map_err(session_err)?;
    let what = if oldest == newest {
        format!("commit {}", short(&newest))
    } else {
        format!(
            "commits {}..{} ({})",
            short(&oldest),
            short(&newest),
            commits.len()
        )
    };
    ctx.out.doc(
        json!({"scope": {"kind": scope.kind.as_str(), "newest": newest, "oldest": oldest, "commits": commits, "files": files.len()}}),
        format!("{what}: {} files\n", files.len()),
    );
    Ok(())
}
