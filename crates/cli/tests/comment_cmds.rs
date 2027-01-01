//! `comment`: local drafts. Everything runs the real binary against a temporary repository and database, and reads the result back
//! through `perusal_core::store::Store`, which is exactly how the desktop app sees it.
mod common;
use common::{assert_snapshot, cli, git};
use perusal_core::store::Store;
use serde_json::{json, Value};
use std::path::PathBuf;

struct Env {
    home: tempfile::TempDir,
    repo: PathBuf,
    db: PathBuf,
}

/// `a.txt` has 30 lines and line 10 changes on `feature`, so the diff (3 lines of context) covers lines 7-13 on both sides.
/// `same.txt` does not change.
fn env() -> Env {
    let home = tempfile::tempdir().unwrap();
    let repo = home.path().join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-q", "-b", "main"]);
    let body: String = (1..=30).map(|i| format!("line {i}\n")).collect();
    std::fs::write(repo.join("a.txt"), &body).unwrap();
    std::fs::write(repo.join("same.txt"), "x\n").unwrap();
    git(&repo, &["add", "-A"]);
    git(&repo, &["commit", "-q", "-m", "base"]);
    git(&repo, &["checkout", "-q", "-b", "feature"]);
    std::fs::write(
        repo.join("a.txt"),
        body.replace("line 10\n", "changed 10\n"),
    )
    .unwrap();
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
    /// Runs and parses the `--json` envelope; the exit code is checked by the caller.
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
    /// The app's view of the database.
    fn store(&self) -> (Store, i64) {
        let s = Store::open(&self.db.display().to_string()).unwrap();
        let id = s.recent_rows().unwrap()[0].id;
        (s, id)
    }
}

fn data(v: &Value) -> &Value {
    &v["data"]
}

#[test]
fn add_list_show_edit_delete_round_trip() {
    let e = env();
    let a = e.ok(&[
        "comment",
        "add",
        "--path",
        "a.txt",
        "--line",
        "10",
        "block_on can deadlock.",
    ]);
    assert_eq!(
        (data(&a)["id"].as_i64(), data(&a)["created"].as_bool()),
        (Some(1), Some(true))
    );
    e.ok(&[
        "comment",
        "add",
        "--path",
        "a.txt",
        "--lines",
        "8-12",
        "Extract a helper.",
    ]);
    e.ok(&[
        "comment",
        "add",
        "--path",
        "a.txt",
        "--line",
        "10",
        "--old",
        "This removed line mattered.",
    ]);
    e.ok(&["comment", "add", "Overall: good."]);
    e.ok(&[
        "comment",
        "add",
        "--path",
        "a.txt",
        "--line",
        "9",
        "--ai",
        "AI says hi.",
    ]);

    // what the desktop app reads
    let (s, r) = e.store();
    let d = s.drafts(r).unwrap();
    let shape = |i: usize| {
        (
            d[i].file.as_deref(),
            d[i].start_line,
            d[i].end_line,
            d[i].old_side,
            d[i].ai,
        )
    };
    assert_eq!(shape(0), (Some("a.txt"), Some(10), Some(10), false, false));
    assert_eq!(
        shape(1),
        (Some("a.txt"), Some(8), Some(12), false, false),
        "a real range, not start = end"
    );
    assert_eq!(shape(2), (Some("a.txt"), Some(10), Some(10), true, false));
    assert_eq!(shape(3), (None, None, None, false, false));
    assert_eq!(shape(4), (Some("a.txt"), Some(9), Some(9), false, true));
    assert_eq!(
        s.recent_rows().unwrap()[0].title,
        "feature (local)",
        "the review row is the one the app makes"
    );

    let l = e.ok(&["comment", "list"]);
    assert_eq!(data(&l).as_array().unwrap().len(), 5);
    assert_eq!(data(&l)[1]["lines"], "8-12");
    assert_eq!(data(&l)[2]["side"], "old");

    let sh = e.ok(&["comment", "show", "2"]);
    assert_eq!(data(&sh)["body"], "Extract a helper.");
    assert_eq!(
        data(&sh)["code"].as_array().unwrap().len(),
        5,
        "the five lines 8-12 of the head"
    );
    assert_eq!(
        data(&sh)["code"][2],
        json!({"line": 10, "text": "changed 10"})
    );
    let sh = e.ok(&["comment", "show", "1"]);
    assert_eq!(
        data(&sh)["code"],
        json!([{"line": 10, "text": "changed 10"}])
    );
    let old = e.ok(&["comment", "show", "3"]);
    assert_eq!(
        data(&old)["code"],
        json!([{"line": 10, "text": "line 10"}]),
        "the old side reads the base"
    );

    e.ok(&["comment", "edit", "5", "AI draft, edited by the user."]);
    e.ok(&["comment", "delete", "1", "4"]);
    let (s, r) = e.store();
    let d = s.drafts(r).unwrap();
    assert_eq!(d.iter().map(|d| d.id).collect::<Vec<_>>(), [2, 3, 5]);
    assert_eq!(
        (d[2].body.as_str(), d[2].ai),
        ("AI draft, edited by the user.", true),
        "editing keeps the AI tag"
    );
}

