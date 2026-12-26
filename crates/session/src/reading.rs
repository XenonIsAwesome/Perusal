//! Reading code: the rows of a file's diff, the file at a revision, search inside a review, and the commit scope.
//!
//! This is the headless half of `perusal-cli diff`, `cat`, `search` and `commits`. Nothing here prints. Line diffs, word-level
//! changes, the whitespace-ignoring diff and the "which lines can take a comment" rule come from `perusal_diff` and `drafts::DiffIndex`
//! (the test `commentable_rows_agree_with_the_diff_index` keeps the two in step).
use crate::{Error, Result};
use perusal_diff::text::{diff_lines, diff_lines_ws, Kind, Line};
use perusal_diff::{FileStat, Status};
use perusal_gitops as git;
use regex::{Regex, RegexBuilder};
use std::collections::HashSet;
use std::path::Path;

/// Context lines the desktop app (and `DiffIndex`) count as part of the diff: only rows inside it can take an inline comment.
pub const ANCHOR_CONTEXT: usize = 3;

/// A file larger than this on either side is not diffed line by line.
pub const MAX_DIFF_BYTES: u64 = 5_000_000;

const WHOLE_FILE: usize = usize::MAX / 2;

fn bad(m: impl Into<String>) -> Error {
    Error::InvalidInput(m.into())
}

// ---- commit scope ----

/// What the files and the diff are scoped to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScopeKind {
    Review,
    Commit,
    Range,
}

impl ScopeKind {
    pub fn as_str(self) -> &'static str {
        match self {
            ScopeKind::Review => "review",
            ScopeKind::Commit => "commit",
            ScopeKind::Range => "range",
        }
    }
}

/// Where a line range read at `from` (a scoped commit) sits at `head`; `None` when a later commit changed either end.
pub fn lines_at_head(
    repo: &Path,
    from: &str,
    head: &str,
    path: &str,
    lines: (u32, u32),
) -> Option<(u32, u32)> {
    let show = |rev| perusal_gitops::show(repo, rev, path).unwrap_or_default();
    perusal_diff::text::reanchor(&show(from), &show(head), lines)
}

/// The two revisions a diff compares, and where they came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Scope {
    pub kind: ScopeKind,
    /// The "old" side: the review's base, or the parent of the oldest commit of the scope.
    pub base: String,
    /// The "new" side: the review's head, or the newest commit of the scope.
    pub head: String,
    /// `(newest, oldest)` full shas for a commit or range scope.
    pub commits: Option<(String, String)>,
}

impl Scope {
    pub fn review(base: &str, head: &str) -> Scope {
        Scope {
            kind: ScopeKind::Review,
            base: base.into(),
            head: head.into(),
            commits: None,
        }
    }
}

/// The full sha a name (sha, prefix, branch, `HEAD~1`) points at.
pub fn resolve_commit(repo: &Path, x: &str) -> Result<String> {
    git::git(
        repo,
        &["rev-parse", "--verify", "-q", &format!("{x}^{{commit}}")],
    )
    .map_err(|_| Error::NotFound(format!("commit '{x}' does not exist in {}", repo.display())))
}

/// Full shas of the commits of the review (`base..rev`), oldest first.
pub fn review_commits(repo: &Path, base: &str, rev: &str) -> Result<Vec<String>> {
    Ok(git::commits(repo, base, rev)
        .map_err(Error::Internal)?
        .into_iter()
        .map(|c| c.0)
        .collect())
}

/// Reads `SHA` or `OLD..NEW` into `(newest, oldest)` full shas; both must be commits of the review and OLD must not be newer than NEW.
pub fn parse_commit_range(
    repo: &Path,
    base: &str,
    rev: &str,
    spec: &str,
) -> Result<(String, String)> {
    let all = review_commits(repo, base, rev)?;
    let pos = |name: &str| -> Result<(String, usize)> {
        let sha = resolve_commit(repo, name)?;
        let i = all.iter().position(|c| *c == sha).ok_or_else(|| {
            Error::NotFound(format!(
                "commit '{name}' is not one of the commits of this review"
            ))
        })?;
        Ok((sha, i))
    };
    match spec.split_once("..") {
        None => {
            let (sha, _) = pos(spec)?;
            Ok((sha.clone(), sha))
        }
        Some((old, new)) => {
            let new = new.trim_start_matches('.');
            if old.is_empty() || new.is_empty() {
                return Err(bad(format!("'{spec}' is not a range: write OLD..NEW")));
            }
            let ((old_sha, a), (new_sha, b)) = (pos(old)?, pos(new)?);
            if a > b {
                return Err(bad(format!(
                    "{old} is newer than {new}: write the older commit first"
                )));
            }
            Ok((new_sha, old_sha))
        }
    }
}

