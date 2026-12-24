//! `--wizard`: build any command interactively. It walks the same clap tree as `--help` and `commands --json`, so a new command
//! has a wizard the day it exists; no command has wizard code of its own. What can be registered is per value type:
//! choosers ([`chooser`]) and live checks ([`validate`]), both keyed by clap `value_name`.
//!
//! Order of questions: the command, the required inputs, the common options (optional positionals and the first few options in
//! declaration order), then one checklist for the rest. Nothing runs before the final yes.
pub mod chooser;
pub mod history;
pub mod line;
pub mod prompt;
pub mod validate;

use crate::ctx::{Ctx, Tty};
use crate::error::{CliError, Code};
use crate::globals::{self, Globals};
use crate::meta::CommandMetaExt;
use crate::opened;
use crate::output::{Options, Output};
use chooser::ChooseCtx;
use clap::error::{ContextKind, ContextValue, ErrorKind};
use clap::{Arg, ArgAction, Command};
use line::{repeats, shell_line, takes_value, Line};
use prompt::{Item, Prompter, Stop, TextPrompt};
use std::ffi::OsString;
use std::io::Write;

/// Exit status of a cancelled wizard (the shell's for Ctrl+C).
pub const CANCELLED: i32 = 130;
/// How many options of a command are asked one by one before the checklist.
const COMMON: usize = 4;
const TYPE_A_VALUE: &str = "type a value…";
const SKIP: &str = "(skip)";

#[derive(Debug, PartialEq)]
pub enum Outcome {
    /// Finished without running anything.
    Exit(i32),
    /// Run this argument vector (program name first).
    Run(Vec<OsString>),
}

/// Whether this argument vector asks for the wizard. `--help` and `--version` still win.
pub fn requested(args: &[OsString]) -> bool {
    let words = || args.iter().skip(1).take_while(|a| *a != "--");
    words().any(|a| a == "--wizard")
        && !words().any(|a| ["--help", "-h", "--version", "-V"].iter().any(|f| a == *f))
}

enum Fail {
    Stop(Stop),
    Cli(CliError),
}
impl From<Stop> for Fail {
    fn from(s: Stop) -> Fail {
        Fail::Stop(s)
    }
}
impl From<CliError> for Fail {
    fn from(e: CliError) -> Fail {
        Fail::Cli(e)
    }
}

/// Runs the wizard. Everything it says goes to `err`; `out` only gets the command of `--print` and error documents.
pub fn run(
    args: &[OsString],
    out: &mut dyn Write,
    err: &mut dyn Write,
    tty: Tty,
    prompter: &mut dyn Prompter,
) -> Outcome {
    let print = args
        .iter()
        .skip(1)
        .take_while(|a| *a != "--")
        .any(|a| a == "--print");
    let result = if !(tty.stdin && tty.stderr && (tty.stdout || print)) {
        Err(Fail::Cli(CliError::needs_terminal("--wizard")))
    } else {
        Wizard {
            out,
            err,
            tty,
            prompter,
            print,
        }
        .run(args)
    };
    match result {
        Ok(o) => o,
        Err(Fail::Stop(Stop::Cancelled)) => {
            let _ = writeln!(err, "Wizard cancelled.");
            Outcome::Exit(CANCELLED)
        }
        Err(Fail::Stop(Stop::Failed(m))) => report(args, out, err, tty, CliError::internal(m)),
        Err(Fail::Cli(e)) => report(args, out, err, tty, e),
    }
}

/// Prints an error in the format the caller asked for.
fn report(
    args: &[OsString],
    out: &mut dyn Write,
    err: &mut dyn Write,
    tty: Tty,
    e: CliError,
) -> Outcome {
    let (o, so, se) = crate::output::buffered(
        Options {
            format: globals::format_from_args(args),
            pretty: tty.stdout,
            ..Options::default()
        },
        "",
    );
    let mut o: Output = o;
    o.fail(&e);
    let _ = out.write_all(so.text().as_bytes());
    let _ = err.write_all(se.text().as_bytes());
    Outcome::Exit(e.exit())
}

struct Wizard<'a> {
    out: &'a mut dyn Write,
    err: &'a mut dyn Write,
    tty: Tty,
    prompter: &'a mut dyn Prompter,
    print: bool,
}

/// Where a posting command would post.
enum Destination {
    Host { place: String, user: String },
    Local,
    Unknown(String),
}

