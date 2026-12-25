//! Remote reviews (a GitHub pull request or GitLab merge request) on a database and data folder the caller chose.
//!
//! The counterpart of [`crate::local`] for requests on a host. `Model::open_remote` (the desktop app) reads the database from the process
//! environment and moves the review to the newest head by itself; a front end that takes `--db` and wants the review to stay where the
//! reviewer left it (the CLI) uses this module instead. Both write the same rows with the same keys (`remote:<canonical URL>`) into the
//! same partial-clone cache, so a review made here shows in the Recent list of the app.
//!
//! * [`open_remote`] fetches the request into the cache, indexes the files, pins the head and saves the host state. A review that
//!   already exists keeps its pinned head (unless `head` is given): new commits are reported by [`check`] and taken by [`update`].
//! * [`check`] compares the pinned head with the host: up to date, new commits, force-pushed, merged or closed.
//! * [`update`] moves the pinned head. Drafts follow their lines, viewed marks stay only on files that did not change.
//! * [`refresh`] runs [`check`] over several reviews and keeps going when one host fails.
//!
//! The host state (title, author, state, CI, the head the host had, the merge-base) is kept in `cli_remote_state.json` next to the
//! database, because the database has no columns for it. It is what lets later commands reopen a remote review without the network.
use crate::local::{self, Local};
use crate::remote::{canonical, norm_state, provider, rt};
use crate::{token_for, Error, Result};
use perusal_app::{banner, movehead, vm::ReviewVm};
use perusal_core::store::Store;
use perusal_providers::{Ci, Kind, MrInfo, MrRef};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

const STATE_FILE: &str = "cli_remote_state.json";
/// The ref the cache keeps the request's target branch under.
pub const BASE_REF: &str = "refs/perusal/base";

// ---- host state

/// What the host said about the request the last time we asked.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct HostState {
    pub title: String,
    pub author: String,
    /// `open`, `merged` or `closed`.
    pub state: String,
    /// `none`, `pending`, `running`, `passed`, `failed` or `canceled`.
    pub ci: String,
    pub base_ref: String,
    pub source_ref: String,
    pub web_url: String,
    /// The head the host had when we last asked.
    pub host_head: String,
    /// The merge-base of the target branch and the pinned head.
    pub base_sha: String,
    /// Unix seconds of the last contact with the host; 0 when the state was rebuilt from the cache.
    pub fetched_at: i64,
}

impl HostState {
    fn to_json(&self) -> Value {
        json!({
            "title": self.title, "author": self.author, "state": self.state, "ci": self.ci,
            "base_ref": self.base_ref, "source_ref": self.source_ref, "web_url": self.web_url,
            "host_head": self.host_head, "base_sha": self.base_sha, "fetched_at": self.fetched_at,
        })
    }
    fn from_json(v: &Value) -> HostState {
        let s = |k: &str| v[k].as_str().unwrap_or("").to_string();
        HostState {
            title: s("title"),
            author: s("author"),
            state: s("state"),
            ci: s("ci"),
            base_ref: s("base_ref"),
            source_ref: s("source_ref"),
            web_url: s("web_url"),
            host_head: s("host_head"),
            base_sha: s("base_sha"),
            fetched_at: v["fetched_at"].as_i64().unwrap_or(0),
        }
    }
    fn from_info(info: &MrInfo, ci: &Ci, base_sha: &str) -> HostState {
        HostState {
            title: info.title.clone(),
            author: info.author.clone(),
            state: norm_state(&info.state),
            ci: crate::remote::ci_label(ci).into(),
            base_ref: info.base_ref.clone(),
            source_ref: info.source_ref.clone(),
            web_url: info.web_url.clone(),
            host_head: info.head_sha.clone(),
            base_sha: base_sha.into(),
            fetched_at: now(),
        }
    }
}

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn read_states(data_dir: &Path) -> serde_json::Map<String, Value> {
    std::fs::read_to_string(data_dir.join(STATE_FILE))
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default()
}

/// The saved host state of the review with this key (`remote:<URL>`).
pub fn load_state(data_dir: &Path, key: &str) -> Option<HostState> {
    read_states(data_dir).get(key).map(HostState::from_json)
}

/// Remembers the host state of a review.
pub fn save_state(data_dir: &Path, key: &str, st: &HostState) -> Result<()> {
    let mut all = read_states(data_dir);
    all.insert(key.into(), st.to_json());
    write_states(data_dir, all)
}

/// Forgets the host state of a review (it was discarded).
pub fn forget_state(data_dir: &Path, key: &str) {
    let mut all = read_states(data_dir);
    if all.remove(key).is_some() {
        let _ = write_states(data_dir, all);
    }
}

fn write_states(data_dir: &Path, all: serde_json::Map<String, Value>) -> Result<()> {
    let path = data_dir.join(STATE_FILE);
    std::fs::create_dir_all(data_dir).map_err(|e| Error::Internal(e.to_string()))?;
    let text = serde_json::to_string_pretty(&Value::Object(all))
        .map_err(|e| Error::Internal(e.to_string()))?;
    std::fs::write(&path, text)
        .map_err(|e| Error::Internal(format!("cannot write {}: {e}", path.display())))
}

// ---- keys, cache, host access

/// The database key of a remote review, identical to the desktop app's.
pub fn review_key(mr: &MrRef) -> String {
    format!("remote:{}", canonical(mr))
}

