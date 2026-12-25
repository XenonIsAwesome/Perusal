//! The docs cannot drift from the commands: every example in the skill and the guides is parsed against the real clap tree,
//! the skill and the guides list the same subjects, and everything that posts to a host is named in `guide basics`.
use clap::Command;
use perusal_cli::app::root;
use perusal_cli::cmds::commands::schema;
use perusal_cli::docs::{self, GUIDES, SKILL};

/// Every document the tests read: the skill, every guide, the MCP install prompt (as `(name, text)`).
fn documents() -> Vec<(String, &'static str)> {
    let mut v = vec![("skill".to_string(), SKILL)];
    v.extend(
        GUIDES
            .iter()
            .map(|g| (format!("guide {}", g.subject), g.text)),
    );
    v.push(("mcp install prompt".to_string(), docs::MCP_INSTALL));
    v
}

/// The command the words of `argv` lead to (the deepest subcommand named before the first word that is not one).
fn resolve<'a>(root: &'a Command, argv: &[String]) -> &'a Command {
    let mut cmd = root;
    for w in argv.iter().skip(1) {
        match cmd.find_subcommand(w) {
            Some(s) => cmd = s,
            None => break,
        }
    }
    cmd
}

/// A command group that exists in the tree but is not built yet (`cmds/stub.rs`): it takes any words, so it has no options to check.
fn is_stub(cmd: &Command) -> bool {
    cmd.get_subcommands().next().is_none()
        && cmd
            .get_arguments()
            .any(|a| a.get_id() == "args" && a.is_hide_set() && a.is_positional())
}

/// How a command line fared.
#[derive(Debug, PartialEq, Eq)]
enum Parsed {
    Ok,
    /// It does not parse yet, but only because its command group is still a stub (its clap definition exists, its options do not).
    NotBuiltYet,
}

/// Whether `argv` (starting with `perusal-cli`) parses against the command tree. `--help` and `--version` count as parsing.
/// A command that is still a stub tolerates options it does not define yet; a built command does not.
fn parses(root: &Command, argv: &[String]) -> Result<Parsed, String> {
    use clap::error::ErrorKind::{DisplayHelp, DisplayVersion, UnknownArgument};
    match root.clone().try_get_matches_from(argv) {
        Ok(_) => Ok(Parsed::Ok),
        Err(e) if matches!(e.kind(), DisplayHelp | DisplayVersion) => Ok(Parsed::Ok),
        Err(e) if e.kind() == UnknownArgument && is_stub(resolve(root, argv)) => {
            Ok(Parsed::NotBuiltYet)
        }
        Err(e) => Err(e.to_string().lines().next().unwrap_or("").to_string()),
    }
}

#[test]
fn every_command_line_in_the_skill_and_the_guides_parses() {
    let root = root();
    let (mut checked, mut strict) = (0, 0);
    let mut bad = vec![];
    for (name, text) in documents() {
        for argv in docs::invocations(text) {
            checked += 1;
            match parses(&root, &argv) {
                Ok(Parsed::Ok) => strict += 1,
                Ok(Parsed::NotBuiltYet) => {}
                Err(e) => bad.push(format!("{name}: `{}` -> {e}", argv.join(" "))),
            }
        }
    }
    assert!(
        checked >= 5 && strict >= 3,
        "found {checked} command lines, {strict} parsed strictly: is the extraction broken?"
    );
    assert!(
        bad.is_empty(),
        "command lines that do not parse (fix the doc, or tag the block `no-parse`):\n{}",
        bad.join("\n")
    );
}

/// Inline `perusal-cli ...` in prose: its command words must exist. Anything after the first flag, placeholder or `...` is not checked,
/// and a command that takes free arguments (a stub, or one with an optional subcommand) accepts any word.
fn path_resolves(root: &Command, span: &str) -> Result<(), String> {
    let mut cmd = root;
    for w in span.split_whitespace().skip(1) {
        if w.starts_with(['-', '<', '[', '.'])
            || !w.chars().all(|c| c.is_ascii_lowercase() || c == '-')
        {
            break;
        }
        match cmd.find_subcommand(w) {
            Some(s) => cmd = s,
            None if cmd.is_subcommand_required_set() && cmd.get_subcommands().next().is_some() => {
                return Err(format!("`{}` has no subcommand `{w}`", cmd.get_name()));
            }
            None => break,
        }
    }
    Ok(())
}

