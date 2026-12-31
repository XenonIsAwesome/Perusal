//! `perusal-cli search QUERY`: find text in the changed lines of a review (or in whole files), as `path:line` rows.
use super::diff::scoped_files;
use crate::ctx::Ctx;
use crate::error::{CliError, CliResult, Code};
use crate::meta::CommandMetaExt;
use crate::opened::{open, session_err};
use crate::output::{Col, Format, Paint, Row, Style};
use crate::select;
use clap::{Arg, ArgAction, ArgMatches, Command};
use perusal_session::local::OpenOptions;
use perusal_session::reading::{self, Hit, ScopeKind, Side};
use perusal_session::select::Fallback;
use serde_json::{json, Value};

pub fn command() -> Command {
    select::args(
        Command::new("search")
            .about("Find text in the changed lines of the review: regex or literal, old or new side, with context")
            .guide("diff")
            .arg(Arg::new("query").value_name("QUERY").required(true).help("A regular expression (Rust syntax), or text with --fixed")),
    )
    .arg(Arg::new("fixed").long("fixed").short('F').action(ArgAction::SetTrue).help("QUERY is plain text, not a regular expression"))
    .arg(Arg::new("ignore_case").long("ignore-case").short('i').action(ArgAction::SetTrue).help("Ignore case"))
    .arg(
        Arg::new("side")
            .long("side")
            .value_name("SIDE")
            .value_parser(["old", "new", "both"])
            .default_value("new")
            .help("new: lines of the head; old: lines of the base; both: the head plus lines only the base has"),
    )
    .arg(
        Arg::new("whole_files")
            .long("whole-files")
            .action(ArgAction::SetTrue)
            .help("Search every line of the files, not only the changed ones"),
    )
    .arg(
        Arg::new("context")
            .long("context")
            .value_name("N")
            .value_parser(clap::value_parser!(usize))
            .default_value("0")
            .help("Lines of context around each match"),
    )
    .arg(Arg::new("fail_empty").long("fail-empty").action(ArgAction::SetTrue).help("Exit 9 when nothing matches"))
}

fn hit_row(h: &Hit) -> Row {
    let ctx = |v: &[(u32, String)]| -> Value {
        json!(v
            .iter()
            .map(|(n, t)| json!({"line": n, "text": t}))
            .collect::<Vec<_>>())
    };
    crate::row! {
        "where" => format!("{}:{}", h.path, h.line),
        "path" => h.path,
        "line" => h.line,
        "side" => h.side,
        "changed" => h.changed,
        "text" => h.text,
        "matches" => h.matches.iter().map(|m| [m.0, m.1]).collect::<Vec<_>>(),
        "before" => ctx(&h.before),
        "after" => ctx(&h.after),
    }
}

/// grep style: `path:line:  text` for a match, `path-line-  text` for context, `--` between groups that do not touch.
fn grep_text(hits: &[Hit], s: &Style) -> String {
    let mut out = String::new();
    let mut last: Option<(&str, &str, u32)> = None; // (path, side, last line printed)
    for h in hits {
        let first = h.before.first().map(|b| b.0).unwrap_or(h.line);
        if let Some((p, side, l)) = last {
            if p != h.path || side != h.side || first > l + 1 {
                out.push_str(&s.dim("--\n"));
            }
        }
        let start = match last {
            Some((p, side, l)) if p == h.path && side == h.side && first <= l + 1 => l + 1,
            _ => first,
        };
        for (n, t) in h.before.iter().filter(|b| b.0 >= start) {
            out.push_str(&s.dim(&format!("{}-{n}-  {t}\n", h.path)));
        }
        let mut text = String::new();
        let mut at = 0;
        for &(a, b) in &h.matches {
            text.push_str(&h.text[at..a]);
            text.push_str(&s.paint(Paint::Bold, &h.text[a..b]));
            at = b;
        }
        text.push_str(&h.text[at..]);
        let side = if h.side == "old" { " (old)" } else { "" };
        out.push_str(&format!("{}:{}{side}:  {text}\n", s.bold(&h.path), h.line));
        for (n, t) in &h.after {
            out.push_str(&s.dim(&format!("{}-{n}-  {t}\n", h.path)));
        }
        last = Some((
            &h.path,
            h.side,
            h.after.last().map(|a| a.0).unwrap_or(h.line),
        ));
    }
    out
}

pub fn run(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    let query = m.get_one::<String>("query").expect("required");
    let re = reading::matcher(query, m.get_flag("fixed"), m.get_flag("ignore_case"))
        .map_err(session_err)?;
    let side = Side::parse(m.get_one::<String>("side").expect("default")).expect("value parser");
    let whole = m.get_flag("whole_files");
    let context = *m.get_one::<usize>("context").expect("default");
    let sel = select::from_matches(m);
    let mut op = open(ctx, None, &OpenOptions::default())?;
    let (scope, files) = scoped_files(ctx, &mut op, &sel, Fallback::All)?;
    let l = &op.local;
    let mut hits: Vec<Hit> = vec![];
    for f in &files {
        // the changed text of the file is already in memory: a file it cannot match needs no git read
        if !whole && scope.kind == ScopeKind::Review {
            if let Some(c) = &f.content {
                if !re.is_match(c) {
                    continue;
                }
            }
        }
        if f.binary {
            continue;
        }
        let old_path = f.old_path.clone().unwrap_or_else(|| f.path.clone());
        let old = (f.status != perusal_diff::Status::Added)
            .then(|| perusal_gitops::show(&l.repo, &scope.base, &old_path))
            .flatten()
            .unwrap_or_default();
        let new = (f.status != perusal_diff::Status::Deleted)
            .then(|| perusal_gitops::show(&l.repo, &scope.head, &f.path))
            .flatten()
            .unwrap_or_default();
        hits.extend(reading::search_file(
            &f.path, &old, &new, &re, side, whole, context,
        ));
    }
    if hits.is_empty() && m.get_flag("fail_empty") {
        return Err(
            CliError::new(Code::Empty, format!("nothing matches '{query}'")).hint(
                "--whole-files also searches unchanged lines; --side both includes removed lines",
            ),
        );
    }
    let human_context = context > 0 && ctx.out.opts.format == Format::Human;
    if human_context {
        // grep-style blocks cannot be a table, so the paging options are applied here
        let o = &ctx.out.opts;
        if o.count {
            let n = format!("{}\n", hits.len());
            ctx.out.doc(Value::from(hits.len()), n);
            return Ok(());
        }
        let total = hits.len();
        let from = o.offset.min(total);
        let to = o.limit.map(|n| (from + n).min(total)).unwrap_or(total);
        let page = &hits[from..to];
        let mut text = grep_text(page, &ctx.out.style());
        if to < total {
            text.push_str(&ctx.out.style().dim(&format!(
                "{} of {total} shown (--offset {to} for the next page)\n",
                page.len()
            )));
        }
        ctx.out.doc(
            Value::Array(page.iter().map(|h| Value::Object(hit_row(h))).collect()),
            text,
        );
        return Ok(());
    }
    let rows: Vec<Row> = hits.iter().map(hit_row).collect();
    ctx.out.rows(
        vec![
            Col::new("where", "LOCATION"),
            Col::new("side", "SIDE"),
            Col::new("text", "TEXT"),
        ],
        rows,
    );
    Ok(())
}
