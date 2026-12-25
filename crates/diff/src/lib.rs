//! Per-file stats index, noisy-file rules and grouping. UI-free.
pub mod image;
pub mod text;
use std::path::Path;
use std::process::Command;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Status {
    Added,
    Modified,
    Deleted,
    Renamed,
}

impl Status {
    pub fn as_str(&self) -> &'static str {
        match self {
            Status::Added => "added",
            Status::Modified => "modified",
            Status::Deleted => "deleted",
            Status::Renamed => "renamed",
        }
    }
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct FileStat {
    pub path: String,
    /// Where a renamed file came from (`None` otherwise); reading the old side of a rename needs it.
    pub old_path: Option<String>,
    pub status: Status,
    pub additions: u32,
    pub deletions: u32,
    pub hunks: u32,
    pub size: u64,
    pub binary: bool,
    pub symlink: bool,
    pub generated: bool,
    #[serde(skip)]
    pub viewed: bool,
    #[serde(skip)]
    pub comments: u32,
    #[serde(skip)]
    pub unresolved: u32,
    #[serde(skip)]
    pub ai_flagged: bool,
    /// Changed lines when whitespace is ignored (`git diff -w`); equals `changed()` until computed.
    pub meaningful: u32,
    /// Text of the changed lines (added and removed, without the +/- marks), joined by newlines. `None` until `load_content` ran.
    #[serde(skip)]
    pub content: Option<std::sync::Arc<str>>,
}

impl FileStat {
    pub fn new(path: &str, status: Status, additions: u32, deletions: u32) -> Self {
        FileStat {
            path: path.into(),
            old_path: None,
            status,
            additions,
            deletions,
            hunks: 1,
            size: 0,
            binary: false,
            symlink: false,
            generated: is_noisy_path(path),
            viewed: false,
            comments: 0,
            unresolved: 0,
            ai_flagged: false,
            meaningful: additions + deletions,
            content: None,
        }
    }
    /// True when one side of a side-by-side view would be empty or a mere copy of the other: added and deleted files, and files
    /// that only gain lines or only lose lines. Those are shown in a single column.
    pub fn one_sided(&self) -> bool {
        matches!(self.status, Status::Added | Status::Deleted)
            || (self.additions > 0) != (self.deletions > 0)
    }
    pub fn name(&self) -> &str {
        self.path.rsplit('/').next().unwrap_or(&self.path)
    }
    pub fn ext(&self) -> &str {
        let n = self.name();
        n.rsplit_once('.').map(|x| x.1).unwrap_or("")
    }
    pub fn net(&self) -> i64 {
        self.additions as i64 - self.deletions as i64
    }
    pub fn changed(&self) -> u32 {
        self.additions + self.deletions
    }
    /// True when every change in the file is whitespace only (text files with changes).
    pub fn ws_only(&self) -> bool {
        !self.binary && self.changed() > 0 && self.meaningful == 0
    }
    pub fn change_ratio(&self) -> f64 {
        let t = self.changed();
        if t == 0 {
            0.0
        } else {
            self.additions.min(self.deletions) as f64 / t as f64
        }
    }
    /// Noisy files collapse by default: patterns plus size limits.
    pub fn noisy(&self) -> bool {
        self.binary || self.generated || self.size > 1_000_000 || self.changed() > 5_000
    }
}

pub fn is_noisy_path(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    const LOCKS: [&str; 6] = [
        "Cargo.lock",
        "package-lock.json",
        "yarn.lock",
        "pnpm-lock.yaml",
        "poetry.lock",
        "go.sum",
    ];
    LOCKS.contains(&name)
        || name.ends_with(".min.js")
        || name.ends_with(".min.css")
        || name.ends_with(".map")
        || path.starts_with("vendor/")
        || path.contains("/vendor/")
        || path.starts_with("dist/")
        || path.contains("/dist/")
}

