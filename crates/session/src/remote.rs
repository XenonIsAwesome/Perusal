//! Talking to the host: submit, thread actions, remote state, listings, accounts and sign-in.
use crate::{db_path, token_for, Error, Result};
use perusal_app::settings::HostCfg;
use perusal_core::store::Store;
use perusal_providers::{
    github::GitHub, gitlab::GitLab, Ci, Kind, MrRef, Provider, RemoteMr, Role, StateFilter, Thread,
};
use std::path::{Path, PathBuf};

pub(crate) fn provider(r: &MrRef, token: String) -> Result<Box<dyn Provider>> {
    let ca = std::env::var_os("PERUSAL_CA_FILE").map(PathBuf::from);
    let http = perusal_providers::auth::client(ca.as_deref()).map_err(Error::Internal)?;
    let over = std::env::var("PERUSAL_API_BASE")
        .ok()
        .filter(|s| !s.is_empty());
    Ok(match r.kind {
        Kind::GitHub => Box::new(GitHub {
            http,
            api: over.unwrap_or_else(|| GitHub::api_base(&r.host)),
            token,
        }),
        Kind::GitLab => Box::new(GitLab {
            http,
            api: over.unwrap_or_else(|| GitLab::api_base(&r.host)),
            token,
        }),
    })
}
pub(crate) fn rt() -> Result<tokio::runtime::Runtime> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| Error::Internal(e.to_string()))
}

pub fn canonical(r: &MrRef) -> String {
    match r.kind {
        Kind::GitHub => format!("https://{}/{}/pull/{}", r.host, r.project, r.number),
        Kind::GitLab => format!(
            "https://{}/{}/-/merge_requests/{}",
            r.host, r.project, r.number
        ),
    }
}

/// `open`, `merged` or `closed` from whatever word the host used.
pub fn norm_state(s: &str) -> String {
    match s {
        "opened" | "open" => "open".into(),
        "merged" => "merged".into(),
        _ => "closed".into(),
    }
}

fn no_token(host: &str) -> Error {
    Error::AuthRequired {
        host: host.into(),
        why: format!("No access token for {host}. Open the review from Home to enter one."),
    }
}
fn rejected(host: &str) -> Error {
    Error::AuthRequired {
        host: host.into(),
        why: format!("{host} rejected the token. Enter a new one from Home."),
    }
}
/// The same failure class with a different message.
fn reword(e: Error, message: String) -> Error {
    match e {
        Error::AuthRequired { host, .. } => Error::AuthRequired { host, why: message },
        Error::NotFound(_) => Error::NotFound(message),
        Error::Offline(_) => Error::Offline(message),
        Error::RateLimited { retry_after, .. } => Error::RateLimited {
            retry_after,
            message,
        },
        Error::HeadMoved(_) => Error::HeadMoved(message),
        Error::HostRefused(_) => Error::HostRefused(message),
        Error::ApprovalRefused(_) => Error::ApprovalRefused(message),
        Error::InvalidInput(_) => Error::InvalidInput(message),
        Error::Internal(_) => Error::Internal(message),
    }
}

/// What `host` speaks: the kind it was configured with (a self-hosted GitLab need not say so in its name), else guessed.
fn host_kind_in(hosts: &[HostCfg], host: &str) -> Kind {
    if perusal_app::hosts::kind_of(hosts, host) == "gitlab" {
        Kind::GitLab
    } else {
        Kind::GitHub
    }
}

/// Open MRs of `host/project` (for the browse list): (number, title, url).
pub fn list_remote(target: &str) -> Result<Vec<(u64, String, String)>> {
    let t = target
        .trim()
        .trim_start_matches("https://")
        .trim_end_matches('/');
    let (host, project) = t.split_once('/').ok_or_else(|| {
        Error::InvalidInput("use the form host/owner/repo, e.g. github.com/rust-lang/rust".into())
    })?;
    let r = MrRef {
        kind: host_kind_in(&crate::accounts::hosts(), host),
        host: host.into(),
        project: project.into(),
        number: 0,
    };
    let token = token_for(host).unwrap_or_default();
    let p = provider(&r, token)?;
    let list = rt()?
        .block_on(p.list_open(project))
        .map_err(|e| Error::from_host(e, host))?;
    Ok(list
        .into_iter()
        .map(|(n, title)| {
            let mut rr = r.clone();
            rr.number = n;
            (n, title, canonical(&rr))
        })
        .collect())
}

