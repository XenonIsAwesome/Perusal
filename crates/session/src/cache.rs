//! The disk space Perusal uses besides the database: partial clones (`cache/`) and the read-only code snapshots agents work in
//! (`snapshots/`). Both can be rebuilt, so pruning only ever costs a download or an export.
use crate::paths::SNAPSHOT_SUFFIX;
use crate::{Error, Result};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A blobless clone of one project, shared by its reviews.
    Clone,
    /// The code of one review at one head.
    Snapshot,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Clone => "clone",
            Kind::Snapshot => "snapshot",
        }
    }
}

/// What a saved review may still use.
#[derive(Debug, Clone)]
pub struct Owner {
    pub id: i64,
    /// The review key (`remote:URL` or `local:PATH#BRANCH`).
    pub key: String,
    /// The pinned head.
    pub head: String,
}

impl Owner {
    /// The clone directory name of a remote review.
    fn clone_name(&self) -> Option<String> {
        let mr = perusal_providers::parse_mr_url(self.key.strip_prefix("remote:")?).ok()?;
        let norm =
            perusal_core::presets::normalize_remote(&format!("https://{}/{}", mr.host, mr.project));
        perusal_gitops::cache_dir(Path::new(""), &norm)
            .to_str()
            .map(String::from)
    }

    /// The commit a local review's branch points at now; its pinned head is only the branch name.
    fn local_tip(&self) -> Option<String> {
        let (repo, branch) = self.key.strip_prefix("local:")?.rsplit_once('#')?;
        perusal_gitops::git(
            Path::new(repo),
            &[
                "rev-parse",
                "--verify",
                "-q",
                &format!("{branch}^{{commit}}"),
            ],
        )
        .ok()
    }

    /// Whether the snapshot `<review>-<commit>-v2` is this review at its current head. A local review's pinned head is only the
    /// branch name, and a folder named after the branch (older versions of the app made those) is never used again.
    fn owns_snapshot(&self, name: &str) -> bool {
        let Some((id, rev)) = name
            .strip_suffix(SNAPSHOT_SUFFIX)
            .and_then(|n| n.split_once('-'))
        else {
            return false;
        };
        let short = |s: &str| s[..floor_boundary(s, 12)].to_string();
        id.parse() == Ok(self.id)
            && if self.key.starts_with("local:") {
                self.local_tip().is_some_and(|sha| short(&sha) == rev)
            } else {
                short(&self.head) == rev
            }
    }
}

fn floor_boundary(s: &str, max: usize) -> usize {
    let mut n = max.min(s.len());
    while !s.is_char_boundary(n) {
        n -= 1;
    }
    n
}

#[derive(Debug, Clone)]
pub struct Entry {
    pub kind: Kind,
    pub name: String,
    pub path: PathBuf,
    pub bytes: u64,
    /// Seconds since the epoch of the latest change seen.
    pub used: u64,
    /// The saved reviews that use it.
    pub reviews: Vec<i64>,
}

pub fn clone_root(data: &Path) -> PathBuf {
    data.join("cache")
}

pub fn snapshot_root(data: &Path) -> PathBuf {
    data.join("snapshots")
}

fn secs(t: SystemTime) -> u64 {
    t.duration_since(SystemTime::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn modified(p: &Path) -> u64 {
    std::fs::symlink_metadata(p)
        .and_then(|m| m.modified())
        .map(secs)
        .unwrap_or(0)
}

/// Bytes under `p`; symlinks are counted as links, never followed.
fn size(p: &Path) -> u64 {
    let Ok(m) = std::fs::symlink_metadata(p) else {
        return 0;
    };
    if !m.is_dir() {
        return m.len();
    }
    std::fs::read_dir(p)
        .map(|rd| rd.flatten().map(|e| size(&e.path())).sum())
        .unwrap_or(0)
}

/// The latest change of the folder or anything directly in it (a fetch touches `FETCH_HEAD`, an export writes the marker).
fn last_used(p: &Path) -> u64 {
    let inner = std::fs::read_dir(p)
        .map(|rd| rd.flatten().map(|e| modified(&e.path())).max())
        .ok()
        .flatten();
    modified(p).max(inner.unwrap_or(0))
}

/// Every clone and snapshot under `data`, biggest first.
pub fn list(data: &Path, owners: &[Owner]) -> Vec<Entry> {
    let mut out = vec![];
    for (kind, root) in [
        (Kind::Clone, clone_root(data)),
        (Kind::Snapshot, snapshot_root(data)),
    ] {
        let Ok(rd) = std::fs::read_dir(&root) else {
            continue;
        };
        for e in rd.flatten() {
            let path = e.path();
            let name = e.file_name().to_string_lossy().into_owned();
            let reviews = owners
                .iter()
                .filter(|o| match kind {
                    Kind::Clone => o.clone_name().as_deref() == Some(name.as_str()),
                    Kind::Snapshot => o.owns_snapshot(&name),
                })
                .map(|o| o.id)
                .collect();
            out.push(Entry {
                kind,
                bytes: size(&path),
                used: last_used(&path),
                name,
                path,
                reviews,
            });
        }
    }
    out.sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.name.cmp(&b.name)));
    out
}

