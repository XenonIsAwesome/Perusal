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

#[test]
fn discard_and_expire_need_a_yes_without_a_terminal() {
    let e = env(3);
    e.open();
    e.ok(&["viewed", "mark", "--all"]);
    let (code, _, err) = e.fail(&["review", "discard"]);
    assert_eq!(code, 7, "{err}");
    assert!(
        err.contains("error[needs_confirmation]") && err.contains("--yes"),
        "{err}"
    );
    // a dry run lists what would go and asks nothing
    let v = e.json(&["--dry-run", "review", "discard", "#1"]);
    assert_eq!(
        (v["data"]["count"].as_u64(), v["data"]["dry_run"].as_bool()),
        (Some(1), Some(true))
    );
    let app = Store::open(&e.db.display().to_string()).unwrap();
    assert_eq!(app.recent_rows().unwrap().len(), 1);
    // with --yes the review, its marks, and the current-review pointer go
    let v = e.json(&["review", "discard", "--yes"]);
    assert_eq!(v["data"]["reviews"][0]["id"], 1);
    assert!(app.recent_rows().unwrap().is_empty());
    assert!(app.viewed(1).unwrap().is_empty());
    assert_eq!(e.fail(&["review", "current"]).0, 3);
    // --submitted (ids are reused once the table is empty, so ask for the current one)
    e.open();
    app.set_state(
        e.json(&["review", "current"])["data"]["id"]
            .as_i64()
            .unwrap(),
        "submitted",
    )
    .unwrap();
    assert_eq!(e.fail(&["review", "discard", "--submitted"]).0, 7);
    assert_eq!(
        e.json(&["review", "discard", "--submitted", "--yes"])["data"]["count"],
        1
    );
    assert_eq!(
        e.json(&["review", "discard", "--submitted", "--yes"])["data"]["count"],
        0
    );
    // expire: only unpinned submitted or merged reviews older than --days; a fresh one is not old
    e.open();
    e.open(); // reopening stamps the time: this review is fresh
    app.set_state(
        e.json(&["review", "current"])["data"]["id"]
            .as_i64()
            .unwrap(),
        "submitted",
    )
    .unwrap();
    let v = e.json(&["review", "expire", "--dry-run"]);
    assert_eq!(v["data"]["count"], 0);
    std::thread::sleep(std::time::Duration::from_millis(1100)); // "older than 0 days" means opened before this second
    let v = e.json(&["review", "expire", "--days", "0", "--dry-run"]);
    assert_eq!(
        (v["data"]["count"].as_u64(), v["data"]["days"].as_u64()),
        (Some(1), Some(0))
    );
    assert_eq!(e.fail(&["review", "expire", "--days", "0"]).0, 7);
    e.ok(&["review", "pin"]);
    assert_eq!(
        e.json(&["review", "expire", "--days", "0", "--dry-run"])["data"]["count"],
        0,
        "pinned reviews never expire"
    );
    e.ok(&["review", "unpin"]);
    std::thread::sleep(std::time::Duration::from_millis(1100)); // working on a review stamps it as recently used
    assert_eq!(
        e.json(&["review", "expire", "--days", "0", "--yes"])["data"]["count"],
        1
    );
    assert!(app.recent_rows().unwrap().is_empty());
}

// ---- files ----

#[test]
fn files_lists_filters_sorts_and_pages() {
    let e = env(12);
    e.open();
    let (out, _) = e.ok(&["files", "--limit", "4"]);
    assert_golden("local_files_human", &e.norm(&out));
    let v = e.json(&[
        "files",
        "--limit",
        "3",
        "--fields",
        "path,additions,deletions,viewed",
    ]);
    assert_snapshot("local_files_json", &e.norm_json(&v));
    assert_eq!(v["page"]["total"], 12);
    assert_eq!(v["page"]["next_offset"], 3);
    assert_eq!(
        e.paths(&["files", "--filter", "path ~ /m1/", "--sort", "name desc"]),
        ["src/m11/f11.txt", "src/m10/f10.txt", "src/m1/f1.txt"]
    );
    assert_eq!(
        e.json(&["files", "--filter", "additions > 100", "--count"])["data"]["count"],
        0
    );
    let (_, err) = e.ok(&["files", "--filter", "additions > 100"]);
    assert!(err.contains("no results"), "{err}");
    // --fail-empty
    let (code, _, err) = e.fail(&["files", "--filter", "additions > 100", "--fail-empty"]);
    assert_eq!(code, 9, "{err}");
    assert!(err.contains("error[empty]"), "{err}");
    // errors say which part is wrong
    let (code, out, _) = e.fail(&["files", "--filter", "bogus >", "--json"]);
    assert_eq!(code, 2);
    let v: Value = serde_json::from_str(&out).unwrap();
    assert!(
        v["error"]["message"]
            .as_str()
            .unwrap()
            .starts_with("filter:"),
        "{v}"
    );
    assert_eq!(v["error"]["hint"], "perusal-cli filter fields");
    let (code, _, err) = e.fail(&["files", "--sort", "bogus"]);
    assert_eq!(code, 2);
    assert!(err.contains("sort:"), "{err}");
    let (code, _, err) = e.fail(&["files", "--fields", "nope"]);
    assert_eq!(code, 2, "{err}");
}

