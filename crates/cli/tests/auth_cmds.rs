//! `auth`, `host` and `doctor` against wiremock hosts (PERUSAL_API_BASE) with a throwaway HOME. No token may appear in any output.
mod common;
use common::cli;
use serde_json::{json, Value};
use std::path::Path;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const TOKEN: &str = "ghp_SUPERSECRETTOKEN123456";

async fn github(scopes: Option<&str>, ok: bool) -> MockServer {
    let s = MockServer::start().await;
    let mut r = if ok {
        ResponseTemplate::new(200).set_body_json(json!({"login": "octo"}))
    } else {
        ResponseTemplate::new(401)
    };
    if let Some(sc) = scopes {
        r = r.insert_header("x-oauth-scopes", sc);
    }
    Mock::given(method("GET"))
        .and(path("/user"))
        .respond_with(r)
        .mount(&s)
        .await;
    s
}

fn run(home: &Path, base: &str, stdin: Option<&str>, args: &[&str]) -> (i32, Value, String) {
    let mut c = cli(home);
    c.env("PERUSAL_NO_KEYRING", "1")
        .env("PERUSAL_API_BASE", base)
        .env("PERUSAL_DB", home.join("db.sqlite"))
        .arg("--json")
        .args(args);
    if let Some(s) = stdin {
        c.write_stdin(s);
    }
    let o = c.output().unwrap();
    let out = String::from_utf8_lossy(&o.stdout).to_string();
    let all = format!("{out}{}", String::from_utf8_lossy(&o.stderr));
    assert!(!all.contains(TOKEN), "token leaked: {all}");
    (
        o.status.code().unwrap(),
        serde_json::from_str(&out).unwrap_or(Value::Null),
        all,
    )
}

fn token_file(home: &Path) -> std::path::PathBuf {
    home.join(".config/perusal/tokens/github.com.token")
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    tokio::task::spawn_blocking(f).await.unwrap()
}

#[tokio::test]
async fn login_from_stdin_saves_a_0600_file_and_status_reads_it() {
    let s = github(Some("repo, read:org"), true).await;
    let (uri, home) = (s.uri(), tempfile::tempdir().unwrap());
    let h = home.path().to_path_buf();
    blocking(move || {
        let (code, v, _) = run(
            &h,
            &uri,
            Some(&format!("{TOKEN}\n")),
            &["auth", "login", "github.com", "--token-stdin"],
        );
        assert_eq!(code, 0, "{v}");
        assert_eq!(v["data"]["user"], "octo");
        assert_eq!(v["data"]["source"], "file");
        assert_eq!(
            std::fs::read_to_string(token_file(&h)).unwrap().trim(),
            TOKEN
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                std::fs::metadata(token_file(&h))
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777,
                0o600
            );
        }
        let (code, v, _) = run(&h, &uri, None, &["auth", "status", "github.com"]);
        assert_eq!(code, 0, "{v}");
        let host = &v["data"]["hosts"][0];
        assert_eq!(
            (
                host["state"].as_str(),
                host["source"].as_str(),
                host["user"].as_str()
            ),
            (Some("ok"), Some("file"), Some("octo"))
        );
        assert_eq!(host["scopes"], json!(["repo", "read:org"]));
        let (code, v, _) = run(&h, &uri, None, &["auth", "logout", "github.com", "--yes"]);
        assert_eq!(code, 0, "{v}");
        assert!(!token_file(&h).exists());
        let (code, v, _) = run(&h, &uri, None, &["auth", "status", "github.com"]);
        assert_eq!(code, 4, "{v}");
        assert!(v["error"]["hint"]
            .as_str()
            .unwrap()
            .contains("auth login github.com"));
    })
    .await;
}

#[tokio::test]
async fn a_rejected_or_too_narrow_token_is_exit_4_and_not_saved() {
    let bad = github(None, false).await;
    let weak = github(Some("public_repo"), true).await;
    let home = tempfile::tempdir().unwrap();
    let (h, b, w) = (home.path().to_path_buf(), bad.uri(), weak.uri());
    blocking(move || {
        let (code, v, _) = run(
            &h,
            &b,
            Some(TOKEN),
            &["auth", "login", "github.com", "--token-stdin"],
        );
        assert_eq!(
            (code, v["error"]["code"].as_str()),
            (4, Some("auth_required"))
        );
        let (code, v, _) = run(
            &h,
            &w,
            Some(TOKEN),
            &["auth", "login", "github.com", "--token-stdin"],
        );
        assert_eq!(code, 4);
        assert!(v["error"]["message"].as_str().unwrap().contains("repo"));
        assert!(v["error"]["hint"].as_str().unwrap().contains("token-page"));
        assert!(!token_file(&h).exists());
        // --no-verify saves without asking
        let (code, _, _) = run(
            &h,
            &w,
            Some(TOKEN),
            &[
                "auth",
                "login",
                "github.com",
                "--token-stdin",
                "--no-verify",
            ],
        );
        assert_eq!(code, 0);
        assert!(token_file(&h).exists());
    })
    .await;
}

