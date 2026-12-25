//! `ci status`, `ci wait` and `watch` against the mock hosts (`PERUSAL_API_BASE`).
mod common;

use common::remote::{World, GH, GL, GLB};
use serde_json::{json, Value};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn ok(body: Value) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(body)
}

/// Answers `p` with each response in turn, the last one for good. Wins over what was mounted before.
async fn sequence(server: &MockServer, p: &str, mut answers: Vec<ResponseTemplate>) {
    let last = answers.pop().unwrap();
    // one priority for all: wiremock then takes the first mounted that still answers, and a numbered priority would tie
    // with the World's own mocks (5) from the fifth answer on
    for a in answers {
        Mock::given(method("GET"))
            .and(path(p))
            .respond_with(a)
            .up_to_n_times(1)
            .with_priority(1)
            .mount(server)
            .await;
    }
    Mock::given(method("GET"))
        .and(path(p))
        .respond_with(last)
        .with_priority(1)
        .mount(server)
        .await;
}

fn run_of(name: &str, status: &str, conclusion: &str) -> Value {
    json!({"name": name, "status": status, "conclusion": conclusion, "html_url": format!("https://ci/{name}")})
}
fn runs(v: Vec<Value>) -> ResponseTemplate {
    ok(json!({"total_count": v.len(), "check_runs": v}))
}
fn checks_path(sha: &str) -> String {
    format!("/repos/o/r/commits/{sha}/check-runs")
}
fn status_path(sha: &str) -> String {
    format!("/repos/o/r/commits/{sha}/status")
}
fn pull(head: &str, state: &str, merged: bool) -> ResponseTemplate {
    ok(
        json!({"title": "T", "state": state, "merged": merged, "user": {"login": "bob"}, "head": {"sha": head, "ref": "feat"},
        "base": {"ref": "main"}, "html_url": GH, "body": ""}),
    )
}
fn lines(out: &str) -> Vec<Value> {
    out.lines()
        .map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("{e}: {l}")))
        .collect()
}
fn names(events: &[Value]) -> Vec<String> {
    events
        .iter()
        .filter_map(|e| e["event"].as_str().map(String::from))
        .collect()
}

const WAIT: [&str; 5] = ["ci", "wait", GH, "--interval", "100ms"];

