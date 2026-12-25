//! `gui`, `cache`, `db`, `completions` and `walk`: the hand-off to the desktop app (against a test socket), pruning on temporary
//! folders, the completion scripts, and the walk driven by a scripted prompter.
mod common;

use common::{cli, gen_repo, git};
use perusal_app::deeplink::{self, Message};
use perusal_cli::cmds::walk::{drive, WalkOptions};
use perusal_cli::ctx::{Ctx, Tty};
use perusal_cli::globals::Globals;
use perusal_cli::output::{buffered, Options};
use perusal_cli::wizard::prompt::{Asked, Item, Prompter, Stop, TextPrompt};
use perusal_core::store::Store;
use serde_json::Value;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use tempfile::TempDir;

struct World {
    home: TempDir,
    repo: PathBuf,
}

impl World {
    fn new(files: usize) -> World {
        let home = tempfile::tempdir().unwrap();
        let repo = gen_repo(home.path(), files);
        World { home, repo }
    }
    fn data(&self) -> PathBuf {
        self.home.path().join("data")
    }
    fn db(&self) -> PathBuf {
        self.data().join("perusal.sqlite")
    }
    fn cmd(&self, args: &[&str]) -> assert_cmd::Command {
        let mut c = cli(self.home.path());
        c.env("PERUSAL_HOME", self.data())
            .env("PERUSAL_NO_KEYRING", "1")
            .args(args);
        c
    }
    fn ok(&self, args: &[&str]) -> Value {
        let mut a = args.to_vec();
        a.push("--json");
        let o = self.cmd(&a).assert().success().get_output().clone();
        serde_json::from_slice::<Value>(&o.stdout).unwrap()["data"].clone()
    }
    fn fails(&self, args: &[&str], code: i32) -> Value {
        let mut a = args.to_vec();
        a.push("--json");
        let o = self.cmd(&a).assert().code(code).get_output().clone();
        serde_json::from_slice::<Value>(&o.stdout).unwrap()["error"].clone()
    }
    /// Stands in for a running desktop app.
    fn app(&self) -> std::os::unix::net::UnixListener {
        std::fs::create_dir_all(self.data()).unwrap();
        deeplink::listen(&deeplink::socket_path(&self.data())).unwrap()
    }
    fn open_review(&self) -> i64 {
        let repo = self.repo.display().to_string();
        self.ok(&["review", "open", &format!("{repo}:feature")])["id"]
            .as_i64()
            .unwrap()
    }
}

/// Reads messages until one that says something (liveness probes are empty).
fn next_message(l: &std::os::unix::net::UnixListener) -> Message {
    loop {
        match Message::parse(&deeplink::accept_one(l).unwrap()).unwrap() {
            Message::Nothing => {}
            m => return m,
        }
    }
}

#[test]
fn gui_refresh_reaches_a_running_app_and_is_harmless_without_one() {
    let w = World::new(2);
    let d = w.ok(&["gui", "refresh"]);
    assert_eq!((&d["running"], &d["sent"]), (&false.into(), &false.into()));
    let l = w.app();
    let d = w.ok(&["gui", "refresh"]);
    assert_eq!(d["sent"], true);
    assert_eq!(next_message(&l), Message::Refresh);
}

#[test]
fn gui_open_hands_the_review_to_the_running_app() {
    let w = World::new(2);
    w.open_review();
    let l = w.app();
    assert_eq!(w.ok(&["gui", "open"])["action"], "sent");
    let Message::OpenLocal { repo, branch, .. } = next_message(&l) else {
        panic!("not a local open")
    };
    assert_eq!(
        (PathBuf::from(repo), branch.as_str()),
        (w.repo.canonicalize().unwrap(), "feature")
    );
    assert_eq!(
        w.ok(&["gui", "open", "github.com/o/r#3", "--dry-run"])["action"],
        "would_send"
    );
    w.ok(&["gui", "open", "github.com/o/r#3"]);
    assert_eq!(
        next_message(&l),
        Message::Open("https://github.com/o/r/pull/3".into())
    );
}

