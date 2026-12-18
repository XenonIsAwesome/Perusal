//! Environment checks behind `perusal-cli doctor`: each returns a [`Check`] and none prints. `fix` repairs only what is safe
//! (creating folders, tightening permissions on token files); it never installs, deletes or rewrites user data.
use crate::accounts::{self, TokenSource};
use std::path::{Path, PathBuf};
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Ok,
    /// Works, but something is missing that limits a feature.
    Warn,
    Fail,
    /// Not checked (offline, or nothing to check).
    Skipped,
}

impl Status {
    pub fn as_str(self) -> &'static str {
        match self {
            Status::Ok => "ok",
            Status::Warn => "warn",
            Status::Fail => "fail",
            Status::Skipped => "skipped",
        }
    }
}

#[derive(Debug, Clone)]
pub struct Check {
    /// Stable id: `git`, `database`, `folders`, `tokens-files`, `host:<name>`, `token:<name>`, `agent:<name>`, `ca`, `keychain`.
    pub id: String,
    pub status: Status,
    pub summary: String,
    /// What to run or change when the check is not ok.
    pub fix: Option<String>,
    /// `--fix` repaired it.
    pub fixed: bool,
}

impl Check {
    fn new(id: impl Into<String>, status: Status, summary: impl Into<String>) -> Check {
        Check {
            id: id.into(),
            status,
            summary: summary.into(),
            fix: None,
            fixed: false,
        }
    }
    fn fix(mut self, f: impl Into<String>) -> Check {
        self.fix = Some(f.into());
        self
    }
}

pub fn git() -> Check {
    match std::process::Command::new("git").arg("--version").output() {
        Ok(o) if o.status.success() => Check::new(
            "git",
            Status::Ok,
            String::from_utf8_lossy(&o.stdout).trim().to_string(),
        ),
        _ => Check::new("git", Status::Fail, "git is not installed or not on PATH")
            .fix("install git (reviews read diffs with it)"),
    }
}

fn writable(dir: &Path) -> bool {
    let probe = dir.join(format!(".perusal-write-test-{}", std::process::id()));
    let ok = std::fs::write(&probe, b"").is_ok();
    let _ = std::fs::remove_file(probe);
    ok
}

/// The database file: its folder exists and is writable, and it opens (SQLite creates it on first use).
pub fn database(path: &Path, fix: bool) -> Check {
    let id = "database";
    let dir = path
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));
    let mut made = false;
    if !dir.is_dir() && fix && std::fs::create_dir_all(&dir).is_ok() {
        made = true;
    }
    if !dir.is_dir() {
        return Check::new(
            id,
            Status::Fail,
            format!("the folder of {} does not exist", path.display()),
        )
        .fix("perusal-cli doctor --fix creates it, or point --db / PERUSAL_DB somewhere else");
    }
    if !writable(&dir) {
        return Check::new(
            id,
            Status::Fail,
            format!("{} is not writable", dir.display()),
        )
        .fix("make the folder writable or use --db / PERUSAL_DB");
    }
    match perusal_core::store::Store::open(&path.display().to_string()) {
        Ok(_) => {
            let mut c = Check::new(id, Status::Ok, format!("{} (writable)", path.display()));
            c.fixed = made;
            c
        }
        Err(e) => Check::new(
            id,
            Status::Fail,
            format!("cannot open {}: {e}", path.display()),
        )
        .fix("move the file away if it is damaged; reviews are in it, so copy it first"),
    }
}

