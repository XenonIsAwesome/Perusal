//! End to end: a pull request reviewed only through the command line, against mock hosts. The API is a wiremock server
//! (`PERUSAL_API_BASE`); the code comes from a bare repository on disk (`PERUSAL_GIT_BASE=file://...`) that has `refs/pull/5/head`
//! like GitHub does. No real network.
mod common;
use common::cli;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use wiremock::matchers::{body_partial_json, method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

const URL: &str = "https://github.com/o/r/pull/5";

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
}

struct World {
    h: tempfile::TempDir,
    git_base: PathBuf,
    work: PathBuf,
    server: MockServer,
    api: String,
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

fn write(dir: &Path, p: &str, text: &str) {
    let f = dir.join(p);
    std::fs::create_dir_all(f.parent().unwrap()).unwrap();
    std::fs::write(f, text).unwrap();
}

impl World {
    async fn new() -> World {
        let h = tempfile::tempdir().unwrap();
        let git_base = h.path().join("gitbase");
        let origin = git_base.join("o/r.git");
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
        write(&work, "a.txt", "a1\na2\n");
        write(&work, "b.txt", "b1\nb2\nb3\n");
        write(&work, "docs/c.md", "c\n");
        git(&work, &["add", "-A"]);
        git(&work, &["commit", "-q", "-m", "base"]);
        git(&work, &["push", "-q", "origin", "main"]);
        git(&work, &["checkout", "-q", "-b", "feat"]);
        write(&work, "a.txt", "a1\na2\na3\n");
        write(&work, "b.txt", "b1\nb2\nb3\nb4\nb5\n");
        write(&work, "new.txt", "n\n");
        git(&work, &["add", "-A"]);
        git(&work, &["commit", "-q", "-m", "feature"]);
        git(&work, &["push", "-q", "origin", "feat:refs/pull/5/head"]);
        let server = MockServer::start().await;
        let api = server.uri();
        World {
            h,
            git_base,
            work,
            server,
            api,
        }
    }

    fn head(&self) -> String {
        git(&self.work, &["rev-parse", "HEAD"])
    }

    /// Publishes the work tree's HEAD as the pull request's head (a force push when it is not a descendant).
    fn publish(&self) {
        git(
            &self.work,
            &["push", "-q", "-f", "origin", "HEAD:refs/pull/5/head"],
        );
    }

    /// Commits `files` on the feature branch and publishes it.
    fn commit(&self, msg: &str, files: &[(&str, &str)]) -> String {
        for (p, t) in files {
            write(&self.work, p, t);
        }
        git(&self.work, &["add", "-A"]);
        git(&self.work, &["commit", "-q", "-m", msg]);
        self.publish();
        self.head()
    }

