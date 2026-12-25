//! Discussion on the host: reading threads, picking the comment an action applies to, and posting single drafts.
//! Everything here that changes something posts at once, outside the pending review; asking for a yes is the front end's job.
use crate::remote::{provider, rt};
use crate::{token_for, Error, Result};
use perusal_core::store::Draft;
use perusal_providers::{InlineComment, Kind, MrRef, NewComment, Provider, Thread};
use std::path::Path;

/// The code of a saved remote review on this machine: the cache, the base and the pinned head.
pub fn review_code(
    data_dir: &Path,
    mr: &MrRef,
    pinned: &str,
) -> Option<(std::path::PathBuf, String)> {
    let dir = crate::remote_review::cache_for(data_dir, mr);
    if !dir.exists() || pinned.is_empty() {
        return None;
    }
    let base = crate::remote_review::load_state(data_dir, &crate::remote_review::review_key(mr))
        .map(|s| s.base_sha)
        .filter(|b| !b.is_empty())
        .or_else(|| {
            perusal_gitops::merge_base(&dir, crate::remote_review::BASE_REF, pinned).ok()
        })?;
    Some((dir, base))
}

fn client(mr: &MrRef) -> Result<Box<dyn Provider>> {
    provider(mr, token_for(&mr.host).unwrap_or_default())
}

/// The request's threads. Unlike the overview fetch, a failure is an error and never an empty list.
pub fn fetch(mr: &MrRef) -> Result<Vec<Thread>> {
    rt()?
        .block_on(client(mr)?.threads(mr))
        .map_err(|e| Error::from_host(e, &mr.host))
}

/// The signed-in login: who a post would be made as. Needs a token.
pub fn me(mr: &MrRef) -> Result<String> {
    let kind = if mr.kind == Kind::GitLab {
        "gitlab"
    } else {
        "github"
    };
    let login = crate::account_user(&mr.host, kind)?;
    if login.is_empty() {
        return Err(Error::HostRefused(format!(
            "{} did not say who you are signed in as",
            mr.host
        )));
    }
    Ok(login)
}

/// Which resolution states to keep.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum State {
    Open,
    Resolved,
    #[default]
    All,
}

#[derive(Debug, Clone, Default)]
pub struct Filter {
    pub state: State,
    /// Glob over the file path.
    pub path: Option<String>,
    /// Login of the person who started the thread.
    pub author: Option<String>,
    /// Login that must have written a comment in the thread.
    pub participant: Option<String>,
    /// Only the general conversation (no file).
    pub general: bool,
}

fn same_login(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b.trim_start_matches('@'))
}

pub fn matches(t: &Thread, f: &Filter) -> bool {
    let state = match f.state {
        State::All => true,
        State::Open => !t.resolved,
        State::Resolved => t.resolved,
    };
    state
        && (!f.general || t.path.is_none())
        && f.path
            .as_deref()
            .is_none_or(|g| t.path.as_deref().is_some_and(|p| crate::glob_match(g, p)))
        && f.author
            .as_deref()
            .is_none_or(|a| t.comments.first().is_some_and(|c| same_login(&c.0, a)))
        && f.participant
            .as_deref()
            .is_none_or(|a| t.comments.iter().any(|c| same_login(&c.0, a)))
}

/// `(line, old side)` the thread points at; `None` for general threads and for outdated ones the host no longer places.
pub fn anchor(t: &Thread) -> Option<(u32, bool)> {
    match (t.old_line, t.line) {
        (Some(l), _) => Some((l, true)),
        (None, Some(l)) => Some((l, false)),
        _ => None,
    }
}

pub fn find<'a>(threads: &'a [Thread], id: &str) -> Result<&'a Thread> {
    threads
        .iter()
        .find(|t| t.id == id)
        .ok_or_else(|| Error::NotFound(format!("no thread '{id}' on this request")))
}

/// The id the host wants to resolve this thread (GitHub uses a different one from the thread id).
pub fn resolve_id(kind: Kind, t: &Thread) -> Result<String> {
    if !t.resolvable {
        return Err(Error::InvalidInput(format!(
            "thread {} is a general conversation comment and cannot be resolved",
            t.id
        )));
    }
    t.resolve_id(kind).map(String::from).ok_or_else(|| {
        Error::HostRefused(format!(
            "the host did not give the id needed to resolve thread {} (GitHub needs GraphQL access with this token)",
            t.id
        ))
    })
}

/// One comment of a thread.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picked {
    pub id: String,
    pub author: String,
    pub body: String,
}

fn comment(t: &Thread, i: usize) -> Option<Picked> {
    Some(Picked {
        id: t.comment_ids.get(i)?.clone(),
        author: t.comments.get(i)?.0.clone(),
        body: t.comments[i].1.clone(),
    })
}