#[test]
fn files_paths_globs_and_a_missing_path_warns() {
    let e = env(12);
    e.open();
    assert_eq!(
        e.paths(&["files", "src/m2/f2.txt", "src/m3"]),
        ["src/m2/f2.txt", "src/m3/f3.txt"]
    );
    assert_eq!(
        e.paths(&["files", "src/m1*/*.txt"]),
        ["src/m1/f1.txt", "src/m10/f10.txt", "src/m11/f11.txt"]
    );
    // a name without a slash is a glob on the file name; a literal that is not a path matches nothing and warns
    assert_eq!(e.paths(&["files", "f9.*"]), ["src/m9/f9.txt"]);
    let v = e.json(&["files", "f9.txt"]);
    assert!(v["data"].as_array().unwrap().is_empty());
    assert_eq!(v["warnings"][0]["code"], "path_matched_nothing");
}

#[test]
fn files_group_tree_and_summary() {
    let e = env(12);
    e.open();
    let (out, _) = e.ok(&["files", "--group", "--limit", "3"]);
    assert_golden("local_files_group", &e.norm(&out));
    let v = e.json(&["files", "--group", "--limit", "2", "--fields", "batch,path"]);
    assert_eq!(v["data"][1]["batch"], 2);
    // `batch` is a field of every row, grouped or not (the skill's quick start asks for it)
    let v = e.json(&["files", "--limit", "2", "--fields", "path,batch"]);
    assert_eq!(v["data"][1]["batch"], 2);
    let (out, _) = e.ok(&["files", "--tree", "--limit", "9"]);
    assert_golden("local_files_tree", &e.norm(&out));
    let (out, _) = e.ok(&["files", "summary", "--top", "3"]);
    assert_golden("local_files_summary", &e.norm(&out));
    let v = e.json(&["files", "summary", "--top", "3"]);
    assert_snapshot("local_files_summary", &e.norm_json(&v));
    let v = e.json(&["files", "summary", "--by", "ext"]);
    assert_eq!(
        (
            v["data"]["groups"][0]["key"].as_str(),
            v["data"]["groups"][0]["files"].as_u64()
        ),
        (Some("txt"), Some(12))
    );
    let v = e.json(&["files", "summary", "--by", "dir", "--depth", "1"]);
    assert_eq!(
        (
            v["data"]["groups"][0]["key"].as_str(),
            v["data"]["groups_total"].as_u64()
        ),
        (Some("src/"), Some(1))
    );
    let v = e.json(&[
        "files",
        "summary",
        "--by",
        "status",
        "--filter",
        "path ~ /m1/",
    ]);
    assert_eq!(
        (
            v["data"]["totals"]["files"].as_u64(),
            v["data"]["groups"][0]["key"].as_str()
        ),
        (Some(3), Some("modified"))
    );
    let v = e.json(&["files", "summary", "--by", "language"]);
    assert_eq!(v["data"]["groups"][0]["key"], "(other)");
}

// ---- the shared selecting options behave the same in every command ----

#[test]
fn selecting_options_mean_the_same_in_files_and_viewed() {
    let e = env(12);
    e.open();
    e.ok(&["viewed", "mark", "src/m0/f0.txt", "src/m1/f1.txt"]);
    let first = perusal_gitops_rev(&e, "feature~0");
    let range = format!("{first}..feature");
    let sets: Vec<Vec<&str>> = vec![
        vec!["src/m1*/**"],
        vec!["--filter", "additions > 3 && !viewed"],
        vec!["--unviewed", "--filter", "path ~ /m[2-4]/"],
        vec!["--unviewed", "--exclude-noisy", "--sort", "name desc"],
        vec!["--commit", "feature"],
        vec!["--range", &range],
        vec!["--hide-ws", "src/m5"],
        vec!["--all"],
    ];
    for opts in sets {
        let mut files = vec!["files"];
        files.extend(&opts);
        let want = e.paths(&files);
        // `viewed list` shows the viewed files of a selection, and with --unviewed the others
        let base: Vec<&str> = opts
            .iter()
            .copied()
            .filter(|o| *o != "--unviewed")
            .collect();
        let mut a = vec!["viewed", "list", "--unviewed"];
        a.extend(&base);
        let mut b = vec!["viewed", "list"];
        b.extend(&base);
        let (unviewed, viewed) = (e.paths(&a), e.paths(&b));
        let mut want = want;
        want.sort();
        let mut got: Vec<String> = if opts.contains(&"--unviewed") {
            unviewed
        } else {
            unviewed.into_iter().chain(viewed).collect()
        };
        got.sort();
        assert_eq!(got, want, "{opts:?}");
    }
    // marking by the same selection marks exactly what listing it showed
    let want = e.paths(&["files", "--unviewed", "--filter", "path ~ /m[2-4]/"]);
    let v = e.json(&[
        "viewed",
        "mark",
        "--unviewed",
        "--filter",
        "path ~ /m[2-4]/",
    ]);
    assert_eq!(v["data"]["paths"].as_array().unwrap().len(), want.len());
    assert_eq!(v["data"]["marked"], want.len());
    assert!(e
        .paths(&["files", "--unviewed", "--filter", "path ~ /m[2-4]/"])
        .is_empty());
}

