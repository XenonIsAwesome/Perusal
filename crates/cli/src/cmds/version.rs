//! `perusal-cli version`: the build (version, git commit) and the JSON schema number the envelope carries.
use crate::ctx::Ctx;
use crate::error::CliResult;
use crate::meta::CommandMetaExt;
use crate::output::SCHEMA;
use clap::{ArgMatches, Command};
use serde_json::json;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const GIT_SHA: &str = env!("PERUSAL_CLI_GIT_SHA");

pub fn command() -> Command {
    Command::new("version")
        .about("Version, git commit and JSON schema number of this build")
        .guide("admin")
}

pub fn run(ctx: &mut Ctx, _m: &ArgMatches) -> CliResult {
    ctx.out.doc(
        json!({"name": "perusal-cli", "version": VERSION, "git_sha": GIT_SHA, "schema": SCHEMA}),
        format!("perusal-cli {VERSION} ({GIT_SHA}) · json schema {SCHEMA}"),
    );
    Ok(())
}
