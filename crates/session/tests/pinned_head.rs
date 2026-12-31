//! PER-55: the desktop app's diff and its AI review must read the same commit of a local branch.
use perusal_session::Model;
use std::path::Path;

fn git(repo: &Path, args: &[&str]) -> String {
    let id = ["-c", "user.name=t", "-c", "user.email=t@t"];
    perusal_gitops::git(repo, &[&id[..], args].concat()).unwrap()
}

fn commit(repo: &Path, text: &str) -> String {
    std::fs::write(repo.join("a.txt"), text).unwrap();
    git(repo, &["add", "-A"]);
    git(repo, &["commit", "-qm", text.trim()]);
    git(repo, &["rev-parse", "HEAD"]).trim().to_string()
}

#[test]
fn a_commit_made_after_opening_does_not_reach_the_ai_review() {
    let d = tempfile::tempdir().unwrap();
    let (repo, data) = (d.path().join("repo"), d.path().join("data"));
    std::fs::create_dir_all(&repo).unwrap();
    std::env::set_var("PERUSAL_HOME", &data);
    std::env::set_var("PERUSAL_DB", d.path().join("perusal.sqlite"));
    git(&repo, &["init", "-q", "-b", "main"]);
    commit(&repo, "base\n");
    git(&repo, &["checkout", "-qb", "feature"]);
    let shown = commit(&repo, "shown\n");

    let m = Model::open_local(&repo, "feature", None).unwrap();
    commit(&repo, "later\n");

    assert_eq!(m.head, shown);
    let (copy, rev) =
        perusal_session::ai::snapshot_for_run(&data, m.vm.review, &m.repo, &m.head).unwrap();
    assert_eq!(rev, shown);
    assert_eq!(
        std::fs::read_to_string(copy.join("a.txt")).unwrap(),
        "shown\n"
    );
    let patch = perusal_gitops::patch(&m.repo, &m.base_sha, &rev).unwrap();
    assert!(
        patch.contains("+shown") && !patch.contains("+later"),
        "{patch}"
    );
}