fn perusal_gitops_rev(e: &Env, rev: &str) -> String {
    let o = std::process::Command::new("git")
        .args(["rev-parse", rev])
        .current_dir(&e.repo)
        .output()
        .unwrap();
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}

#[test]
fn presets_saved_views_and_commit_scope_apply_only_when_named() {
    let e = env(12);
    e.open();
    // a preset in the same file the desktop app reads
    let cfg = e.h.path().join(".config/perusal");
    std::fs::create_dir_all(&cfg).unwrap();
    std::fs::write(
        cfg.join("presets.toml"),
        "[global]\ndefault = \"big\"\n[global.presets.big]\nfilter = \"path ~ /m1/\"\nsort = \"name desc\"\n",
    )
    .unwrap();
    assert_eq!(
        e.paths(&["files", "--preset", "default"]),
        ["src/m11/f11.txt", "src/m10/f10.txt", "src/m1/f1.txt"]
    );
    assert_eq!(
        e.paths(&["files", "--preset", "big", "--filter", "path ~ /m10/"]),
        ["src/m10/f10.txt"],
        "an explicit filter replaces the preset's"
    );
    assert_eq!(e.fail(&["files", "--preset", "nope"]).0, 3);
    assert_eq!(e.paths(&["files"]).len(), 12, "nothing implicit");
    // the saved view, only with --saved
    e.ok(&["review", "view", "--preset", "big"]);
    assert_eq!(e.paths(&["files", "--saved"]).len(), 3);
    assert_eq!(e.paths(&["files"]).len(), 12);
    // conflicting options are usage errors
    assert_eq!(e.fail(&["files", "--saved", "--preset", "big"]).0, 2);
    assert_eq!(e.fail(&["files", "--all", "--filter", "x"]).0, 2);
    // a commit that is not part of the review
    let (code, _, err) = e.fail(&["files", "--commit", "main"]);
    assert_eq!(code, 3, "{err}");
    let (code, _, _) = e.fail(&["files", "--range", "nonsense"]);
    assert_eq!(code, 2);
}

// ---- batches, groups, rules, viewed ----

#[test]
fn batches_walk_with_a_saved_position_and_mark_as_they_go() {
    let e = env(5);
    e.open();
    let (out, _) = e.ok(&["batch", "list"]);
    assert_golden("local_batch_list", &e.norm(&out));
    let v = e.json(&["batch", "list"]);
    assert_snapshot("local_batch_list", &e.norm_json(&v));
    let (out, _) = e.ok(&["batch", "show"]);
    assert_golden("local_batch_show", &e.norm(&out));
    // next never marks by itself, saves the position, and wraps
    let (out, _) = e.ok(&["batch", "next"]);
    assert_golden("local_batch_next", &e.norm(&out));
    assert_eq!(e.json(&["viewed", "progress"])["data"]["viewed"], 0);
    assert_eq!(
        e.json(&["batch", "show"])["data"]["batch"],
        2,
        "the position was saved"
    );
    let app = Store::open(&e.db.display().to_string()).unwrap();
    assert_eq!(
        app.position(1).unwrap().unwrap().0.as_deref(),
        Some("src/m1/f1.txt")
    );
    let v = e.json(&["batch", "back"]);
    assert_eq!(
        (v["data"]["batch"].as_u64(), v["data"]["moved"].as_bool()),
        (Some(1), Some(true))
    );
    let (_, err) = e.ok(&["batch", "back"]);
    assert!(err.contains("warning[at_first_batch]"), "{err}");
    assert_eq!(e.json(&["batch", "show", "3"])["data"]["batch"], 3);
    assert_eq!(e.fail(&["batch", "show", "9"]).0, 2);
    // --dry-run moves nothing
    let v = e.json(&["--dry-run", "batch", "next", "--mark"]);
    assert_eq!(
        (
            v["data"]["dry_run"].as_bool(),
            v["data"]["marked"].as_array().unwrap().len()
        ),
        (Some(true), 1)
    );
    assert_eq!(e.json(&["viewed", "progress"])["data"]["viewed"], 0);
    // walk the whole review: mark as we leave each batch, wrapping once at the end
    e.ok(&["batch", "show", "1"]);
    let mut seen = vec![];
    for _ in 0..5 {
        let v = e.json(&["batch", "next", "--mark", "--unviewed"]);
        seen.push(v["data"]["batch"].as_u64().unwrap());
    }
    let p = e.json(&["viewed", "progress"]);
    assert_eq!(
        (p["data"]["viewed"].as_u64(), p["data"]["total"].as_u64()),
        (Some(5), Some(5))
    );
    assert!(seen.len() == 5, "{seen:?}");
    let (_, err) = e.ok(&["batch", "next", "--unviewed"]);
    assert!(err.contains("warning[all_viewed]"), "{err}");
}

