//! `perusal-cli walk`: not built yet. Replace this stub with the real command group (see `cmds/mod.rs` for the contract).
use super::stub;
use crate::{ctx::Ctx, error::CliResult};
use clap::{ArgMatches, Command};

pub fn command() -> Command { stub::command("walk", "A guided review in the terminal") }

pub fn run(ctx: &mut Ctx, m: &ArgMatches) -> CliResult { stub::run(ctx, m, "walk") }
