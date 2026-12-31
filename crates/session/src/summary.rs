//! Aggregating the files of a review before reading them: totals, and the biggest directories, extensions, languages or statuses.
use perusal_diff::FileStat;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum By {
    Dir,
    Ext,
    Language,
    Status,
}

impl By {
    pub fn parse(s: &str) -> Option<By> {
        match s {
            "dir" => Some(By::Dir),
            "ext" => Some(By::Ext),
            "language" => Some(By::Language),
            "status" => Some(By::Status),
            _ => None,
        }
    }
    pub fn as_str(self) -> &'static str {
        match self {
            By::Dir => "dir",
            By::Ext => "ext",
            By::Language => "language",
            By::Status => "status",
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Totals {
    pub files: usize,
    pub additions: u64,
    pub deletions: u64,
    pub viewed: usize,
    pub noisy: usize,
    pub generated: usize,
    pub binary: usize,
    pub whitespace_only: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    pub key: String,
    pub files: usize,
    pub additions: u64,
    pub deletions: u64,
    pub viewed: usize,
    pub noisy: usize,
}

/// The directory of `path` cut to `depth` folders (`src/a/` for `src/a/b/c.rs` at depth 2), or `(root)` for a file at the top.
pub fn dir_key(path: &str, depth: usize) -> String {
    let parts: Vec<&str> = path.split('/').collect();
    if parts.len() < 2 {
        return "(root)".into();
    }
    let dirs = &parts[..parts.len() - 1];
    format!("{}/", dirs[..dirs.len().min(depth.max(1))].join("/"))
}

pub fn key_of(f: &FileStat, by: By, depth: usize) -> String {
    match by {
        By::Dir => dir_key(&f.path, depth),
        By::Ext if f.ext().is_empty() => "(none)".into(),
        By::Ext => f.ext().to_string(),
        By::Language => match perusal_filter::language(f.ext()) {
            "" => "(other)".into(),
            l => l.to_string(),
        },
        By::Status => f.status.as_str().to_string(),
    }
}

pub fn totals(files: &[FileStat], idx: &[usize]) -> Totals {
    let mut t = Totals::default();
    for &i in idx {
        let f = &files[i];
        t.files += 1;
        t.additions += u64::from(f.additions);
        t.deletions += u64::from(f.deletions);
        t.viewed += usize::from(f.viewed);
        t.noisy += usize::from(f.noisy());
        t.generated += usize::from(f.generated);
        t.binary += usize::from(f.binary);
        t.whitespace_only += usize::from(f.ws_only());
    }
    t
}

/// Every group of the selected files, biggest first: most files, then most changed lines, then name.
pub fn groups(files: &[FileStat], idx: &[usize], by: By, depth: usize) -> Vec<Group> {
    let mut map: std::collections::BTreeMap<String, Group> = Default::default();
    for &i in idx {
        let f = &files[i];
        let key = key_of(f, by, depth);
        let g = map.entry(key.clone()).or_insert(Group {
            key,
            files: 0,
            additions: 0,
            deletions: 0,
            viewed: 0,
            noisy: 0,
        });
        g.files += 1;
        g.additions += u64::from(f.additions);
        g.deletions += u64::from(f.deletions);
        g.viewed += usize::from(f.viewed);
        g.noisy += usize::from(f.noisy());
    }
    let mut v: Vec<Group> = map.into_values().collect();
    v.sort_by(|a, b| {
        b.files
            .cmp(&a.files)
            .then((b.additions + b.deletions).cmp(&(a.additions + a.deletions)))
            .then(a.key.cmp(&b.key))
    });
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    use perusal_diff::Status;

    fn files() -> Vec<FileStat> {
        let mut v = vec![
            FileStat::new("vendor/a/x.js", Status::Added, 10, 0),
            FileStat::new("vendor/a/y.js", Status::Added, 5, 0),
            FileStat::new("src/m/one.rs", Status::Modified, 3, 1),
            FileStat::new("src/m/deep/two.rs", Status::Modified, 2, 2),
            FileStat::new("README", Status::Modified, 1, 1),
            FileStat::new("docs/a.md", Status::Deleted, 0, 9),
        ];
        v[2].viewed = true;
        v
    }

    #[test]
    fn directories_are_cut_to_the_depth() {
        assert_eq!(dir_key("a/b/c/d.rs", 1), "a/");
        assert_eq!(dir_key("a/b/c/d.rs", 2), "a/b/");
        assert_eq!(dir_key("a/b.rs", 5), "a/");
        assert_eq!(dir_key("b.rs", 2), "(root)");
        assert_eq!(dir_key("a/b/c.rs", 0), "a/");
    }

    #[test]
    fn groups_are_biggest_first() {
        let f = files();
        let all: Vec<usize> = (0..f.len()).collect();
        let g = groups(&f, &all, By::Dir, 2);
        let keys: Vec<&str> = g.iter().map(|g| g.key.as_str()).collect();
        // src/m/deep/ is cut to src/m/ at depth 2
        assert_eq!(keys, ["vendor/a/", "src/m/", "docs/", "(root)"]);
        assert_eq!((g[0].files, g[0].additions, g[0].noisy), (2, 15, 2));
        let by_ext = groups(&f, &all, By::Ext, 1);
        assert_eq!(by_ext[0].key, "js");
        assert!(by_ext.iter().any(|g| g.key == "(none)"));
        let by_lang = groups(&f, &all, By::Language, 1);
        assert!(by_lang.iter().any(|g| g.key == "rust" && g.files == 2));
        assert!(by_lang.iter().any(|g| g.key == "(other)"));
        let by_status = groups(&f, &all, By::Status, 1);
        assert_eq!(by_status[0].key, "modified");
        assert_eq!(by_status[0].files, 3);
    }

    #[test]
    fn totals_count_the_selection_only() {
        let f = files();
        let t = totals(&f, &[0, 1, 2]);
        assert_eq!(
            (t.files, t.additions, t.deletions, t.viewed, t.noisy),
            (3, 18, 1, 1, 2)
        );
        assert_eq!(totals(&f, &[]), Totals::default());
        assert_eq!(By::parse("language"), Some(By::Language));
        assert_eq!(By::parse("x"), None);
    }
}
