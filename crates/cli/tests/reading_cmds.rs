//! End to end: reading code through the command line (`diff`, `cat`, `search`, `commits`) on a fixture repository with a rename, a binary
//! file, an image, a whitespace-only change, a deletion and two commits. Human output is checked against golden files and `--json`
//! against snapshots (paths and shas normalised); `commentable` is checked against `comment add`'s own judgement.
mod common;
use common::{assert_golden, assert_snapshot, cli, git};
use regex::Regex;
use serde_json::Value;
use std::path::{Path, PathBuf};

const PNG_1X1: &str = "89504e470d0a1a0a0000000d4948445200000001000000010802000000907753de0000000c49444154789c63f8cfc0000003010100c9fe92ef0000000049454e44ae426082";
const PNG_2X3: &str = "89504e470d0a1a0a0000000d4948445200000002000000030802000000368849d60000001049444154789c63f8cfc000440c28140044d005fba4cfde800000000049454e44ae426082";

fn unhex(s: &str) -> Vec<u8> {
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
        .collect()
}

fn write(dir: &Path, p: &str, text: &str) {
    let f = dir.join(p);
    std::fs::create_dir_all(f.parent().unwrap()).unwrap();
    std::fs::write(f, text).unwrap();
}

struct Env {
    h: tempfile::TempDir,
    repo: PathBuf,
    db: PathBuf,
    /// shas of the two commits of `feature`, oldest first
    shas: Vec<String>,
}

fn env() -> Env {
    let h = tempfile::tempdir().unwrap();
    let repo = h.path().join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    let r = repo.as_path();
    git(r, &["init", "-q", "-b", "main"]);
    let lib: String = (1..=30)
        .map(|i| format!("fn f{i}() {{ println!(\"f{i}\"); }}\n"))
        .collect();
    write(r, "src/lib.rs", &lib);
    write(r, "src/old_name.rs", "pub fn helper() -> u32 {\n    1\n}\n");
    write(
        r,
        "indent.py",
        "def f():\n  return 1\n\ndef g():\n  return 2\n",
    );
    write(r, "gone.txt", "bye\nbye\n");
    write(r, "README.md", "# project\n");
    std::fs::write(r.join("logo.png"), unhex(PNG_1X1)).unwrap();
    std::fs::write(r.join("data.bin"), [0u8, 1, 2, 3, 4]).unwrap();
    git(r, &["add", "-A"]);
    git(r, &["commit", "-q", "-m", "base"]);
    git(r, &["checkout", "-q", "-b", "feature"]);
    // commit one: a rename with an edit, a changed line and an added file
    git(r, &["mv", "src/old_name.rs", "src/new_name.rs"]);
    write(r, "src/new_name.rs", "pub fn helper() -> u32 {\n    2\n}\n");
    write(r, "src/lib.rs", &lib.replace("fn f3()", "fn f3_renamed()"));
    write(r, "docs/guide.md", "# guide\nfirst\n");
    git(r, &["add", "-A"]);
    git(r, &["commit", "-q", "-m", "rename helper and touch lib"]);
    // commit two: re-indent only, a deletion, binary and image changes, a second edit far from the first
    write(
        r,
        "indent.py",
        "def f():\n    return 1\n\ndef g():\n    return 2\n",
    );
    git(r, &["rm", "-q", "gone.txt"]);
    std::fs::write(r.join("logo.png"), unhex(PNG_2X3)).unwrap();
    std::fs::write(r.join("data.bin"), [0u8, 9, 9, 9, 9, 9]).unwrap();
    write(
        r,
        "src/lib.rs",
        &lib.replace("fn f3()", "fn f3_renamed()")
            .replace("fn f28()", "fn f28_changed()"),
    );
    git(r, &["add", "-A"]);
    git(r, &["commit", "-q", "-m", "reindent, delete, binaries"]);
    let log = std::process::Command::new("git")
        .args(["log", "--reverse", "--format=%H", "main..feature"])
        .current_dir(r)
        .output()
        .unwrap();
    let shas = String::from_utf8(log.stdout)
        .unwrap()
        .lines()
        .map(String::from)
        .collect();
    let repo = repo.canonicalize().unwrap();
    let db = h.path().join("shared.sqlite");
    let e = Env { h, repo, db, shas };
    e.cmd()
        .args(["review", "open", &e.target(), "-q"])
        .assert()
        .success();
    e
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
    fn ok(&self, args: &[&str]) -> String {
        let o = self
            .cmd()
            .args(args)
            .assert()
            .success()
            .get_output()
            .clone();
        String::from_utf8_lossy(&o.stdout).into()
    }
    fn json(&self, args: &[&str]) -> Value {
        let mut a = args.to_vec();
        a.push("--json");
        let out = self.ok(&a);
        serde_json::from_str(&out).unwrap_or_else(|e| panic!("{args:?}: not JSON ({e}): {out}"))
    }
    /// (exit code, stdout, stderr) of a failing run.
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
    fn golden(&self, name: &str, args: &[&str]) {
        assert_golden(name, &self.norm(&self.ok(args)));
    }
    fn snapshot(&self, name: &str, args: &[&str]) {
        let mut v = self.json(args);
        // the envelope carries time-dependent and machine-dependent parts; keep the data
        let data = v["data"].take();
        let text = self.norm(&serde_json::to_string(&data).unwrap());
        assert_snapshot(name, &serde_json::from_str(&text).unwrap());
    }
}

