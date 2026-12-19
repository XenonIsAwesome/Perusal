//! Listing the requests on the hosts: `mr list`. Roles, states and the client-side filters in one place, so the CLI only parses and prints.
//!
//! The hosts answer by role (GitHub search / GitLab scopes) and state. Everything else (`author`, `assignee`, `label`, the free text,
//! drafts, one project) is applied here, to the rows the host returned, so both hosts behave the same.
use crate::remote::{provider, rt};
use crate::{token_for, Error, Result};
use perusal_app::settings::HostCfg;
use perusal_providers::{Kind, MrRef, Provider, RemoteMr, Role, StateFilter};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RoleArg {
    Reviewer,
    Author,
    Assignee,
    /// Every request in the repositories the account can review in.
    Any,
}

impl RoleArg {
    pub fn parse(s: &str) -> Option<RoleArg> {
        Some(match s {
            "reviewer" => RoleArg::Reviewer,
            "author" => RoleArg::Author,
            "assignee" => RoleArg::Assignee,
            "any" => RoleArg::Any,
            _ => return None,
        })
    }
    pub fn as_str(self) -> &'static str {
        match self {
            RoleArg::Reviewer => "reviewer",
            RoleArg::Author => "author",
            RoleArg::Assignee => "assignee",
            RoleArg::Any => "any",
        }
    }
    fn role(self) -> Role {
        match self {
            RoleArg::Reviewer => Role::ReviewRequested,
            RoleArg::Author => Role::Authored,
            RoleArg::Assignee => Role::Assigned,
            RoleArg::Any => Role::Reviewable,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Drafts {
    #[default]
    Include,
    Exclude,
    Only,
}

impl Drafts {
    pub fn parse(s: &str) -> Option<Drafts> {
        Some(match s {
            "include" => Drafts::Include,
            "exclude" => Drafts::Exclude,
            "only" => Drafts::Only,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone)]
pub struct ListQuery {
    pub role: RoleArg,
    pub state: StateFilter,
    /// Only this host.
    pub host: Option<String>,
    /// Only this project of the host (`owner/repo`, or the GitLab path).
    pub project: Option<String>,
    /// Login; `@me` is the signed-in account of each host.
    pub author: Option<String>,
    pub assignee: Option<String>,
    /// Every label named must be on the request.
    pub labels: Vec<String>,
    /// Case-insensitive text matched against title, description, project, author and `#number`.
    pub text: Option<String>,
    pub drafts: Drafts,
}

impl Default for ListQuery {
    fn default() -> Self {
        ListQuery {
            role: RoleArg::Reviewer,
            state: StateFilter::Open,
            host: None,
            project: None,
            author: None,
            assignee: None,
            labels: vec![],
            text: None,
            drafts: Drafts::Include,
        }
    }
}

#[derive(Debug, Default)]
pub struct Listed {
    pub rows: Vec<RemoteMr>,
    /// Hosts that failed, with the typed error (one failing host does not hide the others).
    pub failed: Vec<(String, Error)>,
    /// Hosts skipped because no token is saved for them.
    pub signed_out: Vec<String>,
    /// Hosts where `reviewer` was answered as `any`: GitHub cannot say reliably which pull requests wait for you.
    pub fell_back: Vec<String>,
}

fn is_me(who: &str) -> bool {
    who == "@me" || who == "me"
}

fn same(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

/// The client-side filters. `me` is the signed-in login of the row's host.
pub fn matches(r: &RemoteMr, q: &ListQuery, me: Option<&str>) -> bool {
    let who = |want: &str| -> Option<String> {
        if is_me(want) {
            me.map(String::from)
        } else {
            Some(want.trim_start_matches('@').to_string())
        }
    };
    if let Some(p) = &q.project {
        if !same(&r.project, p) {
            return false;
        }
    }
    match q.drafts {
        Drafts::Include => {}
        Drafts::Exclude if r.draft => return false,
        Drafts::Only if !r.draft => return false,
        _ => {}
    }
    if let Some(a) = &q.author {
        match who(a) {
            Some(a) if same(&r.author, &a) => {}
            _ => return false,
        }
    }
    if let Some(a) = &q.assignee {
        match who(a) {
            Some(a) if r.assignees.iter().any(|p| same(&p.login, &a)) => {}
            _ => return false,
        }
    }
    if !q.labels.iter().all(|l| r.labels.iter().any(|x| same(x, l))) {
        return false;
    }
    if let Some(t) = q.text.as_deref().map(str::to_lowercase) {
        let t = t.trim_start_matches('#');
        let hay = format!(
            "{} {} {} {} {}",
            r.title, r.description, r.project, r.author, r.number
        )
        .to_lowercase();
        if !hay.contains(t) {
            return false;
        }
    }
    true
}

fn needs_me(q: &ListQuery) -> bool {
    [&q.author, &q.assignee]
        .iter()
        .any(|w| w.as_deref().is_some_and(is_me))
}

fn kind_of(h: &HostCfg) -> Kind {
    if h.kind == "gitlab" {
        Kind::GitLab
    } else {
        Kind::GitHub
    }
}

/// Lists the requests of `hosts` that match `q`, newest activity first.
pub fn list(hosts: &[HostCfg], q: &ListQuery) -> Result<Listed> {
    let mut out = Listed::default();
    let rt = rt()?;
    for h in hosts {
        if q.host.as_deref().is_some_and(|w| w != h.host) {
            continue;
        }
        let Some(tok) = token_for(&h.host) else {
            out.signed_out.push(h.host.clone());
            continue;
        };
        let kind = kind_of(h);
        let probe = MrRef {
            kind,
            host: h.host.clone(),
            project: String::new(),
            number: 0,
        };
        let p: Box<dyn Provider> = match provider(&probe, tok) {
            Ok(p) => p,
            Err(e) => {
                out.failed.push((h.host.clone(), e));
                continue;
            }
        };
        let role = if kind == Kind::GitHub && q.role == RoleArg::Reviewer {
            out.fell_back.push(h.host.clone());
            Role::Reviewable
        } else {
            q.role.role()
        };
        let me = if needs_me(q) {
            rt.block_on(p.current_user()).ok().filter(|u| !u.is_empty())
        } else {
            None
        };
        match rt.block_on(p.my_reviews(&h.host, role, q.state)) {
            Ok(rows) => out
                .rows
                .extend(rows.into_iter().filter(|r| matches(r, q, me.as_deref()))),
            Err(e) => out
                .failed
                .push((h.host.clone(), Error::from_host(e, &h.host))),
        }
    }
    out.rows.sort_by(|a, b| b.updated.cmp(&a.updated));
    if out.rows.is_empty() && out.failed.is_empty() && out.signed_out.len() == candidates(hosts, q)
    {
        if let Some(h) = out.signed_out.first() {
            return Err(crate::accounts::no_token(h));
        }
    }
    // every host that was asked failed: the caller gets the first error with its own exit code (offline, rate limited, ...)
    if out.rows.is_empty() && !out.failed.is_empty() {
        let asked = candidates(hosts, q) - out.signed_out.len();
        if out.failed.len() == asked {
            return Err(out.failed.remove(0).1);
        }
    }
    Ok(out)
}

fn candidates(hosts: &[HostCfg], q: &ListQuery) -> usize {
    hosts
        .iter()
        .filter(|h| q.host.as_deref().is_none_or(|w| w == h.host))
        .count()
}

/// `HOST/PROJECT` as typed on the command line (the scheme is optional): the host and the project path.
pub fn parse_scope(s: &str) -> Result<(String, String)> {
    let t = s
        .trim()
        .trim_start_matches("https://")
        .trim_start_matches("http://")
        .trim_end_matches('/');
    match t.split_once('/') {
        Some((h, p)) if !h.is_empty() && !p.is_empty() && (h.contains('.') || h.contains(':') || h == "localhost") => {
            Ok((h.to_string(), p.to_string()))
        }
        _ => Err(Error::InvalidInput(format!(
            "'{s}' is not HOST/PROJECT; write it like github.com/owner/repo or git.example.com/group/project"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use perusal_providers::Person;

    fn row(project: &str, n: u64, author: &str) -> RemoteMr {
        RemoteMr {
            url: format!("https://h/{project}/pull/{n}"),
            title: format!("Fix {n}"),
            project: project.into(),
            number: n,
            author: author.into(),
            state: "open".into(),
            updated: "2026".into(),
            host: "h".into(),
            kind: Kind::GitHub,
            author_avatar: String::new(),
            assignees: vec![],
            reviewers: vec![],
            labels: vec![],
            description: "text about caching".into(),
            draft: false,
        }
    }

    #[test]
    fn roles_and_drafts_parse() {
        assert_eq!(RoleArg::parse("reviewer"), Some(RoleArg::Reviewer));
        assert_eq!(RoleArg::parse("any").map(|r| r.as_str()), Some("any"));
        assert_eq!(RoleArg::parse("owner"), None);
        assert_eq!(Drafts::parse("only"), Some(Drafts::Only));
        assert_eq!(Drafts::parse("x"), None);
    }

    #[test]
    fn filters_combine() {
        let mut a = row("o/r", 1, "Bob");
        a.labels = vec!["bug".into(), "ui".into()];
        a.assignees = vec![Person {
            login: "al".into(),
            avatar: String::new(),
        }];
        let mut b = row("o/other", 2, "cy");
        b.draft = true;
        let q = |f: &dyn Fn(&mut ListQuery)| {
            let mut q = ListQuery::default();
            f(&mut q);
            q
        };
        assert!(matches(&a, &ListQuery::default(), None));
        assert!(matches(&a, &q(&|q| q.author = Some("bob".into())), None));
        assert!(!matches(&b, &q(&|q| q.author = Some("bob".into())), None));
        assert!(matches(&a, &q(&|q| q.assignee = Some("@al".into())), None));
        assert!(matches(
            &a,
            &q(&|q| q.labels = vec!["BUG".into(), "ui".into()]),
            None
        ));
        assert!(!matches(
            &a,
            &q(&|q| q.labels = vec!["bug".into(), "api".into()]),
            None
        ));
        assert!(matches(&a, &q(&|q| q.project = Some("O/R".into())), None));
        assert!(!matches(&b, &q(&|q| q.project = Some("o/r".into())), None));
        assert!(!matches(&b, &q(&|q| q.drafts = Drafts::Exclude), None));
        assert!(matches(&b, &q(&|q| q.drafts = Drafts::Only), None));
        assert!(!matches(&a, &q(&|q| q.drafts = Drafts::Only), None));
        assert!(matches(&a, &q(&|q| q.text = Some("CACHING".into())), None));
        assert!(matches(&a, &q(&|q| q.text = Some("#1".into())), None));
        assert!(!matches(
            &a,
            &q(&|q| q.text = Some("nothing like it".into())),
            None
        ));
    }

    #[test]
    fn at_me_needs_the_signed_in_login() {
        let a = row("o/r", 1, "bob");
        let q = ListQuery {
            author: Some("@me".into()),
            ..Default::default()
        };
        assert!(matches(&a, &q, Some("bob")));
        assert!(!matches(&a, &q, Some("al")));
        assert!(!matches(&a, &q, None), "an unknown account matches nothing");
    }

    #[test]
    fn scope_is_host_and_project() {
        assert_eq!(
            parse_scope("https://github.com/o/r/").unwrap(),
            ("github.com".into(), "o/r".into())
        );
        assert_eq!(
            parse_scope("git.acme.dev/g/sub/p").unwrap(),
            ("git.acme.dev".into(), "g/sub/p".into())
        );
        assert!(parse_scope("owner/repo").is_err());
        assert!(parse_scope("github.com").is_err());
    }
}
