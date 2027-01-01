//! Host abstraction: one trait, GitHub and GitLab implementations.
pub mod auth;
pub mod github;
pub mod gitlab;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    GitHub,
    GitLab,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MrRef {
    pub kind: Kind,
    pub host: String,
    pub project: String,
    pub number: u64,
}

/// Accepts only https MR/PR URLs.
pub fn parse_mr_url(url: &str) -> std::result::Result<MrRef, String> {
    let rest = url
        .strip_prefix("https://")
        .ok_or("only https MR URLs are accepted".to_string())?;
    let (host, path) = rest.split_once('/').ok_or("missing path".to_string())?;
    let path = path
        .split(['?', '#'])
        .next()
        .unwrap_or("")
        .trim_end_matches('/');
    if let Some((proj, n)) = path.split_once("/-/merge_requests/") {
        let n = n.split('/').next().unwrap_or("");
        return Ok(MrRef {
            kind: Kind::GitLab,
            host: host.into(),
            project: proj.into(),
            number: n.parse().map_err(|_| "bad MR number".to_string())?,
        });
    }
    let p: Vec<&str> = path.split('/').collect();
    if p.len() >= 4 && p[2] == "pull" {
        return Ok(MrRef {
            kind: Kind::GitHub,
            host: host.into(),
            project: format!("{}/{}", p[0], p[1]),
            number: p[3].parse().map_err(|_| "bad PR number".to_string())?,
        });
    }
    Err("not a merge request or pull request URL".into())
}

/// A person on a host: login plus the avatar URL the host reported (empty when it did not).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Person {
    pub login: String,
    pub avatar: String,
}

/// Reads `{login_key, avatar_url}` objects (assignees, reviewers) into people.
pub(crate) fn people(v: &serde_json::Value, login_key: &str) -> Vec<Person> {
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|p| {
            let l = p[login_key].as_str()?;
            Some(Person {
                login: l.into(),
                avatar: p["avatar_url"].as_str().unwrap_or("").into(),
            })
        })
        .collect()
}

/// Best-guess avatar URL when the host did not report one: GitHub serves `/<login>.png`; GitLab needs the API, so no guess.
pub fn guess_avatar(kind: &Kind, host: &str, login: &str) -> Option<String> {
    if login.is_empty() {
        return None;
    }
    match kind {
        Kind::GitHub => Some(format!("https://{host}/{login}.png?size=80")),
        Kind::GitLab => None,
    }
}

/// The URL to download a picture from, given what the host reported. Self-managed instances report relative paths, or (with a wrong
/// `external_url`) `http://` or an internal host name, none of which can be fetched as they are. GitLab's own uploads are therefore
/// always asked of the host the user connects to; pictures elsewhere (Gravatar, a CDN) keep their host. Empty stays empty.
pub fn avatar_url(kind: &Kind, host: &str, url: &str) -> String {
    if url.is_empty() {
        return String::new();
    }
    let full = if let Some(rest) = url.strip_prefix("//") {
        format!("https://{rest}")
    } else if url.starts_with('/') {
        format!("https://{host}{url}")
    } else if let Some(rest) = url.strip_prefix("http://") {
        format!("https://{rest}")
    } else {
        url.to_string()
    };
    if *kind == Kind::GitLab {
        if let Ok(u) = reqwest::Url::parse(&full) {
            if u.path().starts_with("/uploads/") {
                let query = u.query().map(|q| format!("?{q}")).unwrap_or_default();
                return format!("https://{host}{}{query}", u.path());
            }
        }
    }
    full
}

/// Largest avatar we accept.
const AVATAR_MAX: usize = 2_000_000;

/// Downloads an avatar image, never buffering more than `AVATAR_MAX` bytes (the body is streamed and aborted past the cap, so a
/// chunked reply without a Content-Length cannot exhaust memory). A token header is only ever sent to the exact host of `url`: with a
/// token the client follows redirects only within that host, so a redirect to another host (Gravatar, an attacker's server) never sees it.
pub async fn fetch_avatar(url: &str, token: Option<(&str, &str)>) -> Result<Vec<u8>> {
    fetch_avatar_from(url, token, true).await
}