impl Wizard<'_> {
    fn say(&mut self, s: &str) {
        let _ = writeln!(self.err, "{s}");
    }

    fn run(&mut self, args: &[OsString]) -> Result<Outcome, Fail> {
        let words: Vec<String> = {
            let mut tail = false;
            args.iter()
                .skip(1)
                .map(|a| a.to_string_lossy().into_owned())
                .filter(|w| {
                    tail |= w == "--";
                    tail || (w != "--wizard" && w != "--print")
                })
                .collect()
        };
        let mut root = crate::app::root();
        root.build();
        let mut line = Line::parse(&root, &words).map_err(|m| {
            CliError::invalid_input(m).hint("perusal-cli --help, or `commands --json`")
        })?;
        let mut ctx = context(&root, &line, self.tty)?;

        self.say(&format!(
            "perusal-cli {} · Command wizard\nBuild a command interactively. Ctrl+C cancels; nothing runs until the last step.",
            env!("CARGO_PKG_VERSION")
        ));
        let recent = self.choose_command(&root, &mut line, &ctx)?;
        if !recent {
            self.echo(&root, &line);
            self.questions(&root, &mut line, &mut ctx)?;
        }
        self.complete(&root, &mut line, &mut ctx)?;
        self.ready(&root, &line, &mut ctx)
    }

    fn echo(&mut self, root: &Command, line: &Line) {
        self.say(&format!(
            "\nCurrent command\n  $ {}",
            shell_line(&line.argv(root))
        ));
    }

    /// Fills in the command path. Returns true when a recent command was taken whole.
    fn choose_command(&mut self, root: &Command, line: &mut Line, ctx: &Ctx) -> Result<bool, Fail> {
        if line.path.is_empty() {
            let leaves = leaves(root);
            let recent: Vec<Vec<String>> = history::load(&ctx.data_dir())
                .into_iter()
                .filter(|argv| Line::parse(root, argv).is_ok())
                .take(history::SHOWN)
                .collect();
            let width = leaves
                .iter()
                .map(|(p, _)| p.join(" ").len())
                .max()
                .unwrap_or(0);
            let items: Vec<Item> = recent
                .iter()
                .map(|argv| Item::new(format!("↻ {}", shell_line(argv))))
                .chain(
                    leaves
                        .iter()
                        .map(|(p, about)| Item::new(format!("{:<width$}  {about}", p.join(" ")))),
                )
                .collect();
            let i = self.prompter.select(
                "Command",
                "type to search, ↑↓ to move, Enter to choose",
                &items,
                0,
            )?;
            if let Some(argv) = recent.get(i) {
                let mut taken = Line::parse(root, argv).map_err(CliError::invalid_input)?;
                for (id, v) in std::mem::take(&mut line.values) {
                    if !taken.has(&id) {
                        taken.add(&id, v);
                    }
                }
                *line = taken;
                return Ok(true);
            }
            line.path = leaves[i - recent.len()].0.clone();
        }
        // a group: pick the subcommand at each level
        loop {
            let cmd = line.command(root);
            let subs: Vec<&Command> = cmd.get_subcommands().filter(|s| !s.is_hide_set()).collect();
            if !cmd.is_subcommand_required_set() || subs.is_empty() {
                return Ok(false);
            }
            let items: Vec<Item> = subs
                .iter()
                .map(|s| Item::new(format!("{:<12} {}", s.get_name(), about(s))))
                .collect();
            let q = format!("{} subcommand", line.path.join(" "));
            let i = self.prompter.select(&q, "type to search", &items, 0)?;
            line.path.push(subs[i].get_name().to_string());
        }
    }

    fn questions(&mut self, root: &Command, line: &mut Line, ctx: &mut Ctx) -> Result<(), Fail> {
        let cmd = line.command(root);
        let args: Vec<&Arg> = cmd
            .get_arguments()
            .filter(|a| {
                !a.is_global_set()
                    && !a.is_hide_set()
                    && !matches!(
                        a.get_action(),
                        ArgAction::Help
                            | ArgAction::HelpShort
                            | ArgAction::HelpLong
                            | ArgAction::Version
                    )
            })
            .collect();
        let title = line.path.join(" ").to_uppercase();
        let required: Vec<&Arg> = args
            .iter()
            .copied()
            .filter(|a| a.is_required_set())
            .collect();
        if required.iter().any(|a| !line.has(a.get_id().as_str())) {
            self.say(&format!("\n{title} · REQUIRED"));
            for a in required {
                self.ask_if_free(root, line, ctx, a, true)?;
            }
        }
        let optional = |a: &&Arg| !a.is_required_set();
        let positionals = args
            .iter()
            .copied()
            .filter(optional)
            .filter(|a| a.is_positional());
        let options: Vec<&Arg> = args
            .iter()
            .copied()
            .filter(optional)
            .filter(|a| !a.is_positional())
            .collect();
        let common: Vec<&Arg> = positionals
            .chain(options.iter().copied().take(COMMON))
            .collect();
        if common.iter().any(|a| open(cmd, line, a)) {
            self.say(&format!("\n{title} · COMMON OPTIONS"));
            for a in common {
                self.ask_if_free(root, line, ctx, a, false)?;
            }
        }
        let rest: Vec<&Arg> = options
            .into_iter()
            .skip(COMMON)
            .filter(|a| open(cmd, line, a))
            .collect();
        if !rest.is_empty() {
            let items: Vec<Item> = rest
                .iter()
                .map(|a| Item::new(format!("{}  {}", label(a), help(a))))
                .collect();
            let picked = self.prompter.multi_select(
                "Add more options?",
                "space to check, Enter to continue (none is fine)",
                &items,
            )?;
            for i in picked {
                let a = rest[i];
                if !open(cmd, line, a) {
                    self.say(&format!(
                        "{} does not go with what is already chosen",
                        label(a)
                    ));
                } else if !takes_value(a) {
                    line.add(a.get_id().as_str(), []);
                    self.echo(root, line);
                } else {
                    self.ask(root, line, ctx, a, false)?;
                }
            }
        }
        Ok(())
    }

    fn ask_if_free(
        &mut self,
        root: &Command,
        line: &mut Line,
        ctx: &mut Ctx,
        a: &Arg,
        required: bool,
    ) -> Result<(), Fail> {
        if open(line.command(root), line, a) {
            self.ask(root, line, ctx, a, required)?;
        }
        Ok(())
    }

    /// Asks for one argument and adds the answer, if any.
    fn ask(
        &mut self,
        root: &Command,
        line: &mut Line,
        ctx: &mut Ctx,
        a: &Arg,
        required: bool,
    ) -> Result<(), Fail> {
        let id = a.get_id().as_str().to_string();
        let question = label(a);
        let hint = help(a);
        if !takes_value(a) {
            if self
                .prompter
                .confirm(&format!("Add {question}?"), &hint, false)?
            {
                line.add(&id, []);
                self.echo(root, line);
            }
            return Ok(());
        }
        let default = a
            .get_default_values()
            .first()
            .map(|v| v.to_string_lossy().into_owned());
        let group = line.path.first().cloned().unwrap_or_default();
        let choices = chooser::find(&group, a)
            .and_then(|f| {
                f(&mut ChooseCtx {
                    ctx: &mut *ctx,
                    line,
                })
            })
            .filter(|c| !c.is_empty());
        let values: Vec<String> = match choices {
            Some(choices) => self.pick_from(
                a,
                &question,
                &hint,
                required,
                default.as_deref(),
                choices,
                true,
            )?,
            None if !a.get_possible_values().is_empty() => {
                let choices = a
                    .get_possible_values()
                    .iter()
                    .filter(|p| !p.is_hide_set())
                    .map(|p| chooser::Choice {
                        value: p.get_name().to_string(),
                        label: p.get_name().to_string(),
                        refused: None,
                    })
                    .collect();
                let picked = self.pick_from(
                    a,
                    &question,
                    &hint,
                    required,
                    default.as_deref(),
                    choices,
                    false,
                )?;
                // the default is what happens anyway
                picked
                    .into_iter()
                    .filter(|v| required || Some(v) != default.as_ref())
                    .collect()
            }
            None => self.type_values(a, &question, &hint, required, default.as_deref())?,
        };
        if !values.is_empty() {
            line.add(&id, values);
            self.echo(root, line);
        }
        Ok(())
    }

    /// A list of choices; `free` adds "type a value".
    #[allow(clippy::too_many_arguments)]
    fn pick_from(
        &mut self,
        a: &Arg,
        question: &str,
        hint: &str,
        required: bool,
        default: Option<&str>,
        choices: Vec<chooser::Choice>,
        free: bool,
    ) -> Result<Vec<String>, Fail> {
        let many = repeats(a);
        let skip = !many && !required && default.is_none();
        let mut items: Vec<Item> = vec![];
        if skip {
            items.push(Item::new(SKIP));
        }
        let first = items.len();
        items.extend(choices.iter().map(|c| Item {
            label: c.label.clone(),
            refused: c.refused.clone(),
        }));
        if free {
            items.push(Item::new(TYPE_A_VALUE));
        }
        let start = default
            .and_then(|d| choices.iter().position(|c| c.value == d))
            .map_or(0, |p| p + first);
        loop {
            let picked = if many {
                self.prompter.multi_select(question, hint, &items)?
            } else {
                vec![self.prompter.select(question, hint, &items, start)?]
            };
            if let Some(why) = picked.iter().find_map(|&i| items[i].refused.clone()) {
                self.say(&format!("not possible: {why}"));
                continue;
            }
            let mut out = vec![];
            for i in picked {
                if i < first {
                } else if let Some(c) = choices.get(i - first) {
                    out.push(c.value.clone());
                } else {
                    out.extend(self.type_values(a, question, hint, required, None)?);
                }
            }
            if required && out.is_empty() {
                self.say("this one is required");
                continue;
            }
            return Ok(out);
        }
    }

    fn type_values(
        &mut self,
        a: &Arg,
        question: &str,
        hint: &str,
        required: bool,
        default: Option<&str>,
    ) -> Result<Vec<String>, Fail> {
        let many = repeats(a);
        let is_path = a.get_value_hint().eq(&clap::ValueHint::AnyPath)
            || a.get_value_parser().type_id() == std::any::TypeId::of::<std::path::PathBuf>();
        let check = validate::validator(a);
        let mut help = hint.to_string();
        if let Some(d) = default {
            help.push_str(&format!(" (Enter keeps the default: {d})"));
        }
        let mut out: Vec<String> = vec![];
        loop {
            let q = match (many, out.is_empty()) {
                (true, false) => format!("{question} (another, Enter to finish)"),
                _ => question.to_string(),
            };
            let v = self.prompter.text(TextPrompt {
                question: &q,
                help: &help,
                validate: check.clone(),
                path: is_path,
            })?;
            if v.is_empty() {
                if required && out.is_empty() {
                    self.say("this one is required");
                    continue;
                }
                return Ok(out);
            }
            if let Err(e) = check(&v) {
                self.say(&e);
                continue;
            }
            out.push(v);
            if !many {
                return Ok(out);
            }
        }
    }

    /// Asks clap what is still missing (conditional requirements it does not expose up front).
    fn complete(&mut self, root: &Command, line: &mut Line, ctx: &mut Ctx) -> Result<(), Fail> {
        for _ in 0..8 {
            let argv = std::iter::once("perusal-cli".to_string()).chain(line.argv(root));
            let Err(e) = crate::app::root().try_get_matches_from(argv) else {
                return Ok(());
            };
            let text = e.render().to_string();
            let first = text.lines().next().unwrap_or("invalid command");
            let message = first.trim_start_matches("error: ").to_string();
            let missing: Vec<String> = match (e.kind(), e.get(ContextKind::InvalidArg)) {
                (ErrorKind::MissingRequiredArgument, Some(ContextValue::Strings(s))) => s.clone(),
                _ => return Err(CliError::invalid_input(message).into()),
            };
            let cmd = line.command(root);
            let wanted: Vec<&Arg> = cmd
                .get_arguments()
                .filter(|a| !line.has(a.get_id().as_str()) && missing.iter().any(|m| names(a, m)))
                .collect();
            if wanted.is_empty() {
                return Err(CliError::invalid_input(message).into());
            }
            for a in wanted {
                self.ask(root, line, ctx, a, true)?;
            }
        }
        Err(CliError::invalid_input("the command is still incomplete").into())
    }

    fn ready(&mut self, root: &Command, line: &Line, ctx: &mut Ctx) -> Result<Outcome, Fail> {
        let mut argv = line.argv(root);
        let shown = shell_line(&argv);
        self.say(&format!("\nCommand ready\n  $ {shown}"));
        if self.print {
            writeln!(self.out, "{shown}").map_err(CliError::from)?;
            return Ok(Outcome::Exit(0));
        }
        let mut confirms = false;
        if line.command(root).meta().posts_to_host && !line.has("dry_run") {
            match destination(ctx, line) {
                Destination::Host { place, user } => {
                    self.say(&format!("This posts to {place} as {user}."));
                    confirms = true;
                }
                Destination::Local => {
                    self.say("This is a local review: nothing is posted to a host.")
                }
                Destination::Unknown(why) => self.say(&format!(
                    "This posts to a host, but where or as whom cannot be told ({why}). The command asks again before posting."
                )),
            }
        }
        if !self.prompter.confirm("Run this command?", "", false)? {
            self.say("Not run.");
            return Ok(Outcome::Exit(0));
        }
        if let Err(e) = history::push(&ctx.data_dir(), &argv) {
            self.say(&format!("could not save the wizard history: {e}"));
        }
        // the yes above is the posting confirmation, given with the destination on screen
        if confirms && !line.has("yes") {
            let at = argv.iter().position(|a| a == "--").unwrap_or(argv.len());
            argv.insert(at, "--yes".into());
        }
        Ok(Outcome::Run(
            std::iter::once("perusal-cli".to_string())
                .chain(argv)
                .map(OsString::from)
                .collect(),
        ))
    }
}

