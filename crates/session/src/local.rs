//! Local-branch reviews on a database the caller chose.
//!
//! `Model::open_local` reads the database from the process environment and builds a commit graph the desktop app needs. A
//! front end that takes `--db` and wants only the files and their review state (the CLI) uses [`open_local`] and [`open_saved`]
//! instead. Both write the same rows with the same keys as the desktop app, so a review made here shows in its Recent list.
//!
//! What the review is pinned to: a commit, the branch's tip when the review was made. Later opens read that commit and say in
//! `behind` that the branch has moved; Refresh (the app) and `repin` (`review open`) move the pin to the tip. Reviews saved by
//! older versions hold the branch name instead, and are pinned to the tip the next time they are opened.
use crate::{Error, Result};
use perusal_app::{movehead::MoveReport, settings::Settings, vm::ReviewVm};
use perusal_core::store::{RecentRow, Store};
use std::path::{Path, PathBuf};

/// An opened local review: where it lives, what it compares, and its view model (files, viewed marks, manual groups).
pub struct Local {
    pub id: i64,
    pub key: String,
    pub repo: PathBuf,
    pub branch: String,
    /// The `--base` the review was opened with, if any (the base is the merge-base of this ref and the head).
    pub base_ref: Option<String>,
    pub base: String,
    /// The commit the files were read at (the one the review is pinned to).
    pub rev: String,
    pub title: String,
    /// The review row did not exist before this call.
    pub created: bool,
    /// Set when this call moved the pinned head (drafts re-anchored, viewed marks of changed files dropped).
    pub moved: Option<MoveReport>,
    /// The branch's commit now, when it is no longer the one the review was read at.
    pub behind: Option<String>,
    pub vm: ReviewVm,
}

impl std::fmt::Debug for Local {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Local")
            .field("id", &self.id)
            .field("key", &self.key)
            .field("rev", &self.rev)
            .field("files", &self.vm.files.len())
            .finish()
    }
}

#[derive(Debug, Clone, Default)]
pub struct OpenOptions {
    /// Base ref (default: the one saved with the review, else the repository's default branch).
    pub base: Option<String>,
    /// Pin to this commit instead of the branch tip.
    pub head: Option<String>,
    /// Name the review.
    pub title: Option<String>,
    /// Move the pin to the branch's tip when no `head` is given (what an explicit `review open` does).
    pub repin: bool,
}

/// The database key of a local review, identical to the desktop app's.
pub fn local_key(repo: &Path, branch: &str) -> String {
    format!(
        "local:{}#{branch}",
        repo.canonicalize()
            .unwrap_or_else(|_| repo.into())
            .display()
    )
}

/// `(repository, branch)` of a local review key; `None` for a remote one.
pub fn parse_local_key(key: &str) -> Option<(PathBuf, String)> {
    let rest = key.strip_prefix("local:")?;
    let (p, b) = rest.rsplit_once('#')?;
    Some((PathBuf::from(p), b.to_string()))
}

pub fn is_remote_key(key: &str) -> bool {
    key.starts_with("remote:")
}

/// The project a repository belongs to for per-project presets: its origin remote, else its canonical path (so a relative or
/// symlinked spelling names the same project). The desktop app and the CLI both key presets with this.
pub fn project_of_repo(repo: &Path) -> String {
    perusal_gitops::git(repo, &["remote", "get-url", "origin"]).unwrap_or_else(|_| {
        repo.canonicalize()
            .unwrap_or_else(|_| repo.into())
            .display()
            .to_string()
    })
}

pub fn find_review(store: &Store, key: &str) -> Result<Option<RecentRow>> {
    Ok(store
        .recent_rows()
        .map_err(internal)?
        .into_iter()
        .find(|r| r.key == key))
}

pub fn find_review_by_id(store: &Store, id: i64) -> Result<RecentRow> {
    store
        .recent_rows()
        .map_err(internal)?
        .into_iter()
        .find(|r| r.id == id)
        .ok_or_else(|| Error::NotFound(format!("there is no saved review #{id}")))
}

fn internal(e: impl std::fmt::Display) -> Error {
    Error::Internal(format!("database: {e}"))
}