#[test]
fn unified_diff_of_a_rename_with_hunks_and_gutters() {
    let e = env();
    e.golden(
        "read_diff_unified",
        &["diff", "src/new_name.rs", "src/lib.rs"],
    );
}

#[test]
fn split_diff_pairs_removed_and_added_lines() {
    let e = env();
    e.golden(
        "read_diff_split",
        &[
            "diff",
            "src/new_name.rs",
            "--format",
            "split",
            "--width",
            "80",
        ],
    );
}

#[test]
fn words_whitespace_and_context_options() {
    let e = env();
    e.golden(
        "read_diff_words",
        &["diff", "src/new_name.rs", "--words", "-U", "0"],
    );
    // a re-indent is a change, unless whitespace is ignored
    let plain = e.ok(&["diff", "indent.py"]);
    assert!(plain.contains("@@") && plain.contains("+ "), "{plain}");
    let ignored = e.ok(&["diff", "indent.py", "--ignore-ws"]);
    assert!(!ignored.contains("@@"), "{ignored}");
    assert!(ignored.contains("only whitespace changes"), "{ignored}");
    let full = e.json(&["diff", "src/lib.rs", "--full"]);
    let rows = full["data"]["files"][0]["rows"].as_array().unwrap();
    assert_eq!(rows.iter().filter(|r| r["kind"] == "hunk").count(), 1);
    assert_eq!(
        rows.iter().filter(|r| r["kind"] == "context").count(),
        30 - 2
    );
}

#[test]
fn binary_and_image_files_print_a_placeholder_row() {
    let e = env();
    e.golden("read_diff_binary", &["diff", "data.bin", "logo.png"]);
    let v = e.json(&["diff", "data.bin", "logo.png"]);
    let files = v["data"]["files"].as_array().unwrap();
    let logo = files.iter().find(|f| f["path"] == "logo.png").unwrap();
    assert_eq!(logo["image"]["format"], "png");
    assert_eq!(logo["image"]["old"], serde_json::json!([1, 1]));
    assert_eq!(logo["image"]["new"], serde_json::json!([2, 3]));
    assert_eq!(logo["rows"][0]["kind"], "placeholder");
    let bin = files.iter().find(|f| f["path"] == "data.bin").unwrap();
    assert!(bin["image"].is_null() && bin["binary"] == true);
}

#[test]
fn json_rows_carry_kind_numbers_and_commentable() {
    let e = env();
    e.snapshot(
        "read_diff_json",
        &["diff", "src/lib.rs", "src/new_name.rs", "--words"],
    );
    e.snapshot(
        "read_diff_json_deleted_and_ws",
        &["diff", "gone.txt", "indent.py", "--ignore-ws"],
    );
    // --format json is the same as --json
    let v: Value =
        serde_json::from_str(&e.ok(&["diff", "README.md", "src/new_name.rs", "--format", "json"]))
            .unwrap();
    assert_eq!(v["data"]["files"][0]["path"], "src/new_name.rs");
}

