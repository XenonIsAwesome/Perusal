//! Finishing a review: the verdict rules, the preflight counts, and the local-branch submit.
//!
//! A local branch has no host to post to, so submitting it means: write the Markdown export (the same text the desktop app's
//! "Finish review" writes for a local review), delete the drafts unless asked to keep them, and mark the review `submitted`.
//! New work (a draft, a viewed mark) reopens it, which is `Store`'s rule, not repeated here.
//!
//! A remote request goes through [`preflight_remote`] (which changes nothing) and, once the caller has a yes from the user,
//! [`submit_remote`]. The posting itself is [`crate::submit_review`]: one review call on GitHub, draft notes and a bulk publish
//! on GitLab. Drafts are deleted only for what the host accepted.
//!
//! Order matters for "a review is never lost": the export is handed to the caller's `write` first, and the drafts are deleted only
//! after it succeeded.
use crate::{accounts, threads, DiffIndex, Error, Placement, Result};
use perusal_core::store::{Draft, Store};
use perusal_providers::{InlineComment, Kind, MrRef, NewComment, Submission};
use std::path::Path;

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
    /// Comments on lines of the diff: they go inline.
    pub inline: usize,
    /// Comments without a file.
    pub general: usize,
    /// Comments whose file or lines are not part of the diff: a host refuses them inline, so they join the summary.
    pub folded: usize,
    /// How many of `total` were written by an AI agent.
    pub ai: usize,
}

/// Where one draft goes in a submission.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Slot {
    Inline,
    General,
    Folded,
}

