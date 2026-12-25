//! Opening the review a command works on, for every command group that reads or changes a review.
//!
//! [`open`] resolves the target (`-r`, `PERUSAL_REVIEW`, the current review, the working directory), opens it through the session
//! layer on the shared database and returns an [`Opened`]: the store, the view model, the settings and the presets. Commands then
//! select files with [`Opened::select`] (see `crate::select` for the options) or walk the batches with [`Opened::navigation`].
//!
//! A target is a local branch or a remote request. A remote review is opened from the saved host state and the partial-clone cache,
//! never from the network: only `review open <URL>`, `review check|update|refresh` and `--refresh` ask the host. Everything else
//! (files, batches, viewed marks, selections) then works on a remote review exactly as on a local one, because the review is a
//! repository, a base and a pinned head either way.
use crate::ctx::Ctx;
use crate::error::{CliError, CliResult, Code};
use crate::target::{self, Sources, Target};
use perusal_app::settings::Settings;
use perusal_core::{presets::Presets, store::Store};
use perusal_providers::MrRef;
use perusal_session::local::{self, Local, OpenOptions};
use perusal_session::remote_review::{self, HostState, RemoteOpenOptions, RemoteReview};
use perusal_session::select::{self, Env, Fallback, Selected, Selection};
use perusal_session::{Error as SessionError, ErrorKind};
use serde_json::{json, Value};
use std::path::PathBuf;

/// A review opened for one command.
pub struct Opened {
    pub store: Store,
    pub local: Local,
    pub settings: Settings,
    pub presets: Presets,
    /// The project key for per-project presets (the origin remote, else the repository path).
    pub project: String,
    pub data_dir: PathBuf,
    /// Set for a pull or merge request: the request and what the host said last.
    pub remote: Option<Remote>,
}

/// The request behind a remote review.
#[derive(Debug, Clone)]
pub struct Remote {
    pub mr: MrRef,
    pub host: HostState,
    /// The host was asked while opening.
    pub fetched: bool,
    /// The host has a head other than the pinned one.
    pub behind: bool,
}

/// Maps a session error to a CLI error (same codes, a hint where the next step is obvious).
pub fn session_err(e: SessionError) -> CliError {
    match e {
        SessionError::InvalidInput(m) => CliError::invalid_input(m),
        SessionError::NotFound(m) => CliError::not_found(m),
        SessionError::AuthRequired { host, why } => {
            // the session's "no token" reason already begins with the prefix
            let prefix = format!("not signed in to {host}: ");
            let why = why.strip_prefix(&prefix).unwrap_or(&why);
            crate::cmds::auth::auth_required(&host, format!("{prefix}{why}"))
        }
        SessionError::Offline(m) => CliError::new(Code::Offline, m),
        SessionError::RateLimited {
            retry_after,
            message,
        } => CliError::new(Code::RateLimited, message).retry_after(retry_after),
        SessionError::HeadMoved(m) => {
            CliError::new(Code::HeadMoved, m).hint("perusal-cli review update")
        }
        SessionError::HostRefused(m) => CliError::new(Code::HostRefused, m),
        SessionError::PartlyPosted { message, .. } => {
            CliError::new(Code::HostRefused, message).hint("perusal-cli thread list")
        }
        SessionError::ApprovalRefused(m) => {
            CliError::new(Code::ApprovalRefused, m).hint("perusal-cli thread list")
        }
        SessionError::Internal(m) => CliError::internal(m),
    }
}

/// Like [`session_err`], and points a bad filter or sort at the language reference.
fn select_err(e: SessionError) -> CliError {
    let words_filter = e.kind() == ErrorKind::InvalidInput
        && (e.message().starts_with("filter:") || e.message().starts_with("sort:"));
    let ce = session_err(e);
    if words_filter {
        ce.hint("perusal-cli filter fields")
    } else {
        ce
    }
}

fn db_err(e: impl std::fmt::Display) -> CliError {
    CliError::internal(format!("database: {e}"))
}

/// The facts the target resolver needs from this command's context. `flag` overrides `-r` (for `review open <TARGET>`).
pub fn sources(ctx: &Ctx, flag: Option<&str>) -> Sources {
    let dir = ctx.repo_dir();
    let top = crate::repo::top_level(&dir);
    Sources {
        flag: flag
            .map(String::from)
            .or_else(|| ctx.g.review.clone().filter(|_| !ctx.g.review_from_env)),
        env: ctx.g.review.clone().filter(|_| ctx.g.review_from_env),
        current: ctx.state().current,
        repo_dir: Some(top.clone().unwrap_or(dir)),
        in_repo: top.is_some(),
        branch: top.as_deref().and_then(crate::repo::current_branch),
        home: std::env::var_os("HOME").map(PathBuf::from),
    }
}