/// The data folder and the folders under it the app and the CLI write to.
pub fn folders(data: &Path, fix: bool) -> Check {
    let wanted = [
        data.to_path_buf(),
        data.join("cache"),
        data.join("snapshots"),
        data.join("exports"),
    ];
    let mut missing = vec![];
    let mut made = 0;
    for d in &wanted {
        if d.is_dir() {
            continue;
        }
        // they are created on first use, so a missing one is only worth fixing for the data folder itself
        if fix && std::fs::create_dir_all(d).is_ok() {
            made += 1;
        } else if d == data {
            missing.push(d.display().to_string());
        }
    }
    if !missing.is_empty() {
        return Check::new(
            "folders",
            Status::Fail,
            format!("missing {}", missing.join(", ")),
        )
        .fix("perusal-cli doctor --fix creates it");
    }
    if !writable(data) {
        return Check::new(
            "folders",
            Status::Fail,
            format!("{} is not writable", data.display()),
        )
        .fix("make the folder writable or set PERUSAL_HOME");
    }
    let mut c = Check::new(
        "folders",
        Status::Ok,
        format!(
            "data folder {} (cache, snapshots, exports are created on use)",
            data.display()
        ),
    );
    c.fixed = made > 0;
    c
}

/// Token files must be readable by the owner only.
pub fn token_files(fix: bool) -> Check {
    let dir = accounts::token_dir();
    let Ok(rd) = std::fs::read_dir(&dir) else {
        return Check::new(
            "token-files",
            Status::Ok,
            "no token files (tokens are in the keychain or not saved)",
        );
    };
    let mut loose = vec![];
    let mut n = 0;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        for e in rd.flatten() {
            n += 1;
            let mode = e
                .metadata()
                .map(|m| m.permissions().mode() & 0o777)
                .unwrap_or(0o600);
            if mode & 0o077 != 0 {
                loose.push(e.path());
            }
        }
        if !loose.is_empty() && fix {
            loose.retain(|p| {
                std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o600)).is_err()
            });
            if loose.is_empty() {
                let mut c = Check::new(
                    "token-files",
                    Status::Ok,
                    format!("{n} token file(s), permissions tightened to 0600"),
                );
                c.fixed = true;
                return c;
            }
        }
    }
    #[cfg(not(unix))]
    {
        n = rd.count();
    }
    if loose.is_empty() {
        Check::new(
            "token-files",
            Status::Ok,
            format!("{n} token file(s), mode 0600"),
        )
    } else {
        Check::new(
            "token-files",
            Status::Fail,
            format!("{} token file(s) readable by other users", loose.len()),
        )
        .fix("perusal-cli doctor --fix (chmod 0600)")
    }
}

pub fn keychain() -> Check {
    let s = crate::token_store();
    if s.has_keychain() {
        Check::new(
            "keychain",
            Status::Ok,
            "secret-tool found: tokens go to the OS keychain",
        )
    } else {
        Check::new(
            "keychain",
            Status::Warn,
            "no secret-tool (or PERUSAL_NO_KEYRING is set): tokens are kept in 0600 files",
        )
        .fix("install libsecret-tools to use the keychain")
    }
}

/// `PERUSAL_CA_FILE` for self-hosted hosts behind a private CA.
pub fn ca_file() -> Option<Check> {
    let p = std::env::var_os("PERUSAL_CA_FILE").filter(|v| !v.is_empty())?;
    let p = PathBuf::from(p);
    Some(match perusal_providers::auth::client(Some(&p)) {
        Ok(_) => Check::new(
            "ca",
            Status::Ok,
            format!("PERUSAL_CA_FILE {} is a readable certificate", p.display()),
        ),
        Err(e) => Check::new(
            "ca",
            Status::Fail,
            format!("PERUSAL_CA_FILE {}: {e}", p.display()),
        )
        .fix("point PERUSAL_CA_FILE at a PEM file with the host's CA certificate"),
    })
}

/// An agent CLI the AI commands can launch. `claude`, `gemini`, `codex`, `opencode`.
pub fn agents() -> Vec<Check> {
    perusal_app::settings::AGENTS
        .iter()
        .map(|(key, label)| match perusal_agents::find_program(key) {
            Some(p) => Check::new(
                format!("agent:{key}"),
                Status::Ok,
                format!("{label}: {}", p.display()),
            ),
            None => Check::new(
                format!("agent:{key}"),
                Status::Skipped,
                format!("{label}: not installed"),
            ),
        })
        .collect()
}

