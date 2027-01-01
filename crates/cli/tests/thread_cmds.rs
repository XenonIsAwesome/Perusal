//! `thread *` and `comment publish|relocate` end to end against mock GitHub and GitLab hosts (`PERUSAL_API_BASE`) with the
//! code in a bare repository on disk (`PERUSAL_GIT_BASE=file://...`). No real network.
mod common;
use common::remote::*;
use serde_json::{json, Value};

fn ids(v: &Value) -> Vec<String> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|t| t["id"].as_str().unwrap().to_string())
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn github_list_filters_and_show_includes_the_code() {
    let w = World::github().await;
    w.run(&["review", "open", GH]).await.ok();
    let all = w.run(&["thread", "list", "--json"]).await.ok().data();
    assert_eq!(ids(&all), ["1", "3", "i9"]);
    assert_eq!(all[0]["comments"][1]["id"], "2");
    assert_eq!(all[2]["comments"][0]["id"], "i9");
    for (args, want) in [
        (vec!["--state", "resolved"], vec!["3"]),
        (vec!["--state", "open"], vec!["1", "i9"]),
        (vec!["--unresolved"], vec!["1", "i9"]),
        (vec!["--general"], vec!["i9"]),
        (vec!["--path", "*.txt"], vec!["1", "3"]),
        (vec!["--author", "bob"], vec!["1", "i9"]),
        (vec!["--mine"], vec!["1", "3"]),
    ] {
        let mut a = vec!["thread", "list", "--json"];
        a.extend(args.iter());
        assert_eq!(ids(&w.run(&a).await.ok().data()), want, "{args:?}");
    }
    let human = w.run(&["thread", "list"]).await.ok().out;
    assert!(
        human.contains("a.txt:10") && human.contains("(outdated)"),
        "{human}"
    );

    let t = w.run(&["thread", "show", "1", "--json"]).await.ok().data();
    assert_eq!(
        (t["line"].clone(), t["side"].clone()),
        (json!(10), json!("new"))
    );
    assert_eq!(t["code"][0]["line"], 7);
    assert_eq!(t["code"][3], json!({"line": 10, "text": "changed 10"}));
    assert_eq!(t["code"].as_array().unwrap().len(), 7);
    let shown = w.run(&["thread", "show", "1"]).await.ok().out;
    assert!(
        shown.contains("> 10 | changed 10") && shown.contains("why changed?"),
        "{shown}"
    );
    w.run(&["thread", "show", "99"])
        .await
        .fails(3, "no thread '99'");
    assert!(w.writes().await.is_empty(), "reading posts nothing");
}

#[tokio::test(flavor = "multi_thread")]
async fn gitlab_list_and_show_an_old_side_thread() {
    let w = World::gitlab().await;
    w.run(&["review", "open", GL]).await.ok();
    let all = w.run(&["thread", "list", "--json"]).await.ok().data();
    assert_eq!(ids(&all), ["d1", "d2"]);
    assert_eq!(all[0]["side"], "old");
    assert_eq!(all[1]["general"], true);
    assert_eq!(all[1]["resolvable"], false);
    let t = w.run(&["thread", "show", "d1", "--json"]).await.ok().data();
    assert_eq!(
        t["code"][3],
        json!({"line": 10, "text": "line 10"}),
        "the base side"
    );
}

