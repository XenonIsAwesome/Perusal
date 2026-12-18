//! Git facts about local repositories: the checked-out branch, the default branch (no hard-coded `main`) and review keys.
//! The key format is the desktop app's, so a review created here is the same row the app opens.
use crate::error::{CliError, CliResult, Code};
use std::path::{Path, PathBuf};

/// Top level of the work tree containing `dir`, if any.
pub fn top_level(dir: &Path) -> Option<PathBuf> {
    perusal_gitops::git(dir, &["rev-parse", "--show-toplevel"])
        .ok()
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
}

/// The branch checked out in `dir` (`None` when HEAD is detached or unborn).
pub fn current_branch(dir: &Path) -> Option<String> {
    perusal_gitops::git(dir, &["symbolic-ref", "--short", "-q", "HEAD"])
        .ok()
        .filter(|s| !s.is_empty())
}

/// The repository's default branch: `origin/HEAD`, else `main`, `master` or `develop`, whichever exists.
pub fn default_branch(dir: &Path) -> CliResult<String> {
    perusal_gitops::default_branch(dir).map_err(|e| {
        CliError::invalid_input(format!(
            "cannot tell which branch is the default branch of {}: {e}",
            dir.display()
        ))
        .hint("name the base explicitly with --base <REF>")
    })
}

/// Database key of a local review, identical to `Model::open_local` in the desktop app.
pub fn local_key(repo: &Path, branch: &str) -> String {
    format!(
        "local:{}#{branch}",
        repo.canonicalize()
            .unwrap_or_else(|_| repo.into())
            .display()
    )
}

/// Checks that `repo` is a git repository with `branch`, and returns the base commit (merge-base with `base`, or with the default branch).
pub fn local_base(repo: &Path, branch: &str, base: Option<&str>) -> CliResult<String> {
    if !repo.exists() {
        return Err(CliError::not_found(format!(
            "{} does not exist",
            repo.display()
        )));
    }
    if !repo.join(".git").exists() && !repo.join("HEAD").exists() && top_level(repo).is_none() {
        return Err(CliError::new(
            Code::NotFound,
            format!("{} is not a git repository", repo.display()),
        ));
    }
    if perusal_gitops::git(
        repo,
        &[
            "rev-parse",
            "--verify",
            "-q",
            &format!("{branch}^{{commit}}"),
        ],
    )
    .is_err()
    {
        return Err(CliError::not_found(format!(
            "branch '{branch}' does not exist in {}",
            repo.display()
        ))
        .hint("git branch --list"));
    }
    let base_ref = match base {
        Some(b) => b.to_string(),
        None => default_branch(repo)?,
    };
    if perusal_gitops::git(
        repo,
        &[
            "rev-parse",
            "--verify",
            "-q",
            &format!("{base_ref}^{{commit}}"),
        ],
    )
    .is_err()
    {
        return Err(CliError::not_found(format!(
            "base '{base_ref}' does not exist in {}",
            repo.display()
        ))
        .hint("pass an existing ref with --base <REF>"));
    }
    perusal_gitops::merge_base(repo, &base_ref, branch).map_err(|e| {
        CliError::internal(format!(
            "cannot find the merge-base of {base_ref} and {branch}: {e}"
        ))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    fn git(dir: &Path, args: &[&str]) {
        let s = Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
            .args(args)
            .current_dir(dir)
            .status()
            .unwrap();
        assert!(s.success(), "git {args:?}");
    }

    /// A repository whose default branch is `name`, with one extra commit on `feat`.
    fn repo_with_default(name: &str) -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        git(d.path(), &["init", "-q", "-b", name]);
        std::fs::write(d.path().join("a.txt"), "a\n").unwrap();
        git(d.path(), &["add", "-A"]);
        git(d.path(), &["commit", "-q", "-m", "base"]);
        git(d.path(), &["checkout", "-q", "-b", "feat"]);
        std::fs::write(d.path().join("b.txt"), "b\n").unwrap();
        git(d.path(), &["add", "-A"]);
        git(d.path(), &["commit", "-q", "-m", "feat"]);
        d
    }

    #[test]
    fn default_branch_is_found_whatever_it_is_called() {
        for name in ["main", "master", "develop"] {
            let d = repo_with_default(name);
            assert_eq!(default_branch(d.path()).unwrap(), name, "{name}");
            let base = local_base(d.path(), "feat", None).unwrap();
            assert_eq!(
                base,
                perusal_gitops::git(d.path(), &["rev-parse", name]).unwrap()
            );
        }
    }

    #[test]
    fn origin_head_wins_over_the_names() {
        let d = repo_with_default("trunk");
        git(
            d.path(),
            &["update-ref", "refs/remotes/origin/trunk", "trunk"],
        );
        git(
            d.path(),
            &[
                "symbolic-ref",
                "refs/remotes/origin/HEAD",
                "refs/remotes/origin/trunk",
            ],
        );
        assert_eq!(default_branch(d.path()).unwrap(), "origin/trunk");
        assert!(local_base(d.path(), "feat", None).is_ok());
    }

    #[test]
    fn no_recognisable_default_branch_asks_for_base() {
        let d = repo_with_default("trunk");
        let e = default_branch(d.path()).unwrap_err();
        assert_eq!(e.code, Code::InvalidInput);
        assert!(e.hint.unwrap().contains("--base"));
        assert!(local_base(d.path(), "feat", Some("trunk")).is_ok());
    }

    #[test]
    fn missing_things_are_not_found() {
        let d = repo_with_default("main");
        assert_eq!(
            local_base(d.path(), "nope", None).unwrap_err().code,
            Code::NotFound
        );
        assert_eq!(
            local_base(d.path(), "feat", Some("nope")).unwrap_err().code,
            Code::NotFound
        );
        assert_eq!(
            local_base(&d.path().join("missing"), "feat", None)
                .unwrap_err()
                .code,
            Code::NotFound
        );
        let plain = tempfile::tempdir().unwrap();
        assert_eq!(
            local_base(plain.path(), "feat", None).unwrap_err().code,
            Code::NotFound
        );
    }

    #[test]
    fn branch_and_top_level_of_a_work_tree() {
        let d = repo_with_default("main");
        std::fs::create_dir(d.path().join("sub")).unwrap();
        assert_eq!(
            current_branch(&d.path().join("sub")).as_deref(),
            Some("feat")
        );
        assert_eq!(
            top_level(&d.path().join("sub"))
                .unwrap()
                .canonicalize()
                .unwrap(),
            d.path().canonicalize().unwrap()
        );
        assert_eq!(top_level(tempfile::tempdir().unwrap().path()), None);
    }

    #[test]
    fn key_matches_the_desktop_apps_format() {
        let d = tempfile::tempdir().unwrap();
        assert_eq!(
            local_key(d.path(), "feat"),
            format!("local:{}#feat", d.path().canonicalize().unwrap().display())
        );
    }
}
