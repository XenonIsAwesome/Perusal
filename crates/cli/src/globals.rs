//! Global options: declared once on the root command (clap `global(true)`), so they are accepted before or after any subcommand.
use crate::meta::ArgMeta;
use clap::{Arg, ArgAction, ArgMatches, Command};
use std::path::PathBuf;

pub const HEADING: &str = "Global options";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColorMode {
    Auto,
    Always,
    Never,
}

/// The parsed global options.
#[derive(Debug, Clone)]
pub struct Globals {
    pub review: Option<String>,
    /// `review` came from `PERUSAL_REVIEW`, not from `-r`.
    pub review_from_env: bool,
    pub repo_dir: Option<PathBuf>,
    pub json: bool,
    pub jsonl: bool,
    pub fields: Option<Vec<String>>,
    pub limit: Option<usize>,
    pub offset: usize,
    pub count: bool,
    pub quiet: bool,
    pub verbose: bool,
    pub color: ColorMode,
    pub no_pager: bool,
    pub yes: bool,
    pub dry_run: bool,
    pub wizard: bool,
    /// `--print`: only with `--wizard`.
    pub print: bool,
    pub offline: bool,
    pub db: Option<PathBuf>,
    pub home: Option<PathBuf>,
}

fn flag(id: &'static str, long: &'static str, help: &'static str) -> Arg {
    Arg::new(id)
        .long(long)
        .help(help)
        .action(ArgAction::SetTrue)
        .global(true)
        .help_heading(HEADING)
}

/// Adds every global option to `cmd`. Environment variables are the ones named in the design (`PERUSAL_REVIEW`, `PERUSAL_YES`, ...).
pub fn add(cmd: Command) -> Command {
    cmd.arg(Arg::new("review").short('r').long("review").value_name("TARGET").env("PERUSAL_REVIEW").global(true).help_heading(HEADING)
            .help("Review to work on: URL, owner/repo#N, path:branch, :branch, '.', #ID or @last"))
        .arg(Arg::new("repo_dir").short('C').long("repo").value_name("DIR").value_parser(clap::value_parser!(PathBuf)).global(true).help_heading(HEADING)
            .help("Git repository for local targets (default: the current directory)"))
        .arg(flag("json", "json", "Print one JSON document (also PERUSAL_FORMAT=json)").conflicts_with("jsonl"))
        .arg(flag("jsonl", "jsonl", "Print one JSON object per line (rows or events)"))
        .arg(Arg::new("fields").long("fields").value_name("a,b,c").value_delimiter(',').global(true).help_heading(HEADING).help("Keep only these keys (JSON) or columns (tables)"))
        .arg(Arg::new("limit").long("limit").value_name("N").value_parser(clap::value_parser!(usize)).global(true).help_heading(HEADING).help("Show at most N rows"))
        .arg(Arg::new("offset").long("offset").value_name("N").value_parser(clap::value_parser!(usize)).default_value("0").global(true).help_heading(HEADING).help("Skip the first N rows"))
        .arg(flag("count", "count", "Print only how many rows match"))
        .arg(flag("quiet", "quiet", "No progress and no hints: data only").short('q'))
        .arg(flag("verbose", "verbose", "Say how the target was resolved and which files and hosts were used").short('v'))
        .arg(Arg::new("color").long("color").value_name("WHEN").value_parser(["auto", "always", "never"]).default_value("auto").global(true).help_heading(HEADING).help("Colour output (NO_COLOR turns it off)"))
        .arg(flag("no_pager", "no-pager", "Never page long output"))
        .arg(flag("yes", "yes", "Answer yes to the confirmation of a command that posts or deletes (also PERUSAL_YES=1)").env("PERUSAL_YES").value_parser(clap::builder::BoolishValueParser::new()))
        .arg(flag("dry_run", "dry-run", "On any write: print what would change and change nothing"))
        .arg(flag("wizard", "wizard", "Build this command interactively (needs a terminal)").human_only())
        .arg(flag("print", "print", "With --wizard: print the command and exit"))
        .arg(flag("offline", "offline", "Never touch the network (also PERUSAL_OFFLINE=1)").env("PERUSAL_OFFLINE").value_parser(clap::builder::BoolishValueParser::new()))
        .arg(Arg::new("db").long("db").value_name("PATH").value_parser(clap::value_parser!(PathBuf)).env("PERUSAL_DB").global(true).help_heading(HEADING)
            .help("Database file (default: the desktop app's, so both see the same reviews)"))
        .arg(Arg::new("home").long("home").value_name("DIR").value_parser(clap::value_parser!(PathBuf)).env("PERUSAL_HOME").global(true).help_heading(HEADING)
            .help("Data and cache folder"))
}

impl Globals {
    pub fn from_matches(m: &ArgMatches) -> Globals {
        let get = |id: &str| m.get_flag(id);
        Globals {
            review: m.get_one::<String>("review").cloned(),
            review_from_env: m.value_source("review")
                == Some(clap::parser::ValueSource::EnvVariable),
            repo_dir: m.get_one::<PathBuf>("repo_dir").cloned(),
            json: get("json"),
            jsonl: get("jsonl"),
            fields: m
                .get_many::<String>("fields")
                .map(|v| v.filter(|s| !s.is_empty()).cloned().collect()),
            limit: m.get_one::<usize>("limit").copied(),
            offset: m.get_one::<usize>("offset").copied().unwrap_or(0),
            count: get("count"),
            quiet: get("quiet"),
            verbose: get("verbose"),
            color: match m.get_one::<String>("color").map(String::as_str) {
                Some("always") => ColorMode::Always,
                Some("never") => ColorMode::Never,
                _ => ColorMode::Auto,
            },
            no_pager: get("no_pager"),
            yes: get("yes"),
            dry_run: get("dry_run"),
            wizard: get("wizard"),
            print: get("print"),
            offline: get("offline"),
            db: m.get_one::<PathBuf>("db").cloned(),
            home: m.get_one::<PathBuf>("home").cloned(),
        }
    }
}

/// Output format wanted by an argv that may not even parse: `--json` / `--jsonl` anywhere, else `PERUSAL_FORMAT`.
/// Used to render clap's own usage errors in the format the caller asked for.
pub fn format_from_args(args: &[std::ffi::OsString]) -> crate::output::Format {
    use crate::output::Format;
    let has = |w: &str| {
        args.iter()
            .skip(1)
            .take_while(|a| *a != "--")
            .any(|a| a == w)
    };
    if has("--jsonl") {
        return Format::Jsonl;
    }
    if has("--json") {
        return Format::Json;
    }
    format_from_env(std::env::var("PERUSAL_FORMAT").ok().as_deref())
}

pub fn format_from_env(v: Option<&str>) -> crate::output::Format {
    use crate::output::Format;
    match v.map(str::trim).map(str::to_ascii_lowercase).as_deref() {
        Some("json") => Format::Json,
        Some("jsonl") => Format::Jsonl,
        _ => Format::Human,
    }
}