/// `https_only` is false only in tests (mock servers speak plain http).
pub(crate) async fn fetch_avatar_from(
    url: &str,
    token: Option<(&str, &str)>,
    https_only: bool,
) -> Result<Vec<u8>> {
    let parsed = reqwest::Url::parse(url).map_err(|_| Error::Http(0, "bad avatar URL".into()))?;
    if https_only && parsed.scheme() != "https" {
        return Err(Error::Http(0, "avatar URL must be https".into()));
    }
    let origin = (
        parsed.host_str().unwrap_or("").to_ascii_lowercase(),
        parsed.port_or_known_default(),
    );
    let mut builder =
        auth::client_builder(auth::ca_file().as_deref()).map_err(Error::Offline)?;
    if token.is_some() {
        builder = builder.redirect(reqwest::redirect::Policy::custom(move |a| {
            let same = a.url().host_str().map(|h| h.to_ascii_lowercase()) == Some(origin.0.clone())
                && a.url().port_or_known_default() == origin.1
                && (!https_only || a.url().scheme() == "https");
            if same && a.previous().len() < 5 {
                a.follow()
            } else {
                a.stop()
            }
        }));
    }
    let client = builder.build().map_err(|e| Error::Offline(e.to_string()))?;
    let mut rq = client.get(url).timeout(std::time::Duration::from_secs(15));
    if let Some((h, v)) = token {
        rq = rq.header(h, v);
    }
    let mut resp = check(rq.send().await).await?;
    if resp
        .content_length()
        .map(|n| n as usize > AVATAR_MAX)
        .unwrap_or(false)
    {
        return Err(Error::Http(0, "avatar too large".into()));
    }
    let mut out: Vec<u8> = vec![];
    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|e| Error::Offline(e.to_string()))?
    {
        if out.len() + chunk.len() > AVATAR_MAX {
            return Err(Error::Http(0, "avatar too large".into()));
        }
        out.extend_from_slice(&chunk);
    }
    Ok(out)
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MrInfo {
    pub title: String,
    pub state: String,
    pub author: String,
    pub head_sha: String,
    pub base_ref: String,
    /// The commit of the target the host compares the request with: GitHub `base.sha`, GitLab `diff_refs.base_sha`.
    /// It still shows the changes once the request is merged, when the target branch contains the head.
    #[serde(default)]
    pub base_sha: String,
    pub web_url: String,
    pub description: String,
    pub source_ref: String,
    #[serde(default)]
    pub author_avatar: String,
    #[serde(default)]
    pub assignees: Vec<Person>,
    #[serde(default)]
    pub reviewers: Vec<Person>,
    #[serde(default)]
    pub labels: Vec<String>,
    /// Marked as not ready for review.
    #[serde(default)]
    pub draft: bool,
}

/// Why a merge request is in your list. `Reviewable` is every request in a project you can review in (the default).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Role {
    ReviewRequested,
    Authored,
    Assigned,
    Reviewable,
}