#[test]
fn manual_groups_and_grouping_rules() {
    let e = env(6);
    e.open();
    let v = e.json(&["batch", "group", "src/m0/f0.txt", "src/m3/f3.txt"]);
    assert_eq!(
        (v["data"]["kind"].as_str(), v["data"]["files"].as_u64()),
        (Some("manual"), Some(2))
    );
    assert_eq!(e.json(&["batch", "list", "--count"])["data"]["count"], 5);
    // the same groups the app saved: by path, in the groups table
    let app = Store::open(&e.db.display().to_string()).unwrap();
    assert_eq!(
        app.load_groups(1).unwrap(),
        vec![vec![
            "src/m0/f0.txt".to_string(),
            "src/m3/f3.txt".to_string()
        ]]
    );
    // marking the batch marks both files
    e.ok(&["batch", "show", "1"]);
    assert_eq!(e.json(&["viewed", "mark"])["data"]["marked"], 2);
    // errors
    assert_eq!(
        e.fail(&["batch", "group", "src/m0/f0.txt"]).0,
        2,
        "a batch needs two files"
    );
    assert_eq!(
        e.fail(&["batch", "group", "src/m0/f0.txt", "nope/*.rs"]).0,
        3
    );
    let v = e.json(&["--dry-run", "batch", "ungroup", "--all"]);
    assert_eq!(v["data"]["dissolved"], 1);
    assert_eq!(app.load_groups(1).unwrap().len(), 1);
    e.ok(&["batch", "ungroup", "src/m3/f3.txt"]);
    assert!(app.load_groups(1).unwrap().is_empty());
    let (_, err) = e.ok(&["batch", "ungroup", "--all"]);
    assert!(err.contains("warning[no_manual_batch]"), "{err}");

    // rules: the settings file is the app's
    let (out, _) = e.ok(&["rules", "list"]);
    assert!(out.contains("c-cpp") && out.contains("rust-tests"), "{out}");
    let pat = r"^(?:.*/)?(?P<stem>[^/]+?)(?:_test)?\.go$";
    assert_eq!(
        e.fail(&["rules", "add", "go", "--pattern", "no stem here"])
            .0,
        2
    );
    assert_eq!(e.fail(&["rules", "add", "go", "--pattern", "("]).0, 2);
    e.ok(&["--dry-run", "rules", "add", "go", "--pattern", pat]);
    assert!(
        !e.h.path().join(".config/perusal/settings.toml").exists(),
        "a dry run writes nothing"
    );
    e.ok(&[
        "rules",
        "add",
        "go",
        "--label",
        "Go with tests",
        "--pattern",
        pat,
    ]);
    assert_eq!(
        e.fail(&["rules", "add", "go", "--pattern", pat]).0,
        2,
        "ids are unique"
    );
    let v = e.json(&["rules", "list"]);
    assert_eq!(v["data"].as_array().unwrap().len(), 6);
    assert_eq!(v["data"][5]["id"], "go");
    // test: before saving (a pattern) and after (an id)
    let v = e.json(&["rules", "test", r"(?P<stem>f[0-5])\.txt$"]);
    assert_eq!(
        (
            v["data"]["matched"].as_u64(),
            v["data"]["groups"].as_array().map(Vec::len)
        ),
        (Some(6), Some(0))
    );
    let v = e.json(&["rules", "test", "c-cpp"]);
    assert_eq!(v["data"]["matched"], 0);
    assert_eq!(e.fail(&["rules", "test", "no-such-rule-or-pattern"]).0, 2);
    // enable, disable, remove
    assert_eq!(
        e.json(&["rules", "disable", "c-cpp"])["data"]["changed"],
        true
    );
    assert_eq!(
        e.json(&["rules", "disable", "c-cpp"])["data"]["changed"],
        false
    );
    e.ok(&["rules", "enable", "c-cpp"]);
    assert_eq!(e.fail(&["rules", "remove", "go"]).0, 7);
    assert_eq!(
        e.fail(&["rules", "remove", "c-cpp", "--yes"]).0,
        2,
        "built-in rules can only be disabled"
    );
    assert_eq!(e.fail(&["rules", "remove", "nope", "--yes"]).0, 3);
    e.ok(&["rules", "remove", "go", "--yes"]);
    assert_eq!(
        e.json(&["rules", "list"])["data"].as_array().unwrap().len(),
        5
    );
    // the file stays a settings file the app reads
    let text = std::fs::read_to_string(e.h.path().join(".config/perusal/settings.toml")).unwrap();
    assert!(text.contains("c-cpp"), "{text}");
    // a broken settings file is not overwritten
    std::fs::write(
        e.h.path().join(".config/perusal/settings.toml"),
        "group_rules = [[[",
    )
    .unwrap();
    assert_eq!(e.fail(&["rules", "add", "again", "--pattern", pat]).0, 2);
    assert_eq!(
        std::fs::read_to_string(e.h.path().join(".config/perusal/settings.toml")).unwrap(),
        "group_rules = [[["
    );
}

