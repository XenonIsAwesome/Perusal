//! Selecting files of a review: the one implementation behind `files`, `viewed`, `diff`, `search` and every command that takes
//! "PATH... --filter --sort --preset --saved --commit --range --batch --all --hide-ws --unviewed --exclude-noisy".
//!
//! It drives a [`ReviewVm`] exactly the way the desktop app does, so the CLI and the app agree on what a filter, a sort, a
//! commit scope or a batch means. Order of application:
//! 1. the filter runs over **every** file (so `additions > avg(additions)` means the average of the whole review),
//! 2. then the narrowing options keep a subset: commit scope, PATH globs, `--unviewed`, `--exclude-noisy`, `--hide-ws`, `--batch`,
//! 3. then the sort orders what is left.
use crate::{Error, Result};
use perusal_app::{settings::Settings, vm::ReviewVm};
use perusal_core::presets::{normalize_remote, Preset, Presets};
use perusal_core::store::Store;
use regex::Regex;
use std::collections::HashSet;
use std::path::Path;

/// What the caller asked for. All fields are optional; see the module docs for how they combine.
#[derive(Debug, Clone, Default)]
pub struct Selection {
    /// Literal paths (a folder name selects what is inside it) or globs (`*`, `**`, `?`). A glob without `/` matches the file name in any folder.
    pub paths: Vec<String>,
    pub filter: Option<String>,
    pub sort: Option<String>,
    /// A saved preset by name; `default` is the project default, else the global one.
    pub preset: Option<String>,
    /// The review's saved view: filter, sort and the commit range selected in the Commits panel.
    pub saved: bool,
    pub commit: Option<String>,
    /// `OLD..NEW`, both ends included (as the Commits panel selects a range).
    pub range: Option<String>,
    /// The current batch of the saved view.
    pub batch: bool,
    pub all: bool,
    pub hide_ws: bool,
    pub unviewed: bool,
    pub exclude_noisy: bool,
    /// Batch grouping for the batch numbers: `None` follows the `group_related` setting.
    pub group: Option<bool>,
}

impl Selection {
    /// True when nothing says *which* files (modifiers like `--unviewed` and `--sort` do not count).
    pub fn names_nothing(&self) -> bool {
        self.paths.is_empty()
            && self.filter.is_none()
            && self.preset.is_none()
            && !self.saved
            && self.commit.is_none()
            && self.range.is_none()
            && !self.batch
            && !self.all
    }
}

/// What a command selects when the options name nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fallback {
    All,
    CurrentBatch,
}

/// The facts a selection needs besides the view model. Built from the fields of a [`Local`](crate::local::Local)
/// (`Env { id: l.id, repo: &l.repo, base: &l.base, rev: &l.rev, .. }`), so `&mut l.vm` can be borrowed next to it.
pub struct Env<'a> {
    pub store: &'a Store,
    pub id: i64,
    pub repo: &'a Path,
    pub base: &'a str,
    pub rev: &'a str,
    pub settings: &'a Settings,
    pub presets: &'a Presets,
    pub project: &'a str,
}