/// The commit `rev` names now, if it names one.
pub fn commit_of(repo: &Path, rev: &str) -> Option<String> {
    perusal_gitops::git(
        repo,
        &["rev-parse", "--verify", "-q", &format!("{rev}^{{commit}}")],
    )
    .ok()
    .map(|s| s.trim().to_string())
}

fn verify_commit(repo: &Path, rev: &str, what: &str) -> Result<String> {
    commit_of(repo, rev).ok_or_else(|| {
        Error::NotFound(format!(
            "{what} '{rev}' does not exist in {}",
            repo.display()
        ))
    })
}

/// Whether a saved head names one commit: not so for a new review, or one an older version saved as the branch name.
pub fn is_pinned(branch: &str, saved: &str) -> bool {
    !saved.is_empty() && saved != branch
}

/// The commit a review of `branch` with this saved head is read at: the pinned one, else (never pinned, or the commit is gone
/// from the repository) the branch's `tip`.
pub fn pinned_commit(repo: &Path, branch: &str, saved: &str, tip: &str) -> String {
    Some(saved)
        .filter(|s| is_pinned(branch, s))
        .and_then(|s| commit_of(repo, s))
        .unwrap_or_else(|| tip.to_string())
}

fn check_repo(repo: &Path) -> Result<()> {
    if !repo.exists() {
        return Err(Error::NotFound(format!(
            "{} does not exist",
            repo.display()
        )));
    }
    let git_repo = repo.join(".git").exists()
        || repo.join("HEAD").exists()
        || perusal_gitops::git(repo, &["rev-parse", "--git-dir"]).is_ok();
    if git_repo {
        Ok(())
    } else {
        Err(Error::NotFound(format!(
            "{} is not a git repository",
            repo.display()
        )))
    }
}

// ---- the base a review was opened with (the database has no column for it) ----

const BASES_FILE: &str = "cli_review_bases.tsv";

fn read_bases(data_dir: &Path) -> Vec<(String, String)> {
    std::fs::read_to_string(data_dir.join(BASES_FILE))
        .unwrap_or_default()
        .lines()
        .filter_map(|l| l.split_once('\t'))
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

fn write_bases(data_dir: &Path, rows: &[(String, String)]) -> Result<()> {
    let path = data_dir.join(BASES_FILE);
    if rows.is_empty() {
        let _ = std::fs::remove_file(path);
        return Ok(());
    }
    let text: String = rows.iter().map(|(k, v)| format!("{k}\t{v}\n")).collect();
    std::fs::create_dir_all(data_dir).map_err(|e| Error::Internal(e.to_string()))?;
    std::fs::write(&path, text)
        .map_err(|e| Error::Internal(format!("cannot write {}: {e}", path.display())))
}

/// The base ref a review was opened with (`review open --base`), if any.
pub fn saved_base(data_dir: &Path, key: &str) -> Option<String> {
    read_bases(data_dir)
        .into_iter()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v)
}

/// Remembers (`Some`) or forgets (`None`) the base ref of a review.
pub fn save_base(data_dir: &Path, key: &str, base: Option<&str>) -> Result<()> {
    if key.contains(['\t', '\n']) || base.is_some_and(|b| b.contains(['\t', '\n'])) {
        return Err(Error::InvalidInput(
            "a tab or a newline in a path or ref cannot be remembered".into(),
        ));
    }
    let mut rows = read_bases(data_dir);
    rows.retain(|(k, _)| k != key);
    if let Some(b) = base {
        rows.push((key.to_string(), b.to_string()));
    }
    write_bases(data_dir, &rows)
}

/// Moves drafts on removed lines, which count lines of the base, from `old_base` to `new_base`. Returns the ids of those
/// that could not follow and are now marked stale.
pub(crate) fn move_old_side(
    store: &Store,
    review: i64,
    repo: &Path,
    old_base: &str,
    new_base: &str,
) -> Result<Vec<i64>> {
    let mut lost = vec![];
    for d in store.drafts(review).map_err(internal)? {
        let (true, false, Some(file), Some(a), Some(b)) =
            (d.old_side, d.stale, &d.file, d.start_line, d.end_line)
        else {
            continue;
        };
        let old = perusal_gitops::show(repo, old_base, file);
        let new = perusal_gitops::show(repo, new_base, file);
        if old == new {
            continue;
        }
        let moved = old
            .zip(new)
            .and_then(|(o, n)| perusal_diff::text::reanchor(&o, &n, (a, b)));
        match moved {
            Some(lines) => {
                store
                    .relocate_draft(review, d.id, file, lines, true)
                    .map_err(internal)?;
            }
            None => {
                store.set_draft_stale(d.id, true).map_err(internal)?;
                lost.push(d.id);
            }
        }
    }
    Ok(lost)
}