/// Makes pasted URLs forgiving: trims whitespace and quotes, adds https:// when no scheme is given.
pub fn normalize_url_input(s: &str) -> String {
    let t = s
        .trim()
        .trim_matches(|c| c == '"' || c == '\'' || c == '<' || c == '>')
        .trim();
    if t.contains("://") {
        t.to_string()
    } else if t.is_empty() {
        String::new()
    } else {
        format!("https://{t}")
    }
}

/// Posts a finished review to the host (all comments in one call where the host allows). Blocking.
pub fn submit_review(mr: &MrRef, sub: &perusal_providers::Submission) -> Result<()> {
    let token = token_for(&mr.host).ok_or_else(|| no_token(&mr.host))?;
    let p = provider(mr, token)?;
    rt()?.block_on(p.submit(mr, sub)).map_err(|e| match e {
        perusal_providers::Error::Unauthorized => rejected(&mr.host),
        perusal_providers::Error::Unsupported(w) => Error::HostRefused(format!(
            "{} does not support: {w}. Choose another verdict.",
            mr.host
        )),
        other => {
            let msg = perusal_providers::explain_submit_error(&mr.kind, sub.verdict, &other);
            if mr.kind == Kind::GitLab && perusal_providers::is_approval_step(&other) {
                return Error::ApprovalRefused(msg);
            }
            reword(Error::from_host(other, &mr.host), msg)
        }
    })
}

// ---- remote state, listing, accounts
pub struct RemoteState {
    pub info: perusal_providers::MrInfo,
    pub ci: Ci,
    pub threads: Vec<Thread>,
    /// login of the signed-in user (to know which comments are editable)
    pub me: Option<String>,
}

/// A change to an existing thread or to the reviewer list; these go to the host immediately, outside the pending review.
#[derive(Clone, Debug)]
pub enum HostAct {
    Reply {
        thread: String,
        body: String,
    },
    Resolve {
        thread: String,
        resolved: bool,
    },
    React {
        thread: String,
        comment: String,
        emoji: String,
    },
    Unreact {
        thread: String,
        comment: String,
        emoji: String,
    },
    Edit {
        thread: String,
        comment: String,
        body: String,
    },
    Delete {
        thread: String,
        comment: String,
    },
    RequestReview(Vec<String>),
}
/// The reaction used by the quick 👍 button on each host.
pub fn thumbs_up(kind: Kind) -> &'static str {
    match kind {
        Kind::GitHub => "+1",
        Kind::GitLab => "thumbsup",
    }
}

/// Which of `ids` you have 👍-ed on the host.
pub fn fetch_likes(mr: &MrRef, ids: &[String]) -> Result<std::collections::HashSet<String>> {
    let token = token_for(&mr.host).ok_or_else(|| no_token(&mr.host))?;
    let p = provider(mr, token)?;
    rt()?
        .block_on(p.my_reactions(mr, ids, thumbs_up(mr.kind)))
        .map(|v| v.into_iter().collect())
        .map_err(|e| Error::from_host(e, &mr.host))
}

