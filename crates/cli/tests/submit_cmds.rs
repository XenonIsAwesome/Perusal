//! `submit` on a local branch: preflight and dry run, the export, the state transitions, verdict validation. Everything runs the real
//! binary against a temporary repository and database and reads the result back through `perusal_core::store::Store`, which is how
//! the desktop app sees it.
mod common;
use common::{assert_golden, assert_snapshot, cli, git};
use perusal_core::store::Store;
use serde_json::Value;
use std::path::PathBuf;

struct Env {
    home: tempfile::TempDir,
    repo: PathBuf,
    db: PathBuf,
}

/// `a.txt` has 30 lines and line 10 changes on `feature`, so the diff (3 lines of context) covers lines 7-13 on both sides.
fn env() -> Env {
    let home = tempfile::tempdir().unwrap();
    let repo = home.path().join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-q", "-b", "main"]);
    let body: String = (1..=30).map(|i| format!("line {i}\n")).collect();
    std::fs::write(repo.join("a.txt"), &body).unwrap();
    std::fs::write(repo.join("b.txt"), "b\n").unwrap();
    git(&repo, &["add", "-A"]);
    git(&repo, &["commit", "-q", "-m", "base"]);
    git(&repo, &["checkout", "-q", "-b", "feature"]);
    std::fs::write(
        repo.join("a.txt"),
        body.replace("line 10\n", "changed 10\n"),
    )
    .unwrap();
    std::fs::write(repo.join("b.txt"), "b2\n").unwrap();
    git(&repo, &["commit", "-qam", "change"]);
    let db = home.path().join("shared.sqlite");
    Env { home, repo, db }
}

impl Env {
    fn cmd(&self, args: &[&str]) -> assert_cmd::Command {
        let mut c = cli(self.home.path());
        c.env("PERUSAL_DB", &self.db)
            .arg("-C")
            .arg(&self.repo)
            .args(args);
        c
    }
    fn json(&self, args: &[&str]) -> (i32, Value) {
        let mut a = vec!["--json"];
        a.extend(args);
        let o = self.cmd(&a).output().unwrap();
        let v = serde_json::from_slice(&o.stdout)
            .unwrap_or_else(|e| panic!("{args:?}: {e}: {}", String::from_utf8_lossy(&o.stdout)));
        (o.status.code().unwrap(), v)
    }
    fn ok(&self, args: &[&str]) -> Value {
        let (code, v) = self.json(args);
        assert_eq!(code, 0, "{args:?}: {v}");
        v
    }
    fn store(&self) -> (Store, i64) {
        let s = Store::open(&self.db.display().to_string()).unwrap();
        let id = s.recent_rows().unwrap()[0].id;
        (s, id)
    }
    fn state(&self) -> String {
        let (s, _) = self.store();
        s.recent_rows().unwrap()[0].state.clone()
    }
    fn drafts(&self) -> usize {
        let (s, r) = self.store();
        s.drafts(r).unwrap().len()
    }
    /// One inline draft (in the diff), one outside the diff, one general, one on the old side.
    fn four_drafts(&self) {
        self.ok(&[
            "comment",
            "add",
            "--path",
            "a.txt",
            "--line",
            "10",
            "In the diff.",
        ]);
        self.ok(&[
            "comment",
            "add",
            "--path",
            "a.txt",
            "--line",
            "25",
            "Outside the diff.",
        ]);
        self.ok(&["comment", "add", "General note."]);
        self.ok(&[
            "comment",
            "add",
            "--path",
            "a.txt",
            "--line",
            "10",
            "--old",
            "Old side.",
        ]);
    }
    fn unfinished(&self) -> usize {
        self.ok(&["review", "list", "--unfinished"])["data"]
            .as_array()
            .unwrap()
            .len()
    }
}

fn data(v: &Value) -> &Value {
    &v["data"]
}

fn stdout(o: &std::process::Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned()
}