/// Unauthenticated reachability: any HTTP answer counts, a network or TLS failure does not.
pub fn host_reachable(host: &str, kind: &str) -> Check {
    let id = format!("host:{host}");
    let base = std::env::var("PERUSAL_API_BASE")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| {
            if kind == "gitlab" {
                perusal_providers::gitlab::GitLab::api_base(host)
            } else {
                perusal_providers::github::GitHub::api_base(host)
            }
        });
    let ca = std::env::var_os("PERUSAL_CA_FILE").map(PathBuf::from);
    let client = match perusal_providers::auth::client(ca.as_deref()) {
        Ok(c) => c,
        Err(e) => return Check::new(id, Status::Fail, e).fix("check PERUSAL_CA_FILE"),
    };
    let Ok(rt) = crate::remote::rt() else {
        return Check::new(id, Status::Skipped, "no async runtime");
    };
    let r = rt.block_on(async {
        tokio::time::timeout(Duration::from_secs(8), client.get(&base).send()).await
    });
    match r {
        Ok(Ok(resp)) => Check::new(
            id,
            Status::Ok,
            format!("{base} answers (http {})", resp.status().as_u16()),
        ),
        Ok(Err(e)) => {
            let tls = format!("{e:?}").to_lowercase().contains("certificate");
            let c = Check::new(
                id,
                Status::Fail,
                format!("cannot reach {base}: {}", e.without_url()),
            );
            c.fix(if tls {
                "a private CA? set PERUSAL_CA_FILE to its PEM file"
            } else {
                "check the host name (perusal-cli host list) and your network"
            })
        }
        Err(_) => Check::new(
            id,
            Status::Fail,
            format!("{base} did not answer within 8 s"),
        )
        .fix("check your network or proxy"),
    }
}

/// Whether the saved token for a host works and is wide enough. Hosts without a token are `skipped`, not failures.
pub fn token_valid(host: &str, kind: &str) -> Check {
    let id = format!("token:{host}");
    let Some((token, src)) = accounts::resolve_token(host) else {
        return Check::new(id, Status::Skipped, "not signed in")
            .fix(format!("perusal-cli auth login {host} --token-stdin"));
    };
    let src = match src {
        TokenSource::Keychain => "keychain",
        TokenSource::File => "file",
        TokenSource::Env => "PERUSAL_TOKEN",
    };
    match accounts::probe(host, kind, &token) {
        Ok(p) => match p.enough(kind) {
            Some(false) => Check::new(
                id,
                Status::Fail,
                format!(
                    "{} via {src}, but the token lacks the `{}` scope",
                    p.user,
                    accounts::needed_scope(kind)
                ),
            )
            .fix(format!(
                "create a new token: perusal-cli auth token-page {host}"
            )),
            _ => Check::new(id, Status::Ok, format!("{} via {src}", p.user)),
        },
        Err(crate::Error::AuthRequired { .. }) => Check::new(
            id,
            Status::Fail,
            format!("the token from {src} was rejected"),
        )
        .fix(format!("perusal-cli auth login {host} --token-stdin")),
        Err(e) => Check::new(id, Status::Warn, format!("could not verify: {e}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_database_folder_is_created_only_with_fix() {
        let t = tempfile::tempdir().unwrap();
        let db = t.path().join("a/b/perusal.sqlite");
        assert_eq!(database(&db, false).status, Status::Fail);
        let c = database(&db, true);
        assert_eq!((c.status, c.fixed), (Status::Ok, true));
        assert!(db.exists());
    }

    #[test]
    fn data_folders_are_reported_and_created() {
        let t = tempfile::tempdir().unwrap();
        let d = t.path().join("data");
        assert_eq!(folders(&d, false).status, Status::Fail);
        let c = folders(&d, true);
        assert_eq!((c.status, c.fixed), (Status::Ok, true));
        assert!(d.join("snapshots").is_dir());
    }

    #[test]
    fn agents_cover_every_known_cli() {
        let ids: Vec<_> = agents().into_iter().map(|c| c.id).collect();
        assert_eq!(
            ids,
            [
                "agent:claude",
                "agent:gemini",
                "agent:codex",
                "agent:opencode"
            ]
        );
    }
}
