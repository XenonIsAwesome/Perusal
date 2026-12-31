//! The whole loop against mock hosts and a local git remote, once per host: `review open`, `files`, `diff`, `comment add`,
//! `submit --dry-run`, `submit --yes`. And the `recipes` and `admin` guides run as written: every command line in them is
//! executed, in order, with the example names swapped for the mock world's.
mod common;
use common::remote::*;
use perusal_cli::docs;
use serde_json::{json, Value};
use std::path::Path;
use wiremock::matchers::{method, path};
use wiremock::{Mock, ResponseTemplate};

async fn whole_loop(w: &World, url: &str) {
    w.run(&["review", "open", url, "--json"]).await.ok();
    let files = w.run(&["files", "--json"]).await.ok().data();
    assert_eq!(files[0]["path"], "a.txt", "{files}");
    let diff = w.run(&["diff", "a.txt", "--json"]).await.ok().out;
    assert!(diff.contains("changed 10"), "{diff}");
    w.run(&[
        "comment",
        "add",
        "--path",
        "a.txt",
        "--line",
        "10",
        "Why changed?",
        "--json",
    ])
    .await
    .ok();
    let dry = w
        .run(&[
            "submit",
            "--summary",
            "One question.",
            "--dry-run",
            "--json",
        ])
        .await
        .ok()
        .data();
    assert_eq!(dry["preflight"]["drafts"]["inline"], 1, "{dry}");
    assert!(w.writes().await.is_empty(), "a dry run posts nothing");
    let done = w
        .run(&["submit", "--summary", "One question.", "--yes", "--json"])
        .await
        .ok()
        .data();
    assert_eq!(done["submitted"], true, "{done}");
}

#[tokio::test(flavor = "multi_thread")]
async fn github_open_read_comment_and_submit() {
    let w = World::github().await;
    accept(&w.server, "POST", "/repos/o/r/pulls/5/reviews").await;
    whole_loop(&w, GH).await;
    let posted = w.writes().await;
    assert_eq!(posted.len(), 1, "{posted:?}");
    let body = &posted[0].2;
    assert_eq!(body["event"], "COMMENT");
    assert_eq!(body["commit_id"], w.head.as_str());
    assert_eq!(body["body"], "One question.");
    assert_eq!(body["comments"][0]["path"], "a.txt");
    assert_eq!(body["comments"][0]["line"], 10);
}

#[tokio::test(flavor = "multi_thread")]
async fn gitlab_open_read_comment_and_submit() {
    let w = World::gitlab().await;
    Mock::given(method("POST"))
        .and(path(format!("{GLB}/draft_notes")))
        .respond_with(ResponseTemplate::new(201).set_body_json(json!({"id": 9})))
        .mount(&w.server)
        .await;
    accept(
        &w.server,
        "POST",
        &format!("{GLB}/draft_notes/bulk_publish"),
    )
    .await;
    // nothing was held back by the publish
    Mock::given(method("GET"))
        .and(path(format!("{GLB}/draft_notes")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([])))
        .mount(&w.server)
        .await;
    whole_loop(&w, GL).await;
    let posted: Vec<String> = w
        .writes()
        .await
        .iter()
        .map(|(m, p, _)| format!("{m} {}", p.trim_start_matches(GLB)))
        .collect();
    assert_eq!(
        posted,
        [
            "POST /draft_notes",
            "POST /draft_notes",
            "POST /draft_notes/bulk_publish"
        ]
    );
}

/// The command lines of a guide as argv without the program name.
fn lines_of(subject: &str) -> Vec<Vec<String>> {
    docs::invocations(docs::guide(subject).unwrap().text)
        .into_iter()
        .map(|w| w[1..].to_vec())
        .collect()
}

/// Runs one guide line, with the example request swapped for the mock one.
async fn run_line(w: &World, argv: &[String], env: &[(&str, &Path)]) {
    let args: Vec<String> = argv
        .iter()
        .map(|a| match a.as_str() {
            "github.com/o/r#5" | "github.com/o/r#3" => GH.to_string(),
            "~/src/app:feature" => format!("{}:feat", w.h.path().join("work").display()),
            "1234" => "1".to_string(),
            "/tmp/big-mr" => w.h.path().join("big-mr").display().to_string(),
            _ => a.clone(),
        })
        .collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let o = w.run_env(&args, env).await;
    assert_eq!(
        o.code,
        0,
        "`perusal-cli {}`\nstdout: {}\nstderr: {}",
        argv.join(" "),
        o.out,
        o.err
    );
}