fn destination(ctx: &mut Ctx, line: &Line) -> Destination {
    let flag = line.first("target").map(String::from);
    match opened::resolve_mr(ctx, flag.as_deref()) {
        Ok(mr) => {
            let bang = if mr.kind == perusal_providers::Kind::GitLab {
                "!"
            } else {
                "#"
            };
            let place = format!("{}/{} {bang}{}", mr.host, mr.project, mr.number);
            if ctx.g.offline {
                return Destination::Unknown(format!("{place}, offline"));
            }
            match perusal_session::threads::me(&mr) {
                Ok(user) => Destination::Host { place, user },
                Err(e) => Destination::Unknown(format!("{place}: {}", e.message())),
            }
        }
        Err(e)
            if e.code == Code::InvalidInput
                && opened::resolve_local(ctx, flag.as_deref()).is_ok() =>
        {
            Destination::Local
        }
        Err(e) => Destination::Unknown(e.message),
    }
}

/// The context choosers read with: the global options typed so far, and no output of its own.
fn context(root: &Command, line: &Line, tty: Tty) -> Result<Ctx, CliError> {
    let globals_only = Line {
        path: vec!["version".into()],
        values: line
            .values
            .iter()
            .filter(|(id, _)| {
                root.get_arguments()
                    .any(|a| a.is_global_set() && a.get_id().as_str() == id)
            })
            .cloned()
            .collect(),
    };
    let argv = std::iter::once("perusal-cli".to_string()).chain(globals_only.argv(root));
    let m = crate::app::root().try_get_matches_from(argv).map_err(|e| {
        CliError::invalid_input(e.render().to_string().lines().next().unwrap_or_default())
    })?;
    let (out, _, _) = crate::output::buffered(Options::default(), "wizard");
    Ok(Ctx::new(Globals::from_matches(&m), out, tty))
}

