//! End to end: a local branch reviewed only through the command line (`review`, `files`, `batch`, `rules`, `viewed`), on a repository
//! made by `dev gen`. Human output is checked against golden files and `--json` against snapshots; paths and shas are normalised.
mod common;
use common::{assert_golden, assert_snapshot, cli, gen_repo, git};
use perusal_core::store::Store;
use regex::Regex;
use serde_json::Value;
use std::path::PathBuf;

struct Env {
    h: tempfile::TempDir,
    repo: PathBuf,
    db: PathBuf,
}

fn env(files: usize) -> Env {
    let h = tempfile::tempdir().unwrap();
    let repo = gen_repo(h.path(), files).canonicalize().unwrap();
    let db = h.path().join("shared.sqlite");
    Env { h, repo, db }
}

impl Env {
    fn cmd(&self) -> assert_cmd::Command {
        let mut c = cli(self.h.path());
        c.env("PERUSAL_DB", &self.db).current_dir(&self.repo);
        c
    }
    fn target(&self) -> String {
        format!("{}:feature", self.repo.display())
    }
    fn open(&self) {
        self.cmd()
            .args(["review", "open", &self.target(), "-q"])
            .assert()
            .success();
    }
    /// stdout and stderr of a successful run.
    fn ok(&self, args: &[&str]) -> (String, String) {
        let o = self
            .cmd()
            .args(args)
            .assert()
            .success()
            .get_output()
            .clone();
        (
            String::from_utf8_lossy(&o.stdout).into(),
            String::from_utf8_lossy(&o.stderr).into(),
        )
    }
    fn json(&self, args: &[&str]) -> Value {
        let mut a = args.to_vec();
        a.push("--json");
        let (out, _) = self.ok(&a);
        serde_json::from_str(&out).unwrap_or_else(|e| panic!("{args:?}: not JSON ({e}): {out}"))
    }
    /// Runs a command that fails; returns (exit code, stdout, stderr).
    fn fail(&self, args: &[&str]) -> (i32, String, String) {
        let o = self
            .cmd()
            .args(args)
            .assert()
            .failure()
            .get_output()
            .clone();
        (
            o.status.code().unwrap(),
            String::from_utf8_lossy(&o.stdout).into(),
            String::from_utf8_lossy(&o.stderr).into(),
        )
    }
    fn norm(&self, text: &str) -> String {
        let t = text
            .replace(&self.repo.display().to_string(), "<REPO>")
            .replace(&self.h.path().display().to_string(), "<HOME>");
        Regex::new(r"\b[0-9a-f]{7,40}\b")
            .unwrap()
            .replace_all(&t, "<SHA>")
            .into_owned()
    }
    fn norm_json(&self, v: &Value) -> Value {
        serde_json::from_str(&self.norm(&v.to_string())).unwrap()
    }
    fn paths(&self, args: &[&str]) -> Vec<String> {
        self.json(args)["data"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["path"].as_str().unwrap().to_string())
            .collect()
    }
}

// ---- review ----

#[test]
fn review_open_prints_the_review_and_makes_it_current() {
    let e = env(12);
    let (out, err) = e.ok(&["review", "open", &e.target()]);
    assert_golden("local_review_open", &e.norm(&out));
    assert!(err.contains("next: perusal-cli files summary"), "{err}");
    let v = e.json(&["review", "open", &e.target()]);
    assert_eq!(v["review"]["id"], 1);
    assert_snapshot("local_review_open", &e.norm_json(&v));
    // current, and findable by `.` and `:branch` too
    assert_eq!(e.ok(&["review", "current", "--short"]).0.trim(), e.target());
    git(&e.repo, &["checkout", "-q", "feature"]);
    for t in [".", ":feature"] {
        let v = e.json(&["review", "open", t, "--no-use"]);
        assert_eq!(v["data"]["id"], 1, "{t}");
    }
}

