//! git CLI wrapper: partial-clone cache, MR-ref fetch, worktrees.
use std::path::{Path, PathBuf};
use std::process::Command;

pub type Result<T> = std::result::Result<T, String>;

pub fn git(dir: &Path, args: &[&str]) -> Result<String> {
    let o = Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .map_err(|e| e.to_string())?;
    if o.status.success() {
        Ok(String::from_utf8_lossy(&o.stdout).trim().to_string())
    } else {
        Err(redact(&String::from_utf8_lossy(&o.stderr)))
    }
}

/// Strips credentials from URLs in log/error text.
pub fn redact(s: &str) -> String {
    let mut out = String::new();
    for (i, w) in s.split(' ').enumerate() {
        if i > 0 {
            out.push(' ');
        }
        match (w.find("://"), w.find('@')) {
            (Some(a), Some(b)) if b > a => {
                out.push_str(&w[..a + 3]);
                out.push_str("***@");
                out.push_str(&w[b + 1..]);
            }
            _ => out.push_str(w),
        }
    }
    out
}

fn b64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for c in data.chunks(3) {
        let n = (c[0] as u32) << 16
            | (*c.get(1).unwrap_or(&0) as u32) << 8
            | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            if i <= c.len() {
                out.push(T[(n >> (18 - 6 * i) & 63) as usize] as char)
            } else {
                out.push('=')
            }
        }
    }
    out
}

static AUTH: std::sync::Mutex<Vec<(String, String)>> = std::sync::Mutex::new(Vec::new());

/// Registers a token for `host`, passed to git as a host-scoped `http.<url>.extraHeader` through the process
/// environment (GIT_CONFIG_*), so it is never written to disk and only sent to that host. This also covers the
/// lazy blob fetches of partial clones.
pub fn set_auth(host: &str, token: &str) {
    let header = format!(
        "Authorization: Basic {}",
        b64(format!("x-access-token:{token}").as_bytes())
    );
    let mut a = AUTH.lock().unwrap();
    a.retain(|(h, _)| h != host);
    a.push((host.to_string(), header));
    for (i, (h, v)) in a.iter().enumerate() {
        std::env::set_var(
            format!("GIT_CONFIG_KEY_{i}"),
            format!("http.https://{h}/.extraHeader"),
        );
        std::env::set_var(format!("GIT_CONFIG_VALUE_{i}"), v);
    }
    std::env::set_var("GIT_CONFIG_COUNT", a.len().to_string());
}

/// Cache directory for a repository, keyed by normalized remote.
pub fn cache_dir(root: &Path, normalized_remote: &str) -> PathBuf {
    root.join(normalized_remote.replace('/', "__"))
}

/// Ensures a blobless partial clone (no checkout) exists at `dir`.
pub fn ensure_clone(url: &str, dir: &Path) -> Result<()> {
    if dir.join("HEAD").exists() {
        return Ok(());
    }
    let parent = dir.parent().ok_or("bad cache dir")?;
    std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    git(
        parent,
        &[
            "clone",
            "--bare",
            "--filter=blob:none",
            url,
            dir.to_str().ok_or("bad path")?,
        ],
    )
    .map(|_| ())
}

/// Refspec fetching only the MR/PR head ref: GitHub `pull/N/head`, GitLab `merge-requests/N/head`.
pub fn mr_refspec(gitlab: bool, n: u64) -> String {
    if gitlab {
        format!("+refs/merge-requests/{n}/head:refs/perusal/mr/{n}")
    } else {
        format!("+refs/pull/{n}/head:refs/perusal/mr/{n}")
    }
}

pub fn fetch_mr(dir: &Path, gitlab: bool, n: u64) -> Result<String> {
    git(
        dir,
        &[
            "fetch",
            "--filter=blob:none",
            "origin",
            &mr_refspec(gitlab, n),
        ],
    )?;
    git(dir, &["rev-parse", &format!("refs/perusal/mr/{n}")])
}

pub fn merge_base(dir: &Path, a: &str, b: &str) -> Result<String> {
    git(dir, &["merge-base", a, b])
}

/// Detached worktree at `rev` (used as the agent's read-only file tree).
pub fn add_worktree(repo: &Path, path: &Path, rev: &str) -> Result<()> {
    git(
        repo,
        &[
            "worktree",
            "add",
            "--detach",
            path.to_str().ok_or("bad path")?,
            rev,
        ],
    )
    .map(|_| ())
}