#[test]
fn drafts_cross_between_the_cli_and_the_app() {
    let e = env();
    e.ok(&[
        "comment",
        "add",
        "--path",
        "a.txt",
        "--line",
        "10",
        "from the cli",
    ]);
    // the app adds one the way view.rs does, on the review the CLI created
    let (s, r) = e.store();
    s.add_draft_side(
        r,
        Some("a.txt"),
        Some((11, 12)),
        "from the app",
        false,
        false,
    )
    .unwrap();
    s.add_draft_side(
        r,
        Some("a.txt"),
        Some((10, 10)),
        "app, old side",
        true,
        true,
    )
    .unwrap();
    let l = e.ok(&["comment", "list"]);
    let rows = data(&l).as_array().unwrap();
    assert_eq!(rows.len(), 3);
    assert_eq!(
        (rows[1]["body"].as_str(), rows[1]["lines"].as_str()),
        (Some("from the app"), Some("11-12"))
    );
    assert_eq!(
        (rows[2]["side"].as_str(), rows[2]["ai"].as_bool()),
        (Some("old"), Some(true))
    );
}

#[test]
fn anchors_outside_the_diff_warn_but_are_kept() {
    let e = env();
    let inside = e.ok(&["comment", "add", "--path", "a.txt", "--lines", "7-13", "ok"]);
    assert_eq!(data(&inside)["commentable"], true);
    assert_eq!(inside["warnings"], json!([]));

    for (args, what) in [
        (
            vec!["--path", "a.txt", "--line", "25"],
            "a line far from the change",
        ),
        (
            vec!["--path", "a.txt", "--lines", "12-20"],
            "a range that leaves the diff",
        ),
        (
            vec!["--path", "same.txt", "--line", "1"],
            "a file the review does not change",
        ),
        (
            vec!["--path", "nope.txt", "--line", "1"],
            "a file that does not exist",
        ),
    ] {
        let mut a = vec!["comment", "add"];
        a.extend(&args);
        a.push("text");
        let v = e.ok(&a);
        assert_eq!(data(&v)["commentable"], false, "{what}");
        assert_eq!(v["warnings"][0]["code"], "anchor_not_in_diff", "{what}");
        assert!(data(&v)["id"].as_i64().is_some(), "{what}: still saved");
    }
    assert_eq!(e.store().0.drafts(e.store().1).unwrap().len(), 5);
    // a human reads it on stderr too
    let o = e
        .cmd(&["comment", "add", "--path", "a.txt", "--line", "28", "late"])
        .output()
        .unwrap();
    assert!(
        String::from_utf8_lossy(&o.stderr).contains("anchor_not_in_diff"),
        "{}",
        String::from_utf8_lossy(&o.stderr)
    );
    // the old side has its own rows: line 10 is there, line 14 is not
    assert_eq!(
        data(&e.ok(&["comment", "add", "--path", "a.txt", "--line", "10", "--old", "x"]))
            ["commentable"],
        true
    );
    assert_eq!(
        data(&e.ok(&["comment", "add", "--path", "a.txt", "--line", "14", "--old", "x"]))
            ["commentable"],
        false
    );
    // a general comment is always fine
    assert_eq!(
        data(&e.ok(&["comment", "add", "general"]))["commentable"],
        true
    );
}