pub fn host_action(mr: &MrRef, a: HostAct) -> Result<()> {
    let token = token_for(&mr.host).ok_or_else(|| no_token(&mr.host))?;
    let p = provider(mr, token)?;
    let rt = rt()?;
    let r = match a {
        HostAct::Reply { thread, body } => rt.block_on(p.reply(mr, &thread, &body)),
        HostAct::Resolve { thread, resolved } => rt.block_on(p.resolve(mr, &thread, resolved)),
        HostAct::React {
            thread,
            comment,
            emoji,
        } => rt.block_on(p.react(mr, &thread, &comment, &emoji)),
        HostAct::Unreact {
            thread,
            comment,
            emoji,
        } => rt.block_on(p.unreact(mr, &thread, &comment, &emoji)),
        HostAct::Edit {
            thread,
            comment,
            body,
        } => rt.block_on(p.edit_comment(mr, &thread, &comment, &body)),
        HostAct::Delete { thread, comment } => rt.block_on(p.delete_comment(mr, &thread, &comment)),
        HostAct::RequestReview(users) => rt.block_on(p.request_review(mr, &users)),
    };
    r.map_err(|e| match e {
        perusal_providers::Error::Unauthorized => rejected(&mr.host),
        other => {
            let msg = other.to_string();
            reword(Error::from_host(other, &mr.host), msg)
        }
    })
}

pub fn fetch_remote_state(mr: &MrRef) -> Result<RemoteState> {
    let token = token_for(&mr.host).unwrap_or_default();
    let p = provider(mr, token)?;
    let rt = rt()?;
    let info = rt.block_on(p.mr_info(mr)).map_err(|e| {
        let msg = e.to_string();
        reword(Error::from_host(e, &mr.host), msg)
    })?;
    let ci = rt.block_on(p.ci(mr, &info.head_sha)).unwrap_or(Ci::None);
    let threads = rt.block_on(p.threads(mr)).unwrap_or_default();
    let me = if mr.host.is_empty() {
        None
    } else {
        rt.block_on(p.current_user()).ok().filter(|u| !u.is_empty())
    };
    if let Some(o) = crate::observe::observer() {
        o.learn_info(&mr.kind, &mr.host, &info);
        o.learn_threads(&mr.kind, &mr.host, &threads);
        if let Some(u) = &me {
            o.set_me(&mr.host, u);
        }
    }
    Ok(RemoteState {
        info,
        ci,
        threads,
        me,
    })
}
pub fn ci_label(c: &Ci) -> &'static str {
    match c {
        Ci::None => "none",
        Ci::Pending => "pending",
        Ci::Running => "running",
        Ci::Passed => "passed",
        Ci::Failed => "failed",
        Ci::Canceled => "canceled",
    }
}

/// Requests, per-host errors, and the signed-in login per host.
pub type MineResult = (
    Vec<RemoteMr>,
    Vec<(String, String)>,
    std::collections::HashMap<String, String>,
);
/// The user's reviews across every host they are signed in to. Hosts without a token are skipped; failures are reported per host.
/// Also returns the signed-in login per host (for the "Me" choices). GitHub pull requests have no dependable reviewer list here, so the
/// "reviewer" toggle lists every pull request in repositories you can review in, same as the default.
pub fn fetch_my_reviews(hosts: &[HostCfg], role: Role, state: StateFilter) -> MineResult {
    let (mut all, mut errs, mut mes) = (vec![], vec![], std::collections::HashMap::new());
    let Ok(rt) = rt() else {
        return (all, errs, mes);
    };
    for h in hosts {
        let Some(token) = token_for(&h.host) else {
            continue;
        };
        let kind = if h.kind == "gitlab" {
            Kind::GitLab
        } else {
            Kind::GitHub
        };
        let is_gh = kind == Kind::GitHub;
        let r = MrRef {
            kind,
            host: h.host.clone(),
            project: String::new(),
            number: 0,
        };
        let p = match provider(&r, token) {
            Ok(p) => p,
            Err(e) => {
                errs.push((h.host.clone(), e.to_string()));
                continue;
            }
        };
        if let Ok(u) = rt.block_on(p.current_user()) {
            if !u.is_empty() {
                if let Some(o) = crate::observe::observer() {
                    o.set_me(&h.host, &u);
                }
                mes.insert(h.host.clone(), u);
            }
        }
        let role = if is_gh && role == Role::ReviewRequested {
            Role::Reviewable
        } else {
            role
        };
        match rt.block_on(p.my_reviews(&h.host, role, state)) {
            Ok(mut l) => all.append(&mut l),
            Err(e) => errs.push((h.host.clone(), e.to_string())),
        }
    }
    all.sort_by(|a, b| b.updated.cmp(&a.updated));
    if let Some(o) = crate::observe::observer() {
        o.learn_mrs(&all);
    }
    (all, errs, mes)
}

