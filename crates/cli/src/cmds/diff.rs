//! `perusal-cli diff [PATH...]`: the diff of files of a review, as unified or split text or as JSON rows.
//!
//! The rows, hunks, word changes, the whitespace-ignoring diff, the "can a comment go here" rule and the commit scope are
//! `perusal_session::reading` (on `perusal_diff`); this module parses the options and prints. The files are chosen with the shared
//! selecting options (`crate::select`); with none named, `diff` shows the current batch, like `batch show`.
use crate::ctx::Ctx;
use crate::error::{CliError, CliResult};
use crate::meta::CommandMetaExt;
use crate::opened::{open, Opened};
use crate::output::{Format, Paint, Style};
use crate::select;
use clap::{Arg, ArgAction, ArgMatches, Command};
use perusal_diff::{FileStat, Status};
use perusal_session::local::OpenOptions;
use perusal_session::reading::{
    self, CommentInfo, DiffOptions, DiffRow, DraftNote, FileDiff, RowKind, Scope, ScopeKind,
};
use perusal_session::select::Fallback;
use serde_json::{json, Value};

const DEFAULT_MAX_LINES: &str = "2000";

pub fn command() -> Command {
    select::args(
        Command::new("diff")
            .about("Show the diff of files: unified or split, with context, word changes, drafts and a commit scope")
            .guide("diff"),
    )
    .arg(
        Arg::new("format")
            .long("format")
            .value_name("FORMAT")
            .value_parser(["unified", "split", "json"])
            .default_value("unified")
            .help("unified or split text; json is the same as --json"),
    )
    .arg(
        Arg::new("context")
            .long("context")
            .short('U')
            .value_name("N")
            .value_parser(clap::value_parser!(usize))
            .default_value("3")
            .help("Lines of context around changes"),
    )
    .arg(
        Arg::new("full")
            .long("full")
            .action(ArgAction::SetTrue)
            .conflicts_with("context")
            .help("Show each whole file, changed lines marked"),
    )
    .arg(
        Arg::new("ignore_ws")
            .long("ignore-ws")
            .short('w')
            .action(ArgAction::SetTrue)
            .help("Treat lines that differ only in whitespace as unchanged"),
    )
    .arg(
        Arg::new("words")
            .long("words")
            .action(ArgAction::SetTrue)
            .help("Mark the words that changed within a line ({+added+} and [-removed-]; byte ranges in JSON)"),
    )
    .arg(
        Arg::new("with_comments")
            .long("with-comments")
            .action(ArgAction::SetTrue)
            .help("Put your drafts under the lines they are about"),
    )
    .arg(
        Arg::new("max_lines")
            .long("max-lines")
            .value_name("N")
            .value_parser(clap::value_parser!(usize))
            .default_value(DEFAULT_MAX_LINES)
            .help("Stop after N rows over all files and say how many were left out; 0 for no limit"),
    )
    .arg(
        Arg::new("width")
            .long("width")
            .value_name("COLUMNS")
            .value_parser(clap::value_parser!(usize))
            .default_value("120")
            .help("Total width of --format split"),
    )
}

/// The files to read for a selection, in the selection's order, and the scope their lines come from.
/// A commit, a range or (with `--saved`) the saved commit range scopes the lines to those commits, as the Commits panel does.
pub fn scoped_files(
    ctx: &mut Ctx,
    op: &mut Opened,
    sel: &perusal_session::select::Selection,
    default: Fallback,
) -> CliResult<(Scope, Vec<FileStat>)> {
    let picked = op.select(ctx, sel, default)?;
    let l = &op.local;
    let saved = if sel.saved {
        op.store
            .position(l.id)
            .ok()
            .flatten()
            .and_then(|(_, range)| range)
    } else {
        None
    };
    let scope = reading::resolve_scope(
        &l.repo,
        &l.base,
        &l.rev,
        sel.commit.as_deref(),
        sel.range.as_deref(),
        saved,
    )
    .map_err(crate::opened::session_err)?;
    let files = if scope.kind == ScopeKind::Review {
        picked.idx.iter().map(|&i| l.vm.files[i].clone()).collect()
    } else {
        let mut index =
            reading::scope_files(&l.repo, &scope).map_err(crate::opened::session_err)?;
        picked
            .idx
            .iter()
            .filter_map(|&i| {
                let at = index.iter().position(|f| f.path == l.vm.files[i].path)?;
                Some(index.swap_remove(at))
            })
            .collect()
    };
    Ok((scope, files))
}