#[test]
fn suggestions_replace_exactly_the_anchored_lines() {
    let e = env();
    e.ok(&[
        "comment",
        "add",
        "--path",
        "a.txt",
        "--lines",
        "9-11",
        "--suggest",
        "let x = y;",
        "Simplify.",
    ]);
    e.ok(&[
        "comment",
        "add",
        "--path",
        "a.txt",
        "--line",
        "10",
        "--suggest",
        "only code",
    ]);
    let (s, r) = e.store();
    let d = s.drafts(r).unwrap();
    assert_eq!(d[0].body, "Simplify.\n\n```suggestion\nlet x = y;\n```");
    assert_eq!((d[0].start_line, d[0].end_line), (Some(9), Some(11)));
    assert_eq!(d[1].body, "```suggestion\nonly code\n```");
    // from stdin
    e.cmd(&[
        "comment",
        "add",
        "--path",
        "a.txt",
        "--line",
        "10",
        "--suggest",
        "-",
        "Use this.",
    ])
    .write_stdin("a\nb\n")
    .assert()
    .success();
    assert_eq!(
        s.drafts(r).unwrap()[2].body,
        "Use this.\n\n```suggestion\na\nb\n```"
    );
    // refusals
    for args in [
        vec!["comment", "add", "--suggest", "x", "text"],
        vec![
            "comment",
            "add",
            "--path",
            "a.txt",
            "--suggest",
            "x",
            "text",
        ],
        vec![
            "comment",
            "add",
            "--path",
            "a.txt",
            "--line",
            "10",
            "--old",
            "--suggest",
            "x",
            "t",
        ],
    ] {
        let (code, v) = e.json(&args);
        assert_eq!(
            (code, v["error"]["code"].as_str()),
            (2, Some("invalid_input")),
            "{args:?}"
        );
    }
    assert_eq!(s.drafts(r).unwrap().len(), 3);
}

#[test]
fn bodies_come_from_arguments_stdin_or_a_file() {
    let e = env();
    e.cmd(&["comment", "add", "-"])
        .write_stdin("from stdin\n\n")
        .assert()
        .success();
    let f = e.home.path().join("body.md");
    std::fs::write(&f, "from a file\n").unwrap();
    e.ok(&["comment", "add", "--body-file", f.to_str().unwrap()]);
    let (s, r) = e.store();
    assert_eq!(
        s.drafts(r)
            .unwrap()
            .iter()
            .map(|d| d.body.as_str())
            .collect::<Vec<_>>(),
        ["from stdin", "from a file"]
    );
    for args in [
        vec!["comment", "add"],
        vec!["comment", "add", "  "],
        vec!["comment", "add", "x", "--body-file", "f"],
        vec!["comment", "add", "--line", "3", "x"],
        vec![
            "comment", "add", "--path", "a.txt", "--line", "3", "--lines", "4-5", "x",
        ],
        vec!["comment", "add", "--path", "a.txt", "--lines", "5-3", "x"],
        vec!["comment", "add", "--path", "a.txt", "--old", "x"],
    ] {
        let (code, v) = e.json(&args);
        assert_eq!(code, 2, "{args:?}: {v}");
    }
    let (code, v) = e.json(&["comment", "add", "--body-file", "/nonexistent/body.md"]);
    assert_eq!((code, v["error"]["code"].as_str()), (3, Some("not_found")));
    assert_eq!(
        s.drafts(r).unwrap().len(),
        2,
        "no refused command left a draft"
    );
}

#[test]
fn dedupe_makes_a_retry_a_no_op() {
    let e = env();
    let args = [
        "comment", "add", "--dedupe", "--path", "a.txt", "--line", "10", "same",
    ];
    let first = e.ok(&args);
    let again = e.ok(&args);
    assert_eq!(
        (
            data(&first)["created"].as_bool(),
            data(&again)["created"].as_bool(),
            data(&again)["duplicate"].as_bool()
        ),
        (Some(true), Some(false), Some(true))
    );
    assert_eq!(data(&first)["id"], data(&again)["id"]);
    e.ok(&[
        "comment", "add", "--dedupe", "--path", "a.txt", "--line", "10", "--old", "same",
    ]); // other side: a new draft
    e.ok(&[
        "comment", "add", "--dedupe", "--path", "a.txt", "--line", "11", "same",
    ]);
    e.ok(&["comment", "add", "--path", "a.txt", "--line", "10", "same"]); // without --dedupe it adds
    let (s, r) = e.store();
    assert_eq!(s.drafts(r).unwrap().len(), 4);
}