/// Asks each host for the current state of the remote reviews on the Recent page and stores any change. Rows are (review id, canonical URL).
/// Hosts without a token and unreachable hosts are skipped. Returns how many rows changed.
pub fn refresh_mr_states(rows: Vec<(i64, String)>) -> usize {
    let work: Vec<Vec<(i64, String)>> = {
        let mut w: Vec<Vec<(i64, String)>> = vec![vec![]; 6];
        for (i, r) in rows.into_iter().enumerate() {
            w[i % 6].push(r);
        }
        w
    };
    let found: Vec<(i64, String)> = std::thread::scope(|sc| {
        let hs: Vec<_> = work
            .iter()
            .map(|part| {
                sc.spawn(move || {
                    let Ok(rt) = rt() else { return vec![] };
                    part.iter()
                        .filter_map(|(id, url)| {
                            let r = perusal_providers::parse_mr_url(url).ok()?;
                            let p = provider(&r, token_for(&r.host).unwrap_or_default()).ok()?;
                            let info = rt.block_on(p.mr_info(&r)).ok()?;
                            Some((*id, norm_state(&info.state)))
                        })
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        hs.into_iter()
            .flat_map(|h| h.join().unwrap_or_default())
            .collect()
    });
    let Ok(store) = Store::open(&db_path()) else {
        return 0;
    };
    let before: std::collections::HashMap<i64, String> = store
        .recent_rows()
        .unwrap_or_default()
        .into_iter()
        .map(|r| (r.id, r.mr_state))
        .collect();
    found
        .into_iter()
        .filter(|(id, st)| before.get(id) != Some(st) && store.set_mr_state(*id, st).is_ok())
        .count()
}

/// Signed-in user for a host (validates the token).
pub fn account_user(host: &str, kind: &str) -> Result<String> {
    let token = token_for(host).ok_or_else(|| Error::AuthRequired {
        host: host.into(),
        why: "not signed in".into(),
    })?;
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
    rt()?
        .block_on(provider(&r, token)?.current_user())
        .map_err(|e| {
            let msg = e.to_string();
            reword(Error::from_host(e, host), msg)
        })
}

/// Reads a token from the `gh` / `glab` CLI login, if installed and logged in.
pub fn import_cli_token(host: &str, kind: &str) -> Result<String> {
    let (prog, args): (&str, Vec<&str>) = if kind == "gitlab" {
        (
            "glab",
            vec!["auth", "status", "--show-token", "--hostname", host],
        )
    } else {
        ("gh", vec!["auth", "token", "--hostname", host])
    };
    let o = std::process::Command::new(prog)
        .args(&args)
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|_| Error::NotFound(format!("`{prog}` is not installed")))?;
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    );
    let tok = if kind == "gitlab" {
        perusal_app::hosts::token_from_glab(&text)
    } else {
        Some(String::from_utf8_lossy(&o.stdout).trim().to_string())
            .filter(|t| !t.is_empty() && o.status.success())
    };
    tok.ok_or_else(|| Error::AuthRequired {
        host: host.into(),
        why: format!("`{prog}` has no login for {host}. Run `{prog} auth login` first."),
    })
}

/// Imports every login the `gh` and `glab` CLIs know about, including GitHub Enterprise and self-hosted GitLab.
/// Returns (host, kind, token) for each login whose token could be read.
pub fn import_all_cli() -> Vec<(String, String, String)> {
    let mut out = vec![];
    for (prog, kind, args) in [
        ("gh", "github", vec!["auth", "status"]),
        ("glab", "gitlab", vec!["auth", "status"]),
    ] {
        let Ok(o) = std::process::Command::new(prog)
            .args(&args)
            .stdin(std::process::Stdio::null())
            .output()
        else {
            continue;
        };
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&o.stdout),
            String::from_utf8_lossy(&o.stderr)
        );
        for host in perusal_app::hosts::hosts_from_status(&text) {
            if let Ok(tok) = import_cli_token(&host, kind) {
                out.push((host, kind.to_string(), tok));
            }
        }
    }
    out
}

