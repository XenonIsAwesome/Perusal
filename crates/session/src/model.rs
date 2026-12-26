//! Opening reviews (local branch or remote MR/PR). Blocking; callers use a background task.
use crate::remote::{canonical, norm_state, provider, rt};
use crate::{data_dir, db_path, token_for, Error, Result};
use perusal_app::{graph::GraphVm, movehead, vm::ReviewVm};
use perusal_core::store::Store;
use perusal_providers::{Kind, MrRef};
use std::path::{Path, PathBuf};

/// What opening an updated request changed in the saved review: files whose viewed mark was dropped because they changed, and drafts
/// that could not follow their lines to the new head.
#[derive(Debug, Default, Clone)]
pub struct Moved {
    pub unmarked: Vec<String>,
    /// Drafts newly or still without a place.
    pub lost: Vec<i64>,
    /// Drafts that have one.
    pub kept: usize,
    pub force_pushed: bool,
}

pub struct Model {
    pub repo: PathBuf,
    pub base_sha: String,
    pub branch: String,
    /// The commit the displayed diff was built from. `branch` is a name for a local review and may move; this does not.
    /// The saved review is pinned to it.
    pub head: String,
    pub store: Store,
    pub vm: ReviewVm,
    pub graph: GraphVm,
    pub title: String,
    pub remote: Option<String>,
    /// Set for remote reviews: which host, project and number to post the review to.
    pub mr: Option<MrRef>,
    /// Web address of the MR (CI page, links).
    pub web_url: Option<String>,
    /// MR state when opened (open, merged, closed).
    pub mr_state: String,
    /// Host metadata of the MR when it was opened (description for the overview).
    pub info: Option<perusal_providers::MrInfo>,
    /// Set when this open found the request on a newer head than the saved review.
    pub moved: Option<Moved>,
    /// Local reviews: the branch's commit now, when it is no longer the one the review is pinned to.
    pub behind: Option<String>,
}

/// The head (and the base recorded with it) a saved request review is still to be read at: the one it is pinned to, when the
/// host's head is another one and the cache still has the pinned commit.
fn pinned(repo: &Path, key: &str, host_head: &str) -> Result<Option<(String, String)>> {
    let internal = |e: &dyn std::fmt::Display| Error::Internal(e.to_string());
    let store = Store::open(&db_path()).map_err(|e| internal(&e))?;
    let Some(row) = crate::local::find_review(&store, key)? else {
        return Ok(None);
    };
    let pin = store.pinned_head(row.id).map_err(|e| internal(&e))?;
    let exists = |rev: &str| {
        let commit = format!("{rev}^{{commit}}");
        perusal_gitops::git(repo, &["rev-parse", "--verify", "-q", &commit]).is_ok()
    };
    if pin.is_empty() || pin == host_head || !exists(&pin) {
        return Ok(None);
    }
    let base = store.base_of(row.id).map_err(|e| internal(&e))?;
    let base = if exists(&base) { base } else { String::new() };
    Ok(Some((pin, base)))
}

impl Model {
    fn finish(
        repo: PathBuf,
        base_sha: String,
        rev: String,
        key: &str,
        title: String,
        remote: Option<String>,
    ) -> Result<Self> {
        // every read of the diff uses this commit, so it cannot drift when the branch moves
        let head = perusal_gitops::git(
            &repo,
            &["rev-parse", "--verify", &format!("{rev}^{{commit}}")],
        )?;
        let head = head.trim().to_string();
        let files = perusal_diff::index_range(&repo, &base_sha, &head)
            .map_err(|e| Error::Internal(e.to_string()))?;
        let store = Store::open(&db_path()).map_err(|e| Error::Internal(e.to_string()))?;
        let review = store
            .open_review(key, &title, &rev, files.len() as u32)
            .map_err(|e| Error::Internal(e.to_string()))?;
        // a name the user gave the review wins over the one derived from the branch or MR
        let title = store
            .review_title(review)
            .ok()
            .filter(|t| !t.is_empty())
            .unwrap_or(title);
        let mut vm = ReviewVm::new(&store, review, files);
        vm.content_src = Some((repo.clone(), base_sha.clone(), head.clone()));
        let graph = GraphVm::load(&repo, &base_sha, &head, 6).map_err(Error::Internal)?;
        Ok(Model {
            repo,
            base_sha,
            head,
            branch: rev,
            store,
            vm,
            graph,
            title,
            remote,
            mr: None,
            web_url: None,
            mr_state: String::new(),
            info: None,
            moved: None,
            behind: None,
        })
    }