/// Parses `git diff --raw -z` (modes, status, paths) and `git diff --numstat -z` (counts) into the stats index.
/// Handles renames (`old\0new`) and symlinks (mode 120000 on either side).
pub fn parse_diff_z(raw: &str, numstat: &str) -> Vec<FileStat> {
    use std::collections::HashMap;
    struct Meta {
        status: Status,
        symlink: bool,
    }
    let mut meta: HashMap<String, Meta> = HashMap::new();
    let mut it = raw.split('\0').filter(|t| !t.is_empty());
    while let Some(m) = it.next() {
        let Some(m) = m.strip_prefix(':') else {
            continue;
        };
        let f: Vec<&str> = m.split(' ').collect();
        if f.len() < 5 {
            continue;
        }
        let st = f[4].chars().next().unwrap_or('M');
        let path = if st == 'R' || st == 'C' {
            it.next();
            it.next()
        } else {
            it.next()
        };
        let Some(path) = path else { break };
        let status = match st {
            'A' => Status::Added,
            'D' => Status::Deleted,
            'R' => Status::Renamed,
            _ => Status::Modified,
        };
        meta.insert(
            path.to_string(),
            Meta {
                status,
                symlink: f[0] == "120000" || f[1] == "120000",
            },
        );
    }
    let mut out = Vec::new();
    let mut it = numstat.split('\0').filter(|t| !t.is_empty() || false);
    // numstat -z: "add\tdel\tpath\0" or, for renames, "add\tdel\t\0old\0new\0" (the empty path is significant)
    let toks: Vec<&str> = numstat.split('\0').collect();
    let mut i = 0;
    let _ = it.next();
    while i < toks.len() {
        let t = toks[i];
        i += 1;
        let p: Vec<&str> = t.splitn(3, '\t').collect();
        if p.len() < 3 {
            continue;
        }
        let mut old_path = None;
        let path = if p[2].is_empty() {
            old_path = toks.get(i).map(|s| s.to_string());
            i += 1;
            let n = toks.get(i).copied().unwrap_or("");
            i += 1;
            n.to_string()
        } else {
            p[2].to_string()
        };
        let m = meta.get(&path);
        let mut f = FileStat::new(
            &path,
            m.map(|m| m.status).unwrap_or(Status::Modified),
            p[0].parse().unwrap_or(0),
            p[1].parse().unwrap_or(0),
        );
        f.old_path = old_path.filter(|o| !o.is_empty() && *o != path);
        f.binary = p[0] == "-";
        f.symlink = m.map(|m| m.symlink).unwrap_or(false);
        out.push(f);
    }
    out
}

/// Computes the stats index for `base..head` in the repo at `repo`, via the git CLI.
pub fn index_range(repo: &Path, base: &str, head: &str) -> std::io::Result<Vec<FileStat>> {
    let run = |args: &[&str]| -> std::io::Result<String> {
        let o = Command::new("git")
            .args(args)
            .arg(format!("{base}...{head}"))
            .current_dir(repo)
            .output()?;
        if !o.status.success() {
            return Err(std::io::Error::other(
                String::from_utf8_lossy(&o.stderr).to_string(),
            ));
        }
        Ok(String::from_utf8_lossy(&o.stdout).to_string())
    };
    let raw = run(&["diff", "--raw", "--no-abbrev", "-z", "-M"])?;
    let mut files = parse_diff_z(&raw, &run(&["diff", "--numstat", "-z", "-M"])?);
    fill_sizes(repo, &raw, &mut files);
    // files that disappear from a whitespace-ignoring diff are whitespace-only changes
    let w: std::collections::HashMap<String, u32> =
        parse_diff_z("", &run(&["diff", "-w", "--numstat", "-z", "-M"])?)
            .into_iter()
            .map(|f| (f.path.clone(), f.changed()))
            .collect();
    for f in &mut files {
        if !f.binary {
            f.meaningful = w.get(&f.path).copied().unwrap_or(0);
        }
    }
    Ok(files)
}

/// The blob each file of `git diff --raw --no-abbrev -z` has at the head (a deleted file: at the base), and whether its
/// content changed. Submodules are left out: they name a commit of another repository.
fn raw_blobs(raw: &str) -> std::collections::HashMap<String, (String, bool)> {
    let mut out = std::collections::HashMap::new();
    let mut it = raw.split('\0').filter(|t| !t.is_empty());
    while let Some(m) = it.next() {
        let Some(m) = m.strip_prefix(':') else {
            continue;
        };
        let f: Vec<&str> = m.split(' ').collect();
        if f.len() < 5 {
            continue;
        }
        if f[4].starts_with(['R', 'C']) {
            it.next();
        }
        let Some(path) = it.next() else { break };
        let (mode, oid) = if f[4].starts_with('D') {
            (f[0], f[2])
        } else {
            (f[1], f[3])
        };
        if mode != "160000" {
            out.insert(path.to_string(), (oid.to_string(), f[2] != f[3]));
        }
    }
    out
}