/// The comment `cid` of the thread, or its first one (what a reaction goes to).
pub fn pick_comment(t: &Thread, cid: Option<&str>) -> Result<Picked> {
    let i = match cid {
        Some(c) => t.comment_ids.iter().position(|x| x == c),
        None => Some(0),
    };
    i.and_then(|i| comment(t, i)).ok_or_else(|| {
        Error::NotFound(format!(
            "no comment '{}' in thread {}",
            cid.unwrap_or("(first)"),
            t.id
        ))
    })
}

/// The comment to edit or delete: `cid`, else your last one in the thread. Only your own comments qualify.
pub fn own_comment(t: &Thread, me: &str, cid: Option<&str>) -> Result<Picked> {
    let picked = match cid {
        Some(c) => pick_comment(t, Some(c))?,
        None => (0..t.comments.len())
            .rev()
            .find(|&i| same_login(&t.comments[i].0, me))
            .and_then(|i| comment(t, i))
            .ok_or_else(|| {
                Error::InvalidInput(format!(
                    "you ({me}) have no comment in thread {}; you can only edit or delete your own comments",
                    t.id
                ))
            })?,
    };
    if !same_login(&picked.author, me) {
        return Err(Error::InvalidInput(format!(
            "comment {} was written by {}, not by you ({me}); you can only edit or delete your own comments",
            picked.id, picked.author
        )));
    }
    Ok(picked)
}

/// The reaction name the host expects. Common spellings of the same reaction work on both hosts.
pub fn emoji(kind: Kind, name: Option<&str>) -> Result<String> {
    // (GitHub name, GitLab name, other spellings)
    const TABLE: &[(&str, &str, &[&str])] = &[
        ("+1", "thumbsup", &["👍", "thumbs_up", "like"]),
        ("-1", "thumbsdown", &["👎", "thumbs_down"]),
        ("laugh", "laughing", &["😄"]),
        ("confused", "confused", &["😕"]),
        ("heart", "heart", &["❤️"]),
        ("hooray", "tada", &["🎉"]),
        ("rocket", "rocket", &["🚀"]),
        ("eyes", "eyes", &["👀"]),
    ];
    let Some(name) = name else {
        return Ok(crate::thumbs_up(kind).into());
    };
    let n = name.trim().trim_matches(':');
    let row = TABLE
        .iter()
        .find(|(gh, gl, more)| n == *gh || n == *gl || more.contains(&n));
    match (row, kind) {
        (Some((gh, _, _)), Kind::GitHub) => Ok((*gh).into()),
        (Some((_, gl, _)), Kind::GitLab) => Ok((*gl).into()),
        (None, Kind::GitLab) if !n.is_empty() => Ok(n.into()),
        _ => Err(Error::InvalidInput(format!(
            "'{name}' is not a reaction GitHub knows; use one of {}",
            TABLE.iter().map(|r| r.0).collect::<Vec<_>>().join(", ")
        ))),
    }
}

/// The comment a draft becomes when it is published on its own. `repo`, `base` and `head` are the code of the review.
/// A draft that lost its place or names lines outside the diff is refused (the host would not take it inline).
pub fn comment_of(d: &Draft, repo: &Path, base: &str, head: &str) -> Result<NewComment> {
    let stale = || {
        Error::InvalidInput(format!(
            "draft #{} lost its place; give it a new one with `comment relocate {}`",
            d.id, d.id
        ))
    };
    if d.stale {
        return Err(stale());
    }
    let (Some(file), Some(a), Some(b)) = (&d.file, d.start_line, d.end_line.or(d.start_line))
    else {
        return Ok(NewComment::General(match &d.file {
            Some(f) => format!("**{f}**: {}", d.body),
            None => d.body.clone(),
        }));
    };
    let ix = crate::DiffIndex::new(repo, base, head);
    if ix.place(file, Some((a, b)), d.old_side) != crate::Placement::Commentable {
        return Err(Error::InvalidInput(format!(
            "draft #{} is on {file}:{a}-{b}, which is not part of the diff; move it with `comment relocate {}` or let `submit` fold it into the summary",
            d.id, d.id
        )));
    }
    let (start_old, end_old) = if d.old_side {
        (a, b)
    } else {
        let show = |rev: &str| perusal_gitops::show(repo, rev, file).unwrap_or_default();
        let (old, new) = (show(base), show(head));
        (
            perusal_diff::text::old_line_for_new(&old, &new, a),
            perusal_diff::text::old_line_for_new(&old, &new, b),
        )
    };
    Ok(NewComment::Inline(InlineComment {
        path: file.clone(),
        start_line: a,
        end_line: b,
        body: d.body.clone(),
        start_old,
        end_old,
        old_side: d.old_side, old_path: None, end_pair: None,
    }))
}

