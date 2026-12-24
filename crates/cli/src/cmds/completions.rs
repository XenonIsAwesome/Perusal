//! `perusal-cli completions`: shell completion through `clap_complete`. The printed script calls this program back with
//! `PERUSAL_COMPLETE=<shell>`, so the choices are always those of the installed version, and `TARGET` and `PATH` values come from
//! the saved reviews and the files of the current one.
use crate::ctx::Ctx;
use crate::error::{CliError, CliResult};
use crate::meta::CommandMetaExt;
use clap::{Arg, ArgMatches, Command};
use clap_complete::engine::{ArgValueCandidates, CompletionCandidate};
use clap_complete::env::{CompleteEnv, Shells};
use perusal_core::store::Store;
use serde_json::json;
use std::path::PathBuf;

/// The variable the script sets when it asks for candidates.
pub const VAR: &str = "PERUSAL_COMPLETE";
const SHELLS: [&str; 5] = ["bash", "zsh", "fish", "powershell", "elvish"];
/// Paths offered at most; more would not fit a completion menu anyway.
const MAX_PATHS: usize = 500;

pub fn command() -> Command {
    Command::new("completions")
        .about("Print the shell completion script (source it, or save it where the shell looks)")
        .guide("admin")
        .arg(
            Arg::new("shell")
                .value_name("SHELL")
                .required(true)
                .value_parser(SHELLS)
                .help("bash, zsh, fish, powershell or elvish"),
        )
}

pub fn run(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    let shell = m.get_one::<String>("shell").expect("required");
    let script = script(shell)?;
    ctx.out
        .doc(json!({"shell": shell, "script": script}), script.clone());
    Ok(())
}

fn script(shell: &str) -> CliResult<String> {
    let shells = Shells::builtins();
    let completer = shells
        .completer(shell)
        .ok_or_else(|| CliError::invalid_input(format!("no completions for {shell}")))?;
    let mut buf = vec![];
    completer
        .write_registration(VAR, "perusal-cli", "perusal-cli", "perusal-cli", &mut buf)
        .map_err(|e| CliError::internal(format!("cannot write the script: {e}")))?;
    String::from_utf8(buf).map_err(|e| CliError::internal(e.to_string()))
}

/// Answers a completion request and exits, when the script of [`run`] made one.
pub fn answer() {
    CompleteEnv::with_factory(|| with_candidates(crate::app::root()))
        .var(VAR)
        .complete();
}

/// Attaches the dynamic values to every argument named `TARGET` or `PATH` (other than the database path).
fn with_candidates(mut c: Command) -> Command {
    c = c.mut_args(|a| {
        let name = a
            .get_value_names()
            .and_then(|v| v.first())
            .map(|v| v.to_string())
            .unwrap_or_default();
        match name.as_str() {
            "TARGET" => a.add(ArgValueCandidates::new(targets)),
            "PATH" if a.get_id() != "db" => a.add(ArgValueCandidates::new(paths)),
            _ => a,
        }
    });
    let subs: Vec<String> = c
        .get_subcommands()
        .map(|s| s.get_name().to_string())
        .collect();
    for s in subs {
        c = c.mut_subcommand(&s, with_candidates);
    }
    c
}

/// The saved reviews. The database is only read if it exists: completing must not create one.
fn targets() -> Vec<CompletionCandidate> {
    let db = crate::paths::db_path(None, None);
    let mut out: Vec<CompletionCandidate> = [".", "@last"].map(CompletionCandidate::new).into();
    if !db.is_file() {
        return out;
    }
    let rows = Store::open(&db.display().to_string()).and_then(|s| s.recent_rows());
    out.extend(
        rows.unwrap_or_default()
            .into_iter()
            .map(|r| CompletionCandidate::new(format!("#{}", r.id)).help(Some(r.title.into()))),
    );
    out
}

/// The changed files of the current branch: one `git diff --name-only`, which is cheap enough for a Tab press.
fn paths() -> Vec<CompletionCandidate> {
    let dir = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let Some(top) = crate::repo::top_level(&dir) else {
        return vec![];
    };
    let Ok(base) = crate::repo::default_branch(&top) else {
        return vec![];
    };
    let range = format!("{base}...HEAD");
    perusal_gitops::git(&top, &["diff", "--name-only", &range])
        .unwrap_or_default()
        .lines()
        .take(MAX_PATHS)
        .map(CompletionCandidate::new)
        .collect()
}
