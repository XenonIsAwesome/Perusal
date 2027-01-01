//! `submit` on a pull or merge request against mock hosts: the preflight, the confirmation gate, GitHub's one review call,
//! GitLab's draft notes and bulk publish (and their rollback), and what happens to the drafts when only part was posted.
mod common;
use common::assert_snapshot;
use common::remote::*;
use serde_json::{json, Value};
use wiremock::matchers::{method, path, path_regex};
use wiremock::{Mock, ResponseTemplate};

const REVIEWS: &str = "/repos/o/r/pulls/5/reviews";

async fn respond(w: &World, verb: &str, p: &str, status: u16, body: Value) {
    Mock::given(method(verb))
        .and(path(p))
        .respond_with(ResponseTemplate::new(status).set_body_json(body))
        .with_priority(1)
        .mount(&w.server)
        .await;
}

/// Opens the request and adds one inline draft, one outside the diff, one general.
async fn prepared(w: &World, url: &str) {
    w.run(&["review", "open", url]).await.ok();
    for args in [
        &[
            "comment", "add", "--path", "a.txt", "--line", "10", "Inline.",
        ][..],
        &[
            "comment",
            "add",
            "--path",
            "a.txt",
            "--line",
            "25",
            "Far away.",
        ],
        &["comment", "add", "General note."],
    ] {
        w.run(args).await.ok();
    }
}

async fn drafts(w: &World) -> usize {
    let d = w.run(&["comment", "list", "--json"]).await.ok().data();
    d.as_array().unwrap().len()
}

async fn state(w: &World) -> Value {
    w.run(&["review", "show", "--json"]).await.ok().data()["state"].clone()
}

fn paths(writes: &[(String, String, Value)]) -> Vec<String> {
    writes
        .iter()
        .map(|(m, p, _)| format!("{m} {}", p.trim_start_matches(GLB)))
        .collect()
}

