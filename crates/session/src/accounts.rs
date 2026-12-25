//! Accounts: where a host's token lives, signing in and out, what a token can do, and the configured hosts.
//!
//! Tokens use the app's store (`token_store`: the OS keychain through `secret-tool`, else a 0600 file, never the database),
//! so signing in here signs the desktop app in and the other way round. `PERUSAL_TOKEN` stays the fallback for every host.
//! A token is never returned inside an error, a message or a row; only `resolve_token` hands it out, and only to code that sends it to its host.
use crate::{config_dir, load_settings, token_store, update_settings, Error, Result};
use perusal_app::settings::HostCfg;
use perusal_providers::auth::TokenStore;
use perusal_providers::{Kind, MrRef};
use std::time::Duration;

/// Where the token that will be used for a host comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenSource {
    Keychain,
    File,
    Env,
}

impl TokenSource {
    pub fn as_str(self) -> &'static str {
        match self {
            TokenSource::Keychain => "keychain",
            TokenSource::File => "file",
            TokenSource::Env => "env",
        }
    }
}

/// Where a stored token for `host` sits (a file token is moved into the keychain when one answers, which this reports as the keychain).
fn stored_source(host: &str) -> Option<TokenSource> {
    let s = token_store();
    s.get(host)?;
    Some(if s.files.get(host).is_some() {
        TokenSource::File
    } else {
        TokenSource::Keychain
    })
}

fn env_token() -> Option<String> {
    std::env::var("PERUSAL_TOKEN")
        .ok()
        .filter(|t| !t.is_empty())
}

/// Where the token for `host` comes from, without reading it out: the store first, then `PERUSAL_TOKEN`.
pub fn token_source(host: &str) -> Option<TokenSource> {
    stored_source(host).or_else(|| env_token().map(|_| TokenSource::Env))
}

/// The token for `host` and where it came from. Same order as `token_for`.
pub fn resolve_token(host: &str) -> Option<(String, TokenSource)> {
    let s = token_store();
    if let Some(t) = s.get(host) {
        let src = if s.files.get(host).is_some() {
            TokenSource::File
        } else {
            TokenSource::Keychain
        };
        return Some((t, src));
    }
    env_token().map(|t| (t, TokenSource::Env))
}

/// The command that signs in to `host`, for every "sign in first" hint. The token is piped in, never an argument.
pub fn login_hint(host: &str) -> String {
    format!("perusal-cli auth login {host} --token-stdin")
}

/// The error every command returns when it needs a token and there is none (exit 4, hint `auth login`).
pub fn no_token(host: &str) -> Error {
    Error::AuthRequired {
        host: host.into(),
        why: format!(
            "not signed in to {host}: no token in the keychain, the token files or PERUSAL_TOKEN"
        ),
    }
}

/// The error for a token that works but cannot do what the command needs.
pub fn weak_token(host: &str, kind: &str, have: &[String]) -> Error {
    Error::AuthRequired {
        host: host.into(),
        why: format!(
            "the token for {host} lacks the `{}` scope (it has: {})",
            needed_scope(kind),
            if have.is_empty() {
                "none".into()
            } else {
                have.join(", ")
            }
        ),
    }
}

/// The token for `host`, or the typed "sign in first" error. Later commands call this before any request that needs an account.
pub fn require_token(host: &str) -> Result<String> {
    resolve_token(host)
        .map(|(t, _)| t)
        .ok_or_else(|| no_token(host))
}

/// Saves a token the way the desktop app does. Returns where it went (keychain, or the 0600 file when no keychain answers).
pub fn store_token(host: &str, token: &str) -> Result<TokenSource> {
    let token = token.trim();
    if token.is_empty() {
        return Err(Error::InvalidInput("the token is empty".into()));
    }
    if token.chars().any(char::is_whitespace) {
        return Err(Error::InvalidInput(
            "the token contains spaces or line breaks: pass exactly one token".into(),
        ));
    }
    let s = token_store();
    s.set(host, token)
        .map_err(|e| Error::Internal(format!("cannot save the token for {host}: {e}")))?;
    Ok(if s.files.get(host).is_some() {
        TokenSource::File
    } else {
        TokenSource::Keychain
    })
}