#[cfg(unix)]
fn fake_app(dir: &Path) -> (PathBuf, PathBuf) {
    use std::os::unix::fs::PermissionsExt;
    let (program, log) = (dir.join("fake-perusal"), dir.join("args"));
    std::fs::write(
        &program,
        format!(
            "#!/bin/sh\nprintf '%s\\n' \"$@\" > '{}.tmp' && mv '{0}.tmp' '{0}'\n",
            log.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    (program, log)
}

#[cfg(unix)]
#[test]
fn gui_open_starts_the_app_when_none_runs() {
    let w = World::new(2);
    let (program, log) = fake_app(w.home.path());
    let o = w
        .cmd(&["gui", "open", "github.com/o/r#3", "--json"])
        .env("PERUSAL_GUI", &program)
        .assert()
        .success()
        .get_output()
        .clone();
    let d: Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(d["data"]["action"], "started");
    for _ in 0..200 {
        if log.exists() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    assert_eq!(
        std::fs::read_to_string(log).unwrap(),
        "https://github.com/o/r/pull/3\n"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn gui_register_writes_a_desktop_entry_for_the_app_not_the_cli() {
    let w = World::new(1);
    let (program, _) = fake_app(w.home.path());
    let o = w
        .cmd(&["gui", "register", "--json"])
        .env("PERUSAL_GUI", &program)
        .assert()
        .success()
        .get_output()
        .clone();
    let d: Value = serde_json::from_slice(&o.stdout).unwrap();
    let entry = std::fs::read_to_string(d["data"]["entry"].as_str().unwrap()).unwrap();
    assert!(
        entry.contains("fake-perusal %u") && entry.contains("x-scheme-handler/perusal"),
        "{entry}"
    );
}

#[test]
fn cache_prune_keeps_what_a_review_uses_and_dry_run_deletes_nothing() {
    let w = World::new(2);
    let id = w.open_review();
    // the CLI's agents name a local review's snapshot after the branch tip
    let tip = std::process::Command::new("git")
        .args(["rev-parse", "feature"])
        .current_dir(&w.repo)
        .output()
        .unwrap();
    let head = String::from_utf8(tip.stdout).unwrap();
    let used = w
        .data()
        .join("snapshots")
        .join(format!("{id}-{}-v2", &head[..12]));
    let stale = w
        .data()
        .join("snapshots")
        .join(format!("{id}-000000000000"));
    let clone = w.data().join("cache/github.com__gone__repo");
    for d in [&used, &stale, &clone] {
        std::fs::create_dir_all(d).unwrap();
        std::fs::write(d.join("f"), "x").unwrap();
    }
    assert_eq!(w.ok(&["cache", "list"]).as_array().unwrap().len(), 3);
    let gone = w.ok(&["cache", "prune", "--dry-run"]);
    assert_eq!(gone.as_array().unwrap().len(), 2);
    assert!(stale.exists() && clone.exists());
    assert_eq!(
        w.ok(&["cache", "prune", "--older-than", "1d", "--dry-run"]),
        serde_json::json!([])
    );
    assert_eq!(
        w.fails(&["cache", "prune"], 7)["code"],
        "needs_confirmation"
    );
    assert!(stale.exists());
    w.ok(&["cache", "prune", "--yes"]);
    assert!(used.exists() && !stale.exists() && !clone.exists());
}

#[test]
fn cache_prune_without_a_database_refuses_rather_than_delete_everything() {
    let w = World::new(1);
    std::fs::create_dir_all(w.data().join("cache/x")).unwrap();
    w.fails(&["cache", "prune", "--yes"], 3);
    assert!(w.data().join("cache/x").exists());
}

#[test]
fn db_path_stats_and_vacuum() {
    let w = World::new(2);
    assert_eq!(w.ok(&["db", "path"])["path"], w.db().display().to_string());
    w.fails(&["db", "stats"], 3);
    assert!(!w.db().exists(), "looking must not create the database");
    w.open_review();
    assert_eq!(w.ok(&["db", "stats"])["tables"]["reviews"], 1);
    assert_eq!(w.fails(&["db", "vacuum"], 7)["code"], "needs_confirmation");
    assert_eq!(w.ok(&["db", "vacuum", "--yes"])["dry_run"], false);
    let _app = w.app();
    let e = w.fails(&["db", "vacuum", "--yes"], 2);
    assert!(e["message"].as_str().unwrap().contains("in use"), "{e}");
}

#[test]
fn completions_are_generated_for_every_shell_and_offer_saved_reviews() {
    let w = World::new(2);
    for shell in ["bash", "zsh", "fish", "powershell", "elvish"] {
        let o = w
            .cmd(&["completions", shell])
            .assert()
            .success()
            .get_output()
            .clone();
        let script = String::from_utf8(o.stdout).unwrap();
        assert!(
            script.contains("PERUSAL_COMPLETE") && script.contains("perusal-cli"),
            "{shell}: {script}"
        );
    }
    let id = w.open_review();
    let o = w
        .cmd(&["--", "perusal-cli", "gui", "open", ""])
        .env("PERUSAL_COMPLETE", "fish")
        .assert()
        .success()
        .get_output()
        .clone();
    let out = String::from_utf8(o.stdout).unwrap();
    assert!(out.contains(&format!("#{id}")), "{out}");
    let o = w
        .cmd(&["--", "perusal-cli", "comment", "add", "--path", ""])
        .env("PERUSAL_COMPLETE", "fish")
        .current_dir(&w.repo)
        .assert()
        .success()
        .get_output()
        .clone();
    assert!(String::from_utf8(o.stdout)
        .unwrap()
        .contains("src/m0/f0.txt"));
}

/// What the fish script would get for `words` (the last is the one being completed), without `PERUSAL_HOME`.
fn complete(w: &World, words: &[&str]) -> String {
    let o = cli(w.home.path())
        .env("PERUSAL_COMPLETE", "fish")
        .args(["--", "perusal-cli"])
        .args(words)
        .assert()
        .success()
        .get_output()
        .clone();
    String::from_utf8(o.stdout).unwrap()
}

#[test]
fn completion_reads_the_database_named_by_home_and_db_on_the_line() {
    let w = World::new(2);
    let want = format!("#{}", w.open_review());
    let data = w.data().display().to_string();
    let db = w.db().display().to_string();
    let home_eq = format!("--home={data}");
    let db_eq = format!("--db={db}");
    let lines: [&[&str]; 7] = [
        &["--home", &data, "gui", "open", ""],
        &[&home_eq, "gui", "open", ""],
        &["gui", "--db", &db, "open", ""],
        &[&db_eq, "gui", "open", ""],
        // bash splits `--home=DIR` at the `=`
        &["--home", "=", &data, "gui", "open", ""],
        // bash and zsh pass the words as typed: quotes and `~` are not expanded yet
        &["--home", "~/data", "gui", "open", ""],
        &["--db", "'~/data/perusal.sqlite'", "gui", "open", ""],
    ];
    for words in lines {
        let out = complete(&w, words);
        assert!(out.contains(&want), "{words:?}: {out}");
    }
}

#[test]
fn completion_creates_no_folder() {
    let w = World::new(2);
    let typo = w.home.path().join("typo");
    complete(
        &w,
        &["--home", &typo.display().to_string(), "gui", "open", ""],
    );
    complete(&w, &["gui", "open", ""]);
    assert!(!typo.exists());
    assert!(!w.home.path().join(".local").exists());
}

#[test]
fn path_completion_looks_in_the_repository_named_by_dash_c() {
    let w = World::new(2);
    let repo = w.repo.display().to_string();
    let attached = format!("-C{repo}");
    let long_eq = format!("--repo={repo}");
    let lines: [&[&str]; 4] = [
        &["-C", &repo, "comment", "add", "--path", ""],
        &[&attached, "comment", "add", "--path", ""],
        &[&long_eq, "comment", "add", "--path", ""],
        &["comment", "add", "-qC", "repo", "--path", ""],
    ];
    for words in lines {
        let out = complete(&w, words);
        assert!(out.contains("src/m0/f0.txt"), "{words:?}: {out}");
    }
}

#[test]
fn walk_without_a_terminal_exits_2() {
    let w = World::new(2);
    assert_eq!(w.fails(&["walk"], 2)["code"], "needs_terminal");
}

/// Answers from a script, one per question.
struct Script(VecDeque<&'static str>);

impl Prompter for Script {
    fn select(&mut self, _: &str, _: &str, items: &[Item], _: usize) -> Asked<usize> {
        let want = self.0.pop_front().ok_or(Stop::Cancelled)?;
        Ok(items
            .iter()
            .position(|i| i.label.contains(want))
            .expect("no such choice"))
    }
    fn multi_select(&mut self, _: &str, _: &str, _: &[Item]) -> Asked<Vec<usize>> {
        unreachable!("walk has no checklist")
    }
    fn text(&mut self, p: TextPrompt) -> Asked<String> {
        let a = self.0.pop_front().ok_or(Stop::Cancelled)?;
        (p.validate)(a).map_err(Stop::Failed)?;
        Ok(a.into())
    }
    fn confirm(&mut self, _: &str, _: &str, _: bool) -> Asked<bool> {
        Ok(self.0.pop_front().ok_or(Stop::Cancelled)? == "y")
    }
}

fn walk(w: &World, script: &[&'static str], o: WalkOptions) -> String {
    let m = perusal_cli::app::root()
        .try_get_matches_from([
            "perusal-cli",
            "--home",
            w.data().to_str().unwrap(),
            "--db",
            w.db().to_str().unwrap(),
            "-C",
            w.repo.to_str().unwrap(),
            "-r",
            ":feature",
            "walk",
        ])
        .unwrap();
    let (out, so, _) = buffered(Options::default(), "walk");
    let mut ctx = Ctx::new(Globals::from_matches(&m), out, Tty::default());
    let mut fake = Script(script.iter().copied().collect());
    drive(&mut ctx, &mut fake, &o).unwrap();
    assert!(fake.0.is_empty(), "unused answers: {:?}", fake.0);
    so.text()
}

#[test]
fn walk_moves_marks_and_comments_with_the_state_batch_next_uses() {
    let w = World::new(3);
    git(&w.repo, &["checkout", "-q", "feature"]);
    // view batch 1, move on, comment on a line of batch 2, quit
    let out = walk(
        &w,
        &["v", "n", "c", "src/m1/f1.txt", "2", "n", "fix this", "q"],
        WalkOptions::default(),
    );
    assert!(
        out.contains("batch 1 / 3") && out.contains("batch 2 / 3"),
        "{out}"
    );
    assert!(out.contains("1 of 3 files viewed"), "{out}");
    let store = Store::open(&w.db().display().to_string()).unwrap();
    let id = store.recent_rows().unwrap()[0].id;
    assert_eq!(store.viewed(id).unwrap(), ["src/m0/f0.txt"]);
    let d = &store.drafts(id).unwrap()[0];
    assert_eq!(
        (d.file.as_deref(), d.start_line, d.body.as_str(), d.old_side),
        (Some("src/m1/f1.txt"), Some(2), "fix this", false)
    );
    drop(store);
    // `batch next` continues from the walk's position
    let repo = w.repo.display().to_string();
    let next = w.ok(&["-r", &format!("{repo}:feature"), "batch", "next"]);
    assert_eq!(next["batch"], 3);
    // --unviewed skips the viewed first batch; a closed prompt ends the walk
    let out = walk(
        &w,
        &["n"],
        WalkOptions {
            unviewed: true,
            ..Default::default()
        },
    );
    assert!(!out.contains("batch 1 / 3"), "{out}");
}

#[test]
fn walk_dry_run_saves_nothing() {
    let w = World::new(2);
    git(&w.repo, &["checkout", "-q", "feature"]);
    w.open_review();
    let m = perusal_cli::app::root()
        .try_get_matches_from([
            "perusal-cli",
            "--home",
            w.data().to_str().unwrap(),
            "--db",
            w.db().to_str().unwrap(),
            "-C",
            w.repo.to_str().unwrap(),
            "--dry-run",
            "walk",
        ])
        .unwrap();
    let (out, ..) = buffered(Options::default(), "walk");
    let mut ctx = Ctx::new(Globals::from_matches(&m), out, Tty::default());
    let mut fake = Script(["v", "c", "general", "hi", "n", "q"].into_iter().collect());
    drive(&mut ctx, &mut fake, &WalkOptions::default()).unwrap();
    let store = Store::open(&w.db().display().to_string()).unwrap();
    let id = store.recent_rows().unwrap()[0].id;
    assert!(store.viewed(id).unwrap().is_empty() && store.drafts(id).unwrap().is_empty());
    assert!(store.position(id).unwrap().is_none());
}

#[test]
fn walk_in_a_commit_scope_anchors_comments_to_the_review_head() {
    let home = tempfile::tempdir().unwrap();
    let repo = home.path().join("repo");
    std::fs::create_dir(&repo).unwrap();
    let text = |v: &[&str]| v.iter().map(|l| format!("{l}\n")).collect::<String>();
    let commit = |lines: &[&str], msg: &str| {
        std::fs::write(repo.join("f.txt"), text(lines)).unwrap();
        git(&repo, &["add", "-A"]);
        git(&repo, &["commit", "-qm", msg]);
    };
    git(&repo, &["init", "-q", "-b", "main"]);
    commit(&["a", "b", "c"], "base");
    git(&repo, &["checkout", "-qb", "feature"]);
    commit(&["a", "B", "c"], "one");
    commit(&["x", "y", "a", "B", "C"], "two");
    let w = World { home, repo };
    let id = w.open_review();
    let target = format!("{}:feature", w.repo.display());
    w.ok(&["-r", &target, "commits", "scope", "feature~1"]);
    // line 2 of the first commit is line 4 at the head; line 3 (`c`) was changed later
    let out = walk(
        &w,
        &["c", "f.txt", "2", "n", "moved", "c", "f.txt", "3", "n", "q"],
        WalkOptions::default(),
    );
    assert!(out.contains("not saved"), "{out}");
    let drafts = Store::open(&w.db().display().to_string())
        .unwrap()
        .drafts(id)
        .unwrap();
    assert_eq!(drafts.len(), 1);
    assert_eq!(drafts[0].start_line, Some(4));
}