pub fn run(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    let format = m.get_one::<String>("format").expect("default").as_str();
    if format == "json" {
        ctx.out.opts.format = Format::Json;
    }
    let sel = select::from_matches(m);
    let with_comments = m.get_flag("with_comments");
    let mut op = open(ctx, None, &OpenOptions::default())?;
    let (scope, files) = scoped_files(ctx, &mut op, &sel, Fallback::CurrentBatch)?;
    if with_comments && scope.kind != ScopeKind::Review {
        return Err(CliError::invalid_input(
            "--with-comments needs the diff of the whole review: drafts are anchored to lines of the head, and a commit's lines are its own",
        )
        .hint("drop --commit, --range and --saved, or read the drafts with: perusal-cli comment list"));
    }
    let opts = DiffOptions {
        context: if m.get_flag("full") {
            None
        } else {
            Some(*m.get_one::<usize>("context").expect("default"))
        },
        ignore_whitespace: m.get_flag("ignore_ws"),
        words: m.get_flag("words"),
        anchors: scope.kind == ScopeKind::Review,
    };
    let max = *m.get_one::<usize>("max_lines").expect("default");
    let l = &op.local;
    let mut diffs: Vec<FileDiff> = files
        .iter()
        .map(|f| reading::file_diff(&l.repo, &scope.base, &scope.head, f, &opts))
        .collect();
    if with_comments {
        let notes: Vec<DraftNote> = op
            .store
            .drafts(l.id)
            .map_err(|e| CliError::internal(format!("database: {e}")))?
            .into_iter()
            .map(|d| DraftNote {
                id: d.id,
                file: d.file,
                lines: d.start_line.zip(d.end_line),
                body: d.body,
                ai: d.ai,
                old_side: d.old_side,
                stale: d.stale,
            })
            .collect();
        for d in &mut diffs {
            reading::interleave_drafts(d, &notes);
        }
    }
    let omitted = reading::truncate(&mut diffs, max);
    if omitted > 0 {
        if let Some(first) = diffs.iter().find(|d| d.truncated) {
            ctx.out.warn(
                "truncated",
                &format!("{omitted} rows were left out (--max-lines {max})"),
            );
            ctx.out
                .hint(&format!("perusal-cli diff '{}' --max-lines 0", first.path));
        }
    }
    let width = *m.get_one::<usize>("width").expect("default");
    let data = json!({
        "scope": scope_json(&scope),
        "context": opts.context,
        "ignore_whitespace": opts.ignore_whitespace,
        "files": diffs.iter().map(|d| file_json(d, &op, true)).collect::<Vec<_>>(),
        "files_total": diffs.len(),
        "truncated": omitted > 0,
        "omitted_rows": omitted,
    });
    let text = if ctx.out.is_json() {
        String::new()
    } else {
        render(
            &diffs,
            &scope,
            &ctx.out.style(),
            format == "split",
            width,
            opts.words,
        )
    };
    ctx.out.doc(data, text);
    Ok(())
}

pub fn scope_json(s: &Scope) -> Value {
    json!({
        "kind": s.kind.as_str(),
        "base": s.base,
        "head": s.head,
        "newest": s.commits.as_ref().map(|c| &c.0),
        "oldest": s.commits.as_ref().map(|c| &c.1),
    })
}

fn row_json(r: &DiffRow) -> Value {
    let mut v = json!({
        "kind": r.kind.as_str(),
        "old_no": r.old_no,
        "new_no": r.new_no,
        "text": r.text,
        "commentable": r.commentable,
    });
    let o = v.as_object_mut().expect("object");
    if !r.words.is_empty() {
        o.insert(
            "words".into(),
            json!(r.words.iter().map(|w| [w.0, w.1]).collect::<Vec<_>>()),
        );
    }
    if let Some(h) = &r.hunk {
        o.insert(
            "hunk".into(),
            json!({"old_start": h.old_start, "old_len": h.old_len, "new_start": h.new_start, "new_len": h.new_len}),
        );
    }
    if let Some(c) = &r.comment {
        o.insert(
            "comment".into(),
            json!({
                "id": c.id,
                "source": "draft",
                "ai": c.ai,
                "stale": c.stale,
                "side": if c.old_side { "old" } else { "new" },
                "start_line": c.lines.map(|l| l.0),
                "end_line": c.lines.map(|l| l.1),
                "placed": c.placed,
                "body": c.body,
            }),
        );
    }
    if let Some(n) = r.omitted {
        o.insert("omitted".into(), json!(n));
    }
    v
}

fn file_json(d: &FileDiff, op: &Opened, rows: bool) -> Value {
    let viewed = op
        .local
        .vm
        .files
        .iter()
        .find(|f| f.path == d.path)
        .map(|f| f.viewed);
    let mut v = json!({
        "path": d.path,
        "old_path": d.old_path,
        "status": d.status.as_str(),
        "additions": d.additions,
        "deletions": d.deletions,
        "hunks": d.hunks,
        "binary": d.binary,
        "image": d.image.as_ref().map(|i| json!({"format": i.format, "old": i.old.map(|s| [s.0, s.1]), "new": i.new.map(|s| [s.0, s.1])})),
        "viewed": viewed,
        "truncated": d.truncated,
    });
    if rows {
        v["rows"] = Value::Array(d.rows.iter().map(row_json).collect());
    }
    v
}