/// Removes the stored token (keychain and file). Returns whether there was one. `PERUSAL_TOKEN` is not ours to remove.
pub fn forget_token(host: &str) -> bool {
    let had = stored_source(host).is_some();
    token_store().delete(host);
    had
}

/// The scope a token needs: GitHub `repo` (pull request write), GitLab `api`.
pub fn needed_scope(kind: &str) -> &'static str {
    if kind == "gitlab" {
        "api"
    } else {
        "repo"
    }
}

/// Whether the scopes a host reported are enough to review (read and write threads, submit). `repo` and `api` imply the rest.
pub fn scopes_enough(kind: &str, scopes: &[String]) -> bool {
    scopes.iter().any(|s| s == needed_scope(kind))
}

/// Where a personal access token with the right scopes is created.
pub fn token_page(host: &str, kind: &str) -> String {
    perusal_app::hosts::token_page(host, kind)
}

/// `https://host` or `host:port` to the bare host name the app stores. Rejects paths, spaces and empty input.
pub fn normalize_host(input: &str) -> Result<String> {
    let t = input.trim();
    let t = t
        .strip_prefix("https://")
        .or_else(|| t.strip_prefix("http://"))
        .unwrap_or(t)
        .trim_end_matches('/')
        .to_lowercase();
    let ok = !t.is_empty()
        && t.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':' | '_'))
        && !t.starts_with(['.', '-', ':'])
        && t.matches(':').count() <= 1;
    if ok {
        Ok(t)
    } else {
        Err(Error::InvalidInput(format!(
            "'{input}' is not a host name: use the bare name such as github.com or git.example.com:8443"
        )))
    }
}

pub fn kind_name(kind: &str) -> Result<&'static str> {
    match kind {
        "github" => Ok("github"),
        "gitlab" => Ok("gitlab"),
        other => Err(Error::InvalidInput(format!(
            "unknown provider kind '{other}': use github or gitlab"
        ))),
    }
}

/// The hosts the app offers (github.com and gitlab.com always, then the user's own).
pub fn hosts() -> Vec<HostCfg> {
    load_settings().hosts
}

/// Adds a host, or changes its kind when it exists. Returns whether it was new.
pub fn add_host(host: &str, kind: &str) -> Result<bool> {
    let host = normalize_host(host)?;
    let kind = kind_name(kind)?;
    let (_, new) = update_settings(|s| match s.hosts.iter_mut().find(|h| h.host == host) {
        Some(h) => {
            if h.kind != kind && is_builtin(&host) {
                return Err(Error::InvalidInput(format!(
                    "{host} is always a {} host",
                    h.kind
                )));
            }
            h.kind = kind.into();
            Ok(false)
        }
        None => {
            s.hosts.push(HostCfg {
                host: host.clone(),
                kind: kind.into(),
            });
            Ok(true)
        }
    })?;
    Ok(new)
}

pub fn is_builtin(host: &str) -> bool {
    perusal_app::settings::default_hosts()
        .iter()
        .any(|h| h.host == host)
}

/// Removes a configured host (its token stays until `forget_token`). The cloud hosts cannot be removed.
pub fn remove_host(host: &str) -> Result<()> {
    let host = normalize_host(host)?;
    if is_builtin(&host) {
        return Err(Error::InvalidInput(format!(
            "{host} is always available and cannot be removed"
        )));
    }
    update_settings(|s| {
        let before = s.hosts.len();
        s.hosts.retain(|h| h.host != host);
        if s.hosts.len() == before {
            return Err(Error::NotFound(format!("{host} is not a configured host")));
        }
        Ok(())
    })?;
    Ok(())
}

/// The kind of a configured host, or `None` when it is not configured.
pub fn host_kind(host: &str) -> Option<String> {
    hosts().into_iter().find(|h| h.host == host).map(|h| h.kind)
}

