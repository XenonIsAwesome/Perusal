//! Batches and grouping rules without a window: walking the batches of the saved view (`batch next|back`), making and dissolving
//! manual groups, and editing and testing the grouping rules. Everything works on the same [`ReviewVm`] the desktop app uses.
//!
//! The position is saved with the review (`Store::set_position`): the first file of the current batch. A later process finds the
//! batch again by that file, so `batch next` in a terminal and the next click in the app agree.
use crate::select::batches_of;
use crate::{Error, Result};
use perusal_app::vm::ReviewVm;
use perusal_core::store::Store;
use perusal_diff::{FileStat, GroupRule};
use regex::Regex;

fn db(e: impl std::fmt::Display) -> Error {
    Error::Internal(format!("database: {e}"))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BatchKind {
    /// One file.
    Single,
    /// Files a grouping rule relates.
    Auto,
    /// A group somebody made with `batch group` (or Ctrl/Shift+click).
    Manual,
}

impl BatchKind {
    pub fn as_str(self) -> &'static str {
        match self {
            BatchKind::Single => "single",
            BatchKind::Auto => "auto",
            BatchKind::Manual => "manual",
        }
    }
}

pub fn kind_of(vm: &ReviewVm, batch: &[usize]) -> BatchKind {
    if batch.len() < 2 {
        BatchKind::Single
    } else if batch.iter().all(|&i| vm.is_manually_grouped(i)) {
        BatchKind::Manual
    } else {
        BatchKind::Auto
    }
}