#[test]
fn review_list_show_rename_pin_use_unuse() {
    let e = env(6);
    e.open();
    let v = e.json(&["review", "list"]);
    assert_snapshot("local_review_list", &e.norm_json(&v));
    let (out, _) = e.ok(&["review", "list"]);
    assert_golden("local_review_list", &e.norm(&out));
    e.ok(&["viewed", "mark", "src/m0/f0.txt"]);
    let v = e.json(&["review", "show"]);
    assert_eq!(v["data"]["viewed"], 1);
    assert_snapshot("local_review_show", &e.norm_json(&v));
    let (out, _) = e.ok(&["review", "show"]);
    assert_golden("local_review_show", &e.norm(&out));
    e.ok(&["review", "rename", "Login rework"]);
    e.ok(&["review", "pin"]);
    let v = e.json(&["review", "list", "--pinned", "--query", "login"]);
    assert_eq!(v["data"][0]["title"], "Login rework");
    assert_eq!(v["data"][0]["pinned"], true);
    assert_eq!(
        e.json(&["review", "list", "--unfinished"])["data"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        e.json(&["review", "list", "--kind", "remote"])["data"]
            .as_array()
            .unwrap()
            .len(),
        0
    );
    e.ok(&["review", "unpin"]);
    e.ok(&["review", "unuse"]);
    let (code, _, err) = e.fail(&["review", "current"]);
    assert_eq!(code, 3, "{err}");
    e.ok(&["review", "use", "#1"]);
    assert_eq!(
        e.json(&["review", "current"])["data"]["title"],
        "Login rework"
    );
    // --dry-run changes nothing
    e.ok(&["--dry-run", "review", "rename", "nope"]);
    assert_eq!(e.json(&["review", "show"])["data"]["title"], "Login rework");
}

#[test]
fn the_saved_view_drives_files_saved_and_the_batches() {
    let e = env(12);
    e.open();
    let (out, _) = e.ok(&["review", "view"]);
    assert!(out.contains("no saved view"), "{out}");
    e.ok(&[
        "review",
        "view",
        "--filter",
        "ext == \"txt\"",
        "--sort",
        "name desc",
    ]);
    let v = e.json(&["review", "view"]);
    assert_eq!(
        (v["data"]["filter"].as_str(), v["data"]["sort"].as_str()),
        (Some("ext == \"txt\""), Some("name desc"))
    );
    assert_eq!(
        (v["data"]["files"].as_u64(), v["data"]["batches"].as_u64()),
        (Some(12), Some(12))
    );
    let saved = e.paths(&["files", "--saved"]);
    assert_eq!(saved.first().map(String::as_str), Some("src/m9/f9.txt"));
    // the batches follow it: the first batch of the saved view is its first file
    assert_eq!(
        e.json(&["batch", "show"])["data"]["paths"][0],
        "src/m9/f9.txt"
    );
    // a bad expression is refused and nothing changes
    let (code, _, err) = e.fail(&["review", "view", "--filter", "bogus >"]);
    assert_eq!(code, 2, "{err}");
    assert_eq!(
        e.json(&["review", "view"])["data"]["filter"],
        "ext == \"txt\""
    );
    // dry run, clear, preset
    e.ok(&["--dry-run", "review", "view", "--clear"]);
    assert_eq!(e.json(&["review", "view"])["data"]["set"], true);
    e.ok(&["review", "view", "--clear"]);
    assert_eq!(e.json(&["review", "view"])["data"]["set"], false);
    let (code, _, _) = e.fail(&["review", "view", "--preset", "nope"]);
    assert_eq!(code, 3);
    // the same row the app restores
    let app = Store::open(&e.db.display().to_string()).unwrap();
    assert_eq!(app.ui(1).unwrap(), Some((String::new(), String::new())));
}

#[test]
fn base_head_and_title_options() {
    let e = env(4);
    let v = e.json(&["review", "open", &e.target(), "--title", "My branch"]);
    assert_eq!(v["data"]["title"], "My branch");
    // --base is remembered: with the branch as its own base nothing is left to review
    e.ok(&["review", "open", &e.target(), "--base", "feature"]);
    assert_eq!(e.json(&["files", "--count"])["data"]["count"], 0);
    e.ok(&["review", "open", &e.target(), "--base", "main"]);
    assert_eq!(e.json(&["files", "--count"])["data"]["count"], 4);
    let (code, _, err) = e.fail(&["review", "open", &e.target(), "--base", "nope"]);
    assert_eq!(code, 3, "{err}");
    let (code, _, err) = e.fail(&["review", "open", &format!("{}:nope", e.repo.display())]);
    assert_eq!(code, 3, "{err}");
    // --dry-run opens nothing new
    git(&e.repo, &["branch", "other", "feature"]);
    let v = e.json(&[
        "--dry-run",
        "review",
        "open",
        &format!("{}:other", e.repo.display()),
    ]);
    assert_eq!(v["data"]["dry_run"], true);
    assert_eq!(
        e.json(&["review", "list", "--status", "all"])["data"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn the_default_branch_is_detected_whatever_it_is_called() {
    let e = env(4);
    git(&e.repo, &["branch", "-m", "main", "master"]);
    assert_eq!(e.json(&["review", "open", &e.target()])["data"]["files"], 4);
    git(&e.repo, &["branch", "-m", "master", "trunk"]);
    let (code, _, err) = e.fail(&["review", "open", &e.target(), "--base", "master"]);
    assert_eq!(code, 3, "{err}");
    let e2 = env(2);
    git(&e2.repo, &["branch", "-m", "main", "trunk"]);
    let (code, _, err) = e2.fail(&["review", "open", &e2.target()]);
    assert_eq!(code, 2, "{err}");
    assert!(err.contains("--base"), "{err}");
    assert_eq!(
        e2.json(&["review", "open", &e2.target(), "--base", "trunk"])["data"]["files"],
        2
    );
}

#[test]
fn remote_targets_need_a_token_and_a_saved_review_needs_its_cache() {
    let e = env(2);
    // opening a request needs a token: exit 4 and the way to get one (the full open against mock hosts is tests/remote_review.rs)
    for (t, host) in [
        ("https://github.com/o/r/pull/12", "github.com"),
        ("git.acme.dev/g/p!9", "git.acme.dev"),
    ] {
        let (code, out, err) = e.fail(&["review", "open", t, "--json"]);
        assert_eq!(code, 4, "{t}: {err}");
        let v: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(v["error"]["code"], "auth_required");
        assert!(
            v["error"]["hint"]
                .as_str()
                .unwrap()
                .contains(&format!("auth login {host}")),
            "{v}"
        );
    }
    // a saved remote review lists, renames and discards without the network; reading its files needs the cache the open made
    let db = Store::open(&e.db.display().to_string()).unwrap();
    let id = db
        .open_review(
            "remote:https://github.com/o/r/pull/12",
            "Fix the cache",
            "abc",
            3,
        )
        .unwrap();
    assert_eq!(
        e.json(&["review", "list", "--kind", "remote"])["data"][0]["target"],
        "https://github.com/o/r/pull/12"
    );
    let (code, _, err) = e.fail(&["-r", &format!("#{id}"), "files"]);
    assert_eq!(code, 3, "{err}");
    assert!(err.contains("has not been opened on this machine"), "{err}");
    e.ok(&["review", "discard", &format!("#{id}"), "--yes"]);
    assert_eq!(db.recent_rows().unwrap().len(), 0);
}