/// Opens (creating it when new) the local review of `branch` in `repo`.
pub fn open_local(
    store: &Store,
    data_dir: &Path,
    repo: &Path,
    branch: &str,
    o: &OpenOptions,
) -> Result<Local> {
    check_repo(repo)?;
    let tip = verify_commit(repo, branch, "branch")?;
    let key = local_key(repo, branch);
    let existing = find_review(store, &key)?;
    let stored_head = match &existing {
        Some(e) => Some(store.pinned_head(e.id).map_err(internal)?),
        None => None,
    };
    // a base saved for a review that is gone must not come back with a new one
    let remembered = existing.as_ref().and_then(|_| saved_base(data_dir, &key));
    let base_ref = o.base.clone().or(remembered);
    if let Some(b) = &base_ref {
        verify_commit(repo, b, "base")?;
    }
    let rev = match (&o.head, &stored_head) {
        (Some(h), _) => verify_commit(repo, h, "head")?,
        (None, Some(s)) if !o.repin => pinned_commit(repo, branch, s, &tip),
        _ => tip.clone(),
    };
    let against = match &base_ref {
        Some(b) => b.clone(),
        None => perusal_gitops::default_branch(repo).map_err(|_| {
            Error::InvalidInput(format!(
                "cannot tell which branch is the default branch of {}; name the base with --base <REF>",
                repo.display()
            ))
        })?,
    };
    let base = perusal_gitops::merge_base(repo, &against, &rev).map_err(|e| {
        Error::InvalidInput(format!(
            "cannot find the merge-base of {against} and {rev}: {e}"
        ))
    })?;
    let files = perusal_diff::index_range(repo, &base, &rev)
        .map_err(|e| Error::Internal(format!("cannot read the diff: {e}")))?;
    let default_title = format!("{branch} (local)");
    let id = store
        .open_review(&key, &default_title, &rev, files.len() as u32)
        .map_err(internal)?;
    let mut moved = None;
    if let Some(old) = stored_head.as_deref().filter(|s| *s != rev) {
        // an older version's branch name, or a ref that names the same commit: nothing moved
        if !is_pinned(branch, old) || commit_of(repo, old).as_deref() == Some(rev.as_str()) {
            store.set_head(id, &rev).map_err(internal)?;
        } else {
            let report = perusal_app::movehead::move_review(store, id, repo, old, &rev)
                .map_err(Error::Internal)?;
            moved = Some(report);
        }
    }
    if o.base.is_some() || existing.is_none() {
        save_base(data_dir, &key, o.base.as_deref())?;
    }
    if let Some(t) = &o.title {
        store.rename_review(id, t).map_err(internal)?;
    }
    let title = store
        .review_title(id)
        .ok()
        .filter(|t| !t.is_empty())
        .unwrap_or(default_title);
    let mut vm = ReviewVm::new(store, id, files);
    vm.content_src = Some((repo.to_path_buf(), base.clone(), rev.clone()));
    vm.set_manual_paths(store.load_groups(id).map_err(internal)?);
    vm.sync_review_state(store);
    let rev_is_behind = rev != tip;
    Ok(Local {
        id,
        key,
        repo: repo.to_path_buf(),
        branch: branch.to_string(),
        base_ref,
        base,
        rev,
        title,
        created: existing.is_none(),
        moved,
        behind: rev_is_behind.then_some(tip),
        vm,
    })
}