/// Commits in `base..head`, oldest first: (sha, parents, subject).
pub fn commits(dir: &Path, base: &str, head: &str) -> Result<Vec<(String, Vec<String>, String)>> {
    let out = git(
        dir,
        &[
            "log",
            "--reverse",
            "--format=%H%x09%P%x09%s",
            &format!("{base}..{head}"),
        ],
    )?;
    Ok(out
        .lines()
        .filter_map(|l| {
            let p: Vec<&str> = l.splitn(3, '\t').collect();
            (p.len() == 3).then(|| {
                (
                    p[0].into(),
                    p[1].split_whitespace().map(String::from).collect(),
                    p[2].into(),
                )
            })
        })
        .collect())
}

#[derive(Debug, Clone, PartialEq)]
pub struct GraphRow {
    pub sha: String,
    pub parents: Vec<String>,
    pub subject: String,
    pub in_mr: bool,
    pub lane: usize,
    pub author: String,
    pub email: String,
}

fn graph_rows(out: &str, in_mr: bool, lane: usize) -> Vec<GraphRow> {
    out.lines()
        .filter_map(|l| {
            let p: Vec<&str> = l.splitn(5, '\t').collect();
            (p.len() == 5).then(|| GraphRow {
                sha: p[0].into(),
                parents: p[1].split_whitespace().map(String::from).collect(),
                author: p[2].into(),
                email: p[3].into(),
                subject: p[4].into(),
                in_mr,
                lane,
            })
        })
        .collect()
}

/// Commit graph rows newest first: the MR's commits (`base..head`) plus `context` commits of target-branch history.
/// Lanes: the MR line is lane 0, target-branch context lane 1.
pub fn graph(dir: &Path, base: &str, head: &str, context: usize) -> Result<Vec<GraphRow>> {
    const FMT: &str = "--format=%H%x09%P%x09%an%x09%ae%x09%s";
    let mut rows = graph_rows(
        &git(dir, &["log", FMT, &format!("{base}..{head}")])?,
        true,
        0,
    );
    rows.extend(graph_rows(
        &git(dir, &["log", &format!("-{context}"), FMT, base])?,
        false,
        1,
    ));
    Ok(rows)
}

/// Files touched by a commit (`from == None`) or by the range `from..to`.
pub fn files_in(dir: &Path, from: Option<&str>, to: &str) -> Result<Vec<String>> {
    let out = match from {
        None => git(
            dir,
            &[
                "diff-tree",
                "--no-commit-id",
                "--name-only",
                "-r",
                "-m",
                "--root",
                to,
            ],
        )?,
        Some(f) => git(dir, &["diff", "--name-only", f, to])?,
    };
    Ok(out.lines().map(String::from).collect())
}

/// Default branch: origin/HEAD target if known, else `main`, `master` or `develop` if present (in that order).
pub fn default_branch(dir: &Path) -> Result<String> {
    if let Ok(r) = git(
        dir,
        &["symbolic-ref", "--short", "refs/remotes/origin/HEAD"],
    ) {
        return Ok(r);
    }
    for b in ["main", "master", "develop"] {
        if git(dir, &["rev-parse", "--verify", "-q", b]).is_ok() {
            return Ok(b.into());
        }
    }
    Err("cannot determine the default branch".into())
}

/// Base for a local-branch review: merge-base of the branch and the default branch (or an explicit override).
pub fn local_base(dir: &Path, branch: &str, override_base: Option<&str>) -> Result<String> {
    let b = match override_base {
        Some(b) => b.to_string(),
        None => default_branch(dir)?,
    };
    merge_base(dir, &b, branch)
}

/// Exports the tree at `rev` into `dest` (a plain read-only snapshot without .git), for agents to read.
pub fn export_tree(dir: &Path, rev: &str, dest: &Path) -> Result<()> {
    std::fs::create_dir_all(dest).map_err(|e| e.to_string())?;
    let mut a = Command::new("git")
        .args(["archive", "--format=tar", rev])
        .current_dir(dir)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    let t = Command::new("tar")
        .args(["-x", "-C"])
        .arg(dest)
        .stdin(a.stdout.take().unwrap())
        .output()
        .map_err(|e| e.to_string())?;
    let o = a.wait_with_output().map_err(|e| e.to_string())?;
    if !o.status.success() {
        return Err(redact(&String::from_utf8_lossy(&o.stderr)));
    }
    if !t.status.success() {
        return Err(String::from_utf8_lossy(&t.stderr).to_string());
    }
    Ok(())
}