// ---- human text ----

fn status_word(d: &FileDiff) -> String {
    match (&d.status, &d.old_path) {
        (Status::Renamed, Some(old)) => format!("renamed from {old}"),
        (s, _) => s.as_str().to_string(),
    }
}

fn header(d: &FileDiff, s: &Style) -> String {
    let counts = if d.binary {
        String::new()
    } else {
        format!(
            "  {} {}",
            s.green(&format!("+{}", d.additions)),
            s.red(&format!("-{}", d.deletions))
        )
    };
    format!(
        "{} {}  {}{}",
        s.dim("=="),
        s.bold(&d.path),
        s.dim(&status_word(d)),
        counts
    )
}

/// `text` with the byte `ranges` wrapped in `open` and `close`.
fn mark_words(text: &str, ranges: &[(usize, usize)], open: &str, close: &str) -> String {
    let mut out = String::new();
    let mut at = 0;
    for &(a, b) in ranges {
        if a < at || b > text.len() || !text.is_char_boundary(a) || !text.is_char_boundary(b) {
            continue;
        }
        out.push_str(&text[at..a]);
        out.push_str(open);
        out.push_str(&text[a..b]);
        out.push_str(close);
        at = b;
    }
    out.push_str(&text[at..]);
    out
}

fn line_text(r: &DiffRow, words: bool) -> String {
    if !words || r.words.is_empty() {
        return r.text.clone();
    }
    match r.kind {
        RowKind::Added => mark_words(&r.text, &r.words, "{+", "+}"),
        RowKind::Removed => mark_words(&r.text, &r.words, "[-", "-]"),
        _ => r.text.clone(),
    }
}

fn comment_lines(c: &CommentInfo, pad: usize, s: &Style) -> String {
    let mut tags = vec![];
    if c.ai {
        tags.push("ai".to_string());
    }
    if c.stale {
        tags.push("stale".into());
    }
    if !c.placed {
        tags.push("not on a row of this diff".into());
    }
    if let Some((a, b)) = c.lines {
        let side = if c.old_side { " old side" } else { "" };
        tags.push(if a == b {
            format!("line {a}{side}")
        } else {
            format!("lines {a}-{b}{side}")
        });
    }
    let mut out = String::new();
    let head = format!(
        "{}>> draft #{} ({})",
        " ".repeat(pad),
        c.id,
        tags.join(", ")
    );
    out.push_str(&s.yellow(&head));
    out.push('\n');
    for l in c.body.lines() {
        out.push_str(&s.yellow(&format!("{}>> {l}", " ".repeat(pad))));
        out.push('\n');
    }
    out
}

fn gutter(d: &FileDiff) -> usize {
    let top = d
        .rows
        .iter()
        .flat_map(|r| [r.old_no, r.new_no])
        .flatten()
        .max()
        .unwrap_or(1);
    perusal_diff::digits(top)
}

pub(crate) fn render(
    files: &[FileDiff],
    scope: &Scope,
    s: &Style,
    split: bool,
    width: usize,
    words: bool,
) -> String {
    let mut out = String::new();
    if files.is_empty() {
        return "no files selected\n".to_string();
    }
    if scope.kind != ScopeKind::Review {
        let short = |x: &str| x.chars().take(8).collect::<String>();
        let (n, o) = scope.commits.clone().unwrap_or_default();
        out.push_str(&s.dim(&if n == o {
            format!("commit {}\n", short(&n))
        } else {
            format!("commits {}..{}\n", short(&o), short(&n))
        }));
    }
    for (i, d) in files.iter().enumerate() {
        if i > 0 {
            out.push('\n');
        }
        out.push_str(&header(d, s));
        out.push('\n');
        if split {
            out.push_str(&render_split(d, s, width, words));
        } else {
            out.push_str(&render_unified(d, s, words));
        }
    }
    out
}

fn note_line(r: &DiffRow, s: &Style) -> String {
    match r.kind {
        RowKind::Truncated => s.yellow(&format!("  {}", r.text)),
        _ => s.dim(&format!("  {}", r.text)),
    }
}

