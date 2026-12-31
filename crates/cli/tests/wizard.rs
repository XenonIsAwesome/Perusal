//! `--wizard` driven by a scripted prompter: the command each session builds, `--print`, the history, cancel and no terminal.
use perusal_cli::app::{run, Io};
use perusal_cli::ctx::Tty;
use perusal_cli::output::SharedBuf;
use perusal_cli::wizard::prompt::{Asked, Item, Prompter, Stop, TextPrompt};
use perusal_cli::wizard::{self, Outcome, CANCELLED};
use std::collections::VecDeque;
use std::ffi::OsString;
use std::path::PathBuf;

/// One scripted answer. The first string of each is a part of the question it must be asked for.
enum Step {
    Select(&'static str, &'static str),
    Multi(&'static str, &'static [&'static str]),
    Text(&'static str, &'static str),
    Confirm(&'static str, bool),
    Cancel(&'static str),
}

#[derive(Default)]
struct Fake {
    steps: VecDeque<Step>,
    /// The items of every list shown, by question.
    shown: Vec<(String, Vec<String>)>,
    /// What the live validator said about each typed value.
    checks: Vec<Result<(), String>>,
}

impl Fake {
    fn new(steps: impl IntoIterator<Item = Step>) -> Fake {
        Fake {
            steps: steps.into_iter().collect(),
            ..Fake::default()
        }
    }
    fn next(&mut self, question: &str) -> Step {
        let s = self
            .steps
            .pop_front()
            .unwrap_or_else(|| panic!("unscripted question: {question}"));
        let want = match &s {
            Step::Select(q, _)
            | Step::Multi(q, _)
            | Step::Text(q, _)
            | Step::Confirm(q, _)
            | Step::Cancel(q) => q,
        };
        assert!(
            question.contains(want),
            "asked {question:?}, expected {want:?}"
        );
        s
    }
    fn record(&mut self, question: &str, items: &[Item]) {
        self.shown
            .push((question.into(), items.iter().map(Item::text).collect()));
    }
    fn index(items: &[Item], part: &str) -> usize {
        items
            .iter()
            .position(|i| i.label.contains(part))
            .unwrap_or_else(|| {
                panic!(
                    "no item {part:?} in {:?}",
                    items.iter().map(Item::text).collect::<Vec<_>>()
                )
            })
    }
}

impl Prompter for Fake {
    fn select(&mut self, q: &str, _: &str, items: &[Item], _: usize) -> Asked<usize> {
        self.record(q, items);
        match self.next(q) {
            Step::Select(_, part) => Ok(Fake::index(items, part)),
            Step::Cancel(_) => Err(Stop::Cancelled),
            _ => panic!("{q}: a list was shown"),
        }
    }
    fn multi_select(&mut self, q: &str, _: &str, items: &[Item]) -> Asked<Vec<usize>> {
        self.record(q, items);
        match self.next(q) {
            Step::Multi(_, parts) => Ok(parts.iter().map(|p| Fake::index(items, p)).collect()),
            Step::Cancel(_) => Err(Stop::Cancelled),
            _ => panic!("{q}: a checklist was shown"),
        }
    }
    fn text(&mut self, p: TextPrompt) -> Asked<String> {
        match self.next(p.question) {
            Step::Text(_, v) => {
                if !v.is_empty() {
                    self.checks.push((p.validate)(v));
                }
                Ok(v.to_string())
            }
            Step::Cancel(_) => Err(Stop::Cancelled),
            _ => panic!("{}: text was asked", p.question),
        }
    }
    fn confirm(&mut self, q: &str, _: &str, _: bool) -> Asked<bool> {
        match self.next(q) {
            Step::Confirm(_, v) => Ok(v),
            Step::Cancel(_) => Err(Stop::Cancelled),
            _ => panic!("{q}: a yes/no was asked"),
        }
    }
}

const TERMINAL: Tty = Tty {
    stdin: true,
    stdout: true,
    stderr: true,
};

struct Env {
    dir: tempfile::TempDir,
    repo: PathBuf,
}

/// A generated repository: `main` and a `feature` branch (checked out) changing 3 files.
fn env() -> Env {
    // the runs are in this process: without this they read and write the developer's real settings and presets
    static CONFIG: std::sync::OnceLock<tempfile::TempDir> = std::sync::OnceLock::new();
    CONFIG.get_or_init(|| {
        let d = tempfile::tempdir().unwrap();
        std::env::set_var("XDG_CONFIG_HOME", d.path());
        d
    });
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    perusal_cli::generate(&repo, 3, 30).unwrap();
    Env { dir, repo }
}

struct Ran {
    outcome: Outcome,
    out: String,
    err: String,
    fake: Fake,
}

impl Env {
    /// The globals that keep a run inside this environment, as the final command repeats them.
    fn globals(&self) -> Vec<String> {
        let d = self.dir.path();
        vec![
            "-C".into(),
            self.repo.display().to_string(),
            "--db".into(),
            d.join("db.sqlite").display().to_string(),
            "--home".into(),
            d.join("home").display().to_string(),
        ]
    }
    fn argv(&self, words: &[&str]) -> Vec<OsString> {
        std::iter::once("perusal-cli".to_string())
            .chain(self.globals())
            .chain(words.iter().map(|w| w.to_string()))
            .map(OsString::from)
            .collect()
    }
    fn wizard(&self, words: &[&str], steps: impl IntoIterator<Item = Step>, tty: Tty) -> Ran {
        let mut fake = Fake::new(steps);
        let (mut out, mut err) = (SharedBuf::default(), SharedBuf::default());
        let outcome = wizard::run(&self.argv(words), &mut out, &mut err, tty, &mut fake);
        assert!(
            fake.steps.is_empty(),
            "answers left over; output:\n{}",
            err.text()
        );
        Ran {
            outcome,
            out: out.text(),
            err: err.text(),
            fake,
        }
    }
    /// The words of a command the wizard decided to run, without the program name and the environment's globals.
    fn words(&self, o: &Outcome) -> Vec<String> {
        let Outcome::Run(argv) = o else {
            panic!("{o:?}");
        };
        let mut words: Vec<String> = argv[1..]
            .iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        for flag in ["--repo", "--db", "--home"] {
            let at = words
                .iter()
                .position(|w| w == flag)
                .expect("the globals are kept");
            words.drain(at..at + 2);
        }
        words
    }
    fn execute(&self, o: Outcome) -> (i32, String) {
        let Outcome::Run(argv) = o else {
            panic!("{o:?}");
        };
        let (out, err) = (SharedBuf::default(), SharedBuf::default());
        let io = Io {
            out: Box::new(out.clone()),
            err: Box::new(err.clone()),
            tty: Tty::default(),
        };
        let code = run(argv, io);
        (code, out.text() + &err.text())
    }
}

#[test]
fn files_asks_common_options_then_one_checklist() {
    let e = env();
    let r = e.wizard(
        &["files", "--wizard"],
        [
            Step::Multi("PATH", &["src/m1/f1.txt"]),
            Step::Text("--filter", "additions > 1"),
            Step::Text("--sort", "name desc"),
            Step::Text("--preset", ""),
            Step::Confirm("Add --saved?", false),
            Step::Multi("Add more options?", &["--unviewed", "--tree"]),
            Step::Confirm("Run this command?", true),
        ],
        TERMINAL,
    );
    assert_eq!(
        e.words(&r.outcome),
        [
            "files",
            "src/m1/f1.txt",
            "--filter",
            "additions > 1",
            "--sort",
            "name desc",
            "--unviewed",
            "--tree"
        ]
    );
    assert!(r.err.contains("Current command\n  $ perusal-cli files"));
    assert!(r.err.contains("FILES · COMMON OPTIONS"));
    assert!(r
        .err
        .contains("Command ready\n  $ perusal-cli files src/m1/f1.txt --filter 'additions > 1'"));
    assert!(r.out.is_empty(), "stdout stays clean: {}", r.out);
    let (code, text) = e.execute(r.outcome);
    assert_eq!(code, 0, "{text}");
    assert!(text.contains("f1.txt"), "{text}");
}

#[test]
fn the_picker_builds_a_command_and_offers_it_again() {
    let e = env();
    let r = e.wizard(
        &["--wizard"],
        [
            Step::Select("Command", "comment add"),
            Step::Text("BODY", "Looks wrong: it's off by one."),
            Step::Select("--path", "src/m1/f1.txt"),
            Step::Text("--line", "2"),
            Step::Confirm("Add --old?", false),
            Step::Multi("Add more options?", &["--ai"]),
            Step::Confirm("Run this command?", true),
        ],
        TERMINAL,
    );
    assert_eq!(
        e.words(&r.outcome),
        [
            "comment",
            "add",
            "Looks wrong: it's off by one.",
            "--path",
            "src/m1/f1.txt",
            "--line",
            "2",
            "--ai"
        ]
    );
    let (code, text) = e.execute(r.outcome);
    assert_eq!(code, 0, "{text}");

    // next time the picker starts with it, and taking it goes straight to the ready step
    let r = e.wizard(
        &["--wizard"],
        [
            Step::Select("Command", "↻ perusal-cli comment add"),
            Step::Confirm("Run this command?", false),
        ],
        TERMINAL,
    );
    assert_eq!(r.outcome, Outcome::Exit(0));
    assert!(r.err.contains("Not run."));
}

#[test]
fn a_group_asks_for_its_subcommand_and_required_values_first() {
    let e = env();
    let r = e.wizard(
        &["review", "--wizard"],
        [
            Step::Select("review subcommand", "rename"),
            // required: an empty answer is asked again, and there is no list to take a title from
            Step::Text("TITLE", ""),
            Step::Text("TITLE", "Night shift"),
            Step::Confirm("Run this command?", true),
        ],
        TERMINAL,
    );
    assert_eq!(e.words(&r.outcome), ["review", "rename", "Night shift"]);
    assert!(r.err.contains("REVIEW RENAME · REQUIRED"));
    assert!(r.err.contains("this one is required"));
}

#[test]
fn a_bad_filter_is_reported_by_the_live_check_and_asked_again() {
    let e = env();
    let r = e.wizard(
        &["files", "summary", "--wizard"],
        [
            Step::Select("--by", "ext"),
            Step::Text("--depth", "x"),
            Step::Text("--depth", "3"),
            Step::Text("--top", ""),
            Step::Text("--filter", "bogus >"),
            Step::Text("--filter", "additions > 0"),
            Step::Confirm("Run this command?", true),
        ],
        TERMINAL,
    );
    assert_eq!(
        e.words(&r.outcome),
        [
            "files",
            "summary",
            "--by",
            "ext",
            "--depth",
            "3",
            "--filter",
            "additions > 0"
        ]
    );
    assert!(r.fake.checks[0].is_err());
    assert!(r.fake.checks[2].as_ref().unwrap_err().contains("bogus"));
    assert!(r.err.contains("bogus"));
}

#[test]
fn a_missing_conditional_argument_is_asked_for() {
    let e = env();
    // `--line` needs `--path`; clap says so only when the command is put together
    let r = e.wizard(
        &["comment", "add", "note", "--line", "2", "--wizard"],
        [
            Step::Select("--path", "(skip)"),
            Step::Confirm("Add --old?", false),
            Step::Multi("Add more options?", &[]),
            Step::Select("--path", "src/m0/f0.txt"),
            Step::Confirm("Run this command?", true),
        ],
        TERMINAL,
    );
    // `--path` was skipped first, then asked again because the line needs it
    assert!(e.words(&r.outcome).contains(&"--path".to_string()));
}

#[test]
fn request_changes_is_greyed_out_on_gitlab() {
    let e = env();
    let mr = "https://gitlab.example/g/p/-/merge_requests/4";
    let r = e.wizard(
        &["submit", "-r", mr, "--offline", "--wizard"],
        [
            Step::Select("--verdict", "request-changes"),
            Step::Select("--verdict", "comment"),
            Step::Text("--summary", "Two fixes."),
            Step::Confirm("Add --keep-drafts?", false),
            Step::Multi("Add more options?", &[]),
            Step::Confirm("Run this command?", false),
        ],
        TERMINAL,
    );
    let verdicts = &r.fake.shown[0].1;
    assert!(
        verdicts
            .iter()
            .any(|v| v.contains("request-changes") && v.contains("unavailable")),
        "{verdicts:?}"
    );
    assert!(r.err.contains("not possible: GitLab"));
    assert!(
        r.err.contains("gitlab.example/g/p !4, offline"),
        "{}",
        r.err
    );
}

#[test]
fn print_stops_at_the_command_and_dry_run_is_kept() {
    let e = env();
    let r = e.wizard(
        &["files", "--wizard", "--print", "--dry-run"],
        [
            Step::Multi("PATH", &[]),
            Step::Text("--filter", "additions > 1"),
            Step::Text("--sort", ""),
            Step::Text("--preset", ""),
            Step::Confirm("Add --saved?", false),
            Step::Multi("Add more options?", &[]),
        ],
        // the command is captured: stdout need not be a terminal
        Tty {
            stdout: false,
            ..TERMINAL
        },
    );
    assert_eq!(r.outcome, Outcome::Exit(0));
    assert_eq!(r.out.lines().count(), 1);
    assert!(
        r.out
            .starts_with("perusal-cli files --filter 'additions > 1' "),
        "{}",
        r.out
    );
    assert!(
        r.out.contains("--dry-run") && !r.out.contains("--wizard") && !r.out.contains("--print")
    );
}

#[test]
fn ctrl_c_cancels_with_130_and_nothing_runs() {
    let e = env();
    let r = e.wizard(
        &["comment", "add", "--wizard"],
        [Step::Cancel("BODY")],
        TERMINAL,
    );
    assert_eq!(r.outcome, Outcome::Exit(CANCELLED));
    assert_eq!(CANCELLED, 130);
    assert!(r.err.ends_with("Wizard cancelled.\n"), "{}", r.err);
    assert!(!e.dir.path().join("home/wizard_history.json").exists());
}

#[test]
fn without_a_terminal_it_exits_2_needs_terminal() {
    let e = env();
    for tty in [
        Tty::default(),
        Tty {
            stdin: false,
            ..TERMINAL
        },
        Tty {
            stdout: false,
            ..TERMINAL
        },
    ] {
        let r = e.wizard(&["files", "--wizard", "--json"], [], tty);
        assert_eq!(r.outcome, Outcome::Exit(2));
        let d: serde_json::Value = serde_json::from_str(&r.out).unwrap();
        assert_eq!(d["error"]["code"], "needs_terminal");
        assert!(d["error"]["hint"]
            .as_str()
            .unwrap()
            .contains("commands --json"));
    }
}