    /// The saved review is pinned to the head it was last opened on. When the diff is now read at another head or base: drop the
    /// viewed mark of every file that differs (changed content is not reviewed content) and move drafts along with their lines.
    /// A draft that cannot follow keeps its numbers and is marked stale. `fallback_base` is the old base of a review that has
    /// none recorded.
    fn follow_head(&mut self, fallback_base: Option<&str>) {
        let review = self.vm.review;
        let new_head = self.head.clone();
        let Ok(old) = self.store.pinned_head(review) else {
            return;
        };
        // a merged review has nothing left to diff: its base says nothing, so it is neither compared nor recorded
        let empty = self.base_sha == new_head;
        let recorded = self.store.base_of(review).unwrap_or_default();
        let old_base = Some(recorded.as_str())
            .filter(|b| !b.is_empty())
            .or(fallback_base)
            .filter(|_| !empty)
            .unwrap_or(&self.base_sha)
            .to_string();
        let old_base = old_base.as_str();
        if old.is_empty() || (old == new_head && old_base == self.base_sha) {
            if !empty {
                let _ = self.store.set_base(review, &self.base_sha);
            }
            return;
        }
        let mut unmarked = vec![];
        let viewed = self.store.viewed(review).unwrap_or_default();
        let repo = self.repo.clone();
        let base = self.base_sha.clone();
        // read once for all the viewed files
        let changes = (!viewed.is_empty())
            .then(|| perusal_gitops::Changes::new(&repo, (old_base, &old), (&base, &new_head)));
        for path in viewed {
            if changes.as_ref().is_some_and(|c| c.file(&path)) {
                match self.vm.files.iter().position(|f| f.path == path) {
                    Some(i) => self.vm.set_viewed(&self.store, i, false),
                    None => {
                        let _ = self.store.set_viewed(review, &path, false);
                    }
                }
                unmarked.push(path);
            }
        }
        let anchored = self.store.drafts(review).map_or(0, |d| {
            d.iter()
                .filter(|d| d.file.is_some() && d.start_line.is_some())
                .count()
        });
        let mut lost = vec![];
        if old != new_head {
            let repo = self.repo.clone();
            let content = |f: &str, was_old: bool| {
                perusal_gitops::show(&repo, if was_old { &old } else { &new_head }, f)
            };
            lost = self
                .store
                .move_head(review, &new_head, &content)
                .unwrap_or_default();
        }
        lost.extend(
            movehead::follow_base(
                &self.store,
                review,
                &self.repo,
                &self.base_sha,
                &new_head,
                Some(old_base),
            )
            .unwrap_or_default(),
        );
        let force_pushed = old != new_head && !movehead::is_ancestor(&self.repo, &old, &new_head);
        self.vm.sync_review_state(&self.store);
        let _ = self.vm.refresh();
        self.moved = Some(Moved {
            unmarked,
            kept: anchored.saturating_sub(lost.len()),
            lost,
            force_pushed,
        });
    }

    /// Opens a local branch review against `base` (default: the merge-base with the default branch). A saved review is read at
    /// the commit it is pinned to, with `behind` set when the branch has moved since; [`Model::refresh_local`] takes the new commits.
    pub fn open_local(repo: &Path, branch: &str, base: Option<&str>) -> Result<Self> {
        Self::local(repo, branch, base, None)
    }

    /// The Refresh of a local review: moves it to the branch's tip and takes the merge-base again, so what the target branch
    /// brought in since is not part of the review. `shown_base` is the base of the diff on screen.
    pub fn refresh_local(repo: &Path, branch: &str, shown_base: &str) -> Result<Self> {
        Self::local(repo, branch, None, Some(shown_base))
    }

