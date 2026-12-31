//! The "selecting files" options, shared by every command that takes a set of files from a review.
//!
//! One clap argument group ([`args`]) and one reader ([`from_matches`]) give `files`, `viewed`, and later `diff` and `search` the
//! same options with the same meaning. The meaning lives in `perusal_session::select`; [`crate::opened::Opened::select`] runs it.
//!
//! # Using it in a command
//! ```ignore
//! let cmd = crate::select::args(Command::new("diff").about("..."));      // adds PATH... and the options below
//! // in run():
//! let sel = crate::select::from_matches(m);                                // a perusal_session::select::Selection
//! let mut op = crate::opened::open(ctx, None, &Default::default())?;
//! let picked = op.select(ctx, &sel, perusal_session::select::Fallback::CurrentBatch)?;   // or Fallback::All
//! for &i in &picked.idx { let file = &op.local.vm.files[i]; /* ... */ }
//! ```
//! The second argument of `select` is what the command works on when the options name nothing: `All` for listings, `CurrentBatch` for
//! commands that act on "what I am reading now" (`viewed mark`, `diff`).
//!
//! # The options
//! | Option | Meaning |
//! | --- | --- |
//! | `PATH...` | Literal paths (a folder name selects what is inside it) or quoted globs `*`, `**`, `?`. A glob without `/` matches the file name in any folder. |
//! | `--filter EXPR` | The filter language (`perusal-cli guide filter`). It runs over every file of the review, so `avg(additions)` is the whole review's. |
//! | `--sort EXPR` | Sort tiers, each `asc` or `desc`. |
//! | `--preset NAME` | A saved preset's filter and sort; `default` is the project default, else the global one. `--filter` and `--sort` replace its parts. |
//! | `--saved` | The review's saved view (`review view`): its filter, sort and the commit range of the Commits panel. |
//! | `--commit SHA`, `--range OLD..NEW` | Files touched by a commit, or by a range with both ends included. Both ends must be commits of the review. |
//! | `--batch` | The current batch of the saved view. |
//! | `--all` | Every file of the review (cannot be combined with the options that name files). |
//! | `--hide-ws` | Leave out files whose changes are whitespace only. |
//! | `--unviewed` | Only files not marked viewed. |
//! | `--exclude-noisy` | Leave out lockfiles, generated, minified, huge and binary files. |
//!
//! Explicit beats implicit: the saved view, presets and the commit scope apply only when named.
use clap::{Arg, ArgAction, ArgMatches, Command};
use perusal_session::select::Selection;

pub const HEADING: &str = "Selecting files";

fn flag(id: &'static str, help: &'static str) -> Arg {
    Arg::new(id)
        .long(id)
        .action(ArgAction::SetTrue)
        .help(help)
        .help_heading(HEADING)
}

fn value(id: &'static str, name: &'static str, help: &'static str) -> Arg {
    Arg::new(id)
        .long(id)
        .value_name(name)
        .help(help)
        .help_heading(HEADING)
}

/// Adds `PATH...` and the selecting options to `cmd`.
pub fn args(cmd: Command) -> Command {
    cmd.arg(
        Arg::new("paths")
            .value_name("PATH")
            .num_args(0..)
            .help("Paths or quoted globs ('src/**/*.rs'); a folder selects what is inside it")
            .help_heading(HEADING),
    )
    .arg(value(
        "filter",
        "EXPR",
        "Filter expression, e.g. '!viewed && additions > 50' (see `guide filter`)",
    ))
    .arg(value(
        "sort",
        "EXPR",
        "Sort tiers, each asc or desc, e.g. 'changed desc, path asc'",
    ))
    .arg(
        value(
            "preset",
            "NAME",
            "A saved preset's filter and sort; `default` is the project default, else the global one",
        )
        .conflicts_with("saved"),
    )
    .arg(flag(
        "saved",
        "The review's saved view: its filter, sort and commit range (see `review view`)",
    ))
    .arg(value("commit", "SHA", "Only files touched by this commit").conflicts_with("range"))
    .arg(value(
        "range",
        "OLD..NEW",
        "Only files touched by this commit range, both ends included; both must be commits of the review",
    ))
    .arg(flag("batch", "The current batch of the saved view"))
    .arg(
        flag("all", "Every file of the review").conflicts_with_all([
            "paths", "filter", "preset", "saved", "commit", "range", "batch",
        ]),
    )
    .arg(flag("hide_ws", "Leave out files whose changes are whitespace only").long("hide-ws"))
    .arg(flag("unviewed", "Only files not marked viewed"))
    .arg(
        flag(
            "exclude_noisy",
            "Leave out lockfiles, generated, minified, huge and binary files",
        )
        .long("exclude-noisy"),
    )
}