#[test]
fn list_filters() {
    let e = env();
    e.ok(&[
        "comment",
        "add",
        "--path",
        "a.txt",
        "--line",
        "10",
        "human on a",
    ]);
    e.ok(&[
        "comment", "add", "--path", "a.txt", "--line", "11", "--ai", "ai on a",
    ]);
    e.ok(&[
        "comment",
        "add",
        "--path",
        "same.txt",
        "--line",
        "1",
        "--ai",
        "ai on same",
    ]);
    e.ok(&["comment", "add", "general one"]);
    let ids = |args: &[&str]| -> Vec<i64> {
        let mut a = vec!["comment", "list"];
        a.extend(args);
        data(&e.ok(&a))
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["id"].as_i64().unwrap())
            .collect()
    };
    assert_eq!(ids(&["--ai"]), [2, 3]);
    assert_eq!(ids(&["--human"]), [1, 4]);
    assert_eq!(ids(&["--general"]), [4]);
    assert_eq!(ids(&["--path", "a.*"]), [1, 2]);
    assert_eq!(ids(&["--path", "**/same.txt"]), [3]);
    assert_eq!(ids(&["--path", "a.txt", "--ai"]), [2]);
    assert_eq!(
        ids(&["--stale"]),
        [3],
        "same.txt is not part of the diff, so its draft has no place"
    );
    // a draft the app flagged after a head move
    let (s, _) = e.store();
    s.set_draft_stale(1, true).unwrap();
    assert_eq!(ids(&["--stale"]), [1, 3]);
    let (code, _) = e.json(&["comment", "list", "--ai", "--human"]);
    assert_eq!(code, 2);
    assert_eq!(data(&e.ok(&["comment", "list", "--count"]))["count"], 4);
}

#[test]
fn delete_by_id_is_checked_first_and_bulk_deletes_need_a_yes() {
    let e = env();
    e.ok(&["comment", "add", "--path", "a.txt", "--line", "10", "one"]);
    e.ok(&[
        "comment", "add", "--path", "a.txt", "--line", "11", "--ai", "two",
    ]);
    e.ok(&["comment", "add", "--ai", "three"]);
    let (code, v) = e.json(&["comment", "delete", "1", "99"]);
    assert_eq!((code, v["error"]["code"].as_str()), (3, Some("not_found")));
    assert_eq!(
        e.store().0.drafts(1).unwrap().len(),
        3,
        "an unknown id deletes nothing, not even the valid ones"
    );
    // stdin is not a terminal under test: --ai and --all refuse without --yes
    for flag in ["--ai", "--all"] {
        let (code, v) = e.json(&["comment", "delete", flag]);
        assert_eq!(
            (code, v["error"]["code"].as_str()),
            (7, Some("needs_confirmation")),
            "{flag}"
        );
    }
    assert_eq!(e.store().0.drafts(1).unwrap().len(), 3);
    let dry = e.ok(&["comment", "delete", "--ai", "--dry-run"]);
    assert_eq!(
        (
            data(&dry)["would_delete"].as_i64(),
            data(&dry)["deleted"].as_i64()
        ),
        (Some(2), Some(0))
    );
    assert_eq!(
        data(&e.ok(&["comment", "delete", "--ai", "--yes"]))["deleted"],
        2
    );
    assert_eq!(
        e.store()
            .0
            .drafts(1)
            .unwrap()
            .iter()
            .map(|d| d.id)
            .collect::<Vec<_>>(),
        [1]
    );
    assert_eq!(
        data(&e.ok(&["comment", "delete", "--all", "--yes"]))["deleted"],
        1
    );
    assert_eq!(
        data(&e.ok(&["comment", "delete", "--all"]))["deleted"],
        0,
        "nothing to delete needs no confirmation"
    );
    for args in [
        vec!["comment", "delete"],
        vec!["comment", "delete", "1", "--all"],
        vec!["comment", "delete", "--ai", "--all"],
    ] {
        assert_eq!(e.json(&args).0, 2, "{args:?}");
    }
    // PERUSAL_YES is the same as --yes
    e.ok(&["comment", "add", "--ai", "again"]);
    e.cmd(&["comment", "delete", "--ai"])
        .env("PERUSAL_YES", "1")
        .assert()
        .success();
}

