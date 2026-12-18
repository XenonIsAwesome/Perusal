//! Finishing a review: the verdict rules, the preflight counts, and the local-branch submit.
//!
//! A local branch has no host to post to, so submitting it means: write the Markdown export (the same text the desktop app's
//! "Finish review" writes for a local review), delete the drafts unless asked to keep them, and mark the review `submitted`.
//! New work (a draft, a viewed mark) reopens it, which is `Store`'s rule, not repeated here. A remote request posts through
//! [`crate::submit_review`] instead.
//!
//! Order matters for "a review is never lost": the export is handed to the caller's `write` first, and the drafts are deleted only
//! after it succeeded.
use crate::{DiffIndex, Error, Placement, Result};
use perusal_core::store::{Draft, Store};

pub use perusal_providers::Verdict;

/// `comment`, `approve` or `request-changes` (the spelling of `--verdict`).
pub fn parse_verdict(s: &str) -> Result<Verdict> {
    match s {
        "comment" => Ok(Verdict::Comment),
        "approve" => Ok(Verdict::Approve),
        "request-changes" => Ok(Verdict::RequestChanges),
        other => Err(Error::InvalidInput(format!(
            "'{other}' is not a verdict; use comment, approve or request-changes"
        ))),
    }
}

pub fn verdict_name(v: Verdict) -> &'static str {
    match v {
        Verdict::Comment => "comment",
        Verdict::Approve => "approve",
        Verdict::RequestChanges => "request-changes",
    }
}

/// The rules of `guide submit`: a comment needs a summary or at least one draft, request-changes needs a summary, approve needs nothing.
/// `comments` is the number of drafts that would be sent (every kind: inline, general and folded ones).
pub fn check_verdict(verdict: Verdict, summary: &str, comments: usize) -> Result<()> {
    let has_summary = !summary.trim().is_empty();
    match verdict {
        Verdict::Comment if !has_summary && comments == 0 => Err(Error::InvalidInput(
            "a comment review needs a summary or at least one draft comment (add --summary, or choose --verdict approve)".into(),
        )),
        Verdict::RequestChanges if !has_summary => Err(Error::InvalidInput(
            "request-changes needs a summary that says what to change (add --summary)".into(),
        )),
        _ => Ok(()),
    }
}

/// How the drafts of a review would be sent, by the same rules the desktop app uses when it builds a submission.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DraftCounts {
    pub total: usize,
    /// Comments on lines of the diff (and every old-side comment): they go inline.
    pub inline: usize,
    /// Comments without a file.
    pub general: usize,
    /// Comments whose file or lines are not part of the diff: a host refuses them inline, so they join the summary.
    pub folded: usize,
    /// How many of `total` were written by an AI agent.
    pub ai: usize,
}

/// Classifies drafts. Without a diff to judge against (`None`) a commented line counts as inline.
pub fn count_drafts(drafts: &[Draft], diff: Option<&DiffIndex>) -> DraftCounts {
    let mut c = DraftCounts {
        total: drafts.len(),
        ..DraftCounts::default()
    };
    for d in drafts {
        if d.ai {
            c.ai += 1;
        }
        match (&d.file, d.start_line) {
            (None, _) => c.general += 1,
            // a comment on a file as a whole has no line to anchor: the app folds it into the summary
            (Some(_), None) => c.folded += 1,
            (Some(_), Some(_)) if d.old_side => c.inline += 1,
            (Some(f), Some(a)) => {
                let lines = Some((a, d.end_line.unwrap_or(a)));
                match diff.map(|ix| ix.place(f, lines, false)) {
                    Some(Placement::OutsideDiff | Placement::FileNotInDiff) => c.folded += 1,
                    _ => c.inline += 1,
                }
            }
        }
    }
    c
}

/// One preflight check: `ok`, `n/a` (it does not apply to this kind of review) or `warn` (reported, never blocks).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Check {
    pub status: &'static str,
    pub detail: String,
}

/// What `submit` looks at before it does anything (and all that `--dry-run` does).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Preflight {
    /// The pinned head is still the host's head. A local review follows its branch, so there is nothing to compare: `n/a`.
    pub head_current: Check,
    pub drafts: DraftCounts,
    pub viewed: u32,
    pub files: u32,
}

impl Preflight {
    /// The progress warning, or `None` when every file is viewed. It never blocks.
    pub fn progress_warning(&self) -> Option<String> {
        (self.viewed < self.files)
            .then(|| format!("{} of {} files viewed", self.viewed, self.files))
    }
}

fn db(e: impl std::fmt::Display) -> Error {
    Error::Internal(format!("database: {e}"))
}