/// A host refuses inline comments on lines outside the diff, so those join the summary; so do comments on a whole file and
/// stale ones (their lines are gone, and posting them inline could point at unrelated code).
fn slot(d: &Draft, diff: Option<&DiffIndex>) -> Slot {
    match (&d.file, d.start_line) {
        (None, _) => Slot::General,
        (Some(_), None) => Slot::Folded,
        (Some(_), Some(_)) if d.stale => Slot::Folded,
        (Some(f), Some(a)) if d.old_side => {
            let lines = (a, d.end_line.unwrap_or(a));
            match diff {
                Some(ix) if ix.refuses_old(f, lines) => Slot::Folded,
                _ => Slot::Inline,
            }
        }
        (Some(f), Some(a)) => {
            let lines = Some((a, d.end_line.unwrap_or(a)));
            match diff.map(|ix| ix.place(f, lines, false)) {
                Some(Placement::OutsideDiff | Placement::FileNotInDiff) => Slot::Folded,
                _ => Slot::Inline,
            }
        }
    }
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
        match slot(d, diff) {
            Slot::Inline => c.inline += 1,
            Slot::General => c.general += 1,
            Slot::Folded => c.folded += 1,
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
    /// The pinned head is still the host's head. A local review has no host, so there is nothing to compare: `n/a`.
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
            detail: "a local review has no host to compare with".into(),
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

// ---- remote

/// The drafts of a review turned into what the host takes.
#[derive(Debug, Clone)]
pub struct Built {
    /// `summary` carries the folded comments; `general` is one entry per general draft, in `general_ids` order.
    pub submission: Submission,
    pub general_ids: Vec<i64>,
    /// Drafts that travel with the review itself (inline and folded).
    pub review_ids: Vec<i64>,
}

fn place(file: &str, d: &Draft) -> String {
    let side = if d.old_side { " (old)" } else { "" };
    match (d.start_line, d.end_line) {
        (Some(a), Some(b)) if b != a => format!("{file}:{a}-{b}{side}"),
        (Some(a), _) => format!("{file}:{a}{side}"),
        _ => file.to_string(),
    }
}

/// Builds the submission from the drafts, against the code at `head` (`repo`, `base`). The same rules as [`count_drafts`].
pub fn build_submission(
    drafts: &[Draft],
    (repo, base, head): (&Path, &str, &str),
    verdict: Verdict,
    summary: &str,
) -> Built {
    let ix = DiffIndex::new(repo, base, head);
    let mut body = summary.trim().to_string();
    let (mut comments, mut general, mut general_ids, mut review_ids) =
        (vec![], vec![], vec![], vec![]);
    for d in drafts {
        match slot(d, Some(&ix)) {
            Slot::General => {
                general.push(d.body.clone());
                general_ids.push(d.id);
            }
            Slot::Folded => {
                let file = d.file.as_deref().unwrap_or_default();
                body.push_str(&format!("\n\n**{}**: {}", place(file, d), d.body));
                review_ids.push(d.id);
            }
            Slot::Inline => {
                let file = d.file.clone().unwrap_or_default();
                let a = d.start_line.unwrap_or(1);
                let b = d.end_line.unwrap_or(a);
                let (start_old, end_old) = if d.old_side {
                    (a, b)
                } else {
                    let show =
                        |rev: &str| perusal_gitops::show(repo, rev, &file).unwrap_or_default();
                    let (old, new) = (show(base), show(head));
                    (
                        perusal_diff::text::old_line_for_new(&old, &new, a),
                        perusal_diff::text::old_line_for_new(&old, &new, b),
                    )
                };
                comments.push(InlineComment {
                    path: file,
                    start_line: a,
                    end_line: b,
                    body: d.body.clone(),
                    start_old,
                    end_old,
                    old_side: d.old_side, old_path: None, end_pair: None,
                });
                review_ids.push(d.id);
            }
        }
    }
    Built {
        submission: Submission {
            head_sha: head.into(),
            summary: body.trim().to_string(),
            verdict,
            comments,
            general,
        },
        general_ids,
        review_ids,
    }
}

/// What the remote preflight found. It passes or it is an error, except for the progress warning.
#[derive(Debug, Clone)]
pub struct RemotePreflight {
    pub checks: Preflight,
    pub token: Check,
    pub own_pr: Check,
    /// The login the review would be posted as.
    pub user: String,
}

fn kind_word(kind: Kind) -> &'static str {
    match kind {
        Kind::GitHub => "github",
        Kind::GitLab => "gitlab",
    }
}

/// Verdict rules that depend on the host, checked before the network.
pub fn check_host_verdict(kind: Kind, verdict: Verdict) -> Result<()> {
    if kind == Kind::GitLab && verdict == Verdict::RequestChanges {
        return Err(Error::InvalidInput(
            "GitLab has no request-changes verdict; use comment or approve".into(),
        ));
    }
    Ok(())
}

/// The preflight of a remote review: the pinned head is still the host's, the token can write, the verdict is allowed on your
/// own request, and how the drafts would be sent. Reads only.
pub fn preflight_remote(
    store: &Store,
    review: i64,
    mr: &MrRef,
    (repo, base, head): (&Path, &str, &str),
    verdict: Verdict,
) -> Result<RemotePreflight> {
    check_host_verdict(mr.kind, verdict)?;
    let token = accounts::require_token(&mr.host)?;
    perusal_gitops::set_auth(&mr.host, &token);
    let kind = kind_word(mr.kind);
    let probe = accounts::probe(&mr.host, kind, &token)?;
    // `public_repo` can write to public repositories; the host refuses the rest itself
    let public_only = mr.kind == Kind::GitHub
        && probe
            .scopes
            .as_ref()
            .is_some_and(|s| s.iter().any(|s| s == "public_repo"));
    if probe.enough(kind) == Some(false) && !public_only {
        return Err(accounts::weak_token(
            &mr.host,
            kind,
            probe.scopes.as_deref().unwrap_or_default(),
        ));
    }
    let token_check = Check {
        status: "ok",
        detail: match probe.scopes {
            Some(_) => "it has write access".into(),
            None => "the host does not report its scopes".into(),
        },
    };
    let info = crate::remote_review::peek(mr)?.0;
    if info.head_sha != head {
        return Err(head_moved(head, &info.head_sha));
    }
    let own = !probe.user.is_empty() && info.author.eq_ignore_ascii_case(&probe.user);
    if own && mr.kind == Kind::GitHub && verdict != Verdict::Comment {
        return Err(Error::HostRefused(format!(
            "GitHub does not let you {} your own pull request",
            verdict_name(verdict)
        )));
    }
    let drafts = store.drafts(review).map_err(db)?;
    let (viewed, files) = store.progress(review).map_err(db)?;
    let diff = DiffIndex::new(repo, base, head);
    Ok(RemotePreflight {
        checks: Preflight {
            head_current: Check {
                status: "ok",
                detail: "the pinned head is the host's head".into(),
            },
            drafts: count_drafts(&drafts, Some(&diff)),
            viewed,
            files,
        },
        token: token_check,
        own_pr: Check {
            status: if own { "warn" } else { "ok" },
            detail: if own {
                "this is your own request".into()
            } else {
                "not your own request".into()
            },
        },
        user: probe.user,
    })
}

fn head_moved(pinned: &str, host: &str) -> Error {
    let short = |s: &str| s.chars().take(7).collect::<String>();
    Error::HeadMoved(format!(
        "the request moved to {} and the review is pinned to {}; nothing was posted",
        short(host),
        short(pinned)
    ))
}

/// What a remote submit did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Posted {
    pub counts: DraftCounts,
    pub deleted: usize,
}