#[test]
fn edit_and_show_report_missing_drafts() {
    let e = env();
    e.ok(&["comment", "add", "x"]);
    for args in [
        vec!["comment", "show", "9"],
        vec!["comment", "edit", "9", "t"],
    ] {
        let (code, v) = e.json(&args);
        assert_eq!(
            (code, v["error"]["code"].as_str()),
            (3, Some("not_found")),
            "{args:?}"
        );
    }
    assert_eq!(e.json(&["comment", "edit", "1"]).0, 2, "no text");
    assert_eq!(e.json(&["comment", "edit", "1", " "]).0, 2, "empty text");
    e.cmd(&["comment", "edit", "1", "-"])
        .write_stdin("via stdin\n")
        .assert()
        .success();
    assert_eq!(e.store().0.drafts(1).unwrap()[0].body, "via stdin");
}

#[test]
fn import_adds_all_or_nothing() {
    let e = env();
    let f = e.home.path().join("findings.json");
    let write = |t: &str| std::fs::write(&f, t).unwrap();
    write(
        r#"[
        {"path":"a.txt","start_line":10,"end_line":10,"body":"deadlock","severity":"major"},
        {"path":"a.txt","start_line":8,"end_line":12,"body":"helper"},
        {"path":"a.txt","start_line":10,"body":"was removed","old_side":true,"severity":"nit"},
        {"body":"general finding"},
        {"path":"a.txt","start_line":27,"body":"outside the diff"}
    ]"#,
    );
    let v = e.ok(&["comment", "import", f.to_str().unwrap(), "--ai"]);
    assert_eq!(
        (data(&v)["added"].as_i64(), data(&v)["skipped"].as_i64()),
        (Some(5), Some(0))
    );
    assert_eq!(v["warnings"][0]["code"], "anchor_not_in_diff");
    assert!(v["warnings"][0]["message"]
        .as_str()
        .unwrap()
        .contains("items[4]"));
    let (s, r) = e.store();
    let d = s.drafts(r).unwrap();
    assert!(d.iter().all(|d| d.ai), "--ai tags every draft");
    assert_eq!(d[0].body, "[major] deadlock");
    assert_eq!((d[1].start_line, d[1].end_line), (Some(8), Some(12)));
    assert_eq!(
        (d[2].body.as_str(), d[2].old_side),
        ("[nit] was removed", true)
    );
    assert_eq!(d[3].file, None);

    // one bad item: exit 2, error.item names it, and nothing from the batch is stored
    write(
        r#"[{"path":"a.txt","start_line":1,"body":"fine"},{"path":"a.txt","start_line":5,"end_line":2,"body":"backwards"},{"body":"fine too"}]"#,
    );
    let (code, v) = e.json(&["comment", "import", f.to_str().unwrap()]);
    assert_eq!(
        (code, v["error"]["code"].as_str()),
        (2, Some("invalid_input"))
    );
    assert_eq!(v["error"]["item"], json!({"index": 1, "path": "a.txt"}));
    assert!(v["error"]["message"].as_str().unwrap().contains("items[1]"));
    assert_eq!(s.drafts(r).unwrap().len(), 5, "all or nothing");
    for bad in [
        "not json",
        "{}",
        r#"[{"body":"x","severity":"huge"}]"#,
        r#"[{"path":"a.txt"}]"#,
        "[1]",
    ] {
        write(bad);
        assert_eq!(
            e.json(&["comment", "import", f.to_str().unwrap()]).0,
            2,
            "{bad}"
        );
    }
    let (code, v) = e.json(&["comment", "import", "/nonexistent.json"]);
    assert_eq!((code, v["error"]["code"].as_str()), (3, Some("not_found")));
    assert_eq!(s.drafts(r).unwrap().len(), 5);
}

#[test]
fn import_dedupe_is_idempotent_and_stdin_works() {
    let e = env();
    let batch = r#"[{"path":"a.txt","start_line":10,"body":"one","severity":"minor"},{"path":"a.txt","start_line":10,"body":"one","severity":"minor"},{"body":"two"}]"#;
    let run = |extra: &[&str]| {
        let mut a = vec!["--json", "comment", "import", "-", "--ai", "--dedupe"];
        a.extend(extra);
        let o = e.cmd(&a).write_stdin(batch).output().unwrap();
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        serde_json::from_slice::<Value>(&o.stdout).unwrap()
    };
    let first = run(&[]);
    assert_eq!(
        (
            data(&first)["added"].as_i64(),
            data(&first)["skipped"].as_i64()
        ),
        (Some(2), Some(1)),
        "a repeat inside the batch counts too"
    );
    let retry = run(&[]);
    assert_eq!(
        (
            data(&retry)["added"].as_i64(),
            data(&retry)["skipped"].as_i64()
        ),
        (Some(0), Some(3))
    );
    let dry = run(&["--dry-run"]);
    assert_eq!(data(&dry)["would_add"], 0);
    assert_eq!(e.store().0.drafts(1).unwrap().len(), 2);
    // without --dedupe a retry duplicates
    e.cmd(&["comment", "import", "-"])
        .write_stdin(batch)
        .assert()
        .success();
    assert_eq!(e.store().0.drafts(1).unwrap().len(), 5);
}