/// The scope to read: an explicit commit or range, else the saved one when `saved` is given, else the whole review.
/// `saved` is the `(newest, oldest)` pair the Commits panel remembers; it is used only when the caller passes it.
pub fn resolve_scope(
    repo: &Path,
    base: &str,
    rev: &str,
    commit: Option<&str>,
    range: Option<&str>,
    saved: Option<(String, String)>,
) -> Result<Scope> {
    let pair = match (commit, range) {
        (Some(_), Some(_)) => return Err(bad("--commit and --range cannot be used together")),
        (Some(c), None) => Some(parse_commit_range(repo, base, rev, c)?),
        (None, Some(r)) => {
            if !r.contains("..") {
                return Err(bad(format!("'{r}' is not a range: write OLD..NEW")));
            }
            Some(parse_commit_range(repo, base, rev, r)?)
        }
        (None, None) => saved,
    };
    let head = resolve_commit(repo, rev).unwrap_or_else(|_| rev.to_string());
    let Some((newest, oldest)) = pair else {
        return Ok(Scope::review(base, &head));
    };
    let parent = resolve_commit(repo, &format!("{oldest}^"))?;
    Ok(Scope {
        kind: if newest == oldest {
            ScopeKind::Commit
        } else {
            ScopeKind::Range
        },
        base: parent,
        head: newest.clone(),
        commits: Some((newest, oldest)),
    })
}

/// The files changed between the two revisions of a scope (renames detected), as the review's file index would list them.
pub fn scope_files(repo: &Path, scope: &Scope) -> Result<Vec<FileStat>> {
    perusal_diff::index_range(repo, &scope.base, &scope.head)
        .map_err(|e| Error::Internal(format!("cannot list the changed files: {e}")))
}

// ---- diff rows ----

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowKind {
    /// `@@ -a,b +c,d @@`
    Hunk,
    Context,
    Added,
    Removed,
    /// Stands in for content that is not shown as lines: a binary file, an image, a file too large, a pure rename.
    Placeholder,
    /// An explanation (for example "only whitespace changes").
    Note,
    /// A draft comment interleaved by [`interleave_drafts`].
    Comment,
    /// Lines cut by `--max-lines`.
    Truncated,
}

impl RowKind {
    pub fn as_str(self) -> &'static str {
        match self {
            RowKind::Hunk => "hunk",
            RowKind::Context => "context",
            RowKind::Added => "added",
            RowKind::Removed => "removed",
            RowKind::Placeholder => "placeholder",
            RowKind::Note => "note",
            RowKind::Comment => "comment",
            RowKind::Truncated => "truncated",
        }
    }
}

/// The span a hunk header covers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HunkHeader {
    pub old_start: u32,
    pub old_len: u32,
    pub new_start: u32,
    pub new_len: u32,
}

impl HunkHeader {
    pub fn text(&self) -> String {
        let part = |s: u32, l: u32| {
            if l == 1 {
                s.to_string()
            } else {
                format!("{s},{l}")
            }
        };
        format!(
            "@@ -{} +{} @@",
            part(self.old_start, self.old_len),
            part(self.new_start, self.new_len)
        )
    }
}

/// A draft shown next to the line it is about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommentInfo {
    pub id: i64,
    pub ai: bool,
    pub stale: bool,
    pub old_side: bool,
    pub lines: Option<(u32, u32)>,
    pub body: String,
    /// False when the lines it names are not rows of this diff (it is listed at the end of the file).
    pub placed: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DiffRow {
    pub kind: RowKind,
    pub old_no: Option<u32>,
    pub new_no: Option<u32>,
    /// The line, or the text of a header, placeholder, note or truncation marker.
    pub text: String,
    /// Byte ranges of `text` that changed at word level (added and removed lines paired with a counterpart).
    pub words: Vec<(usize, usize)>,
    /// Whether a comment can be anchored on this row (see [`ANCHOR_CONTEXT`]). `None` where the question does not apply: header,
    /// placeholder and note rows, and every row of a commit-scoped diff (its line numbers are the commit's, not the head's).
    pub commentable: Option<bool>,
    pub hunk: Option<HunkHeader>,
    pub comment: Option<CommentInfo>,
    /// For a truncation marker: how many rows were left out.
    pub omitted: Option<usize>,
}

