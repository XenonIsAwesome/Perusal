//! Draft-comment logic shared by the desktop app and the CLI: anchors and ranges, suggestion blocks, severity prefixes, the bulk
//! import format, and the question "would the host accept a comment on these lines?". No printing, no process exit.
//!
//! Storage is `perusal_core::store::Store` (`drafts` table). A suggestion is not a column: it is a ```` ```suggestion ```` block in the body,
//! which is what the desktop app already renders as a diff, so drafts written here look the same there.
use perusal_core::store::NewDraft;
use perusal_providers::InlineComment;
use serde_json::Value;
use std::cell::{OnceCell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// Parses `44` or `88-92` into an inclusive 1-based range. A range whose end is before its start is refused.
pub fn parse_lines(s: &str) -> Result<(u32, u32), String> {
    let num = |t: &str| -> Result<u32, String> {
        match t.trim().parse::<u32>() {
            Ok(n) if n >= 1 => Ok(n),
            _ => Err(format!(
                "'{}' is not a line number (lines start at 1)",
                t.trim()
            )),
        }
    };
    match s.split_once('-') {
        None => num(s).map(|n| (n, n)),
        Some((a, b)) => {
            let (a, b) = (num(a)?, num(b)?);
            if b < a {
                Err(format!("the range {a}-{b} ends before it starts"))
            } else {
                Ok((a, b))
            }
        }
    }
}

/// The body with a suggestion block appended. The block replaces exactly the anchored lines on the host.
pub fn with_suggestion(body: &str, suggestion: &str) -> String {
    let code = suggestion.trim_end_matches('\n');
    // a longer fence when the replacement itself contains backticks
    let mut fence = "```".to_string();
    while code.contains(&fence) {
        fence.push('`');
    }
    let block = format!("{fence}suggestion\n{code}\n{fence}");
    if body.trim().is_empty() {
        block
    } else {
        format!("{}\n\n{block}", body.trim_end())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    Blocker,
    Major,
    Minor,
    Nit,
}

impl Severity {
    pub const ALL: [&'static str; 4] = ["blocker", "major", "minor", "nit"];
    pub fn parse(s: &str) -> Option<Severity> {
        match s.trim().to_ascii_lowercase().as_str() {
            "blocker" => Some(Severity::Blocker),
            "major" => Some(Severity::Major),
            "minor" => Some(Severity::Minor),
            "nit" => Some(Severity::Nit),
            _ => None,
        }
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Severity::Blocker => "blocker",
            Severity::Major => "major",
            Severity::Minor => "minor",
            Severity::Nit => "nit",
        }
    }
    /// `[major] text`, the form the desktop app's AI review also writes.
    pub fn prefixed(self, body: &str) -> String {
        format!("[{}] {body}", self.as_str())
    }
}

/// An import batch that cannot be accepted. `index` is the 0-based position in the array (`None` when the document itself is wrong).
#[derive(Debug, Clone, PartialEq)]
pub struct ImportError {
    pub index: Option<usize>,
    pub path: Option<String>,
    pub message: String,
}

fn bad(index: usize, path: Option<&str>, message: impl Into<String>) -> ImportError {
    ImportError {
        index: Some(index),
        path: path.map(String::from),
        message: message.into(),
    }
}

/// Reads the import format: a JSON array of `{path, start_line, end_line, body, severity?, old_side?}`. All or nothing: the first
/// invalid item rejects the whole batch. `end_line` defaults to `start_line`; an item without `path` is a general comment and must
/// not have lines. Unknown keys are ignored so the format can grow.
pub fn parse_import(text: &str, ai: bool) -> Result<Vec<NewDraft>, ImportError> {
    let doc: Value = serde_json::from_str(text).map_err(|e| ImportError {
        index: None,
        path: None,
        message: format!("not valid JSON: {e}"),
    })?;
    let items = doc.as_array().ok_or(ImportError {
        index: None,
        path: None,
        message: "expected a JSON array of comments".into(),
    })?;
    let mut out = Vec::with_capacity(items.len());
    for (i, it) in items.iter().enumerate() {
        let Some(o) = it.as_object() else {
            return Err(bad(i, None, "item is not an object"));
        };
        let path = match o.get("path") {
            None | Some(Value::Null) => None,
            Some(Value::String(p)) if !p.trim().is_empty() => Some(p.clone()),
            Some(_) => return Err(bad(i, None, "path must be a non-empty string")),
        };
        let p = path.as_deref();
        let body = match o.get("body") {
            Some(Value::String(b)) if !b.trim().is_empty() => b.clone(),
            _ => return Err(bad(i, p, "body is required and must be non-empty text")),
        };
        let line = |key: &str| -> Result<Option<u32>, ImportError> {
            match o.get(key) {
                None | Some(Value::Null) => Ok(None),
                Some(v) => match v.as_u64() {
                    Some(n) if (1..=u32::MAX as u64).contains(&n) => Ok(Some(n as u32)),
                    _ => Err(bad(
                        i,
                        p,
                        format!("{key} must be a whole number, 1 or more"),
                    )),
                },
            }
        };
        let (start, end) = (line("start_line")?, line("end_line")?);
        let lines = match (start, end) {
            (None, None) => None,
            (None, Some(_)) => return Err(bad(i, p, "end_line without start_line")),
            (Some(a), None) => Some((a, a)),
            (Some(a), Some(b)) if b >= a => Some((a, b)),
            (Some(a), Some(b)) => {
                return Err(bad(i, p, format!("end_line {b} is before start_line {a}")))
            }
        };
        if lines.is_some() && path.is_none() {
            return Err(bad(i, p, "lines need a path"));
        }
        let old_side = match o.get("old_side") {
            // `side` is what `comment export --format json` writes, so an export imports back where it came from
            None | Some(Value::Null) => match o.get("side") {
                None | Some(Value::Null) => false,
                Some(Value::String(s)) if s == "new" => false,
                Some(Value::String(s)) if s == "old" => true,
                Some(_) => return Err(bad(i, p, "side must be \"old\" or \"new\"")),
            },
            Some(Value::Bool(b)) => *b,
            Some(_) => return Err(bad(i, p, "old_side must be true or false")),
        };
        if old_side && lines.is_none() {
            return Err(bad(i, p, "old_side needs lines"));
        }
        let body = match o.get("severity") {
            None | Some(Value::Null) => body,
            Some(Value::String(s)) => match Severity::parse(s) {
                Some(sev) => sev.prefixed(&body),
                None => {
                    return Err(bad(
                        i,
                        p,
                        format!("severity '{s}' is not one of {}", Severity::ALL.join(", ")),
                    ))
                }
            },
            Some(_) => return Err(bad(i, p, "severity must be text")),
        };
        out.push(NewDraft {
            file: path,
            lines,
            body,
            ai,
            old_side,
        });
    }
    Ok(out)
}

/// Where a comment would land, judged against the diff of the review.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Placement {
    /// A general comment: no file to check.
    General,
    /// Every anchored line is a row of the diff (changed or context): the host accepts it inline.
    Commentable,
    /// The file is in the review but at least one line is not in the diff: the draft is kept, submit folds it into the summary.
    OutsideDiff,
    /// The file is not changed by this review at all.
    FileNotInDiff,
    /// There is no code to compare against (a remote review whose clone is not cached, or lacks the file).
    Unknown,
}

impl Placement {
    /// `Some(true)` when the host will take it inline, `Some(false)` when it will not, `None` when unknown.
    pub fn commentable(self) -> Option<bool> {
        match self {
            Placement::General | Placement::Commentable => Some(true),
            Placement::OutsideDiff | Placement::FileNotInDiff => Some(false),
            Placement::Unknown => None,
        }
    }
}

/// The diff of one review (base to head) in a repository, asked line by line which rows exist. Files are read once.
pub struct DiffIndex {
    repo: PathBuf,
    base: String,
    head: String,
    files: RefCell<HashMap<String, Option<Rows>>>,
    /// Files of `files` whose content (or rename) git could not tell.
    unreadable: RefCell<HashSet<String>>,
    /// `(old name, new name)` of the renamed files, read once when first needed.
    renames: OnceCell<Option<Vec<(String, String)>>>,
}

struct Rows {
    new: HashSet<u32>,
    old: HashSet<u32>,
}

/// Context lines around changes in the diff view, the same the desktop app shows.
const CONTEXT: usize = 3;

impl DiffIndex {
    pub fn new(repo: &Path, base: &str, head: &str) -> DiffIndex {
        DiffIndex {
            repo: repo.into(),
            base: base.into(),
            head: head.into(),
            files: RefCell::new(HashMap::new()),
            unreadable: RefCell::new(HashSet::new()),
            renames: OnceCell::new(),
        }
    }

    /// The index of a saved review, from its database key and pinned head: a local branch (`local:<repo>#<branch>`) is read from its
    /// repository against `base_ref` (what `review open --base` remembered) or else the default branch; a remote request from the
    /// clone cache under `data_dir` (`--home`) when it exists, where `base_ref` is the base commit the review recorded. `None` when the code is not on this machine.
    pub fn for_key(
        data_dir: &Path,
        key: &str,
        head: &str,
        base_ref: Option<&str>,
    ) -> Option<DiffIndex> {
        if let Some((repo, branch)) = crate::local::parse_local_key(key) {
            let head = if head.is_empty() { &branch } else { head };
            let against = match base_ref {
                Some(b) => b.to_string(),
                None => perusal_gitops::default_branch(&repo).ok()?,
            };
            let base = perusal_gitops::merge_base(&repo, &against, head).ok()?;
            return Some(DiffIndex::new(&repo, &base, head));
        }
        let url = key.strip_prefix("remote:")?;
        let r = perusal_providers::parse_mr_url(url).ok()?;
        let norm =
            perusal_core::presets::normalize_remote(&format!("https://{}/{}", r.host, r.project));
        let dir = perusal_gitops::cache_dir(&data_dir.join("cache"), &norm);
        if !dir.exists() || head.is_empty() {
            return None;
        }
        // the review's own record first: the saved state may be older than what the app did since
        let saved = base_ref
            .map(String::from)
            .or_else(|| crate::remote_review::load_state(data_dir, key).map(|s| s.base_sha));
        let base =
            crate::remote_review::request_base(&dir, head, &saved.unwrap_or_default()).ok()?;
        Some(DiffIndex::new(&dir, &base, head))
    }

    /// Whether this index is of `base...head`, so a view can keep it (and the renames it read) while both stay.
    pub fn is_of(&self, base: &str, head: &str) -> bool {
        self.base == base && self.head == head
    }

    /// `None` when git could not compare the two revisions.
    fn read_renames(&self) -> Option<&[(String, String)]> {
        self.renames
            .get_or_init(|| perusal_gitops::try_renames(&self.repo, &self.base, &self.head).ok())
            .as_deref()
    }

    fn renames(&self) -> &[(String, String)] {
        self.read_renames().unwrap_or_default()
    }

    fn base_name<'a>(&'a self, path: &'a str) -> &'a str {
        self.renamed_from(path).unwrap_or(path)
    }

    /// Whether the revision has the file, whether or not its content can be read here.
    fn is_listed(&self, rev: &str, path: &str) -> bool {
        // the old name of a renamed file has no content of its own (see `base_text`)
        let gone = rev == self.base
            && self
                .renames()
                .iter()
                .any(|(old, new)| old == path && new != path);
        !gone
            && perusal_gitops::git(&self.repo, &["ls-tree", "--name-only", rev, "--", path])
                .is_ok_and(|listed| !listed.is_empty())
    }

    /// The name `path` had before this review's changes, when it was renamed.
    pub fn renamed_from(&self, path: &str) -> Option<&str> {
        let found = self.renames().iter().find(|(_, new)| new == path);
        found.map(|(old, _)| old.as_str())
    }

    /// The base content of the file the review calls `path`. A renamed file is read under its old name, and the old name
    /// itself has no base content any more (a new file there is a new file).
    fn base_text(&self, path: &str) -> Option<String> {
        match self.renamed_from(path) {
            Some(old) => perusal_gitops::show(&self.repo, &self.base, old),
            None if self.renames().iter().any(|(old, _)| old == path) => None,
            None => perusal_gitops::show(&self.repo, &self.base, path),
        }
    }

    /// The comment a host takes for these lines of `path`, with what it needs to find them: the old name of a renamed file,
    /// the old-side numbers, and both numbers of an unchanged end line.
    pub fn inline_comment(
        &self,
        path: &str,
        lines: (u32, u32),
        old_side: bool,
        body: String,
    ) -> InlineComment {
        let old = self.base_text(path).unwrap_or_default();
        let new = perusal_gitops::show(&self.repo, &self.head, path).unwrap_or_default();
        let (a, b) = lines;
        let (start_other, end_other) = if old_side {
            (
                perusal_diff::text::new_line_for_old(&old, &new, a),
                perusal_diff::text::new_line_for_old(&old, &new, b),
            )
        } else {
            (
                perusal_diff::text::old_line_for_new(&old, &new, a),
                perusal_diff::text::old_line_for_new(&old, &new, b),
            )
        };
        let end_pair = perusal_diff::text::diff_lines(&old, &new, usize::MAX / 2)
            .into_iter()
            .find(|l| if old_side { l.old_no } else { l.new_no } == Some(b))
            .filter(|l| l.kind == perusal_diff::text::Kind::Context)
            .and_then(|l| l.old_no.zip(l.new_no));
        InlineComment {
            path: path.into(),
            start_line: a,
            end_line: b,
            body,
            start_other,
            end_other,
            old_side,
            old_path: self.renamed_from(path).map(String::from),
            end_pair,
        }
    }

    /// The comment a host takes for `path` as a whole.
    pub fn file_comment(&self, path: &str, body: String) -> InlineComment {
        InlineComment::on_file(path, self.renamed_from(path).map(String::from), body)
    }

    /// The text of `path` on both sides, as a side-by-side view shows it (empty where the file does not exist).
    pub fn sides(&self, path: &str) -> (String, String) {
        let new = perusal_gitops::show(&self.repo, &self.head, path);
        (
            self.base_text(path).unwrap_or_default(),
            new.unwrap_or_default(),
        )
    }

    fn rows(&self, path: &str) -> std::cell::Ref<'_, Option<Rows>> {
        if !self.files.borrow().contains_key(path) {
            let old = self.base_text(path);
            let new = perusal_gitops::show(&self.repo, &self.head, path);
            if self.read_renames().is_none()
                || (old.is_none() && self.is_listed(&self.base, self.base_name(path)))
                || (new.is_none() && self.is_listed(&self.head, path))
            {
                self.unreadable.borrow_mut().insert(path.to_string());
            }
            let rows = if old == new && self.renamed_from(path).is_none() {
                None // unchanged (or absent on both sides): not part of the review
            } else {
                let mut r = Rows {
                    new: HashSet::new(),
                    old: HashSet::new(),
                };
                for l in perusal_diff::text::diff_lines(
                    old.as_deref().unwrap_or(""),
                    new.as_deref().unwrap_or(""),
                    CONTEXT,
                ) {
                    if let Some(n) = l.new_no {
                        r.new.insert(n);
                    }
                    if let Some(n) = l.old_no {
                        r.old.insert(n);
                    }
                }
                Some(r)
            };
            self.files.borrow_mut().insert(path.to_string(), rows);
        }
        std::cell::Ref::map(self.files.borrow(), |m| &m[path])
    }

    /// Whether the file changes in this review.
    pub fn has_file(&self, path: &str) -> bool {
        self.rows(path).is_some() || self.unreadable.borrow().contains(path)
    }

    /// The code a comment points at: `(line number, text)` for each anchored line, from the head (new side) or the base (old side).
    /// Empty when the file or the lines do not exist there.
    pub fn excerpt(&self, path: &str, lines: (u32, u32), old_side: bool) -> Vec<(u32, String)> {
        let text = if old_side {
            self.base_text(path)
        } else {
            perusal_gitops::show(&self.repo, &self.head, path)
        };
        let Some(text) = text else {
            return vec![];
        };
        text.lines()
            .enumerate()
            .map(|(i, l)| (i as u32 + 1, l.to_string()))
            .filter(|(n, _)| (lines.0..=lines.1).contains(n))
            .collect()
    }

    /// Judges an anchor. `lines: None` is a comment on the file as a whole.
    pub fn place(&self, path: &str, lines: Option<(u32, u32)>, old_side: bool) -> Placement {
        let rows = self.rows(path);
        // a file git cannot read here would make every line of it look outside the diff
        if self.unreadable.borrow().contains(path) {
            return Placement::Unknown;
        }
        let Some(rows) = rows.as_ref() else {
            return Placement::FileNotInDiff;
        };
        let Some((a, b)) = lines else {
            return Placement::Commentable;
        };
        let set = if old_side { &rows.old } else { &rows.new };
        if (a..=b).all(|n| set.contains(&n)) {
            Placement::Commentable
        } else {
            Placement::OutsideDiff
        }
    }
}