/// A saved review by its number; a number that names none says where the numbers are listed.
fn saved_row(store: &Store, id: i64) -> CliResult<perusal_core::store::RecentRow> {
    local::find_review_by_id(store, id).map_err(|e| {
        let e = session_err(e);
        match e.code {
            Code::NotFound => e.hint("perusal-cli review list"),
            _ => e,
        }
    })
}

/// The saved review row a target names, without opening anything (works for remote reviews too).
pub fn row_of(ctx: &Ctx, store: &Store, t: &Target) -> CliResult<perusal_core::store::RecentRow> {
    match t {
        Target::Saved(id) => saved_row(store, *id),
        Target::Last => {
            let id = ctx.state().last.ok_or_else(|| {
                CliError::not_found("no review has been opened yet (@last)")
                    .hint("perusal-cli review open <target>")
            })?;
            saved_row(store, id)
        }
        Target::Local { repo, branch } => {
            let (Some(repo), Some(branch)) = (repo, branch) else {
                return Err(detached());
            };
            local::find_review(store, &local::local_key(repo, branch))
                .map_err(session_err)?
                .ok_or_else(|| {
                    CliError::not_found(format!(
                        "{}:{branch} has not been opened as a review",
                        repo.display()
                    ))
                    .hint(format!(
                        "perusal-cli review open {}:{branch}",
                        repo.display()
                    ))
                })
        }
        Target::Remote(r) => {
            let canon = match r.kind {
                perusal_providers::Kind::GitHub => {
                    format!("https://{}/{}/pull/{}", r.host, r.project, r.number)
                }
                perusal_providers::Kind::GitLab => format!(
                    "https://{}/{}/-/merge_requests/{}",
                    r.host, r.project, r.number
                ),
            };
            local::find_review(store, &format!("remote:{canon}"))
                .map_err(session_err)?
                .ok_or_else(|| {
                    CliError::not_found(format!("{canon} has not been opened as a review"))
                })
        }
    }
}

fn detached() -> CliError {
    CliError::invalid_input(
        "HEAD is detached, so the repository has no checked-out branch to review",
    )
    .hint("name the branch: perusal-cli review open :<branch>")
}

/// What a target opens: a local branch, or a remote request.
#[derive(Debug, Clone)]
pub enum Opening {
    Local(PathBuf, String),
    Remote(MrRef),
}

/// Which review a target names. A saved review (`#14`, `@last`) is looked up in the database; a request URL names its review by key.
fn opening_of(ctx: &Ctx, store: &Store, t: &Target) -> CliResult<Opening> {
    match t {
        Target::Remote(r) => Ok(Opening::Remote(r.clone())),
        Target::Local { repo, branch } => match (repo, branch) {
            (Some(r), Some(b)) => Ok(Opening::Local(r.clone(), b.clone())),
            _ => Err(detached()),
        },
        Target::Saved(_) | Target::Last => {
            let row = row_of(ctx, store, t)?;
            if local::is_remote_key(&row.key) {
                return remote_review::mr_of_key(&row.key)
                    .map(Opening::Remote)
                    .map_err(session_err);
            }
            local::parse_local_key(&row.key)
                .map(|(r, b)| Opening::Local(r, b))
                .ok_or_else(|| {
                    CliError::internal(format!("review #{} has an unreadable key", row.id))
                })
        }
    }
}

/// What the target (or `-r`, the current review, the working directory) names, without opening or creating anything.
pub fn opening(ctx: &mut Ctx, flag: Option<&str>) -> CliResult<Opening> {
    let r = target::resolve(&sources(ctx, flag))?;
    let store = ctx.open_store()?;
    opening_of(ctx, &store, &r.target)
}

/// The request a target names, for commands that talk to the host (`mr show`, `mr url`, `review check`...). `flag` is an explicit
/// target (a URL, `#14`...); `None` follows the resolution order. A local branch has no request: the error says how to find it.
pub fn resolve_mr(ctx: &mut Ctx, flag: Option<&str>) -> CliResult<MrRef> {
    let src = sources(ctx, flag);
    let r = target::resolve(&src)?;
    let store = ctx.open_store()?;
    match opening_of(ctx, &store, &r.target)? {
        Opening::Remote(mr) => Ok(mr),
        Opening::Local(repo, branch) => Err(CliError::invalid_input(format!(
            "{}:{branch} is a local branch, and a local branch has no pull or merge request of its own",
            repo.display()
        ))
        .hint("perusal-cli mr find   (looks for the request whose source branch is checked out), or name the request: github.com/o/r#12")),
    }
}