impl DiffRow {
    fn bare(kind: RowKind, text: impl Into<String>) -> DiffRow {
        DiffRow {
            kind,
            old_no: None,
            new_no: None,
            text: text.into(),
            words: vec![],
            commentable: None,
            hunk: None,
            comment: None,
            omitted: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DiffOptions {
    /// Lines of context around changes; `None` shows the whole file.
    pub context: Option<usize>,
    pub ignore_whitespace: bool,
    /// Keep the word-level ranges on the rows (they are computed either way; this only decides whether they are kept).
    pub words: bool,
    /// Judge `commentable` against the review's diff. Off for commit-scoped diffs.
    pub anchors: bool,
}

impl Default for DiffOptions {
    fn default() -> Self {
        DiffOptions {
            context: Some(3),
            ignore_whitespace: false,
            words: false,
            anchors: true,
        }
    }
}

/// How a non-text file is described.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageInfo {
    pub format: String,
    pub old: Option<(u32, u32)>,
    pub new: Option<(u32, u32)>,
}

/// One file's diff: its rows and what the placeholder says if it has none.
#[derive(Debug, Clone, PartialEq)]
pub struct FileDiff {
    pub path: String,
    pub old_path: Option<String>,
    pub status: Status,
    pub additions: u32,
    pub deletions: u32,
    pub binary: bool,
    pub image: Option<ImageInfo>,
    pub hunks: u32,
    pub rows: Vec<DiffRow>,
    /// Rows were left out by the line budget (a marker row says how many).
    pub truncated: bool,
}

fn anchor_sets(old: &str, new: &str) -> (HashSet<u32>, HashSet<u32>) {
    let (mut o, mut n) = (HashSet::new(), HashSet::new());
    for l in diff_lines(old, new, ANCHOR_CONTEXT) {
        if let Some(x) = l.old_no {
            o.insert(x);
        }
        if let Some(x) = l.new_no {
            n.insert(x);
        }
    }
    (o, n)
}

/// Splits the lines of a diff into hunks: a new one starts where lines were skipped between two rows.
///
/// Tracks the next old and new line number a continuing row must have. Old minus new stays constant across skipped (unchanged) lines, so
/// the pair can be recomputed from whichever side a row that starts a group has.
fn group_hunks(lines: Vec<Line>) -> Vec<Vec<Line>> {
    let mut out: Vec<Vec<Line>> = vec![];
    let (mut old_next, mut new_next) = (1i64, 1i64);
    for l in lines {
        let (o, n) = (l.old_no.map(i64::from), l.new_no.map(i64::from));
        let continues = !out.is_empty()
            && match (o, n) {
                (Some(o), Some(n)) => o == old_next && n == new_next,
                (Some(o), None) => o == old_next,
                (None, Some(n)) => n == new_next,
                _ => true,
            };
        if !continues {
            out.push(vec![]);
            let delta = old_next - new_next; // old minus new, unchanged by skipped lines
            match (o, n) {
                (Some(o), Some(n)) => (old_next, new_next) = (o, n),
                (Some(o), None) => (old_next, new_next) = (o, o - delta),
                (None, Some(n)) => (old_next, new_next) = (n + delta, n),
                _ => {}
            }
        }
        if o.is_some() {
            old_next += 1;
        }
        if n.is_some() {
            new_next += 1;
        }
        out.last_mut().expect("pushed above").push(l);
    }
    out
}

/// The rows of a text diff: hunk headers, then context, removed and added lines.
pub fn text_rows(old: &str, new: &str, o: &DiffOptions) -> Vec<DiffRow> {
    let ctx = o.context.unwrap_or(WHOLE_FILE);
    let lines = if o.ignore_whitespace {
        diff_lines_ws(old, new, ctx)
    } else {
        diff_lines(old, new, ctx)
    };
    let sets = o.anchors.then(|| anchor_sets(old, new));
    let mut rows = vec![];
    let mut shift: i64 = 0; // old lines before a point minus new lines before it; only changed lines move it, and those are all in hunks
    for h in group_hunks(lines) {
        let old_len = h.iter().filter(|l| l.old_no.is_some()).count() as u32;
        let new_len = h.iter().filter(|l| l.new_no.is_some()).count() as u32;
        let first_old = h.iter().find_map(|l| l.old_no);
        let first_new = h.iter().find_map(|l| l.new_no);
        let (old_start, new_start) = match (first_old, first_new) {
            (Some(a), Some(b)) => (a, b),
            (Some(a), None) => (a, (a as i64 - 1 - shift).max(0) as u32),
            (None, Some(b)) => ((b as i64 - 1 + shift).max(0) as u32, b),
            _ => (0, 0),
        };
        let hdr = HunkHeader {
            old_start,
            old_len,
            new_start,
            new_len,
        };
        shift += old_len as i64 - new_len as i64;
        let mut r = DiffRow::bare(RowKind::Hunk, hdr.text());
        r.hunk = Some(hdr);
        rows.push(r);
        for l in h {
            let kind = match l.kind {
                Kind::Context => RowKind::Context,
                Kind::Added => RowKind::Added,
                Kind::Removed => RowKind::Removed,
            };
            let commentable = sets.as_ref().map(|(os, ns)| match kind {
                RowKind::Removed => l.old_no.is_some_and(|n| os.contains(&n)),
                _ => l.new_no.is_some_and(|n| ns.contains(&n)),
            });
            rows.push(DiffRow {
                kind,
                old_no: l.old_no,
                new_no: l.new_no,
                text: l.text,
                words: if o.words { l.words } else { vec![] },
                commentable,
                hunk: None,
                comment: None,
                omitted: None,
            });
        }
    }
    rows
}

fn kb(n: u64) -> String {
    if n < 1024 {
        format!("{n} bytes")
    } else {
        format!("{:.1} KB", n as f64 / 1024.0)
    }
}

fn size_text(repo: &Path, rev: &str, path: &str) -> Option<u64> {
    git::blob_size(repo, rev, path)
}

fn image_side(repo: &Path, rev: &str, path: &str) -> (Option<String>, Option<(u32, u32)>) {
    let Some(bytes) = git::show_bytes(repo, rev, path) else {
        return (None, None);
    };
    if bytes.len() as u64 > perusal_diff::image::MAX_BYTES {
        return (None, None);
    }
    match perusal_diff::image::sniff(path, &bytes) {
        Some(k) => (
            Some(format!("{k:?}").to_ascii_lowercase()),
            perusal_diff::image::dimensions(&bytes),
        ),
        None => (None, None),
    }
}

/// The diff of one file between two revisions. `f` says which file (its path, rename source, status, binary flag).
pub fn file_diff(repo: &Path, base: &str, head: &str, f: &FileStat, o: &DiffOptions) -> FileDiff {
    let old_path = f.old_path.clone().unwrap_or_else(|| f.path.clone());
    let mut d = FileDiff {
        path: f.path.clone(),
        old_path: f.old_path.clone(),
        status: f.status,
        additions: f.additions,
        deletions: f.deletions,
        binary: f.binary,
        image: None,
        hunks: 0,
        rows: vec![],
        truncated: false,
    };
    let old_size = (f.status != Status::Added)
        .then(|| size_text(repo, base, &old_path))
        .flatten();
    let new_size = (f.status != Status::Deleted)
        .then(|| size_text(repo, head, &f.path))
        .flatten();
    if f.binary {
        let (of, od) = if old_size.is_some() && perusal_diff::image::looks_like_image(&old_path) {
            image_side(repo, base, &old_path)
        } else {
            (None, None)
        };
        let (nf, nd) = if new_size.is_some() && perusal_diff::image::looks_like_image(&f.path) {
            image_side(repo, head, &f.path)
        } else {
            (None, None)
        };
        let text = match of.clone().or(nf.clone()) {
            Some(format) => {
                let dim = |x: Option<(u32, u32)>| {
                    x.map(|(w, h)| format!("{w}x{h}"))
                        .unwrap_or_else(|| "?".into())
                };
                let sizes = match (od, nd, f.status) {
                    (_, Some(_), Status::Added) => dim(nd),
                    (Some(_), _, Status::Deleted) => dim(od),
                    _ => format!("{} -> {}", dim(od), dim(nd)),
                };
                d.image = Some(ImageInfo {
                    format: format.clone(),
                    old: od,
                    new: nd,
                });
                format!("image: {format} {sizes} (not shown as lines)")
            }
            None => {
                let sizes = match (old_size, new_size) {
                    (Some(a), Some(b)) => format!("{} -> {}", kb(a), kb(b)),
                    (Some(a), None) | (None, Some(a)) => kb(a),
                    _ => "size unknown".into(),
                };
                format!("binary file: {sizes} (not shown as lines)")
            }
        };
        d.rows.push(DiffRow::bare(RowKind::Placeholder, text));
        return d;
    }
    if old_size.unwrap_or(0) > MAX_DIFF_BYTES || new_size.unwrap_or(0) > MAX_DIFF_BYTES {
        d.rows.push(DiffRow::bare(
            RowKind::Placeholder,
            format!(
                "file too large to show as lines: {} -> {}",
                old_size.map(kb).unwrap_or_else(|| "-".into()),
                new_size.map(kb).unwrap_or_else(|| "-".into())
            ),
        ));
        return d;
    }
    let old = (f.status != Status::Added)
        .then(|| git::show(repo, base, &old_path))
        .flatten()
        .unwrap_or_default();
    let new = (f.status != Status::Deleted)
        .then(|| git::show(repo, head, &f.path))
        .flatten()
        .unwrap_or_default();
    d.rows = text_rows(&old, &new, o);
    d.hunks = d.rows.iter().filter(|r| r.kind == RowKind::Hunk).count() as u32;
    if d.rows.is_empty() {
        let renamed = (f.status == Status::Renamed).then_some(old_path.as_str());
        let (kind, text) = no_lines_note(f.status, renamed, &old, &new, o.ignore_whitespace);
        d.rows.push(DiffRow::bare(kind, text));
    }
    d
}

/// Why a file that changed has no lines to show: what `diff` prints and what the desktop app writes under its header.
pub fn no_lines_note(
    status: Status,
    renamed_from: Option<&str>,
    old: &str,
    new: &str,
    ignore_whitespace: bool,
) -> (RowKind, String) {
    match renamed_from {
        Some(from) if old == new => (
            RowKind::Placeholder,
            format!("renamed from {from}, content unchanged"),
        ),
        _ if old != new && ignore_whitespace => (
            RowKind::Note,
            "only whitespace changes (hidden by --ignore-ws)".to_string(),
        ),
        _ if old == new && status == Status::Modified => {
            (RowKind::Note, "mode or metadata change only".to_string())
        }
        _ => (RowKind::Note, "no changes".to_string()),
    }
}

// ---- drafts next to their lines ----

/// A draft as the diff needs it (the store's `Draft`, without the store).
#[derive(Debug, Clone)]
pub struct DraftNote {
    pub id: i64,
    pub file: Option<String>,
    pub lines: Option<(u32, u32)>,
    pub body: String,
    pub ai: bool,
    pub old_side: bool,
    pub stale: bool,
}

/// Inserts the drafts of the file after the row of the last line they name. A file-level draft goes first; a draft whose lines are
/// not rows of this diff goes last with `placed == false`. Returns how many were placed on a line.
pub fn interleave_drafts(d: &mut FileDiff, drafts: &[DraftNote]) -> usize {
    let mine: Vec<&DraftNote> = drafts
        .iter()
        .filter(|x| x.file.as_deref() == Some(d.path.as_str()))
        .collect();
    if mine.is_empty() {
        return 0;
    }
    let info = |x: &DraftNote, placed: bool| {
        let mut r = DiffRow::bare(RowKind::Comment, x.body.clone());
        r.comment = Some(CommentInfo {
            id: x.id,
            ai: x.ai,
            stale: x.stale,
            old_side: x.old_side,
            lines: x.lines,
            body: x.body.clone(),
            placed,
        });
        r
    };
    let mut after: Vec<(usize, DiffRow)> = vec![];
    let mut first: Vec<DiffRow> = vec![];
    let mut last: Vec<DiffRow> = vec![];
    let mut placed = 0;
    for x in mine {
        match x.lines {
            None => first.push(info(x, true)),
            Some((_, end)) => {
                let at = d.rows.iter().position(|r| match r.kind {
                    RowKind::Context | RowKind::Added | RowKind::Removed => {
                        if x.old_side {
                            r.old_no == Some(end)
                        } else {
                            r.new_no == Some(end)
                        }
                    }
                    _ => false,
                });
                match at {
                    Some(i) => {
                        after.push((i, info(x, true)));
                        placed += 1;
                    }
                    None => last.push(info(x, false)),
                }
            }
        }
    }
    let mut out: Vec<DiffRow> = first;
    for (i, r) in std::mem::take(&mut d.rows).into_iter().enumerate() {
        out.push(r);
        out.extend(
            after
                .iter()
                .filter(|(j, _)| *j == i)
                .map(|(_, c)| c.clone()),
        );
    }
    out.extend(last);
    d.rows = out;
    placed
}

/// Applies a line budget across files in order. A file whose rows run past it ends with a truncation marker; files after it keep only
/// a marker. `max == 0` means no limit. Returns the number of rows left out.
pub fn truncate(files: &mut [FileDiff], max: usize) -> usize {
    if max == 0 {
        return 0;
    }
    let (mut used, mut omitted_total) = (0usize, 0usize);
    for f in files.iter_mut() {
        let n = f.rows.len();
        if used + n <= max {
            used += n;
            continue;
        }
        let keep = max.saturating_sub(used);
        let omitted = n - keep;
        f.rows.truncate(keep);
        let mut m = DiffRow::bare(
            RowKind::Truncated,
            format!("... {omitted} more rows not shown (--max-lines {max})"),
        );
        m.omitted = Some(omitted);
        f.rows.push(m);
        f.truncated = true;
        used = max;
        omitted_total += omitted;
    }
    omitted_total
}

// ---- files at a revision ----

/// `head`, `base` or anything git can name, as a revision of the review.
pub fn rev_of(repo: &Path, base: &str, head: &str, at: &str) -> Result<String> {
    match at {
        "head" => Ok(head.to_string()),
        "base" => Ok(base.to_string()),
        other => resolve_commit(repo, other),
    }
}

/// A file's text at a revision, with the line numbers of a window of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileText {
    pub total_lines: usize,
    /// `(line number, text)` of the lines in the window.
    pub lines: Vec<(u32, String)>,
    /// Lines after the window that were not returned because of the line budget (0 when none).
    pub omitted_after: usize,
}

pub fn file_text(text: &str, from: Option<u32>, to: Option<u32>, max: usize) -> FileText {
    // split on \n only: a CRLF file keeps its \r, so line endings stay visible and the output is byte-exact
    let all: Vec<&str> = text.split_terminator('\n').collect();
    let total = all.len();
    let start = from.unwrap_or(1).max(1) as usize;
    let end = to.map(|t| t as usize).unwrap_or(total).min(total);
    let mut lines: Vec<(u32, String)> = vec![];
    let mut omitted_after = 0;
    if start <= end {
        for (i, l) in all[start - 1..end].iter().enumerate() {
            if max > 0 && lines.len() >= max {
                omitted_after = end - (start - 1 + i);
                break;
            }
            lines.push(((start + i) as u32, (*l).to_string()));
        }
    }
    FileText {
        total_lines: total,
        lines,
        omitted_after,
    }
}

// ---- search ----

/// A compiled search: a regular expression, or a literal.
pub fn matcher(query: &str, literal: bool, ignore_case: bool) -> Result<Regex> {
    let pat = if literal {
        regex::escape(query)
    } else {
        query.to_string()
    };
    RegexBuilder::new(&pat)
        .case_insensitive(ignore_case)
        .build()
        .map_err(|e| bad(format!("'{query}' is not a valid regular expression: {e}")))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Old,
    New,
    Both,
}

impl Side {
    pub fn parse(s: &str) -> Option<Side> {
        match s {
            "old" => Some(Side::Old),
            "new" => Some(Side::New),
            "both" => Some(Side::Both),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hit {
    pub path: String,
    /// `"new"` (a line of the head) or `"old"` (a line of the base: it only exists there).
    pub side: &'static str,
    pub line: u32,
    /// The line is changed by the diff (added or removed), not just present.
    pub changed: bool,
    pub text: String,
    /// Byte ranges of `text` the query matched.
    pub matches: Vec<(usize, usize)>,
    pub before: Vec<(u32, String)>,
    pub after: Vec<(u32, String)>,
}

fn new_no(l: &Line) -> Option<u32> {
    l.new_no
}
fn old_no(l: &Line) -> Option<u32> {
    l.old_no
}

#[allow(clippy::too_many_arguments)]
fn scan_side(
    path: &str,
    lines: &[Line],
    name: &'static str,
    pick: fn(&Line) -> Option<u32>,
    changed_kind: Kind,
    whole: bool,
    re: &Regex,
    context: usize,
) -> Vec<Hit> {
    let seq: Vec<(u32, &Line)> = lines
        .iter()
        .filter_map(|l| pick(l).map(|n| (n, l)))
        .collect();
    let mut hits = vec![];
    for (i, (n, l)) in seq.iter().enumerate() {
        let changed = l.kind == changed_kind;
        if !(changed || (whole && l.kind == Kind::Context)) {
            continue;
        }
        let m: Vec<(usize, usize)> = re
            .find_iter(&l.text)
            .map(|m| (m.start(), m.end()))
            .collect();
        if m.is_empty() {
            continue;
        }
        let grab = |range: std::ops::Range<usize>| -> Vec<(u32, String)> {
            range.map(|k| (seq[k].0, seq[k].1.text.clone())).collect()
        };
        hits.push(Hit {
            path: path.to_string(),
            side: name,
            line: *n,
            changed,
            text: l.text.clone(),
            matches: m,
            before: grab(i.saturating_sub(context)..i),
            after: grab(i + 1..(i + 1 + context).min(seq.len())),
        });
    }
    hits
}

/// Searches one file. By default only changed lines can match (added lines on the new side, removed lines on the old side); with
/// `whole_files` every line of the side can, except that `Both` takes the whole new file plus the lines only the old one has.
pub fn search_file(
    path: &str,
    old: &str,
    new: &str,
    re: &Regex,
    side: Side,
    whole_files: bool,
    context: usize,
) -> Vec<Hit> {
    let lines = diff_lines(old, new, WHOLE_FILE);
    let mut hits = vec![];
    if matches!(side, Side::New | Side::Both) {
        hits.extend(scan_side(
            path,
            &lines,
            "new",
            new_no,
            Kind::Added,
            whole_files,
            re,
            context,
        ));
    }
    if matches!(side, Side::Old | Side::Both) {
        // on `Both` the old side adds only what the new file no longer has
        let whole = whole_files && side == Side::Old;
        hits.extend(scan_side(
            path,
            &lines,
            "old",
            old_no,
            Kind::Removed,
            whole,
            re,
            context,
        ));
    }
    hits
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drafts::{DiffIndex, Placement};
    use crate::local::tests_support::git as run_git;

    fn rows_of(
        old: &str,
        new: &str,
        o: &DiffOptions,
    ) -> Vec<(RowKind, Option<u32>, Option<u32>, String)> {
        text_rows(old, new, o)
            .into_iter()
            .map(|r| (r.kind, r.old_no, r.new_no, r.text))
            .collect()
    }

    #[test]
    fn a_file_without_lines_says_why() {
        let note = |status, from, old, new, ws| no_lines_note(status, from, old, new, ws).1;
        assert_eq!(
            note(Status::Modified, None, "a\n", "a\n", false),
            "mode or metadata change only"
        );
        assert_eq!(
            note(Status::Renamed, Some("old.rs"), "a\n", "a\n", false),
            "renamed from old.rs, content unchanged"
        );
        assert!(note(Status::Modified, None, "a\n", "a \n", true).contains("only whitespace"));
        assert_eq!(note(Status::Added, None, "", "", false), "no changes");
    }

    #[test]
    fn hunk_headers_follow_the_git_convention() {
        let o = DiffOptions::default();
        let rows = text_rows("a\nb\nc\n", "a\nb\nX\nc\n", &o);
        assert_eq!(rows[0].hunk.unwrap().text(), "@@ -1,3 +1,4 @@");
        // no context: a pure insertion has an empty old range that starts after the preceding line
        let z = DiffOptions {
            context: Some(0),
            ..o
        };
        let rows = text_rows("a\nb\nc\n", "a\nb\nX\nc\n", &z);
        assert_eq!(rows[0].hunk.unwrap().text(), "@@ -2,0 +3 @@");
        // a replaced line is one hunk even without context
        let rows = text_rows("a\nb\nc\n", "a\nB\nc\n", &z);
        assert_eq!(rows.iter().filter(|r| r.kind == RowKind::Hunk).count(), 1);
        assert_eq!(rows[0].hunk.unwrap().text(), "@@ -2 +2 @@");
        // a deletion and a later insertion are two, whatever the offsets
        let rows = text_rows("a\nb\nc\nd\ne\nf\ng\n", "a\nc\nd\ne\nf\nX\ng\n", &z);
        let heads: Vec<String> = rows
            .iter()
            .filter_map(|r| r.hunk.map(|h| h.text()))
            .collect();
        assert_eq!(heads, ["@@ -2 +1,0 @@", "@@ -6,0 +6 @@"]);
        // and a pure deletion an empty new range
        let rows = text_rows("a\nb\nc\n", "a\nc\n", &z);
        assert_eq!(rows[0].hunk.unwrap().text(), "@@ -2 +1,0 @@");
    }

    #[test]
    fn far_apart_changes_make_two_hunks() {
        let old: String = (1..=30).map(|i| format!("l{i}\n")).collect();
        let new = old.replace("l2\n", "L2\n").replace("l28\n", "L28\n");
        let rows = text_rows(&old, &new, &DiffOptions::default());
        assert_eq!(rows.iter().filter(|r| r.kind == RowKind::Hunk).count(), 2);
        let full = text_rows(
            &old,
            &new,
            &DiffOptions {
                context: None,
                ..Default::default()
            },
        );
        assert_eq!(full.iter().filter(|r| r.kind == RowKind::Hunk).count(), 1);
    }

    #[test]
    fn ignoring_whitespace_hides_reindentation() {
        let o = DiffOptions {
            ignore_whitespace: true,
            ..Default::default()
        };
        assert!(rows_of("a\n  b\n", "a\n    b\n", &o).is_empty());
        assert!(!rows_of("a\n  b\n", "a\n    b\n", &DiffOptions::default()).is_empty());
    }

    #[test]
    fn words_are_kept_only_on_request() {
        let on = DiffOptions {
            words: true,
            ..Default::default()
        };
        let r = text_rows("let x = 1;\n", "let x = 2;\n", &on);
        assert!(r.iter().any(|r| !r.words.is_empty()));
        let r = text_rows("let x = 1;\n", "let x = 2;\n", &DiffOptions::default());
        assert!(r.iter().all(|r| r.words.is_empty()));
    }

    #[test]
    fn truncation_marks_the_cut_and_every_later_file() {
        let row = |t: &str| DiffRow::bare(RowKind::Context, t);
        let mk = |p: &str, n: usize| FileDiff {
            path: p.into(),
            old_path: None,
            status: Status::Modified,
            additions: 0,
            deletions: 0,
            binary: false,
            image: None,
            hunks: 0,
            rows: (0..n).map(|i| row(&i.to_string())).collect(),
            truncated: false,
        };
        let mut v = vec![mk("a", 3), mk("b", 5), mk("c", 2)];
        let omitted = truncate(&mut v, 6);
        assert_eq!(omitted, 4);
        assert!(!v[0].truncated && v[1].truncated && v[2].truncated);
        assert_eq!(v[1].rows.len(), 4); // 3 kept + marker
        assert_eq!(v[1].rows.last().unwrap().omitted, Some(2));
        assert_eq!(v[2].rows.len(), 1);
        assert_eq!(v[2].rows[0].omitted, Some(2));
        let mut v = vec![mk("a", 3)];
        assert_eq!(truncate(&mut v, 0), 0);
        assert!(!v[0].truncated);
    }

    #[test]
    fn drafts_sit_after_their_line_and_strays_go_last() {
        let mut d = FileDiff {
            path: "f".into(),
            old_path: None,
            status: Status::Modified,
            additions: 1,
            deletions: 1,
            binary: false,
            image: None,
            hunks: 1,
            rows: text_rows("a\nb\n", "a\nB\n", &DiffOptions::default()),
            truncated: false,
        };
        let note = |id, lines, old_side| DraftNote {
            id,
            file: Some("f".into()),
            lines,
            body: format!("c{id}"),
            ai: false,
            old_side,
            stale: false,
        };
        let placed = interleave_drafts(
            &mut d,
            &[
                note(1, Some((2, 2)), false),
                note(2, Some((2, 2)), true),
                note(3, Some((99, 99)), false),
                note(4, None, false),
            ],
        );
        assert_eq!(placed, 2);
        let seq: Vec<String> = d
            .rows
            .iter()
            .map(|r| match &r.comment {
                Some(c) => format!("#{}{}", c.id, if c.placed { "" } else { "?" }),
                None => r.kind.as_str().to_string(),
            })
            .collect();
        // file-level first; the old-side draft follows the removed row, the new-side one the added row; the stray is last
        assert_eq!(
            seq,
            ["#4", "hunk", "context", "removed", "#2", "added", "#1", "#3?"]
        );
    }

    #[test]
    fn file_text_windows_and_budgets() {
        let t = "a\nb\nc\nd\ne\n";
        let w = file_text(t, Some(2), Some(4), 0);
        assert_eq!(w.total_lines, 5);
        assert_eq!(
            w.lines,
            vec![(2, "b".into()), (3, "c".into()), (4, "d".into())]
        );
        let w = file_text(t, None, None, 2);
        assert_eq!(w.lines.len(), 2);
        assert_eq!(w.omitted_after, 3);
        assert!(file_text(t, Some(9), None, 0).lines.is_empty());
        let crlf = file_text("c1\r\nc3\r\n", None, None, 0);
        assert_eq!(crlf.lines, vec![(1, "c1\r".into()), (2, "c3\r".into())]);
        assert_eq!(crlf.total_lines, 2);
    }

    #[test]
    fn search_finds_changed_lines_with_context_and_sides() {
        let old = "one\nfoo old\nthree\nfour\n";
        let new = "one\nfoo new\nthree\nfour\nfoo tail\n";
        let re = matcher("foo", false, false).unwrap();
        let h = search_file("f", old, new, &re, Side::New, false, 1);
        assert_eq!(
            h.iter().map(|h| (h.line, h.changed)).collect::<Vec<_>>(),
            [(2, true), (5, true)]
        );
        assert_eq!(h[0].before, vec![(1, "one".to_string())]);
        assert_eq!(h[0].after, vec![(3, "three".to_string())]);
        assert_eq!(h[0].matches, vec![(0, 3)]);
        let h = search_file("f", old, new, &re, Side::Old, false, 0);
        assert_eq!((h.len(), h[0].side, h[0].line), (1, "old", 2));
        let both = search_file("f", old, new, &re, Side::Both, false, 0);
        assert_eq!(
            both.iter().map(|h| (h.side, h.line)).collect::<Vec<_>>(),
            [("new", 2), ("new", 5), ("old", 2)]
        );
        // unchanged lines only match when whole files are searched, and not twice
        let re = matcher("three", false, false).unwrap();
        assert!(search_file("f", old, new, &re, Side::Both, false, 0).is_empty());
        let h = search_file("f", old, new, &re, Side::Both, true, 0);
        assert_eq!(h.len(), 1);
        assert!(!h[0].changed);
    }

    #[test]
    fn literal_and_case_options_and_bad_regexes() {
        let re = matcher("a.b", true, false).unwrap();
        assert!(re.is_match("a.b") && !re.is_match("axb"));
        assert!(matcher("ABC", false, true).unwrap().is_match("abc"));
        assert_eq!(
            matcher("(", false, false).unwrap_err().kind(),
            crate::ErrorKind::InvalidInput
        );
    }

    /// The rule the CLI prints as `commentable` is the rule `DiffIndex` (and so `comment add`) applies.
    #[test]
    fn commentable_rows_agree_with_the_diff_index() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path();
        run_git(p, &["init", "-q", "-b", "main"]);
        let old: String = (1..=40).map(|i| format!("line {i}\n")).collect();
        std::fs::write(p.join("f.txt"), &old).unwrap();
        run_git(p, &["add", "-A"]);
        run_git(p, &["commit", "-q", "-m", "base"]);
        run_git(p, &["checkout", "-q", "-b", "feat"]);
        let new = old
            .replace("line 5\n", "five\nfive b\n")
            .replace("line 30\n", "");
        std::fs::write(p.join("f.txt"), &new).unwrap();
        run_git(p, &["commit", "-qam", "change"]);
        let base = git::git(p, &["rev-parse", "main"]).unwrap();
        let ix = DiffIndex::new(p, &base, "feat");
        // show far more context than the anchor window: rows beyond it must say not commentable
        for ctx in [Some(0), Some(3), Some(8), None] {
            let rows = text_rows(
                &old,
                &new,
                &DiffOptions {
                    context: ctx,
                    ..Default::default()
                },
            );
            let mut seen = 0;
            for r in rows
                .iter()
                .filter(|r| matches!(r.kind, RowKind::Context | RowKind::Added | RowKind::Removed))
            {
                let (n, old_side) = match r.kind {
                    RowKind::Removed => (r.old_no.unwrap(), true),
                    _ => (r.new_no.unwrap(), false),
                };
                let want = ix.place("f.txt", Some((n, n)), old_side) == Placement::Commentable;
                assert_eq!(r.commentable, Some(want), "context {ctx:?} row {r:?}");
                seen += 1;
            }
            assert!(seen > 0);
        }
        // a context row beyond the window is shown but cannot take a comment
        let wide = text_rows(
            &old,
            &new,
            &DiffOptions {
                context: Some(10),
                ..Default::default()
            },
        );
        assert!(wide
            .iter()
            .any(|r| r.kind == RowKind::Context && r.commentable == Some(false)));
        // scoped diffs make no claim
        let scoped = text_rows(
            &old,
            &new,
            &DiffOptions {
                anchors: false,
                ..Default::default()
            },
        );
        assert!(scoped.iter().all(|r| r.commentable.is_none()));
    }

    #[test]
    fn scopes_and_ranges_need_commits_of_the_review() {
        let r = crate::local::tests_support::sample_repo();
        let p = r.path();
        let base = git::git(p, &["merge-base", "main", "feat"]).unwrap();
        let shas = review_commits(p, &base, "feat").unwrap();
        assert_eq!(shas.len(), 2);
        let s = resolve_scope(p, &base, "feat", None, None, None).unwrap();
        assert_eq!(
            (s.kind, s.base.as_str()),
            (ScopeKind::Review, base.as_str())
        );
        let s = resolve_scope(p, &base, "feat", Some(&shas[1][..8]), None, None).unwrap();
        assert_eq!(
            (s.kind, s.base.as_str(), s.head.as_str()),
            (ScopeKind::Commit, shas[0].as_str(), shas[1].as_str())
        );
        let files: Vec<String> = scope_files(p, &s)
            .unwrap()
            .into_iter()
            .map(|f| f.path)
            .collect();
        assert_eq!(files.len(), 3);
        let range = format!("{}..{}", shas[0], shas[1]);
        let s = resolve_scope(p, &base, "feat", None, Some(&range), None).unwrap();
        assert_eq!((s.kind, s.base.as_str()), (ScopeKind::Range, base.as_str()));
        let saved = Some((shas[1].clone(), shas[1].clone()));
        assert_eq!(
            resolve_scope(p, &base, "feat", None, None, saved.clone())
                .unwrap()
                .kind,
            ScopeKind::Commit
        );
        // an explicit option beats the saved one
        assert_eq!(
            resolve_scope(p, &base, "feat", Some(&shas[0]), None, saved)
                .unwrap()
                .head,
            shas[0]
        );
        // not a commit of the review, wrong order, not a range, both options
        assert_eq!(
            resolve_scope(p, &base, "feat", Some(&base), None, None)
                .unwrap_err()
                .kind(),
            crate::ErrorKind::NotFound
        );
        let rev = format!("{}..{}", shas[1], shas[0]);
        assert_eq!(
            resolve_scope(p, &base, "feat", None, Some(&rev), None)
                .unwrap_err()
                .kind(),
            crate::ErrorKind::InvalidInput
        );
        assert!(resolve_scope(p, &base, "feat", None, Some(&shas[0]), None).is_err());
        assert!(resolve_scope(p, &base, "feat", Some(&shas[0]), Some(&range), None).is_err());
        assert_eq!(
            resolve_commit(p, "nope").unwrap_err().kind(),
            crate::ErrorKind::NotFound
        );
    }
}