/// Shell-style match of a path against a glob: `*` and `?` stay inside one folder, `**` crosses folders. Without wildcards the
/// whole path must match.
pub fn glob_match(pattern: &str, path: &str) -> bool {
    fn go(p: &[u8], t: &[u8]) -> bool {
        match p.split_first() {
            None => t.is_empty(),
            Some((b'*', rest)) if rest.first() == Some(&b'*') => {
                let rest = &rest[1..];
                let rest = rest.strip_prefix(b"/").unwrap_or(rest);
                (0..=t.len()).any(|i| go(rest, &t[i..]))
            }
            Some((b'*', rest)) => {
                (0..=t.len()).any(|i| go(rest, &t[i..]) && !t[..i].contains(&b'/'))
            }
            Some((b'?', rest)) => !t.is_empty() && t[0] != b'/' && go(rest, &t[1..]),
            Some((c, rest)) => t.first() == Some(c) && go(rest, &t[1..]),
        }
    }
    go(pattern.as_bytes(), path.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_parse_as_one_line_or_a_real_range() {
        assert_eq!(parse_lines("44"), Ok((44, 44)));
        assert_eq!(parse_lines("88-92"), Ok((88, 92)));
        assert!(
            parse_lines("0").is_err() && parse_lines("a").is_err() && parse_lines("5-3").is_err()
        );
        assert!(parse_lines("3-").is_err() && parse_lines("").is_err());
    }

    #[test]
    fn suggestions_become_a_fenced_block_after_the_text() {
        assert_eq!(
            with_suggestion("Simplify.", "let x = y;\n"),
            "Simplify.\n\n```suggestion\nlet x = y;\n```"
        );
        assert_eq!(with_suggestion("", "a"), "```suggestion\na\n```");
        // the replacement may contain a fence: the block uses a longer one
        assert_eq!(
            with_suggestion("t", "```x```"),
            "t\n\n````suggestion\n```x```\n````"
        );
    }

    #[test]
    fn import_reads_ranges_sides_and_severities() {
        let d = parse_import(
            r#"[{"path":"a.rs","start_line":4,"end_line":6,"body":"x","severity":"major"},
               {"path":"a.rs","start_line":9,"body":"y","old_side":true},
               {"body":"general"}]"#,
            true,
        )
        .unwrap();
        assert_eq!(d.len(), 3);
        assert_eq!(
            (d[0].lines, d[0].body.as_str(), d[0].ai),
            (Some((4, 6)), "[major] x", true)
        );
        assert_eq!((d[1].lines, d[1].old_side), (Some((9, 9)), true));
        assert_eq!((d[2].file.clone(), d[2].lines), (None, None));
    }

    #[test]
    fn one_bad_item_rejects_the_batch_and_names_it() {
        let cases = [
            (
                r#"[{"body":"ok"},{"path":"a","start_line":3,"end_line":2,"body":"x"}]"#,
                1,
                "before",
            ),
            (r#"[{"path":"a","body":""}]"#, 0, "body"),
            (
                r#"[{"path":"a","body":"x","severity":"huge"}]"#,
                0,
                "severity 'huge'",
            ),
            (
                r#"[{"path":"a","start_line":0,"body":"x"}]"#,
                0,
                "start_line",
            ),
            (r#"[{"start_line":3,"body":"x"}]"#, 0, "path"),
            (
                r#"[{"path":"a","body":"x","old_side":"yes"}]"#,
                0,
                "old_side",
            ),
            (r#"[{"body":"ok"},{"body":"ok"},7]"#, 2, "object"),
        ];
        for (json, index, word) in cases {
            let e = parse_import(json, false).unwrap_err();
            assert_eq!(e.index, Some(index), "{json}");
            assert!(e.message.contains(word), "{json}: {}", e.message);
        }
        let e = parse_import("{}", false).unwrap_err();
        assert_eq!(e.index, None);
        assert!(parse_import("not json", false).unwrap_err().index.is_none());
    }

    #[test]
    fn globs_cross_folders_only_with_two_stars() {
        assert!(glob_match("src/*.rs", "src/a.rs") && !glob_match("src/*.rs", "src/x/a.rs"));
        assert!(glob_match("src/**/*.rs", "src/x/y/a.rs") && glob_match("**/a.rs", "a.rs"));
        assert!(glob_match("src/a.?s", "src/a.rs") && glob_match("src/a.rs", "src/a.rs"));
        assert!(!glob_match("src/a", "src/a.rs"));
    }

    fn repo_with_change() -> (std::path::PathBuf, String) {
        let d = std::env::temp_dir().join(format!(
            "perusal-drafts-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let git = |a: &[&str]| {
            let o = std::process::Command::new("git")
                .args(["-c", "user.name=t", "-c", "user.email=t@e.x"])
                .args(a)
                .current_dir(&d)
                .output()
                .unwrap();
            assert!(o.status.success(), "{a:?}");
        };
        git(&["init", "-q", "-b", "main"]);
        let body: String = (1..=30).map(|i| format!("line {i}\n")).collect();
        std::fs::write(d.join("a.txt"), &body).unwrap();
        std::fs::write(d.join("same.txt"), "x\n").unwrap();
        git(&["add", "-A"]);
        git(&["commit", "-q", "-m", "base"]);
        git(&["checkout", "-q", "-b", "feature"]);
        std::fs::write(d.join("a.txt"), body.replace("line 10\n", "changed 10\n")).unwrap();
        git(&["commit", "-qam", "change"]);
        let base = perusal_gitops::git(&d, &["rev-parse", "main"]).unwrap();
        (d, base)
    }

    #[test]
    fn placement_follows_the_rows_of_the_diff() {
        let (d, base) = repo_with_change();
        let ix = DiffIndex::new(&d, &base, "feature");
        // line 10 changed, with 3 lines of context on each side: 7..=13 on both sides
        assert_eq!(
            ix.place("a.txt", Some((10, 10)), false),
            Placement::Commentable
        );
        assert_eq!(
            ix.place("a.txt", Some((7, 13)), false),
            Placement::Commentable
        );
        assert_eq!(
            ix.place("a.txt", Some((10, 10)), true),
            Placement::Commentable
        );
        assert_eq!(
            ix.place("a.txt", Some((12, 20)), false),
            Placement::OutsideDiff,
            "a range must be inside the diff entirely"
        );
        assert_eq!(
            ix.place("a.txt", Some((30, 30)), false),
            Placement::OutsideDiff
        );
        assert_eq!(ix.place("a.txt", None, false), Placement::Commentable);
        assert_eq!(
            ix.place("same.txt", Some((1, 1)), false),
            Placement::FileNotInDiff
        );
        assert_eq!(
            ix.place("nope.txt", Some((1, 1)), false),
            Placement::FileNotInDiff
        );
        assert!(ix.has_file("a.txt") && !ix.has_file("same.txt"));
        assert_eq!(
            ix.excerpt("a.txt", (10, 11), false),
            vec![(10, "changed 10".to_string()), (11, "line 11".to_string())]
        );
        assert_eq!(
            ix.excerpt("a.txt", (10, 10), true),
            vec![(10, "line 10".to_string())]
        );
        let _ = std::fs::remove_dir_all(d);
    }
}