#[test]
fn export_markdown_matches_the_apps_export_and_json_has_the_rows() {
    let e = env();
    e.ok(&[
        "comment", "add", "--path", "a.txt", "--lines", "8-12", "range",
    ]);
    e.ok(&["comment", "add", "--ai", "general"]);
    let (s, r) = e.store();
    let md = e.ok(&["comment", "export"]);
    assert_eq!(
        data(&md)["markdown"],
        s.export_markdown(r).unwrap().as_str()
    );
    let o = e.cmd(&["comment", "export"]).output().unwrap();
    assert_eq!(
        String::from_utf8_lossy(&o.stdout),
        s.export_markdown(r).unwrap(),
        "plain output is the Markdown itself"
    );
    let out = e.home.path().join("out.json");
    e.ok(&[
        "comment",
        "export",
        "--format",
        "json",
        "--out",
        out.to_str().unwrap(),
    ]);
    let rows: Value = serde_json::from_str(&std::fs::read_to_string(out).unwrap()).unwrap();
    assert_eq!(rows[0]["lines"], "8-12");
    assert_eq!(rows[1]["author"], "ai");
}

#[test]
fn the_old_draft_and_export_commands_still_work_through_the_new_code() {
    let e = env();
    let r = e.repo.to_str().unwrap();
    e.cmd(&[
        "draft", r, "feature", "old form", "--file", "a.txt", "--line", "10",
    ])
    .assert()
    .success();
    let o = e.cmd(&["export", r, "feature"]).output().unwrap();
    let text = String::from_utf8_lossy(&o.stdout).to_string();
    assert!(
        text.contains("`a.txt:10`") && text.contains("old form"),
        "{text}"
    );
    assert!(
        String::from_utf8_lossy(&o.stderr).contains("comment export"),
        "the pointer names the new command"
    );
    assert_eq!(data(&e.ok(&["comment", "list"]))[0]["body"], "old form");
}

