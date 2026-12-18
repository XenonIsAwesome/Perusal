//! The CLI and the desktop app share one database: a review made by either shows in the other's store, and the default
//! location is the app's, never `./perusal.sqlite`. The "app side" here is `perusal_core::store::Store` opened exactly as
//! `crates/ui/src/model.rs` does (`Store::open(db_path)`, key `local:<canonical repo>#<branch>`, title `<branch> (local)`).
mod common;
use common::{cli, gen_repo, git};
use perusal_core::store::Store;

fn app_key(repo: &std::path::Path, branch: &str) -> String {
    format!("local:{}#{branch}", repo.canonicalize().unwrap().display())
}

#[test]
fn a_review_made_by_the_cli_is_in_the_apps_store() {
    let h = tempfile::tempdir().unwrap();
    let repo = gen_repo(h.path(), 4);
    let db = h.path().join("shared.sqlite");
    let r = repo.to_str().unwrap();
    cli(h.path())
        .env("PERUSAL_DB", &db)
        .args(["view", r, "feature", "src/m0/f0.txt"])
        .assert()
        .success();
    cli(h.path())
        .env("PERUSAL_DB", &db)
        .args([
            "draft",
            r,
            "feature",
            "needs a test",
            "--file",
            "src/m1/f1.txt",
            "--line",
            "3",
        ])
        .assert()
        .success();

    let app = Store::open(&db.display().to_string()).unwrap();
    let rows = app.recent_rows().unwrap();
    assert_eq!(rows.len(), 1, "two commands, one review: {rows:?}");
    let row = &rows[0];
    assert_eq!(
        (
            row.key.as_str(),
            row.title.as_str(),
            row.viewed,
            row.drafts,
            row.total
        ),
        (
            app_key(&repo, "feature").as_str(),
            "feature (local)",
            1,
            1,
            4
        )
    );
    assert_eq!(app.viewed(row.id).unwrap(), ["src/m0/f0.txt"]);
    let d = &app.drafts(row.id).unwrap()[0];
    assert_eq!(
        (d.body.as_str(), d.file.as_deref(), d.start_line, d.ai),
        ("needs a test", Some("src/m1/f1.txt"), Some(3), false)
    );
    // the app reopening the same branch finds the same row instead of making a second one
    assert_eq!(
        app.open_review(&app_key(&repo, "feature"), "feature (local)", "feature", 4)
            .unwrap(),
        row.id
    );
}

#[test]
fn a_review_made_by_the_app_is_seen_by_the_cli() {
    let h = tempfile::tempdir().unwrap();
    let repo = gen_repo(h.path(), 4);
    let db = h.path().join("shared.sqlite");
    let app = Store::open(&db.display().to_string()).unwrap();
    let id = app
        .open_review(&app_key(&repo, "feature"), "feature (local)", "feature", 4)
        .unwrap();
    app.set_viewed(id, "src/m2/f2.txt", true).unwrap();
    app.add_draft(
        id,
        Some("src/m0/f0.txt"),
        Some((1, 2)),
        "from the desktop",
        false,
    )
    .unwrap();

    let r = repo.to_str().unwrap();
    let out = cli(h.path())
        .env("PERUSAL_DB", &db)
        .args(["files", r, "feature"])
        .assert()
        .success()
        .get_output()
        .clone();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.starts_with("viewed 1/4\n"), "{text}");
    assert!(
        text.contains("v modified +1 -1 src/m2/f2.txt")
            || text
                .lines()
                .any(|l| l.starts_with("v ") && l.ends_with("src/m2/f2.txt")),
        "{text}"
    );
    let md = cli(h.path())
        .env("PERUSAL_DB", &db)
        .args(["export", r, "feature"])
        .assert()
        .success()
        .get_output()
        .clone();
    assert!(String::from_utf8_lossy(&md.stdout).contains("from the desktop"));
    assert_eq!(
        app.recent_rows().unwrap().len(),
        1,
        "the CLI reused the app's row"
    );

    // and the CLI remembers it as the current review, bound to this database
    let state =
        std::fs::read_to_string(h.path().join(".local/share/perusal/cli_state.toml")).unwrap();
    assert!(
        state.contains(&format!("current = {id}")) && state.contains(&db.display().to_string()),
        "{state}"
    );
}

#[test]
fn default_database_is_the_apps_not_the_working_directory() {
    let h = tempfile::tempdir().unwrap();
    let repo = gen_repo(h.path(), 2);
    let r = repo.to_str().unwrap();
    cli(h.path())
        .args(["files", r, "feature"])
        .assert()
        .success();
    assert!(
        h.path()
            .join(".local/share/perusal/perusal.sqlite")
            .exists(),
        "~/.local/share/perusal/perusal.sqlite"
    );
    assert!(
        !h.path().join("perusal.sqlite").exists() && !repo.join("perusal.sqlite").exists(),
        "nothing in the working directory"
    );

    // the same lookup order as the app: PERUSAL_HOME, XDG_DATA_HOME, then --db / PERUSAL_DB which win over both
    cli(h.path())
        .env("XDG_DATA_HOME", h.path().join("xdg"))
        .args(["files", r, "feature"])
        .assert()
        .success();
    assert!(h.path().join("xdg/perusal/perusal.sqlite").exists());
    cli(h.path())
        .env("PERUSAL_HOME", h.path().join("ph"))
        .env("XDG_DATA_HOME", h.path().join("xdg2"))
        .args(["files", r, "feature"])
        .assert()
        .success();
    assert!(h.path().join("ph/perusal.sqlite").exists() && !h.path().join("xdg2").exists());
    cli(h.path())
        .args([
            "--home",
            h.path().join("flaghome").to_str().unwrap(),
            "files",
            r,
            "feature",
        ])
        .assert()
        .success();
    assert!(h.path().join("flaghome/perusal.sqlite").exists());
    cli(h.path())
        .env("PERUSAL_DB", h.path().join("env.sqlite"))
        .args([
            "--db",
            h.path().join("flag.sqlite").to_str().unwrap(),
            "files",
            r,
            "feature",
        ])
        .assert()
        .success();
    assert!(
        h.path().join("flag.sqlite").exists() && !h.path().join("env.sqlite").exists(),
        "--db beats PERUSAL_DB"
    );
}