/// The sizes of `oids`, in one `git cat-file` process. `lazy` lets a partial clone download a missing blob (one request each);
/// without it git fails as soon as one is missing (git 2.43 and older may ignore that and download).
fn batch_sizes(
    repo: &Path,
    oids: &[&str],
    lazy: bool,
) -> Option<std::collections::HashMap<String, u64>> {
    let mut c = Command::new("git");
    c.args(["cat-file", "--batch-check=%(objectname) %(objectsize)"]);
    if !lazy {
        c.env("GIT_NO_LAZY_FETCH", "1");
    }
    let o = with_stdin(c.current_dir(repo), oids)?;
    o.status.success().then(|| {
        String::from_utf8_lossy(&o.stdout)
            .lines()
            .filter_map(|l| {
                let (oid, size) = l.split_once(' ')?;
                Some((oid.to_string(), size.parse().ok()?))
            })
            .collect()
    })
}

/// Runs `c` with one line per item on its input, written from a thread so that a long list cannot fill the pipes.
fn with_stdin(c: &mut Command, lines: &[&str]) -> Option<std::process::Output> {
    use std::io::Write;
    use std::process::Stdio;
    let mut child = c
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .ok()?;
    let mut input = child.stdin.take()?;
    let text = lines.iter().map(|l| format!("{l}\n")).collect::<String>();
    let writer = std::thread::spawn(move || input.write_all(text.as_bytes()));
    let out = child.wait_with_output().ok();
    let _ = writer.join();
    out
}

/// Downloads blobs a partial clone lacks in one request, the way git does it itself.
fn fetch_blobs(repo: &Path, oids: &[&str]) {
    let mut c = Command::new("git");
    c.args([
        "-c",
        "fetch.negotiationAlgorithm=noop",
        "fetch",
        "origin",
        "--no-tags",
        "--no-write-fetch-head",
        "--recurse-submodules=no",
        "--filter=blob:none",
        "--stdin",
    ]);
    let _ = with_stdin(c.current_dir(repo), oids);
}

/// Sets `FileStat::size`. Reading the diff has already brought the blobs of changed content into a partial clone; only
/// pure renames and mode changes can still be missing, and those are downloaded together. A size that cannot be read
/// (offline) stays 0.
fn fill_sizes(repo: &Path, raw: &str, files: &mut [FileStat]) {
    let blobs = raw_blobs(raw);
    let all: Vec<&str> = blobs.values().map(|b| b.0.as_str()).collect();
    if all.is_empty() {
        return;
    }
    let sizes = batch_sizes(repo, &all, false)
        .or_else(|| {
            let unchanged: Vec<&str> = blobs
                .values()
                .filter(|b| !b.1)
                .map(|b| b.0.as_str())
                .collect();
            fetch_blobs(repo, &unchanged);
            batch_sizes(repo, &all, false)
        })
        .or_else(|| {
            let changed: Vec<&str> = blobs
                .values()
                .filter(|b| b.1)
                .map(|b| b.0.as_str())
                .collect();
            batch_sizes(repo, &changed, true)
        })
        .unwrap_or_default();
    for f in files {
        if let Some(size) = blobs.get(&f.path).and_then(|b| sizes.get(&b.0)) {
            f.size = *size;
        }
    }
}

/// Bumped when the meaning of an indexed field changes, so an older cache is read again from git.
const INDEX_VERSION: u32 = 2;

/// The stats index as text, for the on-disk cache. Only what git says is kept: viewed marks, comments and content are not.
pub fn encode_index(files: &[FileStat]) -> Option<String> {
    serde_json::to_string(&(INDEX_VERSION, files)).ok()
}

/// The inverse of [`encode_index`]; `None` for text of another version or that does not parse.
pub fn decode_index(text: &str) -> Option<Vec<FileStat>> {
    let (version, files): (u32, Vec<FileStat>) = serde_json::from_str(text).ok()?;
    (version == INDEX_VERSION).then_some(files)
}