/// Fails when the host's head is no longer `head`: line numbers of the pinned code may point elsewhere.
pub fn require_current_head(mr: &MrRef, head: &str) -> Result<()> {
    let info = rt()?
        .block_on(client(mr)?.mr_info(mr))
        .map_err(|e| Error::from_host(e, &mr.host))?;
    if info.head_sha != head {
        return Err(Error::HeadMoved(
            "the request has a newer head than the one under review".into(),
        ));
    }
    Ok(())
}

/// Posts one comment now.
pub fn post(mr: &MrRef, head: &str, c: &NewComment) -> Result<()> {
    let token = token_for(&mr.host).ok_or_else(|| Error::AuthRequired {
        host: mr.host.clone(),
        why: format!("No access token for {}", mr.host),
    })?;
    rt()?
        .block_on(provider(mr, token)?.post_comment(mr, head, c))
        .map_err(|e| Error::from_host(e, &mr.host))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn thread(authors: &[&str], path: Option<&str>, resolved: bool) -> Thread {
        Thread {
            id: "7".into(),
            path: path.map(String::from),
            line: path.map(|_| 3),
            old_line: None,
            resolvable: path.is_some(),
            resolved,
            comments: authors
                .iter()
                .map(|a| (a.to_string(), format!("by {a}")))
                .collect(),
            comment_ids: (1..=authors.len()).map(|i| i.to_string()).collect(),
            node_id: path.map(|_| "NODE".into()),
            avatars: vec![],
        }
    }

    #[test]
    fn filters_combine() {
        let t = thread(&["bob", "Me"], Some("src/a.rs"), false);
        let g = thread(&["me"], None, true);
        let f = |f: Filter| (matches(&t, &f), matches(&g, &f));
        assert_eq!(f(Filter::default()), (true, true));
        assert_eq!(
            f(Filter {
                state: State::Open,
                ..Default::default()
            }),
            (true, false)
        );
        assert_eq!(
            f(Filter {
                state: State::Resolved,
                ..Default::default()
            }),
            (false, true)
        );
        assert_eq!(
            f(Filter {
                general: true,
                ..Default::default()
            }),
            (false, true)
        );
        assert_eq!(
            f(Filter {
                path: Some("src/*.rs".into()),
                ..Default::default()
            }),
            (true, false)
        );
        assert_eq!(
            f(Filter {
                author: Some("@bob".into()),
                ..Default::default()
            }),
            (true, false)
        );
        assert_eq!(
            f(Filter {
                participant: Some("me".into()),
                ..Default::default()
            }),
            (true, true)
        );
    }

    #[test]
    fn only_your_own_comments_can_be_changed() {
        let t = thread(&["me", "bob", "me", "bob"], Some("a"), false);
        assert_eq!(own_comment(&t, "me", None).unwrap().id, "3");
        assert_eq!(own_comment(&t, "me", Some("1")).unwrap().id, "1");
        let e = own_comment(&t, "me", Some("2")).unwrap_err();
        assert!(e.message().contains("written by bob"), "{e}");
        assert!(own_comment(&t, "zed", None)
            .unwrap_err()
            .message()
            .contains("your own"));
        assert_eq!(
            own_comment(&t, "me", Some("9")).unwrap_err().kind(),
            crate::ErrorKind::NotFound
        );
    }

    #[test]
    fn reactions_map_to_each_host() {
        assert_eq!(emoji(Kind::GitHub, None).unwrap(), "+1");
        assert_eq!(emoji(Kind::GitLab, None).unwrap(), "thumbsup");
        assert_eq!(emoji(Kind::GitLab, Some("+1")).unwrap(), "thumbsup");
        assert_eq!(emoji(Kind::GitHub, Some("thumbsup")).unwrap(), "+1");
        assert_eq!(emoji(Kind::GitHub, Some(":tada:")).unwrap(), "hooray");
        assert_eq!(emoji(Kind::GitLab, Some("100")).unwrap(), "100");
        assert!(emoji(Kind::GitHub, Some("100")).is_err());
    }

    #[test]
    fn resolving_uses_the_hosts_own_id() {
        let t = thread(&["a"], Some("a"), false);
        assert_eq!(resolve_id(Kind::GitHub, &t).unwrap(), "NODE");
        assert_eq!(resolve_id(Kind::GitLab, &t).unwrap(), "7");
        assert!(resolve_id(Kind::GitHub, &thread(&["a"], None, false)).is_err());
    }
}
