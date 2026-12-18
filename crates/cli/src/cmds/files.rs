//! `perusal-cli files`.
//!
//! The new `files [PATH...]` (filter, sort, summary against the resolved review) is not built yet. Until it is, this command
//! keeps the first CLI's form `files <repo> <branch>` working (see `legacy::files`). Whoever builds the real command keeps that
//! one call at the top of `run` until the alias is removed.
use crate::{ctx::Ctx, error::{CliError, CliResult}, legacy};
use clap::{Arg, ArgAction, ArgMatches, Command};

pub fn command() -> Command {
    Command::new("files").about("List changed files with stats (today: files <REPO> <BRANCH>)")
        .arg(Arg::new("args").num_args(0..).value_name("REPO BRANCH").help("Legacy form: the repository and the branch to review"))
        .arg(Arg::new("base").long("base").value_name("REF").help("Base ref (default: merge-base with the repository's default branch)"))
        .arg(Arg::new("filter").long("filter").value_name("EXPR").default_value("").help("Filter expression"))
        .arg(Arg::new("sort").long("sort").value_name("EXPR").default_value("").help("Sort tiers, e.g. 'additions desc, name asc'"))
        .arg(Arg::new("group").long("group").action(ArgAction::SetTrue).help("Print batches using the grouping rules"))
}

pub fn run(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    let args: Vec<&String> = m.get_many::<String>("args").map(|a| a.collect()).unwrap_or_default();
    if let [repo, branch] = args[..] {
        return legacy::files(ctx, repo, branch, m.get_one::<String>("base").map(String::as_str), m.get_one::<String>("filter").unwrap(), m.get_one::<String>("sort").unwrap(), m.get_flag("group"));
    }
    Err(CliError::not_implemented("files [PATH...] on the current review").hint("until it lands, use the old form: perusal-cli files <REPO> <BRANCH>"))
}
