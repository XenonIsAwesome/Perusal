//! Command groups. One module per group, registered once in the [`groups!`] list below.
//!
//! # Adding a command group
//!
//! 1. Create `cmds/<name>.rs` (copy a stub such as `cmds/review.rs` and replace its body) with exactly two functions:
//!    ```ignore
//!    pub fn command() -> clap::Command { /* clap builder: the group's name, about, subcommands and options */ }
//!    pub fn run(ctx: &mut Ctx, m: &clap::ArgMatches) -> CliResult { /* print through ctx.out, return a CliError on failure */ }
//!    ```
//! 2. Add `pub mod <name>;` and add `<name>,` to the [`groups!`] list below (a stub's lines are already there: then only
//!    step 1 applies).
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

// Keep these as literal lines: rustfmt cannot see a `mod` written by a macro, and would silently skip the file.
pub mod ai;
pub mod auth;
pub mod batch;
pub mod cache;
pub mod cat;
pub mod ci;
pub mod commands;
pub mod comment;
pub mod commits;
pub mod completions;
pub mod config;
pub mod controls;
pub mod db;
pub mod dev;
pub mod diff;
pub mod doctor;
pub mod files;
pub mod filter;
pub mod gui;
pub mod guide;
pub mod host;
pub mod keys;
pub mod mcp;
pub mod mr;
pub mod notify;
pub mod preset;
pub mod review;
pub mod rules;
pub mod search;
pub mod skill;
pub mod stub;
pub mod submit;
pub mod theme;
pub mod thread;
pub mod version;
pub mod viewed;
pub mod walk;
pub mod watch;

/// A top-level command: its clap definition and its entry point.
pub struct Group {
    pub name: &'static str,
    pub command: fn() -> Command,
    pub run: fn(&mut Ctx, &ArgMatches) -> CliResult,
}

macro_rules! groups {
    ($($name:ident),* $(,)?) => {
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
