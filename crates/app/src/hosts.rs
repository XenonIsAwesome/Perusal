//! Pure helpers about git hosts: parsing remotes, guessing a host's kind, reading CLI login output.
use crate::settings::HostCfg;

/// (host, project) from a git remote URL: https, ssh:// and scp-style (git@host:owner/repo.git). An http(s) port is kept
/// (it is the port of the web and API too, as on a self-hosted `localhost:8929`); the default one and SSH ports are not.
pub fn parse_remote(url: &str) -> Option<(String, String)> {
    let u = url.trim();
    let (host, path, web) = if let Some(rest) = u.strip_prefix("git@") {
        let (host, path) = rest.split_once(':')?;
        (host, path, None)
    } else {
        let (scheme, r) = u.split_once("://")?;
        let default_port = match scheme {
            "https" => Some(":443"),
            "http" => Some(":80"),
            "ssh" | "git" => None,
            _ => return None,
        };
        let r = r.split_once('@').map(|x| x.1).unwrap_or(r);
        let (host, path) = r.split_once('/')?;
        (host, path, default_port)
    };
    let host = match web {
        Some(default) => host.strip_suffix(default).unwrap_or(host),
        None => host.split(':').next()?,
    }
    .to_lowercase();
    let project = path.trim_matches('/').trim_end_matches(".git").to_string();
    (!host.is_empty() && project.contains('/')).then_some((host, project))
}

/// "github" or "gitlab" for a host: configured kind first, else guessed from the name.
pub fn kind_of(hosts: &[HostCfg], host: &str) -> &'static str {
    match hosts
        .iter()
        .find(|h| h.host == host)
        .map(|h| h.kind.as_str())
    {
        Some("gitlab") => "gitlab",
        Some(_) => "github",
        None => {
            if host.contains("gitlab") {
                "gitlab"
            } else {
                "github"
            }
        }
    }
}

/// Token from `glab auth status --show-token` output ("Token found: glpat-..." or "Token: ...").
pub fn token_from_glab(out: &str) -> Option<String> {
    out.lines().find_map(|l| {
        let l = l.trim();
        let i = l.to_lowercase().find("token")?;
        let rest = l[i..].split_once(':')?.1.trim();
        let t = rest.split_whitespace().next()?;
        (t.len() > 8 && !t.contains('*')).then(|| t.to_string())
    })
}

/// Hosts a `gh auth status` / `glab auth status` listing says the user is logged in to. Both CLIs print the host on its own
/// line (`github.com`, `ghe.corp`) followed by indented status lines, and `glab` also writes `Logged in to <host> as ...`.
pub fn hosts_from_status(out: &str) -> Vec<String> {
    let mut v: Vec<String> = Vec::new();
    for l in out.lines() {
        let t = l
            .trim()
            .trim_start_matches(|c: char| !c.is_alphanumeric())
            .trim();
        // `Logged in to <host>` names the host outright, so it needs no dot (`localhost:8929`, an intranet `gitlab`);
        // a line of its own is only taken for a host when it looks like one
        let (host, named) = if let Some(r) = t
            .split(" to ")
            .nth(1)
            .filter(|_| t.to_lowercase().starts_with("logged in to "))
        {
            (r.split_whitespace().next(), true)
        } else if !l.starts_with(char::is_whitespace)
            && !t.is_empty()
            && !t.contains(' ')
            && t.contains('.')
        {
            (Some(t), false)
        } else {
            (None, false)
        };
        if let Some(h) = host {
            let h = h
                .trim_matches(|c: char| !c.is_alphanumeric() && c != '.' && c != '-')
                .to_lowercase();
            if !h.is_empty() && (named || h.contains('.')) && !v.contains(&h) {
                v.push(h);
            }
        }
    }
    v
}