/// Saves the position: the first file of the current batch. The saved commit range is kept.
pub fn save_position(store: &Store, vm: &ReviewVm) -> Result<()> {
    let file = vm
        .current_batch()
        .first()
        .map(|&i| vm.files[i].path.clone());
    let commits = store.position(vm.review).map_err(db)?.and_then(|(_, c)| c);
    store
        .set_position(
            vm.review,
            file.as_deref(),
            commits.as_ref().map(|(a, b)| (a.as_str(), b.as_str())),
        )
        .map_err(db)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Move {
    /// Batch indexes (0-based) before and after.
    pub from: usize,
    pub to: usize,
    /// The cursor did not change (one batch, the first one going back, or everything viewed).
    pub stayed: bool,
    /// `next` went past the last batch and came back to the first.
    pub wrapped: bool,
    /// `--unviewed` found no batch with a file left to view.
    pub all_viewed: bool,
    /// `back` was asked at the first batch.
    pub at_start: bool,
    /// Paths marked viewed on the way out (`--mark`); with a dry run, the ones that would be.
    pub marked: Vec<String>,
}

/// Moves to the next batch, wrapping at the end. `mark` marks the batch you leave as viewed first; `only_unviewed` skips batches whose
/// files are all viewed. With `dry_run` nothing is written (the cursor of `vm` still moves, so the caller can print the new batch).
pub fn next(
    vm: &mut ReviewVm,
    store: &Store,
    mark: bool,
    only_unviewed: bool,
    dry_run: bool,
) -> Result<Move> {
    let batches = batches_of(vm);
    if batches.is_empty() {
        return Err(Error::NotFound(
            "no files in the saved view, so there are no batches".into(),
        ));
    }
    let n = batches.len();
    let from = vm.cursor.min(n - 1);
    let mut marked = vec![];
    for &i in &batches[from] {
        if mark && !vm.files[i].viewed {
            marked.push(vm.files[i].path.clone());
        }
    }
    let viewed_after =
        |vm: &ReviewVm, i: usize| vm.files[i].viewed || (mark && batches[from].contains(&i));
    let mut to = None;
    for step in 1..=n {
        let j = (from + step) % n;
        if only_unviewed && batches[j].iter().all(|&i| viewed_after(vm, i)) {
            continue;
        }
        to = Some(j);
        break;
    }
    if mark && !dry_run {
        for &i in &batches[from] {
            vm.set_viewed(store, i, true);
        }
    }
    let all_viewed = to.is_none();
    let to = to.unwrap_or(from);
    let stayed = to == from;
    vm.cursor = to;
    if !dry_run {
        save_position(store, vm)?;
    }
    Ok(Move {
        from,
        to,
        stayed,
        wrapped: !stayed && to < from,
        all_viewed,
        at_start: false,
        marked,
    })
}

/// Back one batch (no wrapping: going back is for a forgotten comment, not for walking around).
pub fn back(vm: &mut ReviewVm, store: &Store, dry_run: bool) -> Result<Move> {
    let n = vm.batch_count();
    if n == 0 {
        return Err(Error::NotFound(
            "no files in the saved view, so there are no batches".into(),
        ));
    }
    let from = vm.cursor.min(n - 1);
    let to = from.saturating_sub(1);
    vm.cursor = to;
    if !dry_run && to != from {
        save_position(store, vm)?;
    }
    Ok(Move {
        from,
        to,
        stayed: to == from,
        wrapped: false,
        all_viewed: false,
        at_start: from == 0,
        marked: vec![],
    })
}

/// Moves the cursor to batch `n` (1-based) without saving anything.
pub fn goto(vm: &mut ReviewVm, n: usize) -> Result<()> {
    let count = vm.batch_count();
    if n == 0 || n > count {
        return Err(Error::InvalidInput(format!(
            "there is no batch {n}: the saved view has {count}"
        )));
    }
    vm.cursor = n - 1;
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Grouped {
    /// The members that exist in the review, as indexes into `vm.files`.
    pub members: Vec<usize>,
    /// How many of them the saved view shows. Fewer than two means no batch forms until the view changes.
    pub visible: usize,
}

/// Makes `members` one manual batch. Files already in another manual batch leave it.
pub fn group(
    vm: &mut ReviewVm,
    store: &Store,
    members: Vec<usize>,
    dry_run: bool,
) -> Result<Grouped> {
    let mut members = members;
    members.sort_unstable();
    members.dedup();
    if members.len() < 2 {
        return Err(Error::InvalidInput(
            "a batch needs at least two files".into(),
        ));
    }
    vm.group_files_manually(members.clone());
    if !dry_run {
        store
            .save_groups(vm.review, &vm.manual_paths())
            .map_err(db)?;
        save_position(store, vm)?;
    }
    let visible = members.iter().filter(|i| vm.visible.contains(i)).count();
    Ok(Grouped { members, visible })
}

/// Dissolves the manual batch of every file in `members`; returns the paths whose group went.
pub fn ungroup(
    vm: &mut ReviewVm,
    store: &Store,
    members: &[usize],
    dry_run: bool,
) -> Result<Vec<String>> {
    let mut dissolved = vec![];
    for &i in members {
        if vm.is_manually_grouped(i) {
            dissolved.push(vm.files[i].path.clone());
            vm.ungroup(i);
        }
    }
    if !dry_run && !dissolved.is_empty() {
        store
            .save_groups(vm.review, &vm.manual_paths())
            .map_err(db)?;
    }
    Ok(dissolved)
}

/// Dissolves every manual batch; returns how many there were.
pub fn ungroup_all(vm: &mut ReviewVm, store: &Store, dry_run: bool) -> Result<usize> {
    let n = vm.manual.len();
    vm.manual.clear();
    let _ = vm.refresh();
    if !dry_run && n > 0 {
        store.save_groups(vm.review, &[]).map_err(db)?;
    }
    Ok(n)
}

// ---- grouping rules ----

pub(crate) fn rule_id_ok(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 40
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// Adds a custom rule. The id must be new, the pattern must compile and have a `(?P<stem>...)` group.
pub fn add_rule(rules: &mut Vec<GroupRule>, id: &str, label: &str, pattern: &str) -> Result<()> {
    if !rule_id_ok(id) {
        return Err(Error::InvalidInput(format!(
            "'{id}' is not a usable rule id: use letters, digits, '-' and '_'"
        )));
    }
    if rules.iter().any(|r| r.id == id) {
        return Err(Error::InvalidInput(format!(
            "a rule named '{id}' already exists"
        )));
    }
    perusal_diff::rules::validate_pattern(pattern).map_err(Error::InvalidInput)?;
    rules.push(GroupRule {
        id: id.into(),
        label: if label.trim().is_empty() {
            id.into()
        } else {
            label.into()
        },
        pattern: pattern.into(),
        enabled: true,
        builtin: false,
    });
    Ok(())
}

/// Removes a custom rule. Built-in rules can only be disabled.
pub fn remove_rule(rules: &mut Vec<GroupRule>, id: &str) -> Result<GroupRule> {
    let at = rules
        .iter()
        .position(|r| r.id == id)
        .ok_or_else(|| Error::NotFound(format!("there is no grouping rule '{id}'")))?;
    if rules[at].builtin {
        return Err(Error::InvalidInput(format!(
            "'{id}' is a built-in rule and cannot be removed; disable it with `rules disable {id}`"
        )));
    }
    Ok(rules.remove(at))
}

/// Turns a rule on or off; returns whether anything changed.
pub fn set_rule_enabled(rules: &mut [GroupRule], id: &str, on: bool) -> Result<bool> {
    let r = rules
        .iter_mut()
        .find(|r| r.id == id)
        .ok_or_else(|| Error::NotFound(format!("there is no grouping rule '{id}'")))?;
    let changed = r.enabled != on;
    r.enabled = on;
    Ok(changed)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleGroup {
    /// The shared part of the names (lower case, as the rule groups by it).
    pub stem: String,
    pub files: Vec<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleTest {
    /// Files the pattern matches at all.
    pub matched: usize,
    /// The batches this rule alone would form from two or more files.
    pub groups: Vec<RuleGroup>,
}

/// What `rule` alone would do to `files` (enabled or not), so a rule can be judged before it is saved.
pub fn test_rule(files: &[FileStat], rule: &GroupRule) -> Result<RuleTest> {
    perusal_diff::rules::validate_pattern(&rule.pattern).map_err(Error::InvalidInput)?;
    let re = Regex::new(&rule.pattern).map_err(|e| Error::InvalidInput(e.to_string()))?;
    let one = GroupRule {
        enabled: true,
        ..rule.clone()
    };
    let matched = files
        .iter()
        .filter(|f| re.captures(&f.path).and_then(|c| c.name("stem")).is_some())
        .count();
    let groups = perusal_diff::group_files(files, std::slice::from_ref(&one))
        .into_iter()
        .filter(|g| g.len() > 1)
        .map(|g| RuleGroup {
            stem: re
                .captures(&files[g[0]].path)
                .and_then(|c| c.name("stem").map(|m| m.as_str().to_lowercase()))
                .unwrap_or_default(),
            files: g,
        })
        .collect();
    Ok(RuleTest { matched, groups })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::local::{open_local, tests_support::*, Local, OpenOptions};
    use crate::select::{navigation_view, Env};
    use perusal_app::settings::Settings;
    use perusal_core::presets::Presets;

    fn setup() -> (tempfile::TempDir, Store, Local) {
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
        (repo, store, l)
    }

    fn view(store: &Store, l: &mut Local) {
        let (s, p) = (Settings::default(), Presets::default());
        let env = Env {
            store,
            id: l.id,
            repo: &l.repo,
            base: &l.base,
            rev: &l.rev,
            settings: &s,
            presets: &p,
            project: "p",
        };
        navigation_view(&mut l.vm, &env, None).unwrap();
    }

    fn current(l: &Local) -> Vec<&str> {
        l.vm.current_batch()
            .iter()
            .map(|&i| l.vm.files[i].path.as_str())
            .collect()
    }

    #[test]
    fn next_wraps_and_the_position_survives_a_new_process() {
        let (_r, store, mut l) = setup();
        view(&store, &mut l);
        assert_eq!(current(&l), ["a.txt"]);
        let m = next(&mut l.vm, &store, false, false, false).unwrap();
        assert_eq!((m.from, m.to, m.wrapped), (0, 1, false));
        assert_eq!(
            store.position(l.id).unwrap().unwrap().0.as_deref(),
            Some("b.txt")
        );
        // a "new process": a fresh view finds the batch by the saved file
        view(&store, &mut l);
        assert_eq!(current(&l), ["b.txt"]);
        for _ in 0..3 {
            next(&mut l.vm, &store, false, false, false).unwrap();
        }
        assert_eq!(current(&l), ["docs/notes.md"]);
        let m = next(&mut l.vm, &store, false, false, false).unwrap();
        assert_eq!((m.to, m.wrapped), (0, true));
        // next does not mark viewed by itself
        assert!(store.viewed(l.id).unwrap().is_empty());
    }

    #[test]
    fn mark_and_unviewed_skip_what_is_done() {
        let (_r, store, mut l) = setup();
        view(&store, &mut l);
        store.set_viewed(l.id, "b.txt", true).unwrap();
        l.vm.files[1].viewed = true;
        let m = next(&mut l.vm, &store, true, true, false).unwrap();
        assert_eq!(m.marked, ["a.txt"]);
        assert_eq!(
            (m.from, m.to),
            (0, 2),
            "b.txt is already viewed and is skipped"
        );
        assert_eq!(store.viewed(l.id).unwrap(), ["a.txt", "b.txt"]);
        // finish everything: nothing left to go to
        for i in 0..l.vm.files.len() {
            l.vm.set_viewed(&store, i, true);
        }
        view(&store, &mut l);
        let m = next(&mut l.vm, &store, false, true, false).unwrap();
        assert!(m.all_viewed && m.stayed);
    }

    #[test]
    fn dry_run_writes_nothing() {
        let (_r, store, mut l) = setup();
        view(&store, &mut l);
        let m = next(&mut l.vm, &store, true, false, true).unwrap();
        assert_eq!(m.marked, ["a.txt"]);
        assert!(store.viewed(l.id).unwrap().is_empty());
        assert_eq!(store.position(l.id).unwrap(), None);
        assert_eq!(
            l.vm.cursor, 1,
            "the cursor moves so the caller can print the new batch"
        );
    }

    #[test]
    fn back_does_not_wrap() {
        let (_r, store, mut l) = setup();
        view(&store, &mut l);
        let m = back(&mut l.vm, &store, false).unwrap();
        assert!(m.at_start && m.stayed);
        next(&mut l.vm, &store, false, false, false).unwrap();
        let m = back(&mut l.vm, &store, false).unwrap();
        assert_eq!((m.from, m.to, m.stayed), (1, 0, false));
        assert_eq!(
            store.position(l.id).unwrap().unwrap().0.as_deref(),
            Some("a.txt")
        );
        assert!(goto(&mut l.vm, 3).is_ok() && l.vm.cursor == 2);
        assert!(goto(&mut l.vm, 0).is_err() && goto(&mut l.vm, 6).is_err());
    }

    #[test]
    fn position_keeps_the_saved_commit_range() {
        let (_r, store, mut l) = setup();
        store.set_position(l.id, None, Some(("n", "o"))).unwrap();
        view(&store, &mut l);
        save_position(&store, &l.vm).unwrap();
        assert_eq!(
            store.position(l.id).unwrap().unwrap().1,
            Some(("n".into(), "o".into()))
        );
    }

    #[test]
    fn manual_groups_are_saved_by_path_and_dissolved() {
        let (_r, store, mut l) = setup();
        view(&store, &mut l);
        let g = group(&mut l.vm, &store, vec![2, 0], false).unwrap();
        assert_eq!((g.members.clone(), g.visible), (vec![0, 2], 2));
        assert_eq!(
            store.load_groups(l.id).unwrap(),
            vec![vec!["a.txt".to_string(), "c.txt".to_string()]]
        );
        assert_eq!(kind_of(&l.vm, &[0, 2]), BatchKind::Manual);
        assert_eq!(kind_of(&l.vm, &[1]), BatchKind::Single);
        assert!(group(&mut l.vm, &store, vec![1], false).is_err());
        let gone = ungroup(&mut l.vm, &store, &[2], false).unwrap();
        assert_eq!(gone, ["c.txt"]);
        assert!(store.load_groups(l.id).unwrap().is_empty());
        // dry runs change the view model but not the database
        group(&mut l.vm, &store, vec![0, 1], true).unwrap();
        assert!(store.load_groups(l.id).unwrap().is_empty());
        group(&mut l.vm, &store, vec![0, 1], false).unwrap();
        assert_eq!(ungroup_all(&mut l.vm, &store, false).unwrap(), 1);
        assert!(store.load_groups(l.id).unwrap().is_empty());
    }

    #[test]
    fn rules_can_be_added_removed_and_switched() {
        let mut rules = perusal_diff::rules::builtin_rules();
        add_rule(
            &mut rules,
            "go-tests",
            "Go with tests",
            r"^(?:.*/)?(?P<stem>[^/]+?)(?:_test)?\.go$",
        )
        .unwrap();
        assert_eq!(rules.last().unwrap().label, "Go with tests");
        assert!(!rules.last().unwrap().builtin && rules.last().unwrap().enabled);
        for (id, pat) in [
            ("go-tests", r"(?P<stem>x)"),
            ("bad id", r"(?P<stem>x)"),
            ("new", "no stem"),
            ("new2", "("),
        ] {
            assert_eq!(
                add_rule(&mut rules, id, "", pat).unwrap_err().kind(),
                crate::ErrorKind::InvalidInput,
                "{id}"
            );
        }
        assert_eq!(set_rule_enabled(&mut rules, "c-cpp", false), Ok(true));
        assert_eq!(set_rule_enabled(&mut rules, "c-cpp", false), Ok(false));
        assert_eq!(
            set_rule_enabled(&mut rules, "nope", true)
                .unwrap_err()
                .kind(),
            crate::ErrorKind::NotFound
        );
        assert_eq!(
            remove_rule(&mut rules, "c-cpp").unwrap_err().kind(),
            crate::ErrorKind::InvalidInput
        );
        assert_eq!(remove_rule(&mut rules, "go-tests").unwrap().id, "go-tests");
        assert_eq!(
            remove_rule(&mut rules, "go-tests").unwrap_err().kind(),
            crate::ErrorKind::NotFound
        );
    }

    #[test]
    fn a_rule_is_tested_against_the_files_of_the_review() {
        let files: Vec<FileStat> = ["a/foo.go", "b/foo_test.go", "c/bar.go", "README.md"]
            .iter()
            .map(|p| FileStat::new(p, perusal_diff::Status::Modified, 1, 1))
            .collect();
        let rule = GroupRule {
            id: "go".into(),
            label: "go".into(),
            pattern: r"^(?:.*/)?(?P<stem>[^/]+?)(?:_test)?\.go$".into(),
            enabled: false,
            builtin: false,
        };
        let t = test_rule(&files, &rule).unwrap();
        assert_eq!(t.matched, 3);
        assert_eq!(
            t.groups,
            vec![RuleGroup {
                stem: "foo".into(),
                files: vec![0, 1]
            }]
        );
        let bad = GroupRule {
            pattern: "x".into(),
            ..rule
        };
        assert!(test_rule(&files, &bad).is_err());
    }
}