async fn green_checks(w: &World) {
    let run = json!({"name": "build", "status": "completed", "conclusion": "success", "html_url": "https://ci/build"});
    for (tail, body) in [
        ("check-runs", json!({"total_count": 1, "check_runs": [run]})),
        ("status", json!({"state": "success", "statuses": []})),
    ] {
        Mock::given(method("GET"))
            .and(path(format!("/repos/o/r/commits/{}/{tail}", w.head)))
            .respond_with(ResponseTemplate::new(200).set_body_json(body))
            .with_priority(1)
            .mount(&w.server)
            .await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn every_line_of_guide_recipes_runs() {
    let w = World::github().await;
    green_checks(&w).await;
    accept(&w.server, "POST", "/repos/o/r/pulls/5/reviews").await;
    std::fs::write(
        w.h.path().join("findings.json"),
        r#"[{"path":"a.txt","start_line":10,"end_line":10,"body":"Why changed?","severity":"minor"}]"#,
    )
    .unwrap();
    std::fs::write(w.h.path().join("summary.md"), "One question.\n").unwrap();
    // `gui open` starts this instead of the desktop app
    let gui: &[(&str, &Path)] = &[("PERUSAL_GUI", Path::new("/bin/true"))];
    let lines = lines_of("recipes");
    assert!(lines.len() > 30, "only {} lines", lines.len());
    for argv in lines {
        run_line(&w, &argv, gui).await;
    }
    let posted = w.writes().await;
    assert_eq!(
        posted.len(),
        1,
        "only the line with --yes posts: {posted:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn every_line_of_guide_admin_runs() {
    let w = World::github().await;
    w.run(&["review", "open", GH]).await.ok();
    let gui: &[(&str, &Path)] = &[("PERUSAL_GUI", Path::new("/bin/true"))];
    for mut argv in lines_of("admin") {
        // the budgets hold for a release build only; this checks the command line, `cargo test` builds debug
        if argv.starts_with(&["dev".into(), "bench".into()]) {
            argv.push("--help".into());
        }
        run_line(&w, &argv, gui).await;
    }
}

/// The "changing request" recipe has to get through a force-push, which is not a `new_commits` event.
#[tokio::test(flavor = "multi_thread")]
async fn the_changing_request_recipe_sees_a_force_push() {
    let w = World::github().await;
    w.run(&["review", "open", GH]).await.ok();
    w.run(&["watch", "--once"]).await.ok();

    let work = w.h.path().join("work");
    std::fs::write(work.join("a.txt"), lines("rewritten 10")).unwrap();
    git(&work, &["commit", "-qa", "--amend", "-m", "rewritten"]);
    git(&work, &["push", "-qf", "origin", "feat:refs/pull/5/head"]);
    let new = git(&work, &["rev-parse", "HEAD"]);
    for (p, body) in [
        (
            "/repos/o/r/pulls/5".to_string(),
            json!({"title": "T", "state": "open", "merged": false, "user": {"login": "bob"},
                "head": {"sha": new, "ref": "feat"}, "base": {"ref": "main"}, "html_url": GH, "body": ""}),
        ),
        (
            format!("/repos/o/r/compare/{}...{new}", w.head),
            json!({"status": "diverged"}),
        ),
        (
            format!("/repos/o/r/commits/{new}/check-runs"),
            json!({"check_runs": []}),
        ),
    ] {
        Mock::given(method("GET"))
            .and(path(p))
            .respond_with(ResponseTemplate::new(200).set_body_json(body))
            .with_priority(1)
            .mount(&w.server)
            .await;
    }

    let check = w.run(&["review", "check", "--json"]).await.ok().data();
    assert!(check.to_string().contains("force_pushed"), "{check}");
    let events = w.run(&["watch", "--once", "--jsonl"]).await.ok().out;
    assert!(events.contains(r#""force_pushed""#), "{events}");
    assert!(!events.contains(r#""new_commits""#), "{events}");
    w.run(&["review", "update"]).await.ok();
    let after = w.run(&["review", "check", "--strict"]).await;
    after.ok();
}

#[test]
fn the_changing_request_recipe_does_not_wait_for_new_commits_only() {
    let waits = lines_of("recipes")
        .into_iter()
        .any(|a| a.iter().any(|w| w == "--until"));
    assert!(
        !waits,
        "`--until` takes one event and would miss a force-push"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn the_admin_report_commands_answer_with_json() {
    let w = World::github().await;
    for args in [
        &["doctor", "--json"][..],
        &["cache", "list", "--json"],
        &["db", "stats", "--json"],
        &["version", "--json"],
        &["commands", "--json"],
    ] {
        let v: Value = w.run(args).await.ok().json();
        assert_eq!(v["ok"], true, "{args:?}: {v}");
    }
}