fn delete_ids(store: &Store, review: i64, ids: &[i64]) -> Result<usize> {
    let mut n = 0;
    for &id in ids {
        n += usize::from(store.delete_draft_in(review, id).map_err(db)?);
    }
    Ok(n)
}

/// Removes what the host accepted (unless `keep`) and marks the review `submitted`. Returns how many drafts went.
fn settle(store: &Store, review: i64, ids: &[i64], keep: bool) -> Result<usize> {
    let deleted = if keep {
        0
    } else {
        delete_ids(store, review, ids)?
    };
    store.set_state(review, "submitted").map_err(db)?;
    Ok(deleted)
}

fn drafts_note(keep: bool) -> &'static str {
    if keep {
        "You kept the drafts (--keep-drafts): delete them now, or a later submit posts them again."
    } else {
        "The local drafts that were posted have been deleted."
    }
}

/// Posts the review. **It posts as the user: ask for a yes before calling it.** The head is checked again (the user may have
/// sat at the prompt). On GitHub the review is one call and each general comment is its own conversation comment after it; on
/// GitLab everything is published at once, or nothing. When the host took only part (GitLab's approval, a GitHub general
/// comment) the posted drafts are deleted and the error says not to submit again.
pub fn submit_remote(
    store: &Store,
    review: i64,
    mr: &MrRef,
    code: (&Path, &str, &str),
    verdict: Verdict,
    summary: &str,
    keep_drafts: bool,
) -> Result<Posted> {
    let drafts = store.drafts(review).map_err(db)?;
    check_verdict(verdict, summary, drafts.len())?;
    check_host_verdict(mr.kind, verdict)?;
    perusal_gitops::set_auth(&mr.host, &accounts::require_token(&mr.host)?);
    let head = code.2;
    let host_head = crate::remote_review::peek(mr)?.0.head_sha;
    if host_head != head {
        return Err(head_moved(head, &host_head));
    }
    let diff = DiffIndex::new(code.0, code.1, head);
    let counts = count_drafts(&drafts, Some(&diff));
    let built = build_submission(&drafts, code, verdict, summary);
    let all: Vec<i64> = drafts.iter().map(|d| d.id).collect();
    let deleted = match mr.kind {
        Kind::GitLab => match crate::submit_review(mr, &built.submission) {
            Ok(()) => settle(store, review, &all, keep_drafts)?,
            Err(Error::ApprovalRefused(m)) => {
                let s = &built.submission;
                // an approval with nothing to publish posted nothing
                if s.summary.is_empty() && s.comments.is_empty() && s.general.is_empty() {
                    return Err(Error::HostRefused(
                        "GitLab refused the approval (you may be the author, have approved already, or not be an eligible approver); nothing was posted".into(),
                    ));
                }
                settle(store, review, &all, keep_drafts)?;
                return Err(Error::ApprovalRefused(format!(
                    "{m} {}",
                    drafts_note(keep_drafts)
                )));
            }
            Err(e) => return Err(e),
        },
        Kind::GitHub => {
            submit_github(store, review, mr, &built, keep_drafts)?;
            settle(store, review, &all, keep_drafts)?
        }
    };
    Ok(Posted { counts, deleted })
}