/// Which states to list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StateFilter {
    Open,
    Merged,
    Closed,
    All,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RemoteMr {
    pub url: String,
    pub title: String,
    pub project: String,
    pub number: u64,
    pub author: String,
    pub state: String,
    pub updated: String,
    pub host: String,
    pub kind: Kind,
    pub author_avatar: String,
    pub assignees: Vec<Person>,
    pub reviewers: Vec<Person>,
    pub labels: Vec<String>,
    pub description: String,
    pub draft: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Ci {
    None,
    Pending,
    Running,
    Passed,
    Failed,
    Canceled,
}

/// One check run, commit status or pipeline job.
#[derive(Debug, Clone, PartialEq)]
pub struct Job {
    pub name: String,
    /// `Ci::None` for a job that was skipped, or waits to be started by hand.
    pub state: Ci,
    /// The host's own word (`timed_out`, `skipped`, `manual`, ...).
    pub detail: String,
    /// GitLab: the stage. GitHub: `check` or `status`.
    pub group: String,
    pub url: String,
}

/// The pipeline (GitLab) or the check runs and commit statuses (GitHub) of one head.
#[derive(Debug, Clone, PartialEq)]
pub struct CiReport {
    pub state: Ci,
    /// Nothing is running or waiting to run any more.
    pub finished: bool,
    pub jobs: Vec<Job>,
    /// The host's page for this run, when it gave one (GitLab pipelines).
    pub url: Option<String>,
    /// What the token was not allowed to read, so `state` may be missing results.
    pub unreadable: Vec<&'static str>,
}

/// The overall state of GitHub's jobs: a failure wins, then anything unfinished, then a cancellation.
pub(crate) fn aggregate(jobs: &[Job]) -> Ci {
    if jobs.is_empty() {
        return Ci::None;
    }
    for c in [Ci::Failed, Ci::Running, Ci::Pending, Ci::Canceled] {
        if jobs.iter().any(|j| j.state == c) {
            return c;
        }
    }
    Ci::Passed
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Verdict {
    Approve,
    RequestChanges,
    Comment,
}

#[derive(Debug, Clone, PartialEq)]
pub struct InlineComment {
    pub path: String,
    pub start_line: u32,
    pub end_line: u32,
    pub body: String,
    /// The position of `start_line`/`end_line` on the other side of the diff (GitLab line codes need both): the old-side
    /// number for a new-side comment, the new-side one for an old-side comment. 0 when unknown.
    pub start_other: u32,
    pub end_other: u32,
    /// Line numbers are on the old side of the diff (a comment on a removed line).
    pub old_side: bool,
    /// The file's name before this change, when it was renamed (`path` is the new one).
    pub old_path: Option<String>,
    /// `(old, new)` numbers of the end line when it is unchanged: GitLab needs both to place a comment there.
    pub end_pair: Option<(u32, u32)>,
}

impl InlineComment {
    /// A comment on a file as a whole: no lines (both are 0, which no real line is).
    pub fn on_file(path: impl Into<String>, old_path: Option<String>, body: String) -> Self {
        InlineComment {
            path: path.into(),
            start_line: 0,
            end_line: 0,
            body,
            start_other: 0,
            end_other: 0,
            old_side: false,
            old_path,
            end_pair: None,
        }
    }

    pub fn is_file(&self) -> bool {
        self.end_line == 0
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Submission {
    pub head_sha: String,
    pub summary: String,
    pub verdict: Verdict,
    pub comments: Vec<InlineComment>,
    /// Whole-MR comments: each is posted as its own conversation thread, not folded into the review summary.
    pub general: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Thread {
    pub id: String,
    pub path: Option<String>,
    pub line: Option<u32>,
    pub resolved: bool,
    /// Set when the thread is anchored on the old (removed) side: the line number there.
    pub old_line: Option<u32>,
    /// Whether the host can resolve it at all (general conversation comments usually cannot).
    pub resolvable: bool,
    /// A comment on the file as a whole: it names a file and never had a line.
    pub file_level: bool,
    pub comments: Vec<(String, String)>,
    /// Host ids of `comments`, same order (used to react to, edit or delete a single comment).
    pub comment_ids: Vec<String>,
    /// GitHub only: the GraphQL id needed to resolve/unresolve the thread (`None` when it could not be fetched).
    pub node_id: Option<String>,
    /// Avatar URL of each comment's author, parallel to `comments` (empty string when unknown).
    pub avatars: Vec<String>,
}
impl Thread {
    /// The id to pass to `resolve` for this host, if resolving is possible.
    pub fn resolve_id(&self, kind: Kind) -> Option<&str> {
        match kind {
            Kind::GitLab => Some(self.id.as_str()),
            Kind::GitHub => self.node_id.as_deref(),
        }
    }
}

/// One comment posted on its own, outside a review.
#[derive(Debug, Clone, PartialEq)]
pub enum NewComment {
    Inline(InlineComment),
    General(String),
}

/// What a `submit` that did not finish left on the host, as positions in the [`Submission`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Published {
    /// Indexes of `comments` that are posted.
    pub comments: Vec<usize>,
    pub summary: bool,
    /// Indexes of `general` that are posted.
    pub general: Vec<usize>,
    /// The host could not be asked what it took: anything may be posted.
    pub unknown: bool,
}

#[derive(Debug)]
pub enum Error {
    Unauthorized,
    RateLimited(Option<u64>),
    Offline(String),
    Unsupported(&'static str),
    Http(u16, String),
    /// Part of a review is posted and the rest is not; retrying everything would post that part twice.
    Partial {
        published: Published,
        cause: String,
    },
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Error::Unauthorized => write!(f, "unauthorized: check or renew the access token"),
            Error::RateLimited(Some(s)) => write!(f, "rate limited, retry in {s}s"),
            Error::RateLimited(None) => write!(f, "rate limited"),
            Error::Offline(e) => write!(f, "offline or unreachable: {e}"),
            Error::Unsupported(w) => write!(f, "not supported by this host: {w}"),
            Error::Http(c, b) => write!(f, "http {c}: {b}"),
            Error::Partial { cause, .. } => {
                write!(f, "only part of the review was posted: {cause}")
            }
        }
    }
}
impl std::error::Error for Error {}
/// Prefix of the error body when GitLab refused the approval itself, after the review's comments were already published.
pub(crate) const APPROVAL_STEP: &str = "approval step: ";

/// Whether a failed `submit` failed at GitLab's approval call, after the review's comments were already published.
pub fn is_approval_step(e: &Error) -> bool {
    matches!(e, Error::Http(_, b) if b.starts_with(APPROVAL_STEP))
}

/// The host's reasons as separate lowercase strings: GitHub's `message` and each `errors` entry, GitLab's `message` / `error`; the raw text otherwise.
fn host_reasons(body: &str) -> Vec<String> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(body) else {
        return vec![body.trim().to_lowercase()];
    };
    let mut parts: Vec<String> = vec![];
    for k in ["message", "error"] {
        match &v[k] {
            serde_json::Value::String(t) => parts.push(t.clone()),
            o if o.is_object() || o.is_array() => parts.push(o.to_string()),
            _ => {}
        }
    }
    if let Some(a) = v["errors"].as_array() {
        for e in a {
            match e {
                serde_json::Value::String(t) => parts.push(t.clone()),
                o => {
                    if let Some(m) = o["message"].as_str() {
                        parts.push(m.to_string())
                    }
                }
            }
        }
    }
    if parts.is_empty() {
        parts.push(body.trim().to_string())
    }
    parts.into_iter().map(|p| p.to_lowercase()).collect()
}
/// What the host said, for the tail of a message.
fn host_said(body: &str) -> String {
    host_reasons(body).join("; ")
}

/// Turns a failed review submission into the actual reason, per verdict and host, instead of a bare "http 422".
/// `Unauthorized` is left to the caller (it usually does mean the token). Only specific phrases are recognised; anything else gets a
/// generic sentence that quotes the host.
pub fn explain_submit_error(kind: &Kind, verdict: Verdict, e: &Error) -> String {
    let what = match verdict {
        Verdict::Approve => "approve",
        Verdict::RequestChanges => "request changes on",
        Verdict::Comment => "comment on",
    };
    let (code, body) = match e {
        Error::Http(c, b) => (*c, b.as_str()),
        Error::RateLimited(_)
        | Error::Offline(_)
        | Error::Unauthorized
        | Error::Unsupported(_)
        | Error::Partial { .. } => return e.to_string(),
    };
    let host = match kind {
        Kind::GitHub => "GitHub",
        Kind::GitLab => "GitLab",
    };
    if *kind == Kind::GitLab {
        if let Some(b) = body.strip_prefix(APPROVAL_STEP) {
            // the comments went out before the approval call, so resubmitting would post them twice
            return format!("Your comments were posted, but GitLab refused the approval: you may be the author, may have approved already, or may not be an eligible approver. Do not submit again, it would post the comments twice; delete your local drafts instead. (GitLab said: {})", host_said(b));
        }
    }
    let rs = host_reasons(body);
    let any = |phrases: &[&str]| rs.iter().any(|r| phrases.iter().any(|p| r.contains(p)));
    let tail = format!(" ({host} said: {})", rs.join("; "));
    match kind {
        Kind::GitHub => {
            if verdict != Verdict::Comment && any(&["your own pull request"]) {
                return format!("You cannot {what} your own pull request. Choose Comment instead.");
            }
            if code == 404 {
                return format!("GitHub says this pull request was not found, which for a private repository usually means the token may not review it. Give the token pull-request write access.{tail}");
            }
            if code == 403 {
                return format!("Your token is not allowed to {what} this pull request. It needs write access to pull requests on this repository (a fine-grained token needs \"Pull requests: Read and write\").{tail}");
            }
            if any(&["commit_id"]) {
                return format!("The pull request moved to a newer head than the one under review. Move to the latest commits first, then finish the review again.{tail}");
            }
            if any(&[
                "closed pull request",
                "pull request is closed",
                "merged pull request",
                "already merged",
            ]) {
                return format!("This pull request is closed or merged, so GitHub no longer accepts that review.{tail}");
            }
            if rs.iter().any(|r| {
                r.contains("body") && (r.contains("can't be blank") || r.contains("is required"))
            }) {
                return match verdict { Verdict::RequestChanges => format!("GitHub requires a summary when you request changes. Write one in the summary box.{tail}"), _ => format!("GitHub refused an empty review. Add a summary or at least one comment.{tail}") };
            }
            if any(&["part of the diff", "could not be resolved", "diff hunk"]) {
                return format!("Some inline comments point at lines that are not part of the pull request's diff on GitHub (the file or lines may have changed). Move to the latest commits or delete the comments that no longer fit.{tail}");
            }
            if code == 422 {
                return format!("GitHub rejected the review and cannot {what} it right now.{tail}");
            }
            format!("GitHub could not {what} this pull request (http {code}).{tail}")
        }
        Kind::GitLab => {
            if code == 403 {
                return format!("Your token is not allowed to {what} this merge request. It needs the api scope and at least Reporter access to the project.{tail}");
            }
            if code == 404 {
                return format!("GitLab says this merge request or project was not found, which usually means the token may not see it.{tail}");
            }
            if any(&["line_code", "position is invalid", "not part of the diff"]) {
                return format!("Some inline comments point at lines that are not in the merge request's diff on GitLab (the file or lines may have changed). Move to the latest commits or delete the comments that no longer fit.{tail}");
            }
            if any(&[
                "merge request is closed",
                "closed merge request",
                "already merged",
            ]) {
                return format!("This merge request is closed or merged, so GitLab no longer accepts the review.{tail}");
            }
            if code == 422 || code == 400 {
                return format!("GitLab rejected the review and cannot {what} it right now.{tail}");
            }
            format!("GitLab could not {what} this merge request (http {code}).{tail}")
        }
    }
}

/// Page in the browser that shows this MR's CI (checks on GitHub, pipelines on GitLab).
pub fn ci_page(kind: &Kind, web_url: &str) -> String {
    match kind {
        Kind::GitHub => format!("{web_url}/checks"),
        Kind::GitLab => format!("{web_url}/pipelines"),
    }
}

/// What the app does about an error. Offline keeps local review fully usable; drafts are never lost.
#[derive(Debug, PartialEq)]
pub enum Action {
    Relogin,
    RetryAfter(u64),
    WorkOffline,
    HideControl,
    ShowMessage,
}

impl Error {
    pub fn action(&self) -> Action {
        match self {
            Error::Unauthorized => Action::Relogin,
            Error::RateLimited(s) => Action::RetryAfter(s.unwrap_or(60)),
            Error::Offline(_) => Action::WorkOffline,
            Error::Unsupported(_) => Action::HideControl,
            Error::Http(..) | Error::Partial { .. } => Action::ShowMessage,
        }
    }
}

pub type Result<T> = std::result::Result<T, Error>;

#[async_trait]
pub trait Provider: Send + Sync {
    async fn mr_info(&self, r: &MrRef) -> Result<MrInfo>;
    async fn threads(&self, r: &MrRef) -> Result<Vec<Thread>>;
    /// Posts everything or nothing; where the host cannot promise that, fails with [`Error::Partial`].
    async fn submit(&self, r: &MrRef, s: &Submission) -> Result<()>;
    async fn ci(&self, r: &MrRef, head_sha: &str) -> Result<Ci>;
    /// `ci` with the job list.
    async fn ci_report(&self, r: &MrRef, head_sha: &str) -> Result<CiReport>;
    /// Whether commit `old` is in the history of `new` (false after a force-push, or when the host no longer has `old`).
    async fn is_ancestor(&self, r: &MrRef, old: &str, new: &str) -> Result<bool>;
    async fn request_review(&self, r: &MrRef, users: &[String]) -> Result<()>;
    /// Sync a viewed mark to the host; hosts without support return `Unsupported` and the mark stays local.
    async fn set_viewed(&self, r: &MrRef, path: &str, viewed: bool) -> Result<()>;
    async fn list_open(&self, project: &str) -> Result<Vec<(u64, String)>>;
    /// Posts one comment now, on its own. Never touches the user's other pending drafts on the host.
    async fn post_comment(&self, _r: &MrRef, _head_sha: &str, _c: &NewComment) -> Result<()> {
        Err(Error::Unsupported("single comments"))
    }
    /// Thread actions go to the host immediately, outside the pending review.
    async fn reply(&self, _r: &MrRef, _thread: &str, _body: &str) -> Result<()> {
        Err(Error::Unsupported("reply"))
    }
    async fn resolve(&self, _r: &MrRef, _thread: &str, _resolved: bool) -> Result<()> {
        Err(Error::Unsupported("resolve"))
    }
    async fn react(&self, _r: &MrRef, _thread: &str, _comment: &str, _emoji: &str) -> Result<()> {
        Err(Error::Unsupported("reactions"))
    }
    /// Which of `comments` you have reacted to with `emoji` (ids as in `Thread::comment_ids`). Capped at 100 comments.
    async fn my_reactions(
        &self,
        _r: &MrRef,
        _comments: &[String],
        _emoji: &str,
    ) -> Result<Vec<String>> {
        Err(Error::Unsupported("reactions"))
    }
    /// Removes your own reaction `emoji` from a comment.
    async fn unreact(&self, _r: &MrRef, _thread: &str, _comment: &str, _emoji: &str) -> Result<()> {
        Err(Error::Unsupported("remove reaction"))
    }
    async fn edit_comment(
        &self,
        _r: &MrRef,
        _thread: &str,
        _comment: &str,
        _body: &str,
    ) -> Result<()> {
        Err(Error::Unsupported("edit"))
    }
    async fn delete_comment(&self, _r: &MrRef, _thread: &str, _comment: &str) -> Result<()> {
        Err(Error::Unsupported("delete"))
    }
    /// Login of the authenticated user.
    async fn current_user(&self) -> Result<String>;
    /// The user's own merge/pull requests by role and state (needs a token).
    async fn my_reviews(&self, host: &str, role: Role, state: StateFilter)
        -> Result<Vec<RemoteMr>>;
    /// Open MR/PR number whose source branch is `branch`, for attaching a local-branch review.
    async fn find_for_branch(&self, project: &str, branch: &str) -> Result<Option<u64>>;
}

/// Items per page asked of list endpoints, and the most pages read.
pub(crate) const PAGE: usize = 100;
pub(crate) const MAX_PAGES: usize = 50;

pub(crate) async fn check(
    resp: std::result::Result<reqwest::Response, reqwest::Error>,
) -> Result<reqwest::Response> {
    let resp = resp.map_err(|e| Error::Offline(e.without_url().to_string()))?;
    let c = resp.status().as_u16();
    match c {
        200..=299 => Ok(resp),
        401 => Err(Error::Unauthorized),
        429 => Err(Error::RateLimited(retry_after(resp.headers()))),
        // GitHub answers 403 for both limits: the primary one with nothing remaining, the secondary one with `retry-after`
        403 if resp.headers().contains_key("retry-after")
            || resp
                .headers()
                .get("x-ratelimit-remaining")
                .map(|v| v == "0")
                .unwrap_or(false) =>
        {
            Err(Error::RateLimited(retry_after(resp.headers())))
        }
        _ => Err(Error::Http(
            c,
            resp.text()
                .await
                .unwrap_or_default()
                .chars()
                .take(300)
                .collect(),
        )),
    }
}

/// Seconds to wait: `retry-after`, else the time left until the limit resets.
fn retry_after(h: &reqwest::header::HeaderMap) -> Option<u64> {
    let num = |k: &str| {
        h.get(k)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.parse::<u64>().ok())
    };
    num("retry-after").or_else(|| {
        let reset = num("x-ratelimit-reset").or_else(|| num("ratelimit-reset"))?;
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .ok()?
            .as_secs();
        Some(reset.saturating_sub(now).max(1))
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn submit_errors_explain_the_reason() {
        let own = Error::Http(422, r#"{"message":"Unprocessable Entity","errors":["Review Can not approve your own pull request"]}"#.into());
        let m = explain_submit_error(&Kind::GitHub, Verdict::Approve, &own);
        assert!(
            m.contains("cannot approve your own") && m.contains("Choose Comment"),
            "{m}"
        );
        assert!(
            explain_submit_error(&Kind::GitHub, Verdict::RequestChanges, &own)
                .contains("request changes on your own")
        );
        // comment verdict: not about authorship
        let blank = Error::Http(
            422,
            r#"{"message":"Unprocessable Entity","errors":["Body can't be blank"]}"#.into(),
        );
        assert!(
            explain_submit_error(&Kind::GitHub, Verdict::RequestChanges, &blank)
                .contains("requires a summary")
        );
        assert!(
            explain_submit_error(&Kind::GitHub, Verdict::Comment, &blank).contains("empty review")
        );
        let diff = Error::Http(422, r#"{"message":"Unprocessable Entity","errors":["Pull request review thread line must be part of the diff"]}"#.into());
        assert!(explain_submit_error(&Kind::GitHub, Verdict::Comment, &diff)
            .contains("not part of the pull request's diff"));
        assert!(explain_submit_error(
            &Kind::GitHub,
            Verdict::Approve,
            &Error::Http(403, "{}".into())
        )
        .contains("Pull requests"));
        // GitLab answers a refused approval with 401 after the comments are already published: say so, keep the host's words, do not advise resubmitting
        let m = explain_submit_error(
            &Kind::GitLab,
            Verdict::Approve,
            &Error::Http(
                401,
                format!(r#"{APPROVAL_STEP}{{"message":"401 Unauthorized: not allowed"}}"#),
            ),
        );
        assert!(
            m.contains("comments were posted")
                && m.contains("Do not submit again")
                && m.contains("not allowed"),
            "{m}"
        );
        assert!(!m.contains("Nothing was posted"));
        // a 401 from an earlier step (no approval marker) is not that case
        assert!(!explain_submit_error(
            &Kind::GitLab,
            Verdict::Approve,
            &Error::Http(403, "{}".into())
        )
        .contains("comments were posted"));
        // unknown failures still carry the host's own words
        let m = explain_submit_error(
            &Kind::GitLab,
            Verdict::Comment,
            &Error::Http(500, r#"{"message":"boom"}"#.into()),
        );
        assert!(m.contains("boom") && m.contains("http 500"), "{m}");
        assert_eq!(
            explain_submit_error(
                &Kind::GitHub,
                Verdict::Comment,
                &Error::RateLimited(Some(5))
            ),
            "rate limited, retry in 5s"
        );
        // unrelated 422s that merely contain loose words are not mistaken for the specific cases
        for body in [
            r#"{"message":"Validation Failed","errors":["Issue author association is blocked"]}"#,
            r#"{"message":"Validation Failed","errors":["file path is too long","closed-source notice","position of the moon"]}"#,
            r#"{"message":"Validation Failed","errors":["Review body encoding is invalid"]}"#,
        ] {
            let m = explain_submit_error(
                &Kind::GitHub,
                Verdict::Approve,
                &Error::Http(422, body.into()),
            );
            assert!(
                m.starts_with("GitHub rejected the review")
                    && !m.contains("your own")
                    && !m.contains("diff")
                    && !m.contains("closed or merged")
                    && !m.contains("summary"),
                "{m}"
            );
        }
        let m = explain_submit_error(
            &Kind::GitLab,
            Verdict::Comment,
            &Error::Http(
                422,
                r#"{"message":"author path position diff closed merged"}"#.into(),
            ),
        );
        assert!(m.starts_with("GitLab rejected the review"), "{m}");
    }

    use super::*;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};
    #[tokio::test]
    async fn avatar_token_is_not_sent_to_a_redirect_target() {
        let (a, b) = (MockServer::start().await, MockServer::start().await);
        Mock::given(method("GET"))
            .and(path("/img"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(vec![1u8, 2, 3]))
            .mount(&b)
            .await;
        Mock::given(method("GET"))
            .and(path("/av"))
            .respond_with(
                ResponseTemplate::new(302).insert_header("location", format!("{}/img", b.uri())),
            )
            .mount(&a)
            .await;
        // a redirect to another origin is not followed, so the token header never reaches it
        assert!(fetch_avatar_from(
            &format!("{}/av", a.uri()),
            Some(("PRIVATE-TOKEN", "secret")),
            false
        )
        .await
        .is_err());
        assert!(b.received_requests().await.unwrap().is_empty());
        // without a token redirects are followed as usual
        assert_eq!(
            fetch_avatar_from(&format!("{}/av", a.uri()), None, false)
                .await
                .unwrap(),
            vec![1u8, 2, 3]
        );
        // a same-origin redirect keeps working with a token
        Mock::given(method("GET"))
            .and(path("/same"))
            .respond_with(ResponseTemplate::new(302).insert_header("location", "/real"))
            .mount(&a)
            .await;
        Mock::given(method("GET"))
            .and(path("/real"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(vec![9u8]))
            .mount(&a)
            .await;
        assert_eq!(
            fetch_avatar_from(
                &format!("{}/same", a.uri()),
                Some(("PRIVATE-TOKEN", "secret")),
                false
            )
            .await
            .unwrap(),
            vec![9u8]
        );
    }
    #[test]
    fn avatar_urls_from_a_self_hosted_gitlab_can_be_fetched() {
        let gl = |u| avatar_url(&Kind::GitLab, "git.corp:8443", u);
        let want = "https://git.corp:8443/uploads/-/system/user/avatar/1/a.png?width=80";
        for reported in [
            "/uploads/-/system/user/avatar/1/a.png?width=80",
            "http://git.corp:8443/uploads/-/system/user/avatar/1/a.png?width=80",
            "https://gitlab.internal/uploads/-/system/user/avatar/1/a.png?width=80",
            want,
        ] {
            assert_eq!(gl(reported), want, "{reported}");
        }
        assert_eq!(
            gl("http://www.gravatar.com/avatar/x?s=80"),
            "https://www.gravatar.com/avatar/x?s=80"
        );
        assert_eq!(gl("//cdn.example/x.png"), "https://cdn.example/x.png");
        assert_eq!(gl(""), "");
        assert_eq!(
            avatar_url(&Kind::GitHub, "ghe.corp", "https://cdn.example/uploads/x"),
            "https://cdn.example/uploads/x"
        );
    }

    #[tokio::test]
    async fn avatar_download_is_capped_even_without_content_length() {
        let s = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/big"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(vec![0u8; AVATAR_MAX + 1]))
            .mount(&s)
            .await;
        assert!(matches!(
            fetch_avatar_from(&format!("{}/big", s.uri()), None, false).await,
            Err(Error::Http(0, _))
        ));
        assert!(fetch_avatar("http://example.com/x.png", None)
            .await
            .is_err());
    }
    #[test]
    fn error_actions() {
        assert_eq!(Error::Unauthorized.action(), Action::Relogin);
        assert_eq!(Error::RateLimited(Some(5)).action(), Action::RetryAfter(5));
        assert_eq!(Error::RateLimited(None).action(), Action::RetryAfter(60));
        assert_eq!(Error::Offline("x".into()).action(), Action::WorkOffline);
        assert_eq!(Error::Unsupported("x").action(), Action::HideControl);
    }
    #[test]
    fn urls() {
        assert_eq!(
            parse_mr_url("https://github.com/o/r/pull/12/files").unwrap(),
            MrRef {
                kind: Kind::GitHub,
                host: "github.com".into(),
                project: "o/r".into(),
                number: 12
            }
        );
        let g = parse_mr_url("https://git.corp/a/b/c/-/merge_requests/9?x=1").unwrap();
        assert_eq!(
            (g.kind, g.project.as_str(), g.number),
            (Kind::GitLab, "a/b/c", 9)
        );
        assert!(parse_mr_url("http://github.com/o/r/pull/1").is_err());
        assert!(parse_mr_url("https://github.com/o/r").is_err());
        assert!(parse_mr_url("perusal://x").is_err());
    }
}