/// Opens the saved review `id` again. Remote reviews are not supported here (`is_remote_key` tells them apart first).
pub fn open_saved(store: &Store, data_dir: &Path, id: i64) -> Result<Local> {
    let row = find_review_by_id(store, id)?;
    let (repo, branch) = parse_local_key(&row.key).ok_or_else(|| {
        Error::InvalidInput(format!(
            "review #{id} is not a local branch review ({})",
            row.key
        ))
    })?;
    open_local(store, data_dir, &repo, &branch, &OpenOptions::default())
}

/// What the desktop app does when it opens a review: grouping, rules, tree order and whitespace come from the settings.
pub fn apply_settings(vm: &mut ReviewVm, s: &Settings) {
    vm.dir_order = s.files_tree;
    vm.grouping = s.group_related;
    vm.rules = s.group_rules.clone();
    vm.mark_on_next = false;
    vm.hide_whitespace = s.hide_whitespace;
}

#[cfg(test)]
pub(crate) mod tests_support {
    use std::path::Path;
    use std::process::Command;

    pub fn git(dir: &Path, args: &[&str]) {
        let s = Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
            .args(args)
            .current_dir(dir)
            .status()
            .unwrap();
        assert!(s.success(), "git {args:?}");
    }

    fn write(d: &Path, p: &str, text: &str) {
        let f = d.join(p);
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        std::fs::write(f, text).unwrap();
    }

    /// `main` has a.txt, b.txt and docs/guide.md. `feat` adds two commits:
    /// "one" changes a.txt (+1) and adds c.txt (+3); "two" changes b.txt (+1) and docs/guide.md (+2) and adds docs/notes.md (+1).
    pub fn sample_repo() -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        let p = d.path();
        git(p, &["init", "-q", "-b", "main"]);
        write(p, "a.txt", "a\n");
        write(p, "b.txt", "b\n");
        write(p, "docs/guide.md", "g\n");
        git(p, &["add", "-A"]);
        git(p, &["commit", "-q", "-m", "base"]);
        git(p, &["checkout", "-q", "-b", "feat"]);
        write(p, "a.txt", "a\nmore\n");
        write(p, "c.txt", "c1\nc2\nc3\n");
        git(p, &["add", "-A"]);
        git(p, &["commit", "-q", "-m", "one"]);
        write(p, "b.txt", "b\nmore\n");
        write(p, "docs/guide.md", "g\nx\ny\n");
        write(p, "docs/notes.md", "n\n");
        git(p, &["add", "-A"]);
        git(p, &["commit", "-q", "-m", "two"]);
        d
    }
}

#[cfg(test)]
mod tests {
    use super::tests_support::*;
    use super::*;

    #[test]
    fn opens_with_the_apps_key_and_title_and_is_idempotent() {
        let r = sample_repo();
        let data = tempfile::tempdir().unwrap();
        let store = Store::memory().unwrap();
        let l = open_local(
            &store,
            data.path(),
            r.path(),
            "feat",
            &OpenOptions::default(),
        )
        .unwrap();
        assert!(l.created);
        assert_eq!(l.key, local_key(r.path(), "feat"));
        assert_eq!(l.title, "feat (local)");
        assert_eq!(l.vm.files.len(), 5);
        let tip = commit_of(r.path(), "feat").unwrap();
        assert_eq!(store.pinned_head(l.id).unwrap(), tip); // a commit, not the branch name
        let again = open_local(
            &store,
            data.path(),
            r.path(),
            "feat",
            &OpenOptions::default(),
        )
        .unwrap();
        assert!(!again.created);
        assert_eq!(again.id, l.id);
        assert_eq!(store.recent_rows().unwrap().len(), 1);
        let (repo2, branch) = parse_local_key(&l.key).unwrap();
        assert_eq!(
            (repo2, branch.as_str()),
            (r.path().canonicalize().unwrap(), "feat")
        );
    }