    /// `base` is a base the user picked now; without one the review's saved base, else the default branch, is used.
    fn local(
        repo: &Path,
        branch: &str,
        base: Option<&str>,
        shown_base: Option<&str>,
    ) -> Result<Self> {
        if !repo.exists() {
            return Err(Error::NotFound(format!(
                "{} is not a git repository",
                repo.display()
            )));
        }
        if !repo.join(".git").exists() && !repo.join("HEAD").exists() {
            return Err(Error::InvalidInput(format!(
                "{} is not a git repository",
                repo.display()
            )));
        }
        let key = crate::local::local_key(repo, branch);
        let store = Store::open(&db_path()).map_err(|e| Error::Internal(e.to_string()))?;
        let existing = crate::local::find_review(&store, &key)?;
        let remembered = existing
            .as_ref()
            .and_then(|_| crate::local::saved_base(&data_dir(), &key));
        let saved = match &existing {
            Some(r) => store
                .pinned_head(r.id)
                .map_err(|e| Error::Internal(e.to_string()))?,
            None => String::new(),
        };
        // a branch that does not exist is reported by `local_base` below
        let tip = crate::local::commit_of(repo, branch).unwrap_or_else(|| branch.to_string());
        let rev = if shown_base.is_some() {
            tip.clone()
        } else {
            crate::local::pinned_commit(repo, branch, &saved, &tip)
        };
        let previous = remembered.clone();
        let base_ref = base.map(String::from).or(remembered);
        let base_sha = perusal_gitops::local_base(repo, &rev, base_ref.as_deref()).map_err(|e| {
            Error::InvalidInput(match (&base_ref, base) {
                (Some(b), None) => format!(
                    "cannot use the base '{b}' saved with this review ({e}); open it again and name a base"
                ),
                _ => e,
            })
        })?;
        let mut m = Self::finish(
            repo.into(),
            base_sha,
            rev,
            &key,
            format!("{branch} (local)"),
            None,
        )?;
        m.branch = branch.into();
        if base.is_some() || existing.is_none() {
            crate::local::save_base(&data_dir(), &key, base)?;
        }
        if crate::local::is_pinned(branch, &saved) {
            let before = shown_base.map(String::from).or_else(|| {
                let against = previous.or_else(|| perusal_gitops::default_branch(repo).ok())?;
                movehead::base_before(repo, &against, &saved)
            });
            m.follow_head(before.as_deref());
        } else {
            m.store
                .set_head(m.vm.review, &m.head)
                .map_err(|e| Error::Internal(e.to_string()))?;
            if m.base_sha != m.head {
                m.store
                    .set_base(m.vm.review, &m.base_sha)
                    .map_err(|e| Error::Internal(e.to_string()))?;
            }
        }
        m.behind = (m.head != tip).then_some(tip);
        Ok(m)
    }

    /// Opens a remote MR/PR: host API for metadata, a partial clone cache for code. A saved review is read at the head it is
    /// pinned to, with `behind` set when the host has moved on; [`Model::follow_remote`] takes the new commits.
    pub fn open_remote(url: &str) -> Result<Self> {
        Self::open_remote_at(url, false)
    }

    /// [`Model::open_remote`] on the request's newest head: Refresh and "Move to latest".
    pub fn follow_remote(url: &str) -> Result<Self> {
        Self::open_remote_at(url, true)
    }

