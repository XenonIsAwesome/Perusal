//! A warm call reads the cached file index instead of diffing the whole range again; moving the head reads git again.
mod common;
use common::{cli, gen_repo, git};
use serde_json::Value;
use std::path::Path;

/// Runs `args` on the repository and returns the JSON data and how many `git diff --numstat` it took.
fn run(home: &Path, repo: &Path, args: &[&str]) -> (Value, usize) {
    let trace = home.join("trace");
    let _ = std::fs::remove_file(&trace);
    let o = cli(home)
        .env("GIT_TRACE", &trace)
        .arg("-C")
        .arg(repo)
        .args(args)
        .arg("--json")
        .output()
        .unwrap();
    assert!(
        o.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&o.stdout)
    );
    let diffs = std::fs::read_to_string(&trace)
        .unwrap_or_default()
        .lines()
        .filter(|l| l.contains("built-in: git diff") && l.contains("--numstat"))
        .count();
    let v: Value = serde_json::from_slice(&o.stdout).unwrap();
    (v["data"].clone(), diffs)
}

#[test]
fn a_warm_call_does_not_diff_again_and_a_new_head_does() {
    let home = tempfile::tempdir().unwrap();
    let repo = gen_repo(home.path(), 20);
    let (_, cold) = run(home.path(), &repo, &["review", "open", ":feature"]);
    assert!(cold > 0, "the first open reads git");

    let (first, warm) = run(home.path(), &repo, &["files"]);
    assert_eq!(warm, 0, "the second call uses the cached index");
    assert_eq!(first.as_array().unwrap().len(), 20);

    git(&repo, &["checkout", "-q", "feature"]);
    std::fs::write(repo.join("new.txt"), "new\n").unwrap();
    git(&repo, &["add", "-A"]);
    git(&repo, &["commit", "-qm", "more"]);
    let (_, moved) = run(home.path(), &repo, &["review", "open", ":feature"]);
    assert!(moved > 0, "a new head is indexed again");
    let (after, warm) = run(home.path(), &repo, &["files"]);
    assert_eq!(warm, 0);
    assert_eq!(after.as_array().unwrap().len(), 21);
}
