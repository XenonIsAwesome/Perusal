//! PER-60 and PER-61: a local review after new commits on its branch.
use perusal_core::store::Store;
use perusal_session::local::{self, OpenOptions};
use perusal_session::Model;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

const TEN: &str = "l1\nl2\nl3\nl4\nl5\nl6\nl7\nl8\nl9\nl10\n";

/// The desktop model reads these from the environment: one place for the whole test binary (each repository has its own key).
fn data() -> &'static Path {
    static DIR: OnceLock<tempfile::TempDir> = OnceLock::new();
    DIR.get_or_init(|| {
        let d = tempfile::tempdir().unwrap();
        std::env::set_var("PERUSAL_HOME", d.path());
        std::env::set_var("PERUSAL_DB", d.path().join("perusal.sqlite"));
        d
    })
    .path()
}

fn git(repo: &Path, args: &[&str]) -> String {
    let id = ["-c", "user.name=t", "-c", "user.email=t@t"];
    perusal_gitops::git(repo, &[&id[..], args].concat())
        .unwrap()
        .trim()
        .to_string()
}

fn commit(repo: &Path, files: &[(&str, &str)]) -> String {
    for (name, text) in files {
        std::fs::write(repo.join(name), text).unwrap();
    }
    git(repo, &["add", "-A"]);
    git(repo, &["commit", "-qm", "c"]);
    git(repo, &["rev-parse", "HEAD"])
}

/// `feature` changes a.txt (ten lines) and b.txt on top of `main`. Returns the repository and the tip of `feature`.
fn sample() -> (tempfile::TempDir, PathBuf, String) {
    data();
    let d = tempfile::tempdir().unwrap();
    let repo = d.path().canonicalize().unwrap();
    git(&repo, &["init", "-q", "-b", "main"]);
    commit(&repo, &[("a.txt", "x\n"), ("b.txt", "x\n")]);
    git(&repo, &["checkout", "-qb", "feature"]);
    let tip = commit(&repo, &[("a.txt", TEN), ("b.txt", "b\n")]);
    (d, repo, tip)
}

fn draft(m: &Model, file: &str, lines: (u32, u32), body: &str) -> i64 {
    m.store
        .add_draft(m.vm.review, Some(file), Some(lines), body, false)
        .unwrap()
}

fn lines(m: &Model, id: i64) -> (Option<u32>, Option<u32>, bool) {
    let d = m.store.draft(m.vm.review, id).unwrap().unwrap();
    (d.start_line, d.end_line, d.stale)
}

#[test]
fn refresh_moves_drafts_with_their_lines_and_keeps_the_ones_it_cannot_place() {
    let (_d, repo, _) = sample();
    let m = Model::open_local(&repo, "feature", None).unwrap();
    let moves = draft(&m, "a.txt", (5, 6), "moves");
    let lost = draft(&m, "a.txt", (9, 9), "lost");
    for i in 0..m.vm.files.len() {
        m.store
            .set_viewed(m.vm.review, &m.vm.files[i].path, true)
            .unwrap();
    }
    let edited = format!("new1\nnew2\n{}", TEN.replace("l9\n", "changed\n"));
    let tip = commit(&repo, &[("a.txt", &edited)]);

    let r = Model::refresh_local(&repo, "feature", &m.base_sha).unwrap();

    assert_eq!(r.head, tip);
    assert_eq!(lines(&r, moves), (Some(7), Some(8), false));
    assert_eq!(lines(&r, lost), (Some(9), Some(9), true), "kept and marked");
    assert_eq!(r.store.viewed(r.vm.review).unwrap(), ["b.txt"]);
    let moved = r.moved.unwrap();
    assert_eq!(
        (moved.unmarked, moved.lost.len()),
        (vec!["a.txt".to_string()], 1)
    );

    // a second Refresh must not place it by line numbers that belong to the code before the first one
    commit(&repo, &[("a.txt", &format!("top\n{edited}"))]);
    let r = Model::refresh_local(&repo, "feature", &r.base_sha).unwrap();
    assert_eq!(lines(&r, lost), (Some(9), Some(9), true), "still marked");
    assert_eq!(lines(&r, moves), (Some(8), Some(9), false));
    assert_eq!(r.moved.unwrap().lost.len(), 1);
}