#[test]
fn inline_commands_in_prose_name_real_commands() {
    let root = root();
    let mut bad = vec![];
    let mut n = 0;
    for (name, text) in documents() {
        for span in docs::inline_commands(text) {
            n += 1;
            if let Err(e) = path_resolves(&root, &span) {
                bad.push(format!("{name}: `{span}` -> {e}"));
            }
        }
    }
    assert!(n >= 10, "only {n} inline commands found");
    assert!(
        bad.is_empty(),
        "inline commands that do not exist:\n{}",
        bad.join("\n")
    );
}

#[test]
fn the_checks_themselves_catch_a_bad_line() {
    let root = root();
    let argv = |s: &str| docs::shell_segments(s).remove(0);
    assert_eq!(
        parses(&root, &argv("perusal-cli guide basics")),
        Ok(Parsed::Ok)
    );
    assert!(
        parses(&root, &argv("perusal-cli guide --nope")).is_err(),
        "a built command rejects an option it does not have"
    );
    assert!(parses(&root, &argv("perusal-cli nonesuch")).is_err());
    assert!(
        parses(&root, &argv("perusal-cli skill --dir /x")).is_err(),
        "--dir needs --install"
    );
    // every group is built now, so the stub case needs one of its own
    let stubbed = Command::new("perusal-cli")
        .subcommand(perusal_cli::cmds::stub::command("later", "not built"));
    assert_eq!(
        parses(&stubbed, &argv("perusal-cli later x --not-an-option-yet")),
        Ok(Parsed::NotBuiltYet),
        "a stub tolerates unknown options"
    );
    assert!(path_resolves(&root, "perusal-cli nonesuch").is_err());
    assert!(path_resolves(&root, "perusal-cli dev nonesuch").is_err());
    assert!(path_resolves(&root, "perusal-cli guide basics").is_ok());
    assert!(path_resolves(&root, "perusal-cli <command> --help").is_ok());
}

#[test]
fn no_document_is_still_a_placeholder() {
    for (name, text) in documents() {
        for stale in ["written in the task", "written in task", "Placeholder:"] {
            assert!(!text.contains(stale), "{name} still says '{stale}'");
        }
    }
}

/// With every group built, no command line may lean on the tolerance for stubs.
#[test]
fn no_command_line_in_the_documents_names_a_stub() {
    let root = root();
    for (name, text) in documents() {
        for argv in docs::invocations(text) {
            assert!(!is_stub(resolve(&root, &argv)), "{name}: {argv:?}");
        }
    }
}

#[test]
fn skill_and_guides_list_the_same_subjects() {
    let in_skill = docs::skill_subjects(SKILL);
    let guides: Vec<String> = docs::subjects().into_iter().map(String::from).collect();
    assert_eq!(
        in_skill, guides,
        "the `### subject` headings of the skill must be the guide subjects, in the same order"
    );
    for g in GUIDES {
        assert!(
            g.text.starts_with(&format!("# guide: {}\n", g.subject)),
            "guide {} must start with `# guide: {}`",
            g.subject,
            g.subject
        );
        assert!(SKILL.contains(&format!("### {}\n", g.subject)));
    }
}

#[test]
fn every_guide_file_is_a_listed_subject() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("guides");
    let mut files: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .filter_map(|e| {
            let p = e.unwrap().path();
            (p.extension()? == "md").then(|| p.file_stem().unwrap().to_string_lossy().into_owned())
        })
        .collect();
    files.sort();
    let mut want: Vec<String> = docs::subjects().into_iter().map(String::from).collect();
    want.sort();
    assert_eq!(
        files, want,
        "guides/*.md and docs::GUIDES must list the same subjects"
    );
}

