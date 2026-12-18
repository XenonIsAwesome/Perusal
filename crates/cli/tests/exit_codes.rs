//! Exit codes and error output, through the real binary (assert_cmd).
mod common;
use common::{cli, gen_repo};
use serde_json::Value;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn json(out: &[u8]) -> Value {
    serde_json::from_slice(out).unwrap_or_else(|e| {
        panic!(
            "not one JSON document ({e}): {}",
            String::from_utf8_lossy(out)
        )
    })
}

#[test]
fn a_command_that_is_not_built_yet_exits_1_with_a_typed_error() {
    let h = tempfile::tempdir().unwrap();
    let o = cli(h.path())
        .args(["review", "list"])
        .assert()
        .code(1)
        .get_output()
        .clone();
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(
        err.starts_with("error[not_implemented] `review list` is not implemented yet"),
        "{err}"
    );
    assert!(o.stdout.is_empty());
}

#[test]
fn json_errors_are_an_envelope_on_stdout() {
    let h = tempfile::tempdir().unwrap();
    for args in [
        vec!["review", "list", "--json"],
        vec!["--json", "review", "list"],
    ] {
        let o = cli(h.path())
            .args(args)
            .assert()
            .code(1)
            .get_output()
            .clone();
        let d = json(&o.stdout);
        assert_eq!(
            (
                d["ok"].clone(),
                d["command"].clone(),
                d["error"]["code"].clone(),
                d["error"]["exit"].clone()
            ),
            (
                false.into(),
                "review".into(),
                "not_implemented".into(),
                1.into()
            )
        );
    }
    // PERUSAL_FORMAT=json is the same as --json
    let o = cli(h.path())
        .env("PERUSAL_FORMAT", "json")
        .args(["review", "list"])
        .assert()
        .code(1)
        .get_output()
        .clone();
    assert_eq!(json(&o.stdout)["schema"], 1);
}

#[test]
fn bad_usage_exits_2_in_the_requested_format() {
    let h = tempfile::tempdir().unwrap();
    let o = cli(h.path())
        .arg("--bogus")
        .assert()
        .code(2)
        .get_output()
        .clone();
    assert!(String::from_utf8_lossy(&o.stderr).contains("error[invalid_input]"));
    cli(h.path()).assert().code(2); // no command: help on stderr
    let o = cli(h.path())
        .args(["files", "--no-such-flag", "--json"])
        .assert()
        .code(2)
        .get_output()
        .clone();
    assert_eq!(json(&o.stdout)["error"]["code"], "invalid_input");
    cli(h.path())
        .args(["--limit", "many", "dev", "gen", "x"])
        .assert()
        .code(2);
}

#[test]
fn help_and_version_exit_0_on_stdout() {
    let h = tempfile::tempdir().unwrap();
    let o = cli(h.path())
        .arg("--help")
        .assert()
        .code(0)
        .get_output()
        .clone();
    let t = String::from_utf8_lossy(&o.stdout);
    assert!(
        t.contains("Global options") && t.contains("--review <TARGET>") && t.contains("--dry-run"),
        "{t}"
    );
    assert!(
        !t.lines()
            .any(|l| l.trim_start().starts_with("gen ") || l.trim_start().starts_with("view ")),
        "legacy aliases stay hidden:\n{t}"
    );
    cli(h.path()).arg("--version").assert().code(0);
}

#[test]
fn wizard_without_a_terminal_exits_2_needs_terminal() {
    let h = tempfile::tempdir().unwrap();
    let o = cli(h.path())
        .args(["comment", "add", "--wizard", "--json"])
        .assert()
        .code(2)
        .get_output()
        .clone();
    let d = json(&o.stdout);
    assert_eq!(d["error"]["code"], "needs_terminal");
    assert!(d["error"]["hint"]
        .as_str()
        .unwrap()
        .contains("commands --json"));
}