#[test]
fn the_default_branch_is_detected_not_assumed_to_be_main() {
    for default in ["master", "develop"] {
        let h = tempfile::tempdir().unwrap();
        let repo = gen_repo(h.path(), 3);
        git(&repo, &["branch", "-m", "main", default]);
        let r = repo.to_str().unwrap();
        // every one of these used to fail with "unknown revision main...feature"
        let out = cli(h.path())
            .args(["files", r, "feature"])
            .assert()
            .success()
            .get_output()
            .clone();
        assert_eq!(
            String::from_utf8_lossy(&out.stdout).lines().count(),
            4,
            "{default}: progress line + 3 files"
        );
        cli(h.path())
            .args(["view", r, "feature", "src/m0/f0.txt"])
            .assert()
            .success();
        cli(h.path())
            .args(["draft", r, "feature", "hi"])
            .assert()
            .success();
        cli(h.path())
            .args(["export", r, "feature"])
            .assert()
            .success();
    }
}

#[test]
fn an_explicit_base_still_wins() {
    let h = tempfile::tempdir().unwrap();
    let repo = gen_repo(h.path(), 3);
    let r = repo.to_str().unwrap();
    git(&repo, &["branch", "release", "feature"]);
    let out = cli(h.path())
        .args(["files", r, "feature", "--base", "release"])
        .assert()
        .success()
        .get_output()
        .clone();
    assert_eq!(
        String::from_utf8_lossy(&out.stdout).lines().count(),
        1,
        "feature..release has no changes: only the progress line"
    );
}

#[test]
fn legacy_files_output_is_unchanged_and_points_at_the_new_form() {
    let h = tempfile::tempdir().unwrap();
    let repo = gen_repo(h.path(), 12);
    let r = repo.to_str().unwrap();
    cli(h.path())
        .args(["view", r, "feature", "src/m1/f1.txt"])
        .assert()
        .success();
    let o = cli(h.path())
        .args([
            "files",
            r,
            "feature",
            "--filter",
            "additions > 0",
            "--sort",
            "name desc",
        ])
        .assert()
        .success()
        .get_output()
        .clone();
    let text = String::from_utf8_lossy(&o.stdout);
    let mut lines = text.lines();
    assert_eq!(lines.next(), Some("viewed 1/12"));
    assert_eq!(lines.next(), Some("  modified +4 -4 src/m9/f9.txt"));
    assert!(
        text.contains("\nv modified +4 -4 src/m1/f1.txt\n"),
        "{text}"
    );
    let note = String::from_utf8_lossy(&o.stderr);
    assert!(
        note.starts_with(
            "note: `perusal-cli files` is the old form; use `perusal-cli -r <REPO>:<BRANCH> files`"
        ),
        "{note}"
    );
    // --quiet silences the pointer, --json gives the same data as a document
    let q = cli(h.path())
        .args(["-q", "files", r, "feature"])
        .assert()
        .success()
        .get_output()
        .clone();
    assert!(q.stderr.is_empty());
    let j = cli(h.path())
        .args(["--json", "files", r, "feature"])
        .assert()
        .success()
        .get_output()
        .clone();
    let d: serde_json::Value = serde_json::from_slice(&j.stdout).unwrap();
    assert_eq!(
        (
            d["command"].clone(),
            d["data"]["viewed"].clone(),
            d["data"]["files"].as_array().unwrap().len(),
            d["review"]["id"].is_number()
        ),
        ("files".into(), 1.into(), 12, true)
    );
}

#[test]
fn gen_and_bench_aliases_forward_to_dev() {
    let h = tempfile::tempdir().unwrap();
    let out = h.path().join("g");
    let o = cli(h.path())
        .args([
            "gen",
            out.to_str().unwrap(),
            "--files",
            "5",
            "--lines",
            "20",
        ])
        .assert()
        .success()
        .get_output()
        .clone();
    assert!(String::from_utf8_lossy(&o.stderr).contains("use `perusal-cli dev gen <DIR>`"));
    assert!(out.join(".git").exists());
    let out2 = h.path().join("g2");
    cli(h.path())
        .args([
            "dev",
            "gen",
            out2.to_str().unwrap(),
            "--files",
            "5",
            "--lines",
            "20",
        ])
        .assert()
        .success()
        .stderr("");
    assert!(out2.join(".git").exists());
}
