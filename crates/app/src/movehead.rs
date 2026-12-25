//! Moving a pinned review to the MR's new head: drafts are re-anchored where their lines survive, viewed marks are
//! kept only for files whose content did not change, and a force-push is told apart from plain new commits.
use perusal_core::store::{Draft, Store};
use std::path::Path;

#[derive(Debug, Default, PartialEq)]
pub struct MoveReport {
    /// The old head is not an ancestor of the new one (history was rewritten).
    pub force_pushed: bool,
    /// Drafts that stayed anchored (possibly on shifted lines).
    pub kept: usize,
    /// Drafts whose lines changed or vanished; they stay in the review and are listed for manual placement.
    pub lost: Vec<i64>,
    /// Viewed marks dropped because the file changed.
    pub unviewed: Vec<String>,
}

/// `git merge-base --is-ancestor old new`
pub fn is_ancestor(repo: &Path, old: &str, new: &str) -> bool { perusal_gitops::git(repo, &["merge-base", "--is-ancestor", old, new]).is_ok() }

/// Re-pins `review` from `old_head` to `new_head`. Both heads must be present in `repo`.
pub fn move_review(store: &Store, review: i64, repo: &Path, old_head: &str, new_head: &str) -> Result<MoveReport, String> {
    if old_head == new_head { return Ok(MoveReport::default()); }
    let content = |f: &str, old: bool| perusal_gitops::show(repo, if old { old_head } else { new_head }, f);
    let before = store.drafts(review).map_err(|e| e.to_string())?.iter().filter(|d| d.file.is_some() && d.start_line.is_some()).count();
    let lost = store.move_head(review, new_head, &content).map_err(|e| e.to_string())?;
    let mut unviewed = vec![];
    for p in store.viewed(review).map_err(|e| e.to_string())? {
        if content(&p, true) != content(&p, false) { store.set_viewed(review, &p, false).map_err(|e| e.to_string())?; unviewed.push(p); }
    }
    Ok(MoveReport { force_pushed: !is_ancestor(repo, old_head, new_head), kept: before.saturating_sub(lost.len()), lost, unviewed })
}

/// The merge-base `old_head` had with `against`, for a review that has no base recorded. `None` when `old_head` is already
/// part of `against` (merged): what it was compared with cannot be told then.
pub fn base_before(repo: &Path, against: &str, old_head: &str) -> Option<String> {
    let base = perusal_gitops::merge_base(repo, against, old_head).ok()?;
    let head = perusal_gitops::git(repo, &["rev-parse", "--verify", "-q", &format!("{old_head}^{{commit}}")]).ok()?;
    (base.trim() != head.trim()).then(|| base.trim().to_string())
}

/// Where `path` of `head` is found in `base`: its old name when it was renamed in between.
fn base_path(repo: &Path, base: &str, head: &str, path: &str) -> String {
    // `-z`: names come unquoted, whatever characters they hold
    let out = perusal_gitops::git(repo, &["diff", "--name-status", "-z", "-M", "--diff-filter=R", base, head]).unwrap_or_default();
    let fields: Vec<&str> = out.split('\0').collect();
    fields.as_chunks::<3>().0.iter().find(|r| r[2] == path).map_or_else(|| path.to_string(), |r| r[1].to_string())
}

/// A draft and the lines it moves to, `None` when it cannot follow.
pub type Placed = (Draft, Option<(u32, u32)>);

/// Where the drafts on removed lines go when the base moves from `old_base` to `new_base`: `None` for one that cannot follow.
/// Drafts that already lost their place are not listed.
pub fn old_side_moves(store: &Store, review: i64, repo: &Path, old_base: &str, new_base: &str, head: &str) -> Result<Vec<Placed>, String> {
    let mut out = vec![];
    for d in store.drafts(review).map_err(|e| e.to_string())? {
        let (true, false, Some(file), Some(a), Some(b)) = (d.old_side, d.stale, &d.file, d.start_line, d.end_line) else { continue };
        let old = perusal_gitops::show(repo, old_base, &base_path(repo, old_base, head, file));
        let new = perusal_gitops::show(repo, new_base, &base_path(repo, new_base, head, file));
        let to = old.zip(new).and_then(|(o, n)| if o == n { Some((a, b)) } else { perusal_diff::text::reanchor(&o, &n, (a, b)) });
        out.push((d, to));
    }
    Ok(out)
}

/// The base of `review` is `new_base` now: moves its old-side drafts from the recorded base (else `fallback`), records the new
/// one and returns the drafts that are newly marked stale. An empty review (`new_base` is `head`) keeps the old record.
pub fn follow_base(store: &Store, review: i64, repo: &Path, new_base: &str, head: &str, fallback: Option<&str>) -> Result<Vec<i64>, String> {
    let db = |e: &dyn std::fmt::Display| e.to_string();
    if new_base == head { return Ok(vec![]); }
    let recorded = store.base_of(review).map_err(|e| db(&e))?;
    let old_base = Some(recorded.as_str()).filter(|b| !b.is_empty()).or(fallback);
    let mut lost = vec![];
    if let Some(old_base) = old_base.filter(|b| *b != new_base) {
        for (d, to) in old_side_moves(store, review, repo, old_base, new_base, head)? {
            match (to, &d.file) {
                (Some(lines), Some(file)) => { store.relocate_draft(review, d.id, file, lines, true).map_err(|e| db(&e))?; }
                _ => { store.set_draft_stale(d.id, true).map_err(|e| db(&e))?; lost.push(d.id); }
            }
        }
    }
    store.set_base(review, new_base).map_err(|e| db(&e))?;
    Ok(lost)
}

impl MoveReport {
    /// Counts drafts that [`follow_base`] could not place.
    pub fn also_lost(&mut self, ids: Vec<i64>) {
        self.kept = self.kept.saturating_sub(ids.len());
        self.lost.extend(ids);
    }
}

/// One line for the toast after moving.
pub fn summary(r: &MoveReport) -> String {
    let mut s = String::from(if r.force_pushed { "Moved to the force-pushed head." } else { "Moved to the latest commit." });
    if r.kept > 0 { s += &format!(" {} comment{} kept.", r.kept, if r.kept == 1 { "" } else { "s" }); }
    if !r.lost.is_empty() { s += &format!(" {} draft{} need{} a new place: check {}.", r.lost.len(), if r.lost.len() == 1 { "" } else { "s" }, if r.lost.len() == 1 { "s" } else { "" }, if r.lost.len() == 1 { "it" } else { "them" }); }
    if !r.unviewed.is_empty() { s += &format!(" {} changed file{} marked unviewed.", r.unviewed.len(), if r.unviewed.len() == 1 { "" } else { "s" }); }
    s
}

#[cfg(test)]
mod tests { use super::*;
    #[test] fn summary_text() {
        assert_eq!(summary(&MoveReport::default()), "Moved to the latest commit.");
        let r = MoveReport { force_pushed: true, kept: 2, lost: vec![5], unviewed: vec!["a".into()] };
        assert_eq!(summary(&r), "Moved to the force-pushed head. 2 comments kept. 1 draft needs a new place: check it. 1 changed file marked unviewed.");
    }
}