#[test]
fn reopening_stays_on_the_pinned_commit_and_says_the_branch_moved() {
    let (_d, repo, first) = sample();
    let m = Model::open_local(&repo, "feature", None).unwrap();
    assert_eq!(m.store.pinned_head(m.vm.review).unwrap(), first);
    assert_eq!(m.behind, None);
    let id = draft(&m, "a.txt", (5, 5), "here");
    let tip = commit(&repo, &[("a.txt", &format!("new\n{TEN}"))]);

    let again = Model::open_local(&repo, "feature", None).unwrap();
    assert_eq!(
        (again.head.as_str(), again.branch.as_str()),
        (first.as_str(), "feature")
    );
    assert_eq!(again.behind.as_deref(), Some(tip.as_str()));
    assert_eq!(lines(&again, id), (Some(5), Some(5), false));

    let r = Model::refresh_local(&repo, "feature", &again.base_sha).unwrap();
    assert_eq!((r.head.as_str(), r.behind.as_deref()), (tip.as_str(), None));
    assert_eq!(r.store.pinned_head(r.vm.review).unwrap(), tip);
    assert_eq!(lines(&r, id), (Some(6), Some(6), false));
}

#[test]
fn a_review_saved_with_the_branch_name_still_loads_and_gets_pinned() {
    let (_d, repo, tip) = sample();
    let store = Store::open(data().join("perusal.sqlite").to_str().unwrap()).unwrap();
    let id = store
        .open_review(&local::local_key(&repo, "feature"), "old", "feature", 2)
        .unwrap();
    let draft = store
        .add_draft(id, Some("a.txt"), Some((3, 3)), "old", false)
        .unwrap();
    store.set_draft_stale(draft, true).unwrap();
    store.set_viewed(id, "b.txt", true).unwrap();

    let m = Model::open_local(&repo, "feature", None).unwrap();

    assert_eq!(
        (m.vm.review, m.head.as_str(), m.behind.as_deref()),
        (id, tip.as_str(), None)
    );
    assert_eq!(store.pinned_head(id).unwrap(), tip);
    assert_eq!(lines(&m, draft), (Some(3), Some(3), true), "untouched");
    assert_eq!(store.viewed(id).unwrap(), ["b.txt"]);
}

#[test]
fn a_pinned_commit_that_is_gone_falls_back_to_the_tip_and_keeps_the_drafts() {
    let (_d, repo, tip) = sample();
    let store = Store::open(data().join("perusal.sqlite").to_str().unwrap()).unwrap();
    let gone = "0123456789012345678901234567890123456789";
    let id = store
        .open_review(&local::local_key(&repo, "feature"), "t", gone, 2)
        .unwrap();
    let draft = store
        .add_draft(id, Some("a.txt"), Some((3, 3)), "d", false)
        .unwrap();

    let m = Model::open_local(&repo, "feature", None).unwrap();

    assert_eq!(m.head, tip);
    assert_eq!(lines(&m, draft), (Some(3), Some(3), true));
    assert_eq!(m.moved.unwrap().lost.len(), 1);
}

#[test]
fn the_cli_reads_the_pinned_commit_until_the_review_is_opened_again() {
    let (_d, repo, first) = sample();
    let store = Store::memory().unwrap();
    let open = |o: &OpenOptions| local::open_local(&store, data(), &repo, "feature", o).unwrap();
    let l = open(&OpenOptions::default());
    assert_eq!(store.pinned_head(l.id).unwrap(), first);
    let tip = commit(&repo, &[("c.txt", "c\n")]);

    let read = open(&OpenOptions::default());
    assert_eq!(
        (read.rev.as_str(), read.vm.files.len()),
        (first.as_str(), 2)
    );
    assert_eq!(read.behind.as_deref(), Some(tip.as_str()));

    let refreshed = open(&OpenOptions {
        repin: true,
        ..Default::default()
    });
    assert_eq!(
        (refreshed.rev.as_str(), refreshed.vm.files.len()),
        (tip.as_str(), 3)
    );
    assert_eq!(refreshed.behind, None);

    // nor may `review open` place a draft that had already lost its place
    let id = store
        .add_draft(l.id, Some("c.txt"), Some((1, 1)), "stale", false)
        .unwrap();
    store.set_draft_stale(id, true).unwrap();
    commit(&repo, &[("c.txt", "top\nc\n")]);
    let report = open(&OpenOptions {
        repin: true,
        ..Default::default()
    })
    .moved
    .unwrap();
    let d = store.draft(l.id, id).unwrap().unwrap();
    assert_eq!((d.start_line, d.stale), (Some(1), true));
    assert_eq!((report.kept, report.lost), (0, vec![id]));
}

fn paths(m: &Model) -> Vec<&str> {
    let mut p: Vec<&str> = m.vm.files.iter().map(|f| f.path.as_str()).collect();
    p.sort_unstable();
    p
}