#[test]
fn a_terminal_free_login_needs_a_source_and_the_token_is_never_an_argument() {
    let home = tempfile::tempdir().unwrap();
    let (code, v, _) = run(
        home.path(),
        "http://127.0.0.1:1",
        None,
        &["auth", "login", "github.com"],
    );
    assert_eq!(
        (code, v["error"]["code"].as_str()),
        (2, Some("invalid_input"))
    );
    // a positional token is not a thing: the extra word is a usage error
    let (code, _, _) = run(
        home.path(),
        "http://127.0.0.1:1",
        None,
        &["auth", "login", "github.com", TOKEN],
    );
    assert_eq!(code, 2);
    let (code, v, _) = run(
        home.path(),
        "http://127.0.0.1:1",
        Some(""),
        &["auth", "login", "github.com", "--token-stdin"],
    );
    assert_eq!(
        (code, v["error"]["code"].as_str()),
        (2, Some("invalid_input"))
    );
}

#[test]
fn env_token_is_the_fallback_and_shows_as_env() {
    let home = tempfile::tempdir().unwrap();
    let mut c = cli(home.path());
    c.env("PERUSAL_NO_KEYRING", "1")
        .env("PERUSAL_TOKEN", TOKEN)
        .args(["--json", "--offline", "auth", "status"]);
    let o = c.output().unwrap();
    let text = String::from_utf8_lossy(&o.stdout).to_string();
    assert!(!text.contains(TOKEN));
    let v: Value = serde_json::from_str(&text).unwrap();
    let gh = &v["data"]["hosts"][0];
    assert_eq!(
        (
            gh["host"].as_str(),
            gh["source"].as_str(),
            gh["state"].as_str()
        ),
        (Some("github.com"), Some("env"), Some("unchecked"))
    );
}

#[test]
fn host_add_list_remove_and_the_cloud_hosts_stay() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    let (code, v, _) = run(
        h,
        "http://127.0.0.1:1",
        None,
        &["host", "add", "https://Git.Corp:8443/", "--kind", "gitlab"],
    );
    assert_eq!(
        (code, v["data"]["host"].as_str()),
        (0, Some("git.corp:8443"))
    );
    let (_, v, _) = run(h, "http://127.0.0.1:1", None, &["host", "list"]);
    let hosts: Vec<_> = v["data"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["host"].as_str().unwrap().to_string())
        .collect();
    assert!(
        hosts.contains(&"git.corp:8443".to_string()) && hosts.contains(&"github.com".to_string())
    );
    let (code, _, _) = run(
        h,
        "http://127.0.0.1:1",
        None,
        &["host", "remove", "github.com", "--yes"],
    );
    assert_eq!(code, 2);
    let (code, _, _) = run(
        h,
        "http://127.0.0.1:1",
        None,
        &["host", "remove", "git.corp:8443", "--yes"],
    );
    assert_eq!(code, 0);
    let (code, _, _) = run(
        h,
        "http://127.0.0.1:1",
        None,
        &["host", "remove", "git.corp:8443", "--yes"],
    );
    assert_eq!(code, 3);
    let (code, _, _) = run(
        h,
        "http://127.0.0.1:1",
        None,
        &["host", "add", "a/b", "--kind", "github"],
    );
    assert_eq!(code, 2);
}

#[test]
fn token_page_names_the_scopes_for_each_kind() {
    let home = tempfile::tempdir().unwrap();
    let (_, v, _) = run(
        home.path(),
        "http://127.0.0.1:1",
        None,
        &["auth", "token-page", "github.com"],
    );
    assert!(v["data"]["url"].as_str().unwrap().contains("scopes=repo"));
    let (_, v, _) = run(
        home.path(),
        "http://127.0.0.1:1",
        None,
        &["auth", "token-page", "gitlab.com"],
    );
    assert!(v["data"]["url"].as_str().unwrap().contains("scopes=api"));
    let (code, v, _) = run(
        home.path(),
        "http://127.0.0.1:1",
        None,
        &["auth", "token-page", "unknown.example"],
    );
    assert_eq!(
        (code, v["error"]["code"].as_str()),
        (2, Some("invalid_input"))
    );
}

