//! The QA catalogue (`qa/catalogue.md`) is read by tools, so its format is checked: every workflow has steps, expected
//! results, a type and corpus requests that exist, and every command in it parses. Every feature is tested on perusal-corpus,
//! so a workflow must name the requests it uses (see `docs/cli-workflow.md`).
use perusal_cli::app::root;
use perusal_cli::docs;
use std::collections::BTreeSet;

const CATALOGUE: &str = include_str!("../../../qa/catalogue.md");
const CORPUS: &str = include_str!("../../../qa/corpus-FEATURES.md");
const MIGRATED: &str = include_str!("../../../qa/migrated.md");

/// The tickets the catalogue must account for: the CLI features (13 to 32) and the fix tickets after them. PER-54 was never
/// a ticket of this work.
fn tickets() -> impl Iterator<Item = u32> {
    (13..=53).chain(55..=73)
}

struct Workflow<'a> {
    heading: &'a str,
    body: &'a str,
}

fn workflows() -> Vec<Workflow<'static>> {
    CATALOGUE
        .split("\n## WF-")
        .skip(1)
        .map(|block| {
            let (heading, body) = block.split_once('\n').unwrap_or((block, ""));
            Workflow { heading, body }
        })
        .collect()
}

fn field<'a>(w: &Workflow<'a>, name: &str) -> &'a str {
    let prefix = format!("- {name}: ");
    w.body
        .lines()
        .find_map(|l| l.strip_prefix(&prefix))
        .unwrap_or_else(|| panic!("WF-{}: no `{prefix}` line", w.heading))
        .trim()
}

/// `#1, #2` or `PER-1, PER-2` as numbers.
fn numbers(list: &str, prefix: &str) -> Vec<u32> {
    list.split(',')
        .map(|x| {
            x.trim()
                .strip_prefix(prefix)
                .and_then(|n| n.parse().ok())
                .unwrap_or_else(|| panic!("'{x}' in '{list}' is not {prefix}N"))
        })
        .collect()
}

/// The requests listed in the "Requests" table of the corpus's FEATURES.md: `| [#7](...) slug | ...`.
fn corpus_requests(features: &str) -> BTreeSet<u32> {
    features
        .split_once("\n## Requests\n")
        .map(|(_, rest)| rest.split("\n## ").next().unwrap_or(rest))
        .unwrap_or_default()
        .lines()
        .filter_map(|l| l.strip_prefix("| [#")?.split_once(']')?.0.parse().ok())
        .collect()
}

/// The numbers written directly after `marker`.
fn after(text: &str, marker: &str) -> impl Iterator<Item = u32> {
    text.split(marker)
        .skip(1)
        .filter_map(|s| s.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok())
        .collect::<Vec<_>>()
        .into_iter()
}

/// What is wrong with a workflow's corpus requests, given those the corpus has. The `Corpus` line sits above the steps; it
/// names at least one request, each one exists, and it lists every request the workflow goes on to use. A bare `#N` that
/// the corpus has not (`#999`, to provoke "not found") is not a request.
fn corpus_problems(body: &str, known: &BTreeSet<u32>) -> Vec<String> {
    let (head, rest) = body.split_once("\n### Steps\n").unwrap_or((body, ""));
    let line = head
        .lines()
        .find_map(|l| l.strip_prefix("- Corpus:"))
        .unwrap_or_default()
        .trim();
    if line.is_empty() {
        return vec!["names no corpus request (`- Corpus: #N` above the steps)".into()];
    }
    let mut problems = Vec::new();
    let mut listed = BTreeSet::new();
    for item in line.split(',').map(str::trim) {
        match item.strip_prefix('#').and_then(|n| n.parse().ok()) {
            Some(n) => {
                listed.insert(n);
                if !known.contains(&n) {
                    problems.push(format!("corpus request #{n} is not in corpus-FEATURES.md"));
                }
            }
            None => problems.push(format!("'{item}' on the Corpus line is not #N")),
        }
    }
    let by_url: BTreeSet<u32> = ["$C/pull/", "perusal-corpus/pull/", "perusal-corpus#"]
        .iter()
        .flat_map(|m| after(rest, m))
        .collect();
    let bare = after(rest, "#").filter(|n| known.contains(n));
    let used: BTreeSet<u32> = by_url.into_iter().chain(bare).collect();
    for n in used.difference(&listed) {
        problems.push(format!("uses #{n}, which its Corpus line does not list"));
    }
    problems
}