#[test]
fn missing_repo_branch_and_file_are_exit_3() {
    let h = tempfile::tempdir().unwrap();
    let repo = gen_repo(h.path(), 3);
    for args in [
        vec!["files", "/definitely/not/here", "feature"],
        vec!["files", repo.to_str().unwrap(), "nope"],
        vec!["files", h.path().to_str().unwrap(), "feature"],
    ] {
        let o = cli(h.path())
            .args(&args)
            .assert()
            .code(3)
            .get_output()
            .clone();
        let err = String::from_utf8_lossy(&o.stderr);
        assert!(err.contains("error[not_found]"), "{args:?}: {err}");
        assert!(
            !err.contains("Custom {") && !err.contains("Error: "),
            "no Rust Debug dumps: {err}"
        );
    }
}

#[test]
fn a_bad_filter_or_sort_is_exit_2_and_says_which() {
    let h = tempfile::tempdir().unwrap();
    let repo = gen_repo(h.path(), 3);
    let r = repo.to_str().unwrap();
    let e = cli(h.path())
        .args(["files", r, "feature", "--filter", "bogus >"])
        .assert()
        .code(2)
        .get_output()
        .stderr
        .clone();
    assert!(
        String::from_utf8_lossy(&e).contains("error[invalid_input] filter:"),
        "{}",
        String::from_utf8_lossy(&e)
    );
    let e = cli(h.path())
        .args(["files", r, "feature", "--sort", "bogus"])
        .assert()
        .code(2)
        .get_output()
        .stderr
        .clone();
    assert!(String::from_utf8_lossy(&e).contains("sort:"));
}

#[test]
fn offline_flag_and_env_exit_5_without_touching_the_network() {
    let h = tempfile::tempdir().unwrap();
    let url = "https://github.com/o/r/pull/1";
    cli(h.path())
        .args(["--offline", "mr", url])
        .assert()
        .code(5);
    let o = cli(h.path())
        .env("PERUSAL_OFFLINE", "1")
        .args(["mr", url, "--json"])
        .assert()
        .code(5)
        .get_output()
        .clone();
    let d = json(&o.stdout);
    assert_eq!(
        (d["error"]["code"].clone(), d["error"]["retryable"].clone()),
        ("offline".into(), true.into())
    );
    cli(h.path())
        .env("PERUSAL_OFFLINE", "0")
        .args(["mr", "https://github.com/o/r/issues/1"])
        .assert()
        .code(2); // not offline: fails on the URL instead
}

async fn mock_mr(status: u16, retry_after: Option<&str>) -> (MockServer, String) {
    let s = MockServer::start().await;
    let mut resp = ResponseTemplate::new(status).set_body_string("nope");
    if let Some(r) = retry_after {
        resp = resp.insert_header("retry-after", r);
    }
    Mock::given(method("GET"))
        .and(path("/repos/o/r/pulls/5"))
        .respond_with(resp)
        .mount(&s)
        .await;
    let api = s.uri();
    (s, api)
}

async fn run_mr(api: String, extra: &'static [&'static str]) -> std::process::Output {
    tokio::task::spawn_blocking(move || {
        let h = tempfile::tempdir().unwrap();
        let mut c = cli(h.path());
        c.args(["mr", "https://github.com/o/r/pull/5", "--api", &api])
            .args(extra);
        c.output().unwrap()
    })
    .await
    .unwrap()
}

#[tokio::test]
async fn host_answers_map_to_exit_codes() {
    let (_s, api) = mock_mr(401, None).await;
    let o = run_mr(api, &["--json"]).await;
    assert_eq!(o.status.code(), Some(4));
    let d = json(&o.stdout);
    assert_eq!(d["error"]["code"], "auth_required");
    assert!(d["error"]["hint"]
        .as_str()
        .unwrap()
        .contains("auth login github.com"));

    let (_s, api) = mock_mr(404, None).await;
    assert_eq!(run_mr(api, &[]).await.status.code(), Some(3));

    let (_s, api) = mock_mr(429, Some("42")).await;
    let o = run_mr(api, &["--json"]).await;
    assert_eq!(o.status.code(), Some(5));
    let d = json(&o.stdout);
    assert_eq!(
        (d["error"]["code"].clone(), d["error"]["retryable"].clone()),
        ("rate_limited".into(), true.into())
    );

    let (_s, api) = mock_mr(500, None).await;
    assert_eq!(run_mr(api, &[]).await.status.code(), Some(6));
}