/// PER-66: once the target branch is merged in, its changes are not part of the review any more.
#[test]
fn refresh_after_merging_the_target_shows_only_the_branchs_own_changes() {
    let (_d, repo, _) = sample();
    let m = Model::open_local(&repo, "feature", None).unwrap();
    git(&repo, &["checkout", "-q", "main"]);
    let target = commit(&repo, &[("target.txt", "t\n")]);
    git(&repo, &["checkout", "-q", "feature"]);
    git(&repo, &["merge", "-q", "--no-edit", "main"]);

    let r = Model::refresh_local(&repo, "feature", &m.base_sha).unwrap();

    assert_eq!(r.base_sha, target);
    assert_eq!(paths(&r), ["a.txt", "b.txt"]);
}

/// A draft on a removed line counts lines of the base, so it has to move when Refresh moves the base.
#[test]
fn refresh_moves_old_side_drafts_along_with_the_base() {
    let (_d, repo, _) = sample();
    git(&repo, &["checkout", "-q", "main"]);
    commit(&repo, &[("c.txt", TEN)]);
    git(&repo, &["checkout", "-q", "feature"]);
    git(&repo, &["merge", "-q", "--no-edit", "main"]);
    commit(&repo, &[("c.txt", "gone\n")]);
    let m = Model::open_local(&repo, "feature", None).unwrap();
    let old = |lines, body| {
        m.store
            .add_draft_side(m.vm.review, Some("c.txt"), Some(lines), body, false, true)
            .unwrap()
    };
    let (moves, lost) = (old((5, 5), "moves"), old((9, 9), "lost"));
    git(&repo, &["checkout", "-q", "main"]);
    commit(
        &repo,
        &[("c.txt", &format!("top\n{}", TEN.replace("l9\n", "nine\n")))],
    );
    git(&repo, &["checkout", "-q", "feature"]);
    git(&repo, &["merge", "-q", "--no-edit", "-X", "ours", "main"]);

    let r = Model::refresh_local(&repo, "feature", &m.base_sha).unwrap();

    assert_eq!(lines(&r, moves), (Some(6), Some(6), false));
    assert_eq!(lines(&r, lost), (Some(9), Some(9), true));
    assert_eq!(r.moved.unwrap().lost.len(), 1);
}

/// `develop` sits between `main` and `feature`: against it, only a.txt and b.txt differ.
fn with_develop() -> (tempfile::TempDir, PathBuf) {
    let (d, repo, _) = sample();
    git(&repo, &["checkout", "-q", "main"]);
    git(&repo, &["checkout", "-qb", "develop"]);
    commit(&repo, &[("dev.txt", "d\n")]);
    git(&repo, &["checkout", "-q", "feature"]);
    git(&repo, &["merge", "-q", "--no-edit", "develop"]);
    (d, repo)
}

/// PER-68: the base picked for a review is still its base when it is opened from the Recent list, and on Refresh.
#[test]
fn reopening_from_recent_keeps_the_chosen_base() {
    let (_d, repo) = with_develop();
    let m = Model::open_local(&repo, "feature", Some("develop")).unwrap();
    assert_eq!(paths(&m), ["a.txt", "b.txt"]);

    let again = Model::reopen(&local::local_key(&repo, "feature")).unwrap();
    assert_eq!((&again.base_sha, paths(&again)), (&m.base_sha, paths(&m)));
    let r = Model::refresh_local(&repo, "feature", &again.base_sha).unwrap();
    assert_eq!(paths(&r), ["a.txt", "b.txt"]);
}

/// A discarded review's base does not come back with the next review of the same branch.
#[test]
fn a_new_review_does_not_inherit_a_discarded_reviews_base() {
    let (_d, repo) = with_develop();
    let m = Model::open_local(&repo, "feature", Some("develop")).unwrap();
    m.store.discard(m.vm.review).unwrap();

    let fresh = Model::open_local(&repo, "feature", None).unwrap();
    assert_eq!(paths(&fresh), ["a.txt", "b.txt", "dev.txt"]);
    let again = Model::open_local(&repo, "feature", None).unwrap();
    assert_eq!(paths(&again), paths(&fresh));
}

