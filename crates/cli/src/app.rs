//! The process entry: parse arguments, build the context, dispatch to a command group, render, and turn errors into exit codes.
use crate::cmds::{self, Group};
use crate::ctx::{Ctx, Tty};
use crate::error::{CliError, Code};
use crate::globals::{self, ColorMode, Globals};
use crate::legacy;
use crate::output::{Format, Options, Output};
use crate::wizard;
use clap::{ArgMatches, Command};
use std::ffi::OsString;
use std::io::Write;

/// The streams and terminal facts a run uses (replaceable in tests).
pub struct Io {
    pub out: Box<dyn Write>,
    pub err: Box<dyn Write>,
    pub tty: Tty,
}

impl Io {
    pub fn stdio() -> Io {
        Io {
            out: Box::new(std::io::stdout()),
            err: Box::new(std::io::stderr()),
            tty: Tty::detect(),
        }
    }
}

/// The whole command tree: root with the global options, every group, and the hidden legacy aliases.
pub fn root() -> Command {
    let mut c = Command::new("perusal-cli")
        .about(
            "Review GitHub pull requests, GitLab merge requests and local branches from a terminal",
        )
        .version(env!("CARGO_PKG_VERSION"))
        .subcommand_required(true)
        .arg_required_else_help(true)
        .disable_help_subcommand(true);
    c = globals::add(c);
    for g in cmds::GROUPS.iter().chain(legacy::ALIASES) {
        c = c.subcommand((g.command)());
    }
    c
}

fn find(name: &str) -> Option<&'static Group> {
    cmds::GROUPS
        .iter()
        .chain(legacy::ALIASES)
        .find(|g| g.name == name)
}

/// `comment add` for `comment` -> `add`: the command path the envelope reports.
fn command_path(m: &ArgMatches) -> String {
    let mut parts = vec![];
    let mut cur = m;
    while let Some((n, s)) = cur.subcommand() {
        parts.push(n.to_string());
        cur = s;
    }
    parts.join(" ")
}

fn want_color(mode: ColorMode, is_tty: bool) -> bool {
    match mode {
        ColorMode::Always => true,
        ColorMode::Never => false,
        ColorMode::Auto => {
            is_tty
                && std::env::var_os("NO_COLOR").is_none_or(|v| v.is_empty())
                && std::env::var("TERM").map_or(true, |t| t != "dumb")
        }
    }
}

fn options(g: &Globals, tty: Tty, env_format: Format) -> Options {
    let format = if g.jsonl {
        Format::Jsonl
    } else if g.json {
        Format::Json
    } else {
        env_format
    };
    Options {
        format,
        fields: g.fields.clone(),
        limit: g.limit,
        offset: g.offset,
        count: g.count,
        quiet: g.quiet,
        verbose: g.verbose,
        color: want_color(g.color, tty.stdout),
        err_color: want_color(g.color, tty.stderr),
        pager: tty.stdout && !g.no_pager && format == Format::Human,
        pretty: tty.stdout,
    }
}

/// Runs the CLI with `args` (including the program name) and returns the exit status.
pub fn run(args: Vec<OsString>, mut io: Io) -> i32 {
    if !wizard::requested(&args) {
        return run_command(args, io);
    }
    let mut terminal = wizard::prompt::Terminal {
        color: want_color(ColorMode::Auto, io.tty.stderr),
    };
    match wizard::run(&args, &mut io.out, &mut io.err, io.tty, &mut terminal) {
        wizard::Outcome::Exit(code) => code,
        wizard::Outcome::Run(argv) => run_command(argv, io),
    }
}

fn run_command(args: Vec<OsString>, io: Io) -> i32 {
    let Io { out, err, tty } = io;
    let env_format = globals::format_from_env(std::env::var("PERUSAL_FORMAT").ok().as_deref());
    let matches = match root().try_get_matches_from(&args) {
        Ok(m) => m,
        Err(e) => return usage_error(e, &args, out, err, tty),
    };
    let g = Globals::from_matches(&matches);
    let (name, sub) = matches.subcommand().expect("subcommand_required");
    let mut output = Output::new(
        options(&g, tty, env_format),
        &command_path(&matches),
        out,
        err,
    );
    if g.print {
        let e = CliError::invalid_input("--print only goes with --wizard");
        output.fail(&e);
        return e.exit();
    }
    let group = find(name).expect("every subcommand comes from the registry");
    let mut ctx = Ctx::new(g, output, tty);
    ctx.command = name.to_string();
    let result = (group.run)(&mut ctx, sub).and_then(|()| ctx.out.finish());
    match result {
        Ok(()) => 0,
        Err(e) if e.message == crate::error::BROKEN_PIPE => 0, // `perusal-cli files | head`
        Err(e) => {
            ctx.out.fail(&e);
            e.exit()
        }
    }
}

/// clap's own errors: help and version go to stdout with status 0, a missing subcommand shows help on stderr with status 2,
/// anything else becomes an `invalid_input` error in the format the caller asked for.
fn usage_error(
    e: clap::Error,
    args: &[OsString],
    out: Box<dyn Write>,
    mut err: Box<dyn Write>,
    tty: Tty,
) -> i32 {
    use clap::error::ErrorKind::*;
    let mut out = out;
    match e.kind() {
        DisplayHelp | DisplayVersion => {
            let _ = write!(out, "{}", e.render());
            return 0;
        }
        DisplayHelpOnMissingArgumentOrSubcommand => {
            let _ = write!(err, "{}", e.render());
            return 2;
        }
        _ => {}
    }
    let rendered = e.render().to_string();
    let first = rendered
        .lines()
        .next()
        .unwrap_or("invalid arguments")
        .trim_start_matches("error: ")
        .to_string();
    let ce = CliError::new(Code::InvalidInput, first)
        .hint("perusal-cli --help, or <command> --help for the options of one command");
    let g_format = globals::format_from_args(args);
    let opts = Options {
        format: g_format,
        color: false,
        err_color: want_color(ColorMode::Auto, tty.stderr),
        pretty: tty.stdout,
        ..Options::default()
    };
    let mut o = Output::new(opts, "", out, err);
    o.fail(&ce);
    ce.exit()
}

/// `main()`: the real process streams and arguments.
pub fn main_entry() -> i32 {
    cmds::completions::answer();
    run(std::env::args_os().collect(), Io::stdio())
}
