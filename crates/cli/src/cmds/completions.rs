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

/// The words of the line being completed: the script passes them after `--`.
fn line() -> Vec<String> {
    std::env::args_os()
        .skip_while(|a| a != "--")
        .skip(1)
        .map(|a| a.to_string_lossy().into_owned())
        .collect()
}

/// The value of a global option typed on the line: `--long V`, `--long=V` and, for `-C`, `-C V`, `-CV` or `-qCV`. The last one
/// wins. The line usually does not parse yet, so this reads the words instead of asking clap.
fn typed(words: &[String], long: &str, short: Option<char>) -> Option<String> {
    let mut found = None;
    let mut it = words.iter().take_while(|w| *w != "--").peekable();
    while let Some(w) = it.next() {
        let attached = if w == long {
            Some("")
        } else if let Some(v) = w.strip_prefix(long).and_then(|r| r.strip_prefix('=')) {
            Some(v)
        } else {
            // a cluster of short flags ending in the one asked for, its value possibly attached
            short.and_then(|c| {
                let (flags, v) = w.strip_prefix('-')?.split_once(c)?;
                flags
                    .chars()
                    .all(|f| matches!(f, 'q' | 'v'))
                    .then(|| v.strip_prefix('=').unwrap_or(v))
            })
        };
        let Some(mut value) = attached.map(str::to_string) else {
            continue;
        };
        if value.is_empty() {
            // bash splits `--long=V` into `--long`, `=`, `V`
            it.next_if(|n| *n == "=");
            value = it.next().cloned().unwrap_or_default();
        }
        if !value.is_empty() {
            found = Some(value);
        }
    }
    found
}

/// A typed path as the command would get it: bash and zsh pass words with their quotes and `~` still in them.
fn path_of(word: String) -> PathBuf {
    let unquoted = ['\'', '"']
        .into_iter()
        .find_map(|q| word.strip_prefix(q)?.strip_suffix(q))
        .unwrap_or(&word);
    match (unquoted.strip_prefix("~/"), std::env::var_os("HOME")) {
        (Some(rest), Some(home)) => PathBuf::from(home).join(rest),
        _ => PathBuf::from(unquoted),
    }
}

/// The database `--db` and `--home` on the line select. Creates nothing.
fn typed_db(words: &[String]) -> PathBuf {
    let db = typed(words, "--db", None).map(path_of);
    let home = typed(words, "--home", None).map(path_of);
    db.unwrap_or_else(|| {
        // as for a command: PERUSAL_DB wins over any data folder
        match std::env::var_os("PERUSAL_DB").filter(|v| !v.is_empty()) {
            Some(env) => PathBuf::from(env),
            None => crate::paths::data_dir_path(home.as_deref()).join("perusal.sqlite"),
        }
    })
}

/// The saved reviews. The database is only read if it exists: completing must not create one.
fn targets() -> Vec<CompletionCandidate> {
    let db = typed_db(&line());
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
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let dir = typed(&line(), "--repo", Some('C')).map_or(cwd, path_of);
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
