//! Review view model: file list, batches, viewed progress, quit prompt.
use perusal_core::store::Store;
use perusal_diff::{group_files, FileStat, GroupRule};
use std::collections::HashSet;

pub struct ReviewVm {
    pub review: i64,
    pub files: Vec<FileStat>,
    pub filter: String,
    pub sort: String,
    pub grouping: bool,
    /// Rules used when `grouping` is on.
    pub rules: Vec<GroupRule>,
    /// Order files as the directory tree shows them (folders first), so n/p follow the Files panel.
    pub dir_order: bool,
    pub exclude_noisy_from_progress: bool,
    /// Per file path: (comments, unresolved threads) already on the host, counted next to local drafts.
    pub remote_counts: std::collections::HashMap<String, (u32, u32)>,
    /// Hide files whose changes are whitespace only.
    pub hide_whitespace: bool,
    /// When set, only these paths (a commit or commit range) are listed.
    pub commit_scope: Option<HashSet<String>>,
    /// Files at the end of `files` that only the selected commits touch (added and removed again, say).
    scope_only: usize,
    pub visible: Vec<usize>,
    batches: Vec<Vec<usize>>,
    pub cursor: usize,
    /// "mark as viewed" toggle carried by the next-batch button.
    pub mark_on_next: bool,
    history: Vec<usize>,
    /// Batches the user built by hand (ctrl/shift-click). They override automatic grouping for their members.
    pub manual: Vec<Vec<usize>>,
    /// (repo, base, head) to read changed text from, so filters and sorts that use `content` can load it on first use.
    pub content_src: Option<(std::path::PathBuf, String, String)>,
}

#[derive(Debug, PartialEq)]
pub enum QuitChoice {
    Submit,
    KeepForLater,
    Discard,
}