fn text(m: &ArgMatches, id: &str) -> Option<String> {
    m.try_get_one::<String>(id).ok().flatten().cloned()
}

fn on(m: &ArgMatches, id: &str) -> bool {
    m.try_get_one::<bool>(id)
        .ok()
        .flatten()
        .copied()
        .unwrap_or(false)
}

/// Reads the options [`args`] added. Options a command did not add read as unset.
pub fn from_matches(m: &ArgMatches) -> Selection {
    Selection {
        paths: m
            .try_get_many::<String>("paths")
            .ok()
            .flatten()
            .map(|v| v.cloned().collect())
            .unwrap_or_default(),
        filter: text(m, "filter"),
        sort: text(m, "sort"),
        preset: text(m, "preset"),
        saved: on(m, "saved"),
        commit: text(m, "commit"),
        range: text(m, "range"),
        batch: on(m, "batch"),
        all: on(m, "all"),
        hide_ws: on(m, "hide_ws"),
        unviewed: on(m, "unviewed"),
        exclude_noisy: on(m, "exclude_noisy"),
        group: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(argv: &[&str]) -> Result<Selection, clap::Error> {
        let cmd = args(Command::new("t"));
        cmd.try_get_matches_from(std::iter::once("t").chain(argv.iter().copied()))
            .map(|m| from_matches(&m))
    }

    #[test]
    fn every_option_reads_back() {
        let s = parse(&[
            "src/**/*.rs",
            "docs",
            "--filter",
            "!viewed",
            "--sort",
            "name desc",
            "--preset",
            "p",
            "--commit",
            "abc",
            "--batch",
            "--hide-ws",
            "--unviewed",
            "--exclude-noisy",
        ])
        .unwrap();
        assert_eq!(s.paths, ["src/**/*.rs", "docs"]);
        assert_eq!(s.filter.as_deref(), Some("!viewed"));
        assert_eq!(s.sort.as_deref(), Some("name desc"));
        assert_eq!(s.preset.as_deref(), Some("p"));
        assert_eq!(s.commit.as_deref(), Some("abc"));
        assert!(s.batch && s.hide_ws && s.unviewed && s.exclude_noisy);
        assert!(!s.saved && !s.all);
        let s = parse(&["--saved", "--range", "a..b"]).unwrap();
        assert!(s.saved);
        assert_eq!(s.range.as_deref(), Some("a..b"));
        assert!(parse(&[]).unwrap().names_nothing());
    }

    #[test]
    fn options_that_exclude_each_other_are_refused() {
        for bad in [
            &["--commit", "a", "--range", "a..b"][..],
            &["--preset", "p", "--saved"],
            &["--all", "--filter", "x"],
            &["--all", "src"],
            &["--all", "--batch"],
        ] {
            assert!(parse(bad).is_err(), "{bad:?}");
        }
        assert!(parse(&["--all", "--unviewed", "--exclude-noisy"]).is_ok());
    }

    #[test]
    fn a_command_without_the_group_reads_as_unset() {
        let m = Command::new("t").get_matches_from(["t"]);
        assert!(from_matches(&m).names_nothing());
    }
}