#[test]
fn commentable_rows_agree_with_what_comment_add_accepts() {
    let e = env();
    let v = e.json(&["diff", "src/lib.rs", "--context", "9"]);
    let rows = v["data"]["files"][0]["rows"].as_array().unwrap().clone();
    assert!(
        rows.iter().any(|r| r["commentable"] == false),
        "context 9 reaches beyond the anchor window"
    );
    let mut checked = 0;
    for r in rows
        .iter()
        .filter(|r| matches!(r["kind"].as_str(), Some("context" | "added" | "removed")))
    {
        let removed = r["kind"] == "removed";
        let n = if removed {
            r["old_no"].as_u64()
        } else {
            r["new_no"].as_u64()
        }
        .unwrap()
        .to_string();
        let mut args = vec![
            "comment",
            "add",
            "x",
            "--path",
            "src/lib.rs",
            "--line",
            &n,
            "--dry-run",
        ];
        if removed {
            args.push("--old");
        }
        let out = e.cmd().args(&args).args(["--json"]).output().unwrap();
        let body = String::from_utf8_lossy(&out.stdout).to_string();
        let j: Value = serde_json::from_str(&body).unwrap_or_else(|_| panic!("{args:?}: {body}"));
        let accepted = j["data"]["commentable"].as_bool();
        assert_eq!(accepted, r["commentable"].as_bool(), "line {n}: {r}");
        checked += 1;
    }
    assert!(checked > 10);
}

#[test]
fn with_comments_interleaves_drafts_and_puts_strays_last() {
    let e = env();
    e.ok(&[
        "comment",
        "add",
        "Why rename this?",
        "--path",
        "src/lib.rs",
        "--line",
        "3",
    ]);
    e.ok(&[
        "comment",
        "add",
        "Old code was fine",
        "--path",
        "src/new_name.rs",
        "--line",
        "2",
        "--old",
    ]);
    e.ok(&[
        "comment",
        "add",
        "far away",
        "--path",
        "src/lib.rs",
        "--line",
        "15",
    ]);
    e.golden(
        "read_diff_with_comments",
        &["diff", "src/lib.rs", "src/new_name.rs", "--with-comments"],
    );
    let v = e.json(&["diff", "src/lib.rs", "--with-comments"]);
    let comments: Vec<&Value> = v["data"]["files"][0]["rows"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["kind"] == "comment")
        .collect();
    assert_eq!(comments.len(), 2);
    assert_eq!(comments[0]["comment"]["placed"], true);
    assert_eq!(comments[1]["comment"]["placed"], false);
    // without the flag, no comment rows
    let v = e.json(&["diff", "src/lib.rs"]);
    assert!(v["data"]["files"][0]["rows"]
        .as_array()
        .unwrap()
        .iter()
        .all(|r| r["kind"] != "comment"));
}

#[test]
fn max_lines_cuts_with_an_explicit_marker_and_says_how_to_continue() {
    let e = env();
    let v = e.json(&["diff", "--all", "--max-lines", "12"]);
    assert_eq!(v["data"]["truncated"], true);
    let files = v["data"]["files"].as_array().unwrap();
    let total: usize = files
        .iter()
        .map(|f| f["rows"].as_array().unwrap().len())
        .sum();
    let omitted = v["data"]["omitted_rows"].as_u64().unwrap() as usize;
    assert!(omitted > 0);
    assert!(files.iter().any(|f| f["truncated"] == true));
    let markers: Vec<&Value> = files
        .iter()
        .flat_map(|f| f["rows"].as_array().unwrap())
        .filter(|r| r["kind"] == "truncated")
        .collect();
    assert!(!markers.is_empty());
    assert_eq!(
        markers
            .iter()
            .map(|m| m["omitted"].as_u64().unwrap())
            .sum::<u64>() as usize,
        omitted
    );
    assert!(v["warnings"].to_string().contains("truncated"), "{v}");
    assert!(total <= 12 + markers.len());
    let human = e.ok(&["diff", "--all", "--max-lines", "12"]);
    assert!(
        human.contains("more rows not shown (--max-lines 12)"),
        "{human}"
    );
    // 0 is no limit
    assert_eq!(
        e.json(&["diff", "--all", "--max-lines", "0"])["data"]["truncated"],
        false
    );
}