/// Fills `FileStat::content` for every text file from one `git diff -U0` of `base...head`, so filters can search inside the changes.
pub fn load_content(
    repo: &Path,
    base: &str,
    head: &str,
    files: &mut [FileStat],
) -> std::io::Result<()> {
    let o = Command::new("git")
        .args([
            "-c",
            "core.quotepath=off",
            "diff",
            "--no-color",
            "-U0",
            "-M",
            &format!("{base}...{head}"),
        ])
        .current_dir(repo)
        .output()?;
    if !o.status.success() {
        return Err(std::io::Error::other(
            String::from_utf8_lossy(&o.stderr).to_string(),
        ));
    }
    let mut map = parse_changed_text(&String::from_utf8_lossy(&o.stdout));
    for f in files.iter_mut() {
        f.content = Some(map.remove(&f.path).unwrap_or_default().into());
    }
    Ok(())
}

/// Splits a unified patch into the changed lines of each file (new path; the old one for deleted files).
pub fn parse_changed_text(patch: &str) -> std::collections::HashMap<String, String> {
    let mut out: std::collections::HashMap<String, String> = Default::default();
    let (mut path, mut in_hunk): (Option<String>, bool) = (None, false);
    for line in patch.lines() {
        if line.starts_with("diff --git ") {
            path = None;
            in_hunk = false;
            continue;
        }
        if !in_hunk {
            if let Some(p) = line.strip_prefix("+++ b/") {
                path = Some(p.into());
            } else if let Some(p) = line.strip_prefix("--- a/") {
                if path.is_none() {
                    path = Some(p.into());
                }
            } else if line.starts_with("@@") {
                in_hunk = true;
            }
            continue;
        }
        if line.starts_with("@@") {
            continue;
        }
        if let (Some(p), Some(t)) = (
            &path,
            line.strip_prefix('+').or_else(|| line.strip_prefix('-')),
        ) {
            let e = out.entry(p.clone()).or_default();
            e.push_str(t);
            e.push('\n');
        }
    }
    out
}

/// Number of decimal digits in `n` (0 has one); sizes the line-number column.
pub fn digits(n: u32) -> usize {
    n.max(1).ilog10() as usize + 1
}

pub mod rules;
pub use rules::{group_files, GroupRule};

