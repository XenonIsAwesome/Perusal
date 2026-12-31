//! Mock GitHub and GitLab hosts (`PERUSAL_API_BASE`) with the code in a bare repository on disk
//! (`PERUSAL_GIT_BASE=file://...`). No real network. Shared by `thread_cmds.rs` and `submit_remote.rs`.
use super::cli;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use wiremock::matchers::{body_string_contains, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

pub const GH: &str = "https://github.com/o/r/pull/5";
pub const GL: &str = "https://gitlab.com/g/p/-/merge_requests/7";
pub const GLB: &str = "/projects/g%2Fp/merge_requests/7";

pub struct Out {
    pub code: i32,
    pub out: String,
    pub err: String,
}
impl Out {
    pub fn json(&self) -> Value {
        serde_json::from_str(&self.out)
            .unwrap_or_else(|e| panic!("not JSON ({e}): {}\nstderr: {}", self.out, self.err))
    }
    pub fn data(&self) -> Value {
        self.json()["data"].clone()
    }
    pub fn ok(self) -> Out {
        assert_eq!(self.code, 0, "stdout: {}\nstderr: {}", self.out, self.err);
        self
    }
    pub fn fails(self, code: i32, text: &str) -> Out {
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

pub struct World {
    pub h: tempfile::TempDir,
    pub git_base: PathBuf,
    pub head: String,
    pub server: MockServer,
}

pub fn git(dir: &Path, args: &[&str]) -> String {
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

pub fn lines(changed: &str) -> String {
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

pub async fn get(server: &MockServer, p: &str, body: Value) {
    Mock::given(method("GET"))
        .and(path(p))
        .respond_with(ResponseTemplate::new(200).set_body_json(body))
        .mount(server)
        .await;
}

pub async fn accept(server: &MockServer, verb: &str, p: &str) {
    Mock::given(method(verb))
        .and(path(p))
        .respond_with(ResponseTemplate::new(201).set_body_json(json!({"id": 1})))
        .mount(server)
        .await;
}

impl World {
    /// A repository whose `feat` branch changes line 10 of `a.txt`, published as the request's head.
    pub fn repo(project: &str, mr_ref: &str) -> (tempfile::TempDir, PathBuf, String) {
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

    pub async fn github() -> World {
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

    pub async fn gitlab() -> World {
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

    pub async fn run(&self, args: &[&str]) -> Out {
        self.run_env(args, &[]).await
    }

    /// [`World::run`] with extra environment variables.
    pub async fn run_env(&self, args: &[&str], env: &[(&str, &Path)]) -> Out {
        let env: Vec<(String, PathBuf)> = env
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_path_buf()))
            .collect();
        let home = self.h.path().to_path_buf();
        let git_base = format!("file://{}", self.git_base.display());
        let api = self.server.uri();
        let args: Vec<String> = args.iter().map(|s| s.to_string()).collect();
        tokio::task::spawn_blocking(move || {
            let mut c = cli(&home);
            c.env("PERUSAL_API_BASE", api)
                .env("PERUSAL_GIT_BASE", git_base)
                .env("PERUSAL_NO_KEYRING", "1")
                .env("PERUSAL_TOKEN", "t")
                .envs(env);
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
    pub async fn writes(&self) -> Vec<(String, String, Value)> {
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