#[test]
fn grouping_follows_the_group_related_setting_and_rules() {
    let h = tempfile::tempdir().unwrap();
    let repo = h.path().join("repo");
    std::fs::create_dir_all(repo.join("a")).unwrap();
    std::fs::create_dir_all(repo.join("b")).unwrap();
    git(h.path(), &["init", "-q", "-b", "main", "repo"]);
    std::fs::write(repo.join("README"), "x\n").unwrap();
    git(&repo, &["add", "-A"]);
    git(&repo, &["commit", "-q", "-m", "base"]);
    git(&repo, &["checkout", "-q", "-b", "feat"]);
    for f in ["a/foo.h", "b/foo.cpp", "c.txt"] {
        std::fs::write(repo.join(f), "x\n").unwrap();
    }
    git(&repo, &["add", "-A"]);
    git(&repo, &["commit", "-q", "-m", "files"]);
    let db = h.path().join("db.sqlite");
    let run = |args: &[&str]| {
        let o = cli(h.path())
            .env("PERUSAL_DB", &db)
            .current_dir(&repo)
            .args(args)
            .assert()
            .success()
            .get_output()
            .clone();
        String::from_utf8_lossy(&o.stdout).to_string()
    };
    run(&["review", "open", ".", "-q"]);
    let count = |extra: &[&str]| {
        let mut a = vec!["batch", "list", "--count", "--json"];
        a.extend(extra);
        serde_json::from_str::<Value>(&run(&a)).unwrap()["data"]["count"]
            .as_u64()
            .unwrap()
    };
    assert_eq!(count(&[]), 3, "grouping is off by default");
    assert_eq!(
        count(&["--group", "on"]),
        2,
        "foo.h and foo.cpp batch together"
    );
    assert_eq!(count(&["--group", "off"]), 3);
    std::fs::create_dir_all(h.path().join(".config/perusal")).unwrap();
    std::fs::write(
        h.path().join(".config/perusal/settings.toml"),
        "group_related = true\n",
    )
    .unwrap();
    assert_eq!(count(&[]), 2, "the setting the desktop app has");
    let t: Value = serde_json::from_str(&run(&["rules", "test", "c-cpp", "--json"])).unwrap();
    assert_eq!(t["data"]["groups"][0]["stem"], "foo");
    assert_eq!(t["data"]["groups"][0]["files"].as_array().unwrap().len(), 2);
    let f: Value = serde_json::from_str(&run(&[
        "files",
        "--group",
        "--fields",
        "batch,path",
        "--json",
    ]))
    .unwrap();
    assert_eq!(f["data"][0]["batch"], f["data"][1]["batch"]);
}