#[derive(Debug, Clone)]
pub struct Selected {
    /// Indexes into `vm.files`, in the order to print them.
    pub idx: Vec<usize>,
    /// The batches of the selection (what `--group` numbers), as indexes into `vm.files`.
    pub batches: Vec<Vec<usize>>,
    /// The filter and sort that were applied (after presets and the saved view).
    pub filter: String,
    pub sort: String,
    /// "the current batch", "files matching ...": one phrase for the human output.
    pub described: String,
    /// `(code, message)` pairs for the envelope's warnings.
    pub warnings: Vec<(&'static str, String)>,
}

fn bad(m: impl Into<String>) -> Error {
    Error::InvalidInput(m.into())
}
fn db(e: impl std::fmt::Display) -> Error {
    Error::Internal(format!("database: {e}"))
}

/// Looks a preset up: the project's own first, then the global ones; `default` is the project default, else the global one.
pub fn resolve_preset(presets: &Presets, project: &str, name: &str) -> Result<Preset> {
    if name == "default" {
        return presets.effective_default(project).cloned().ok_or_else(|| {
            Error::NotFound(
                "there is no default preset (neither for this project nor global)".into(),
            )
        });
    }
    presets
        .projects
        .get(&normalize_remote(project))
        .and_then(|s| s.presets.get(name))
        .or_else(|| presets.global.presets.get(name))
        .cloned()
        .ok_or_else(|| Error::NotFound(format!("there is no preset named '{name}'")))
}

/// Checks a filter or sort expression against the language and says which of the two is wrong.
pub fn validate(files: &[perusal_diff::FileStat], filter: &str, sort: &str) -> Result<()> {
    if !filter.trim().is_empty() {
        perusal_filter::compile(filter).map_err(|e| bad(format!("filter: {e}")))?;
    }
    perusal_filter::sort(files, &mut [], sort).map_err(|e| bad(format!("sort: {e}")))
}

// ---- paths ----

fn has_glob(p: &str) -> bool {
    p.contains(['*', '?'])
}

fn glob_regex(p: &str) -> Regex {
    let mut re = String::from("^");
    let b: Vec<char> = p.chars().collect();
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            '*' if b.get(i + 1) == Some(&'*') => {
                i += 1;
                if b.get(i + 1) == Some(&'/') {
                    i += 1;
                    re.push_str("(?:.*/)?");
                } else {
                    re.push_str(".*");
                }
            }
            '*' => re.push_str("[^/]*"),
            '?' => re.push_str("[^/]"),
            c => re.push_str(&regex::escape(&c.to_string())),
        }
        i += 1;
    }
    re.push('$');
    Regex::new(&re).expect("an escaped glob is a valid regex")
}

/// Whether `path` is selected by `pattern` (see [`Selection::paths`]).
pub fn path_matches(pattern: &str, path: &str) -> bool {
    let pat = pattern
        .strip_prefix("./")
        .unwrap_or(pattern)
        .trim_end_matches('/');
    if has_glob(pat) {
        let target = if pat.contains('/') {
            path
        } else {
            path.rsplit('/').next().unwrap_or(path)
        };
        glob_regex(pat).is_match(target)
    } else {
        path == pat || path.strip_prefix(pat).is_some_and(|r| r.starts_with('/'))
    }
}

/// Indexes of the files that match any pattern (in file order) and the patterns that matched nothing.
pub fn match_paths(
    files: &[perusal_diff::FileStat],
    patterns: &[String],
) -> (Vec<usize>, Vec<String>) {
    let mut hit = vec![false; files.len()];
    let mut missed = vec![];
    for p in patterns {
        let mut any = false;
        for (i, f) in files.iter().enumerate() {
            if path_matches(p, &f.path) {
                hit[i] = true;
                any = true;
            }
        }
        if !any {
            missed.push(p.clone());
        }
    }
    (
        hit.iter()
            .enumerate()
            .filter(|(_, h)| **h)
            .map(|(i, _)| i)
            .collect(),
        missed,
    )
}

// ---- commits ----

fn resolve_commit(repo: &Path, x: &str) -> Result<String> {
    perusal_gitops::git(
        repo,
        &["rev-parse", "--verify", "-q", &format!("{x}^{{commit}}")],
    )
    .map_err(|_| Error::NotFound(format!("commit '{x}' does not exist in {}", repo.display())))
}

/// Full shas of the review's commits, oldest first.
fn review_commits(env: &Env) -> Result<Vec<String>> {
    Ok(perusal_gitops::commits(env.repo, env.base, env.rev)
        .map_err(Error::Internal)?
        .into_iter()
        .map(|c| c.0)
        .collect())
}