/// Resolves the target to a repository and branch without opening (or creating) anything.
pub fn resolve_local(ctx: &mut Ctx, flag: Option<&str>) -> CliResult<(PathBuf, String)> {
    let src = sources(ctx, flag);
    let r = target::resolve(&src)?;
    let store = ctx.open_store()?;
    match opening_of(ctx, &store, &r.target)? {
        Opening::Local(repo, branch) => Ok((repo, branch)),
        Opening::Remote(mr) => Err(CliError::invalid_input(format!(
            "{} is a pull or merge request, not a local branch",
            perusal_session::canonical(&mr)
        ))),
    }
}

fn short_sha(sha: &str) -> String {
    sha.chars().take(7).collect()
}

/// A local review is read at its pinned commit: says so when the branch is somewhere else.
pub fn warn_branch_moved(
    ctx: &mut Ctx,
    repo: &std::path::Path,
    branch: &str,
    pinned: &str,
    tip: &str,
) {
    ctx.out.warn(
        "branch_moved",
        &format!(
            "{branch} is at {} but this review reads {}; `perusal-cli review open {}:{branch}` takes the new commits",
            short_sha(tip),
            short_sha(pinned),
            repo.display()
        ),
    );
}

/// Opens the review the command works on. `flag` names it explicitly (`review open <TARGET>`); `None` follows the resolution order.
/// Does not change the current review. Records the review as `@last`.
pub fn open(ctx: &mut Ctx, flag: Option<&str>, o: &OpenOptions) -> CliResult<Opened> {
    let src = sources(ctx, flag);
    let r = target::resolve(&src)?;
    ctx.out
        .verbose(&format!("target {:?} (from {})", r.target, r.origin));
    let store = ctx.open_store()?;
    let data_dir = ctx.data_dir();
    let op = match opening_of(ctx, &store, &r.target)? {
        Opening::Local(repo, branch) => {
            let local =
                local::open_local(&store, &data_dir, &repo, &branch, o).map_err(session_err)?;
            if let Some(tip) = &local.behind {
                warn_branch_moved(ctx, &local.repo, &local.branch, &local.rev, tip);
            }
            let project = local::project_of_repo(&local.repo);
            Opened {
                store,
                settings: crate::cmds::config::read(ctx),
                presets: presets_or_warn(ctx),
                project,
                data_dir,
                local,
                remote: None,
            }
        }
        Opening::Remote(mr) => {
            // a saved remote review reopens from the saved state; only `review open <URL>` asks the host
            let key = remote_review::review_key(&mr);
            if local::find_review(&store, &key)
                .map_err(session_err)?
                .is_none()
            {
                let url = perusal_session::canonical(&mr);
                return Err(
                    CliError::not_found(format!("{url} has not been opened as a review"))
                        .hint(format!("perusal-cli review open {url}")),
                );
            }
            let ro = RemoteOpenOptions {
                no_fetch: true,
                title: o.title.clone(),
                head: o.head.clone(),
                ..Default::default()
            };
            let rr =
                remote_review::open_remote(&store, &data_dir, &mr, &ro).map_err(session_err)?;
            from_remote(ctx, store, data_dir, rr)
        }
    };
    let mut st = ctx.state();
    if st.last != Some(op.local.id) {
        st.last = Some(op.local.id);
        ctx.save_state(&mut st)?;
    }
    ctx.out.verbose(&format!(
        "review #{} {} base {} head {}",
        op.local.id, op.local.key, op.local.base, op.local.rev
    ));
    op.announce(ctx);
    Ok(op)
}

/// The saved presets. A file that cannot be read gives none, with a warning: the review's default preset is not applied.
fn presets_or_warn(ctx: &mut Ctx) -> Presets {
    perusal_session::try_load_presets().unwrap_or_else(|e| {
        ctx.out
            .warn("presets_unreadable", &format!("presets are ignored: {e}"));
        Presets::default()
    })
}