/// The request a `remote:` key names.
pub fn mr_of_key(key: &str) -> Result<MrRef> {
    let url = key
        .strip_prefix("remote:")
        .ok_or_else(|| Error::InvalidInput(format!("{key} is not a remote review")))?;
    perusal_providers::parse_mr_url(url).map_err(Error::InvalidInput)
}

/// The project a remote review belongs to for per-project presets.
pub fn project_of(mr: &MrRef) -> String {
    format!("https://{}/{}", mr.host, mr.project)
}

/// Where the partial clone of the request's repository lives.
pub fn cache_for(data_dir: &Path, mr: &MrRef) -> PathBuf {
    let norm = perusal_core::presets::normalize_remote(&project_of(mr));
    perusal_gitops::cache_dir(&data_dir.join("cache"), &norm)
}

fn clone_url(mr: &MrRef) -> String {
    format!(
        "{}/{}.git",
        std::env::var("PERUSAL_GIT_BASE")
            .ok()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| format!("https://{}", mr.host)),
        mr.project
    )
}

fn token(mr: &MrRef) -> Result<String> {
    token_for(&mr.host).ok_or_else(|| crate::accounts::no_token(&mr.host))
}

/// Git failures that mean "could not reach the server" are `offline` (retryable), anything else is internal.
fn git_failure(what: &str, e: String) -> Error {
    let l = e.to_lowercase();
    if [
        "could not resolve host",
        "unable to access",
        "connection refused",
        "connection timed out",
        "failed to connect",
        "could not read from remote",
        "network is unreachable",
    ]
    .iter()
    .any(|p| l.contains(p))
    {
        Error::Offline(format!("{what}: {e}"))
    } else {
        Error::Internal(format!("{what}: {e}"))
    }
}

/// Asks the host about the request: its fields and the state of CI. Needs a token.
fn host_info(mr: &MrRef) -> Result<(MrInfo, Ci)> {
    let tok = token(mr)?;
    perusal_gitops::set_auth(&mr.host, &tok);
    let p = provider(mr, tok)?;
    let rt = rt()?;
    let info = rt
        .block_on(p.mr_info(mr))
        .map_err(|e| Error::from_host(e, &mr.host))?;
    let ci = rt.block_on(p.ci(mr, &info.head_sha)).unwrap_or(Ci::None);
    Ok((info, ci))
}

/// The request as the host has it now, without touching the cache.
pub fn peek(mr: &MrRef) -> Result<(MrInfo, Ci)> {
    host_info(mr)
}

/// Brings the head of the request and its target branch into the cache. Returns the cache and the head the host has.
fn fetch_code(data_dir: &Path, mr: &MrRef, info: &MrInfo) -> Result<(PathBuf, String)> {
    let dir = cache_for(data_dir, mr);
    perusal_gitops::ensure_clone(&clone_url(mr), &dir)
        .map_err(|e| git_failure("cannot clone the repository", e))?;
    let head = perusal_gitops::fetch_mr(&dir, mr.kind == Kind::GitLab, mr.number)
        .map_err(|e| git_failure("cannot fetch the request", e))?;
    fetch_target(&dir, info).map_err(|e| git_failure("cannot fetch the target branch", e))?;
    Ok((dir, head))
}

fn commit_exists(dir: &Path, rev: &str) -> bool {
    perusal_gitops::git(
        dir,
        &["rev-parse", "--verify", "-q", &format!("{rev}^{{commit}}")],
    )
    .is_ok()
}

fn resolve_commit(dir: &Path, rev: &str) -> Option<String> {
    perusal_gitops::git(
        dir,
        &["rev-parse", "--verify", "-q", &format!("{rev}^{{commit}}")],
    )
    .ok()
}

/// Where the diff of `head` starts: the merge-base with the target branch. A merged request is part of its target, where
/// that is `head` itself and the diff would be empty; then the merge-base with `host_base` is used (the commit the host
/// compares with, or the base this machine saved). `dir` must have [`BASE_REF`].
pub fn request_base(
    dir: &Path,
    head: &str,
    host_base: &str,
) -> std::result::Result<String, String> {
    let tip = perusal_gitops::merge_base(dir, BASE_REF, head)?;
    if tip != head || host_base.is_empty() {
        return Ok(tip);
    }
    if !commit_exists(dir, host_base) {
        let _ = perusal_gitops::git(dir, &["fetch", "--filter=blob:none", "origin", host_base]);
    }
    Ok(perusal_gitops::merge_base(dir, host_base, head).unwrap_or(tip))
}

/// Fetches the target branch of a request into [`BASE_REF`]. A merged request whose target was deleted since still has
/// the commit it was compared with.
pub(crate) fn fetch_target(dir: &Path, info: &MrInfo) -> std::result::Result<(), String> {
    let fetch = |from: &str| {
        perusal_gitops::git(
            dir,
            &[
                "fetch",
                "--filter=blob:none",
                "origin",
                &format!("+{from}:{BASE_REF}"),
            ],
        )
        .map(|_| ())
    };
    fetch(&format!("refs/heads/{}", info.base_ref)).or_else(|e| {
        if norm_state(&info.state) != "merged" || info.base_sha.is_empty() {
            return Err(e);
        }
        fetch(&info.base_sha).map_err(|_| e)
    })
}

fn base_for(dir: &Path, head: &str, host_base: &str) -> Result<String> {
    request_base(dir, head, host_base).map_err(|e| {
        Error::InvalidInput(format!(
            "cannot find where {} meets the target branch: {e}",
            &head[..head.len().min(12)]
        ))
    })
}

fn db(e: impl std::fmt::Display) -> Error {
    Error::Internal(format!("database: {e}"))
}