/// Page where a personal access token with the right scopes can be created.
pub fn token_page(host: &str, kind: &str) -> String {
    if kind == "gitlab" {
        format!("https://{host}/-/user_settings/personal_access_tokens?name=Perusal&scopes=api,read_repository")
    } else if host == "github.com" {
        "https://github.com/settings/tokens/new?description=Perusal&scopes=repo".into()
    } else {
        format!("https://{host}/settings/tokens/new?description=Perusal&scopes=repo")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn an_https_remote_keeps_the_web_port() {
        for url in [
            "https://localhost:8929/root/proj.git",
            "https://oauth2@LocalHost:8929/root/proj",
        ] {
            assert_eq!(
                parse_remote(url),
                Some(("localhost:8929".into(), "root/proj".into())),
                "{url}"
            );
        }
        // the default port is not part of the host's name, and an SSH port says nothing about the web one
        for url in ["https://git.x:443/o/r", "ssh://git@git.x:2222/o/r"] {
            assert_eq!(
                parse_remote(url),
                Some(("git.x".into(), "o/r".into())),
                "{url}"
            );
        }
    }
    #[test]
    fn remotes_and_kinds() {
        assert_eq!(
            parse_remote("https://github.com/oven-sh/bun.git"),
            Some(("github.com".into(), "oven-sh/bun".into()))
        );
        assert_eq!(
            parse_remote("git@gitlab.corp:grp/sub/proj.git"),
            Some(("gitlab.corp".into(), "grp/sub/proj".into()))
        );
        assert_eq!(
            parse_remote("ssh://git@git.x:2222/o/r"),
            Some(("git.x".into(), "o/r".into()))
        );
        assert_eq!(
            parse_remote("https://tok@host.io/o/r/"),
            Some(("host.io".into(), "o/r".into()))
        );
        assert!(
            parse_remote("/local/path").is_none() && parse_remote("https://host/onlyone").is_none()
        );
        let hosts = vec![
            HostCfg {
                host: "git.corp".into(),
                kind: "gitlab".into(),
            },
            HostCfg {
                host: "ghe.corp".into(),
                kind: "github".into(),
            },
        ];
        assert_eq!(
            (
                kind_of(&hosts, "git.corp"),
                kind_of(&hosts, "ghe.corp"),
                kind_of(&hosts, "gitlab.example"),
                kind_of(&hosts, "x.y")
            ),
            ("gitlab", "github", "gitlab", "github")
        );
    }
    #[test]
    fn status_hosts() {
        let gh = "github.com\n  ✓ Logged in to github.com account me (keyring)\n  - Active account: true\nghe.corp.io\n  ✓ Logged in to ghe.corp.io account me (keyring)\n";
        assert_eq!(hosts_from_status(gh), vec!["github.com", "ghe.corp.io"]);
        let gl = "gitlab.com\n  ✓ Logged in to gitlab.com as me (/home/x/.config/glab-cli/config.yml)\n  ✓ Token found: **************************\ngit.acme.dev\n  ✓ Logged in to git.acme.dev as me\n";
        assert_eq!(hosts_from_status(gl), vec!["gitlab.com", "git.acme.dev"]);
        assert!(hosts_from_status("You are not logged in").is_empty());
        assert!(
            hosts_from_status("You are not logged in to any GitHub hosts. Run gh auth login")
                .is_empty()
        );
        // PER-83: a host without a dot is a host too when the tool says it is logged in to it
        let bare = "localhost:8929\n  ✓ Logged in to localhost:8929 as root\ngitlab\n  ✓ Logged in to gitlab as me\n";
        assert_eq!(hosts_from_status(bare), vec!["localhost:8929", "gitlab"]);
    }
    #[test]
    fn glab_token_parsing() {
        assert_eq!(
            token_from_glab("gitlab.com\n  ✓ Logged in\n  ✓ Token found: glpat-abcdef123456\n")
                .as_deref(),
            Some("glpat-abcdef123456")
        );
        assert_eq!(token_from_glab("  Token: **********").as_deref(), None);
        assert!(token_from_glab("nothing").is_none());
        assert!(
            token_page("github.com", "github").contains("scopes=repo")
                && token_page("g.corp", "gitlab").contains("g.corp")
        );
    }
}