fn from_remote(ctx: &mut Ctx, store: Store, data_dir: PathBuf, rr: RemoteReview) -> Opened {
    Opened {
        store,
        settings: crate::cmds::config::read(ctx),
        presets: presets_or_warn(ctx),
        project: remote_review::project_of(&rr.mr),
        data_dir,
        remote: Some(Remote {
            mr: rr.mr,
            host: rr.host,
            fetched: rr.fetched,
            behind: rr.behind,
        }),
        local: rr.local,
    }
}

/// `review open <URL>`: fetches the request into the cache (unless `no_fetch`), pins the head and saves the host state.
pub fn open_remote_url(ctx: &mut Ctx, mr: &MrRef, o: &RemoteOpenOptions) -> CliResult<Opened> {
    let store = ctx.open_store()?;
    let data_dir = ctx.data_dir();
    if !(o.no_fetch || o.offline) {
        ctx.require_network(&format!("opening {}", perusal_session::canonical(mr)))?;
    }
    let o = RemoteOpenOptions {
        offline: o.offline || ctx.g.offline,
        ..o.clone()
    };
    ctx.out
        .progress(&format!("opening {}", perusal_session::canonical(mr)));
    let rr = remote_review::open_remote(&store, &data_dir, mr, &o).map_err(|e| {
        let ce = session_err(e);
        if ce.code == Code::NotFound && ce.hint.is_none() {
            ce.hint("perusal-cli review open <URL> (needs the network once)")
        } else {
            ce
        }
    })?;
    let op = from_remote(ctx, store, data_dir, rr);
    let mut st = ctx.state();
    if st.last != Some(op.local.id) {
        st.last = Some(op.local.id);
        ctx.save_state(&mut st)?;
    }
    op.announce(ctx);
    Ok(op)
}

/// The commit a ref points at, shortened (the ref itself when git cannot tell).
fn short(repo: &std::path::Path, rev: &str) -> String {
    perusal_gitops::git(
        repo,
        &["rev-parse", "--short=7", &format!("{rev}^{{commit}}")],
    )
    .unwrap_or_else(|_| rev.to_string())
}

impl Opened {
    /// Tells the output layer which review this is (the envelope's `review` object).
    pub fn announce(&self, ctx: &mut Ctx) {
        ctx.out.set_review(
            self.local.id,
            &self.target(),
            &short(&self.local.repo, &self.local.rev),
        );
    }

    /// `/path/to/repo:branch`, accepted again by `-r`.
    pub fn target(&self) -> String {
        perusal_session::reviews::target_of(&self.local.key)
    }

    /// Selects files (see `crate::select` and `perusal_session::select`). Warnings go to the output layer.
    pub fn select(
        &mut self,
        ctx: &mut Ctx,
        sel: &Selection,
        default: Fallback,
    ) -> CliResult<Selected> {
        if sel.preset.is_some() {
            self.presets = perusal_session::try_load_presets().map_err(session_err)?;
        }
        let mut s = self.run_selection(sel, default)?;
        if self.load_threads_for(ctx, &s.filter, &s.sort) {
            s = self.run_selection(sel, default)?;
        }
        for (c, m) in &s.warnings {
            ctx.out.warn(c, m);
        }
        Ok(s)
    }

    fn run_selection(&mut self, sel: &Selection, default: Fallback) -> CliResult<Selected> {
        let l = &mut self.local;
        let env = Env {
            store: &self.store,
            id: l.id,
            repo: &l.repo,
            base: &l.base,
            rev: &l.rev,
            settings: &self.settings,
            presets: &self.presets,
            project: &self.project,
        };
        select::select(&mut l.vm, &env, sel, default).map_err(select_err)
    }

    /// The host's threads count towards `comments` and `unresolved`. They are not stored, so a filter or sort that names
    /// either one reads them now. True when the counts changed and the selection has to be made again.
    fn load_threads_for(&mut self, ctx: &mut Ctx, filter: &str, sort: &str) -> bool {
        let Some(r) = &self.remote else { return false };
        let asks = [filter, sort].iter().any(|e| {
            e.split(|c: char| !(c.is_alphanumeric() || c == '_'))
                .any(|w| w == "comments" || w == "unresolved")
        });
        if !asks {
            return false;
        }
        let failed = if ctx.g.offline {
            "offline".to_string()
        } else {
            match perusal_session::threads::fetch(&r.mr) {
                Ok(threads) => {
                    let counts: Vec<_> = threads
                        .iter()
                        .filter_map(|t| Some((t.path.clone()?, t.comments.len(), t.resolved)))
                        .collect();
                    self.local.vm.set_remote_threads(&counts);
                    self.local.vm.sync_review_state(&self.store);
                    return true;
                }
                Err(e) => e.to_string(),
            }
        };
        ctx.out.warn(
            "threads_not_loaded",
            &format!("`comments` and `unresolved` count only your drafts: {failed}"),
        );
        false
    }

