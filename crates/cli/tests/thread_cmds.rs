//! `thread *` and `comment publish|relocate` end to end against mock GitHub and GitLab hosts (`PERUSAL_API_BASE`) with the
//! code in a bare repository on disk (`PERUSAL_GIT_BASE=file://...`). No real network.
mod common;
use common::cli;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use wiremock::matchers::{body_string_contains, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const GH: &str = "https://github.com/o/r/pull/5";
const GL: &str = "https://gitlab.com/g/p/-/merge_requests/7";
const GLB: &str = "/projects/g%2Fp/merge_requests/7";

struct Out {
    code: i32,
    out: String,
    err: String,
}
impl Out {
    fn json(&self) -> Value {
        serde_json::from_str(&self.out)
            .unwrap_or_else(|e| panic!("not JSON ({e}): {}\nstderr: {}", self.out, self.err))
    }
    fn data(&self) -> Value {
        self.json()["data"].clone()
    }
    fn ok(self) -> Out {
        assert_eq!(self.code, 0, "stdout: {}\nstderr: {}", self.out, self.err);
        self
    }
    fn fails(self, code: i32, text: &str) -> Out {
        assert_eq!(
            self.code, code,
            "stdout: {}\nstderr: {}",
            self.out, self.err
        );
        let all = format!("{}{}", self.out, self.err);
        assert!(all.contains(text), "no '{text}' in {all}");
        self
    }
}

struct World {
    h: tempfile::TempDir,
    git_base: PathBuf,
    head: String,
    server: MockServer,
}

fn git(dir: &Path, args: &[&str]) -> String {
    let o = std::process::Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(
        o.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}

fn lines(changed: &str) -> String {
    (1..=30)
        .map(|i| {
            if i == 10 {
                format!("{changed}\n")
            } else {
                format!("line {i}\n")
            }
        })
        .collect()
}

async fn get(server: &MockServer, p: &str, body: Value) {
    Mock::given(method("GET"))
        .and(path(p))
        .respond_with(ResponseTemplate::new(200).set_body_json(body))
        .mount(server)
        .await;
}

async fn accept(server: &MockServer, verb: &str, p: &str) {
    Mock::given(method(verb))
        .and(path(p))
        .respond_with(ResponseTemplate::new(201).set_body_json(json!({"id": 1})))
        .mount(server)
        .await;
}

impl World {
    /// A repository whose `feat` branch changes line 10 of `a.txt`, published as the request's head.
    fn repo(project: &str, mr_ref: &str) -> (tempfile::TempDir, PathBuf, String) {
        let h = tempfile::tempdir().unwrap();
        let git_base = h.path().join("gitbase");
        let origin = git_base.join(format!("{project}.git"));
        std::fs::create_dir_all(&origin).unwrap();
        git(&origin, &["init", "-q", "--bare", "-b", "main"]);
        git(&origin, &["config", "uploadpack.allowFilter", "true"]);
        let work = h.path().join("work");
        std::fs::create_dir_all(&work).unwrap();
        git(&work, &["init", "-q", "-b", "main"]);
        git(
            &work,
            &["remote", "add", "origin", &origin.display().to_string()],
        );
        std::fs::write(work.join("a.txt"), lines("line 10")).unwrap();
        git(&work, &["add", "-A"]);
        git(&work, &["commit", "-q", "-m", "base"]);
        git(&work, &["push", "-q", "origin", "main"]);
        git(&work, &["checkout", "-q", "-b", "feat"]);
        std::fs::write(work.join("a.txt"), lines("changed 10")).unwrap();
        git(&work, &["commit", "-qam", "feature"]);
        git(&work, &["push", "-q", "origin", &format!("feat:{mr_ref}")]);
        let head = git(&work, &["rev-parse", "HEAD"]);
        (h, git_base, head)
    }

    async fn github() -> World {
        let (h, git_base, head) = Self::repo("o/r", "refs/pull/5/head");
        let server = MockServer::start().await;
        let s = &server;
        get(s, "/repos/o/r/pulls/5", json!({"title": "T", "state": "open", "merged": false, "user": {"login": "bob"},
            "head": {"sha": head, "ref": "feat"}, "base": {"ref": "main"}, "html_url": GH, "body": ""})).await;
        get(
            s,
            &format!("/repos/o/r/commits/{head}/check-runs"),
            json!({"check_runs": []}),
        )
        .await;
        get(s, "/repos/o/r/pulls/5/comments", json!([
            {"id": 1, "path": "a.txt", "line": 10, "side": "RIGHT", "user": {"login": "bob"}, "body": "why changed?"},
            {"id": 2, "in_reply_to_id": 1, "path": "a.txt", "line": 10, "side": "RIGHT", "user": {"login": "me"}, "body": "because"},
            {"id": 3, "path": "a.txt", "line": null, "side": "RIGHT", "user": {"login": "me"}, "body": "outdated note"}
        ])).await;
        get(
            s,
            "/repos/o/r/issues/5/comments",
            json!([{"id": 9, "user": {"login": "bob"}, "body": "overall ok"}]),
        )
        .await;
        get(s, "/user", json!({"login": "me"})).await;
        Mock::given(method("POST"))
            .and(path("/graphql"))
            .and(body_string_contains("reviewThreads"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"data": {"repository": {"pullRequest": {"reviewThreads": {
                "pageInfo": {"hasNextPage": false},
                "nodes": [
                    {"id": "PRRT_1", "isResolved": false, "comments": {"nodes": [{"databaseId": 1}]}},
                    {"id": "PRRT_3", "isResolved": true, "comments": {"nodes": [{"databaseId": 3}]}}
                ]}}}}})))
            .mount(s)
            .await;
        Mock::given(method("POST"))
            .and(path("/graphql"))
            .and(body_string_contains("mutation"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"data": {}})))
            .mount(s)
            .await;
        World {
            h,
            git_base,
            head,
            server,
        }
    }

    async fn gitlab() -> World {
        let (h, git_base, head) = Self::repo("g/p", "refs/merge-requests/7/head");
        let server = MockServer::start().await;
        let s = &server;
        get(
            s,
            GLB,
            json!({"title": "T", "state": "opened", "author": {"username": "bob"}, "sha": head,
            "source_branch": "feat", "target_branch": "main", "web_url": GL,
            "diff_refs": {"base_sha": "BASE", "start_sha": "START", "head_sha": head}}),
        )
        .await;
        let note = |id: u64, who: &str, body: &str| json!({"id": id, "author": {"username": who}, "body": body, "resolvable": true, "resolved": false});
        let mut first = note(11, "bob", "why removed?");
        first["position"] =
            json!({"new_path": "a.txt", "old_path": "a.txt", "new_line": null, "old_line": 10});
        get(s, &format!("{GLB}/discussions"), json!([
            {"id": "d1", "notes": [first, note(12, "me", "see above")]},
            {"id": "d2", "notes": [{"id": 13, "author": {"username": "bob"}, "body": "overall", "resolvable": false}]}
        ])).await;
        get(s, "/user", json!({"username": "me"})).await;
        World {
            h,
            git_base,
            head,
            server,
        }
    }

    async fn run(&self, args: &[&str]) -> Out {
        let home = self.h.path().to_path_buf();
        let git_base = format!("file://{}", self.git_base.display());
        let api = self.server.uri();
        let args: Vec<String> = args.iter().map(|s| s.to_string()).collect();
        tokio::task::spawn_blocking(move || {
            let mut c = cli(&home);
            c.env("PERUSAL_API_BASE", api)
                .env("PERUSAL_GIT_BASE", git_base)
                .env("PERUSAL_NO_KEYRING", "1")
                .env("PERUSAL_TOKEN", "t");
            let o = c.args(args).output().unwrap();
            Out {
                code: o.status.code().unwrap_or(-1),
                out: String::from_utf8_lossy(&o.stdout).into(),
                err: String::from_utf8_lossy(&o.stderr).into(),
            }
        })
        .await
        .unwrap()
    }

    /// Requests that change something on the host: `(method, path, body)`.
    async fn writes(&self) -> Vec<(String, String, Value)> {
        self.server
            .received_requests()
            .await
            .unwrap()
            .iter()
            .filter(|r| r.method.as_str() != "GET")
            .filter(|r| !String::from_utf8_lossy(&r.body).contains("reviewThreads(first"))
            .map(|r| {
                (
                    r.method.to_string(),
                    r.url.path().to_string(),
                    serde_json::from_slice(&r.body).unwrap_or(Value::Null),
                )
            })
            .collect()
    }
}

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