#[test]
fn dry_run_reports_the_counts_and_changes_nothing() {
    let e = env();
    e.four_drafts();
    let v = e.ok(&["submit", "--dry-run", "--summary", "Looks fine."]);
    let d = data(&v);
    let p = &d["preflight"];
    assert_eq!(p["head_current"]["status"], "n/a");
    let c = &p["drafts"];
    assert_eq!(
        (
            c["total"].as_u64(),
            c["inline"].as_u64(),
            c["general"].as_u64(),
            c["folded"].as_u64()
        ),
        (Some(4), Some(2), Some(1), Some(1))
    );
    assert_eq!(d["payload"]["comments"], 4);
    assert_eq!(d["submitted"], false);
    assert_eq!(d["dry_run"], true);
    assert_eq!(d["would"]["delete_drafts"], 4);
    assert_eq!(p["progress"]["status"], "warn");
    let codes: Vec<&str> = v["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|w| w["code"].as_str().unwrap())
        .collect();
    assert_eq!(codes, ["outside_diff", "progress"]);
    // nothing changed
    assert_eq!(e.drafts(), 4);
    assert_eq!(e.state(), "open");
    // the payload without the machine-specific parts
    let mut snap = d.clone();
    snap.as_object_mut().unwrap().remove("summary");
    assert_snapshot("submit_dry_run", &snap);
}

#[test]
fn dry_run_human_text_is_the_preflight() {
    let e = env();
    e.four_drafts();
    let o = e
        .cmd(&["--color", "never", "submit", "--dry-run"])
        .output()
        .unwrap();
    assert!(o.status.success());
    assert_golden("submit_dry_run_human", &stdout(&o));
}

#[test]
fn the_export_is_what_the_app_writes_and_the_review_becomes_submitted() {
    let e = env();
    e.four_drafts();
    let app = {
        let (s, r) = e.store();
        s.export_markdown(r).unwrap()
    };
    let o = e.cmd(&["submit", "--summary", "Done."]).output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert_eq!(stdout(&o), app, "stdout is the Markdown itself");
    assert_golden("submit_local_markdown", &stdout(&o));
    assert_eq!(e.drafts(), 0, "drafts are deleted");
    assert_eq!(e.state(), "submitted");
    assert_eq!(e.unfinished(), 0, "a submitted review is finished");
}

#[test]
fn json_output_carries_the_markdown_and_the_outcome() {
    let e = env();
    e.four_drafts();
    let app = {
        let (s, r) = e.store();
        s.export_markdown(r).unwrap()
    };
    let v = e.ok(&["submit", "--verdict", "approve"]);
    let d = data(&v);
    assert_eq!(d["markdown"], app.as_str());
    assert_eq!(
        (
            d["submitted"].as_bool(),
            d["drafts_deleted"].as_u64(),
            d["state"].as_str()
        ),
        (Some(true), Some(4), Some("submitted"))
    );
}

#[test]
fn out_writes_a_file_and_keep_drafts_keeps_them() {
    let e = env();
    e.four_drafts();
    let app = {
        let (s, r) = e.store();
        s.export_markdown(r).unwrap()
    };
    let out = e.home.path().join("review.md");
    let v = e.ok(&["submit", "--keep-drafts", "--out", out.to_str().unwrap()]);
    assert_eq!(std::fs::read_to_string(&out).unwrap(), app);
    assert!(
        data(&v).get("markdown").is_none(),
        "the text is in the file, not the envelope"
    );
    assert_eq!(data(&v)["drafts_deleted"], 0);
    assert_eq!(e.drafts(), 4, "--keep-drafts");
    assert_eq!(e.state(), "submitted");
}

#[test]
fn a_file_that_cannot_be_written_loses_nothing() {
    let e = env();
    e.four_drafts();
    let bad = e.home.path().join("no-such-dir").join("x.md");
    let (code, v) = e.json(&["submit", "--out", bad.to_str().unwrap()]);
    assert_eq!(code, 1, "{v}");
    assert_eq!(v["error"]["code"], "internal");
    assert_eq!(e.drafts(), 4);
    assert_eq!(e.state(), "open");
}

#[test]
fn new_work_reopens_a_submitted_review() {
    let e = env();
    e.four_drafts();
    e.cmd(&["submit"]).assert().success();
    assert_eq!(e.state(), "submitted");
    e.ok(&["comment", "add", "One more thing."]);
    assert_eq!(e.state(), "open");
    assert_eq!(e.unfinished(), 1);
    // a second round starts from the new draft only
    let o = e.cmd(&["submit"]).output().unwrap();
    assert!(stdout(&o).contains("One more thing."));
    assert!(!stdout(&o).contains("In the diff."));
}

#[test]
fn comments_outside_the_diff_stay_in_place_in_the_export_and_are_warned_about() {
    let e = env();
    e.ok(&[
        "comment",
        "add",
        "--path",
        "a.txt",
        "--line",
        "25",
        "Far from the change.",
    ]);
    let v = e.ok(&["submit", "--dry-run"]);
    assert_eq!(data(&v)["preflight"]["drafts"]["folded"], 1);
    assert_eq!(data(&v)["preflight"]["drafts"]["inline"], 0);
    let w = v["warnings"].as_array().unwrap();
    assert!(w.iter().any(|w| w["code"] == "outside_diff"));
    let o = e.cmd(&["submit"]).output().unwrap();
    assert!(stdout(&o).contains("**`a.txt:25`** Far from the change."));
}

#[test]
fn verdicts_are_validated_and_a_refusal_changes_nothing() {
    let e = env();
    // no drafts, no summary
    for args in [
        &["submit"][..],
        &["submit", "--verdict", "request-changes"],
        &["submit", "--dry-run", "--verdict", "request-changes"],
        &["submit", "--verdict", "comment", "--summary", "  "],
    ] {
        let (code, v) = e.json(args);
        assert_eq!(code, 2, "{args:?}: {v}");
        assert_eq!(v["error"]["code"], "invalid_input");
    }
    // drafts alone do not make a request-changes review
    e.ok(&["comment", "add", "A note."]);
    let (code, _) = e.json(&["submit", "--verdict", "request-changes"]);
    assert_eq!(code, 2);
    assert_eq!(e.drafts(), 1);
    assert_eq!(e.state(), "open");
    // a bad verdict word is a usage error too
    e.cmd(&["submit", "--verdict", "lgtm"]).assert().code(2);
    // comment with a draft, request-changes with a summary, approve with nothing
    e.ok(&["submit", "--verdict", "comment", "--dry-run"]);
    e.ok(&[
        "submit",
        "--verdict",
        "request-changes",
        "--summary",
        "Fix X.",
        "--dry-run",
    ]);
    let e2 = env();
    e2.ok(&["submit", "--verdict", "approve", "--dry-run"]);
}

#[test]
fn keeping_the_review_for_later_is_the_default() {
    let e = env();
    e.four_drafts();
    assert_eq!(e.unfinished(), 1);
    // looking, refused or not run at all: the same as the quit prompt's "Keep for later"
    e.ok(&["submit", "--dry-run"]);
    e.cmd(&["submit", "--verdict", "request-changes"])
        .assert()
        .code(2);
    assert_eq!(
        (e.drafts(), e.state().as_str(), e.unfinished()),
        (4, "open", 1)
    );
    // only a real submit finishes it
    e.cmd(&["submit"]).assert().success();
    assert_eq!(
        (e.drafts(), e.state().as_str(), e.unfinished()),
        (0, "submitted", 0)
    );
}

#[test]
fn the_summary_comes_from_an_argument_stdin_or_a_file() {
    let e = env();
    let v = e.ok(&["submit", "--dry-run", "--summary", "from arg"]);
    assert_eq!(data(&v)["summary"], "from arg");
    let o = e
        .cmd(&["--json", "submit", "--dry-run", "--summary", "-"])
        .write_stdin("from stdin\n")
        .output()
        .unwrap();
    let v: Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(v["data"]["summary"], "from stdin");
    let f = e.home.path().join("s.md");
    std::fs::write(&f, "from file\n").unwrap();
    let v = e.ok(&["submit", "--dry-run", "--summary-file", f.to_str().unwrap()]);
    assert_eq!(data(&v)["summary"], "from file");
    e.cmd(&[
        "submit",
        "--summary",
        "a",
        "--summary-file",
        f.to_str().unwrap(),
    ])
    .assert()
    .code(2);
}

#[test]
fn a_remote_request_is_not_built_yet_and_says_so() {
    let e = env();
    let (code, v) = e.json(&[
        "-r",
        "https://github.com/acme/web/pull/12",
        "submit",
        "--verdict",
        "approve",
    ]);
    assert_eq!(code, 1, "{v}");
    assert_eq!(v["error"]["code"], "not_implemented");
    assert!(v["error"]["message"].as_str().unwrap().contains("remote"));
    // it did not even create a review
    let s = Store::open(&e.db.display().to_string()).unwrap();
    assert!(s.recent_rows().unwrap().is_empty());
}