impl ReviewVm {
    pub fn new(store: &Store, review: i64, mut files: Vec<FileStat>) -> Self {
        let viewed = store.viewed(review).unwrap_or_default();
        for f in &mut files {
            f.viewed = viewed.contains(&f.path);
        }
        let mut vm = ReviewVm {
            review,
            files,
            filter: String::new(),
            sort: String::new(),
            grouping: false,
            rules: perusal_diff::rules::builtin_rules(),
            dir_order: false,
            exclude_noisy_from_progress: false,
            remote_counts: Default::default(),
            hide_whitespace: false,
            commit_scope: None,
            scope_only: 0,
            visible: vec![],
            batches: vec![],
            cursor: 0,
            mark_on_next: false,
            history: vec![],
            manual: vec![],
            content_src: None,
        };
        let _ = vm.refresh();
        vm
    }
    /// Lists only what the selected commits changed (`files` is their own diff), or the whole review again with `None`.
    /// A file the commits touch that the review's diff no longer shows is added at the end while they are selected, so the
    /// indices of the review's files (manual groups) stay as they are. Call `refresh` afterwards.
    pub fn set_commit_scope(&mut self, files: Option<Vec<FileStat>>) {
        self.files.truncate(self.files.len() - self.scope_only);
        self.scope_only = 0;
        self.commit_scope = files.map(|files| {
            let paths = files.iter().map(|f| f.path.clone()).collect();
            let known: HashSet<&str> = self.files.iter().map(|f| f.path.as_str()).collect();
            let extra: Vec<FileStat> = files
                .into_iter()
                .filter(|f| !known.contains(f.path.as_str()))
                .collect();
            self.scope_only = extra.len();
            self.files.extend(extra);
            paths
        });
    }
    /// The files of the whole review, whatever is selected in the commit graph.
    pub fn review_files(&self) -> &[FileStat] {
        &self.files[..self.files.len() - self.scope_only]
    }
    /// Recomputes visible files and batches after any filter/sort/scope change.
    pub fn refresh(&mut self) -> Result<(), String> {
        self.ensure_content()?;
        let mut idx = perusal_filter::filter(&self.files, &self.filter)?;
        if let Some(scope) = &self.commit_scope {
            idx.retain(|&i| scope.contains(&self.files[i].path));
        } else {
            let n = self.files.len() - self.scope_only;
            idx.retain(|&i| i < n);
        }
        if self.hide_whitespace {
            idx.retain(|&i| !self.files[i].ws_only());
        }
        perusal_filter::sort(&self.files, &mut idx, &self.sort)?;
        if self.dir_order {
            idx.sort_by_cached_key(|&i| crate::tree::tree_key(&self.files[i].path));
        }
        self.batches = if self.grouping {
            let sel: Vec<FileStat> = idx.iter().map(|&i| self.files[i].clone()).collect();
            group_files(&sel, &self.rules)
                .into_iter()
                .map(|g| g.into_iter().map(|j| idx[j]).collect())
                .collect()
        } else {
            idx.iter().map(|&i| vec![i]).collect()
        };
        // manual groups: members (that are visible) form one batch at the position of the first member
        for g in &self.manual {
            let members: Vec<usize> = idx.iter().copied().filter(|i| g.contains(i)).collect();
            if members.len() < 2 {
                continue;
            }
            let Some(pos) = self
                .batches
                .iter()
                .position(|b| b.iter().any(|i| members.contains(i)))
            else {
                continue;
            };
            for b in &mut self.batches {
                b.retain(|i| !members.contains(i));
            }
            self.batches.insert(pos, members);
            self.batches.retain(|b| !b.is_empty());
        }
        self.visible = idx;
        self.cursor = self.cursor.min(self.batches.len().saturating_sub(1));
        Ok(())
    }
    /// Loads the changed text of every file once, when the filter or sort reads `content`.
    fn ensure_content(&mut self) -> Result<(), String> {
        let Some((repo, base, head)) = self.content_src.clone() else {
            return Ok(());
        };
        if self.files.iter().all(|f| f.content.is_some())
            || !(perusal_filter::uses_content(&self.filter)
                || perusal_filter::uses_content(&self.sort))
        {
            return Ok(());
        }
        perusal_diff::load_content(&repo, &base, &head, &mut self.files)
            .map_err(|e| format!("could not read file contents: {e}"))
    }
    /// Sets the sort expression, keeping the old one if the new one is invalid.
    pub fn set_sort(&mut self, f: &str) -> Result<(), String> {
        let old = std::mem::replace(&mut self.sort, f.into());
        self.refresh().inspect_err(|_| {
            self.sort = old;
        })
    }
    pub fn set_filter(&mut self, f: &str) -> Result<(), String> {
        let old = std::mem::replace(&mut self.filter, f.into());
        self.refresh().inspect_err(|_| {
            self.filter = old;
        })
    }
    /// Records the host's threads as `(file path, comments in the thread, resolved)`; the next `sync_review_state` counts them.
    pub fn set_remote_threads(&mut self, threads: &[(String, usize, bool)]) {
        self.remote_counts.clear();
        for (path, n, resolved) in threads {
            let e = self.remote_counts.entry(path.clone()).or_default();
            e.0 += *n as u32;
            if !resolved {
                e.1 += 1;
            }
        }
    }
    /// Refreshes per-file comment counts and the AI flag from saved drafts, so filters like `ai` and `comments > 0` work.
    pub fn sync_review_state(&mut self, store: &Store) {
        let drafts = store.drafts(self.review).unwrap_or_default();
        for f in &mut self.files {
            let mine: Vec<_> = drafts
                .iter()
                .filter(|d| d.file.as_deref() == Some(f.path.as_str()))
                .collect();
            let (rc, ru) = self.remote_counts.get(&f.path).copied().unwrap_or((0, 0));
            f.comments = mine.len() as u32 + rc;
            f.unresolved = ru;
            f.ai_flagged = mine.iter().any(|d| d.ai);
        }
    }
    /// Reads what another process may have changed in the database (viewed marks, manual groups, comment counts and, with
    /// `saved_view`, the filter and sort), keeping the file the cursor is on.
    pub fn reread(&mut self, store: &Store, saved_view: bool) {
        let keep = self
            .current_batch()
            .first()
            .map(|&i| self.files[i].path.clone());
        if let (true, Ok(Some((f, s)))) = (saved_view, store.ui(self.review)) {
            if f != self.filter {
                let _ = self.set_filter(&f);
            }
            if s != self.sort {
                let _ = self.set_sort(&s);
            }
        }
        let viewed = store.viewed(self.review).unwrap_or_default();
        for f in &mut self.files {
            f.viewed = viewed.contains(&f.path);
        }
        self.sync_review_state(store);
        if let Ok(g) = store.load_groups(self.review) {
            self.set_manual_paths(g);
        }
        let _ = self.refresh();
        if let Some(p) = keep {
            self.select_path(&p);
        }
    }
    /// Makes `members` one batch (needs at least two). Files already in another manual group leave it.
    pub fn group_files_manually(&mut self, members: Vec<usize>) {
        if members.len() < 2 {
            return;
        }
        for g in &mut self.manual {
            g.retain(|i| !members.contains(i));
        }
        self.manual.retain(|g| g.len() >= 2);
        self.manual.push(members.clone());
        let _ = self.refresh();
        self.select_file(members[0]);
    }
    /// Manual groups as file paths (stable across reloads).
    pub fn manual_paths(&self) -> Vec<Vec<String>> {
        self.manual
            .iter()
            .map(|g| {
                g.iter()
                    .filter_map(|&i| self.files.get(i).map(|f| f.path.clone()))
                    .collect()
            })
            .collect()
    }
    /// Restores manual groups saved by path; paths that are no longer in the review are skipped.
    pub fn set_manual_paths(&mut self, groups: Vec<Vec<String>>) {
        self.manual = groups
            .into_iter()
            .map(|g| {
                g.iter()
                    .filter_map(|p| self.files.iter().position(|f| &f.path == p))
                    .collect::<Vec<_>>()
            })
            .filter(|g| g.len() >= 2)
            .collect();
        let _ = self.refresh();
    }
    /// Dissolves the manual group containing `fi`.
    pub fn ungroup(&mut self, fi: usize) {
        self.manual.retain(|g| !g.contains(&fi));
        let _ = self.refresh();
    }
    pub fn is_manually_grouped(&self, fi: usize) -> bool {
        self.manual.iter().any(|g| g.contains(&fi))
    }
    /// Moves the cursor to the batch containing file `i` (clicking a file in the list).
    pub fn select_file(&mut self, i: usize) {
        if let Some(b) = self.batches.iter().position(|b| b.contains(&i)) {
            if b != self.cursor {
                self.history.push(self.cursor);
            }
            self.cursor = b;
        }
    }
    /// Moves the cursor to the batch holding the file at `path`; false when that file is not visible (filtered out, outside the commit scope).
    pub fn select_path(&mut self, path: &str) -> bool {
        let Some(i) = self.files.iter().position(|f| f.path == path) else {
            return false;
        };
        if !self.batches.iter().any(|b| b.contains(&i)) {
            return false;
        }
        self.select_file(i);
        true
    }
    pub fn current_batch(&self) -> &[usize] {
        self.batches
            .get(self.cursor)
            .map(|v| v.as_slice())
            .unwrap_or(&[])
    }
    pub fn batches_contain_together(&self, a: usize, b: usize) -> bool {
        self.batches
            .iter()
            .any(|x| x.contains(&a) && x.contains(&b))
    }
    pub fn batch_count(&self) -> usize {
        self.batches.len()
    }
    pub fn set_viewed(&mut self, store: &Store, i: usize, v: bool) {
        self.files[i].viewed = v;
        let _ = store.set_viewed(self.review, &self.files[i].path.clone(), v);
    }
    /// Next batch: applies the viewed toggle to the current batch, then advances; after the last batch it wraps to the first.
    /// Returns false only when there is nowhere else to go.
    pub fn next(&mut self, store: &Store) -> bool {
        if self.mark_on_next {
            for i in self.current_batch().to_vec() {
                self.set_viewed(store, i, true);
            }
        }
        if self.batches.len() < 2 {
            return false;
        }
        self.history.push(self.cursor);
        self.cursor = (self.cursor + 1) % self.batches.len();
        true
    }
    /// Back to the previous batch (covers a forgotten comment).
    pub fn back(&mut self) -> bool {
        if let Some(c) = self.history.pop() {
            self.cursor = c;
            true
        } else {
            false
        }
    }
    /// (viewed, total) honoring the noisy-file setting.
    pub fn progress(&self) -> (usize, usize) {
        let it = self
            .review_files()
            .iter()
            .filter(|f| !(self.exclude_noisy_from_progress && f.noisy()));
        let (mut v, mut t) = (0, 0);
        for f in it {
            t += 1;
            if f.viewed {
                v += 1;
            }
        }
        (v, t)
    }
    /// Quit prompt is needed only when there are unsubmitted drafts.
    pub fn needs_quit_prompt(&self, store: &Store) -> bool {
        store
            .drafts(self.review)
            .map(|d| !d.is_empty())
            .unwrap_or(false)
    }
    pub fn quit(&self, store: &Store, c: QuitChoice) -> Result<(), String> {
        match c {
            QuitChoice::Discard => store.discard(self.review).map_err(|e| e.to_string()),
            _ => Ok(()),
        } // Submit is handled by the caller before; Keep leaves the journal as is.
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use perusal_diff::Status;
    fn setup() -> (Store, ReviewVm) {
        let s = Store::memory().unwrap();
        let r = s.open_review("k", "t", "h", 5).unwrap();
        let fs = vec![
            FileStat::new("a/foo.h", Status::Modified, 5, 1),
            FileStat::new("b/foo.cpp", Status::Modified, 50, 1),
            FileStat::new("c/bar.rs", Status::Added, 9, 0),
            FileStat::new("Cargo.lock", Status::Modified, 100, 100),
            FileStat::new("d/baz.rs", Status::Modified, 1, 1),
        ];
        let mut vm = ReviewVm::new(&s, r, fs);
        vm.mark_on_next = true;
        (s, vm)
    }
    #[test]
    fn batch_flow_marks_and_goes_back() {
        let (s, mut vm) = setup();
        assert_eq!(vm.batch_count(), 5);
        assert_eq!(vm.progress(), (0, 5));
        assert!(vm.next(&s));
        assert_eq!(vm.progress(), (1, 5));
        vm.mark_on_next = false;
        assert!(vm.next(&s));
        assert_eq!(vm.progress(), (1, 5));
        assert!(vm.back());
        assert_eq!(vm.cursor, 1);
        assert!(vm.back());
        assert!(!vm.back());
        assert_eq!(s.progress(vm.review).unwrap().0, 1); // persisted
    }
    #[test]
    fn grouping_batches_related_files() {
        let (s, mut vm) = setup();
        vm.grouping = true;
        vm.refresh().unwrap();
        assert_eq!(vm.batch_count(), 4);
        assert_eq!(vm.current_batch().len(), 2);
        vm.next(&s);
        assert_eq!(vm.progress().0, 2);
    }
    #[test]
    fn filter_drives_batches_and_bad_filter_is_rejected() {
        let (_s, mut vm) = setup();
        vm.set_filter("additions > 8").unwrap();
        assert_eq!(vm.batch_count(), 3);
        assert!(vm.set_filter("nope >").is_err());
        assert_eq!(vm.filter, "additions > 8");
        vm.sort = "additions desc".into();
        vm.refresh().unwrap();
        assert_eq!(vm.files[vm.current_batch()[0]].path, "Cargo.lock");
    }
    #[test]
    fn reread_picks_up_what_another_process_wrote() {
        let (s, mut vm) = setup();
        vm.select_file(3);
        let path = vm.files[3].path.clone();
        let other = vm.files[1].path.clone();
        s.set_viewed(vm.review, &other, true).unwrap();
        s.add_draft(vm.review, Some(&other), Some((1, 1)), "from the CLI", false)
            .unwrap();
        s.save_groups(
            vm.review,
            &[vec![vm.files[0].path.clone(), vm.files[2].path.clone()]],
        )
        .unwrap();
        vm.reread(&s, true);
        assert!(vm.files[1].viewed && vm.files[1].comments == 1 && vm.is_manually_grouped(2));
        assert_eq!(
            vm.files[vm.current_batch()[0]].path,
            path,
            "the cursor stays on its file"
        );
        s.set_ui(vm.review, "", "name desc").unwrap();
        vm.reread(&s, true);
        assert_eq!(
            (
                vm.sort.as_str(),
                vm.files[vm.current_batch()[0]].path.as_str()
            ),
            ("name desc", path.as_str())
        );
    }
    #[test]
    fn manual_groups_by_path_roundtrip() {
        let (_s, mut vm) = setup();
        vm.group_files_manually(vec![2, 4]);
        let saved = vm.manual_paths();
        assert_eq!(saved.len(), 1);
        vm.ungroup(2);
        assert!(vm.manual.is_empty());
        vm.set_manual_paths(saved);
        assert!(vm.is_manually_grouped(4));
        vm.set_manual_paths(vec![vec!["gone.rs".into(), "also-gone.rs".into()]]);
        assert!(vm.manual.is_empty());
    }
    #[test]
    fn manual_groups_override_and_ungroup() {
        let (s, mut vm) = setup();
        vm.group_files_manually(vec![2, 4]);
        assert_eq!(vm.batch_count(), 4);
        assert_eq!(vm.current_batch(), &[2, 4]);
        assert!(vm.is_manually_grouped(4));
        vm.next(&s);
        assert_eq!(vm.progress().0, 2); // the whole batch is marked together
        vm.ungroup(2);
        assert_eq!(vm.batch_count(), 5);
        assert!(!vm.is_manually_grouped(4));
        vm.group_files_manually(vec![0]);
        assert_eq!(vm.batch_count(), 5); // a single file is not a group
        vm.grouping = true;
        vm.refresh().unwrap();
        vm.group_files_manually(vec![0, 3]);
        assert!(vm.batches_contain_together(0, 3));
    }
    #[test]
    fn ai_flag_and_comment_counts_drive_filters() {
        let (s, mut vm) = setup();
        s.add_draft(vm.review, Some("c/bar.rs"), Some((1, 1)), "x", true)
            .unwrap();
        s.add_draft(vm.review, Some("a/foo.h"), None, "y", false)
            .unwrap();
        vm.sync_review_state(&s);
        vm.set_filter("ai").unwrap();
        assert_eq!(
            vm.visible
                .iter()
                .map(|&i| vm.files[i].path.as_str())
                .collect::<Vec<_>>(),
            vec!["c/bar.rs"]
        );
        vm.set_filter("comments > 0").unwrap();
        assert_eq!(vm.visible.len(), 2);
    }
    #[test]
    fn sort_expression_and_next_does_not_mark_viewed() {
        let (s, mut vm) = setup();
        vm.mark_on_next = false;
        vm.set_sort("additions desc").unwrap();
        assert_eq!(vm.files[vm.visible[0]].path, "Cargo.lock");
        assert!(vm.set_sort("nope >").is_err());
        assert_eq!(vm.sort, "additions desc");
        assert!(vm.next(&s));
        assert_eq!(vm.progress().0, 0); // moving on is not the same as having viewed it
    }
    #[test]
    fn dir_order_follows_tree() {
        let (_s, mut vm) = setup();
        vm.dir_order = true;
        vm.refresh().unwrap();
        let order: Vec<&str> = vm
            .visible
            .iter()
            .map(|&i| vm.files[i].path.as_str())
            .collect();
        assert_eq!(
            order,
            vec!["a/foo.h", "b/foo.cpp", "c/bar.rs", "d/baz.rs", "Cargo.lock"]
        );
    }
    #[test]
    fn next_wraps_and_whitespace_hides() {
        let (s, mut vm) = setup();
        for _ in 0..4 {
            assert!(vm.next(&s));
        }
        assert_eq!(vm.cursor, 4);
        assert!(vm.next(&s));
        assert_eq!(vm.cursor, 0);
        vm.commit_scope = Some(["c/bar.rs".to_string()].into());
        vm.refresh().unwrap();
        assert!(!vm.next(&s));
        vm.commit_scope = None;
        vm.files[0].meaningful = 0;
        vm.refresh().unwrap();
        assert_eq!(vm.batch_count(), 5);
        vm.hide_whitespace = true;
        vm.refresh().unwrap();
        assert_eq!(vm.batch_count(), 4);
    }
    #[test]
    fn noisy_exclusion_and_commit_scope() {
        let (_s, mut vm) = setup();
        vm.exclude_noisy_from_progress = true;
        assert_eq!(vm.progress().1, 4);
        vm.commit_scope = Some(["c/bar.rs".to_string()].into());
        vm.refresh().unwrap();
        assert_eq!(vm.batch_count(), 1);
    }
    #[test]
    fn a_commit_scope_lists_files_the_review_diff_does_not_have() {
        let (_s, mut vm) = setup();
        let total = vm.progress().1;
        let mut scratch = vm.files[0].clone();
        scratch.path = "notes.tmp".into();
        vm.set_commit_scope(Some(vec![scratch]));
        vm.refresh().unwrap();
        let listed: Vec<&str> = vm
            .visible
            .iter()
            .map(|&i| vm.files[i].path.as_str())
            .collect();
        assert_eq!(listed, ["notes.tmp"]);
        assert_eq!(vm.progress().1, total, "progress counts the review's files");
        vm.set_commit_scope(None);
        vm.refresh().unwrap();
        assert!(vm.visible.iter().all(|&i| vm.files[i].path != "notes.tmp"));
        assert_eq!((vm.files.len(), vm.visible.len()), (total, total));
    }
    #[test]
    fn host_threads_count_as_comments() {
        let (s, mut vm) = setup();
        vm.set_remote_threads(&[("c/bar.rs".into(), 3, false), ("c/bar.rs".into(), 1, true)]);
        vm.sync_review_state(&s);
        let f = vm.files.iter().find(|f| f.path == "c/bar.rs").unwrap();
        assert_eq!((f.comments, f.unresolved), (4, 1));
    }
    #[test]
    fn quit_prompt_and_discard() {
        let (s, vm) = setup();
        assert!(!vm.needs_quit_prompt(&s));
        s.add_draft(vm.review, None, None, "x", false).unwrap();
        assert!(vm.needs_quit_prompt(&s));
        vm.quit(&s, QuitChoice::KeepForLater).unwrap();
        assert_eq!(s.recent().unwrap().len(), 1);
        vm.quit(&s, QuitChoice::Discard).unwrap();
        assert!(s.recent().unwrap().is_empty());
    }
    #[test]
    fn resumes_viewed_after_crash() {
        let (s, mut vm) = setup();
        vm.next(&s);
        let again = ReviewVm::new(
            &s,
            vm.review,
            vm.files
                .iter()
                .map(|f| FileStat::new(&f.path, f.status, f.additions, f.deletions))
                .collect(),
        );
        assert_eq!(again.progress().0, 1);
    }
    #[test]
    fn content_is_loaded_only_when_the_filter_reads_it() {
        let dir = std::env::temp_dir().join(format!("perusal-vm-content-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let git = |a: &[&str]| {
            assert!(std::process::Command::new("git")
                .args(["-c", "user.name=t", "-c", "user.email=t@t"])
                .args(a)
                .current_dir(&dir)
                .output()
                .unwrap()
                .status
                .success())
        };
        git(&["init", "-q", "-b", "main"]);
        std::fs::write(dir.join("a.txt"), "one\n").unwrap();
        std::fs::write(dir.join("b.txt"), "one\n").unwrap();
        git(&["add", "."]);
        git(&["commit", "-qm", "base"]);
        git(&["checkout", "-qb", "f"]);
        std::fs::write(dir.join("a.txt"), "one\nTODO later\n").unwrap();
        std::fs::write(dir.join("b.txt"), "one\ntwo\n").unwrap();
        git(&["commit", "-qam", "change"]);
        let files = perusal_diff::index_range(&dir, "main", "f").unwrap();
        let store = Store::open(":memory:").unwrap();
        let review = store.open_review("k", "t", "f", 2).unwrap();
        let mut vm = ReviewVm::new(&store, review, files);
        vm.content_src = Some((dir.clone(), "main".into(), "f".into()));
        vm.set_filter("additions > 0").unwrap();
        assert!(vm.files.iter().all(|f| f.content.is_none()));
        vm.set_filter("content ~ \"TODO\"").unwrap();
        assert_eq!(
            vm.visible
                .iter()
                .map(|&i| vm.files[i].path.as_str())
                .collect::<Vec<_>>(),
            vec!["a.txt"]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