/// The preflight of a local review.
pub fn preflight_local(store: &Store, review: i64, diff: Option<&DiffIndex>) -> Result<Preflight> {
    let drafts = store.drafts(review).map_err(db)?;
    let (viewed, files) = store.progress(review).map_err(db)?;
    Ok(Preflight {
        head_current: Check {
            status: "n/a",
            detail: "a local review follows its branch".into(),
        },
        drafts: count_drafts(&drafts, diff),
        viewed,
        files,
    })
}

/// What a local submit did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Submitted {
    /// The export, exactly what was handed to `write`.
    pub markdown: String,
    pub counts: DraftCounts,
    /// Drafts removed from the database (0 with `keep_drafts`).
    pub deleted: usize,
}

/// Submits a local review: validates the verdict, passes the Markdown export to `write`, then deletes the drafts (unless
/// `keep_drafts`) and marks the review `submitted`. When `write` fails nothing is changed: the drafts and the state stay as they were.
pub fn submit_local(
    store: &Store,
    review: i64,
    diff: Option<&DiffIndex>,
    verdict: Verdict,
    summary: &str,
    keep_drafts: bool,
    write: &mut dyn FnMut(&str) -> Result<()>,
) -> Result<Submitted> {
    let drafts = store.drafts(review).map_err(db)?;
    check_verdict(verdict, summary, drafts.len())?;
    let counts = count_drafts(&drafts, diff);
    let markdown = store.export_markdown(review).map_err(db)?;
    write(&markdown)?;
    let deleted = if keep_drafts {
        0
    } else {
        store
            .delete_drafts(review, perusal_core::store::DraftScope::All)
            .map_err(db)?
    };
    store.set_state(review, "submitted").map_err(db)?;
    Ok(Submitted {
        markdown,
        counts,
        deleted,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draft(file: Option<&str>, lines: Option<(u32, u32)>, old: bool, ai: bool) -> Draft {
        Draft {
            id: 1,
            file: file.map(String::from),
            start_line: lines.map(|l| l.0),
            end_line: lines.map(|l| l.1),
            body: "b".into(),
            ai,
            old_side: old,
            stale: false,
        }
    }

    #[test]
    fn verdict_table() {
        use Verdict::*;
        // comment: a summary or at least one comment
        assert!(check_verdict(Comment, "", 0).is_err());
        assert!(check_verdict(Comment, "   \n", 0).is_err());
        assert!(check_verdict(Comment, "s", 0).is_ok());
        assert!(check_verdict(Comment, "", 1).is_ok());
        // request-changes: a summary, comments alone are not enough
        assert!(check_verdict(RequestChanges, "", 3).is_err());
        assert!(check_verdict(RequestChanges, "fix it", 0).is_ok());
        // approve: nothing
        assert!(check_verdict(Approve, "", 0).is_ok());
        let e = check_verdict(RequestChanges, "", 0).unwrap_err();
        assert_eq!(e.kind(), crate::ErrorKind::InvalidInput);
    }

    #[test]
    fn verdict_names_round_trip() {
        for n in ["comment", "approve", "request-changes"] {
            assert_eq!(verdict_name(parse_verdict(n).unwrap()), n);
        }
        assert!(parse_verdict("lgtm").is_err());
    }

    #[test]
    fn counts_without_a_diff_call_every_anchored_comment_inline() {
        let ds = [
            draft(None, None, false, false),
            draft(Some("a"), Some((3, 4)), false, true),
            draft(Some("a"), Some((9, 9)), true, false),
            draft(Some("a"), None, false, false),
        ];
        let c = count_drafts(&ds, None);
        assert_eq!(
            c,
            DraftCounts {
                total: 4,
                inline: 2,
                general: 1,
                folded: 1, // the whole-file comment has no line to anchor
                ai: 1
            }
        );
    }

    fn git(dir: &std::path::Path, args: &[&str]) {
        let ok = std::process::Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
            .args(args)
            .current_dir(dir)
            .status()
            .unwrap()
            .success();
        assert!(ok, "git {args:?}");
    }

    /// `a.txt` (30 lines) changes at line 10 on `feature`: the diff rows are lines 7-13.
    fn repo() -> (tempfile::TempDir, DiffIndex) {
        let d = tempfile::tempdir().unwrap();
        git(d.path(), &["init", "-q", "-b", "main"]);
        let body: String = (1..=30).map(|i| format!("line {i}\n")).collect();
        std::fs::write(d.path().join("a.txt"), &body).unwrap();
        git(d.path(), &["add", "-A"]);
        git(d.path(), &["commit", "-qm", "base"]);
        git(d.path(), &["checkout", "-qb", "feature"]);
        std::fs::write(
            d.path().join("a.txt"),
            body.replace("line 10\n", "changed\n"),
        )
        .unwrap();
        git(d.path(), &["commit", "-qam", "change"]);
        let ix = DiffIndex::new(d.path(), "main", "feature");
        (d, ix)
    }

    #[test]
    fn a_line_outside_the_diff_is_counted_as_folded() {
        let (_d, ix) = repo();
        let ds = [
            draft(Some("a.txt"), Some((8, 12)), false, false), // in the diff
            draft(Some("a.txt"), Some((20, 20)), false, false), // outside
            draft(Some("a.txt"), Some((12, 20)), false, false), // a range that sticks out
            draft(Some("gone.txt"), Some((1, 1)), false, false), // file not in the review
            draft(Some("a.txt"), Some((20, 20)), true, false), // old side is never folded
            draft(None, None, false, false),
        ];
        let c = count_drafts(&ds, Some(&ix));
        assert_eq!((c.inline, c.folded, c.general, c.total), (2, 3, 1, 6));
    }

    fn review() -> (Store, i64) {
        let s = Store::memory().unwrap();
        let r = s.open_review("local:/x#f", "T", "f", 4).unwrap();
        (s, r)
    }

    #[test]
    fn preflight_counts_drafts_and_reports_progress_without_blocking() {
        let (s, r) = review();
        s.add_draft(r, None, None, "general", false).unwrap();
        s.add_draft(r, Some("a"), Some((1, 1)), "inline", true)
            .unwrap();
        s.set_viewed(r, "a", true).unwrap();
        let p = preflight_local(&s, r, None).unwrap();
        assert_eq!(p.head_current.status, "n/a");
        assert_eq!(
            (
                p.drafts.total,
                p.drafts.general,
                p.drafts.inline,
                p.drafts.ai
            ),
            (2, 1, 1, 1)
        );
        assert_eq!((p.viewed, p.files), (1, 4));
        assert_eq!(p.progress_warning().unwrap(), "1 of 4 files viewed");
        for f in ["b", "c", "d"] {
            s.set_viewed(r, f, true).unwrap();
        }
        assert!(preflight_local(&s, r, None)
            .unwrap()
            .progress_warning()
            .is_none());
    }

    #[test]
    fn submit_exports_deletes_the_drafts_and_marks_submitted_and_new_work_reopens() {
        let (s, r) = review();
        s.add_draft(r, Some("a.rs"), Some((3, 4)), "first", false)
            .unwrap();
        s.add_draft(r, None, None, "second", true).unwrap();
        let before = s.export_markdown(r).unwrap();
        let mut got = String::new();
        let done = submit_local(&s, r, None, Verdict::Comment, "", false, &mut |md| {
            got = md.to_string();
            Ok(())
        })
        .unwrap();
        assert_eq!(
            got, before,
            "the export is the app's export of the same drafts"
        );
        assert_eq!(done.markdown, before);
        assert_eq!((done.deleted, done.counts.total), (2, 2));
        assert!(s.drafts(r).unwrap().is_empty());
        assert_eq!(s.recent_rows().unwrap()[0].state, "submitted");
        // new work reopens it
        s.add_draft(r, None, None, "later", false).unwrap();
        assert_eq!(s.recent_rows().unwrap()[0].state, "open");
    }

    #[test]
    fn keep_drafts_leaves_them_in_place() {
        let (s, r) = review();
        s.add_draft(r, None, None, "x", false).unwrap();
        let done = submit_local(&s, r, None, Verdict::Approve, "", true, &mut |_| Ok(())).unwrap();
        assert_eq!(done.deleted, 0);
        assert_eq!(s.drafts(r).unwrap().len(), 1);
        assert_eq!(s.recent_rows().unwrap()[0].state, "submitted");
    }

    #[test]
    fn a_failed_write_or_a_bad_verdict_changes_nothing() {
        let (s, r) = review();
        s.add_draft(r, None, None, "x", false).unwrap();
        let e = submit_local(&s, r, None, Verdict::Comment, "", false, &mut |_| {
            Err(Error::Internal("disk full".into()))
        })
        .unwrap_err();
        assert_eq!(e.message(), "disk full");
        assert_eq!(s.drafts(r).unwrap().len(), 1);
        assert_eq!(s.recent_rows().unwrap()[0].state, "open");
        let e = submit_local(&s, r, None, Verdict::RequestChanges, "", false, &mut |_| {
            panic!("must not write")
        })
        .unwrap_err();
        assert_eq!(e.kind(), crate::ErrorKind::InvalidInput);
        assert_eq!(s.drafts(r).unwrap().len(), 1);
    }
}