/// The header of the vendored copy names the git blob it was copied from, so a hand edit shows without the network.
fn edited_by_hand(copy: &str) -> bool {
    let Some((header, body)) = copy.split_once('\n') else {
        return true;
    };
    let blob = sha1_smol::Sha1::from(format!("blob {}\0{body}", body.len()))
        .digest()
        .to_string();
    !header.contains(&format!(", blob {blob}."))
}

#[test]
fn every_workflow_has_the_parts_a_tool_reads() {
    let all = workflows();
    assert!(
        (10..=40).contains(&all.len()),
        "{} workflows: keep the catalogue manageable",
        all.len()
    );
    for (i, w) in all.iter().enumerate() {
        let id = format!("{:02}: ", i + 1);
        assert!(
            w.heading.starts_with(&id) && w.heading.len() > id.len(),
            "'WF-{}' should be WF-{id}<title> (ids run without gaps)",
            w.heading
        );
        let kind = field(w, "Type");
        assert!(
            ["terminal", "gui", "hybrid"].contains(&kind),
            "WF-{}: type '{kind}'",
            w.heading
        );
        let (_, rest) = w
            .body
            .split_once("\n### Steps\n")
            .unwrap_or_else(|| panic!("WF-{}: no steps", w.heading));
        let (steps, expected) = rest
            .split_once("\n### Expected\n")
            .unwrap_or_else(|| panic!("WF-{}: no expected results", w.heading));
        assert!(
            steps.lines().any(|l| l.starts_with("1. ")),
            "WF-{}: steps are a numbered list",
            w.heading
        );
        assert!(
            expected.lines().any(|l| l.starts_with("- ")),
            "WF-{}: expected results are a list",
            w.heading
        );
    }
}

#[test]
fn every_workflow_names_the_corpus_requests_it_uses() {
    let known = corpus_requests(CORPUS);
    assert!(known.len() >= 26, "cannot read the corpus table: {known:?}");
    let bad: Vec<String> = workflows()
        .iter()
        .flat_map(|w| {
            corpus_problems(w.body, &known)
                .into_iter()
                .map(|p| format!("WF-{}: {p}", w.heading))
        })
        .collect();
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

#[test]
fn the_corpus_check_rejects_missing_and_unknown_requests() {
    let features = "intro\n## Requests\n\n| [#1](u) a | x |\n| [#2](u) b | x |\n\n## Other\n| [#3](u) c | x |\n";
    let known = corpus_requests(features);
    assert_eq!(known, BTreeSet::from([1, 2]));
    let found = |head: &str, steps: &str| {
        corpus_problems(&format!("{head}\n### Steps\n{steps}"), &known).join("; ")
    };
    assert_eq!(
        found("- Corpus: #1, #2", "1. Open $C/pull/2, then `#999`."),
        ""
    );
    for head in ["- Type: gui", "- Corpus:", "- Corpus:  "] {
        assert!(
            found(head, "").contains("names no corpus request"),
            "{head}"
        );
    }
    // a `Corpus` line among the steps does not count
    assert!(found("", "- Corpus: #1").contains("names no corpus request"));
    assert!(found("- Corpus: none", "").contains("'none'"));
    assert!(found("- Corpus: #1, #3", "").contains("#3 is not in"));
    for steps in ["1. Open #2.", "$C/pull/2", "perusal-corpus#2"] {
        assert!(found("- Corpus: #1", steps).contains("uses #2"), "{steps}");
    }
    assert!(found("- Corpus: #1", "$C/pull/99").contains("uses #99"));
}

#[test]
fn the_vendored_corpus_copy_is_not_edited_by_hand() {
    assert!(
        !edited_by_hand(CORPUS),
        "qa/corpus-FEATURES.md does not match its header: change FEATURES.md in perusal-corpus, then run scripts/refresh-corpus.sh"
    );
    assert!(edited_by_hand(&format!("{CORPUS}| [#99](u) x | y |\n")));
}

#[test]
fn the_refresh_script_copies_and_flags_a_stale_copy() {
    let dir = tempfile::tempdir().unwrap();
    let corpus = dir.path().join("corpus");
    std::fs::create_dir(&corpus).unwrap();
    let git = |args: &[&str]| {
        let ok = std::process::Command::new("git")
            .arg("-C")
            .arg(&corpus)
            .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
            .args(["-c", "commit.gpgsign=false"])
            .args(args)
            .output()
            .unwrap()
            .status
            .success();
        assert!(ok, "git {args:?}");
    };
    let commit = |text: &str| {
        std::fs::write(corpus.join("FEATURES.md"), text).unwrap();
        git(&["add", "FEATURES.md"]);
        git(&["commit", "-qm", "features"]);
    };
    let copy = dir.path().join("copy.md");
    let run = |args: &[&str]| {
        std::process::Command::new("bash")
            .arg(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../scripts/refresh-corpus.sh"
            ))
            .args(args)
            .arg(&corpus)
            .env("CORPUS_COPY", &copy)
            .output()
            .unwrap()
            .status
            .code()
    };
    git(&["init", "-q"]);
    assert_eq!(run(&[]), Some(2), "no commit yet");
    commit("# Features\n");
    assert_eq!(run(&[]), Some(0));
    assert!(!edited_by_hand(&std::fs::read_to_string(&copy).unwrap()));
    assert_eq!(run(&["--check"]), Some(0));
    commit("# Features\n\nmore\n");
    assert_eq!(run(&["--check"]), Some(1));
    assert_eq!(run(&[]), Some(0));
    assert_eq!(run(&["--check"]), Some(0));
}