pub fn device_start(
    host: &str,
    client_id: &str,
    gitlab: bool,
) -> Result<perusal_providers::auth::DeviceCode> {
    let base = format!("https://{host}");
    let c = perusal_providers::auth::client(None).map_err(Error::Internal)?;
    rt()?
        .block_on(perusal_providers::auth::device_start_for(
            &c, &base, client_id, gitlab,
        ))
        .map_err(Error::Internal)
}
/// Waits for the user to approve the device code (up to ~10 minutes) and returns the token.
pub fn device_wait(
    host: &str,
    client_id: &str,
    d: &perusal_providers::auth::DeviceCode,
    gitlab: bool,
) -> Result<String> {
    let base = format!("https://{host}");
    let c = perusal_providers::auth::client(None).map_err(Error::Internal)?;
    let mut dd = d.clone();
    dd.interval = d.interval.max(5) * 1000;
    rt()?
        .block_on(perusal_providers::auth::device_poll_for(
            &c, &base, client_id, &dd, 120, gitlab,
        ))
        .map_err(Error::Internal)
}

/// Finds the open MR/PR for a local branch on its origin host, if the user is signed in there (or the repo is public).
pub fn find_mr_for_branch(repo: &Path, branch: &str, hosts: &[HostCfg]) -> Option<(MrRef, String)> {
    let url = perusal_gitops::git(repo, &["remote", "get-url", "origin"]).ok()?;
    let (host, project) = perusal_app::hosts::parse_remote(&url)?;
    let kind = if perusal_app::hosts::kind_of(hosts, &host) == "gitlab" {
        Kind::GitLab
    } else {
        Kind::GitHub
    };
    let r = MrRef {
        kind,
        host: host.clone(),
        project: project.clone(),
        number: 0,
    };
    let p = provider(&r, token_for(&host).unwrap_or_default()).ok()?;
    let n = rt()
        .ok()?
        .block_on(p.find_for_branch(&project, branch))
        .ok()??;
    let web = match kind {
        Kind::GitHub => format!("https://{host}/{project}/pull/{n}"),
        Kind::GitLab => format!("https://{host}/{project}/-/merge_requests/{n}"),
    };
    Some((MrRef { number: n, ..r }, web))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn url_input_is_forgiving() {
        assert_eq!(
            normalize_url_input("  github.com/o/r/pull/1 \n"),
            "https://github.com/o/r/pull/1"
        );
        assert_eq!(
            normalize_url_input("<https://gitlab.com/a/b/-/merge_requests/2>"),
            "https://gitlab.com/a/b/-/merge_requests/2"
        );
        assert_eq!(normalize_url_input("http://x/y"), "http://x/y");
        assert_eq!(normalize_url_input("   "), "");
    }
    #[test]
    fn states_are_normalised() {
        assert_eq!(norm_state("opened"), "open");
        assert_eq!(norm_state("merged"), "merged");
        assert_eq!(norm_state("locked"), "closed");
    }
    #[test]
    fn a_configured_host_keeps_its_kind_when_browsing() {
        let hosts = [HostCfg {
            host: "code.example.com:8929".into(),
            kind: "gitlab".into(),
        }];
        assert_eq!(host_kind_in(&hosts, "code.example.com:8929"), Kind::GitLab);
        assert_eq!(host_kind_in(&hosts, "github.example.com"), Kind::GitHub);
        assert_eq!(host_kind_in(&[], "gitlab.example.com"), Kind::GitLab);
    }
    #[test]
    fn list_remote_rejects_a_bare_host() {
        assert_eq!(
            list_remote("github.com").unwrap_err().kind(),
            crate::ErrorKind::InvalidInput
        );
    }
}
