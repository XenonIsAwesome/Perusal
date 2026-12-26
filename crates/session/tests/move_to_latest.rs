//! The app's "move to new commits" on a request, against a mock host: the API is wiremock, the code a bare repository on disk.
use perusal_session::Model;
use std::path::Path;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const URL: &str = "https://github.com/o/r/pull/5";
const TEN: &str = "l1\nl2\nl3\nl4\nl5\nl6\nl7\nl8\nl9\nl10\n";

fn git(dir: &Path, args: &[&str]) -> String {
    let id = ["-c", "user.name=t", "-c", "user.email=t@t"];
    perusal_gitops::git(dir, &[&id[..], args].concat())
        .unwrap()
        .trim()
        .to_string()
}

fn commit(work: &Path, files: &[(&str, &str)]) -> String {
    for (name, text) in files {
        std::fs::write(work.join(name), text).unwrap();
    }
    git(work, &["add", "-A"]);
    git(work, &["commit", "-qm", "c"]);
    git(work, &["rev-parse", "HEAD"])
}

#[test]
fn drafts_are_moved_once_and_old_side_ones_follow_the_target_branch() {
    let h = tempfile::tempdir().unwrap();
    let origin = h.path().join("o/r.git");
    let work = h.path().join("work");
    for d in [&origin, &work] {
        std::fs::create_dir_all(d).unwrap();
    }
    git(&origin, &["init", "-q", "--bare", "-b", "main"]);
    git(&origin, &["config", "uploadpack.allowFilter", "true"]);
    git(&work, &["init", "-q", "-b", "main"]);
    git(
        &work,
        &["remote", "add", "origin", origin.to_str().unwrap()],
    );
    commit(&work, &[("c.txt", TEN)]);
    git(&work, &["push", "-q", "origin", "main"]);
    git(&work, &["checkout", "-qb", "feat"]);
    let first = commit(&work, &[("a.txt", TEN), ("c.txt", "gone\n")]);
    git(&work, &["push", "-q", "origin", "HEAD:refs/pull/5/head"]);

    let rt = tokio::runtime::Runtime::new().unwrap();
    let server = rt.block_on(MockServer::start());
    let host = |head: &str| {
        rt.block_on(async {
            server.reset().await;
            Mock::given(method("GET"))
                .and(path("/repos/o/r/pulls/5"))
                .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                    "title": "t", "state": "open", "merged": false, "user": {"login": "bob"},
                    "head": {"sha": head, "ref": "feat"}, "base": {"ref": "main"}, "html_url": URL, "body": "",
                    "assignees": [], "requested_reviewers": []
                })))
                .mount(&server)
                .await;
        })
    };
    std::env::set_var("PERUSAL_HOME", h.path().join("home"));
    std::env::set_var("PERUSAL_DB", h.path().join("db.sqlite"));
    std::env::set_var("PERUSAL_API_BASE", server.uri());
    std::env::set_var("PERUSAL_GIT_BASE", format!("file://{}", h.path().display()));
    host(&first);

    let m = Model::open_remote(URL).unwrap();
    let review = m.vm.review;
    let new_side = m
        .store
        .add_draft(review, Some("a.txt"), Some((5, 5)), "new", false)
        .unwrap();
    let old_side = m
        .store
        .add_draft_side(review, Some("c.txt"), Some((5, 5)), "old", false, true)
        .unwrap();
    drop(m);

    git(&work, &["checkout", "-q", "main"]);
    commit(&work, &[("c.txt", &format!("top\n{TEN}"))]);
    git(&work, &["push", "-q", "origin", "main"]);
    git(&work, &["checkout", "-q", "feat"]);
    git(&work, &["merge", "-q", "--no-edit", "-X", "ours", "main"]);
    let second = commit(&work, &[("a.txt", &format!("x\ny\n{TEN}"))]);
    git(&work, &["push", "-q", "origin", "HEAD:refs/pull/5/head"]);
    host(&second);

    // opening it again, as from Recent or `perusal-cli gui open`, stays on the pinned head and says the host is ahead
    let m = Model::open_remote(URL).unwrap();
    assert_eq!(
        (m.head.as_str(), m.behind.as_deref()),
        (&*first, Some(&*second))
    );
    assert!(m.moved.is_none());
    assert_eq!(
        m.store.draft(review, new_side).unwrap().unwrap().start_line,
        Some(5)
    );
    drop(m);

    let (m, message) = Model::move_to_latest(URL, &first).unwrap();

    let at = |id| {
        let d = m.store.draft(review, id).unwrap().unwrap();
        (d.start_line, d.stale)
    };
    assert_eq!(at(new_side), (Some(7), false));
    assert_eq!(at(old_side), (Some(6), false));
    assert_eq!(message, "Moved to the latest commit. 2 comments kept.");
}