#[tokio::test(flavor = "multi_thread")]
async fn status_merges_github_checks_and_commit_statuses() {
    let w = World::github().await;
    let s = &w.server;
    sequence(
        s,
        &checks_path(&w.head),
        vec![runs(vec![
            run_of("build", "completed", "success"),
            run_of("docs", "completed", "skipped"),
            run_of("test", "in_progress", ""),
        ])],
    )
    .await;
    sequence(s, &status_path(&w.head), vec![ok(json!({"statuses": [{"context": "legacy/lint", "state": "error", "target_url": "https://ci/lint"}]}))]).await;
    let d = w.run(&["ci", "status", GH, "--json"]).await.ok().data();
    assert_eq!(
        (d["state"].as_str(), d["finished"].as_bool()),
        (Some("failed"), Some(false)),
        "{d}"
    );
    assert_eq!(d["head"], w.head.as_str());
    assert_eq!(d["ci_url"], format!("{GH}/checks"));
    let jobs: Vec<(&str, &str, &str)> = d["jobs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|j| {
            (
                j["name"].as_str().unwrap(),
                j["state"].as_str().unwrap(),
                j["group"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        jobs,
        [
            ("build", "success", "check"),
            ("docs", "none", "check"),
            ("test", "running", "check"),
            ("legacy/lint", "failed", "status")
        ]
    );
    let human = w.run(&["ci", "status", GH]).await.ok().out;
    assert!(
        human.starts_with("checks failed") && human.contains("legacy/lint"),
        "{human}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn wait_goes_from_pending_to_success_with_progress_on_stderr() {
    let w = World::github().await;
    sequence(
        &w.server,
        &checks_path(&w.head),
        vec![
            runs(vec![]),
            runs(vec![run_of("t", "queued", "")]),
            runs(vec![run_of("t", "in_progress", "")]),
            runs(vec![run_of("t", "completed", "success")]),
        ],
    )
    .await;
    let o = w.run(&[&WAIT[..], &["--json"]].concat()).await.ok();
    assert_eq!(o.data()["state"], "success");
    for word in ["none", "pending", "running", "success"] {
        assert!(o.err.contains(&format!("checks {word}:")), "{}", o.err);
    }
    let o = w.run(&WAIT).await.ok();
    assert_eq!(o.out.lines().count(), 1, "{}", o.out);
    assert!(o.out.contains("checks passed"), "{}", o.out);
}

#[tokio::test(flavor = "multi_thread")]
async fn wait_fails_on_a_failed_or_canceled_run_and_streams_jsonl() {
    let w = World::github().await;
    sequence(
        &w.server,
        &checks_path(&w.head),
        vec![
            runs(vec![
                run_of("a", "in_progress", ""),
                run_of("b", "completed", "failure"),
            ]),
            runs(vec![
                run_of("a", "completed", "success"),
                run_of("b", "completed", "failure"),
            ]),
        ],
    )
    .await;
    let o = w
        .run(&[&WAIT[..], &["--jsonl"]].concat())
        .await
        .fails(10, "ci_failed");
    let l = lines(&o.out);
    assert_eq!(
        names(&l),
        ["ci_state", "ci_state", "ci_finished"],
        "{}",
        o.out
    );
    assert_eq!(
        (l[0]["done"].as_u64(), l[0]["total"].as_u64()),
        (Some(1), Some(2))
    );
    assert_eq!(l[2]["failed_jobs"], json!(["b"]));
    assert_eq!(l[3]["error"]["code"], "ci_failed");
    assert_eq!(l[3]["error"]["item"]["state"], "failed");
}

#[tokio::test(flavor = "multi_thread")]
async fn canceled_runs_exit_10() {
    let w = World::github().await;
    sequence(
        &w.server,
        &checks_path(&w.head),
        vec![runs(vec![
            run_of("a", "completed", "success"),
            run_of("b", "completed", "cancelled"),
        ])],
    )
    .await;
    w.run(&WAIT).await.fails(10, "canceled");
}

#[tokio::test(flavor = "multi_thread")]
async fn wait_gives_up_with_exit_11() {
    let w = World::github().await;
    // the World's check-runs stay empty: no checks is not a success
    let o = w
        .run(&[&WAIT[..], &["--timeout", "300ms", "--json"]].concat())
        .await
        .fails(11, "no checks appeared");
    assert_eq!(o.json()["error"]["code"], "timeout");
    assert_eq!(o.json()["error"]["retryable"], true);
    sequence(
        &w.server,
        &checks_path(&w.head),
        vec![runs(vec![run_of("t", "in_progress", "")])],
    )
    .await;
    w.run(&[&WAIT[..], &["--timeout", "300ms"]].concat())
        .await
        .fails(11, "checks still running");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_refused_source_is_never_a_green_gate() {
    let w = World::github().await;
    sequence(
        &w.server,
        &checks_path(&w.head),
        vec![runs(vec![run_of("t", "completed", "success")])],
    )
    .await;
    sequence(
        &w.server,
        &status_path(&w.head),
        vec![ResponseTemplate::new(403)],
    )
    .await;
    let o = w.run(&["ci", "status", GH, "--json"]).await.ok();
    assert_eq!(o.json()["warnings"][0]["code"], "ci_incomplete");
    w.run(&WAIT)
        .await
        .fails(4, "may not read the commit statuses");
}

#[tokio::test(flavor = "multi_thread")]
async fn rate_limits_exit_5_with_retry_after() {
    let w = World::github().await;
    let limit = || ResponseTemplate::new(429).insert_header("retry-after", "42");
    // the secondary limit is a 403
    let secondary = ResponseTemplate::new(403).insert_header("retry-after", "7");
    sequence(
        &w.server,
        &checks_path(&w.head),
        vec![limit(), secondary, limit()],
    )
    .await;
    for (args, secs) in [
        (vec!["ci", "status", GH], 42),
        ([&WAIT[..]].concat(), 7),
        (vec!["watch", GH, "--interval", "100ms"], 42),
    ] {
        let o = w
            .run(&[&args[..], &["--json"]].concat())
            .await
            .fails(5, "rate_limited");
        assert_eq!(
            o.json()["error"]["retry_after"],
            secs,
            "{args:?}: {}",
            o.out
        );
    }
}

fn mr(head: &str, state: &str, pipeline: Value) -> ResponseTemplate {
    ok(
        json!({"title": "T", "state": state, "author": {"username": "bob"}, "sha": head, "source_branch": "feat",
        "target_branch": "main", "web_url": GL, "head_pipeline": pipeline}),
    )
}

#[tokio::test(flavor = "multi_thread")]
async fn gitlab_pipelines_are_normalised() {
    let w = World::gitlab().await;
    let pipe = |status: &str, sha: &str| json!({"id": 9, "project_id": 3, "status": status, "sha": sha, "ref": "feat", "web_url": "https://ci/9"});
    sequence(
        &w.server,
        GLB,
        vec![mr(&w.head, "opened", pipe("created", &w.head))],
    )
    .await;
    sequence(
        &w.server,
        "/projects/3/pipelines/9/jobs",
        vec![ok(json!([
        {"name": "build", "stage": "build", "status": "success", "web_url": "https://ci/j1"},
        {"name": "deploy", "stage": "ship", "status": "manual", "web_url": "https://ci/j2"}]))],
    )
    .await;
    let d = w.run(&["ci", "status", GL, "--json"]).await.ok().data();
    assert_eq!(
        (d["state"].as_str(), d["ci_url"].as_str()),
        (Some("pending"), Some("https://ci/9")),
        "{d}"
    );
    assert_eq!(d["jobs"][0]["group"], "build");
    assert_eq!(
        (
            d["jobs"][1]["state"].as_str(),
            d["jobs"][1]["detail"].as_str()
        ),
        (Some("none"), Some("manual"))
    );

    w.server.reset().await;
    sequence(
        &w.server,
        GLB,
        vec![
            mr(&w.head, "opened", pipe("running", &w.head)),
            mr(&w.head, "opened", pipe("success", &w.head)),
        ],
    )
    .await;
    w.run(&["ci", "wait", GL, "--interval", "100ms"]).await.ok();

    w.server.reset().await;
    sequence(
        &w.server,
        GLB,
        vec![mr(&w.head, "opened", pipe("failed", &w.head))],
    )
    .await;
    w.run(&["ci", "wait", GL, "--interval", "100ms"])
        .await
        .fails(10, "checks failed");

    // the pipeline of the previous head says nothing about this one
    w.server.reset().await;
    sequence(
        &w.server,
        GLB,
        vec![mr(&w.head, "opened", pipe("success", "0000000"))],
    )
    .await;
    let d = w.run(&["ci", "status", GL, "--json"]).await.ok().data();
    assert_eq!(d["state"], "none", "{d}");
}

#[tokio::test(flavor = "multi_thread")]
async fn gitlab_force_push_is_told_apart_by_the_merge_base() {
    let w = World::gitlab().await;
    w.run(&["watch", GL, "--once"]).await.ok();
    let new = "3333333333333333333333333333333333333333";
    w.server.reset().await;
    sequence(&w.server, GLB, vec![mr(new, "opened", Value::Null)]).await;
    sequence(
        &w.server,
        &format!("{GLB}/discussions"),
        vec![ok(json!([]))],
    )
    .await;
    let base = "/projects/g%2Fp/repository/merge_base";
    sequence(&w.server, base, vec![ok(json!({"id": "4444"}))]).await;
    let e = lines(&w.run(&["watch", GL, "--once", "--jsonl"]).await.ok().out);
    assert_eq!(names(&e), ["force_pushed"], "{e:?}");
}

fn comment(id: u64, reply_to: Option<u64>, body: &str) -> Value {
    json!({"id": id, "in_reply_to_id": reply_to, "path": "a.txt", "line": 10, "side": "RIGHT", "user": {"login": "bob"}, "body": body})
}

#[tokio::test(flavor = "multi_thread")]
async fn once_reports_what_changed_since_the_last_watch_in_order() {
    let w = World::github().await;
    let s = &w.server;
    let once = ["watch", GH, "--once", "--jsonl"];
    let first = w.run(&once).await.ok();
    assert_eq!(first.out, "", "the first watch is the baseline");
    assert!(first.err.contains("starting point"), "{}", first.err);
    assert_eq!(w.run(&once).await.ok().out, "");

    let new = "1111111111111111111111111111111111111111";
    sequence(s, "/repos/o/r/pulls/5", vec![pull(new, "open", false)]).await;
    sequence(
        s,
        &format!("/repos/o/r/compare/{}...{new}", w.head),
        vec![ok(json!({"status": "ahead"}))],
    )
    .await;
    sequence(
        s,
        &checks_path(new),
        vec![runs(vec![run_of("unit", "completed", "failure")])],
    )
    .await;
    sequence(
        s,
        "/repos/o/r/pulls/5/comments",
        vec![ok(json!([
            comment(1, None, "why changed?"),
            comment(2, Some(1), "because"),
            comment(3, None, "outdated note"),
            comment(4, Some(1), "still wrong"),
            comment(5, None, "and this")
        ]))],
    )
    .await;
    let e = lines(&w.run(&once).await.ok().out);
    assert_eq!(
        names(&e),
        [
            "new_commits",
            "ci_changed",
            "ci_failed",
            "new_thread",
            "thread_reply"
        ]
    );
    assert_eq!(e[0]["detail"], json!({"old": w.head, "new": new}));
    assert_eq!(e[1]["detail"]["from"], "none");
    assert_eq!(e[2]["detail"]["failed_jobs"], json!(["unit"]));
    assert_eq!(
        (
            e[3]["detail"]["thread"].as_str(),
            e[4]["detail"]["body"].as_str()
        ),
        (Some("5"), Some("still wrong"))
    );
    assert!(
        e.iter()
            .all(|x| x["url"] == GH && x["at"].as_str().is_some_and(|t| t.ends_with('Z'))),
        "{e:?}"
    );

    // a force-push: the old head is not behind the new one; then a merge
    let other = "2222222222222222222222222222222222222222";
    w.server.reset().await;
    sequence(
        &w.server,
        "/repos/o/r/pulls/5",
        vec![pull(other, "open", false), pull(other, "closed", true)],
    )
    .await;
    sequence(
        &w.server,
        &format!("/repos/o/r/compare/{new}...{other}"),
        vec![ok(json!({"status": "diverged"}))],
    )
    .await;
    sequence(&w.server, &checks_path(other), vec![runs(vec![])]).await;
    sequence(
        &w.server,
        "/repos/o/r/pulls/5/comments",
        vec![ok(json!([]))],
    )
    .await;
    sequence(
        &w.server,
        "/repos/o/r/issues/5/comments",
        vec![ok(json!([]))],
    )
    .await;
    let o = w.run(&["watch", GH, "--once"]).await.ok();
    assert!(
        o.out.contains("o/r#5  force-pushed  1111111 → 2222222"),
        "{}",
        o.out
    );
    let o = w.run(&["watch", GH, "--once", "--json"]).await.ok();
    assert_eq!(names(o.data().as_array().unwrap()), ["merged"], "{}", o.out);
}

#[tokio::test(flavor = "multi_thread")]
async fn until_ci_failed_exits_10_and_until_others_exit_0() {
    let w = World::github().await;
    sequence(
        &w.server,
        &checks_path(&w.head),
        vec![
            runs(vec![run_of("t", "in_progress", "")]),
            runs(vec![run_of("t", "in_progress", "")]),
            runs(vec![run_of("t", "completed", "failure")]),
        ],
    )
    .await;
    let o = w
        .run(&[
            "watch",
            GH,
            "--jsonl",
            "--interval",
            "100ms",
            "--until",
            "ci_failed",
        ])
        .await
        .fails(10, "ci_failed");
    let l = lines(&o.out);
    assert_eq!(names(&l), ["ci_changed", "ci_failed"], "{}", o.out);
    assert_eq!(l[2]["error"]["exit"], 10);

    sequence(
        &w.server,
        "/repos/o/r/pulls/5/comments",
        vec![ok(json!([comment(1, None, "why changed?")]))],
    )
    .await;
    w.server.reset().await;
    sequence(
        &w.server,
        "/repos/o/r/pulls/5",
        vec![pull(&w.head, "open", false), pull(&w.head, "closed", false)],
    )
    .await;
    sequence(
        &w.server,
        &checks_path(&w.head),
        vec![runs(vec![run_of("t", "completed", "failure")])],
    )
    .await;
    sequence(
        &w.server,
        "/repos/o/r/pulls/5/comments",
        vec![ok(json!([]))],
    )
    .await;
    let o = w
        .run(&["watch", GH, "--interval", "100ms", "--until", "closed"])
        .await
        .ok();
    assert!(o.out.contains("closed without merging"), "{}", o.out);
}

#[tokio::test(flavor = "multi_thread")]
async fn watch_and_ci_need_the_network_and_a_known_event() {
    let w = World::github().await;
    w.run(&["watch", GH, "--offline"]).await.fails(5, "offline");
    w.run(&["ci", "status", GH, "--offline"])
        .await
        .fails(5, "offline");
    w.run(&["watch", GH, "--until", "nonsense"])
        .await
        .fails(2, "nonsense");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_check_that_appears_after_the_others_passed_still_gates() {
    let w = World::github().await;
    let build = || run_of("build", "completed", "success");
    sequence(
        &w.server,
        &checks_path(&w.head),
        vec![
            runs(vec![build()]),
            runs(vec![build(), run_of("deploy-test", "completed", "failure")]),
        ],
    )
    .await;
    w.run(&WAIT).await.fails(10, "checks failed");
}

#[tokio::test(flavor = "multi_thread")]
async fn gitlab_merged_results_pipelines_of_an_older_head_do_not_count() {
    let w = World::gitlab().await;
    let pipe = json!({"id": 9, "project_id": 3, "status": "success", "sha": "mergecommit", "ref": "refs/merge-requests/7/merge"});
    let commit = "/projects/3/repository/commits/mergecommit";
    for (parent, state) in [("0000000", "none"), (w.head.as_str(), "success")] {
        w.server.reset().await;
        sequence(&w.server, GLB, vec![mr(&w.head, "opened", pipe.clone())]).await;
        sequence(
            &w.server,
            commit,
            vec![ok(json!({"parent_ids": ["target", parent]}))],
        )
        .await;
        let d = w.run(&["ci", "status", GL, "--json"]).await.ok().data();
        assert_eq!(d["state"], state, "{d}");
    }
}

/// A `notify-send` that writes `title|body` lines to `$HOME/sent`, and a `PATH` that finds it first.
#[cfg(target_os = "linux")]
fn fake_notify_send(w: &World, script: &str) -> std::path::PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let bin = w.h.path().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let fake = bin.join("notify-send");
    std::fs::write(&fake, format!("#!/bin/sh\n{script}\n")).unwrap();
    std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
    let mut path = bin.into_os_string();
    path.push(":");
    path.push(std::env::var_os("PATH").unwrap_or_default());
    path.into()
}

/// What the fake sent since the last call.
#[cfg(target_os = "linux")]
fn sent(w: &World) -> Vec<String> {
    let file = w.h.path().join("sent");
    let text = std::fs::read_to_string(&file).unwrap_or_default();
    let _ = std::fs::remove_file(file);
    text.lines().map(String::from).collect()
}

#[cfg(target_os = "linux")]
const RECORD: &str = r#"echo "$2|$3" >> "$HOME/sent""#;

#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread")]
async fn watch_notifies_about_ci_as_the_notification_settings_say() {
    let w = World::github().await;
    let t = |status: &str, conclusion: &str| runs(vec![run_of("t", status, conclusion)]);
    let running = || t("in_progress", "");
    let passed = || t("completed", "success");
    let failed = || t("completed", "failure");
    sequence(
        &w.server,
        &checks_path(&w.head),
        vec![
            running(),
            passed(),
            failed(),
            running(),
            t("completed", "cancelled"),
            // master switch off
            passed(),
            failed(),
            // only ci_failed off
            running(),
            failed(),
            passed(),
            // ci_passed off too: no CI news at all
            running(),
        ],
    )
    .await;
    let path = fake_notify_send(&w, RECORD);
    let env = [("PATH", path.as_path())];
    let once = || async {
        w.run_env(&["watch", GH, "--once"], &env).await.ok();
        sent(&w)
    };
    let note = |text: &str| vec![format!("Perusal: o/r#5|{text}")];

    assert!(once().await.is_empty(), "the baseline is not news");
    assert_eq!(once().await, note("checks running → success"));
    assert_eq!(once().await, note("checks failed  t"), "one, not two");
    assert_eq!(once().await, note("checks failed → running"));
    assert_eq!(once().await, note("checks running → canceled"));

    w.run(&["notify", "set", "all", "off"]).await.ok();
    assert!(once().await.is_empty());
    assert!(once().await.is_empty());

    w.run(&["notify", "set", "all", "on"]).await.ok();
    w.run(&["notify", "set", "ci_failed", "off"]).await.ok();
    assert_eq!(once().await, note("checks failed → running"));
    assert!(once().await.is_empty(), "failed is switched off");
    assert_eq!(once().await, note("checks failed → success"));

    w.run(&["notify", "set", "ci_passed", "off"]).await.ok();
    assert!(once().await.is_empty());
}

#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread")]
async fn a_notification_that_cannot_be_sent_does_not_stop_the_watch() {
    let w = World::github().await;
    sequence(
        &w.server,
        &checks_path(&w.head),
        vec![
            runs(vec![run_of("t", "in_progress", "")]),
            runs(vec![run_of("t", "completed", "failure")]),
        ],
    )
    .await;
    let path = fake_notify_send(&w, "echo no daemon >&2; exit 1");
    let env = [("PATH", path.as_path())];
    w.run_env(&["watch", GH, "--once"], &env).await.ok();
    let o = w
        .run_env(&["watch", GH, "--once", "--json"], &env)
        .await
        .ok();
    assert_eq!(
        names(o.data().as_array().unwrap()),
        ["ci_changed", "ci_failed"]
    );
    assert_eq!(
        o.json()["warnings"][0]["code"],
        "notification_failed",
        "{}",
        o.out
    );
}