    /// Puts the view model in the state the batch commands walk: the saved view, grouping from the settings (or `group`), the saved position.
    pub fn navigation(&mut self, ctx: &mut Ctx, group: Option<bool>) -> CliResult {
        self.run_navigation(group)?;
        let (filter, sort) = (self.local.vm.filter.clone(), self.local.vm.sort.clone());
        if self.load_threads_for(ctx, &filter, &sort) {
            self.run_navigation(group)?;
        }
        Ok(())
    }

    fn run_navigation(&mut self, group: Option<bool>) -> CliResult {
        let l = &mut self.local;
        let env = Env {
            store: &self.store,
            id: l.id,
            repo: &l.repo,
            base: &l.base,
            rev: &l.rev,
            settings: &self.settings,
            presets: &self.presets,
            project: &self.project,
        };
        select::navigation_view(&mut l.vm, &env, group).map_err(select_err)
    }

    /// Rows of the files at `idx`, in the shape every file listing shares.
    pub fn file_rows(&self, idx: &[usize]) -> Vec<crate::output::Row> {
        idx.iter()
            .map(|&i| file_row(&self.local.vm.files[i]))
            .collect()
    }

    /// (viewed, total) over the files of the review.
    pub fn progress(&self, exclude_noisy: bool) -> (usize, usize) {
        let it = self
            .local
            .vm
            .files
            .iter()
            .filter(|f| !(exclude_noisy && f.noisy()));
        it.fold((0, 0), |(v, t), f| (v + usize::from(f.viewed), t + 1))
    }

    /// The review as a document (what `review open|use|show` print as `data`).
    pub fn summary(&self, current: bool) -> CliResult<Value> {
        let l = &self.local;
        let row = local::find_review_by_id(&self.store, l.id).map_err(session_err)?;
        let t = crate::opened::totals(&l.vm.files);
        let (viewed, total) = self.progress(false);
        let drafts = self.store.drafts(l.id).map_err(db_err)?;
        let view = self.store.ui(l.id).map_err(db_err)?;
        let pos = self.store.position(l.id).map_err(db_err)?;
        let position = pos.map(|(file, commits)| {
            json!({"file": file, "commits": commits.map(|(newest, oldest)| json!({"newest": newest, "oldest": oldest}))})
        });
        let mut doc = json!({
            "id": l.id,
            "target": self.target(),
            "kind": if self.remote.is_some() { "remote" } else { "local" },
            "title": l.title,
            "state": row.state,
            "mr_state": row.mr_state,
            "pinned": row.pinned,
            "current": current,
            "repo": l.repo.display().to_string(),
            "branch": l.branch,
            "base": l.base,
            "base_ref": l.base_ref,
            "head": l.rev,
            "files": t.files,
            "additions": t.additions,
            "deletions": t.deletions,
            "noisy": t.noisy,
            "generated": t.generated,
            "binary": t.binary,
            "whitespace_only": t.whitespace_only,
            "viewed": viewed,
            "total": total,
            "drafts": drafts.len(),
            "ai_drafts": drafts.iter().filter(|d| d.ai).count(),
            "manual_batches": l.vm.manual.len(),
            "saved_view": view.map(|(filter, sort)| json!({"filter": filter, "sort": sort})),
            "position": position,
        });
        if let Some(r) = &self.remote {
            doc["host"] = json!({
                "url": perusal_session::canonical(&r.mr),
                "title": r.host.title,
                "author": r.host.author,
                "state": r.host.state,
                "ci": r.host.ci,
                "source_branch": r.host.source_ref,
                "target_branch": r.host.base_ref,
                "head": r.host.host_head,
                "behind": r.behind,
                "fetched_at": r.host.fetched_at,
            });
        }
        Ok(doc)
    }
}

/// Counts over a set of files.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Totals {
    pub files: usize,
    pub additions: u64,
    pub deletions: u64,
    pub noisy: usize,
    pub generated: usize,
    pub binary: usize,
    pub whitespace_only: usize,
    pub viewed: usize,
}

