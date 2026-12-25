//! `perusal-cli files [PATH...]` and `files summary`: list, filter, sort and summarise the changed files of a review.
//!
//! The selecting options are the shared group in `crate::select`. Until the first CLI's form is retired, `files <REPO> <BRANCH>` keeps
//! working (see [`legacy_form`]).
use crate::ctx::Ctx;
use crate::error::{CliError, CliResult, Code};
use crate::meta::CommandMetaExt;
use crate::opened::{self, open, thousands};
use crate::output::{render_table, Col, Paint, Row};
use crate::{legacy, select};
use clap::{Arg, ArgAction, ArgMatches, Command};
use perusal_session::local::OpenOptions;
use perusal_session::select::Fallback;
use perusal_session::summary::{self, By};
use serde_json::{json, Value};

pub fn command() -> Command {
    select::args(
        Command::new("files")
            .about("List changed files with stats: filter, sort, group, scope to a commit")
            .guide("files")
            .args_conflicts_with_subcommands(true),
    )
    .arg(Arg::new("group").long("group").action(ArgAction::SetTrue).help("Show each file's batch number using the grouping rules"))
    .arg(Arg::new("tree").long("tree").action(ArgAction::SetTrue).help("Directory tree instead of a flat list"))
    .arg(Arg::new("fail_empty").long("fail-empty").action(ArgAction::SetTrue).help("Exit 9 when nothing matches"))
    .arg(Arg::new("base").long("base").value_name("REF").hide(true).help("Legacy form only: base ref"))
    .subcommand(
        Command::new("summary")
            .about("Aggregate before you read: totals, progress, noisy counts, biggest directories, extensions or languages")
            .guide("files")
            .arg(Arg::new("by").long("by").value_name("KEY").value_parser(["dir", "ext", "language", "status"]).default_value("dir").help("Grouping key"))
            .arg(Arg::new("depth").long("depth").value_name("N").value_parser(clap::value_parser!(usize)).default_value("2").help("Directory depth for --by dir"))
            .arg(Arg::new("top").long("top").value_name("N").value_parser(clap::value_parser!(usize)).default_value("10").help("Rows to show"))
            .arg(Arg::new("filter").long("filter").value_name("EXPR").help("Summarise only matching files")),
    )
}

pub fn run(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    if let Some(("summary", s)) = m.subcommand() {
        return summary_cmd(ctx, s);
    }
    let paths: Vec<&String> = m
        .get_many::<String>("paths")
        .map(|p| p.collect())
        .unwrap_or_default();
    if let [repo, branch] = paths[..] {
        if legacy_form(repo) {
            return legacy::files(
                ctx,
                repo,
                branch,
                m.get_one::<String>("base").map(String::as_str),
                m.get_one::<String>("filter")
                    .map(String::as_str)
                    .unwrap_or(""),
                m.get_one::<String>("sort")
                    .map(String::as_str)
                    .unwrap_or(""),
                m.get_flag("group"),
            );
        }
    }
    list(ctx, m)
}

/// The first CLI's `files <REPO> <BRANCH>`: two words, the first an absolute path or a folder that is a git repository. (The new form's
/// PATHs are relative to the repository, so an absolute path or a repository folder cannot be one of them.)
fn legacy_form(first: &str) -> bool {
    let p = std::path::Path::new(first);
    p.is_absolute() || p.join(".git").exists()
}

fn list(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    let mut sel = select::from_matches(m);
    let group = m.get_flag("group");
    if group {
        sel.group = Some(true);
    }
    let mut op = open(ctx, None, &OpenOptions::default())?;
    let picked = op.select(ctx, &sel, Fallback::All)?;
    if picked.idx.is_empty() && m.get_flag("fail_empty") {
        return Err(CliError::new(
            Code::Empty,
            format!("no file matches ({})", picked.described),
        )
        .hint("perusal-cli files summary shows what the review contains"));
    }
    if m.get_flag("tree") {
        return tree(ctx, &op, &picked.idx);
    }
    let mut batch_of = vec![0usize; op.local.vm.files.len()];
    for (n, b) in picked.batches.iter().enumerate() {
        for &i in b {
            batch_of[i] = n + 1;
        }
    }
    // `batch` is a field of every row (the batch of the selection the file is in); the table shows it with --group
    let rows: Vec<Row> = picked
        .idx
        .iter()
        .map(|&i| {
            let mut r = opened::file_row(&op.local.vm.files[i]);
            r.insert("batch".into(), json!(batch_of[i]));
            r
        })
        .collect();
    let mut cols = vec![];
    if group {
        cols.push(Col::new("batch", "BATCH").right());
    }
    cols.extend([
        Col::new("status", "STATUS").paint(status_paint),
        Col::new("path", "PATH"),
        Col::new("additions", "+ADD").right(),
        Col::new("deletions", "-DEL").right(),
        Col::new("flags", "FLAGS"),
    ]);
    ctx.out.rows(cols, rows);
    Ok(())
}

fn status_paint(s: &str) -> Paint {
    match s {
        "added" => Paint::Green,
        "deleted" => Paint::Red,
        "renamed" => Paint::Blue,
        _ => Paint::Plain,
    }
}