/// Every posting command, on a request that is open here with one draft.
async fn refuses_without_yes(w: &World, url: &str, thread: &str) {
    w.run(&["review", "open", url]).await.ok();
    w.run(&[
        "comment",
        "add",
        "--path",
        "a.txt",
        "--line",
        "10",
        "draft text",
    ])
    .await
    .ok();
    let posting: [&[&str]; 8] = [
        &["thread", "reply", thread, "hi"],
        &["thread", "resolve", thread],
        &["thread", "unresolve", thread],
        &["thread", "react", thread],
        &["thread", "unreact", thread],
        &["thread", "edit", thread, "new text"],
        &["thread", "delete", thread],
        &["comment", "publish", "1"],
    ];
    for args in posting {
        w.run(args).await.fails(7, "--yes");
        let mut dry = args.to_vec();
        dry.extend(["--dry-run", "--json"]);
        let d = w.run(&dry).await.ok().data();
        assert_eq!(
            (d["dry_run"].clone(), d["as"].clone(), d["to"].clone()),
            (json!(true), json!("me"), json!(url)),
            "{args:?}"
        );
    }
    assert!(
        w.writes().await.is_empty(),
        "nothing was posted: {:?}",
        w.writes().await
    );
    assert_eq!(
        w.run(&["comment", "list", "--json"])
            .await
            .ok()
            .data()
            .as_array()
            .unwrap()
            .len(),
        1
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_posts_without_yes_and_dry_run_says_as_whom() {
    refuses_without_yes(&World::github().await, GH, "1").await;
    refuses_without_yes(&World::gitlab().await, GL, "d1").await;
}

#[test]
fn every_posting_command_is_covered_above_or_still_a_stub() {
    let s = perusal_cli::cmds::commands::schema(&perusal_cli::app::root());
    let posting: Vec<String> = s["commands"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| c["posts_to_host"] == true)
        .inspect(|c| assert_eq!(c["needs_yes_without_tty"], true, "{c}"))
        .map(|c| {
            c["path"]
                .as_array()
                .unwrap()
                .iter()
                .map(|p| p.as_str().unwrap())
                .collect::<Vec<_>>()
                .join(" ")
        })
        .collect();
    for p in &posting {
        let known = [
            "comment publish",
            "thread reply",
            "thread resolve",
            "thread unresolve",
            "thread react",
            "thread unreact",
            "thread edit",
            "thread delete",
            // covered in remote_review.rs and submit_cmds.rs
            "mr request-review",
            "submit",
        ];
        assert!(
            known.contains(&p.as_str()),
            "{p} posts but has no confirmation test"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn github_reply_resolve_and_react() {
    let w = World::github().await;
    accept(&w.server, "POST", "/repos/o/r/pulls/5/comments/1/replies").await;
    accept(&w.server, "POST", "/repos/o/r/issues/5/comments").await;
    accept(&w.server, "POST", "/repos/o/r/pulls/comments/1/reactions").await;
    accept(&w.server, "POST", "/repos/o/r/issues/comments/9/reactions").await;
    get(
        &w.server,
        "/repos/o/r/pulls/comments/2/reactions",
        json!([{"id": 50, "content": "rocket", "user": {"login": "me"}}]),
    )
    .await;
    accept(
        &w.server,
        "DELETE",
        "/repos/o/r/pulls/comments/2/reactions/50",
    )
    .await;
    w.run(&[
        "-r",
        GH,
        "thread",
        "reply",
        "1",
        "done",
        "--resolve",
        "--yes",
    ])
    .await
    .ok();
    let got = w.writes().await;
    assert_eq!(got[0].1, "/repos/o/r/pulls/5/comments/1/replies");
    assert_eq!(got[0].2, json!({"body": "done"}));
    // GitHub resolves by its GraphQL node id, not the thread id
    assert_eq!(got[1].2["variables"]["t"], "PRRT_1");
    assert!(got[1].2["query"]
        .as_str()
        .unwrap()
        .contains("resolveReviewThread"));

    w.run(&["-r", GH, "thread", "unresolve", "3", "--yes"])
        .await
        .ok();
    assert!(w.writes().await[2].2["query"]
        .as_str()
        .unwrap()
        .contains("unresolveReviewThread"));
    // a general comment: a reply is a new conversation comment, and it cannot be resolved
    w.run(&["-r", GH, "thread", "reply", "i9", "thanks", "--yes"])
        .await
        .ok();
    assert_eq!(w.writes().await[3].1, "/repos/o/r/issues/5/comments");
    w.run(&["-r", GH, "thread", "resolve", "1", "i9", "--yes"])
        .await
        .fails(2, "cannot be resolved");
    w.run(&["-r", GH, "thread", "reply", "i9", "x", "--resolve", "--yes"])
        .await
        .fails(2, "cannot be resolved");
    assert_eq!(
        w.writes().await.len(),
        4,
        "nothing posted by the refused commands"
    );

    let d = w
        .run(&["-r", GH, "thread", "react", "1", "--yes", "--json"])
        .await
        .ok()
        .data();
    assert_eq!(d["emoji"], "+1");
    w.run(&[
        "-r", GH, "thread", "react", "i9", "--emoji", "tada", "--yes",
    ])
    .await
    .ok();
    w.run(&[
        "-r",
        GH,
        "thread",
        "unreact",
        "1",
        "--comment",
        "2",
        "--emoji",
        "rocket",
        "--yes",
    ])
    .await
    .ok();
    let got = w.writes().await;
    assert_eq!(
        (got[4].1.as_str(), &got[4].2),
        (
            "/repos/o/r/pulls/comments/1/reactions",
            &json!({"content": "+1"})
        )
    );
    assert_eq!(
        (got[5].1.as_str(), &got[5].2),
        (
            "/repos/o/r/issues/comments/9/reactions",
            &json!({"content": "hooray"})
        )
    );
    assert_eq!(got[6].0, "DELETE");
}

#[tokio::test(flavor = "multi_thread")]
async fn gitlab_reply_resolve_and_react() {
    let w = World::gitlab().await;
    accept(&w.server, "POST", &format!("{GLB}/discussions/d1/notes")).await;
    accept(&w.server, "PUT", &format!("{GLB}/discussions/d1")).await;
    accept(&w.server, "POST", &format!("{GLB}/notes/11/award_emoji")).await;
    w.run(&[
        "-r",
        GL,
        "thread",
        "reply",
        "d1",
        "done",
        "--resolve",
        "--yes",
    ])
    .await
    .ok();
    w.run(&["-r", GL, "thread", "resolve", "d2", "--yes"])
        .await
        .fails(2, "cannot be resolved");
    w.run(&["-r", GL, "thread", "react", "d1", "--emoji", "+1", "--yes"])
        .await
        .ok();
    let got = w.writes().await;
    assert_eq!(got.len(), 3);
    assert_eq!(got[0].2, json!({"body": "done"}));
    assert_eq!(got[1].2, json!({"resolved": true}));
    assert_eq!(got[2].2, json!({"name": "thumbsup"}));
}

#[tokio::test(flavor = "multi_thread")]
async fn edit_and_delete_only_your_own_comments() {
    let gh = World::github().await;
    accept(&gh.server, "PATCH", "/repos/o/r/pulls/comments/2").await;
    accept(&gh.server, "DELETE", "/repos/o/r/pulls/comments/2").await;
    for args in [
        vec!["thread", "edit", "1", "x", "--comment", "1"],
        vec!["thread", "delete", "1", "--comment", "1"],
        vec!["thread", "delete", "i9"],
    ] {
        let mut a = vec!["-r", GH, "--yes"];
        a.extend(args);
        gh.run(&a).await.fails(2, "your own comments");
    }
    assert!(gh.writes().await.is_empty());
    // without --comment: your last comment in the thread
    gh.run(&["-r", GH, "thread", "edit", "1", "better", "--yes"])
        .await
        .ok();
    gh.run(&["-r", GH, "thread", "delete", "1", "--yes"])
        .await
        .ok();
    let got = gh.writes().await;
    assert_eq!(
        (got[0].0.as_str(), &got[0].2),
        ("PATCH", &json!({"body": "better"}))
    );
    assert_eq!(got[1].0, "DELETE");

    let gl = World::gitlab().await;
    accept(&gl.server, "PUT", &format!("{GLB}/notes/12")).await;
    accept(&gl.server, "DELETE", &format!("{GLB}/notes/12")).await;
    gl.run(&[
        "-r",
        GL,
        "thread",
        "delete",
        "d1",
        "--comment",
        "11",
        "--yes",
    ])
    .await
    .fails(2, "written by bob");
    gl.run(&["-r", GL, "thread", "edit", "d1", "better", "--yes"])
        .await
        .ok();
    gl.run(&["-r", GL, "thread", "delete", "d1", "--yes"])
        .await
        .ok();
    assert_eq!(gl.writes().await.len(), 2);
}

async fn add(w: &World, line: &str, body: &str) {
    w.run(&["comment", "add", "--path", "a.txt", "--line", line, body])
        .await
        .ok();
}
async fn drafts(w: &World) -> Value {
    w.run(&["comment", "list", "--json"]).await.ok().data()
}

#[tokio::test(flavor = "multi_thread")]
async fn publish_posts_single_comments_and_deletes_accepted_drafts_only() {
    let w = World::github().await;
    w.run(&["review", "open", GH]).await.ok();
    add(&w, "10", "one").await;
    w.run(&["comment", "add", "general one"]).await.ok();
    add(&w, "25", "outside").await;
    w.run(&["comment", "publish", "1", "3", "--yes"])
        .await
        .fails(2, "not part of the diff");
    assert!(w.writes().await.is_empty(), "all drafts are checked first");

    // the host refuses the first: it stays
    w.run(&["comment", "publish", "1", "--yes"])
        .await
        .fails(3, "kept");
    assert_eq!(drafts(&w).await.as_array().unwrap().len(), 3);

    accept(&w.server, "POST", "/repos/o/r/pulls/5/comments").await;
    accept(&w.server, "POST", "/repos/o/r/issues/5/comments").await;
    let d = w
        .run(&["comment", "publish", "1", "2", "--yes", "--json"])
        .await
        .ok()
        .data();
    assert_eq!(
        (d["posted"].clone(), d["as"].clone()),
        (json!([1, 2]), json!("me"))
    );
    let got = w.writes().await;
    let inline = &got[got.len() - 2].2;
    assert_eq!(
        inline,
        &json!({"commit_id": w.head, "path": "a.txt", "line": 10, "side": "RIGHT", "body": "one"})
    );
    assert_eq!(got.last().unwrap().2, json!({"body": "general one"}));
    assert_eq!(drafts(&w).await.as_array().unwrap().len(), 1);
}

/// The dry run says where each comment would land: the side the real publish sends it to, or none for a general comment.
#[tokio::test(flavor = "multi_thread")]
async fn publish_preview_shows_the_side_each_comment_is_posted_on() {
    let w = World::github().await;
    w.run(&["review", "open", GH]).await.ok();
    add(&w, "10", "new side").await;
    w.run(&[
        "comment", "add", "--path", "a.txt", "--lines", "9-10", "--old", "old side",
    ])
    .await
    .ok();
    w.run(&["comment", "add", "general one"]).await.ok();
    w.run(&["comment", "add", "--path", "a.txt", "whole file"])
        .await
        .ok();
    let args = ["comment", "publish", "1", "2", "3", "4", "--dry-run"];
    let mut json_args = args.to_vec();
    json_args.push("--json");
    let d = w.run(&json_args).await.ok().data();
    let sides: Vec<Value> = d["comments"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["side"].clone())
        .collect();
    assert_eq!(
        sides,
        [json!("new"), json!("old"), Value::Null, Value::Null]
    );

    let text = w.run(&args).await.ok().out;
    for line in [
        "#1  a.txt:10 (new side)\n",
        "#2  a.txt:9-10 (old side)\n",
        "#3  general\n",
        "#4  a.txt (whole file)\n",
    ] {
        assert!(text.contains(line), "{line:?} not in {text}");
    }

    // the real publish puts them where the preview said
    accept(&w.server, "POST", "/repos/o/r/pulls/5/comments").await;
    accept(&w.server, "POST", "/repos/o/r/issues/5/comments").await;
    w.run(&["comment", "publish", "1", "2", "3", "4", "--yes"])
        .await
        .ok();
    let got = w.writes().await;
    assert_eq!(got[0].2["side"], "RIGHT");
    assert_eq!(
        (got[1].2["side"].clone(), got[1].2["start_side"].clone()),
        (json!("LEFT"), json!("LEFT"))
    );
    assert_eq!(got[2].2, json!({"body": "general one"}));
    assert_eq!(
        got[3].2,
        json!({"commit_id": w.head, "path": "a.txt", "subject_type": "file", "body": "whole file"})
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn gitlab_publish_opens_a_discussion_without_touching_draft_notes() {
    let w = World::gitlab().await;
    accept(&w.server, "POST", &format!("{GLB}/discussions")).await;
    w.run(&["review", "open", GL]).await.ok();
    add(&w, "10", "one").await;
    w.run(&["comment", "publish", "1", "--yes"]).await.ok();
    let got = w.writes().await;
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].1, format!("{GLB}/discussions"));
    assert_eq!(got[0].2["body"], "one");
    assert_eq!(got[0].2["position"]["new_line"], 10);
    assert_eq!(got[0].2["position"]["head_sha"], w.head.as_str());
    assert_eq!(drafts(&w).await, json!([]));
}

#[tokio::test(flavor = "multi_thread")]
async fn relocate_moves_a_draft_to_a_line_of_the_diff() {
    let w = World::github().await;
    w.run(&["review", "open", GH]).await.ok();
    add(&w, "25", "outside").await;
    w.run(&["comment", "relocate", "1", "--lines", "20-21"])
        .await
        .fails(2, "not part of the diff");
    w.run(&[
        "comment", "relocate", "1", "--line", "9", "--path", "nope.txt",
    ])
    .await
    .fails(2, "not part of the diff");
    w.run(&["comment", "relocate", "1", "--line", "9", "--dry-run"])
        .await
        .ok();
    assert_eq!(drafts(&w).await[0]["start_line"], 25);
    w.run(&["comment", "relocate", "1", "--lines", "9-11"])
        .await
        .ok();
    let d = drafts(&w).await;
    assert_eq!(
        (
            d[0]["start_line"].clone(),
            d[0]["end_line"].clone(),
            d[0]["stale"].clone()
        ),
        (json!(9), json!(11), json!(false))
    );
    w.run(&["comment", "relocate", "1", "--line", "10", "--old"])
        .await
        .ok();
    assert_eq!(drafts(&w).await[0]["side"], "old");
    assert!(w.writes().await.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_thread_on_a_whole_file_is_not_outdated() {
    let w = World::gitlab().await;
    wiremock::Mock::given(wiremock::matchers::method("GET"))
        .and(wiremock::matchers::path(format!("{GLB}/discussions")))
        .respond_with(wiremock::ResponseTemplate::new(200).set_body_json(json!([
            {"id": "f1", "notes": [{"id": 1, "author": {"username": "bob"}, "body": "about this file",
                "position": {"position_type": "file", "old_path": "a.txt", "new_path": "a.txt"}}]}
        ])))
        .with_priority(1)
        .mount(&w.server)
        .await;
    w.run(&["review", "open", GL]).await.ok();
    let human = w.run(&["thread", "list"]).await.ok().out;
    assert!(
        human.contains("a.txt") && !human.contains("outdated"),
        "{human}"
    );
    let t = w.run(&["thread", "show", "f1", "--json"]).await.ok().data();
    assert_eq!(
        (t["file_level"].clone(), t["line"].clone()),
        (json!(true), json!(null))
    );
}