pub fn totals(files: &[perusal_diff::FileStat]) -> Totals {
    let mut t = Totals::default();
    for f in files {
        t.files += 1;
        t.additions += u64::from(f.additions);
        t.deletions += u64::from(f.deletions);
        t.noisy += usize::from(f.noisy());
        t.generated += usize::from(f.generated);
        t.binary += usize::from(f.binary);
        t.whitespace_only += usize::from(f.ws_only());
        t.viewed += usize::from(f.viewed);
    }
    t
}

/// One file as a list row: the JSON keys are the table columns, so `--fields` can pick any of them.
pub fn file_row(f: &perusal_diff::FileStat) -> crate::output::Row {
    let mut flags: Vec<String> = vec![];
    for (on, name) in [
        (f.viewed, "viewed"),
        (f.noisy(), "noisy"),
        (f.generated, "generated"),
        (f.binary, "binary"),
        (f.ws_only(), "whitespace"),
        (f.ai_flagged, "ai"),
    ] {
        if on {
            flags.push(name.into());
        }
    }
    if f.comments > 0 {
        flags.push(format!("c{}", f.comments));
    }
    if f.unresolved > 0 {
        flags.push(format!("u{}", f.unresolved));
    }
    crate::row! {
        "path" => f.path,
        "status" => f.status.as_str(),
        "additions" => f.additions,
        "deletions" => f.deletions,
        "flags" => flags,
        "viewed" => f.viewed,
        "noisy" => f.noisy(),
        "generated" => f.generated,
        "binary" => f.binary,
        "whitespace_only" => f.ws_only(),
        "comments" => f.comments,
        "unresolved" => f.unresolved,
        "ai" => f.ai_flagged,
        "hunks" => f.hunks,
        "size" => f.size,
        "ext" => f.ext(),
        "language" => perusal_filter::language(f.ext()),
        "old_path" => f.old_path,
    }
}

/// `3412` as `3,412`.
pub fn thousands(n: impl Into<u64>) -> String {
    let s = n.into().to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// `188 / 3,412 viewed (5.5%)`
pub fn progress_text(viewed: usize, total: usize) -> String {
    let pct = if total == 0 {
        0.0
    } else {
        viewed as f64 * 100.0 / total as f64
    };
    format!(
        "{} / {} viewed ({pct:.1}%)",
        thousands(viewed as u64),
        thousands(total as u64)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_grouped_and_progress_reads_well() {
        assert_eq!(thousands(0u64), "0");
        assert_eq!(thousands(999u64), "999");
        assert_eq!(thousands(1000u64), "1,000");
        assert_eq!(thousands(3412u64), "3,412");
        assert_eq!(thousands(1234567u64), "1,234,567");
        assert_eq!(progress_text(188, 3412), "188 / 3,412 viewed (5.5%)");
        assert_eq!(progress_text(0, 0), "0 / 0 viewed (0.0%)");
    }

    #[test]
    fn a_file_row_carries_flags_and_comment_counts() {
        let mut f = perusal_diff::FileStat::new("vendor/x.rs", perusal_diff::Status::Added, 3, 0);
        f.viewed = true;
        f.comments = 2;
        f.unresolved = 1;
        let r = file_row(&f);
        assert_eq!(
            r["flags"],
            json!(["viewed", "noisy", "generated", "c2", "u1"])
        );
        assert_eq!(r["status"], "added");
        assert_eq!(r["language"], "rust");
        assert_eq!(r["old_path"], Value::Null);
    }

    #[test]
    fn session_errors_keep_their_exit_codes() {
        let c = |e| session_err(e).exit();
        assert_eq!(c(SessionError::InvalidInput("x".into())), 2);
        assert_eq!(c(SessionError::NotFound("x".into())), 3);
        assert_eq!(c(SessionError::Offline("x".into())), 5);
        assert_eq!(c(SessionError::HeadMoved("x".into())), 6);
        assert_eq!(c(SessionError::Internal("x".into())), 1);
    }

    #[test]
    fn an_auth_error_hints_the_same_login_as_the_auth_commands() {
        let e = session_err(SessionError::AuthRequired {
            host: "github.com".into(),
            why: "the host rejected the token".into(),
        });
        assert_eq!(e.code, Code::AuthRequired);
        assert_eq!(
            e.hint.as_deref(),
            Some("perusal-cli auth login github.com --token-stdin")
        );
        assert_eq!(
            e.hint,
            crate::cmds::auth::auth_required("github.com", "x").hint
        );
    }
}