#[test]
fn viewed_mark_unmark_list_progress() {
    let e = env(8);
    e.open();
    let v = e.json(&["viewed", "mark"]);
    assert_eq!(
        (
            v["data"]["marked"].as_u64(),
            v["data"]["selection"].as_str()
        ),
        (Some(1), Some("the current batch"))
    );
    assert_eq!(
        e.json(&["viewed", "mark"])["data"]["already"],
        1,
        "marking twice changes nothing"
    );
    let v = e.json(&["viewed", "mark", "src/m1*/**", "--sync"]);
    assert_eq!(v["data"]["marked"], 1, "src/m1* is the folder m1 here");
    assert!(v["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .any(|w| w["code"] == "sync_not_supported"));
    let v = e.json(&["viewed", "mark", "--filter", "path ~ /m[1-3]/"]);
    assert_eq!(
        (v["data"]["marked"].as_u64(), v["data"]["already"].as_u64()),
        (Some(2), Some(1))
    );
    assert_eq!(e.json(&["viewed", "progress"])["data"]["viewed"], 4);
    assert_eq!(
        e.ok(&["viewed", "progress"]).0.trim(),
        "4 / 8 viewed (50.0%)"
    );
    assert_eq!(
        e.paths(&["viewed", "list"]),
        [
            "src/m0/f0.txt",
            "src/m1/f1.txt",
            "src/m2/f2.txt",
            "src/m3/f3.txt"
        ]
    );
    assert_eq!(e.paths(&["viewed", "list", "--unviewed"]).len(), 4);
    // dry run, then unmark
    let v = e.json(&["--dry-run", "viewed", "mark", "--all"]);
    assert_eq!(
        (
            v["data"]["marked"].as_u64(),
            v["data"]["progress"]["viewed"].as_u64()
        ),
        (Some(4), Some(8))
    );
    assert_eq!(e.json(&["viewed", "progress"])["data"]["viewed"], 4);
    assert_eq!(
        e.json(&["viewed", "unmark", "--filter", "viewed"])["data"]["marked"],
        4
    );
    assert_eq!(e.json(&["viewed", "progress"])["data"]["viewed"], 0);
}

#[test]
fn noisy_files_can_be_left_out_of_listings_marking_and_progress() {
    let h = tempfile::tempdir().unwrap();
    let repo = h.path().join("repo");
    git(h.path(), &["init", "-q", "-b", "main", "repo"]);
    std::fs::write(repo.join("a.rs"), "a\n").unwrap();
    git(&repo, &["add", "-A"]);
    git(&repo, &["commit", "-q", "-m", "base"]);
    git(&repo, &["checkout", "-q", "-b", "feat"]);
    for (f, t) in [
        ("a.rs", "a\nb\n"),
        ("b.rs", "x\n"),
        ("Cargo.lock", "lock\n"),
        ("app.min.js", "m\n"),
    ] {
        std::fs::write(repo.join(f), t).unwrap();
    }
    git(&repo, &["add", "-A"]);
    git(&repo, &["commit", "-q", "-m", "files"]);
    let db = h.path().join("db.sqlite");
    let run = |args: &[&str]| -> Value {
        let o = cli(h.path())
            .env("PERUSAL_DB", &db)
            .current_dir(&repo)
            .args(args)
            .arg("--json")
            .assert()
            .success()
            .get_output()
            .clone();
        serde_json::from_slice(&o.stdout).unwrap()
    };
    run(&["review", "open", "."]);
    let n = |v: Value| v["data"].as_array().unwrap().len();
    assert_eq!(n(run(&["files"])), 4);
    assert_eq!(n(run(&["files", "--exclude-noisy"])), 2);
    assert_eq!(n(run(&["files", "--filter", "noisy"])), 2);
    assert_eq!(
        run(&["viewed", "mark", "--all", "--exclude-noisy"])["data"]["marked"],
        2
    );
    let p = run(&["viewed", "progress"]);
    assert_eq!(
        (p["data"]["viewed"].as_u64(), p["data"]["total"].as_u64()),
        (Some(2), Some(4))
    );
    assert_eq!(
        (
            p["data"]["excluding_noisy"]["viewed"].as_u64(),
            p["data"]["excluding_noisy"]["total"].as_u64()
        ),
        (Some(2), Some(2))
    );
    let p = run(&["viewed", "progress", "--exclude-noisy"]);
    assert_eq!(
        (p["data"]["viewed"].as_u64(), p["data"]["total"].as_u64()),
        (Some(2), Some(2))
    );
}

// ---- state is the desktop app's ----

#[test]
fn what_the_cli_does_shows_in_the_apps_store_and_the_other_way_round() {
    let e = env(4);
    e.open();
    e.ok(&["viewed", "mark", "src/m0/f0.txt"]);
    e.ok(&["review", "rename", "Mine"]);
    e.ok(&["review", "pin"]);
    e.ok(&[
        "review",
        "view",
        "--filter",
        "additions > 0",
        "--sort",
        "name asc",
    ]);
    e.ok(&["batch", "group", "src/m1/f1.txt", "src/m2/f2.txt"]);
    e.ok(&["batch", "next"]);
    // the desktop app opens the same file the same way (Store::open on the shared path)
    let app = Store::open(&e.db.display().to_string()).unwrap();
    let rows = app.recent_rows().unwrap();
    assert_eq!(rows.len(), 1);
    let r = &rows[0];
    assert_eq!(
        r.key,
        format!("local:{}#feature", e.repo.display()),
        "the app's key format"
    );
    assert_eq!(
        (
            r.title.as_str(),
            r.viewed,
            r.total,
            r.pinned,
            r.state.as_str()
        ),
        ("Mine", 1, 4, true, "open")
    );
    assert_eq!(
        app.pinned_head(r.id).unwrap(),
        perusal_gitops::git(&e.repo, &["rev-parse", "feature"])
            .unwrap()
            .trim(),
        "the review is pinned to a commit"
    );
    assert_eq!(app.viewed(r.id).unwrap(), ["src/m0/f0.txt"]);
    assert_eq!(
        app.ui(r.id).unwrap(),
        Some(("additions > 0".into(), "name asc".into()))
    );
    assert_eq!(app.load_groups(r.id).unwrap().len(), 1);
    assert!(app.position(r.id).unwrap().is_some());
    // and what the app writes, the CLI reads: marks, a draft, the saved view
    app.set_viewed(r.id, "src/m3/f3.txt", true).unwrap();
    app.add_draft(
        r.id,
        Some("src/m3/f3.txt"),
        Some((1, 1)),
        "app comment",
        false,
    )
    .unwrap();
    let show = e.json(&["review", "show"]);
    assert_eq!(
        (
            show["data"]["viewed"].as_u64(),
            show["data"]["drafts"].as_u64()
        ),
        (Some(2), Some(1))
    );
    assert_eq!(
        e.json(&["files", "--filter", "viewed", "--count"])["data"]["count"],
        2
    );
}

#[test]
fn a_review_made_by_the_app_is_the_same_review_for_the_cli() {
    let e = env(3);
    let app = Store::open(&e.db.display().to_string()).unwrap();
    // exactly what Model::open_local writes
    let id = app
        .open_review(
            &format!("local:{}#feature", e.repo.display()),
            "feature (local)",
            "feature",
            3,
        )
        .unwrap();
    app.set_viewed(id, "src/m1/f1.txt", true).unwrap();
    app.add_draft(id, Some("src/m2/f2.txt"), Some((1, 2)), "x", true)
        .unwrap();
    let v = e.json(&["review", "open", &e.target()]);
    assert_eq!(v["data"]["id"], id, "one review, not two");
    assert_eq!(
        (
            v["data"]["viewed"].as_u64(),
            v["data"]["drafts"].as_u64(),
            v["data"]["ai_drafts"].as_u64()
        ),
        (Some(1), Some(1), Some(1))
    );
    assert_eq!(app.recent_rows().unwrap().len(), 1);
    assert_eq!(e.paths(&["files", "--filter", "viewed"]), ["src/m1/f1.txt"]);
    assert_eq!(e.paths(&["files", "--filter", "ai"]), ["src/m2/f2.txt"]);
}

// ---- resolving the review ----

#[test]
fn no_review_selected_and_other_resolution_errors() {
    let e = env(3);
    let h = tempfile::tempdir().unwrap();
    let mut c = cli(h.path());
    c.env("PERUSAL_DB", &e.db);
    let o = c.args(["files"]).assert().code(2).get_output().clone();
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(
        err.contains("error[invalid_input] no review selected"),
        "{err}"
    );
    // from inside the repository, without opening anything, the checked-out branch is the review
    git(&e.repo, &["checkout", "-q", "feature"]);
    assert_eq!(e.json(&["files", "--count"])["data"]["count"], 3);
    assert_eq!(
        e.fail(&["review", "current"]).0,
        3,
        "using a review implicitly does not make it current"
    );
    assert_eq!(e.json(&["review", "list"])["data"][0]["id"], 1);
}

// ---- golden output and JSON snapshots of the remaining commands ----

#[test]
fn golden_output_of_viewed_rules_view_batch_and_discard() {
    let e = env(6);
    e.open();
    // viewed
    let (out, _) = e.ok(&["viewed", "mark", "src/m0/f0.txt", "src/m1/f1.txt"]);
    assert_golden("local_viewed_mark", &e.norm(&out));
    let v = e.json(&["viewed", "mark", "--filter", "path ~ /m[1-3]/"]);
    assert_snapshot("local_viewed_mark", &e.norm_json(&v));
    let (out, _) = e.ok(&["viewed", "list"]);
    assert_golden("local_viewed_list", &e.norm(&out));
    let v = e.json(&["viewed", "progress"]);
    assert_snapshot("local_viewed_progress", &e.norm_json(&v));
    let (out, _) = e.ok(&["viewed", "unmark", "--all"]);
    assert_golden("local_viewed_unmark", &e.norm(&out));
    // the saved view
    let (out, _) = e.ok(&[
        "review",
        "view",
        "--filter",
        "path ~ /m[0-3]/",
        "--sort",
        "name desc",
    ]);
    assert_golden("local_review_view", &e.norm(&out));
    let v = e.json(&["review", "view"]);
    assert_snapshot("local_review_view", &e.norm_json(&v));
    // batches: a manual group, then back
    let (out, _) = e.ok(&["batch", "group", "src/m0/f0.txt", "src/m1/f1.txt"]);
    assert_golden("local_batch_group", &e.norm(&out));
    let v = e.json(&["batch", "next"]);
    assert_snapshot("local_batch_next", &e.norm_json(&v));
    let (out, _) = e.ok(&["batch", "back"]);
    assert_golden("local_batch_back", &e.norm(&out));
    // grouping rules
    let (out, _) = e.ok(&["rules", "list"]);
    assert_golden("local_rules_list", &e.norm(&out));
    let v = e.json(&["rules", "test", "rust-tests"]);
    assert_snapshot("local_rules_test", &e.norm_json(&v));
    let (out, _) = e.ok(&["rules", "test", r"(?P<stem>f[0-9])\.txt$"]);
    assert_golden("local_rules_test", &e.norm(&out));
    // discarding
    let (out, _) = e.ok(&["--dry-run", "review", "discard"]);
    assert_golden("local_review_discard_dry_run", &e.norm(&out));
    let (code, _, err) = e.fail(&["review", "discard"]);
    assert_eq!(code, 7);
    assert_golden("local_review_discard_refused", &e.norm(&err));
    let v = e.json(&["review", "current"]);
    assert_snapshot("local_review_current", &e.norm_json(&v));
    assert_eq!(
        e.ok(&["review", "current", "--short"]).0,
        format!("{}\n", e.target())
    );
}

// ---- new commits on the branch (PER-61) ----

#[test]
fn a_moved_branch_is_reported_until_review_open_takes_the_new_commits() {
    let e = env(4);
    git(&e.repo, &["checkout", "-q", "feature"]);
    e.open();
    let rev = |r: &str| {
        let sha = perusal_gitops::git(&e.repo, &["rev-parse", r]).unwrap();
        sha.trim().to_string()
    };
    let old = rev("feature");
    std::fs::write(e.repo.join("late.txt"), "late\n").unwrap();
    git(&e.repo, &["add", "-A"]);
    git(&e.repo, &["commit", "-qm", "late"]);
    let warned = |v: &Value| {
        v["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|w| w["code"] == "branch_moved")
    };

    // reading commands stay on the pinned commit and say so
    for args in [&["files"][..], &["comment", "list"], &["review", "show"]] {
        let v = e.json(args);
        assert!(warned(&v), "{args:?}: {v}");
        assert!(
            old.starts_with(v["review"]["head"].as_str().unwrap()),
            "{args:?}: {v}"
        );
    }
    assert!(!e.paths(&["files"]).contains(&"late.txt".to_string()));
    // the old `draft` command anchors on the pinned commit too
    let repo = e.repo.display().to_string();
    let v = e.json(&["draft", &repo, "feature", "old form"]);
    assert!(warned(&v), "{v}");
    assert!(
        old.starts_with(v["review"]["head"].as_str().unwrap()),
        "{v}"
    );
    let (show, _) = e.ok(&["review", "show"]);
    assert!(show.contains("  branch    is at "), "{show}");

    let v = e.json(&["review", "open", &e.target()]);
    assert_eq!(v["data"]["head"], rev("feature").as_str());
    assert!(!warned(&v), "{v}");
    assert!(e.paths(&["files"]).contains(&"late.txt".to_string()));
}

#[test]
fn the_old_command_forms_keep_the_base_the_review_was_opened_with() {
    let e = env(12);
    git(&e.repo, &["checkout", "-q", "feature"]);
    std::fs::write(e.repo.join("only.txt"), "x\n").unwrap();
    git(&e.repo, &["add", "-A"]);
    git(&e.repo, &["commit", "-qm", "only"]);
    e.ok(&["review", "open", &e.target(), "--base", "feature~1", "-q"]);
    let total = || {
        Store::open(e.db.to_str().unwrap())
            .unwrap()
            .recent()
            .unwrap()[0]
            .3
    };
    assert_eq!(total(), 1);
    e.ok(&["view", e.repo.to_str().unwrap(), "feature", "only.txt"]);
    assert_eq!(total(), 1);
}

#[test]
#[cfg(unix)]
fn gui_open_does_not_hand_the_app_the_base_of_a_deleted_review() {
    use std::os::unix::fs::PermissionsExt;
    let e = env(12);
    e.ok(&["review", "open", &e.target(), "--base", "main", "-q"]);
    let store = Store::open(e.db.to_str().unwrap()).unwrap();
    let id = store.recent().unwrap()[0].0;
    store.discard(id).unwrap(); // as the app's Delete does
    let got = e.h.path().join("gui-args");
    let app = e.h.path().join("app.sh");
    std::fs::write(
        &app,
        format!("#!/bin/sh\necho \"$@\" > '{}'\n", got.display()),
    )
    .unwrap();
    std::fs::set_permissions(&app, std::fs::Permissions::from_mode(0o755)).unwrap();
    e.cmd()
        .env("PERUSAL_GUI", &app)
        .env("XDG_RUNTIME_DIR", e.h.path())
        .args(["gui", "open", &e.target()])
        .assert()
        .success();
    let mut args = String::new();
    for _ in 0..100 {
        args = std::fs::read_to_string(&got).unwrap_or_default();
        if !args.is_empty() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert!(
        args.contains("feature") && !args.contains("--base"),
        "{args}"
    );
}