/// `review open` takes the merge-base again like Refresh, so drafts on removed lines move with it, on renamed files too.
#[test]
fn review_open_moves_old_side_drafts_along_with_the_base() {
    let (_d, repo, _) = sample();
    git(&repo, &["checkout", "-q", "main"]);
    let other = "o1\no2\no3\no4\no5\n";
    let umlaut = format!("{TEN}ä\n");
    commit(
        &repo,
        &[
            ("c.txt", TEN),
            ("r.txt", TEN),
            ("ärger.txt", &umlaut),
            ("w.txt", other),
        ],
    );
    git(&repo, &["checkout", "-q", "feature"]);
    git(&repo, &["merge", "-q", "--no-edit", "main"]);
    git(&repo, &["mv", "r.txt", "renamed.txt"]);
    git(&repo, &["mv", "ärger.txt", "öde.txt"]);
    // renamed and rewritten: git no longer sees a rename, so the draft cannot be followed
    git(&repo, &["mv", "w.txt", "rewritten.txt"]);
    commit(
        &repo,
        &[
            ("c.txt", "gone\n"),
            ("renamed.txt", &TEN.replace("l1\n", "")),
            ("öde.txt", &umlaut.replace("l1\n", "")),
            ("rewritten.txt", "q\n"),
        ],
    );
    let store = Store::memory().unwrap();
    let repin = OpenOptions {
        repin: true,
        ..Default::default()
    };
    let open = || local::open_local(&store, data(), &repo, "feature", &repin).unwrap();
    let l = open();
    let old = |file, line| {
        store
            .add_draft_side(l.id, Some(file), Some((line, line)), "d", false, true)
            .unwrap()
    };
    let (moves, lost, renamed) = (old("c.txt", 5), old("c.txt", 9), old("renamed.txt", 5));
    let (quoted, gone) = (old("öde.txt", 5), old("rewritten.txt", 3));
    git(&repo, &["checkout", "-q", "main"]);
    let edited = format!("top\n{}", TEN.replace("l9\n", "nine\n"));
    commit(
        &repo,
        &[
            ("c.txt", &edited),
            ("r.txt", &format!("top\n{TEN}")),
            ("ärger.txt", &format!("top\n{umlaut}")),
        ],
    );
    git(&repo, &["checkout", "-q", "feature"]);
    git(&repo, &["merge", "-q", "--no-edit", "-X", "ours", "main"]);

    let report = open().moved.unwrap();

    let at = |id| {
        let d = store.draft(l.id, id).unwrap().unwrap();
        (d.start_line, d.stale)
    };
    assert_eq!(at(moves), (Some(6), false));
    assert_eq!(at(lost), (Some(9), true));
    assert_eq!(at(renamed), (Some(6), false));
    assert_eq!(at(quoted), (Some(6), false));
    assert_eq!(at(gone), (Some(3), true));
    assert_eq!((report.kept, report.lost), (3, vec![lost, gone]));
}

/// Once the target contains the branch there is nothing left to diff, which is no reason to forget what was viewed.
#[test]
fn reopening_a_merged_review_keeps_its_viewed_marks() {
    let (_d, repo, _) = sample();
    let m = Model::open_local(&repo, "feature", None).unwrap();
    m.store.set_viewed(m.vm.review, "a.txt", true).unwrap();
    git(&repo, &["checkout", "-q", "main"]);
    git(&repo, &["merge", "-q", "--no-ff", "--no-edit", "feature"]);

    for _ in 0..2 {
        let again = Model::open_local(&repo, "feature", None).unwrap();
        assert_eq!(again.store.viewed(again.vm.review).unwrap(), ["a.txt"]);
    }
}

/// A review saved before bases were recorded counted its drafts against the default branch, not against a `--base` given now.
#[test]
fn a_review_with_no_recorded_base_follows_a_new_base_from_the_default_one() {
    let (_d, repo, _) = sample();
    git(&repo, &["checkout", "-q", "main"]);
    commit(&repo, &[("c.txt", TEN)]);
    git(&repo, &["checkout", "-qb", "develop"]);
    commit(&repo, &[("c.txt", &format!("top\n{TEN}"))]);
    git(&repo, &["checkout", "-q", "feature"]);
    git(&repo, &["merge", "-q", "--no-edit", "develop"]);
    let head = commit(&repo, &[("c.txt", "gone\n")]);
    let store = Store::memory().unwrap();
    let id = store
        .open_review(&local::local_key(&repo, "feature"), "t", &head, 1)
        .unwrap();
    let draft = store
        .add_draft_side(id, Some("c.txt"), Some((5, 5)), "d", false, true)
        .unwrap();
    let o = OpenOptions {
        base: Some("develop".into()),
        ..Default::default()
    };
    local::open_local(&store, data(), &repo, "feature", &o).unwrap();

    let d = store.draft(id, draft).unwrap().unwrap();
    assert_eq!((d.start_line, d.stale), (Some(6), false));
}