#[test]
fn every_ticket_is_covered() {
    let mut covered = BTreeSet::new();
    for w in workflows() {
        let list = field(&w, "Covers");
        if list != "none" {
            for t in numbers(list, "PER-") {
                assert!(
                    tickets().any(|k| k == t),
                    "WF-{}: PER-{t} is no ticket of this work",
                    w.heading
                );
                covered.insert(t);
            }
        }
    }
    // tickets that change no behaviour are named in their own section instead
    let none = CATALOGUE
        .split_once("## Workflows that run nothing on their own\n")
        .and_then(|(_, rest)| rest.split("\n## ").next())
        .expect("the section for tickets without a workflow");
    let none: BTreeSet<u32> = none
        .split("PER-")
        .skip(1)
        .filter_map(|s| s.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok())
        .collect();
    let missing: Vec<u32> = tickets()
        .filter(|t| !covered.contains(t) && !none.contains(t))
        .collect();
    assert!(missing.is_empty(), "no workflow covers PER-{missing:?}");
}

#[test]
fn every_migrated_item_points_at_a_workflow() {
    let ids: BTreeSet<String> = (1..=workflows().len())
        .map(|i| format!("WF-{i:02}"))
        .collect();
    let mut rows = 0;
    for l in MIGRATED.lines() {
        let Some(row) = l.strip_prefix("| ").and_then(|r| r.strip_suffix(" |")) else {
            continue;
        };
        let Some((item, by)) = row.rsplit_once(" | ") else {
            continue;
        };
        if item == "Item" || item == "---" {
            continue;
        }
        rows += 1;
        assert!(
            by == "CI" || by.split(", ").all(|w| ids.contains(w)),
            "'{item}' is covered by '{by}', which is no workflow"
        );
    }
    assert!(rows >= 250, "only {rows} migrated items");
}

#[test]
fn the_commands_of_the_catalogue_parse() {
    let root = root();
    let lines = docs::invocations(CATALOGUE);
    assert!(lines.len() >= 100, "only {} command lines", lines.len());
    let bad: Vec<String> = lines
        .iter()
        // `--wizard` alone is taken off the line before clap sees it
        .filter(|argv| argv.join(" ") != "perusal-cli --wizard")
        .filter_map(|argv| {
            let e = root.clone().try_get_matches_from(argv).err()?;
            use clap::error::ErrorKind::{DisplayHelp, DisplayVersion};
            (!matches!(e.kind(), DisplayHelp | DisplayVersion))
                .then(|| format!("`{}` -> {e}", argv.join(" ")))
        })
        .collect();
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}