/// What the host told us about a token.
#[derive(Debug, Clone, PartialEq)]
pub struct Probe {
    pub user: String,
    /// `None` when the host does not report scopes (fine-grained and GitHub App tokens, GitLab OAuth tokens).
    pub scopes: Option<Vec<String>>,
}

impl Probe {
    /// `Some(false)` only when scopes are known and too narrow.
    pub fn enough(&self, kind: &str) -> Option<bool> {
        self.scopes.as_ref().map(|s| scopes_enough(kind, s))
    }
}

const TIMEOUT: Duration = Duration::from_secs(15);

fn api_base(host: &str, kind: &str) -> String {
    std::env::var("PERUSAL_API_BASE")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| {
            if kind == "gitlab" {
                perusal_providers::gitlab::GitLab::api_base(host)
            } else {
                perusal_providers::github::GitHub::api_base(host)
            }
        })
}

fn http() -> Result<reqwest::Client> {
    let ca = std::env::var_os("PERUSAL_CA_FILE").map(std::path::PathBuf::from);
    perusal_providers::auth::client(ca.as_deref()).map_err(Error::Internal)
}

/// Asks the host who the token belongs to and, when the host says, which scopes it has. Nothing is saved.
pub fn probe(host: &str, kind: &str, token: &str) -> Result<Probe> {
    let r = MrRef {
        kind: if kind == "gitlab" {
            Kind::GitLab
        } else {
            Kind::GitHub
        },
        host: host.into(),
        project: String::new(),
        number: 0,
    };
    let rt = crate::remote::rt()?;
    let p = crate::remote::provider(&r, token.to_string())?;
    let user = rt
        .block_on(async { tokio::time::timeout(TIMEOUT, p.current_user()).await })
        .map_err(|_| {
            Error::Offline(format!(
                "{host} did not answer within {} s",
                TIMEOUT.as_secs()
            ))
        })?
        .map_err(|e| {
            let m = perusal_providers::auth::redact(&e.to_string(), token);
            match Error::from_host(e, host) {
                Error::AuthRequired { host, .. } => Error::AuthRequired {
                    host: host.clone(),
                    why: format!("{host} rejected the token"),
                },
                Error::Offline(_) => Error::Offline(format!("cannot reach {host}: {m}")),
                other => other,
            }
        })?;
    let scopes = rt
        .block_on(async { tokio::time::timeout(TIMEOUT, scopes_of(host, kind, token)).await })
        .ok()
        .flatten();
    Ok(Probe { user, scopes })
}

async fn scopes_of(host: &str, kind: &str, token: &str) -> Option<Vec<String>> {
    let c = http().ok()?;
    let base = api_base(host, kind);
    if kind == "gitlab" {
        let v: serde_json::Value = c
            .get(format!("{base}/personal_access_tokens/self"))
            .header("PRIVATE-TOKEN", token)
            .send()
            .await
            .ok()?
            .error_for_status()
            .ok()?
            .json()
            .await
            .ok()?;
        Some(
            v["scopes"]
                .as_array()?
                .iter()
                .filter_map(|s| s.as_str().map(String::from))
                .collect(),
        )
    } else {
        let r = c
            .get(format!("{base}/user"))
            .bearer_auth(token)
            .header("accept", "application/vnd.github+json")
            .send()
            .await
            .ok()?;
        let h = r
            .headers()
            .get("x-oauth-scopes")?
            .to_str()
            .ok()?
            .to_string();
        header_scopes(&h)
    }
}

/// The scopes of an `X-OAuth-Scopes` header. An empty one says nothing: GitHub App user tokens send it although their
/// permissions can write, and a classic token without scopes sends it too. The host refuses a write it does not allow.
fn header_scopes(header: &str) -> Option<Vec<String>> {
    let scopes: Vec<String> = header
        .split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    (!scopes.is_empty()).then_some(scopes)
}