#[cfg(unix)]
#[test]
fn import_reads_the_gh_login_without_putting_the_token_in_argv() {
    use std::os::unix::fs::PermissionsExt;
    let home = tempfile::tempdir().unwrap();
    let bin = home.path().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let gh = bin.join("gh");
    std::fs::write(&gh, format!("#!/bin/sh\nif [ \"$2\" = token ]; then echo {TOKEN}; else echo 'github.com'; echo '  ✓ Logged in to github.com account me (keyring)'; fi\n")).unwrap();
    std::fs::set_permissions(&gh, std::fs::Permissions::from_mode(0o755)).unwrap();
    let mut c = cli(home.path());
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
    c.env("PATH", path).env("PERUSAL_NO_KEYRING", "1").args([
        "--json",
        "auth",
        "import",
        "--no-verify",
    ]);
    let o = c.output().unwrap();
    let text = String::from_utf8_lossy(&o.stdout).to_string();
    assert_eq!(o.status.code(), Some(0), "{text}");
    assert!(!text.contains(TOKEN));
    let v: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(v["data"][0]["state"], "imported_unverified");
    assert_eq!(
        std::fs::read_to_string(token_file(home.path()))
            .unwrap()
            .trim(),
        TOKEN
    );
}

#[tokio::test]
async fn device_flow_stores_the_token_from_the_host() {
    let s = MockServer::start().await;
    Mock::given(method("POST")).and(path("/login/device/code")).respond_with(ResponseTemplate::new(200).set_body_json(json!({"device_code": "dc", "user_code": "ABCD-1234", "verification_uri": "https://example/device", "interval": 0}))).mount(&s).await;
    Mock::given(method("POST"))
        .and(path("/login/oauth/access_token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"access_token": TOKEN})))
        .mount(&s)
        .await;
    let api = github(Some("repo"), true).await;
    let (base, uri, home) = (s.uri(), api.uri(), tempfile::tempdir().unwrap());
    let h = home.path().to_path_buf();
    blocking(move || {
        let mut c = cli(&h);
        c.env("PERUSAL_NO_KEYRING", "1")
            .env("PERUSAL_OAUTH_BASE", &base)
            .env("PERUSAL_API_BASE", &uri)
            .args([
                "--json",
                "auth",
                "login",
                "github.com",
                "--device",
                "--client-id",
                "cid",
            ]);
        let o = c.output().unwrap();
        let all = format!(
            "{}{}",
            String::from_utf8_lossy(&o.stdout),
            String::from_utf8_lossy(&o.stderr)
        );
        assert_eq!(o.status.code(), Some(0), "{all}");
        assert!(all.contains("ABCD-1234") && !all.contains(TOKEN));
        assert_eq!(
            std::fs::read_to_string(token_file(&h)).unwrap().trim(),
            TOKEN
        );
        let (code, v, _) = run(
            &h,
            "http://127.0.0.1:1",
            None,
            &["auth", "login", "gitlab.com", "--device"],
        );
        assert_eq!(
            (code, v["error"]["code"].as_str()),
            (2, Some("invalid_input"))
        );
    })
    .await;
}

#[tokio::test]
async fn doctor_reports_fixes_and_never_leaks() {
    let api = github(Some("repo"), true).await;
    Mock::given(method("GET"))
        .and(path("/"))
        .respond_with(ResponseTemplate::new(200))
        .mount(&api)
        .await;
    let (uri, home) = (api.uri(), tempfile::tempdir().unwrap());
    let h = home.path().to_path_buf();
    blocking(move || {
        run(
            &h,
            &uri,
            Some(TOKEN),
            &["auth", "login", "github.com", "--token-stdin"],
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(token_file(&h), std::fs::Permissions::from_mode(0o644))
                .unwrap();
        }
        let (code, v, _) = run(&h, &uri, None, &["doctor"]);
        assert_eq!(code, 0);
        let ids: Vec<&str> = v["data"]["checks"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c["id"].as_str().unwrap())
            .collect();
        for want in [
            "git",
            "database",
            "folders",
            "token-files",
            "host:github.com",
            "token:github.com",
            "agent:claude",
            "terminal",
        ] {
            assert!(ids.contains(&want), "{want} in {ids:?}");
        }
        #[cfg(unix)]
        {
            let tf = v["data"]["checks"]
                .as_array()
                .unwrap()
                .iter()
                .find(|c| c["id"] == "token-files")
                .unwrap();
            assert_eq!(tf["status"], "fail");
            let (_, v, _) = run(&h, &uri, None, &["doctor", "--fix"]);
            let tf = v["data"]["checks"]
                .as_array()
                .unwrap()
                .iter()
                .find(|c| c["id"] == "token-files")
                .unwrap();
            assert_eq!(
                (tf["status"].as_str(), tf["fixed"].as_bool()),
                (Some("ok"), Some(true))
            );
            let tok = v["data"]["checks"]
                .as_array()
                .unwrap()
                .iter()
                .find(|c| c["id"] == "token:github.com")
                .unwrap();
            assert_eq!(tok["status"], "ok");
        }
    })
    .await;
}