fn submit_github(store: &Store, review: i64, mr: &MrRef, built: &Built, keep: bool) -> Result<()> {
    let mut one = built.submission.clone();
    let general = std::mem::take(&mut one.general);
    // GitHub refuses an empty comment review, so general comments alone go without one
    let has_review =
        one.verdict != Verdict::Comment || !one.summary.is_empty() || !one.comments.is_empty();
    if has_review {
        crate::submit_review(mr, &one)?;
    }
    for (i, body) in general.into_iter().enumerate() {
        let posted = threads::post(mr, &one.head_sha, &NewComment::General(body));
        let Err(e) = posted else { continue };
        if !has_review && i == 0 {
            return Err(e);
        }
        let mut done = built.general_ids[..i].to_vec();
        if has_review {
            done.extend(&built.review_ids);
        }
        if !keep {
            delete_ids(store, review, &done)?;
        }
        return Err(Error::HostRefused(format!(
            "part of the review is posted, then a general comment failed: {e}. Do not submit again, it would post twice. {} The unposted general comments are still drafts: post them with `comment publish`.",
            drafts_note(keep)
        )));
    }
    Ok(())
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
            draft(Some("a.txt"), Some((20, 20)), true, false), // old side, outside
            draft(Some("a.txt"), Some((10, 10)), true, false), // old side, the removed line
            draft(Some("new-name"), Some((3, 3)), true, false), // no file at the base: a rename, left to the host
            draft(None, None, false, false),
        ];
        let c = count_drafts(&ds, Some(&ix));
        assert_eq!((c.inline, c.folded, c.general, c.total), (3, 4, 1, 8));
    }

    #[test]
    fn a_submission_folds_what_the_diff_does_not_cover() {
        let (d, _ix) = repo();
        let mut ds = vec![
            draft(Some("a.txt"), Some((10, 10)), false, false),
            draft(Some("a.txt"), Some((20, 22)), false, false),
            draft(Some("a.txt"), None, false, false),
            draft(None, None, false, false),
            draft(Some("a.txt"), Some((10, 10)), false, false),
        ];
        ds[4].stale = true;
        for (i, x) in ds.iter_mut().enumerate() {
            x.id = i as i64 + 1;
        }
        let b = build_submission(
            &ds,
            (d.path(), "main", "feature"),
            Verdict::Comment,
            " Top. ",
        );
        let s = &b.submission;
        assert_eq!(s.comments.len(), 1);
        assert_eq!(
            (s.comments[0].start_line, s.comments[0].start_old),
            (10, 11)
        );
        assert_eq!(
            s.summary,
            "Top.\n\n**a.txt:20-22**: b\n\n**a.txt**: b\n\n**a.txt:10**: b"
        );
        assert_eq!(
            (s.general.len(), b.general_ids, b.review_ids),
            (1, vec![4], vec![1, 2, 3, 5])
        );
    }

    #[test]
    fn a_submission_folds_an_old_side_line_outside_the_diff() {
        let (d, _ix) = repo();
        let mut ds = vec![
            draft(Some("a.txt"), Some((10, 10)), true, false),
            draft(Some("a.txt"), Some((20, 20)), true, false),
        ];
        ds[1].id = 2;
        let b = build_submission(&ds, (d.path(), "main", "feature"), Verdict::Comment, "");
        assert_eq!(b.submission.comments.len(), 1);
        assert_eq!(b.submission.comments[0].start_line, 10);
        assert_eq!(b.submission.summary, "**a.txt:20 (old)**: b");
    }

    /// `a.txt` (30 lines) becomes `b.txt` with a line added at the top and line 10 changed; `same.txt` is only renamed.
    fn renamed_repo() -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        git(d.path(), &["init", "-q", "-b", "main"]);
        let body: String = (1..=30).map(|i| format!("line {i}\n")).collect();
        let same: String = (1..=30).map(|i| format!("same {i}\n")).collect();
        std::fs::write(d.path().join("a.txt"), &body).unwrap();
        std::fs::write(d.path().join("same.txt"), same).unwrap();
        git(d.path(), &["add", "-A"]);
        git(d.path(), &["commit", "-qm", "base"]);
        git(d.path(), &["checkout", "-qb", "feature"]);
        git(d.path(), &["mv", "a.txt", "b.txt"]);
        git(d.path(), &["mv", "same.txt", "moved.txt"]);
        let new = format!("top\n{}", body.replace("line 10\n", "changed\n"));
        std::fs::write(d.path().join("b.txt"), new).unwrap();
        git(d.path(), &["commit", "-qam", "rename"]);
        d
    }

    #[test]
    fn a_renamed_file_is_compared_with_its_old_name() {
        use crate::Placement::{Commentable, FileNotInDiff, OutsideDiff};
        let d = renamed_repo();
        let ix = DiffIndex::new(d.path(), "main", "feature");
        assert_eq!(ix.place("b.txt", Some((11, 11)), false), Commentable); // the changed line
        assert_eq!(ix.place("b.txt", Some((25, 25)), false), OutsideDiff);
        assert_eq!(ix.place("b.txt", Some((10, 10)), true), Commentable); // the removed line
        assert_eq!(ix.place("b.txt", Some((25, 25)), true), OutsideDiff);
        assert_eq!(ix.excerpt("b.txt", (10, 10), true), [(10, "line 10".to_string())]);
        // the old name is not a path of the review
        assert_eq!(ix.place("a.txt", Some((10, 10)), true), FileNotInDiff);
        // a pure rename is part of the review and has no lines to comment on
        assert!(ix.has_file("moved.txt"));
        assert_eq!(ix.place("moved.txt", Some((5, 5)), false), OutsideDiff);
    }

    #[test]
    fn a_submission_of_a_renamed_file_names_both_paths_and_pairs_unchanged_lines() {
        let d = renamed_repo();
        let mut ds = vec![
            draft(Some("b.txt"), Some((11, 11)), false, false), // added
            draft(Some("b.txt"), Some((12, 12)), false, false), // unchanged
            draft(Some("b.txt"), Some((10, 10)), true, false),  // removed
            draft(Some("b.txt"), Some((9, 9)), true, false),    // unchanged, old side
            draft(Some("b.txt"), Some((25, 25)), false, false), // outside the diff
        ];
        for (i, x) in ds.iter_mut().enumerate() {
            x.id = i as i64 + 1;
        }
        let b = build_submission(&ds, (d.path(), "main", "feature"), Verdict::Comment, "");
        let got: Vec<_> = b
            .submission
            .comments
            .iter()
            .map(|c| (c.old_path.as_deref(), c.end_old, c.end_pair))
            .collect();
        let a = Some("a.txt");
        assert_eq!(
            got,
            [
                (a, 10, None),
                (a, 11, Some((11, 12))),
                (a, 10, None),
                (a, 9, Some((9, 10))),
            ]
        );
        assert_eq!(b.submission.summary, "**b.txt:25**: b");
    }

    #[test]
    fn gitlab_has_no_request_changes() {
        let e = check_host_verdict(Kind::GitLab, Verdict::RequestChanges).unwrap_err();
        assert_eq!(e.kind(), crate::ErrorKind::InvalidInput);
        assert!(check_host_verdict(Kind::GitHub, Verdict::RequestChanges).is_ok());
        assert!(check_host_verdict(Kind::GitLab, Verdict::Approve).is_ok());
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