// ---- open

#[derive(Debug, Clone, Default)]
pub struct RemoteOpenOptions {
    /// Pin to this commit (any commit of the cache) instead of the saved pin or the host's head.
    pub head: Option<String>,
    /// Do not ask the host: reopen from the saved state and the cache.
    pub no_fetch: bool,
    /// Like `no_fetch`, and a review that needs the network fails with `offline` instead of `not_found`.
    pub offline: bool,
    /// Name the review.
    pub title: Option<String>,
}

/// An opened remote review.
pub struct RemoteReview {
    pub local: Local,
    pub mr: MrRef,
    pub host: HostState,
    /// The host was asked during this call.
    pub fetched: bool,
    /// The host has a head other than the one the review is pinned to (`review update` takes it).
    pub behind: bool,
}

/// Opens (creating it when new) the review of `mr`.
pub fn open_remote(
    store: &Store,
    data_dir: &Path,
    mr: &MrRef,
    o: &RemoteOpenOptions,
) -> Result<RemoteReview> {
    let key = review_key(mr);
    let canon = canonical(mr);
    let existing = local::find_review(store, &key)?;
    let stored_head = match &existing {
        Some(e) => Some(store.pinned_head(e.id).map_err(db)?).filter(|h| !h.is_empty()),
        None => None,
    };
    let dir = cache_for(data_dir, mr);
    let fetch = !(o.no_fetch || o.offline);
    let mut host_base = String::new();
    let (mut host, fetched, host_head) = if fetch {
        let (info, ci) = host_info(mr)?;
        host_base = info.base_sha.clone();
        let (_, host_head) = fetch_code(data_dir, mr, &info)?;
        (HostState::from_info(&info, &ci, ""), true, host_head)
    } else {
        let saved = load_state(data_dir, &key).or_else(|| {
            // a review the desktop app made: rebuild what we can from the row and the cache
            let (row, head) = (existing.as_ref()?, stored_head.as_ref()?);
            let saved_base = store.base_of(row.id).unwrap_or_default();
            let base = request_base(&dir, head, &saved_base).ok()?;
            Some(HostState {
                title: row.title.clone(),
                state: row.mr_state.clone(),
                host_head: head.clone(),
                base_sha: base,
                ..Default::default()
            })
        });
        match saved {
            Some(s) if existing.is_some() && dir.exists() => {
                let h = s.host_head.clone();
                (s, false, h)
            }
            _ if o.offline => {
                return Err(Error::Offline(format!(
                    "{canon} has not been opened on this machine yet, so opening it needs the network"
                )))
            }
            _ => {
                return Err(Error::NotFound(format!(
                    "{canon} has not been opened on this machine yet, so there is nothing to reopen without the network"
                )))
            }
        }
    };
    let pin = match &o.head {
        Some(h) => resolve_commit(&dir, h).ok_or_else(|| {
            Error::NotFound(format!(
                "commit '{h}' is not in the cache of {canon}; use a commit of the request, or `review update` first"
            ))
        })?,
        None => stored_head.clone().unwrap_or_else(|| host_head.clone()),
    };
    if !commit_exists(&dir, &pin) {
        return Err(Error::NotFound(format!(
            "the pinned commit {} is not in the cache of {canon}; run `review open {canon}` with network access to fetch it",
            &pin[..pin.len().min(12)]
        )));
    }
    let base = if fetched {
        base_for(&dir, &pin, &host_base)?
    } else {
        // The saved state may be older than what the app did since, so it comes last: the review's record for the pinned
        // commit, what the cache says for another one (unless that commit is already merged, where it says nothing).
        let known = match &existing {
            Some(e) if stored_head.as_deref() == Some(pin.as_str()) => {
                Some(store.base_of(e.id).map_err(db)?).filter(|b| !b.is_empty())
            }
            Some(_) => base_for(&dir, &pin, &host.base_sha)
                .ok()
                .filter(|b| *b != pin),
            None => None,
        };
        known
            .or_else(|| Some(host.base_sha.clone()).filter(|b| !b.is_empty()))
            .map_or_else(|| base_for(&dir, &pin, ""), Ok)?
    };
    host.base_sha = base.clone();
    let cached_for = existing.as_ref().map(|e| e.id);
    let (files, index) = crate::index::load(store, cached_for, &dir, &base, &pin)?;
    let default_title = if host.title.is_empty() {
        canon.clone()
    } else {
        host.title.clone()
    };
    let id = store
        .open_review(&key, &default_title, &pin, files.len() as u32)
        .map_err(db)?;
    crate::index::save(store, id, &base, &pin, index);
    let mut moved = None;
    if let Some(old) = stored_head.as_deref().filter(|s| *s != pin) {
        moved = Some(movehead::move_review(store, id, &dir, old, &pin).map_err(Error::Internal)?);
    }
    let fallback = stored_head.as_deref().and_then(|old| {
        load_state(data_dir, &key)
            .map(|s| s.base_sha)
            .filter(|b| !b.is_empty())
            .or_else(|| movehead::base_before(&dir, BASE_REF, old))
    });
    let lost = movehead::follow_base(store, id, &dir, &base, &pin, fallback.as_deref())
        .map_err(Error::Internal)?;
    if let Some(r) = &mut moved {
        r.also_lost(lost);
    }
    if let Some(t) = &o.title {
        store.rename_review(id, t).map_err(db)?;
    }
    if fetched {
        store.set_mr_state(id, &host.state).map_err(db)?;
    }
    save_state(data_dir, &key, &host)?;
    let title = store
        .review_title(id)
        .ok()
        .filter(|t| !t.is_empty())
        .unwrap_or(default_title);
    let mut vm = ReviewVm::new(store, id, files);
    vm.content_src = Some((dir.clone(), base.clone(), pin.clone()));
    vm.set_manual_paths(store.load_groups(id).map_err(db)?);
    vm.sync_review_state(store);
    let behind = !host.host_head.is_empty() && host.host_head != pin;
    Ok(RemoteReview {
        local: Local {
            id,
            key,
            repo: dir,
            branch: host.source_ref.clone(),
            base_ref: Some(host.base_ref.clone()).filter(|b| !b.is_empty()),
            base,
            rev: pin,
            title,
            created: existing.is_none(),
            moved,
            behind: None,
            vm,
        },
        mr: mr.clone(),
        host,
        fetched,
        behind,
    })
}

