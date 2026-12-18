//! Helpers for command groups that exist in the command tree but are not built yet.
//! A stub accepts any arguments (so `perusal-cli review open x --json` reaches it; the global options still parse) and fails with `not_implemented` (exit 1).
use crate::ctx::Ctx;
use crate::error::{CliError, CliResult};
use clap::{Arg, ArgMatches, Command};

pub fn command(name: &'static str, about: &'static str) -> Command {
    Command::new(name)
        .about(about)
        .arg(Arg::new("args").num_args(0..).hide(true))
}

pub fn run(_ctx: &mut Ctx, m: &ArgMatches, name: &str) -> CliResult {
    let sub = m
        .get_many::<String>("args")
        .and_then(|a| a.into_iter().next().cloned())
        .filter(|s| !s.starts_with('-'));
    let what = match sub {
        Some(s) => format!("{name} {s}"),
        None => name.to_string(),
    };
    Err(CliError::not_implemented(&what))
}