    fn open_remote_at(url: &str, follow: bool) -> Result<Self> {
        let r = perusal_providers::parse_mr_url(url).map_err(Error::InvalidInput)?;
        let token = token_for(&r.host);
        if let Some(t) = &token {
            perusal_gitops::set_auth(&r.host, t);
        }
        let p = provider(&r, token.clone().unwrap_or_default())?;
        let rt = rt()?;
        let info = rt.block_on(p.mr_info(&r)).map_err(|e| match (&e, &token) {
            (perusal_providers::Error::Http(404, _), None) => Error::AuthRequired {
                host: r.host.clone(),
                why: "not found (private repository?)".into(),
            },
            _ => Error::from_host(e, &r.host),
        })?;
        let norm =
            perusal_core::presets::normalize_remote(&format!("https://{}/{}", r.host, r.project));
        let dir = perusal_gitops::cache_dir(&data_dir().join("cache"), &norm);
        let clone_url = format!(
            "{}/{}.git",
            std::env::var("PERUSAL_GIT_BASE")
                .ok()
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| format!("https://{}", r.host)),
            r.project
        );
        perusal_gitops::ensure_clone(&clone_url, &dir).map_err(|e| {
            if token.is_none() {
                Error::AuthRequired {
                    host: r.host.clone(),
                    why: format!("clone failed: {e}"),
                }
            } else {
                Error::Internal(format!("clone failed: {e}"))
            }
        })?;
        let head = perusal_gitops::fetch_mr(&dir, r.kind == Kind::GitLab, r.number)?;
        crate::remote_review::fetch_target(&dir, &info)?;
        let canon = canonical(&r);
        let key = format!("remote:{canon}");
        let pin = if follow {
            None
        } else {
            pinned(&dir, &key, &head)?
        };
        let (read_at, base_sha) = match &pin {
            Some((at, base)) if !base.is_empty() => (at.clone(), base.clone()),
            _ => {
                let at = pin.as_ref().map_or_else(|| head.clone(), |p| p.0.clone());
                let base = crate::remote_review::request_base(&dir, &at, &info.base_sha)?;
                (at, base)
            }
        };
        let mut m = Self::finish(
            dir,
            base_sha,
            read_at,
            &key,
            info.title.clone(),
            Some(canon),
        )?;
        m.behind = pin.is_some().then_some(head);
        if let Some(o) = crate::observe::observer() {
            o.learn_info(&r.kind, &r.host, &info);
        }
        m.info = Some(info.clone());
        m.web_url = Some(info.web_url.clone());
        m.mr_state = norm_state(&info.state);
        let _ = m.store.set_mr_state(m.vm.review, &m.mr_state);
        m.mr = Some(r);
        let before = m
            .store
            .pinned_head(m.vm.review)
            .ok()
            .and_then(|old| movehead::base_before(&m.repo, "refs/perusal/base", &old));
        m.follow_head(before.as_deref());
        Ok(m)
    }

    /// Moves a remote review from `old_head` to the MR's current head. Opening it does the move (see `follow_head`); the string
    /// says what happened.
    pub fn move_to_latest(url: &str, old_head: &str) -> Result<(Self, String)> {
        let mut m = Self::follow_remote(url)?;
        if m.branch == old_head {
            return Ok((m, "Already on the latest commit.".into()));
        }
        // told here, so the view does not announce it a second time
        let moved = m.moved.take();
        let msg = movehead::summary(&match moved {
            Some(mv) => movehead::MoveReport {
                force_pushed: mv.force_pushed,
                kept: mv.kept,
                lost: mv.lost,
                unviewed: mv.unmarked,
            },
            None => Default::default(),
        });
        Ok((m, msg))
    }

    /// Reopens a review from the recent list using its stored key.
    pub fn reopen(key: &str) -> Result<Self> {
        if let Some(u) = key.strip_prefix("remote:") {
            return Self::open_remote(u);
        }
        let rest = key
            .strip_prefix("local:")
            .ok_or_else(|| Error::InvalidInput("unknown review kind".into()))?;
        let (path, branch) = rest
            .rsplit_once('#')
            .ok_or_else(|| Error::InvalidInput("bad review key".into()))?;
        Self::open_local(Path::new(path), branch, None)
    }
}

/// The project a review belongs to for per-project presets: the MR's repository, or what [`crate::local::project_of_repo`] says
/// about a local one. The same keys as the CLI's.
pub fn project_of(m: &Model) -> String {
    match &m.mr {
        Some(mr) => crate::remote_review::project_of(mr),
        None => crate::local::project_of_repo(&m.repo),
    }
}

/// The saved presets, the review's project key and, when presets.toml cannot be read or written, why. Presets the app saved
/// under the path as typed (a symlink, for a repository without an origin) are moved to the canonical key and written back,
/// so the CLI sees them too.
pub fn project_presets(m: &Model) -> (perusal_core::presets::Presets, String, Option<String>) {
    let (mut presets, mut problem) = match crate::try_load_presets() {
        Ok(p) => (p, None),
        Err(e) => (Default::default(), Some(e.to_string())),
    };
    let project = project_of(m);
    let typed = m.repo.display().to_string();
    // only absolute paths: a relative one such as `.` could have meant any repository
    if m.repo.is_absolute()
        && Path::new(&project).is_absolute()
        && presets.adopt_project(&typed, &project)
    {
        match crate::update_presets(|p| p.adopt_project(&typed, &project)) {
            Ok((written, _)) => presets = written,
            Err(e) => problem = Some(e.to_string()),
        }
    }
    (presets, project, problem)
}

/// Opens or closes a review's presets menu. Opening reads the presets again: the CLI or another window may have saved some.
/// `problem` says why they could not be read.
pub fn toggle_presets_menu(
    m: &Model,
    open: &mut bool,
    presets: &mut perusal_core::presets::Presets,
    problem: &mut Option<String>,
) {
    *open = !*open;
    if *open {
        (*presets, _, *problem) = project_presets(m);
    }
}
