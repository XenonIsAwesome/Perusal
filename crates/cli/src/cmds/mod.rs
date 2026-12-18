//! Command groups. One module per group, registered once in the [`groups!`] list below.
//!
//! # Adding a command group
//!
//! 1. Create `cmds/<name>.rs` (copy a stub such as `cmds/review.rs` and replace its body) with exactly two functions:
//!    ```ignore
//!    pub fn command() -> clap::Command { /* clap builder: the group's name, about, subcommands and options */ }
//!    pub fn run(ctx: &mut Ctx, m: &clap::ArgMatches) -> CliResult { /* print through ctx.out, return a CliError on failure */ }
//!    ```
//! 2. Add `<name>,` to the [`groups!`] list below (a stub's line is already there: then only step 1 applies).
//!
//! That is all: `--help`, the dispatcher, the global options, `--json`/`--jsonl`/`--fields`/`--limit`/`--offset`/`--count`, errors and
//! exit codes come from the framework. Rules a group follows:
//! * Print only through `ctx.out` (`rows`, `doc`, `event`), never `println!`. Progress goes through `ctx.out.progress`.
//! * Fail with a [`CliError`](crate::error::CliError) that has the right [`Code`](crate::error::Code); never return a Rust `Debug` string.
//! * Anything that posts as the user or deletes asks `ctx.confirm("Post this ...")` after handling `--dry-run`.
//! * Anything that needs the network calls `ctx.require_network(..)` first (`--offline`).
//! * Logic belongs in a UI-free crate with a unit test; the group only parses arguments and prints.
use crate::ctx::Ctx;
use crate::error::CliResult;
use clap::{ArgMatches, Command};

pub mod stub;

/// A top-level command: its clap definition and its entry point.
pub struct Group {
    pub name: &'static str,
    pub command: fn() -> Command,
    pub run: fn(&mut Ctx, &ArgMatches) -> CliResult,
}

macro_rules! groups {
    ($($name:ident),* $(,)?) => {
        $( pub mod $name; )*
        /// Every command group, in `--help` order.
        pub const GROUPS: &[Group] = &[ $( Group { name: stringify!($name), command: $name::command, run: $name::run } ),* ];
    };
}

groups! {
    review, mr, files, batch, rules, viewed,
    diff, cat, search, commits,
    comment, thread, submit,
    ci, watch,
    ai,
    auth, host,
    filter, preset,
    config, keys, theme, controls, notify,
    gui,
    doctor, cache, db, dev,
    mcp,
    skill, guide, commands, completions, version, walk,
}