/// Files touched by one commit, or by `old..new` with both ends included. Both must be commits of the review.
pub fn commit_scope(
    env: &Env,
    commit: Option<&str>,
    range: Option<&str>,
) -> Result<Option<HashSet<String>>> {
    let in_review = |sha: &str, shown: &str, all: &[String]| -> Result<usize> {
        all.iter().position(|c| c == sha).ok_or_else(|| {
            Error::NotFound(format!(
                "commit '{shown}' is not one of the commits of this review"
            ))
        })
    };
    let git = |r: perusal_gitops::Result<Vec<String>>| r.map_err(Error::Internal);
    match (commit, range) {
        (Some(_), Some(_)) => Err(bad("--commit and --range cannot be used together")),
        (Some(c), None) => {
            let sha = resolve_commit(env.repo, c)?;
            in_review(&sha, c, &review_commits(env)?)?;
            Ok(Some(
                git(perusal_gitops::files_in(env.repo, None, &sha))?
                    .into_iter()
                    .collect(),
            ))
        }
        (None, Some(r)) => {
            let (old, new) = r
                .split_once("..")
                .map(|(a, b)| (a, b.trim_start_matches('.')))
                .filter(|(a, b)| !a.is_empty() && !b.is_empty())
                .ok_or_else(|| bad(format!("'{r}' is not a range: write OLD..NEW")))?;
            let (old_sha, new_sha) = (
                resolve_commit(env.repo, old)?,
                resolve_commit(env.repo, new)?,
            );
            let all = review_commits(env)?;
            let (a, b) = (
                in_review(&old_sha, old, &all)?,
                in_review(&new_sha, new, &all)?,
            );
            if a > b {
                return Err(bad(format!(
                    "{old} is newer than {new}: write the older commit first"
                )));
            }
            Ok(Some(scope_of_pair(env.repo, &new_sha, &old_sha)?))
        }
        (None, None) => Ok(None),
    }
}

/// The files of the commit range `(newest, oldest)` the Commits panel remembers (one commit when both are the same).
pub fn scope_of_pair(repo: &Path, newest: &str, oldest: &str) -> Result<HashSet<String>> {
    let files = if newest == oldest {
        perusal_gitops::files_in(repo, None, newest)
    } else {
        perusal_gitops::files_in(repo, Some(&format!("{oldest}^")), newest)
    };
    Ok(files.map_err(Error::Internal)?.into_iter().collect())
}

/// The commit range saved with the review (the Commits panel selection), as the files it touches. A range that no longer exists is ignored.
fn saved_scope(env: &Env) -> Option<HashSet<String>> {
    let (_, range) = env.store.position(env.id).ok().flatten()?;
    let (newest, oldest) = range?;
    scope_of_pair(env.repo, &newest, &oldest).ok()
}

/// The saved commit range as the app's scope view lists it; `None` when nothing is saved, or for a range with no parent.
fn saved_scope_stats(env: &Env) -> Option<Vec<perusal_diff::FileStat>> {
    let (_, range) = env.store.position(env.id).ok().flatten()?;
    let (newest, oldest) = range?;
    perusal_diff::index_range(env.repo, &format!("{oldest}^"), &newest).ok()
}

// ---- batches ----

/// Every batch of the view as indexes into `vm.files` (the view model keeps them private).
pub fn batches_of(vm: &mut ReviewVm) -> Vec<Vec<usize>> {
    let keep = vm.cursor;
    let out = (0..vm.batch_count())
        .map(|i| {
            vm.cursor = i;
            vm.current_batch().to_vec()
        })
        .collect();
    vm.cursor = keep;
    out
}

/// Sets the view model up the way the desktop app opens a review: the saved filter and sort, grouping, rules, tree order and whitespace
/// from the settings, the saved commit scope, and the cursor on the batch of the saved position. This is what `batch next` follows.
pub fn navigation_view(vm: &mut ReviewVm, env: &Env, group: Option<bool>) -> Result<()> {
    crate::local::apply_settings(vm, env.settings);
    if let Some(g) = group {
        vm.grouping = g;
    }
    let (f, s) = env.store.ui(env.id).map_err(db)?.unwrap_or_default();
    vm.filter = f;
    vm.sort = s;
    match saved_scope_stats(env) {
        // with their stats, so that a file the commits touch and the review's diff no longer shows is listed, as in the app
        Some(files) => vm.set_commit_scope(Some(files)),
        None => vm.commit_scope = saved_scope(env),
    }
    vm.cursor = 0;
    vm.refresh()
        .map_err(|e| bad(format!("the saved view does not apply: {e}")))?;
    if let Ok(Some((Some(file), _))) = env.store.position(env.id) {
        vm.select_path(&file);
    }
    Ok(())
}

