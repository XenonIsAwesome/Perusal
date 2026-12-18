//! `perusal-cli mr`.
//!
//! The new `mr list|show|find|...` group is not built yet. Until it is, `mr <https URL> [--api BASE] [--token T]` keeps the first
//! CLI's behaviour (see `legacy::mr`). Whoever builds the group keeps that one call at the top of `run` until the alias is removed.
use crate::{ctx::Ctx, error::{CliError, CliResult}, legacy};
use clap::{Arg, ArgMatches, Command};

pub fn command() -> Command {
    Command::new("mr").about("Requests on the host (today: mr <URL> prints title, state and CI)")
        .arg(Arg::new("args").num_args(0..).value_name("URL").help("Legacy form: a pull or merge request URL"))
        .arg(Arg::new("api").long("api").value_name("BASE").hide(true).help("Override the API base URL (tests, mock hosts)"))
        .arg(Arg::new("token").long("token").value_name("TOKEN").env("PERUSAL_TOKEN").default_value("").hide(true).help("Access token (prefer the token store)"))
}

pub fn run(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    let args: Vec<&String> = m.get_many::<String>("args").map(|a| a.collect()).unwrap_or_default();
    if let [url] = args[..] {
        if url.starts_with("https://") || url.starts_with("http://") {
            return legacy::mr(ctx, url, m.get_one::<String>("api").map(String::as_str), m.get_one::<String>("token").unwrap());
        }
    }
    let sub = args.first().map(|s| format!("mr {s}")).unwrap_or_else(|| "mr".into());
    Err(CliError::not_implemented(&sub).hint("until it lands, use the old form: perusal-cli mr <URL>"))
}
