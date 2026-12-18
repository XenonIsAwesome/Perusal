//! `perusal-cli cat`: not built yet. Replace this stub with the real command group (see `cmds/mod.rs` for the contract).
use super::stub;
use crate::{ctx::Ctx, error::CliResult};
use clap::{ArgMatches, Command};

pub fn command() -> Command { stub::command("cat", "Print a file at the head, the base or a commit") }

pub fn run(ctx: &mut Ctx, m: &ArgMatches) -> CliResult { stub::run(ctx, m, "cat") }