    #[test]
    fn base_is_remembered_and_the_title_can_be_set() {
        let r = sample_repo();
        let data = tempfile::tempdir().unwrap();
        let store = Store::memory().unwrap();
        let first = perusal_gitops::git(r.path(), &["rev-parse", "feat~1"]).unwrap();
        let o = OpenOptions {
            base: Some("feat~1".into()),
            title: Some("my name".into()),
            ..Default::default()
        };
        let l = open_local(&store, data.path(), r.path(), "feat", &o).unwrap();
        assert_eq!(
            (l.base.as_str(), l.vm.files.len(), l.title.as_str()),
            (first.as_str(), 3, "my name")
        );
        // a later open without --base uses the remembered one, and the custom title survives
        let again = open_saved(&store, data.path(), l.id).unwrap();
        assert_eq!(
            (
                again.base.as_str(),
                again.vm.files.len(),
                again.title.as_str()
            ),
            (first.as_str(), 3, "my name")
        );
        save_base(data.path(), &l.key, None).unwrap();
        assert_eq!(
            open_saved(&store, data.path(), l.id)
                .unwrap()
                .vm
                .files
                .len(),
            5
        );
    }

    #[test]
    fn pinning_to_a_head_and_following_the_branch_again() {
        let r = sample_repo();
        let data = tempfile::tempdir().unwrap();
        let store = Store::memory().unwrap();
        let l = open_local(
            &store,
            data.path(),
            r.path(),
            "feat",
            &OpenOptions::default(),
        )
        .unwrap();
        store.set_viewed(l.id, "a.txt", true).unwrap();
        store.set_viewed(l.id, "b.txt", true).unwrap();
        let o = OpenOptions {
            head: Some("feat~1".into()),
            ..Default::default()
        };
        let p = open_local(&store, data.path(), r.path(), "feat", &o).unwrap();
        assert_eq!(p.vm.files.len(), 2); // a.txt and c.txt: the second commit is not part of it
        assert!(p.moved.is_some());
        assert_eq!(
            store.viewed(p.id).unwrap(),
            ["a.txt"],
            "b.txt differs between the heads, so its mark goes"
        );
        // other commands keep the pin; an explicit open follows the branch again
        assert_eq!(
            open_saved(&store, data.path(), p.id)
                .unwrap()
                .vm
                .files
                .len(),
            2
        );
        let o = OpenOptions {
            repin: true,
            ..Default::default()
        };
        assert_eq!(
            open_local(&store, data.path(), r.path(), "feat", &o)
                .unwrap()
                .vm
                .files
                .len(),
            5
        );
    }

    #[test]
    fn errors_are_typed() {
        let r = sample_repo();
        let data = tempfile::tempdir().unwrap();
        let store = Store::memory().unwrap();
        let o = OpenOptions::default();
        let e = open_local(&store, data.path(), r.path(), "nope", &o).unwrap_err();
        assert_eq!(e.kind(), crate::ErrorKind::NotFound);
        let o = OpenOptions {
            base: Some("nope".into()),
            ..Default::default()
        };
        assert_eq!(
            open_local(&store, data.path(), r.path(), "feat", &o)
                .unwrap_err()
                .kind(),
            crate::ErrorKind::NotFound
        );
        let plain = tempfile::tempdir().unwrap();
        assert_eq!(
            open_local(
                &store,
                data.path(),
                plain.path(),
                "feat",
                &OpenOptions::default()
            )
            .unwrap_err()
            .kind(),
            crate::ErrorKind::NotFound
        );
        assert_eq!(
            open_saved(&store, data.path(), 99).unwrap_err().kind(),
            crate::ErrorKind::NotFound
        );
        let id = store
            .open_review("remote:https://h/o/r/pull/1", "t", "h", 0)
            .unwrap();
        assert!(is_remote_key("remote:https://h/o/r/pull/1"));
        assert_eq!(
            open_saved(&store, data.path(), id).unwrap_err().kind(),
            crate::ErrorKind::InvalidInput
        );
    }

    #[test]
    fn no_default_branch_asks_for_a_base() {
        let d = tempfile::tempdir().unwrap();
        git(d.path(), &["init", "-q", "-b", "trunk"]);
        std::fs::write(d.path().join("a"), "a").unwrap();
        git(d.path(), &["add", "-A"]);
        git(d.path(), &["commit", "-q", "-m", "x"]);
        git(d.path(), &["checkout", "-q", "-b", "f"]);
        let store = Store::memory().unwrap();
        let data = tempfile::tempdir().unwrap();
        let e =
            open_local(&store, data.path(), d.path(), "f", &OpenOptions::default()).unwrap_err();
        assert!(e.message().contains("--base"), "{e}");
    }
}