fn render_unified(d: &FileDiff, s: &Style, words: bool) -> String {
    let w = gutter(d);
    let num = |n: Option<u32>| match n {
        Some(n) => format!("{n:>w$}"),
        None => " ".repeat(w),
    };
    let mut out = String::new();
    for r in &d.rows {
        match r.kind {
            RowKind::Hunk => out.push_str(&s.paint(Paint::Blue, &r.text)),
            RowKind::Context => out.push_str(&format!(
                "{} {}   {}",
                s.dim(&num(r.old_no)),
                s.dim(&num(r.new_no)),
                line_text(r, words)
            )),
            RowKind::Added => out.push_str(&s.green(&format!(
                "{} {} + {}",
                num(None),
                num(r.new_no),
                line_text(r, words)
            ))),
            RowKind::Removed => out.push_str(&s.red(&format!(
                "{} {} - {}",
                num(r.old_no),
                num(None),
                line_text(r, words)
            ))),
            RowKind::Comment => {
                if let Some(c) = &r.comment {
                    out.push_str(comment_lines(c, 2 * w + 2, s).trim_end_matches('\n'));
                }
            }
            RowKind::Placeholder | RowKind::Note | RowKind::Truncated => {
                out.push_str(&note_line(r, s))
            }
        }
        out.push('\n');
    }
    out
}

/// The two halves of a split row, without trailing blanks.
fn pair_line(left: &str, right: &str) -> String {
    format!("{left} | {right}").trim_end().to_string() + "\n"
}

/// Cuts or pads `t` to exactly `n` characters (tabs become four spaces; a cut line ends in `~`).
fn fit(t: &str, n: usize) -> String {
    let t = t.replace('\t', "    ");
    let len = t.chars().count();
    if len <= n {
        format!("{t}{}", " ".repeat(n - len))
    } else {
        let mut c: String = t.chars().take(n.saturating_sub(1)).collect();
        c.push('~');
        c
    }
}

fn render_split(d: &FileDiff, s: &Style, width: usize, words: bool) -> String {
    let w = gutter(d);
    let tw = (width.saturating_sub(3) / 2).saturating_sub(w + 1).max(8);
    let side = |r: Option<&DiffRow>, old: bool| -> String {
        match r {
            None => " ".repeat(w + 1 + tw),
            Some(r) => {
                let n = if old { r.old_no } else { r.new_no };
                let num = n
                    .map(|n| format!("{n:>w$}"))
                    .unwrap_or_else(|| " ".repeat(w));
                let cell = format!("{} {}", s.dim(&num), fit(&line_text(r, words), tw));
                match r.kind {
                    RowKind::Added => s.green(&cell),
                    RowKind::Removed => s.red(&cell),
                    _ => cell,
                }
            }
        }
    };
    let mut out = String::new();
    let mut i = 0;
    while i < d.rows.len() {
        let r = &d.rows[i];
        match r.kind {
            RowKind::Context => {
                out.push_str(&pair_line(&side(Some(r), true), &side(Some(r), false)));
                i += 1;
            }
            RowKind::Removed | RowKind::Added => {
                let (mut rem, mut add, mut later) = (vec![], vec![], vec![]);
                while i < d.rows.len() {
                    match d.rows[i].kind {
                        RowKind::Removed if add.is_empty() => rem.push(&d.rows[i]),
                        RowKind::Added => add.push(&d.rows[i]),
                        RowKind::Comment => later.push(&d.rows[i]),
                        _ => break,
                    }
                    i += 1;
                }
                for k in 0..rem.len().max(add.len()) {
                    out.push_str(&pair_line(
                        &side(rem.get(k).copied(), true),
                        &side(add.get(k).copied(), false),
                    ));
                }
                for c in later.iter().filter_map(|r| r.comment.as_ref()) {
                    out.push_str(&comment_lines(c, 2, s));
                }
            }
            RowKind::Hunk => {
                out.push_str(&s.paint(Paint::Blue, &r.text));
                out.push('\n');
                i += 1;
            }
            RowKind::Comment => {
                if let Some(c) = &r.comment {
                    out.push_str(&comment_lines(c, 2, s));
                }
                i += 1;
            }
            RowKind::Placeholder | RowKind::Note | RowKind::Truncated => {
                out.push_str(&note_line(r, s));
                out.push('\n');
                i += 1;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_are_wrapped_at_their_byte_ranges() {
        assert_eq!(
            mark_words("let x = 1;", &[(8, 9)], "{+", "+}"),
            "let x = {+1+};"
        );
        assert_eq!(mark_words("é1", &[(0, 1)], "<", ">"), "é1"); // not a char boundary: ignored
        assert_eq!(mark_words("ab", &[], "<", ">"), "ab");
    }

    #[test]
    fn cells_are_cut_or_padded_to_width() {
        assert_eq!(fit("ab", 4), "ab  ");
        assert_eq!(fit("abcdef", 4), "abc~");
        assert_eq!(fit("a\tb", 6), "a    b");
    }
}