/// Opens the saved remote review `id` again from the saved state and the cache. Never touches the network.
pub fn open_saved_remote(store: &Store, data_dir: &Path, id: i64) -> Result<RemoteReview> {
    let row = local::find_review_by_id(store, id)?;
    let mr = mr_of_key(&row.key)?;
    open_remote(
        store,
        data_dir,
        &mr,
        &RemoteOpenOptions {
            no_fetch: true,
            ..Default::default()
        },
    )
}

// ---- check

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    UpToDate,
    NewCommits,
    ForcePushed,
    Merged,
    Closed,
}

impl Status {
    pub fn as_str(self) -> &'static str {
        match self {
            Status::UpToDate => "up_to_date",
            Status::NewCommits => "new_commits",
            Status::ForcePushed => "force_pushed",
            Status::Merged => "merged",
            Status::Closed => "closed",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct CheckReport {
    pub id: i64,
    pub target: String,
    pub status: Status,
    pub pinned: String,
    pub host_head: String,
    /// Commits the host has that the pin has not (new commits only).
    pub new_commits: usize,
    pub mr_state: String,
    pub ci: String,
}

fn remote_row(store: &Store, id: i64) -> Result<(perusal_core::store::RecentRow, MrRef)> {
    let row = local::find_review_by_id(store, id)?;
    let mr = mr_of_key(&row.key).map_err(|_| {
        Error::InvalidInput(format!(
            "review #{id} is a local branch; only a pull or merge request has a host to ask"
        ))
    })?;
    Ok((row, mr))
}

/// Asks the host whether the review's pinned head is still the request's head, and saves what it said (state, CI, head).
pub fn check(store: &Store, data_dir: &Path, id: i64) -> Result<CheckReport> {
    let (row, mr) = remote_row(store, id)?;
    let pinned = store.pinned_head(id).map_err(db)?;
    let (info, ci) = host_info(&mr)?;
    let mr_state = norm_state(&info.state);
    let dir = cache_for(data_dir, &mr);
    let mut new_commits = 0;
    let status = if mr_state == "merged" {
        Status::Merged
    } else if mr_state == "closed" {
        Status::Closed
    } else if pinned == info.head_sha {
        Status::UpToDate
    } else {
        // the ancestry question needs the new head in the cache
        fetch_code(data_dir, &mr, &info)?;
        match banner::banner(&mr_state, &pinned, &info.head_sha, &|a, b| {
            movehead::is_ancestor(&dir, a, b)
        }) {
            banner::Banner::NewCommits { .. } => {
                new_commits = perusal_gitops::git(
                    &dir,
                    &[
                        "rev-list",
                        "--count",
                        &format!("{pinned}..{}", info.head_sha),
                    ],
                )
                .ok()
                .and_then(|n| n.parse().ok())
                .unwrap_or(0);
                Status::NewCommits
            }
            banner::Banner::ForcePushed { .. } => Status::ForcePushed,
            _ => Status::UpToDate,
        }
    };
    let mut st = HostState::from_info(&info, &ci, "");
    st.base_sha = load_state(data_dir, &row.key)
        .map(|s| s.base_sha)
        .unwrap_or_default();
    store.set_mr_state(id, &mr_state).map_err(db)?;
    save_state(data_dir, &row.key, &st)?;
    Ok(CheckReport {
        id,
        target: canonical(&mr),
        status,
        pinned,
        host_head: info.head_sha,
        new_commits,
        mr_state,
        ci: st.ci,
    })
}

/// [`check`] over several reviews. One failing host does not stop the others; each result carries its own error.
pub fn refresh(store: &Store, data_dir: &Path, ids: &[i64]) -> Vec<(i64, Result<CheckReport>)> {
    ids.iter()
        .map(|&id| (id, check(store, data_dir, id)))
        .collect()
}

/// The ids of the saved remote reviews that are still being reviewed (not submitted) and whose request is not known to be over.
pub fn open_remote_ids(store: &Store) -> Result<Vec<i64>> {
    Ok(store
        .recent_rows()
        .map_err(db)?
        .into_iter()
        .filter(|r| {
            local::is_remote_key(&r.key)
                && r.state != "submitted"
                && r.mr_state != "merged"
                && r.mr_state != "closed"
        })
        .map(|r| r.id)
        .collect())
}

// ---- update

#[derive(Debug, Clone, PartialEq)]
pub struct UpdateReport {
    pub id: i64,
    pub target: String,
    pub from: String,
    pub to: String,
    /// The pin moves (or would move).
    pub changed: bool,
    pub dry_run: bool,
    pub force_pushed: bool,
    /// Drafts that stayed anchored, possibly on shifted lines.
    pub kept: usize,
    /// Drafts whose lines changed or vanished: they stay in the review, marked stale.
    pub lost: Vec<i64>,
    /// Files whose viewed mark stays.
    pub viewed_kept: usize,
    /// Files whose viewed mark goes because the file changed.
    pub unviewed: Vec<String>,
    pub files: usize,
    pub base: String,
}

/// Moves the pinned head to `to` (a commit of the cache) or, without it, to the head the host has now. With `dry_run` nothing is written.
/// `offline` forbids the network: only a `to` that the cache already has works then.
pub fn update(
    store: &Store,
    data_dir: &Path,
    id: i64,
    to: Option<&str>,
    dry_run: bool,
    offline: bool,
) -> Result<UpdateReport> {
    let (row, mr) = remote_row(store, id)?;
    let canon = canonical(&mr);
    let from = store.pinned_head(id).map_err(db)?;
    let dir = cache_for(data_dir, &mr);
    let local_to = to.and_then(|t| resolve_commit(&dir, t));
    let mut host_base = String::new();
    let new_head = match local_to {
        Some(h) => h,
        None => {
            if offline {
                return Err(Error::Offline(match to {
                    Some(t) => format!(
                        "{t} is not in the cache of {canon}, and fetching it needs the network"
                    ),
                    None => format!("asking {} for the newest head needs the network", mr.host),
                }));
            }
            let (info, ci) = host_info(&mr)?;
            host_base = info.base_sha.clone();
            let (_, host_head) = fetch_code(data_dir, &mr, &info)?;
            let mut st = HostState::from_info(&info, &ci, "");
            st.base_sha = load_state(data_dir, &row.key)
                .map(|s| s.base_sha)
                .unwrap_or_default();
            if !dry_run {
                store.set_mr_state(id, &st.state).map_err(db)?;
                save_state(data_dir, &row.key, &st)?;
            }
            match to {
                None => host_head,
                Some(t) => resolve_commit(&dir, t).ok_or_else(|| {
                    Error::NotFound(format!("commit '{t}' is not part of {canon}"))
                })?,
            }
        }
    };
    if host_base.is_empty() {
        host_base = load_state(data_dir, &row.key)
            .map(|s| s.base_sha)
            .unwrap_or_default();
    }
    let base = request_base(&dir, &new_head, &host_base)
        .or_else(|_| {
            load_state(data_dir, &row.key)
                .map(|s| s.base_sha)
                .filter(|b| !b.is_empty())
                .ok_or_else(|| "no base".to_string())
        })
        .map_err(|e| Error::InvalidInput(format!("cannot find the base of {new_head}: {e}")))?;
    let files = perusal_diff::index_range(&dir, &base, &new_head)
        .map_err(|e| Error::Internal(format!("cannot read the diff: {e}")))?;
    let changed = from != new_head;
    let fallback = load_state(data_dir, &row.key)
        .map(|s| s.base_sha)
        .filter(|b| !b.is_empty())
        .or_else(|| movehead::base_before(&dir, BASE_REF, &from));
    let mut rep = UpdateReport {
        id,
        target: canon,
        from: from.clone(),
        to: new_head.clone(),
        changed,
        dry_run,
        force_pushed: false,
        kept: 0,
        lost: vec![],
        viewed_kept: store.viewed(id).map_err(db)?.len(),
        unviewed: vec![],
        files: files.len(),
        base: base.clone(),
    };
    if !changed || from.is_empty() {
        if dry_run && !changed && base != new_head {
            let recorded = store.base_of(id).map_err(db)?;
            let old_base = Some(recorded).filter(|b| !b.is_empty()).or(fallback);
            if let Some(old) = old_base.filter(|b| *b != base) {
                rep.lost = movehead::old_side_moves(store, id, &dir, &old, &base, &new_head)
                    .map_err(Error::Internal)?
                    .into_iter()
                    .filter_map(|(d, to)| to.is_none().then_some(d.id))
                    .collect();
            }
        } else if !dry_run {
            if changed {
                store.move_head(id, &new_head, &|_, _| None).map_err(db)?;
            }
            // the target branch can move without the head
            rep.lost =
                movehead::follow_base(store, id, &dir, &base, &new_head, fallback.as_deref())
                    .map_err(Error::Internal)?;
            if base != new_head {
                if let Some(mut st) = load_state(data_dir, &row.key) {
                    st.base_sha = base;
                    save_state(data_dir, &row.key, &st)?;
                }
            }
        }
        return Ok(rep);
    }
    if dry_run {
        let recorded = store.base_of(id).map_err(db)?;
        let old_base = Some(recorded).filter(|b| !b.is_empty()).or(fallback);
        let bases = old_base.as_deref().map(|old| (old, base.as_str()));
        let p = preview_move(store, id, &dir, &from, &new_head, bases)?;
        rep.force_pushed = p.force_pushed;
        rep.kept = p.kept;
        rep.lost = p.lost;
        rep.unviewed = p.unviewed;
    } else {
        let mut m =
            movehead::move_review(store, id, &dir, &from, &new_head).map_err(Error::Internal)?;
        m.also_lost(
            movehead::follow_base(store, id, &dir, &base, &new_head, fallback.as_deref())
                .map_err(Error::Internal)?,
        );
        rep.force_pushed = m.force_pushed;
        rep.kept = m.kept;
        rep.lost = m.lost;
        rep.unviewed = m.unviewed;
        store
            .open_review(&row.key, &row.title, &new_head, files.len() as u32)
            .map_err(db)?;
        let mut st = load_state(data_dir, &row.key).unwrap_or_default();
        st.base_sha = base;
        save_state(data_dir, &row.key, &st)?;
    }
    rep.viewed_kept = rep.viewed_kept.saturating_sub(rep.unviewed.len());
    Ok(rep)
}

/// What [`movehead::move_review`] would do, without writing: the same rules, read only.
pub fn preview_move(
    store: &Store,
    review: i64,
    repo: &Path,
    old: &str,
    new: &str,
    bases: Option<(&str, &str)>,
) -> Result<movehead::MoveReport> {
    let content =
        |f: &str, was_old: bool| perusal_gitops::show(repo, if was_old { old } else { new }, f);
    let (mut kept, mut lost) = (0_usize, vec![]);
    for d in store.drafts(review).map_err(db)? {
        if d.stale {
            lost.push(d.id);
            continue;
        }
        let (Some(f), Some(a), Some(b)) = (&d.file, d.start_line, d.end_line) else {
            continue;
        };
        if d.old_side {
            // counted as kept unless the moving base leaves it behind (below)
            kept += 1;
            continue;
        }
        let moved = match (content(f, true), content(f, false)) {
            (Some(o), Some(n)) => perusal_diff::text::reanchor(&o, &n, (a, b)),
            _ => None,
        };
        if moved.is_some() {
            kept += 1;
        } else {
            lost.push(d.id);
        }
    }
    if let Some((old_base, new_base)) = bases.filter(|(o, n)| o != n && *n != new) {
        for (d, to) in movehead::old_side_moves(store, review, repo, old_base, new_base, new)
            .map_err(Error::Internal)?
        {
            if to.is_none() {
                kept = kept.saturating_sub(1);
                lost.push(d.id);
            }
        }
    }
    let unviewed = store
        .viewed(review)
        .map_err(db)?
        .into_iter()
        .filter(|p| content(p, true) != content(p, false))
        .collect();
    Ok(movehead::MoveReport {
        force_pushed: !movehead::is_ancestor(repo, old, new),
        kept,
        lost,
        unviewed,
    })
}

// ---- viewed sync

/// Tells the host which files are viewed. Only GitHub keeps viewed state; elsewhere the marks stay local (`Error::HostRefused`).
pub fn sync_viewed(mr: &MrRef, paths: &[String], viewed: bool) -> Result<usize> {
    if mr.kind != Kind::GitHub {
        return Err(Error::HostRefused(format!(
            "{} keeps no viewed state, so the marks stay on this machine",
            mr.host
        )));
    }
    let tok = token(mr)?;
    let p = provider(mr, tok)?;
    let rt = rt()?;
    for path in paths {
        rt.block_on(p.set_viewed(mr, path, viewed))
            .map_err(|e| Error::from_host(e, &mr.host))?;
    }
    Ok(paths.len())
}

/// The open request whose source branch is `branch`, looked up on the host the repository's `origin` points at.
/// `Ok(None)`: the host answered and there is none. Offline, rate limits and rejected tokens are errors, not "none".
pub fn find_branch_mr(
    repo: &Path,
    branch: &str,
    hosts: &[perusal_app::settings::HostCfg],
) -> Result<Option<(MrRef, String)>> {
    let url = perusal_gitops::git(repo, &["remote", "get-url", "origin"]).map_err(|_| {
        Error::InvalidInput(format!(
            "{} has no `origin` remote to look the branch up on",
            repo.display()
        ))
    })?;
    let (host, project) = perusal_app::hosts::parse_remote(&url).ok_or_else(|| {
        Error::InvalidInput(format!(
            "cannot read a host and project from the origin remote '{url}'"
        ))
    })?;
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
    let p = provider(&r, token_for(&host).unwrap_or_default())?;
    let found = rt()?
        .block_on(p.find_for_branch(&project, branch))
        .map_err(|e| Error::from_host(e, &host))?;
    Ok(found.map(|n| {
        let mr = MrRef { number: n, ..r };
        let web = canonical(&mr);
        (mr, web)
    }))
}

/// Asks the host to request a review from `users`.
pub fn request_review(mr: &MrRef, users: &[String]) -> Result<()> {
    crate::host_action(mr, crate::HostAct::RequestReview(users.to_vec()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_state_round_trips_through_the_state_file() {
        let d = tempfile::tempdir().unwrap();
        let st = HostState {
            title: "T".into(),
            author: "al".into(),
            state: "open".into(),
            ci: "passed".into(),
            base_ref: "main".into(),
            source_ref: "feat".into(),
            web_url: "https://h/o/r/pull/1".into(),
            host_head: "abc".into(),
            base_sha: "def".into(),
            fetched_at: 7,
        };
        assert_eq!(load_state(d.path(), "remote:x"), None);
        save_state(d.path(), "remote:x", &st).unwrap();
        save_state(d.path(), "remote:y", &HostState::default()).unwrap();
        assert_eq!(load_state(d.path(), "remote:x"), Some(st));
        forget_state(d.path(), "remote:x");
        assert_eq!(load_state(d.path(), "remote:x"), None);
        assert!(load_state(d.path(), "remote:y").is_some());
    }

    #[test]
    fn keys_and_cache_follow_the_apps_layout() {
        let mr = MrRef {
            kind: Kind::GitHub,
            host: "github.com".into(),
            project: "o/r".into(),
            number: 5,
        };
        assert_eq!(review_key(&mr), "remote:https://github.com/o/r/pull/5");
        assert_eq!(mr_of_key(&review_key(&mr)).unwrap(), mr);
        assert_eq!(
            mr_of_key("local:/x#y").unwrap_err().kind(),
            crate::ErrorKind::InvalidInput
        );
        let d = Path::new("/data");
        assert!(cache_for(d, &mr).starts_with("/data/cache"));
    }

    #[test]
    fn unreachable_servers_are_offline_not_internal() {
        let e = git_failure(
            "x",
            "fatal: unable to access 'https://h/': Could not resolve host: h".into(),
        );
        assert_eq!(e.kind(), crate::ErrorKind::Offline);
        assert_eq!(
            git_failure("x", "fatal: bad object".into()).kind(),
            crate::ErrorKind::Internal
        );
    }

    #[test]
    fn a_review_that_was_never_opened_cannot_open_without_the_network() {
        let d = tempfile::tempdir().unwrap();
        let store = Store::memory().unwrap();
        let mr = MrRef {
            kind: Kind::GitHub,
            host: "h".into(),
            project: "o/r".into(),
            number: 1,
        };
        let o = |offline: bool| RemoteOpenOptions {
            no_fetch: !offline,
            offline,
            ..Default::default()
        };
        assert_eq!(
            open_remote(&store, d.path(), &mr, &o(true))
                .err()
                .unwrap()
                .kind(),
            crate::ErrorKind::Offline
        );
        assert_eq!(
            open_remote(&store, d.path(), &mr, &o(false))
                .err()
                .unwrap()
                .kind(),
            crate::ErrorKind::NotFound
        );
    }

    #[test]
    fn preview_matches_what_a_move_does() {
        use crate::local::tests_support::{git, sample_repo};
        let r = sample_repo();
        let store = Store::memory().unwrap();
        let id = store
            .open_review("remote:https://h/o/r/pull/1", "t", "feat~1", 2)
            .unwrap();
        store.set_viewed(id, "a.txt", true).unwrap();
        store.set_viewed(id, "b.txt", true).unwrap();
        let _ = git; // the repo has the two commits already
        let (old, new) = (
            perusal_gitops::git(r.path(), &["rev-parse", "feat~1"]).unwrap(),
            perusal_gitops::git(r.path(), &["rev-parse", "feat"]).unwrap(),
        );
        let p = preview_move(&store, id, r.path(), &old, &new, None).unwrap();
        assert_eq!(p.unviewed, ["b.txt"], "b.txt changes in the second commit");
        assert!(!p.force_pushed);
        assert_eq!(
            store.viewed(id).unwrap().len(),
            2,
            "a preview writes nothing"
        );
        let m = movehead::move_review(&store, id, r.path(), &old, &new).unwrap();
        assert_eq!((m.kept, m.lost, m.unviewed), (p.kept, p.lost, p.unviewed));
    }

    /// PER-67: the line numbers of a draft that lost its place belong to older code, so no later move may map them.
    #[test]
    fn a_draft_that_lost_its_place_stays_marked_through_later_head_moves() {
        use crate::local::tests_support::git;
        let data = tempfile::tempdir().unwrap();
        let store = Store::memory().unwrap();
        let mr =
            perusal_providers::parse_mr_url("https://github.com/o/r/pull/1").expect("a request");
        let dir = cache_for(data.path(), &mr);
        std::fs::create_dir_all(&dir).unwrap();
        git(&dir, &["init", "-q"]);
        let commit = |text: &str| {
            std::fs::write(dir.join("f"), text).unwrap();
            git(&dir, &["add", "-A"]);
            git(&dir, &["commit", "-qm", "c"]);
            perusal_gitops::git(&dir, &["rev-parse", "HEAD"]).unwrap()
        };
        let base = commit("x\n");
        git(&dir, &["update-ref", BASE_REF, &base]);
        let first = commit("a\nb\nc\n");
        let key = format!("remote:{}", canonical(&mr));
        let id = store.open_review(&key, "t", &first, 1).unwrap();
        let draft = store
            .add_draft(id, Some("f"), Some((2, 2)), "d", false)
            .unwrap();
        let second = commit("a\nB\nc\n");
        let third = commit("top\na\nB\nc\n");

        let r = update(&store, data.path(), id, Some(&second), false, true).unwrap();
        assert_eq!(r.lost, [draft]);
        for dry_run in [true, false] {
            let r = update(&store, data.path(), id, Some(&third), dry_run, true).unwrap();
            assert_eq!((r.kept, r.lost), (0, vec![draft]), "dry run: {dry_run}");
        }
        let d = store.draft(id, draft).unwrap().unwrap();
        assert_eq!((d.start_line, d.stale), (Some(2), true));
    }

    /// Drafts on removed lines count lines of the base, so they follow it when the target branch moves; the preview agrees.
    #[test]
    fn old_side_drafts_follow_the_target_branch_and_the_preview_counts_them() {
        use crate::local::tests_support::git;
        const TEN: &str = "l1\nl2\nl3\nl4\nl5\nl6\nl7\nl8\nl9\nl10\n";
        let data = tempfile::tempdir().unwrap();
        let store = Store::memory().unwrap();
        let mr =
            perusal_providers::parse_mr_url("https://github.com/o/r/pull/2").expect("a request");
        let dir = cache_for(data.path(), &mr);
        std::fs::create_dir_all(&dir).unwrap();
        git(&dir, &["init", "-q", "-b", "main"]);
        let commit = |name: &str, text: &str| {
            std::fs::write(dir.join(name), text).unwrap();
            git(&dir, &["add", "-A"]);
            git(&dir, &["commit", "-qm", "c"]);
            perusal_gitops::git(&dir, &["rev-parse", "HEAD"]).unwrap()
        };
        let base = commit("c.txt", TEN);
        git(&dir, &["update-ref", BASE_REF, &base]);
        git(&dir, &["checkout", "-qb", "feat"]);
        let first = commit("c.txt", "gone\n");
        let key = format!("remote:{}", canonical(&mr));
        let id = store.open_review(&key, "t", &first, 1).unwrap();
        // the first `update` records the base the drafts are counted against
        update(&store, data.path(), id, Some(&first), false, true).unwrap();
        let old = |line| {
            store
                .add_draft_side(id, Some("c.txt"), Some((line, line)), "d", false, true)
                .unwrap()
        };
        let (moves, lost) = (old(5), old(9));
        git(&dir, &["checkout", "-q", "main"]);
        let target = commit("c.txt", &format!("top\n{}", TEN.replace("l9\n", "nine\n")));
        git(&dir, &["update-ref", BASE_REF, &target]);
        git(&dir, &["checkout", "-q", "feat"]);
        git(&dir, &["merge", "-q", "--no-edit", "-X", "ours", "main"]);
        let second = perusal_gitops::git(&dir, &["rev-parse", "HEAD"]).unwrap();

        for dry_run in [true, false] {
            let r = update(&store, data.path(), id, Some(&second), dry_run, true).unwrap();
            assert_eq!((r.kept, r.lost), (1, vec![lost]), "dry run: {dry_run}");
        }
        let d = store.draft(id, moves).unwrap().unwrap();
        assert_eq!((d.start_line, d.stale), (Some(6), false));
    }

    /// The target can move under an unchanged head: the preview and the update agree, and later offline reads keep the drafts.
    #[test]
    fn a_target_that_moves_under_an_unchanged_head_is_followed_and_stays_followed() {
        use crate::local::tests_support::git;
        const TEN: &str = "l1\nl2\nl3\nl4\nl5\nl6\nl7\nl8\nl9\nl10\n";
        let data = tempfile::tempdir().unwrap();
        let store = Store::memory().unwrap();
        let mr =
            perusal_providers::parse_mr_url("https://github.com/o/r/pull/3").expect("a request");
        let dir = cache_for(data.path(), &mr);
        std::fs::create_dir_all(&dir).unwrap();
        git(&dir, &["init", "-q", "-b", "main"]);
        let commit = |text: &str| {
            std::fs::write(dir.join("c.txt"), text).unwrap();
            git(&dir, &["add", "-A"]);
            git(&dir, &["commit", "-qm", "c"]);
            perusal_gitops::git(&dir, &["rev-parse", "HEAD"]).unwrap()
        };
        let base = commit(TEN);
        git(&dir, &["update-ref", BASE_REF, &base]);
        git(&dir, &["checkout", "-qb", "feat"]);
        let first = commit(&format!("top\n{}", TEN.replace("l9\n", "nine\n")));
        let head = commit("gone\n");
        let key = format!("remote:{}", canonical(&mr));
        let id = store.open_review(&key, "t", &head, 1).unwrap();
        let state = HostState {
            host_head: head.clone(),
            base_sha: base.clone(),
            ..Default::default()
        };
        save_state(data.path(), &key, &state).unwrap();
        let old = |line| {
            store
                .add_draft_side(id, Some("c.txt"), Some((line, line)), "d", false, true)
                .unwrap()
        };
        let (moves, lost) = (old(5), old(9));
        git(&dir, &["update-ref", BASE_REF, &first]);

        for dry_run in [true, false] {
            let r = update(&store, data.path(), id, Some(&head), dry_run, true).unwrap();
            assert_eq!(r.lost, [lost], "dry run: {dry_run}");
        }
        assert_eq!(load_state(data.path(), &key).unwrap().base_sha, first);

        // another front end recorded the base; an offline read with an older saved state must not move drafts back
        save_state(data.path(), &key, &state).unwrap();
        let o = RemoteOpenOptions {
            offline: true,
            ..Default::default()
        };
        open_remote(&store, data.path(), &mr, &o).unwrap();
        let d = store.draft(id, moves).unwrap().unwrap();
        assert_eq!((d.start_line, d.stale), (Some(6), false));

        // nor may a saved state decide the base of another commit than the pinned one
        let o = RemoteOpenOptions {
            offline: true,
            head: Some(first.clone() + "~0"),
            ..Default::default()
        };
        git(&dir, &["update-ref", BASE_REF, &base]);
        let r = open_remote(&store, data.path(), &mr, &o).unwrap();
        assert_eq!(r.local.base, base);
        save_state(
            data.path(),
            &key,
            &HostState {
                base_sha: first.clone(),
                ..state.clone()
            },
        )
        .unwrap();
        let o = RemoteOpenOptions {
            offline: true,
            head: Some(head.clone()),
            ..Default::default()
        };
        let r = open_remote(&store, data.path(), &mr, &o).unwrap();
        assert_eq!(r.local.base, base);
    }

    #[test]
    fn status_names_are_stable() {
        let names: Vec<_> = [
            Status::UpToDate,
            Status::NewCommits,
            Status::ForcePushed,
            Status::Merged,
            Status::Closed,
        ]
        .iter()
        .map(|s| s.as_str())
        .collect();
        assert_eq!(
            names,
            [
                "up_to_date",
                "new_commits",
                "force_pushed",
                "merged",
                "closed"
            ]
        );
    }
}