fn error_code(o: &Out) -> String {
    o.json()["error"]["code"].as_str().unwrap().to_string()
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_posts_without_yes_and_dry_run_counts_the_drafts() {
    let w = World::github().await;
    prepared(&w, GH).await;
    let o = w
        .run(&["submit", "--summary", "Ok.", "--json"])
        .await
        .fails(7, "--yes");
    assert_eq!(error_code(&o), "needs_confirmation");
    assert!(
        o.out.contains("this posts to github.com/o/r #5 as me"),
        "{}",
        o.out
    );

    let v = w
        .run(&["submit", "--summary", "Ok.", "--dry-run", "--json"])
        .await
        .ok()
        .json();
    let mut d = v["data"].clone();
    assert_eq!(
        (d["as"].clone(), d["to"].clone(), d["target"].clone()),
        (json!("me"), json!(GH), json!("github.com/o/r #5"))
    );
    assert_eq!(d["preflight"]["head_current"]["status"], "ok");
    d.as_object_mut().unwrap().remove("summary");
    assert_snapshot("submit_remote_dry_run", &d);
    let codes: Vec<&str> = v["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|w| w["code"].as_str().unwrap())
        .collect();
    assert_eq!(codes, ["outside_diff", "progress"]);
    let human = w.run(&["submit", "--dry-run"]).await.ok().out;
    assert!(
        human.contains("1 inline · 0 on files · 1 general · 1 folded")
            && human.contains("Nothing was posted"),
        "{human}"
    );
    assert!(w.writes().await.is_empty(), "{:?}", w.writes().await);
    assert_eq!((drafts(&w).await, state(&w).await), (3, json!("open")));
}

#[tokio::test(flavor = "multi_thread")]
async fn github_posts_one_review_call_with_folded_comments_in_the_summary() {
    let w = World::github().await;
    w.run(&["review", "open", GH]).await.ok();
    for args in [
        &[
            "comment", "add", "--path", "a.txt", "--line", "10", "Inline.",
        ][..],
        &[
            "comment",
            "add",
            "--path",
            "a.txt",
            "--line",
            "25",
            "Far away.",
        ],
    ] {
        w.run(args).await.ok();
    }
    accept(&w.server, "POST", REVIEWS).await;
    let d = w
        .run(&[
            "submit",
            "--verdict",
            "request-changes",
            "--summary",
            "Fix.",
            "--yes",
            "--json",
        ])
        .await
        .ok()
        .data();
    assert_eq!(
        (d["submitted"].clone(), d["drafts_deleted"].clone()),
        (json!(true), json!(2))
    );
    let got = w.writes().await;
    assert_eq!(paths(&got), [format!("POST {REVIEWS}")]);
    let body = &got[0].2;
    assert_eq!(body["event"], "REQUEST_CHANGES");
    assert_eq!(body["commit_id"], w.head.as_str());
    assert_eq!(body["body"], "Fix.\n\n**a.txt:25**: Far away.");
    assert_eq!(body["comments"].as_array().unwrap().len(), 1);
    assert_eq!(body["comments"][0]["line"], 10);
    assert_eq!((drafts(&w).await, state(&w).await), (0, json!("submitted")));
    // new work reopens it
    w.run(&["comment", "add", "More."]).await.ok();
    assert_eq!(state(&w).await, "open");
}

#[tokio::test(flavor = "multi_thread")]
async fn github_general_comments_follow_the_review_and_keep_drafts_keeps_them() {
    let w = World::github().await;
    prepared(&w, GH).await;
    accept(&w.server, "POST", REVIEWS).await;
    accept(&w.server, "POST", "/repos/o/r/issues/5/comments").await;
    w.run(&["submit", "--verdict", "approve", "--keep-drafts", "--yes"])
        .await
        .ok();
    assert_eq!(
        paths(&w.writes().await),
        [
            format!("POST {REVIEWS}"),
            "POST /repos/o/r/issues/5/comments".to_string()
        ]
    );
    assert_eq!((drafts(&w).await, state(&w).await), (3, json!("submitted")));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_refused_review_keeps_every_draft() {
    let w = World::github().await;
    prepared(&w, GH).await;
    respond(
        &w,
        "POST",
        REVIEWS,
        422,
        json!({"message": "Unprocessable Entity"}),
    )
    .await;
    let o = w
        .run(&["submit", "--summary", "s", "--yes", "--json"])
        .await
        .fails(6, "host_refused");
    assert_eq!(error_code(&o), "host_refused");
    assert_eq!((drafts(&w).await, state(&w).await), (3, json!("open")));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_general_comment_failing_after_the_review_says_not_to_resubmit() {
    let w = World::github().await;
    prepared(&w, GH).await;
    accept(&w.server, "POST", REVIEWS).await;
    respond(&w, "POST", "/repos/o/r/issues/5/comments", 500, json!({})).await;
    w.run(&["submit", "--summary", "s", "--yes"])
        .await
        .fails(6, "Do not submit again");
    // the posted ones are gone, the unposted general one is still a draft
    assert_eq!(drafts(&w).await, 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn own_pull_requests_take_comments_only() {
    let w = World::github().await;
    prepared(&w, GH).await;
    respond(
        &w,
        "GET",
        "/repos/o/r/pulls/5",
        200,
        json!({"title": "T", "state": "open", "user": {"login": "me"},
        "head": {"sha": w.head, "ref": "feat"}, "base": {"ref": "main"}, "html_url": GH}),
    )
    .await;
    for verdict in ["approve", "request-changes"] {
        for mode in ["--yes", "--dry-run"] {
            let o = w
                .run(&[
                    "submit",
                    "--verdict",
                    verdict,
                    "--summary",
                    "s",
                    mode,
                    "--json",
                ])
                .await
                .fails(6, "--verdict comment");
            assert_eq!(error_code(&o), "host_refused");
        }
    }
    assert!(w.writes().await.is_empty());
    accept(&w.server, "POST", REVIEWS).await;
    accept(&w.server, "POST", "/repos/o/r/issues/5/comments").await;
    w.run(&["submit", "--summary", "s", "--yes"]).await.ok();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_moved_head_stops_the_preflight() {
    let w = World::github().await;
    prepared(&w, GH).await;
    respond(&w, "GET", "/repos/o/r/pulls/5", 200, json!({"title": "T", "state": "open", "user": {"login": "bob"},
        "head": {"sha": "0123456789012345678901234567890123456789", "ref": "feat"}, "base": {"ref": "main"}, "html_url": GH})).await;
    for mode in ["--yes", "--dry-run"] {
        let o = w
            .run(&["submit", "--summary", "s", mode, "--json"])
            .await
            .fails(6, "review update");
        assert_eq!(error_code(&o), "head_moved");
    }
    assert!(w.writes().await.is_empty());
    assert_eq!(drafts(&w).await, 3);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_token_that_cannot_write_is_exit_4() {
    let w = World::github().await;
    prepared(&w, GH).await;
    Mock::given(method("GET"))
        .and(path("/user"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("x-oauth-scopes", "read:org")
                .set_body_json(json!({"login": "me"})),
        )
        .with_priority(1)
        .mount(&w.server)
        .await;
    w.run(&["submit", "--summary", "s", "--yes"])
        .await
        .fails(4, "scope");
    assert!(w.writes().await.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn an_empty_scopes_header_is_not_a_missing_scope() {
    // GitHub App user tokens get `X-OAuth-Scopes:` with no value
    let w = World::github().await;
    prepared(&w, GH).await;
    Mock::given(method("GET"))
        .and(path("/user"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("x-oauth-scopes", "")
                .set_body_json(json!({"login": "me"})),
        )
        .with_priority(1)
        .mount(&w.server)
        .await;
    let d = w
        .run(&["submit", "--summary", "s", "--dry-run", "--json"])
        .await
        .ok()
        .data();
    assert_eq!(
        d["preflight"]["token"]["detail"],
        "the host does not report its scopes"
    );
}

/// Draft notes answer with an id; `publish` and `approve` answer with the given status.
async fn gitlab_endpoints(w: &World, publish: u16, approve: u16) {
    respond(
        w,
        "POST",
        &format!("{GLB}/draft_notes"),
        201,
        json!({"id": 9}),
    )
    .await;
    Mock::given(method("DELETE"))
        .and(path_regex("/draft_notes/9$"))
        .respond_with(ResponseTemplate::new(204))
        .mount(&w.server)
        .await;
    respond(
        w,
        "POST",
        &format!("{GLB}/draft_notes/bulk_publish"),
        publish,
        json!({}),
    )
    .await;
    // nothing was held back by the publish
    respond(w, "GET", &format!("{GLB}/draft_notes"), 200, json!([])).await;
    respond(
        w,
        "POST",
        &format!("{GLB}/approve"),
        approve,
        json!({"message": "401 Unauthorized"}),
    )
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn gitlab_publishes_draft_notes_then_approves() {
    let w = World::gitlab().await;
    prepared(&w, GL).await;
    gitlab_endpoints(&w, 204, 201).await;
    w.run(&[
        "submit",
        "--verdict",
        "approve",
        "--summary",
        "LGTM",
        "--yes",
    ])
    .await
    .ok();
    let got = w.writes().await;
    assert_eq!(
        paths(&got),
        [
            "POST /draft_notes",
            "POST /draft_notes",
            "POST /draft_notes",
            "POST /draft_notes/bulk_publish",
            "POST /approve"
        ]
    );
    assert_eq!(got[1].2["note"], "LGTM\n\n**a.txt:25**: Far away.");
    assert_eq!((drafts(&w).await, state(&w).await), (0, json!("submitted")));
}

#[tokio::test(flavor = "multi_thread")]
async fn gitlab_publish_failure_removes_the_draft_notes() {
    let w = World::gitlab().await;
    prepared(&w, GL).await;
    gitlab_endpoints(&w, 500, 201).await;
    w.run(&["submit", "--summary", "s", "--yes"])
        .await
        .fails(6, "500");
    let got = paths(&w.writes().await);
    assert_eq!(
        got.iter().filter(|p| p.starts_with("DELETE")).count(),
        3,
        "{got:?}"
    );
    assert_eq!((drafts(&w).await, state(&w).await), (3, json!("open")));
}

#[tokio::test(flavor = "multi_thread")]
async fn gitlab_approval_refused_after_publishing_clears_the_drafts() {
    for (status, keep, left) in [(401, false, 0), (429, false, 0), (401, true, 3)] {
        let w = World::gitlab().await;
        prepared(&w, GL).await;
        gitlab_endpoints(&w, 204, status).await;
        let mut args = vec!["submit", "--verdict", "approve", "--yes", "--json"];
        if keep {
            args.push("--keep-drafts");
        }
        let o = w.run(&args).await.fails(6, "Do not submit again");
        assert_eq!(error_code(&o), "approval_refused");
        assert!(o.out.contains("comments were posted"), "{}", o.out);
        assert_eq!(
            (drafts(&w).await, state(&w).await),
            (left, json!("submitted"))
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_bare_gitlab_approval_posts_nothing_else() {
    let w = World::gitlab().await;
    w.run(&["review", "open", GL]).await.ok();
    gitlab_endpoints(&w, 204, 401).await;
    let o = w
        .run(&["submit", "--verdict", "approve", "--yes", "--json"])
        .await
        .fails(6, "nothing was posted");
    assert_eq!(error_code(&o), "host_refused");
    assert_eq!(paths(&w.writes().await), ["POST /approve"]);
    assert_eq!(state(&w).await, "open");
}

#[tokio::test(flavor = "multi_thread")]
async fn gitlab_has_no_request_changes_and_out_is_local_only() {
    let w = World::gitlab().await;
    prepared(&w, GL).await;
    for args in [
        &[
            "submit",
            "--verdict",
            "request-changes",
            "--summary",
            "s",
            "--yes",
        ][..],
        &["submit", "--out", "x.md", "--yes"],
    ] {
        w.run(args).await.fails(2, "");
    }
    assert!(w.writes().await.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn gitlab_deletes_only_the_drafts_it_published() {
    let w = World::gitlab().await;
    prepared(&w, GL).await;
    // draft notes 1 (inline), 2 (summary with the folded comment), 3 (general): GitLab keeps the general one
    let next = std::sync::atomic::AtomicU64::new(1);
    Mock::given(method("POST"))
        .and(path(format!("{GLB}/draft_notes")))
        .respond_with(move |_: &wiremock::Request| {
            let id = next.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            ResponseTemplate::new(201).set_body_json(json!({ "id": id }))
        })
        .with_priority(1)
        .mount(&w.server)
        .await;
    respond(
        &w,
        "POST",
        &format!("{GLB}/draft_notes/bulk_publish"),
        204,
        json!({}),
    )
    .await;
    respond(
        &w,
        "GET",
        &format!("{GLB}/draft_notes"),
        200,
        json!([{"id": 3}]),
    )
    .await;
    accept(&w.server, "DELETE", &format!("{GLB}/draft_notes/3")).await;
    let o = w
        .run(&["submit", "--summary", "s", "--yes"])
        .await
        .fails(6, "Part of the review is posted");
    assert!(
        o.err.contains("The 2 posted drafts have been deleted")
            && o.err.contains("The summary is posted"),
        "{}",
        o.err
    );
    let left = w.run(&["comment", "list", "--json"]).await.ok().data();
    assert_eq!(left.as_array().unwrap().len(), 1, "{left}");
    assert_eq!(left[0]["body"], "General note.");
    assert_eq!(state(&w).await, "open");
}