#[test]
fn every_command_guide_is_a_real_subject() {
    let s = schema(&root());
    for c in s["commands"].as_array().unwrap() {
        if let Some(g) = c["guide"].as_str() {
            assert!(
                docs::guide(g).is_some(),
                "{:?} points at guide '{g}', which does not exist",
                c["path"]
            );
        }
    }
}

/// Whether `text` names the command `path` as words, also in the compact forms `thread reply|resolve|react`.
fn mentioned(text: &str, path: &[String]) -> bool {
    let alts = |t: &str| -> Vec<String> {
        t.trim_matches(|c: char| ",.;:()`'\"".contains(c))
            .split('|')
            .map(String::from)
            .collect()
    };
    let toks: Vec<Vec<String>> = text.split_whitespace().map(alts).collect();
    toks.windows(path.len())
        .any(|w| w.iter().zip(path).all(|(alt, p)| alt.contains(p)))
}

fn path_of(c: &serde_json::Value) -> Vec<String> {
    c["path"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p.as_str().unwrap().to_string())
        .collect()
}

#[test]
fn every_command_that_posts_to_a_host_is_named_in_guide_basics() {
    let basics = docs::guide("basics").unwrap().text;
    let s = schema(&root());
    let missing: Vec<String> = s["commands"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| c["posts_to_host"] == true)
        .map(path_of)
        .filter(|p| !mentioned(basics, p))
        .map(|p| p.join(" "))
        .collect();
    assert!(missing.is_empty(), "these commands set posts_to_host but guide basics (\"What can post to a host\") does not name them: {missing:?}");
}

#[test]
fn the_posting_check_sees_compact_forms_and_misses_absent_commands() {
    let text = "posts   submit, comment publish, thread reply|resolve|unresolve|react,\n        mr request-review";
    let p = |s: &str| s.split(' ').map(String::from).collect::<Vec<_>>();
    for yes in [
        "submit",
        "comment publish",
        "thread reply",
        "thread react",
        "mr request-review",
    ] {
        assert!(mentioned(text, &p(yes)), "{yes}");
    }
    for no in ["thread delete", "comment add", "mr list", "thread edit"] {
        assert!(!mentioned(text, &p(no)), "{no}");
    }
    // a command that posts but is not in the text is reported by the real test
    let tree = Command::new("perusal-cli")
        .subcommand(Command::new("thread").subcommand(Command::new("delete").about("x")));
    assert!(schema(&tree)["commands"]
        .as_array()
        .unwrap()
        .iter()
        .all(|c| c["posts_to_host"] == false));
}

#[test]
fn guide_diff_says_remote_reviews_are_readable() {
    let d = docs::guide("diff").unwrap().text;
    assert!(
        d.contains(
            "Everything works on a local branch review and on an opened pull or merge request."
        ),
        "{d}"
    );
    for stale in [
        "not_implemented",
        "remote reading lands",
        "once remote reviews",
    ] {
        assert!(!d.contains(stale), "guide diff still says {stale}");
    }
}

#[test]
fn guide_basics_covers_what_the_design_requires() {
    let b = docs::guide("basics").unwrap().text;
    for needle in [
        "## Targets",
        "## Output",
        "## Exit codes",
        "## What can post to a host",
        "## For people only",
        "## Environment",
        "--yes",
        "PERUSAL_YES",
        "PERUSAL_OFFLINE",
        "needs_terminal",
    ] {
        assert!(b.contains(needle), "guide basics lacks {needle}");
    }
}

#[test]
fn the_skill_states_its_core_rules() {
    for needle in [
        "--json",
        "never post without the user's yes",
        "submit --dry-run",
        "`--wizard` and `walk` are for humans",
        "## Staying current",
        "## Subjects",
    ] {
        assert!(SKILL.contains(needle), "the skill lacks: {needle}");
    }
    assert!(
        SKILL.lines().count() < 120,
        "the skill is meant to be one short page"
    );
}