fn about(c: &Command) -> String {
    let s = c.get_about().map(|s| s.to_string()).unwrap_or_default();
    s.lines().next().unwrap_or_default().to_string()
}

/// Every command that runs, with its summary: what `commands --json` lists.
fn leaves(root: &Command) -> Vec<(Vec<String>, String)> {
    fn walk(c: &Command, path: &mut Vec<String>, out: &mut Vec<(Vec<String>, String)>) {
        for s in c.get_subcommands().filter(|s| !s.is_hide_set()) {
            path.push(s.get_name().to_string());
            let has_subs = s.get_subcommands().any(|x| !x.is_hide_set());
            if !has_subs || !s.is_subcommand_required_set() {
                out.push((path.clone(), about(s)));
            }
            walk(s, path, out);
            path.pop();
        }
    }
    let mut out = vec![];
    walk(root, &mut vec![], &mut out);
    out
}

fn value_name(a: &Arg) -> String {
    a.get_value_names()
        .and_then(|v| v.first())
        .map_or_else(|| a.get_id().as_str().to_uppercase(), |s| s.to_string())
}

fn label(a: &Arg) -> String {
    match a.get_long() {
        None => value_name(a),
        Some(l) if takes_value(a) => format!("--{l} <{}>", value_name(a)),
        Some(l) => format!("--{l}"),
    }
}

fn help(a: &Arg) -> String {
    a.get_help().map(|h| h.to_string()).unwrap_or_default()
}

/// Whether clap's "missing argument" text `m` means `a`.
fn names(a: &Arg, m: &str) -> bool {
    let first = m.split_whitespace().next().unwrap_or(m);
    match a.get_long() {
        Some(l) => first == format!("--{l}"),
        None => {
            m.contains(&format!("<{}>", value_name(a)))
                || m.contains(&format!("[{}]", value_name(a)))
        }
    }
}

/// Not answered yet, and nothing chosen excludes it.
fn open(cmd: &Command, line: &Line, a: &Arg) -> bool {
    let id = a.get_id();
    !line.has(id.as_str())
        && !cmd
            .get_arguments()
            .filter(|b| !b.is_global_set() && line.has(b.get_id().as_str()))
            .any(|b| {
                cmd.get_arg_conflicts_with(a)
                    .iter()
                    .any(|x| x.get_id() == b.get_id())
                    || cmd
                        .get_arg_conflicts_with(b)
                        .iter()
                        .any(|x| x.get_id() == id)
            })
}
