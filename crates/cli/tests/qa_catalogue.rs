//! The QA catalogue (`qa/catalogue.md`) is read by tools, so its format is checked: every workflow has steps, expected
//! results, a type and corpus requests that exist, and every command in it parses.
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

/// The requests listed in the corpus table: `| [#7](...) slug | ...`.
fn corpus_requests() -> BTreeSet<u32> {
    CORPUS
        .lines()
        .filter_map(|l| l.strip_prefix("| [#")?.split_once(']')?.0.parse().ok())
        .collect()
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
fn every_workflow_names_corpus_requests_that_exist() {
    let known = corpus_requests();
    assert!(known.len() >= 26, "cannot read the corpus table: {known:?}");
    for w in workflows() {
        for n in numbers(field(&w, "Corpus"), "#") {
            assert!(
                known.contains(&n),
                "WF-{}: corpus request #{n} is not in corpus-FEATURES.md",
                w.heading
            );
        }
    }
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