/// Unified patch for `base..head` (three-dot), for review prompts.
pub fn patch(dir: &Path, base: &str, head: &str) -> Result<String> {
    let o = Command::new("git")
        .args(["diff", "--no-color", "-U2", &format!("{base}...{head}")])
        .current_dir(dir)
        .output()
        .map_err(|e| e.to_string())?;
    if o.status.success() {
        Ok(String::from_utf8_lossy(&o.stdout).into_owned())
    } else {
        Err(redact(&String::from_utf8_lossy(&o.stderr)))
    }
}

/// File content at a revision, if present. Exact bytes as text (no trimming: line diffs depend on the final newline).
/// The files renamed between `base` and `head`, as `(old name, new name)`.
pub fn renames(dir: &Path, base: &str, head: &str) -> Vec<(String, String)> {
    try_renames(dir, base, head).unwrap_or_default()
}

/// [`renames`], failing when git cannot tell (a partial clone that cannot fetch the files it would compare).
pub fn try_renames(dir: &Path, base: &str, head: &str) -> Result<Vec<(String, String)>> {
    // `-z`: names come unquoted, whatever characters they hold
    let out = git(
        dir,
        &[
            "diff",
            "--name-status",
            "-z",
            "-M",
            "--diff-filter=R",
            base,
            head,
        ],
    )?;
    let fields: Vec<&str> = out.split('\0').collect();
    Ok(fields
        .as_chunks::<3>()
        .0
        .iter()
        .map(|r| (r[1].to_string(), r[2].to_string()))
        .collect())
}

pub fn show(dir: &Path, rev: &str, path: &str) -> Option<String> {
    let o = Command::new("git")
        .args(["show", &format!("{rev}:{path}")])
        .current_dir(dir)
        .output()
        .ok()?;
    o.status
        .success()
        .then(|| String::from_utf8_lossy(&o.stdout).into_owned())
}

/// Size in bytes of a file at a revision without reading it, if present.
pub fn blob_size(dir: &Path, rev: &str, path: &str) -> Option<u64> {
    let o = Command::new("git")
        .args(["cat-file", "-s", &format!("{rev}:{path}")])
        .current_dir(dir)
        .output()
        .ok()?;
    if !o.status.success() {
        return None;
    }
    String::from_utf8_lossy(&o.stdout).trim().parse().ok()
}

/// File content at a revision as raw bytes (images and other binary files), if present.
pub fn show_bytes(dir: &Path, rev: &str, path: &str) -> Option<Vec<u8>> {
    let o = Command::new("git")
        .args(["show", &format!("{rev}:{path}")])
        .current_dir(dir)
        .output()
        .ok()?;
    o.status.success().then_some(o.stdout)
}

/// Tells which files differ between two states of a review: their content at the head, or at the base they are compared with
/// (a moved target branch changes the diff too). Used to drop the "viewed" mark of a file that changed under the reviewer.
pub struct Changes<'a> {
    dir: &'a Path,
    old: (&'a str, &'a str),
    new: (&'a str, &'a str),
    /// `new name -> old name` of each state, read once: rename detection walks the whole tree.
    renamed: [std::collections::HashMap<String, String>; 2],
}

impl<'a> Changes<'a> {
    /// `old` and `new` are `(base, head)`.
    pub fn new(dir: &'a Path, old: (&'a str, &'a str), new: (&'a str, &'a str)) -> Self {
        let renamed = [old, new].map(|(base, head)| {
            renames(dir, base, head)
                .into_iter()
                .map(|(from, to)| (to, from))
                .collect()
        });
        Changes {
            dir,
            old,
            new,
            renamed,
        }
    }

