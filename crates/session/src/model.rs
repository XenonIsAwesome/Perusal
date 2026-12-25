//! Opening reviews (local branch or remote MR/PR). Blocking; callers use a background task.
use crate::remote::{canonical, norm_state, provider, rt};
use crate::{data_dir, db_path, token_for, Error, Result};
use perusal_app::{graph::GraphVm, vm::ReviewVm};
use perusal_core::store::Store;
use perusal_providers::{Kind, MrRef};
use std::path::{Path, PathBuf};

/// What opening an updated request changed in the saved review: files whose viewed mark was dropped because they changed, and drafts
/// that could not follow their lines to the new head.
#[derive(Debug, Default, Clone)]
pub struct Moved {
    pub unmarked: Vec<String>,
    pub lost: usize,
}

pub struct Model {
    pub repo: PathBuf,
    pub base_sha: String,
    pub branch: String,
    /// The commit the displayed diff was built from. `branch` is a name for a local review and may move; this does not.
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

    /// The saved review is pinned to the head it was last opened on. When the request has a newer head: drop the viewed mark of every file
    /// that differs between the two heads (changed content is not reviewed content) and move drafts along with their lines.
    fn follow_head(&mut self) {
        let review = self.vm.review;
        let new_head = self.branch.clone();
        let Ok(old) = self.store.pinned_head(review) else {
            return;
        };
        if old.is_empty() || old == new_head {
            return;
        }
        let mut unmarked = vec![];
        for path in self.store.viewed(review).unwrap_or_default() {
            if perusal_gitops::show(&self.repo, &old, &path)
                != perusal_gitops::show(&self.repo, &new_head, &path)
            {
                match self.vm.files.iter().position(|f| f.path == path) {
                    Some(i) => self.vm.set_viewed(&self.store, i, false),
                    None => {
                        let _ = self.store.set_viewed(review, &path, false);
                    }
                }
                unmarked.push(path);
            }
        }
        let repo = self.repo.clone();
        let content = |f: &str, was_old: bool| {
            perusal_gitops::show(&repo, if was_old { &old } else { &new_head }, f)
        };
        let lost = self
            .store
            .move_head(review, &new_head, &content)
            .map(|l| l.len())
            .unwrap_or(0);
        self.vm.sync_review_state(&self.store);
        let _ = self.vm.refresh();
        self.moved = Some(Moved { unmarked, lost });
    }

    /// Opens a local branch review against `base` (default: the merge-base with the default branch).
    pub fn open_local(repo: &Path, branch: &str, base: Option<&str>) -> Result<Self> {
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
        let base_sha =
            perusal_gitops::local_base(repo, branch, base).map_err(Error::InvalidInput)?;
        let abs = repo.canonicalize().unwrap_or(repo.into());
        Self::finish(
            repo.into(),
            base_sha,
            branch.into(),
            &format!("local:{}#{branch}", abs.display()),
            format!("{branch} (local)"),
            None,
        )
    }

    /// The Refresh of a local review: `base` is the base of the diff on screen.
    pub fn refresh_local(repo: &Path, branch: &str, base: &str) -> Result<Self> {
        Self::open_local(repo, branch, Some(base))
    }

    /// Opens a remote MR/PR: host API for metadata, a partial clone cache for code.
    pub fn open_remote(url: &str) -> Result<Self> {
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
        perusal_gitops::git(
            &dir,
            &[
                "fetch",
                "--filter=blob:none",
                "origin",
                &format!("+refs/heads/{}:refs/perusal/base", info.base_ref),
            ],
        )?;
        let base_sha = perusal_gitops::merge_base(&dir, "refs/perusal/base", &head)?;
        let canon = canonical(&r);
        let mut m = Self::finish(
            dir,
            base_sha,
            head,
            &format!("remote:{canon}"),
            info.title.clone(),
            Some(canon),
        )?;
        if let Some(o) = crate::observe::observer() {
            o.learn_info(&r.kind, &r.host, &info);
        }
        m.info = Some(info.clone());
        m.web_url = Some(info.web_url.clone());
        m.mr_state = norm_state(&info.state);
        let _ = m.store.set_mr_state(m.vm.review, &m.mr_state);
        m.mr = Some(r);
        m.follow_head();
        Ok(m)
    }

    /// Moves a remote review from `old_head` to the MR's current head: fetches it, re-anchors drafts, drops viewed marks of
    /// changed files, then reopens the model so the view model reflects the stored state. The string says what happened.
    pub fn move_to_latest(url: &str, old_head: &str) -> Result<(Self, String)> {
        let m = Self::open_remote(url)?;
        if m.branch == old_head {
            return Ok((m, "Already on the latest commit.".into()));
        }
        let rep =
            perusal_app::movehead::move_review(&m.store, m.vm.review, &m.repo, old_head, &m.branch)
                .map_err(Error::Internal)?;
        let msg = perusal_app::movehead::summary(&rep);
        drop(m);
        Ok((Self::open_remote(url)?, msg))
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