/// `--tree`: folders first, single-child chains compressed, per-folder totals (the Files panel of the app).
fn tree(ctx: &mut Ctx, op: &opened::Opened, idx: &[usize]) -> CliResult {
    use perusal_app::tree::{build_rows, TreeRow};
    let files = &op.local.vm.files;
    let mut rows: Vec<Value> = vec![];
    let mut text = String::new();
    let s = ctx.out.style();
    for r in build_rows(files, idx, &Default::default()) {
        match r {
            TreeRow::Dir {
                path,
                name,
                depth,
                total,
                viewed,
                additions,
                deletions,
                ..
            } => {
                text.push_str(&format!(
                    "{}{}  {}\n",
                    "  ".repeat(depth),
                    s.bold(&format!("{name}/")),
                    s.dim(&format!(
                        "{total} files, {viewed} viewed, +{additions} -{deletions}"
                    ))
                ));
                rows.push(json!({"kind": "dir", "path": path, "name": name, "depth": depth, "files": total, "viewed": viewed, "additions": additions, "deletions": deletions}));
            }
            TreeRow::File { fi, depth } => {
                let f = &files[fi];
                text.push_str(&format!(
                    "{}{}  {} {}{}\n",
                    "  ".repeat(depth),
                    f.name(),
                    s.green(&format!("+{}", f.additions)),
                    s.red(&format!("-{}", f.deletions)),
                    if f.viewed { "  viewed" } else { "" }
                ));
                rows.push(json!({"kind": "file", "path": f.path, "name": f.name(), "depth": depth, "status": f.status.as_str(), "additions": f.additions, "deletions": f.deletions, "viewed": f.viewed}));
            }
        }
    }
    ctx.out.doc(Value::Array(rows), text);
    Ok(())
}

fn summary_cmd(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    let by = By::parse(m.get_one::<String>("by").expect("default")).expect("value parser");
    let depth = *m.get_one::<usize>("depth").expect("default");
    let top = *m.get_one::<usize>("top").expect("default");
    let sel = perusal_session::select::Selection {
        filter: m.get_one::<String>("filter").cloned(),
        ..Default::default()
    };
    let mut op = open(ctx, None, &OpenOptions::default())?;
    let picked = op.select(ctx, &sel, Fallback::All)?;
    let files = &op.local.vm.files;
    let t = summary::totals(files, &picked.idx);
    let all = summary::groups(files, &picked.idx, by, depth);
    let shown: Vec<_> = all.iter().take(top).collect();
    let (viewed_all, total_all) = op.progress(false);
    let what = match by {
        By::Dir => "directories",
        By::Ext => "extensions",
        By::Language => "languages",
        By::Status => "statuses",
    };
    let header = match by {
        By::Dir => "DIR",
        By::Ext => "EXT",
        By::Language => "LANGUAGE",
        By::Status => "STATUS",
    };
    let st = ctx.out.style();
    let mut text = String::new();
    if !picked.filter.trim().is_empty() {
        text.push_str(&format!("filter    {}\n", picked.filter.trim()));
    }
    text.push_str(&format!(
        "files     {}   {} {}    noisy {} · generated {} · binary {} · whitespace-only {}\n",
        thousands(t.files as u64),
        st.green(&format!("+{}", thousands(t.additions))),
        st.red(&format!("-{}", thousands(t.deletions))),
        t.noisy,
        t.generated,
        t.binary,
        t.whitespace_only
    ));
    text.push_str(&format!(
        "progress  {}\n\n",
        opened::progress_text(viewed_all, total_all)
    ));
    let rows: Vec<Row> = shown
        .iter()
        .map(|g| crate::row! {
            "key" => g.key, "files" => g.files, "additions" => g.additions, "deletions" => g.deletions,
            "viewed" => format!("{} / {}", g.viewed, g.files),
        })
        .collect();
    let cols = [
        Col::new("key", header),
        Col::new("files", "FILES").right(),
        Col::new("additions", "ADDED").right(),
        Col::new("deletions", "DELETED").right(),
        Col::new("viewed", "VIEWED").right(),
    ];
    text.push_str(&render_table(&cols, &rows, st));
    if all.len() > shown.len() {
        text.push_str(&st.dim(&format!(
            "… {} more {what} (--top {})\n",
            all.len() - shown.len(),
            all.len()
        )));
    }
    let data = json!({
        "by": by.as_str(),
        "depth": (by == By::Dir).then_some(depth),
        "filter": picked.filter,
        "totals": {
            "files": t.files, "additions": t.additions, "deletions": t.deletions, "viewed": t.viewed,
            "noisy": t.noisy, "generated": t.generated, "binary": t.binary, "whitespace_only": t.whitespace_only,
        },
        "progress": {"viewed": viewed_all, "total": total_all},
        "groups": shown.iter().map(|g| json!({"key": g.key, "files": g.files, "additions": g.additions, "deletions": g.deletions, "viewed": g.viewed, "noisy": g.noisy})).collect::<Vec<_>>(),
        "groups_total": all.len(),
        "groups_more": all.len() - shown.len(),
    });
    ctx.out
        .hint("perusal-cli files --filter '<expr>' --sort 'changed desc'");
    ctx.out.doc(data, text);
    Ok(())
}