#[cfg(test)]
mod tests {
    #[test]
    fn one_sided_files() {
        assert!(FileStat::new("a", Status::Added, 4, 0).one_sided());
        assert!(FileStat::new("a", Status::Deleted, 0, 4).one_sided());
        assert!(FileStat::new("DECISIONS.md", Status::Modified, 1, 0).one_sided()); // only additions
        assert!(FileStat::new("a", Status::Modified, 0, 2).one_sided()); // only deletions
        assert!(!FileStat::new("a", Status::Modified, 3, 2).one_sided());
        assert!(!FileStat::new("a", Status::Renamed, 0, 0).one_sided());
    }
    #[test]
    fn changed_text_per_file() {
        let patch = "diff --git a/x.rs b/x.rs\n--- a/x.rs\n+++ b/x.rs\n@@ -1 +1 @@\n-old line\n+new line\n@@ -9,0 +10 @@\n+--dashes\ndiff --git a/g.rs b/g.rs\ndeleted file mode 100644\n--- a/g.rs\n+++ /dev/null\n@@ -1 +0,0 @@\n-gone\n";
        let m = parse_changed_text(patch);
        assert_eq!(m["x.rs"], "old line\nnew line\n--dashes\n");
        assert_eq!(m["g.rs"], "gone\n");
    }
    #[test]
    fn digit_counts() {
        assert_eq!(
            (
                digits(0),
                digits(9),
                digits(10),
                digits(99_999),
                digits(100_000)
            ),
            (1, 1, 2, 5, 6)
        );
    }
    use super::*;
    #[test]
    fn diff_z_parses_modes_renames_and_symlinks() {
        let raw = ":100644 100644 aaa bbb M\0a/b.rs\0:000000 100644 000 ccc A\0img.png\0:100644 100644 ddd eee R090\0old/n.rs\0new/n.rs\0:120000 120000 f1 f2 M\0link\0";
        let num = "3\t1\ta/b.rs\0-\t-\timg.png\0".to_string()
            + "2\t2\t\0old/n.rs\0new/n.rs\0"
            + "1\t1\tlink\0";
        let f = parse_diff_z(raw, &num);
        assert_eq!(f.len(), 4);
        assert_eq!(
            (f[0].path.as_str(), f[0].additions, f[0].status),
            ("a/b.rs", 3, Status::Modified)
        );
        assert!(f[1].binary && f[1].noisy() && f[1].status == Status::Added);
        assert_eq!(
            (f[2].path.as_str(), f[2].status),
            ("new/n.rs", Status::Renamed)
        );
        assert!(f[3].symlink && !f[0].symlink);
    }
    #[test]
    fn noisy_paths() {
        assert!(is_noisy_path("web/package-lock.json"));
        assert!(is_noisy_path("a/b.min.js"));
        assert!(!is_noisy_path("src/a.rs"));
    }
    #[test]
    fn index_real_repo() {
        let d = std::env::temp_dir().join(format!("perusal-idx-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let run = |a: &[&str]| {
            assert!(Command::new("git")
                .args(["-c", "user.name=t", "-c", "user.email=t@t"])
                .args(a)
                .current_dir(&d)
                .status()
                .unwrap()
                .success());
        };
        std::fs::create_dir_all(&d).unwrap();
        run(&["init", "-q", "-b", "main"]);
        std::fs::write(d.join("a.txt"), "1\n2\n").unwrap();
        run(&["add", "-A"]);
        run(&["commit", "-qm", "a"]);
        run(&["checkout", "-qb", "f"]);
        std::fs::write(d.join("a.txt"), "1\n3\n4\n").unwrap();
        std::fs::write(d.join("b.txt"), "x\n").unwrap();
        run(&["add", "-A"]);
        run(&["commit", "-qm", "b"]);
        std::os::unix::fs::symlink("a.txt", d.join("ln")).unwrap();
        std::fs::write(d.join("w.txt"), "a\nb\n").unwrap();
        run(&["add", "-A"]);
        run(&["commit", "-qm", "ln"]);
        run(&["checkout", "-qb", "g", "main"]);
        std::fs::write(d.join("w.txt"), "a\nb\n").unwrap();
        run(&["add", "-A"]);
        run(&["commit", "-qm", "w0"]);
        std::fs::write(d.join("w.txt"), "a\n    b\n").unwrap();
        run(&["add", "-A"]);
        run(&["commit", "-qm", "w1"]);
        let g = index_range(&d, "main", "g").unwrap();
        let w = g.iter().find(|x| x.path == "w.txt").unwrap();
        assert!(w.status == Status::Added && !w.ws_only());
        run(&["checkout", "-q", "f"]);
        run(&["checkout", "-qb", "h", "f"]);
        std::fs::write(d.join("w.txt"), "a\n   b\n").unwrap();
        run(&["add", "-A"]);
        run(&["commit", "-qm", "w2"]);
        let h = index_range(&d, "f", "h").unwrap();
        let w = h.iter().find(|x| x.path == "w.txt").unwrap();
        assert!(w.ws_only(), "{w:?}");
        let mut f = index_range(&d, "main", "f").unwrap();
        f.sort_by(|a, b| a.path.cmp(&b.path));
        assert!(f.iter().find(|x| x.path == "ln").unwrap().symlink);
        assert!(!f.iter().find(|x| x.path == "a.txt").unwrap().symlink);
        let f: Vec<FileStat> = f
            .into_iter()
            .filter(|x| x.path != "ln" && x.path != "w.txt")
            .collect();
        assert_eq!((f[0].additions, f[0].deletions), (2, 1));
        assert_eq!(f[1].status, Status::Added);
        let _ = std::fs::remove_dir_all(&d);
    }
}

#[cfg(test)]
mod index_cache_tests {
    use super::*;

    #[test]
    fn the_index_round_trips_without_review_state() {
        let mut f = FileStat::new("src/new name.rs", Status::Renamed, 3, 1);
        f.old_path = Some("src/old.rs".into());
        f.meaningful = 0;
        f.symlink = true;
        let want = f.clone();
        (f.viewed, f.comments, f.ai_flagged) = (true, 2, true);
        let text = encode_index(&[f]).unwrap();
        assert_eq!(decode_index(&text).unwrap(), [want]);
    }

    #[test]
    fn another_version_or_junk_is_not_used() {
        assert!(decode_index("[0,[]]").is_none());
        assert!(decode_index("not json").is_none());
    }
}