    pub fn file(&self, path: &str) -> bool {
        // a renamed file is under its old name in the base
        let in_base = |base: &str, i: usize| {
            show(
                self.dir,
                base,
                self.renamed[i].get(path).map_or(path, String::as_str),
            )
        };
        show(self.dir, self.old.1, path) != show(self.dir, self.new.1, path)
            || in_base(self.old.0, 0) != in_base(self.new.0, 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn base64_matches_known() {
        assert_eq!(b64(b"x-access-token:abc"), "eC1hY2Nlc3MtdG9rZW46YWJj");
        assert_eq!(b64(b"ab"), "YWI=");
        assert_eq!(b64(b"a"), "YQ==");
    }
    #[test]
    fn redacts() {
        assert_eq!(
            redact("fatal: https://u:tok@host/x.git bad"),
            "fatal: https://***@host/x.git bad"
        );
    }
    #[test]
    fn refspecs() {
        assert!(mr_refspec(true, 5).contains("merge-requests/5"));
        assert!(mr_refspec(false, 5).contains("pull/5"));
    }
    #[test]
    fn detects_files_changed_between_heads() {
        let d = std::env::temp_dir().join(format!("perusal-fc-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let g = |a: &[&str]| {
            git(
                &d,
                ["-c", "user.name=t", "-c", "user.email=t@t"]
                    .iter()
                    .chain(a)
                    .copied()
                    .collect::<Vec<_>>()
                    .as_slice(),
            )
            .unwrap()
        };
        g(&["init", "-q", "-b", "main"]);
        std::fs::write(d.join("keep"), "k").unwrap();
        std::fs::write(d.join("edit"), "1").unwrap();
        g(&["add", "-A"]);
        g(&["commit", "-qm", "base"]);
        let base = g(&["rev-parse", "HEAD"]).trim().to_string();
        g(&["checkout", "-qb", "pr"]);
        std::fs::write(d.join("edit"), "2").unwrap();
        g(&["commit", "-qam", "one"]);
        let h1 = g(&["rev-parse", "HEAD"]).trim().to_string();
        std::fs::write(d.join("edit"), "3").unwrap();
        std::fs::write(d.join("new"), "n").unwrap();
        g(&["add", "-A"]);
        g(&["commit", "-qm", "two"]);
        let h2 = g(&["rev-parse", "HEAD"]).trim().to_string();
        assert!(Changes::new(&d, (&base, &h1), (&base, &h2)).file("edit")); // edited again
        assert!(!Changes::new(&d, (&base, &h1), (&base, &h2)).file("keep")); // untouched
        assert!(Changes::new(&d, (&base, &h1), (&base, &h2)).file("new")); // appeared
        assert!(!Changes::new(&d, (&base, &h2), (&base, &h2)).file("edit")); // same state
        let _ = std::fs::remove_dir_all(&d);
    }
    #[test]
    fn a_renamed_file_is_compared_under_its_old_name_in_each_base() {
        let d = std::env::temp_dir().join(format!("perusal-fcr-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let g = |a: &[&str]| {
            git(
                &d,
                ["-c", "user.name=t", "-c", "user.email=t@t"]
                    .iter()
                    .chain(a)
                    .copied()
                    .collect::<Vec<_>>()
                    .as_slice(),
            )
            .unwrap()
        };
        let rev = || g(&["rev-parse", "HEAD"]).trim().to_string();
        let body: String = (1..=20).map(|i| format!("line {i}\n")).collect();
        g(&["init", "-q", "-b", "main"]);
        std::fs::write(d.join("a"), &body).unwrap();
        g(&["add", "-A"]);
        g(&["commit", "-qm", "base"]);
        let base = rev();
        g(&["checkout", "-qb", "pr"]);
        g(&["mv", "a", "b"]);
        g(&["commit", "-qm", "rename"]);
        let head = rev();
        g(&["checkout", "-q", "main"]);
        std::fs::write(d.join("a"), body.replace("line 3\n", "three\n")).unwrap();
        g(&["commit", "-qam", "target moves"]);
        let moved = rev();
        assert!(Changes::new(&d, (&base, &head), (&moved, &head)).file("b")); // the old side changed
        assert!(!Changes::new(&d, (&base, &head), (&base, &head)).file("b"));
        let _ = std::fs::remove_dir_all(&d);
    }
    #[test]
    fn clone_fetch_and_commits() {
        let d = std::env::temp_dir().join(format!("perusal-go-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let up = d.join("up");
        std::fs::create_dir_all(&up).unwrap();
        let g = |a: &[&str]| {
            git(
                &up,
                ["-c", "user.name=t", "-c", "user.email=t@t"]
                    .iter()
                    .chain(a)
                    .copied()
                    .collect::<Vec<_>>()
                    .as_slice(),
            )
            .unwrap();
        };
        g(&["init", "-q", "-b", "main"]);
        std::fs::write(up.join("a"), "1").unwrap();
        g(&["add", "-A"]);
        g(&["commit", "-qm", "base"]);
        g(&["checkout", "-qb", "pr"]);
        std::fs::write(up.join("a"), "2").unwrap();
        g(&["commit", "-qam", "change"]);
        g(&["update-ref", "refs/pull/7/head", "HEAD"]);
        g(&["checkout", "-q", "main"]);
        g(&["config", "uploadpack.allowFilter", "true"]);
        g(&["config", "uploadpack.allowAnySHA1InWant", "true"]);
        let c = cache_dir(&d.join("cache"), "host/o/r");
        ensure_clone(&format!("file://{}", up.display()), &c).unwrap();
        let sha = fetch_mr(&c, false, 7).unwrap();
        let mb = merge_base(&c, "refs/perusal/mr/7", "main").unwrap();
        let cs = commits(&c, &mb, &sha).unwrap();
        assert_eq!(cs.len(), 1);
        assert_eq!(cs[0].2, "change");
        let _ = std::fs::remove_dir_all(&d);
    }

    fn repo() -> PathBuf {
        use std::sync::atomic::{AtomicU32, Ordering};
        static N: AtomicU32 = AtomicU32::new(0);
        let d = std::env::temp_dir().join(format!(
            "perusal-gr-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::SeqCst)
        ));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }
    fn g(d: &Path, a: &[&str]) -> String {
        git(
            d,
            ["-c", "user.name=t", "-c", "user.email=t@t"]
                .iter()
                .chain(a)
                .copied()
                .collect::<Vec<_>>()
                .as_slice(),
        )
        .unwrap()
    }
    #[test]
    fn graph_range_and_local_base() {
        let d = repo();
        g(&d, &["init", "-q", "-b", "main"]);
        {
            let (f, c) = ("a", "1");
            std::fs::write(d.join(f), c).unwrap();
        }
        g(&d, &["add", "-A"]);
        g(&d, &["commit", "-qm", "base"]);
        g(&d, &["checkout", "-qb", "feat"]);
        std::fs::write(d.join("x"), "x").unwrap();
        g(&d, &["add", "-A"]);
        g(&d, &["commit", "-qm", "c1"]);
        std::fs::write(d.join("y"), "y").unwrap();
        g(&d, &["add", "-A"]);
        g(&d, &["commit", "-qm", "c2"]);
        let base = local_base(&d, "feat", None).unwrap();
        let rows = graph(&d, &base, "feat", 5).unwrap();
        assert_eq!(rows.iter().filter(|r| r.in_mr).count(), 2);
        assert_eq!(rows[0].subject, "c2");
        assert!(rows.last().map(|r| !r.in_mr).unwrap());
        let c1 = rows[1].sha.clone();
        let c2 = rows[0].sha.clone();
        assert_eq!(files_in(&d, None, &c1).unwrap(), vec!["x"]);
        assert_eq!(files_in(&d, None, &c2).unwrap(), vec!["y"]);
        let mut both = files_in(&d, Some(&base), "feat").unwrap();
        both.sort();
        assert_eq!(both, vec!["x", "y"]);
        let snap = d.join("snap");
        export_tree(&d, "feat", &snap).unwrap();
        assert_eq!(std::fs::read_to_string(snap.join("x")).unwrap(), "x");
        assert!(!snap.join(".git").exists());
        assert!(patch(&d, "main", "feat").unwrap().contains("+x"));
        assert_eq!(show(&d, "feat", "x").unwrap(), "x");
        std::fs::write(d.join("nl"), "a\nb\n").unwrap();
        g(&d, &["add", "-A"]);
        g(&d, &["commit", "-qm", "nl"]);
        assert_eq!(show(&d, "feat", "nl").unwrap(), "a\nb\n");
        assert!(show(&d, "main", "x").is_none());
        let _ = std::fs::remove_dir_all(&d);
    }
}
