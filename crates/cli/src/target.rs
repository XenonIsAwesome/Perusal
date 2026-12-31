//! Review targets: which review a command works on.
//!
//! Two pure steps, both unit tested without touching git, the database or the network:
//! 1. [`parse_target`] turns one string (`-r`, `PERUSAL_REVIEW`) into a typed [`Target`].
//! 2. [`resolve`] applies the resolution order: `--review`, `PERUSAL_REVIEW`, the current review, then the repository and branch of
//!    the working directory. Opening the review is not its job.
use crate::error::{CliError, CliResult};
use perusal_providers::{Kind, MrRef};
use std::fmt;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq)]
pub enum Target {
    /// A GitHub pull request or GitLab merge request.
    Remote(MrRef),
    /// A local branch. `repo: None` means the `-C` / working-directory repository; `branch: None` means whatever is checked out.
    Local {
        repo: Option<PathBuf>,
        branch: Option<String>,
    },
    /// A saved review by its number (`#14`).
    Saved(i64),
    /// The review opened most recently (`@last`).
    Last,
}

/// Where a resolved target came from (`-v` prints it).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    Flag,
    Env,
    Current,
    Cwd,
}

impl fmt::Display for Origin {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Origin::Flag => "--review",
            Origin::Env => "PERUSAL_REVIEW",
            Origin::Current => "the current review",
            Origin::Cwd => "the repository in the working directory",
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Resolved {
    pub target: Target,
    pub origin: Origin,
}

/// The impure facts [`resolve`] needs, gathered by the caller so the function itself stays pure.
#[derive(Debug, Clone, Default)]
pub struct Sources {
    pub flag: Option<String>,
    pub env: Option<String>,
    /// The current review number from `cli_state.toml`.
    pub current: Option<i64>,
    /// `-C DIR`, or the working directory.
    pub repo_dir: Option<PathBuf>,
    /// Whether `repo_dir` is inside a git work tree, and the branch it has checked out (`None` when detached or unborn).
    pub in_repo: bool,
    pub branch: Option<String>,
    /// For `~` in paths.
    pub home: Option<PathBuf>,
}

/// Every accepted spelling, for error messages and `guide basics`.
pub const FORMS: &[(&str, &str)] = &[
    ("https://github.com/o/r/pull/12", "pull request URL"),
    (
        "https://git.acme.dev/g/p/-/merge_requests/9",
        "merge request URL (self-hosted hosts too)",
    ),
    (
        "github.com/o/r#12   git.acme.dev/g/p!9",
        "short forms (# is GitHub, ! is GitLab)",
    ),
    (
        "~/src/app:feature/login",
        "a local branch: path, a colon, the branch",
    ),
    (
        ":feature/login",
        "a branch of the repository in the current directory (or -C)",
    ),
    (".", "the current directory and its checked-out branch"),
    (
        "#14   @last",
        "a saved review by number, or the one opened last",
    ),
];

fn bad(input: &str, why: &str) -> CliError {
    let forms: String = FORMS
        .iter()
        .map(|(f, d)| format!("\n    {f:<46} {d}"))
        .collect();
    CliError::invalid_input(format!("cannot read '{input}' as a review: {why}"))
        .hint(format!("accepted forms:{forms}"))
}

/// Parses one target string. `~` expands to `home` when given.
pub fn parse_target(input: &str, home: Option<&Path>) -> CliResult<Target> {
    let s = input.trim();
    if s.is_empty() {
        return Err(bad(input, "it is empty"));
    }
    if s == "@last" {
        return Ok(Target::Last);
    }
    if let Some(n) = s.strip_prefix('#') {
        return n
            .parse::<i64>()
            .ok()
            .filter(|n| *n > 0)
            .map(Target::Saved)
            .ok_or_else(|| bad(input, "'#' must be followed by a review number"));
    }
    if s == "." {
        return Ok(Target::Local {
            repo: Some(PathBuf::from(".")),
            branch: None,
        });
    }
    if let Some(b) = s.strip_prefix(':') {
        return if b.is_empty() {
            Err(bad(input, "the branch after ':' is empty"))
        } else {
            Ok(Target::Local {
                repo: None,
                branch: Some(b.into()),
            })
        };
    }
    if s.starts_with("https://") || s.starts_with("http://") {
        // `https://github.com/o/r#12` is the short form with its optional scheme
        return match parse_url(s) {
            Ok(r) => Ok(Target::Remote(r)),
            Err(w) => parse_short(s)
                .map(Target::Remote)
                .ok_or_else(|| bad(input, &w)),
        };
    }
    if let Some(r) = parse_short(s) {
        return Ok(Target::Remote(r));
    }
    // path[:branch]; a leading `~`, `/`, `./` or `../` is what marks it as a path
    let path_like = s.starts_with('/')
        || s.starts_with("./")
        || s.starts_with("../")
        || s == "~"
        || s.starts_with("~/")
        || s.starts_with("..");
    if path_like {
        let (p, b) = match s.rsplit_once(':') {
            Some((p, b)) if !p.is_empty() => (p, Some(b)),
            _ => (s, None),
        };
        if b == Some("") {
            return Err(bad(input, "the branch after ':' is empty"));
        }
        return Ok(Target::Local {
            repo: Some(expand(p, home)),
            branch: b.map(String::from),
        });
    }
    if let Some((p, b)) = s.rsplit_once(':') {
        if !p.is_empty() && !b.is_empty() && !p.contains("://") {
            return Ok(Target::Local {
                repo: Some(expand(p, home)),
                branch: Some(b.into()),
            });
        }
    }
    Err(bad(input, "it matches none of the forms"))
}

fn expand(p: &str, home: Option<&Path>) -> PathBuf {
    match (p.strip_prefix("~/"), p, home) {
        (Some(rest), _, Some(h)) => h.join(rest),
        (_, "~", Some(h)) => h.to_path_buf(),
        _ => PathBuf::from(p),
    }
}

/// `https://host/o/r/pull/12`, `https://host/g/sub/p/-/merge_requests/9` (also the older `/merge_requests/9` spelling).
fn parse_url(url: &str) -> Result<MrRef, String> {
    if url.starts_with("http://") {
        return Err("only https URLs are accepted".into());
    }
    if let Ok(r) = perusal_providers::parse_mr_url(url) {
        return Ok(r);
    }
    let rest = url.strip_prefix("https://").unwrap_or(url);
    let (host, path) = rest.split_once('/').ok_or("the URL has no path")?;
    let path = path
        .split(['?', '#'])
        .next()
        .unwrap_or("")
        .trim_matches('/');
    if let Some((proj, n)) = path.split_once("/merge_requests/") {
        let n = n.split('/').next().unwrap_or("");
        let proj = proj.trim_end_matches("/-");
        return Ok(MrRef {
            kind: Kind::GitLab,
            host: host.into(),
            project: proj.into(),
            number: n.parse().map_err(|_| "bad merge request number")?,
        });
    }
    Err("it is not a pull request or merge request URL".into())
}

/// `github.com/o/r#12` (GitHub) and `git.acme.dev/g/p!9` (GitLab); the scheme is optional.
fn parse_short(s: &str) -> Option<MrRef> {
    let s = s.strip_prefix("https://").unwrap_or(s);
    let (head, kind, n) = if let Some((h, n)) = s.rsplit_once('!') {
        (h, Kind::GitLab, n)
    } else {
        let (h, n) = s.rsplit_once('#')?;
        (h, Kind::GitHub, n)
    };
    let number: u64 = n.parse().ok().filter(|n| *n > 0)?;
    let (host, project) = head.split_once('/')?;
    // the first segment must look like a host, otherwise `src/app#3` would be taken for one
    if !(host.contains('.') || host == "localhost" || host.contains(':'))
        || project.is_empty()
        || project.starts_with('/')
    {
        return None;
    }
    if kind == Kind::GitHub && project.split('/').count() != 2 {
        return None;
    }
    Some(MrRef {
        kind,
        host: host.into(),
        project: project.trim_end_matches('/').into(),
        number,
    })
}

/// Applies the resolution order and fills in the repository / branch of local targets from the working directory.
pub fn resolve(src: &Sources) -> CliResult<Resolved> {
    let home = src.home.as_deref();
    let explicit = src
        .flag
        .as_deref()
        .filter(|s| !s.is_empty())
        .map(|s| (s, Origin::Flag))
        .or_else(|| {
            src.env
                .as_deref()
                .filter(|s| !s.is_empty())
                .map(|s| (s, Origin::Env))
        });
    let (target, origin) = if let Some((s, origin)) = explicit {
        (
            parse_target(s, home).map_err(|mut e| {
                e.message = format!("{} (from {origin})", e.message);
                e
            })?,
            origin,
        )
    } else if let Some(id) = src.current {
        (Target::Saved(id), Origin::Current)
    } else if src.in_repo {
        (
            Target::Local {
                repo: src.repo_dir.clone(),
                branch: src.branch.clone(),
            },
            Origin::Cwd,
        )
    } else {
        return Err(unresolved(src));
    };
    Ok(Resolved {
        target: fill_local(target, src),
        origin,
    })
}

/// `:branch` and `.` do not name their repository; the working directory (or `-C`) does.
fn fill_local(t: Target, src: &Sources) -> Target {
    match t {
        Target::Local { repo, branch } => {
            let dir = src.repo_dir.clone();
            let same_dir = repo
                .as_deref()
                .is_none_or(|r| r == Path::new(".") || Some(r) == dir.as_deref());
            let repo = match repo {
                Some(r) if r != Path::new(".") => Some(r),
                _ => dir,
            };
            let branch = branch.or_else(|| if same_dir { src.branch.clone() } else { None });
            Target::Local { repo, branch }
        }
        other => other,
    }
}

fn unresolved(src: &Sources) -> CliError {
    let forms: String = FORMS
        .iter()
        .map(|(f, d)| format!("\n    {f:<46} {d}"))
        .collect();
    let where_ = src
        .repo_dir
        .as_ref()
        .map(|d| format!(" ({} is not a git repository)", d.display()))
        .unwrap_or_default();
    CliError::invalid_input(format!("no review selected{where_}"))
        .hint(format!("name one with -r/--review or PERUSAL_REVIEW, run `perusal-cli review open <target>` first, or run from a git repository.\n  targets:{forms}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::Code;

    fn p(s: &str) -> Target {
        parse_target(s, Some(Path::new("/home/sam"))).unwrap()
    }
    fn remote(kind: Kind, host: &str, project: &str, number: u64) -> Target {
        Target::Remote(MrRef {
            kind,
            host: host.into(),
            project: project.into(),
            number,
        })
    }
    fn local(repo: Option<&str>, branch: Option<&str>) -> Target {
        Target::Local {
            repo: repo.map(PathBuf::from),
            branch: branch.map(String::from),
        }
    }

    #[test]
    fn urls_of_both_hosts_including_self_hosted() {
        assert_eq!(
            p("https://github.com/acme/web/pull/1291"),
            remote(Kind::GitHub, "github.com", "acme/web", 1291)
        );
        assert_eq!(
            p("https://github.com/acme/web/pull/1291/files?w=1#diff"),
            remote(Kind::GitHub, "github.com", "acme/web", 1291)
        );
        assert_eq!(
            p("https://ghe.acme.dev/o/r/pull/5"),
            remote(Kind::GitHub, "ghe.acme.dev", "o/r", 5)
        );
        assert_eq!(
            p("https://git.acme.dev/platform/billing/-/merge_requests/482"),
            remote(Kind::GitLab, "git.acme.dev", "platform/billing", 482)
        );
        assert_eq!(
            p("https://gitlab.com/g/sub/deep/p/-/merge_requests/9/diffs"),
            remote(Kind::GitLab, "gitlab.com", "g/sub/deep/p", 9)
        );
        assert_eq!(
            p("https://gitlab.com/g/p/merge_requests/3"),
            remote(Kind::GitLab, "gitlab.com", "g/p", 3)
        );
    }

    #[test]
    fn short_forms_with_or_without_a_scheme() {
        assert_eq!(
            p("github.com/o/r#12"),
            remote(Kind::GitHub, "github.com", "o/r", 12)
        );
        assert_eq!(
            p("git.acme.dev/g/p!9"),
            remote(Kind::GitLab, "git.acme.dev", "g/p", 9)
        );
        assert_eq!(
            p("git.acme.dev/g/sub/p!9"),
            remote(Kind::GitLab, "git.acme.dev", "g/sub/p", 9)
        );
        assert_eq!(
            p("https://github.com/o/r#12"),
            remote(Kind::GitHub, "github.com", "o/r", 12)
        );
    }

    #[test]
    fn local_branches_and_directories() {
        assert_eq!(
            p("~/src/app:feature/login"),
            local(Some("/home/sam/src/app"), Some("feature/login"))
        );
        assert_eq!(p("/srv/repo:main"), local(Some("/srv/repo"), Some("main")));
        assert_eq!(p("./repo:fix"), local(Some("./repo"), Some("fix")));
        assert_eq!(p("../repo"), local(Some("../repo"), None));
        assert_eq!(p("repo:fix"), local(Some("repo"), Some("fix")));
        assert_eq!(p(":feature/login"), local(None, Some("feature/login")));
        assert_eq!(p("."), local(Some("."), None));
    }

    #[test]
    fn saved_reviews() {
        assert_eq!(p("#14"), Target::Saved(14));
        assert_eq!(p("@last"), Target::Last);
        assert_eq!(p("  #3 "), Target::Saved(3));
    }

    #[test]
    fn rubbish_is_invalid_input_and_lists_the_forms() {
        for s in [
            "",
            "#",
            "#0",
            "#x",
            ":",
            "~/a:",
            "http://github.com/o/r/pull/1",
            "https://github.com/o/r/issues/1",
            "https://github.com/o/r/pull/x",
            "feature",
            "src/app#3",
            "github.com/o#1",
            "gitlab.com/g/p!0",
        ] {
            let e = parse_target(s, None).unwrap_err();
            assert_eq!(e.code, Code::InvalidInput, "{s:?}");
            assert!(e.hint.unwrap().contains("accepted forms"), "{s:?}");
        }
    }

    fn src() -> Sources {
        Sources {
            repo_dir: Some("/w/app".into()),
            in_repo: true,
            branch: Some("feat".into()),
            home: Some("/home/sam".into()),
            ..Default::default()
        }
    }

    #[test]
    fn order_is_flag_then_env_then_current_then_cwd() {
        let mut s = src();
        s.current = Some(7);
        s.env = Some("#2".into());
        s.flag = Some("#1".into());
        assert_eq!(
            resolve(&s).unwrap(),
            Resolved {
                target: Target::Saved(1),
                origin: Origin::Flag
            }
        );
        s.flag = None;
        assert_eq!(
            resolve(&s).unwrap(),
            Resolved {
                target: Target::Saved(2),
                origin: Origin::Env
            }
        );
        s.env = None;
        assert_eq!(
            resolve(&s).unwrap(),
            Resolved {
                target: Target::Saved(7),
                origin: Origin::Current
            }
        );
        s.current = None;
        assert_eq!(
            resolve(&s).unwrap(),
            Resolved {
                target: local(Some("/w/app"), Some("feat")),
                origin: Origin::Cwd
            }
        );
    }

    #[test]
    fn empty_flag_and_env_are_ignored() {
        let mut s = src();
        s.flag = Some(String::new());
        s.env = Some(String::new());
        assert_eq!(resolve(&s).unwrap().origin, Origin::Cwd);
    }

    #[test]
    fn colon_branch_and_dot_use_the_working_directory() {
        let mut s = src();
        s.flag = Some(":other".into());
        assert_eq!(
            resolve(&s).unwrap().target,
            local(Some("/w/app"), Some("other"))
        );
        s.flag = Some(".".into());
        assert_eq!(
            resolve(&s).unwrap().target,
            local(Some("/w/app"), Some("feat"))
        );
        s.flag = Some("/elsewhere".into());
        assert_eq!(resolve(&s).unwrap().target, local(Some("/elsewhere"), None));
        // branch unknown: the caller asks git
    }

    #[test]
    fn nothing_to_go_on_exits_2_and_lists_the_choices() {
        let e = resolve(&Sources {
            repo_dir: Some("/tmp".into()),
            ..Default::default()
        })
        .unwrap_err();
        assert_eq!((e.code, e.exit()), (Code::InvalidInput, 2));
        let hint = e.hint.unwrap();
        assert!(
            e.message.contains("no review selected")
                && hint.contains("github.com/o/r#12")
                && hint.contains("@last")
                && hint.contains("review open"),
            "{hint}"
        );
    }

    #[test]
    fn a_bad_explicit_target_is_not_replaced_by_a_fallback() {
        let mut s = src();
        s.env = Some("nonsense".into());
        s.current = Some(7);
        let e = resolve(&s).unwrap_err();
        assert_eq!(e.code, Code::InvalidInput);
        assert!(e.message.contains("PERUSAL_REVIEW"), "{}", e.message);
    }

    #[test]
    fn urls_agree_with_the_providers_parser() {
        for u in [
            "https://github.com/o/r/pull/12",
            "https://git.acme.dev/g/p/-/merge_requests/9",
        ] {
            assert_eq!(
                p(u),
                Target::Remote(perusal_providers::parse_mr_url(u).unwrap())
            );
        }
    }
}