#[test]
fn a_saved_review_is_reachable_by_number_and_a_remote_one_must_be_opened_first() {
    let e = env();
    e.ok(&["comment", "add", "--path", "a.txt", "--line", "10", "x"]);
    let elsewhere = e.home.path().join("elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap();
    let mut c = cli(&elsewhere);
    c.env("PERUSAL_DB", &e.db)
        .args(["--json", "-r", "#1", "comment", "list"]);
    let o = c.output().unwrap();
    let v: Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(data(&v).as_array().unwrap().len(), 1, "{v}");
    let (code, v) = e.json(&["-r", "https://github.com/o/r/pull/9", "comment", "list"]);
    assert_eq!((code, v["error"]["code"].as_str()), (3, Some("not_found")));
    assert!(v["error"]["hint"].as_str().unwrap().contains("review open"));
    let (code, _) = e.json(&["-r", "#77", "comment", "list"]);
    assert_eq!(code, 3);
}

/// The stable JSON of the data, warnings and errors (the paths of the temporary directory stay out of it).
fn stable(v: &Value) -> Value {
    let mut m = v.as_object().unwrap().clone();
    m.remove("review");
    Value::Object(m)
}

#[test]
fn json_snapshots() {
    let e = env();
    assert_snapshot(
        "comment_add",
        &stable(&e.ok(&[
            "comment",
            "add",
            "--path",
            "a.txt",
            "--lines",
            "9-11",
            "--suggest",
            "let x = y;",
            "Simplify.",
        ])),
    );
    assert_snapshot(
        "comment_add_outside_diff",
        &stable(&e.ok(&[
            "comment", "add", "--path", "a.txt", "--line", "25", "--ai", "far away",
        ])),
    );
    e.ok(&[
        "comment", "add", "--path", "a.txt", "--line", "10", "--old", "old side",
    ]);
    e.ok(&["comment", "add", "general"]);
    assert_snapshot("comment_list", &stable(&e.ok(&["comment", "list"])));
    assert_snapshot("comment_show", &stable(&e.ok(&["comment", "show", "1"])));
    let f = e.home.path().join("bad.json");
    std::fs::write(
        &f,
        r#"[{"body":"ok"},{"path":"a.txt","start_line":3,"end_line":1,"body":"x"}]"#,
    )
    .unwrap();
    assert_snapshot(
        "comment_import_error",
        &stable(&e.json(&["comment", "import", f.to_str().unwrap()]).1),
    );
    assert_snapshot(
        "comment_delete_needs_confirmation",
        &stable(&e.json(&["comment", "delete", "--all"]).1),
    );
}

/// PER-39: `--home` must find the clone cache of a remote review just as `PERUSAL_HOME` does.
#[tokio::test]
async fn home_flag_and_env_agree_on_commentable_for_a_remote_review() {
    let w = common::remote::World::github().await;
    let add = |line: &'static str| {
        [
            "--json", "comment", "add", "--path", "a.txt", "--line", line, "x",
        ]
    };
    for flag in [true, false] {
        let data_dir = tempfile::tempdir().unwrap();
        let dir = data_dir.path().display().to_string();
        let (pre, env): (Vec<&str>, Vec<(&str, &std::path::Path)>) = if flag {
            (vec!["--home", &dir], vec![])
        } else {
            (vec![], vec![("PERUSAL_HOME", data_dir.path())])
        };
        let open = [&pre[..], &["review", "open", common::remote::GH]].concat();
        w.run_env(&open, &env).await.ok();
        for (line, expected) in [("10", true), ("25", false)] {
            let args = [&pre[..], &add(line)].concat();
            let d = w.run_env(&args, &env).await.ok().data();
            assert_eq!(
                d["commentable"], expected,
                "line {line}, --home: {flag}: {d}"
            );
        }
    }
}

#[test]
fn a_dash_as_body_file_is_standard_input_and_an_empty_one_is_refused() {
    let e = env();
    e.ok(&["review", "open", ".:feature", "--base", "main"]);
    e.cmd(&["comment", "add", "--body-file", "-"])
        .write_stdin("")
        .assert()
        .code(2);
    e.cmd(&["comment", "add", "--body-file", "-"])
        .write_stdin("typed on stdin\n")
        .assert()
        .success();
    let data = e.ok(&["comment", "list"])["data"].clone();
    assert_eq!(data.as_array().unwrap().len(), 1, "{data}");
    assert_eq!(data[0]["body"], "typed on stdin");
}

#[test]
fn a_json_export_imports_back_on_the_same_side() {
    let e = env();
    e.ok(&["review", "open", ".:feature", "--base", "main"]);
    e.ok(&[
        "comment", "add", "--path", "a.txt", "--line", "10", "--old", "removed",
    ]);
    let file = e.home.path().join("drafts.json");
    let file = file.to_str().unwrap();
    e.cmd(&["comment", "export", "--format", "json", "--out", file])
        .assert()
        .success();
    let again = e.ok(&["comment", "import", file, "--dedupe"]);
    let list = e.ok(&["comment", "list"])["data"].clone();
    assert_eq!(list.as_array().unwrap().len(), 1, "{again} {list}");
    assert_eq!(list[0]["side"], "old");
}

#[test]
fn whole_file_comments() {
    let e = env();
    let a = e.ok(&["comment", "add", "--path", "a.txt", "Split this file."]);
    assert_eq!(
        (
            data(&a)["scope"].as_str(),
            data(&a)["commentable"].as_bool()
        ),
        (Some("file"), Some(true))
    );
    e.ok(&[
        "comment", "add", "--path", "a.txt", "--line", "10", "inline",
    ]);
    e.ok(&["comment", "add", "global"]);
    let l = e.ok(&["comment", "list", "--whole-file"]);
    let rows = data(&l).as_array().unwrap();
    assert_eq!(rows.len(), 1, "{l}");
    assert_eq!(rows[0]["where"], "a.txt (whole file)");

    // an inline draft becomes a file comment
    e.ok(&["comment", "relocate", "2", "--whole-file"]);
    let (s, r) = e.store();
    let d = &s.drafts(r).unwrap()[1];
    assert_eq!((d.file.as_deref(), d.start_line), (Some("a.txt"), None));
}