/// Entries no saved review uses and, with `older_than` (seconds), that have not changed for that long.
pub fn unused(entries: Vec<Entry>, now: u64, older_than: Option<u64>) -> Vec<Entry> {
    entries
        .into_iter()
        .filter(|e| e.reviews.is_empty())
        .filter(|e| older_than.is_none_or(|age| now.saturating_sub(e.used) >= age))
        .collect()
}

/// Deletes one entry. A symlink is removed, not what it points to.
pub fn remove(e: &Entry) -> Result<()> {
    let is_dir = std::fs::symlink_metadata(&e.path).is_ok_and(|m| m.is_dir());
    let r = if is_dir {
        std::fs::remove_dir_all(&e.path)
    } else {
        std::fs::remove_file(&e.path)
    };
    r.map_err(|x| Error::Internal(format!("cannot remove {}: {x}", e.path.display())))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put(dir: &Path, name: &str, bytes: usize) {
        std::fs::create_dir_all(dir.join(name)).unwrap();
        std::fs::write(dir.join(name).join("f"), vec![0u8; bytes]).unwrap();
    }

    #[test]
    fn owned_entries_are_kept_and_age_limits_the_rest() {
        let d = std::env::temp_dir().join(format!("perusal-cache-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        put(&clone_root(&d), "github.com__o__r", 10);
        put(&clone_root(&d), "github.com__o__gone", 30);
        put(&snapshot_root(&d), "1-abcdefabcdef-v2", 5);
        // made by an older version at the review's current head
        put(&snapshot_root(&d), "1-abcdefabcdef", 7);
        // named after the branch by an older app: it may hold old code, so it is never reused
        put(&snapshot_root(&d), "2-feature_long", 1);
        let owners = [
            Owner {
                id: 1,
                key: "remote:https://github.com/o/r/pull/3".into(),
                head: "abcdefabcdef123456".into(),
            },
            Owner {
                id: 2,
                key: "local:/repo#feature/long-name".into(),
                head: "ffff".into(),
            },
        ];
        let all = list(&d, &owners);
        assert_eq!(all.len(), 5);
        assert_eq!(
            (all[0].name.as_str(), all[0].bytes),
            ("github.com__o__gone", 30)
        );
        let now = secs(SystemTime::now());
        assert!(unused(all.clone(), now, Some(3600)).is_empty());
        let mut gone: Vec<String> = unused(all.clone(), now, None)
            .into_iter()
            .map(|e| e.name)
            .collect();
        gone.sort();
        assert_eq!(
            gone,
            ["1-abcdefabcdef", "2-feature_long", "github.com__o__gone"]
        );
        for e in unused(all, now, None) {
            remove(&e).unwrap();
        }
        assert_eq!(list(&d, &owners).len(), 2);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[cfg(unix)]
    #[test]
    fn a_symlink_is_not_followed() {
        let d = std::env::temp_dir().join(format!("perusal-cache-link-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        put(&d, "precious", 100);
        std::fs::create_dir_all(clone_root(&d)).unwrap();
        std::os::unix::fs::symlink(d.join("precious"), clone_root(&d).join("link")).unwrap();
        let all = list(&d, &[]);
        assert!(all[0].bytes < 100);
        remove(&all[0]).unwrap();
        assert!(d.join("precious/f").exists());
        let _ = std::fs::remove_dir_all(&d);
    }
}