/// Runs the device flow. `show` receives the code and address to give the user; the call then waits for approval.
/// `PERUSAL_OAUTH_BASE` replaces `https://<host>` (tests and proxies).
pub fn device_login(
    host: &str,
    kind: &str,
    client_id: &str,
    show: &mut dyn FnMut(&str, &str),
) -> Result<String> {
    let gitlab = kind == "gitlab";
    let base = std::env::var("PERUSAL_OAUTH_BASE")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| format!("https://{host}"));
    let c = http()?;
    let rt = crate::remote::rt()?;
    let code = rt
        .block_on(perusal_providers::auth::device_start_for(
            &c, &base, client_id, gitlab,
        ))
        .map_err(|e| Error::HostRefused(format!("{host} refused the device flow: {e}")))?;
    show(&code.user_code, &code.verification_uri);
    let mut d = code.clone();
    d.interval = code.interval.saturating_mul(1000);
    rt.block_on(perusal_providers::auth::device_poll_for(
        &c, &base, client_id, &d, 120, gitlab,
    ))
    .map_err(|e| Error::HostRefused(format!("device sign-in to {host} failed: {e}")))
}

/// The OAuth client id for the device flow: the one given, else the one in settings.
pub fn client_id_for(host: &str, given: Option<&str>) -> Option<String> {
    given
        .map(String::from)
        .or_else(|| load_settings().oauth_client_ids.get(host).cloned())
        .filter(|s| !s.is_empty())
}

/// The token of the `gh` / `glab` login for `host`.
pub fn import_cli(host: &str, kind: &str) -> Result<String> {
    crate::import_cli_token(host, kind)
}

/// Every `gh` / `glab` login as (host, kind, token).
pub fn import_all_cli() -> Vec<(String, String, String)> {
    crate::import_all_cli()
}

/// Whether a helper program (`gh`, `glab`) can be found.
pub fn program_installed(name: &str) -> bool {
    perusal_agents::find_program(name).is_some()
}

/// Opens a token page in the browser.
pub fn open_page(url: &str) -> Result<()> {
    crate::open_url(url)
}

/// The folder the token files live in (for `doctor` and the guide).
pub fn token_dir() -> std::path::PathBuf {
    config_dir().join("tokens")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hosts_are_normalised_and_junk_is_rejected() {
        assert_eq!(
            normalize_host(" https://Git.Corp:8443/ ").unwrap(),
            "git.corp:8443"
        );
        assert_eq!(normalize_host("github.com").unwrap(), "github.com");
        for bad in ["", "a b", "x/y", "https://h/path", "a:b:c", "-x"] {
            assert!(normalize_host(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn scopes_decide_whether_a_token_is_enough() {
        let s = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(scopes_enough("github", &s(&["repo", "read:org"])));
        assert!(!scopes_enough("github", &s(&["public_repo"])));
        assert!(scopes_enough("gitlab", &s(&["api"])));
        assert!(!scopes_enough("gitlab", &s(&["read_api"])));
        let p = Probe {
            user: "u".into(),
            scopes: None,
        };
        assert_eq!(p.enough("github"), None);
    }

    #[test]
    fn an_empty_scopes_header_says_nothing() {
        assert_eq!(header_scopes(""), None);
        assert_eq!(header_scopes(" , "), None);
        assert_eq!(
            header_scopes("repo, read:org").unwrap(),
            ["repo", "read:org"]
        );
    }

    #[test]
    fn the_sign_in_errors_never_contain_a_token() {
        let e = weak_token("h", "github", &["read:user".into()]).to_string();
        assert!(e.contains("repo") && e.contains("read:user"));
        assert!(matches!(no_token("h"), Error::AuthRequired { .. }));
    }

    #[test]
    fn kinds_are_checked() {
        assert!(kind_name("github").is_ok() && kind_name("gitlab").is_ok());
        assert!(kind_name("gitea").is_err());
    }

    #[test]
    fn empty_and_multiline_tokens_are_refused_before_saving() {
        assert!(store_token("h", "  ").is_err());
        assert!(store_token("h", "a b").is_err());
    }
}