// ---- the selection ----

/// Applies `sel` to `vm` and returns the files it selects. The view model is left configured for this selection.
pub fn select(
    vm: &mut ReviewVm,
    env: &Env,
    sel: &Selection,
    default: Fallback,
) -> Result<Selected> {
    let mut warnings: Vec<(&'static str, String)> = vec![];
    if sel.preset.is_some() && sel.saved {
        return Err(bad("--preset and --saved cannot be used together"));
    }
    if sel.all && !sel.names_nothing_but_all() {
        return Err(bad("--all selects every file, so it cannot be combined with PATH, --filter, --preset, --saved, --commit, --range or --batch"));
    }
    // the filter and the sort: preset or saved view first, then the explicit options replace their part
    let (mut filter, mut sort) = (String::new(), String::new());
    if let Some(name) = &sel.preset {
        let p = resolve_preset(env.presets, env.project, name)?;
        filter = p.filter;
        sort = p.sort;
    }
    if sel.saved {
        match env.store.ui(env.id).map_err(db)? {
            Some((f, s)) => {
                filter = f;
                sort = s;
            }
            None => warnings.push((
                "no_saved_view",
                "this review has no saved view; nothing was filtered".into(),
            )),
        }
    }
    if let Some(f) = &sel.filter {
        filter = f.clone();
    }
    if let Some(s) = &sel.sort {
        sort = s.clone();
    }
    validate(&vm.files, &filter, &sort)?;

    // which files may stay
    let mut allowed: Option<HashSet<String>> = None;
    let narrow = |set: HashSet<String>, allowed: &mut Option<HashSet<String>>| {
        *allowed = Some(match allowed.take() {
            Some(a) => a.intersection(&set).cloned().collect(),
            None => set,
        });
    };
    let mut parts: Vec<String> = vec![];
    let explicit_scope = sel.commit.is_some() || sel.range.is_some();
    if let Some(s) = commit_scope(env, sel.commit.as_deref(), sel.range.as_deref())? {
        narrow(s, &mut allowed);
        parts.push(match (&sel.commit, &sel.range) {
            (Some(c), _) => format!("commit {c}"),
            (_, Some(r)) => format!("commits {r}"),
            _ => String::new(),
        });
    }
    if sel.saved && !explicit_scope {
        if let Some(s) = saved_scope(env) {
            narrow(s, &mut allowed);
            parts.push("the saved commit range".into());
        }
    }
    if !sel.paths.is_empty() {
        let (hit, missed) = match_paths(&vm.files, &sel.paths);
        for m in missed {
            warnings.push((
                "path_matched_nothing",
                format!("'{m}' matches no file of this review"),
            ));
        }
        narrow(
            hit.into_iter().map(|i| vm.files[i].path.clone()).collect(),
            &mut allowed,
        );
        parts.push(format!("paths {}", sel.paths.join(", ")));
    }
    let mut from_batch = sel.batch;
    if sel.names_nothing() && default == Fallback::CurrentBatch {
        from_batch = true;
    }
    if from_batch {
        navigation_view(vm, env, sel.group)?;
        let cur: HashSet<String> = vm
            .current_batch()
            .iter()
            .map(|&i| vm.files[i].path.clone())
            .collect();
        narrow(cur, &mut allowed);
        parts.push("the current batch".into());
    }
    if sel.unviewed {
        let set = vm
            .files
            .iter()
            .filter(|f| !f.viewed)
            .map(|f| f.path.clone())
            .collect();
        narrow(set, &mut allowed);
        parts.push("not viewed".into());
    }
    if sel.exclude_noisy {
        let set = vm
            .files
            .iter()
            .filter(|f| !f.noisy())
            .map(|f| f.path.clone())
            .collect();
        narrow(set, &mut allowed);
        parts.push("without noisy files".into());
    }
    if !filter.trim().is_empty() {
        parts.insert(0, format!("filter `{}`", filter.trim()));
    }
    if sel.hide_ws {
        parts.push("without whitespace-only files".into());
    }

    crate::local::apply_settings(vm, env.settings);
    vm.grouping = sel.group.unwrap_or(env.settings.group_related);
    vm.dir_order = false;
    vm.hide_whitespace = sel.hide_ws;
    vm.filter = filter.clone();
    vm.sort = sort.clone();
    vm.commit_scope = allowed;
    vm.cursor = 0;
    vm.refresh().map_err(bad)?;
    let described = if parts.is_empty() {
        "all files".to_string()
    } else {
        parts.join(", ")
    };
    Ok(Selected {
        idx: vm.visible.clone(),
        batches: batches_of(vm),
        filter,
        sort,
        described,
        warnings,
    })
}

impl Selection {
    fn names_nothing_but_all(&self) -> bool {
        let mut c = self.clone();
        c.all = false;
        c.names_nothing()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::local::{open_local, tests_support::*, Local, OpenOptions};

    struct Fixture {
        _repo: tempfile::TempDir,
        store: Store,
        settings: Settings,
        presets: Presets,
        l: Local,
    }

    fn fixture() -> Fixture {
        let repo = sample_repo();
        let data = tempfile::tempdir().unwrap();
        let store = Store::memory().unwrap();
        let l = open_local(
            &store,
            data.path(),
            repo.path(),
            "feat",
            &OpenOptions::default(),
        )
        .unwrap();
        Fixture {
            _repo: repo,
            store,
            settings: Settings::default(),
            presets: Presets::default(),
            l,
        }
    }

    impl Fixture {
        fn run(&mut self, sel: &Selection, d: Fallback) -> Result<Vec<String>> {
            self.select(sel, d).map(|s| {
                s.idx
                    .iter()
                    .map(|&i| self.l.vm.files[i].path.clone())
                    .collect()
            })
        }
        fn select(&mut self, sel: &Selection, d: Fallback) -> Result<Selected> {
            let l = &mut self.l;
            let env = Env {
                store: &self.store,
                id: l.id,
                repo: &l.repo,
                base: &l.base,
                rev: &l.rev,
                settings: &self.settings,
                presets: &self.presets,
                project: "proj",
            };
            select(&mut l.vm, &env, sel, d)
        }
    }

    #[test]
    fn the_saved_scope_lists_what_its_commit_touched() {
        let repo = sample_repo();
        let p = repo.path();
        std::fs::write(p.join("scratch.txt"), "s\n").unwrap();
        git(p, &["add", "-A"]);
        git(p, &["commit", "-q", "-m", "scratch"]);
        let added = perusal_gitops::git(p, &["rev-parse", "HEAD"])
            .unwrap()
            .trim()
            .to_string();
        git(p, &["rm", "-q", "scratch.txt"]);
        git(p, &["commit", "-q", "-m", "drop it"]);
        let data = tempfile::tempdir().unwrap();
        let store = Store::memory().unwrap();
        let mut l = open_local(&store, data.path(), p, "feat", &OpenOptions::default()).unwrap();
        store
            .set_position(l.id, None, Some((&added, &added)))
            .unwrap();
        let (settings, presets) = (Settings::default(), Presets::default());
        let env = Env {
            store: &store,
            id: l.id,
            repo: &l.repo,
            base: &l.base,
            rev: &l.rev,
            settings: &settings,
            presets: &presets,
            project: "proj",
        };
        navigation_view(&mut l.vm, &env, Some(false)).unwrap();
        let batch: Vec<&str> =
            l.vm.current_batch()
                .iter()
                .map(|&i| l.vm.files[i].path.as_str())
                .collect();
        assert_eq!(batch, ["scratch.txt"]);
    }

    fn sel() -> Selection {
        Selection::default()
    }

    #[test]
    fn globs_and_literals() {
        assert!(path_matches("src/a.rs", "src/a.rs"));
        assert!(
            path_matches("src", "src/a/b.rs"),
            "a folder selects what is inside"
        );
        assert!(!path_matches("sr", "src/a.rs"));
        assert!(
            path_matches("*.rs", "deep/er/a.rs"),
            "no slash: the file name in any folder"
        );
        assert!(!path_matches("src/*.rs", "src/a/b.rs"));
        assert!(path_matches("src/**/*.rs", "src/a.rs"));
        assert!(path_matches("src/**/*.rs", "src/a/b/c.rs"));
        assert!(path_matches("src/**", "src/a/b.rs"));
        assert!(path_matches("a?.txt", "ab.txt") && !path_matches("a?.txt", "abc.txt"));
        assert!(path_matches("./docs/", "docs/x.md"));
        assert!(!path_matches("*.rs", "a.rsx"));
    }

    #[test]
    fn everything_by_default_then_paths_filter_and_sort() {
        let mut f = fixture();
        assert_eq!(
            f.run(&sel(), Fallback::All).unwrap(),
            ["a.txt", "b.txt", "c.txt", "docs/guide.md", "docs/notes.md"]
        );
        let s = Selection {
            paths: vec!["docs".into()],
            ..sel()
        };
        assert_eq!(
            f.run(&s, Fallback::All).unwrap(),
            ["docs/guide.md", "docs/notes.md"]
        );
        let s = Selection {
            filter: Some("additions > 1".into()),
            sort: Some("additions desc".into()),
            ..sel()
        };
        assert_eq!(
            f.run(&s, Fallback::All).unwrap(),
            ["c.txt", "docs/guide.md"]
        );
        let s = Selection {
            sort: Some("additions desc, name desc".into()),
            ..sel()
        };
        assert_eq!(
            f.run(&s, Fallback::All).unwrap(),
            ["c.txt", "docs/guide.md", "docs/notes.md", "b.txt", "a.txt"]
        );
    }

    #[test]
    fn the_filter_sees_the_whole_review_before_paths_narrow_it() {
        let mut f = fixture();
        // the average of additions over all five files is 1.6, not the average of docs/ (1.5)
        let s = Selection {
            filter: Some("additions > avg(additions)".into()),
            paths: vec!["docs".into()],
            ..sel()
        };
        assert_eq!(f.run(&s, Fallback::All).unwrap(), ["docs/guide.md"]);
    }

    #[test]
    fn modifiers_viewed_noisy_and_hide_ws() {
        let mut f = fixture();
        f.store.set_viewed(f.l.id, "a.txt", true).unwrap();
        f.l.vm.files[0].viewed = true;
        let s = Selection {
            unviewed: true,
            ..sel()
        };
        assert_eq!(
            f.run(&s, Fallback::All).unwrap(),
            ["b.txt", "c.txt", "docs/guide.md", "docs/notes.md"]
        );
        f.l.vm.files[2].generated = true;
        let s = Selection {
            exclude_noisy: true,
            ..sel()
        };
        assert_eq!(
            f.run(&s, Fallback::All).unwrap(),
            ["a.txt", "b.txt", "docs/guide.md", "docs/notes.md"]
        );
        f.l.vm.files[1].meaningful = 0;
        let s = Selection {
            hide_ws: true,
            ..sel()
        };
        assert_eq!(
            f.run(&s, Fallback::All).unwrap(),
            ["a.txt", "c.txt", "docs/guide.md", "docs/notes.md"]
        );
    }

    #[test]
    fn commit_and_range_scope_with_both_ends_in_the_review() {
        let mut f = fixture();
        let first = perusal_gitops::git(&f.l.repo, &["rev-parse", "feat~1"]).unwrap();
        let s = Selection {
            commit: Some("feat~1".into()),
            ..sel()
        };
        assert_eq!(f.run(&s, Fallback::All).unwrap(), ["a.txt", "c.txt"]);
        let s = Selection {
            commit: Some("feat".into()),
            ..sel()
        };
        assert_eq!(
            f.run(&s, Fallback::All).unwrap(),
            ["b.txt", "docs/guide.md", "docs/notes.md"]
        );
        let s = Selection {
            range: Some(format!("{first}..feat")),
            ..sel()
        };
        assert_eq!(f.run(&s, Fallback::All).unwrap().len(), 5);
        // the commit before the review is not part of it, and the ends must be in order
        let s = Selection {
            commit: Some("main".into()),
            ..sel()
        };
        assert_eq!(
            f.run(&s, Fallback::All).unwrap_err().kind(),
            crate::ErrorKind::NotFound
        );
        let s = Selection {
            range: Some(format!("feat..{first}")),
            ..sel()
        };
        assert_eq!(
            f.run(&s, Fallback::All).unwrap_err().kind(),
            crate::ErrorKind::InvalidInput
        );
        let s = Selection {
            range: Some("nonsense".into()),
            ..sel()
        };
        assert_eq!(
            f.run(&s, Fallback::All).unwrap_err().kind(),
            crate::ErrorKind::InvalidInput
        );
        let s = Selection {
            commit: Some("feat".into()),
            range: Some("a..b".into()),
            ..sel()
        };
        assert_eq!(
            f.run(&s, Fallback::All).unwrap_err().kind(),
            crate::ErrorKind::InvalidInput
        );
    }

    #[test]
    fn presets_and_the_saved_view() {
        let mut f = fixture();
        f.presets.save(
            None,
            "big",
            Preset {
                filter: "additions > 1".into(),
                sort: "name desc".into(),
            },
        );
        f.presets.save(
            Some("proj"),
            "mine",
            Preset {
                filter: "ext == \"md\"".into(),
                sort: String::new(),
            },
        );
        f.presets.set_default(Some("proj"), Some("mine"));
        let s = Selection {
            preset: Some("big".into()),
            ..sel()
        };
        assert_eq!(
            f.run(&s, Fallback::All).unwrap(),
            ["docs/guide.md", "c.txt"]
        );
        // an explicit --filter replaces the preset's filter, keeps its sort
        let s = Selection {
            preset: Some("big".into()),
            filter: Some("additions == 1".into()),
            ..sel()
        };
        assert_eq!(
            f.run(&s, Fallback::All).unwrap(),
            ["docs/notes.md", "b.txt", "a.txt"]
        );
        let s = Selection {
            preset: Some("default".into()),
            ..sel()
        };
        assert_eq!(
            f.run(&s, Fallback::All).unwrap(),
            ["docs/guide.md", "docs/notes.md"]
        );
        let s = Selection {
            preset: Some("nope".into()),
            ..sel()
        };
        assert_eq!(
            f.run(&s, Fallback::All).unwrap_err().kind(),
            crate::ErrorKind::NotFound
        );
        // the saved view, and its absence
        let s = Selection {
            saved: true,
            ..sel()
        };
        let out = f.select(&s, Fallback::All).unwrap();
        assert_eq!(out.idx.len(), 5);
        assert_eq!(out.warnings[0].0, "no_saved_view");
        f.store
            .set_ui(f.l.id, "ext == \"txt\"", "additions desc")
            .unwrap();
        assert_eq!(
            f.run(&s, Fallback::All).unwrap(),
            ["c.txt", "a.txt", "b.txt"]
        );
        let both = Selection {
            saved: true,
            preset: Some("big".into()),
            ..sel()
        };
        assert_eq!(
            f.run(&both, Fallback::All).unwrap_err().kind(),
            crate::ErrorKind::InvalidInput
        );
    }

    #[test]
    fn saved_view_includes_the_saved_commit_range() {
        let mut f = fixture();
        let newest = perusal_gitops::git(&f.l.repo, &["rev-parse", "feat~1"]).unwrap();
        f.store
            .set_position(f.l.id, None, Some((&newest, &newest)))
            .unwrap();
        let s = Selection {
            saved: true,
            ..sel()
        };
        assert_eq!(f.run(&s, Fallback::All).unwrap(), ["a.txt", "c.txt"]);
        // not named: not applied
        assert_eq!(f.run(&sel(), Fallback::All).unwrap().len(), 5);
        // a range that no longer exists is ignored
        f.store
            .set_position(f.l.id, None, Some(("deadbeef", "deadbeef")))
            .unwrap();
        assert_eq!(f.run(&s, Fallback::All).unwrap().len(), 5);
    }

    #[test]
    fn bad_expressions_say_which_part_is_wrong() {
        let mut f = fixture();
        let e = f
            .run(
                &Selection {
                    filter: Some("bogus >".into()),
                    ..sel()
                },
                Fallback::All,
            )
            .unwrap_err();
        assert!(e.message().starts_with("filter:"), "{e}");
        let e = f
            .run(
                &Selection {
                    sort: Some("bogus".into()),
                    ..sel()
                },
                Fallback::All,
            )
            .unwrap_err();
        assert!(e.message().starts_with("sort:"), "{e}");
    }

    #[test]
    fn current_batch_default_and_explicit_and_all() {
        let mut f = fixture();
        // nothing named and the command defaults to the batch: the first batch of the saved view
        assert_eq!(f.run(&sel(), Fallback::CurrentBatch).unwrap(), ["a.txt"]);
        // the position moves it
        f.store.set_position(f.l.id, Some("c.txt"), None).unwrap();
        assert_eq!(f.run(&sel(), Fallback::CurrentBatch).unwrap(), ["c.txt"]);
        // naming something else takes the default away
        let s = Selection {
            paths: vec!["docs".into()],
            ..sel()
        };
        assert_eq!(f.run(&s, Fallback::CurrentBatch).unwrap().len(), 2);
        let s = Selection {
            batch: true,
            unviewed: true,
            ..sel()
        };
        assert_eq!(f.run(&s, Fallback::All).unwrap(), ["c.txt"]);
        let s = Selection { all: true, ..sel() };
        assert_eq!(f.run(&s, Fallback::CurrentBatch).unwrap().len(), 5);
        let s = Selection {
            all: true,
            filter: Some("name == \"a.txt\"".into()),
            ..sel()
        };
        assert_eq!(
            f.run(&s, Fallback::All).unwrap_err().kind(),
            crate::ErrorKind::InvalidInput
        );
    }

    #[test]
    fn grouping_numbers_batches_and_manual_groups_apply() {
        let mut f = fixture();
        f.settings.group_related = true;
        let out = f.select(&sel(), Fallback::All).unwrap();
        // notes.md and guide.md are not related by a built-in rule: five single batches
        assert_eq!(out.batches.len(), 5);
        f.l.vm.group_files_manually(vec![0, 2]);
        let out = f.select(&sel(), Fallback::All).unwrap();
        assert_eq!(out.batches.len(), 4);
        assert_eq!(out.batches[0], vec![0, 2]);
        let off = Selection {
            group: Some(false),
            ..sel()
        };
        // manual groups still apply when grouping is off, as in the app
        assert_eq!(f.select(&off, Fallback::All).unwrap().batches.len(), 4);
    }

    #[test]
    fn paths_that_match_nothing_warn() {
        let mut f = fixture();
        let s = Selection {
            paths: vec!["nope/**".into(), "a.txt".into()],
            ..sel()
        };
        let out = f.select(&s, Fallback::All).unwrap();
        assert_eq!(out.idx.len(), 1);
        assert_eq!(out.warnings.len(), 1);
        assert_eq!(out.warnings[0].0, "path_matched_nothing");
    }
}