#[test]
fn a_commit_or_range_scopes_files_and_lines() {
    let e = env();
    let (first, second) = (&e.shas[0], &e.shas[1]);
    let v = e.json(&["diff", "--commit", &second[..10]]);
    assert_eq!(v["data"]["scope"]["kind"], "commit");
    let paths: Vec<&str> = v["data"]["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["path"].as_str().unwrap())
        .collect();
    assert!(
        paths.contains(&"gone.txt")
            && paths.contains(&"indent.py")
            && !paths.contains(&"docs/guide.md"),
        "{paths:?}"
    );
    // the rows are the commit's own: commit two touches only f28 of lib.rs
    let lib = v["data"]["files"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["path"] == "src/lib.rs")
        .unwrap();
    let added: Vec<&str> = lib["rows"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["kind"] == "added")
        .map(|r| r["text"].as_str().unwrap())
        .collect();
    assert_eq!(added.len(), 1);
    assert!(added[0].contains("f28_changed"));
    // no claim is made about comment anchors there
    assert!(lib["rows"]
        .as_array()
        .unwrap()
        .iter()
        .all(|r| r["commentable"].is_null()));
    let range = format!("{first}..{second}");
    let v = e.json(&["diff", "src/lib.rs", "--range", &range]);
    assert_eq!(v["data"]["scope"]["kind"], "range");
    let added = v["data"]["files"][0]["rows"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["kind"] == "added")
        .count();
    assert_eq!(added, 2);
    let (code, _, err) = e.fail(&["diff", "--commit", &second[..10], "--with-comments"]);
    assert_eq!(code, 2, "{err}");
    let (code, _, _) = e.fail(&["diff", "--commit", "0000000"]);
    assert_eq!(code, 3);
}

#[test]
fn cat_reads_head_base_and_any_commit_with_windows() {
    let e = env();
    e.golden(
        "read_cat_numbered_window",
        &["cat", "src/lib.rs", "--lines", "2-4", "-n"],
    );
    assert_eq!(e.ok(&["cat", "README.md"]), "# project\n");
    // a renamed file has its old name at the base
    assert!(e
        .ok(&["cat", "src/new_name.rs", "--at", "base"])
        .contains("    1\n"));
    assert!(e.ok(&["cat", "src/new_name.rs"]).contains("    2\n"));
    let at_first = e.ok(&["cat", "src/lib.rs", "--at", &e.shas[0], "--lines", "28"]);
    assert!(at_first.contains("fn f28()"), "{at_first}");
    let v = e.json(&["cat", "src/lib.rs", "--lines", "27-29"]);
    assert_eq!(v["data"]["total_lines"], 30);
    assert_eq!(v["data"]["lines"][1]["no"], 28);
    assert!(v["data"]["lines"][1]["text"]
        .as_str()
        .unwrap()
        .contains("f28_changed"));
    let v = e.json(&["cat", "src/lib.rs", "--max-lines", "5"]);
    assert_eq!(
        (
            v["data"]["truncated"].as_bool(),
            v["data"]["omitted_after"].as_u64()
        ),
        (Some(true), Some(25))
    );
    assert!(v["warnings"].to_string().contains("truncated"));
    assert_eq!(e.fail(&["cat", "nope.rs"]).0, 3);
    assert_eq!(e.fail(&["cat", "docs/guide.md", "--at", "base"]).0, 3);
    assert_eq!(e.fail(&["cat", "data.bin"]).0, 2);
    assert_eq!(e.fail(&["cat", "../x"]).0, 2);
    assert_eq!(e.fail(&["cat", "src/lib.rs", "--lines", "9-2"]).0, 2);
}

#[test]
fn search_finds_changed_lines_on_either_side_with_context() {
    let e = env();
    e.golden("read_search_table", &["search", "f28|renamed"]);
    e.golden(
        "read_search_context",
        &["search", "return", "--side", "both", "--context", "1"],
    );
    e.snapshot(
        "read_search_json",
        &["search", "f3", "--side", "both", "--context", "1"],
    );
    // unchanged lines only with --whole-files
    assert!(
        e.json(&["search", "fn f10", "--count"])["data"] == 0
            || e.ok(&["search", "fn f10", "--count"]).trim() == "0"
    );
    assert_eq!(
        e.ok(&["search", "fn f10\\(", "--whole-files", "--count"])
            .trim(),
        "1"
    );
    // literal, case and restriction by path
    assert_eq!(
        e.ok(&["search", "f3()", "--whole-files", "-F", "--count"])
            .trim(),
        "0"
    );
    assert_eq!(
        e.ok(&["search", "F28_CHANGED", "-i", "--count"]).trim(),
        "1"
    );
    assert_eq!(
        e.ok(&["search", "fn", "src/new_name.rs", "--count"]).trim(),
        "0"
    );
    assert_eq!(
        e.ok(&[
            "search",
            "helper",
            "src/new_name.rs",
            "--side",
            "old",
            "--count"
        ])
        .trim(),
        "0"
    );
    assert_eq!(e.fail(&["search", "(unclosed"]).0, 2);
    assert_eq!(e.fail(&["search", "zzzz", "--fail-empty"]).0, 9);
    // scoped to a commit
    assert_eq!(
        e.ok(&["search", "renamed", "--commit", &e.shas[1], "--count"])
            .trim(),
        "0"
    );
    assert_eq!(
        e.ok(&["search", "renamed", "--commit", &e.shas[0], "--count"])
            .trim(),
        "1"
    );
}

#[test]
fn commits_list_files_and_scope() {
    let e = env();
    e.golden("read_commits_list", &["commits", "list", "--context", "1"]);
    let v = e.json(&["commits", "list", "--context", "1"]);
    let rows = v["data"].as_array().unwrap();
    assert_eq!(rows.iter().filter(|r| r["in_review"] == true).count(), 2);
    assert_eq!(rows[0]["lane"], 0);
    assert_eq!(rows.last().unwrap()["lane"], 1);
    e.golden(
        "read_commits_files_commit",
        &["commits", "files", &e.shas[1][..10]],
    );
    let range = format!("{}..{}", e.shas[0], e.shas[1]);
    let v = e.json(&["commits", "files", &range]);
    assert!(v["data"]
        .as_array()
        .unwrap()
        .iter()
        .any(|f| f["path"] == "docs/guide.md"));
    assert_eq!(
        e.fail(&[
            "commits",
            "files",
            &e.shas[1].chars().rev().collect::<String>()
        ])
        .0,
        3
    );
    assert_eq!(
        e.fail(&["commits", "files", &format!("{}..{}", e.shas[1], e.shas[0])])
            .0,
        2
    );

    // the scope: none, set, shown, used only when named, cleared
    assert!(e.ok(&["commits", "scope"]).contains("no commit scope"));
    assert!(e
        .ok(&["commits", "scope", &e.shas[1], "--dry-run"])
        .contains("dry run"));
    assert!(e.ok(&["commits", "scope"]).contains("no commit scope"));
    let out = e.ok(&["commits", "scope", &e.shas[1]]);
    assert!(out.contains("commit ") && out.contains("5 files"), "{out}");
    let v = e.json(&["commits", "scope"]);
    assert_eq!(v["data"]["scope"]["newest"], e.shas[1].as_str());
    assert_eq!(
        e.json(&["commits", "list", "--context", "0"])["data"][0]["scoped"],
        true
    );
    assert_eq!(
        e.json(&["commits", "list", "--context", "0"])["data"][1]["scoped"],
        false
    );
    // not applied unless named
    let all = e.json(&["diff", "--all"]);
    assert_eq!(all["data"]["scope"]["kind"], "review");
    assert_eq!(all["data"]["files_total"], 7);
    let saved = e.json(&["diff", "--saved"]);
    assert_eq!(saved["data"]["scope"]["kind"], "commit");
    let paths: Vec<&str> = saved["data"]["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["path"].as_str().unwrap())
        .collect();
    assert!(!paths.contains(&"docs/guide.md"), "{paths:?}");
    let files = e.json(&["files", "--saved"]);
    assert_eq!(files["data"].as_array().unwrap().len(), 5);
    // an explicit commit beats the saved scope
    assert_eq!(
        e.json(&["diff", "--saved", "--commit", &e.shas[0][..10]])["data"]["scope"]["newest"],
        e.shas[0].as_str()
    );
    let out = e.ok(&["commits", "scope", "--clear"]);
    assert!(out.contains("no commit scope"), "{out}");
    assert_eq!(
        e.json(&["diff", "--saved"])["data"]["scope"]["kind"],
        "review"
    );
    assert_eq!(e.fail(&["commits", "scope", "zzzz"]).0, 3);
}

#[test]
fn a_remote_target_that_was_never_opened_says_how_to_open_it() {
    // reading a request works once `review open <URL>` has fetched it (tests/remote_review.rs); before that the way forward is named
    let e = env();
    let (code, _, err) = e.fail(&["-r", "https://github.com/o/r/pull/1", "diff", "--all"]);
    assert_eq!(code, 3, "{err}");
    assert!(err.contains("has not been opened as a review"), "{err}");
    assert!(
        err.contains("perusal-cli review open https://github.com/o/r/pull/1"),
        "{err}"
    );
    let (code, _, _) = e.fail(&["-r", "https://github.com/o/r/pull/1", "cat", "a"]);
    assert_eq!(code, 3);
}