    /// What the host answers for the pull request now.
    async fn host(&self, head: &str, state: &str, merged: bool) {
        self.server.reset().await;
        Mock::given(method("GET"))
            .and(path("/repos/o/r/pulls/5"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "title": "Add x", "state": state, "merged": merged, "user": {"login": "bob"},
                "head": {"sha": head, "ref": "feat"}, "base": {"ref": "main"}, "html_url": URL, "body": "The description.\nSecond line.",
                "assignees": [], "requested_reviewers": [{"login": "alice"}], "draft": true, "labels": [{"name": "needs-review"}]
            })))
            .mount(&self.server)
            .await;
        Mock::given(method("GET"))
            .and(path(format!("/repos/o/r/commits/{head}/check-runs")))
            .respond_with(ResponseTemplate::new(200).set_body_json(
                json!({"check_runs": [{"status": "completed", "conclusion": "success"}]}),
            ))
            .mount(&self.server)
            .await;
        Mock::given(method("GET"))
            .and(path("/repos/o/r/pulls/5/comments"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!([])))
            .mount(&self.server)
            .await;
        Mock::given(method("GET"))
            .and(path("/user"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"login": "me"})))
            .mount(&self.server)
            .await;
    }

    async fn run_with(&self, api: &str, token: bool, args: &[&str]) -> Out {
        let (home, git_base) = (
            self.h.path().to_path_buf(),
            format!("file://{}", self.git_base.display()),
        );
        let (api, args): (String, Vec<String>) =
            (api.into(), args.iter().map(|s| s.to_string()).collect());
        let path_env = std::env::var("PATH").unwrap_or_default();
        let bin = self.h.path().join("bin");
        tokio::task::spawn_blocking(move || {
            let mut c = cli(&home);
            c.env("PERUSAL_API_BASE", api)
                .env("PERUSAL_GIT_BASE", git_base)
                .env("PATH", format!("{}:{path_env}", bin.display()));
            if token {
                c.env("PERUSAL_TOKEN", "t");
            }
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
    async fn run(&self, args: &[&str]) -> Out {
        self.run_with(&self.api.clone(), true, args).await
    }
    async fn json(&self, args: &[&str]) -> Value {
        let mut a = args.to_vec();
        a.push("--json");
        self.run(&a).await.ok().data()
    }
    async fn requests(&self) -> Vec<String> {
        self.server
            .received_requests()
            .await
            .unwrap()
            .iter()
            .map(|r| {
                format!(
                    "{} {}{}",
                    r.method,
                    r.url.path(),
                    r.url.query().map(|q| format!("?{q}")).unwrap_or_default()
                )
            })
            .collect()
    }
}

// ---- messages ----

#[tokio::test(flavor = "multi_thread")]
async fn opening_without_a_token_says_not_signed_in_once() {
    let w = World::new().await;
    w.host(&w.head(), "open", false).await;
    let o = w
        .run_with(&w.api.clone(), false, &["review", "open", URL, "--json"])
        .await;
    assert_eq!(o.code, 4, "{}{}", o.out, o.err);
    assert_eq!(
        o.json()["error"]["message"],
        "not signed in to github.com: no token in the keychain, the token files or PERUSAL_TOKEN"
    );
}

/// What `guide diff` says about remote reviews: the readers work on one, and only drafts appear as comments.
#[tokio::test(flavor = "multi_thread")]
async fn the_readers_of_guide_diff_work_on_a_remote_review() {
    let w = World::new().await;
    w.host(&w.head(), "open", false).await;
    w.run(&["review", "open", URL]).await.ok();
    w.run(&["comment", "add", "--path", "a.txt", "--line", "3", "mine"])
        .await
        .ok();
    let diff = w.json(&["diff", "a.txt", "--with-comments"]).await;
    assert!(diff.to_string().contains("\"source\":\"draft\""), "{diff}");
    let found = w.json(&["search", "a3"]).await;
    assert!(found.to_string().contains("a.txt"), "{found}");
    let commits = w.json(&["commits", "list"]).await;
    assert!(commits.to_string().contains("feature"), "{commits}");
    let head = w.head();
    for args in [
        &["commits", "files", head.as_str()][..],
        &["commits", "scope", head.as_str()],
        &["diff", "--saved"],
        &["diff", "--commit", head.as_str()],
        &["cat", "a.txt", "--at", "base"],
    ] {
        w.run(args).await.ok();
    }
}

// ---- open, then the whole loop on a remote review ----

#[tokio::test(flavor = "multi_thread")]
async fn open_a_pull_request_then_list_files_mark_viewed_and_walk_batches() {
    let w = World::new().await;
    let head = w.head();
    w.host(&head, "open", false).await;
    let o = w.run(&["review", "open", URL, "--json"]).await.ok();
    let d = o.data();
    assert_eq!(d["kind"], "remote");
    assert_eq!(d["target"], URL);
    assert_eq!(d["title"], "Add x");
    assert_eq!(d["head"], head);
    assert_eq!(d["files"], 3, "a.txt, b.txt and new.txt: {d}");
    assert_eq!(d["created"], true);
    assert_eq!(d["host"]["author"], "bob");
    assert_eq!(d["host"]["state"], "open");
    assert_eq!(d["host"]["ci"], "passed");
    assert_eq!(d["host"]["target_branch"], "main");
    assert_eq!(d["host"]["behind"], false);
    assert_eq!(d["current"], true);

    // the current review is the request: no --review needed
    assert_eq!(
        w.run(&["review", "current", "--short"])
            .await
            .ok()
            .out
            .trim(),
        URL
    );
    let files: Vec<String> = w
        .json(&["files"])
        .await
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["path"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(files, ["a.txt", "b.txt", "new.txt"]);
    let s = w.json(&["files", "summary"]).await;
    assert_eq!(
        s["files"].as_u64().or(s["total"].as_u64()).unwrap_or(3),
        3,
        "{s}"
    );

    let m = w.json(&["viewed", "mark", "a.txt"]).await;
    assert_eq!(
        (
            m["marked"].clone(),
            m["progress"]["viewed"].clone(),
            m["progress"]["total"].clone()
        ),
        (json!(1), json!(1), json!(3))
    );
    let p = w.json(&["viewed", "progress"]).await;
    assert_eq!(p["viewed"], 1);
    let unviewed = w.json(&["viewed", "list", "--unviewed"]).await;
    assert_eq!(unviewed.as_array().unwrap().len(), 2);
    let b = w.json(&["batch", "list"]).await;
    assert!(!b.as_array().unwrap().is_empty(), "{b}");

    // the readers work on the cache too
    let diff = w.json(&["diff", "a.txt"]).await;
    assert!(diff.to_string().contains("a3"), "{diff}");
    let cat = w.run(&["cat", "b.txt"]).await.ok();
    assert!(cat.out.contains("b5"), "{}", cat.out);

    // saved reviews list it as remote, and show reopens it from what is saved
    let l = w.json(&["review", "list", "--kind", "remote"]).await;
    assert_eq!(
        (l[0]["target"].clone(), l[0]["mr_state"].clone()),
        (json!(URL), json!("open"))
    );
    let sh = w.json(&["review", "show"]).await;
    assert_eq!(
        (sh["viewed"].clone(), sh["host"]["state"].clone()),
        (json!(1), json!("open"))
    );

    // everything above after the first open used no network: a dead API base changes nothing
    let dead = "http://127.0.0.1:9";
    let f = w.run_with(dead, true, &["files", "--json"]).await.ok();
    assert_eq!(f.data().as_array().unwrap().len(), 3);
    let again = w
        .run_with(dead, true, &["review", "open", URL, "--offline", "--json"])
        .await
        .ok();
    assert_eq!(again.data()["created"], false);
    assert_eq!(
        again.data()["viewed"],
        1,
        "reopening keeps the viewed marks"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn offline_needs_the_network_only_when_it_does() {
    let w = World::new().await;
    let head = w.head();
    w.host(&head, "open", false).await;
    // a request that was never opened cannot be opened offline: exit 5, retryable
    let o = w.run(&["review", "open", URL, "--offline", "--json"]).await;
    assert_eq!(o.code, 5, "{}{}", o.out, o.err);
    let e = o.json();
    assert_eq!(
        (e["error"]["code"].clone(), e["error"]["retryable"].clone()),
        (json!("offline"), json!(true))
    );
    // --no-fetch on a request that was never opened is not_found (exit 3): there is nothing saved to reopen
    assert_eq!(w.run(&["review", "open", URL, "--no-fetch"]).await.code, 3);
    // an unreachable host is offline too, whatever the flags
    let o = w
        .run_with(
            "http://127.0.0.1:9",
            true,
            &["review", "open", URL, "--json"],
        )
        .await;
    assert_eq!(o.code, 5, "{}{}", o.out, o.err);
    // check, update and mr list need the host
    w.run(&["review", "open", URL]).await.ok();
    for args in [
        vec!["review", "check"],
        vec!["review", "update"],
        vec!["review", "refresh"],
        vec!["mr", "list"],
        vec!["mr", "show"],
    ] {
        let mut a = vec!["--offline"];
        a.extend(&args);
        assert_eq!(w.run(&a).await.code, 5, "{args:?}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_missing_token_is_exit_4_with_the_login_hint() {
    let w = World::new().await;
    w.host(&w.head(), "open", false).await;
    let o = w
        .run_with(&w.api.clone(), false, &["review", "open", URL, "--json"])
        .await;
    assert_eq!(o.code, 4, "{}{}", o.out, o.err);
    let e = o.json();
    assert_eq!(e["error"]["code"], "auth_required");
    assert!(
        e["error"]["hint"]
            .as_str()
            .unwrap()
            .contains("auth login github.com"),
        "{e}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_rate_limited_host_is_exit_5_with_retry_after() {
    let w = World::new().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(429).insert_header("retry-after", "7"))
        .mount(&w.server)
        .await;
    let o = w.run(&["review", "open", URL, "--json"]).await;
    assert_eq!(o.code, 5, "{}{}", o.out, o.err);
    let e = o.json();
    assert_eq!(e["error"]["code"], "rate_limited");
    assert_eq!(
        (
            e["error"]["retryable"].clone(),
            e["error"]["retry_after"].clone()
        ),
        (json!(true), json!(7))
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_pinned_head_survives_reopening_and_head_pins_a_commit() {
    let w = World::new().await;
    let first = w.head();
    w.host(&first, "open", false).await;
    w.run(&["review", "open", URL]).await.ok();
    let second = w.commit("more", &[("new.txt", "n\nm\n"), ("docs/c.md", "c\nd\n")]);
    w.host(&second, "open", false).await;
    // opening again asks the host but keeps the pin; the host is ahead
    let d = w.json(&["review", "open", URL]).await;
    assert_eq!(
        (
            d["head"].clone(),
            d["host"]["behind"].clone(),
            d["files"].clone()
        ),
        (json!(first), json!(true), json!(3))
    );
    // --head moves the pin to a commit the cache has
    let d = w.json(&["review", "open", URL, "--head", &second]).await;
    assert_eq!(
        (d["head"].clone(), d["files"].clone()),
        (json!(second), json!(4))
    );
    let bad = w
        .run(&[
            "review",
            "open",
            URL,
            "--head",
            "0123456789abcdef0123456789abcdef01234567",
        ])
        .await;
    assert_eq!(bad.code, 3, "{}{}", bad.out, bad.err);
}

// ---- check, update ----

#[tokio::test(flavor = "multi_thread")]
async fn check_tells_up_to_date_new_commits_force_pushed_merged_and_closed() {
    let w = World::new().await;
    let first = w.head();
    w.host(&first, "open", false).await;
    w.run(&["review", "open", URL]).await.ok();

    let d = w.json(&["review", "check"]).await;
    assert_eq!(
        (d["status"].clone(), d["up_to_date"].clone()),
        (json!("up_to_date"), json!(true))
    );
    assert_eq!(w.run(&["review", "check", "--strict"]).await.code, 0);

    // new commits
    let second = w.commit("two", &[("new.txt", "n\n2\n")]);
    let third = w.commit("three", &[("new.txt", "n\n2\n3\n")]);
    w.host(&third, "open", false).await;
    let d = w.json(&["review", "check"]).await;
    assert_eq!(
        (
            d["status"].clone(),
            d["new_commits"].clone(),
            d["pinned"].clone(),
            d["host_head"].clone()
        ),
        (json!("new_commits"), json!(2), json!(first), json!(third))
    );
    let strict = w.run(&["review", "check", "--strict", "--json"]).await;
    assert_eq!(strict.code, 6, "{}{}", strict.out, strict.err);
    assert_eq!(strict.json()["error"]["code"], "head_moved");
    assert!(strict.json()["error"]["hint"]
        .as_str()
        .unwrap()
        .contains("review update"));
    // the saved list learns what the host said
    assert_eq!(w.json(&["review", "show"]).await["host"]["head"], third);
    let _ = second;

    // force push: the host's head does not contain the pinned one
    git(&w.work, &["reset", "-q", "--hard", "main"]);
    let forced = w.commit("rewritten", &[("new.txt", "different\n")]);
    w.host(&forced, "open", false).await;
    assert_eq!(w.json(&["review", "check"]).await["status"], "force_pushed");

    // merged and closed win over the head
    w.host(&forced, "closed", true).await;
    assert_eq!(w.json(&["review", "check"]).await["status"], "merged");
    assert_eq!(
        w.json(&["review", "list", "--mr-state", "merged"])
            .await
            .as_array()
            .unwrap()
            .len(),
        1
    );
    // the list a person reads says it too, not only the filter and the JSON
    let listed = w.run(&["review", "list"]).await.ok().out;
    assert!(
        listed.contains("REQUEST") && listed.contains("merged"),
        "{listed}"
    );
    w.host(&forced, "closed", false).await;
    assert_eq!(w.json(&["review", "check"]).await["status"], "closed");
    assert_eq!(w.run(&["review", "check", "--strict"]).await.code, 6);
}

#[tokio::test(flavor = "multi_thread")]
async fn update_moves_the_pin_and_reports_what_followed() {
    let w = World::new().await;
    let first = w.head();
    w.host(&first, "open", false).await;
    w.run(&["review", "open", URL]).await.ok();
    w.run(&["viewed", "mark", "a.txt", "b.txt"]).await.ok();
    // a draft on line 4 of b.txt (one of the lines the request adds)
    w.run(&[
        "comment",
        "add",
        "tidy this",
        "--path",
        "b.txt",
        "--line",
        "4",
    ])
    .await
    .ok();
    // the new commit changes b.txt (a line at the top: the draft shifts down) and leaves a.txt alone
    let second = w.commit("shift", &[("b.txt", "b0\nb1\nb2\nb3\nb4\nb5\n")]);
    w.host(&second, "open", false).await;

    // dry run: reports, writes nothing
    let d = w.json(&["review", "update", "--dry-run"]).await;
    assert_eq!(
        (
            d["changed"].clone(),
            d["dry_run"].clone(),
            d["from"].clone(),
            d["to"].clone()
        ),
        (json!(true), json!(true), json!(first), json!(second))
    );
    assert_eq!(
        (d["drafts"]["kept"].clone(), d["drafts"]["lost"].clone()),
        (json!(1), json!([]))
    );
    assert_eq!(
        (d["viewed"]["kept"].clone(), d["viewed"]["unmarked"].clone()),
        (json!(1), json!(["b.txt"]))
    );
    assert_eq!(
        w.json(&["review", "show"]).await["head"],
        first,
        "a dry run does not move the pin"
    );
    assert_eq!(w.json(&["viewed", "progress"]).await["viewed"], 2);

    // for real
    let d = w.json(&["review", "update"]).await;
    assert_eq!(
        (
            d["to"].clone(),
            d["dry_run"].clone(),
            d["force_pushed"].clone()
        ),
        (json!(second), json!(false), json!(false))
    );
    let s = w.json(&["review", "show"]).await;
    assert_eq!(
        (s["head"].clone(), s["viewed"].clone(), s["drafts"].clone()),
        (json!(second), json!(1), json!(1))
    );
    let drafts = w.json(&["comment", "list"]).await;
    assert_eq!(
        drafts[0]["start_line"], 5,
        "the draft followed its line: {drafts}"
    );
    // nothing left to do
    let d = w.json(&["review", "update"]).await;
    assert_eq!(d["changed"], false);
    assert_eq!(w.json(&["review", "check"]).await["status"], "up_to_date");
}

#[tokio::test(flavor = "multi_thread")]
async fn update_keeps_and_lists_drafts_that_cannot_follow_and_takes_a_chosen_commit() {
    let w = World::new().await;
    let first = w.head();
    w.host(&first, "open", false).await;
    w.run(&["review", "open", URL]).await.ok();
    w.run(&["comment", "add", "why", "--path", "b.txt", "--line", "5"])
        .await
        .ok();
    // the second commit rewrites the end of b.txt: line 5 is gone
    let second = w.commit("cut", &[("b.txt", "b1\nb2\nb3\n")]);
    let third = w.commit("more", &[("new.txt", "n\nx\n")]);
    w.host(&third, "open", false).await;
    let d = w.json(&["review", "update", "--to", &second]).await;
    assert_eq!(d["to"], second);
    assert_eq!(d["drafts"]["kept"], 0);
    assert_eq!(d["drafts"]["lost"].as_array().unwrap().len(), 1, "{d}");
    // the draft is still there, marked stale, and `comment list --stale` finds it
    assert_eq!(
        w.json(&["comment", "list", "--stale"])
            .await
            .as_array()
            .unwrap()
            .len(),
        1
    );
    // a commit the request does not have is refused
    let bad = w
        .run(&[
            "review",
            "update",
            "--to",
            "0123456789abcdef0123456789abcdef01234567",
        ])
        .await;
    assert_eq!(bad.code, 3, "{}{}", bad.out, bad.err);
    // offline: a commit the cache has works, the host's newest does not
    assert_eq!(
        w.run_with(
            "http://127.0.0.1:9",
            true,
            &["review", "update", "--to", &third, "--offline"]
        )
        .await
        .code,
        0
    );
    assert_eq!(
        w.run_with(
            "http://127.0.0.1:9",
            true,
            &["review", "update", "--offline"]
        )
        .await
        .code,
        5,
        "the host's newest head needs the network"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn refresh_one_or_all_and_a_failing_host_does_not_hide_the_rest() {
    let w = World::new().await;
    let first = w.head();
    w.host(&first, "open", false).await;
    w.run(&["review", "open", URL]).await.ok();
    let r = w.json(&["review", "refresh"]).await;
    assert_eq!(
        (
            r[0]["status"].clone(),
            r[0]["state"].clone(),
            r[0]["ci"].clone()
        ),
        (json!("up_to_date"), json!("open"), json!("passed"))
    );
    let all = w.json(&["review", "refresh", "--all"]).await;
    assert_eq!(all.as_array().unwrap().len(), 1);
    // merged: refresh records it, and --all skips merged reviews afterwards
    w.host(&first, "closed", true).await;
    assert_eq!(w.json(&["review", "refresh"]).await[0]["status"], "merged");
    assert_eq!(
        w.json(&["review", "refresh", "--all"])
            .await
            .as_array()
            .unwrap()
            .len(),
        0
    );
    assert_eq!(w.run(&["review", "refresh", "--all", URL]).await.code, 2);
}

// ---- viewed --sync ----

#[tokio::test(flavor = "multi_thread")]
async fn viewed_sync_pushes_the_marks_of_a_github_pull_request() {
    let w = World::new().await;
    w.host(&w.head(), "open", false).await;
    w.run(&["review", "open", URL]).await.ok();
    Mock::given(method("POST"))
        .and(path("/graphql"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"data": {"repository": {"pullRequest": {"id": "PR_1"}}}})),
        )
        .mount(&w.server)
        .await;
    let d = w.json(&["viewed", "mark", "a.txt", "--sync"]).await;
    assert_eq!(
        (d["marked"].clone(), d["synced"].clone()),
        (json!(1), json!(1))
    );
    let reqs = w.server.received_requests().await.unwrap();
    let bodies: Vec<String> = reqs
        .iter()
        .filter(|r| r.method.as_str() == "POST")
        .map(|r| String::from_utf8_lossy(&r.body).into())
        .collect();
    assert!(
        bodies
            .iter()
            .any(|b| b.contains("markFileAsViewed") && b.contains("a.txt")),
        "{bodies:?}"
    );
    // without --sync the host hears nothing, and the marks are local either way
    let n = w.server.received_requests().await.unwrap().len();
    w.json(&["viewed", "mark", "b.txt"]).await;
    assert_eq!(w.server.received_requests().await.unwrap().len(), n);
    // a failing host does not undo the local mark; it is a warning
    w.server.reset().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(500))
        .mount(&w.server)
        .await;
    let o = w
        .run(&["viewed", "mark", "new.txt", "--sync", "--json"])
        .await
        .ok();
    assert_eq!(o.data()["marked"], 1);
    assert!(
        o.json()["warnings"].to_string().contains("sync_failed"),
        "{}",
        o.out
    );
    assert_eq!(w.json(&["viewed", "progress"]).await["viewed"], 3);
    // offline refuses before changing anything
    assert_eq!(
        w.run(&["--offline", "viewed", "unmark", "a.txt", "--sync"])
            .await
            .code,
        5
    );
    assert_eq!(w.json(&["viewed", "progress"]).await["viewed"], 3);
}

// ---- mr ----

fn gh_search(items: Value) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(json!({"items": items}))
}
fn gh_item(n: u64, title: &str, user: &str, labels: &[&str], draft: bool) -> Value {
    json!({"html_url": format!("https://github.com/o/r/pull/{n}"), "title": title, "number": n, "user": {"login": user}, "state": "open",
           "pull_request": {"merged_at": null}, "repository_url": "https://api.github.com/repos/o/r", "updated_at": format!("2026-01-0{n}T00:00:00Z"),
           "labels": labels.iter().map(|l| json!({"name": l})).collect::<Vec<_>>(), "draft": draft, "assignees": [{"login": "me"}]})
}

#[tokio::test(flavor = "multi_thread")]
async fn mr_list_asks_each_host_for_the_role_and_filters_the_rows() {
    let w = World::new().await;
    Mock::given(method("GET"))
        .and(path("/search/issues"))
        .respond_with(gh_search(json!([
            gh_item(7, "Fix cache", "bob", &["bug"], false),
            gh_item(8, "Draft idea", "me", &["idea"], true)
        ])))
        .mount(&w.server)
        .await;
    Mock::given(method("GET"))
        .and(path("/user"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({"login": "me", "username": "me"})),
        )
        .mount(&w.server)
        .await;
    Mock::given(method("GET"))
        .and(path("/merge_requests"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([
            {"web_url": "https://gitlab.com/grp/proj/-/merge_requests/3", "title": "Lab change", "iid": 3, "author": {"username": "zed"}, "state": "opened", "updated_at": "2026-02-01", "labels": ["ci"], "draft": false, "assignees": [], "reviewers": [{"username": "me"}]},
            {"web_url": "https://gitlab.com/grp/other/-/merge_requests/9", "title": "Elsewhere", "iid": 9, "author": {"username": "yan"}, "state": "opened", "updated_at": "2026-01-01"}])))
        .mount(&w.server)
        .await;

    // GitHub: author and assignee are search roles
    let d = w
        .json(&["mr", "list", "--host", "github.com", "--role", "author"])
        .await;
    assert_eq!(d.as_array().unwrap().len(), 2);
    assert_eq!(
        (
            d[0]["project"].clone(),
            d[0]["number"].clone(),
            d[0]["url"].clone()
        ),
        (
            json!("o/r"),
            json!(8),
            json!("https://github.com/o/r/pull/8")
        ),
        "newest first: {d}"
    );
    w.json(&["mr", "list", "--host", "github.com", "--role", "assignee"])
        .await;
    let reqs = w.requests().await.join("\n");
    assert!(
        reqs.contains("author:@me") && reqs.contains("assignee:@me"),
        "{reqs}"
    );

    // GitLab: reviewer and assignee are scopes of the merge request list
    let d = w
        .json(&["mr", "list", "--host", "gitlab.com", "--role", "reviewer"])
        .await;
    assert_eq!(d.as_array().unwrap().len(), 2);
    w.json(&["mr", "list", "--host", "gitlab.com", "--role", "assignee"])
        .await;
    w.json(&[
        "mr",
        "list",
        "--host",
        "gitlab.com",
        "--role",
        "author",
        "--state",
        "all",
    ])
    .await;
    let reqs = w.requests().await.join("\n");
    assert!(
        reqs.contains("reviewer_username=me")
            && reqs.contains("scope=assigned_to_me")
            && reqs.contains("scope=created_by_me")
            && reqs.contains("state=all"),
        "{reqs}"
    );

    // the filters apply on top, the same way on both hosts
    let ids = |v: &Value| {
        v.as_array()
            .unwrap()
            .iter()
            .map(|r| r["number"].as_u64().unwrap())
            .collect::<Vec<_>>()
    };
    fn with<'a>(extra: &[&'a str]) -> Vec<&'a str> {
        let mut a = vec!["mr", "list", "--host", "github.com", "--role", "author"];
        a.extend(extra);
        a
    }
    assert_eq!(ids(&w.json(&with(&["--label", "bug"])).await), [7]);
    assert_eq!(ids(&w.json(&with(&["--draft", "only"])).await), [8]);
    assert_eq!(ids(&w.json(&with(&["--draft", "exclude"])).await), [7]);
    assert_eq!(ids(&w.json(&with(&["--author", "@me"])).await), [8]);
    assert_eq!(ids(&w.json(&with(&["--author", "bob"])).await), [7]);
    assert_eq!(ids(&w.json(&with(&["--assignee", "@me"])).await), [8, 7]);
    assert_eq!(ids(&w.json(&with(&["--query", "cache"])).await), [7]);
    // HOST/PROJECT narrows to one project (and implies the host)
    let d = w
        .json(&["mr", "list", "gitlab.com/grp/proj", "--role", "reviewer"])
        .await;
    assert_eq!(ids(&d), [3]);
    assert_eq!(d[0]["labels"], json!(["ci"]));
    assert_eq!(w.run(&["mr", "list", "grp/proj"]).await.code, 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn github_reviewer_falls_back_to_any_and_says_so() {
    let w = World::new().await;
    Mock::given(method("GET"))
        .and(path("/user/repos"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!([{"full_name": "o/rw", "permissions": {"push": true}}])),
        )
        .mount(&w.server)
        .await;
    Mock::given(method("GET"))
        .and(path("/repos/o/rw/pulls"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([
            {"html_url": "https://github.com/o/rw/pull/1", "title": "A", "number": 1, "state": "open", "merged_at": null, "updated_at": "2026", "user": {"login": "al"}, "assignees": [], "labels": [], "body": "", "draft": false, "requested_reviewers": [{"login": "me"}]}])))
        .mount(&w.server)
        .await;
    Mock::given(method("GET"))
        .and(path("/search/issues"))
        .and(query_param("sort", "updated"))
        .respond_with(gh_search(json!([])))
        .mount(&w.server)
        .await;
    let o = w
        .run(&[
            "mr",
            "list",
            "--host",
            "github.com",
            "--role",
            "reviewer",
            "--json",
        ])
        .await
        .ok();
    assert_eq!(o.data().as_array().unwrap().len(), 1);
    assert!(
        o.json()["warnings"].to_string().contains("role_fallback"),
        "{}",
        o.out
    );
    // `any` is the same request and says nothing
    let o = w
        .run(&[
            "mr",
            "list",
            "--host",
            "github.com",
            "--role",
            "any",
            "--json",
        ])
        .await
        .ok();
    assert!(!o.out.contains("role_fallback"));
}

#[tokio::test(flavor = "multi_thread")]
async fn mr_list_errors_keep_their_exit_codes() {
    let w = World::new().await;
    // no token on any host: exit 4
    assert_eq!(
        w.run_with(&w.api.clone(), false, &["mr", "list"])
            .await
            .code,
        4
    );
    // every host answers 429: exit 5 with the wait
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(429).insert_header("retry-after", "3"))
        .mount(&w.server)
        .await;
    let o = w.run(&["mr", "list", "--role", "author", "--json"]).await;
    assert_eq!(o.code, 5, "{}{}", o.out, o.err);
    assert_eq!(o.json()["error"]["retry_after"], 3);
    // an unknown host is not_found (exit 3) with the way to add it
    let o = w
        .run(&["mr", "list", "--host", "git.nowhere.dev", "--json"])
        .await;
    assert_eq!(o.code, 3, "{}{}", o.out, o.err);
    assert!(o.json()["error"]["hint"]
        .as_str()
        .unwrap()
        .contains("host add git.nowhere.dev"));
}

#[tokio::test(flavor = "multi_thread")]
async fn mr_show_reads_the_host_and_the_old_form_still_works() {
    let w = World::new().await;
    w.host(&w.head(), "open", false).await;
    let d = w.json(&["mr", "show", URL, "--description"]).await;
    assert_eq!(
        (
            d["title"].clone(),
            d["state"].clone(),
            d["author"].clone(),
            d["ci"].clone()
        ),
        (json!("Add x"), json!("open"), json!("bob"), json!("passed"))
    );
    assert_eq!(
        (
            d["source_branch"].clone(),
            d["target_branch"].clone(),
            d["reviewers"].clone()
        ),
        (json!("feat"), json!("main"), json!(["alice"]))
    );
    assert!(d["description"]
        .as_str()
        .unwrap()
        .starts_with("The description."));
    assert_eq!(
        (d["draft"].clone(), d["labels"].clone()),
        (json!(true), json!(["needs-review"]))
    );
    let human = w.run(&["mr", "show", URL]).await.ok().out;
    assert!(
        human.contains("[open, draft]") && human.contains("needs-review"),
        "{human}"
    );
    // a local branch (no current review yet) has no request of its own
    let o = w
        .run(&["-C", &w.work.display().to_string(), "mr", "show", "--json"])
        .await;
    assert_eq!(o.code, 2, "{}{}", o.out, o.err);
    assert!(o.json()["error"]["hint"]
        .as_str()
        .unwrap()
        .contains("mr find"));
    assert_eq!(d["threads"]["total"], 0);
    // without the flag there is no description; the short form and a saved review name the same request
    assert!(w
        .json(&["mr", "show", "github.com/o/r#5"])
        .await
        .get("description")
        .is_none());
    w.run(&["review", "open", URL]).await.ok();
    assert_eq!(w.json(&["mr", "show"]).await["number"], 5);
    // the old `mr <URL>` form keeps its output (the token is passed through the environment here)
    let o = w.run(&["mr", URL, "--api", &w.api.clone()]).await.ok();
    assert!(o.out.contains("Add x [open] by bob @"), "{}", o.out);
}

#[tokio::test(flavor = "multi_thread")]
async fn mr_find_looks_the_checked_out_branch_up_through_origin() {
    let w = World::new().await;
    let clone = w.h.path().join("clone");
    git(
        w.h.path(),
        &["clone", "-q", &w.work.display().to_string(), "clone"],
    );
    git(
        &clone,
        &["remote", "set-url", "origin", "https://github.com/o/r.git"],
    );
    git(&clone, &["checkout", "-q", "feat"]);
    Mock::given(method("GET"))
        .and(path("/repos/o/r/pulls"))
        .and(query_param("head", "o:feat"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([{"number": 5}])))
        .mount(&w.server)
        .await;
    let c = clone.display().to_string();
    let d = w.json(&["-C", &c, "mr", "find"]).await;
    assert_eq!(
        (d["url"].clone(), d["number"].clone(), d["found"].clone()),
        (json!(URL), json!(5), json!(true))
    );
    // another branch has none: not_found, exit 3
    Mock::given(method("GET"))
        .and(path("/repos/o/r/pulls"))
        .and(query_param("head", "o:other"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([])))
        .mount(&w.server)
        .await;
    let o = w
        .run(&["-C", &c, "mr", "find", "--branch", "other", "--json"])
        .await;
    assert_eq!(o.code, 3, "{}{}", o.out, o.err);
}

#[tokio::test(flavor = "multi_thread")]
async fn mr_request_review_asks_before_posting() {
    let w = World::new().await;
    w.host(&w.head(), "open", false).await;
    Mock::given(method("POST"))
        .and(path("/repos/o/r/pulls/5/requested_reviewers"))
        .and(body_partial_json(json!({"reviewers": ["alice", "carol"]})))
        .respond_with(ResponseTemplate::new(201).set_body_json(json!({})))
        .expect(1)
        .mount(&w.server)
        .await;
    let post = |extra: &[&str]| {
        let mut a = vec!["mr", "request-review", "@alice", "carol", "--mr", URL];
        a.extend(extra);
        a.into_iter().map(String::from).collect::<Vec<_>>()
    };
    let run = |a: Vec<String>| {
        let w = &w;
        async move {
            w.run(&a.iter().map(String::as_str).collect::<Vec<_>>())
                .await
        }
    };
    // a dry run says what would happen and posts nothing
    let o = run(post(&["--dry-run", "--json"])).await.ok();
    assert_eq!(
        (o.data()["dry_run"].clone(), o.data()["users"].clone()),
        (json!(true), json!(["alice", "carol"]))
    );
    // without a terminal and without --yes: exit 7, nothing posted
    let o = run(post(&["--json"])).await;
    assert_eq!(o.code, 7, "{}{}", o.out, o.err);
    assert!(!w.requests().await.iter().any(|r| r.starts_with("POST")));
    // with --yes it posts once
    let o = run(post(&["--yes", "--json"])).await.ok();
    assert_eq!(o.data()["requested"], 2);
    assert_eq!(
        w.requests()
            .await
            .iter()
            .filter(|r| r.starts_with("POST"))
            .count(),
        1
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn mr_url_and_open_name_the_web_page_the_ci_page_and_the_deep_link() {
    let w = World::new().await;
    assert_eq!(w.run(&["mr", "url", URL]).await.ok().out.trim(), URL);
    assert_eq!(
        w.run(&["mr", "url", "github.com/o/r#5", "--ci"])
            .await
            .ok()
            .out
            .trim(),
        format!("{URL}/checks")
    );
    let deep = w.run(&["mr", "url", URL, "--deep"]).await.ok().out;
    assert!(
        deep.trim()
            .starts_with("perusal://open?url=https%3A%2F%2Fgithub.com%2Fo%2Fr%2Fpull%2F5"),
        "{deep}"
    );
    assert_eq!(
        w.run(&["mr", "url", "git.acme.dev/g/sub/p!9", "--ci"])
            .await
            .ok()
            .out
            .trim(),
        "https://git.acme.dev/g/sub/p/-/merge_requests/9/pipelines"
    );
    assert_eq!(w.run(&["mr", "url", URL, "--ci", "--deep"]).await.code, 2);
    // no network is needed for any of them
    assert_eq!(
        w.run_with(
            "http://127.0.0.1:9",
            false,
            &["--offline", "mr", "url", URL]
        )
        .await
        .code,
        0
    );
    // open: a dry run prints; the real thing hands the address to the desktop's opener
    assert!(w
        .run(&["mr", "open", URL, "--dry-run"])
        .await
        .ok()
        .out
        .contains(URL));
    let bin = w.h.path().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let log = w.h.path().join("opened.txt");
    let script = bin.join("xdg-open");
    std::fs::write(
        &script,
        format!("#!/bin/sh\necho \"$1\" > {}\n", log.display()),
    )
    .unwrap();
    std::process::Command::new("chmod")
        .arg("+x")
        .arg(&script)
        .status()
        .unwrap();
    w.run(&["mr", "open", URL, "--ci"]).await.ok();
    // the opener is started detached: wait until it has written something
    for _ in 0..100 {
        if std::fs::read_to_string(&log).is_ok_and(|t| !t.trim().is_empty()) {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(40)).await;
    }
    assert_eq!(
        std::fs::read_to_string(&log).unwrap().trim(),
        format!("{URL}/checks")
    );
}

/// The host's answer for a merged request: `base.sha` stays at the commit the request was compared with.
async fn merged_host(w: &World, head: &str, base_sha: &str) {
    w.host(head, "closed", true).await;
    Mock::given(method("GET"))
        .and(path("/repos/o/r/pulls/5"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "title": "Add x", "state": "closed", "merged": true, "user": {"login": "bob"},
            "head": {"sha": head, "ref": "feat"}, "base": {"ref": "main", "sha": base_sha},
            "html_url": URL, "body": ""
        })))
        .with_priority(1)
        .mount(&w.server)
        .await;
}

/// Opens the merged request and checks that the changes it merged are what the review shows, online and from the cache.
async fn shows_the_merged_changes(w: &World) {
    let v = w.json(&["review", "open", URL]).await;
    assert_eq!(v["files"], 3, "{v}");
    w.run(&["review", "open", URL, "--offline"]).await.ok();
    let files = w.json(&["files"]).await;
    assert_eq!(files.as_array().unwrap().len(), 3, "{files}");
    let diff = w.run(&["diff", "a.txt"]).await.ok().out;
    assert!(diff.contains("a3"), "{diff}");
    // a draft can still be put on a line of the merged change
    let c = w
        .json(&["comment", "add", "--path", "a.txt", "--line", "3", "late"])
        .await;
    assert_eq!(c["commentable"], true, "{c}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_request_merged_with_a_merge_commit_shows_what_it_changed() {
    let w = World::new().await;
    let (head, base) = (w.head(), git(&w.work, &["rev-parse", "main"]));
    git(&w.work, &["checkout", "-q", "main"]);
    git(&w.work, &["merge", "-q", "--no-ff", "-m", "merge", "feat"]);
    git(&w.work, &["push", "-q", "origin", "main"]);
    merged_host(&w, &head, &base).await;
    shows_the_merged_changes(&w).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_request_merged_by_fast_forward_shows_what_it_changed() {
    let w = World::new().await;
    let (head, base) = (w.head(), git(&w.work, &["rev-parse", "main"]));
    git(&w.work, &["push", "-q", "origin", "feat:main"]);
    merged_host(&w, &head, &base).await;
    shows_the_merged_changes(&w).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_merged_request_whose_target_branch_is_gone_still_opens() {
    let w = World::new().await;
    let (head, base) = (w.head(), git(&w.work, &["rev-parse", "main"]));
    let origin = w.git_base.join("o/r.git");
    git(
        &origin,
        &["config", "uploadpack.allowAnySHA1InWant", "true"],
    );
    // the default branch moves elsewhere and `main` is deleted
    git(&origin, &["update-ref", "refs/heads/trunk", &head]);
    git(&origin, &["symbolic-ref", "HEAD", "refs/heads/trunk"]);
    git(&origin, &["update-ref", "-d", "refs/heads/main"]);
    merged_host(&w, &head, &base).await;
    let v = w.json(&["review", "open", URL]).await;
    assert_eq!(v["files"], 3, "{v}");
}

/// PER-83: the host's threads count towards `comments` and `unresolved` here as they do in the app.
#[tokio::test(flavor = "multi_thread")]
async fn a_filter_on_unresolved_reads_the_hosts_threads() {
    let w = World::new().await;
    let head = w.head();
    w.host(&head, "open", false).await;
    w.run(&["review", "open", URL]).await.ok();
    w.server.reset().await;
    Mock::given(method("GET"))
        .and(path("/repos/o/r/pulls/5/comments"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([{
            "id": 1, "path": "b.txt", "line": 4, "side": "RIGHT", "body": "why?",
            "user": {"login": "bob"}, "created_at": "2026-01-01T00:00:00Z", "commit_id": head
        }])))
        .mount(&w.server)
        .await;
    let paths = |d: Value| -> Vec<String> {
        d.as_array()
            .unwrap()
            .iter()
            .map(|r| r["path"].as_str().unwrap().to_string())
            .collect()
    };
    let d = w.json(&["files", "--filter", "unresolved > 0"]).await;
    assert_eq!(paths(d), ["b.txt"]);
    let d = w
        .json(&["files", "--sort", "comments desc, path asc"])
        .await;
    assert_eq!(paths(d), ["b.txt", "a.txt", "new.txt"]);
    let o = w
        .run(&["files", "--filter", "unresolved > 0", "--offline", "--json"])
        .await
        .ok();
    assert_eq!(o.json()["warnings"][0]["code"], "threads_not_loaded");
    assert!(paths(o.data()).is_empty());
}
