//! `perusal-cli theme`: built-in and custom themes (`perusal_session::themes`).
use crate::cmds::config::{edit, read, RESTART};
use crate::ctx::Ctx;
use crate::error::{CliError, CliResult};
use crate::meta::CommandMetaExt;
use crate::opened::session_err;
use crate::output::{Col, Paint};
use crate::row;
use clap::{Arg, ArgMatches, Command};
use perusal_session::themes;
use serde_json::json;
use std::path::PathBuf;

pub fn command() -> Command {
    Command::new("theme")
        .about("List, check and choose themes")
        .guide("config")
        .subcommand_required(true)
        .arg_required_else_help(true)
        .subcommand(Command::new("list").about("Built-in and custom themes, and whether each file is valid"))
        .subcommand(
            Command::new("check")
                .about("Validate a theme file; every message says what to change (exit 2 when invalid)")
                .arg(Arg::new("file").value_name("FILE").required(true).value_parser(clap::value_parser!(PathBuf)).help("A theme .toml file")),
        )
        .subcommand(Command::new("path").about("Print the themes folder"))
        .subcommand(Command::new("docs").about("Write (if missing) and print the AGENTS.md that explains how to make a theme"))
        .subcommand(
            Command::new("use")
                .about("Choose the theme")
                .arg(Arg::new("name").value_name("NAME").required(true).help("A name from `theme list`")),
        )
}

pub fn run(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    match m.subcommand() {
        Some(("list", _)) => list(ctx),
        Some(("check", s)) => check(ctx, s),
        Some(("path", _)) => {
            let dir = perusal_session::themes_dir().display().to_string();
            ctx.out.doc(json!({"path": dir}), dir.clone());
            Ok(())
        }
        Some(("docs", _)) => docs(ctx),
        Some(("use", s)) => choose(ctx, s),
        _ => Err(CliError::invalid_input("theme needs a subcommand")),
    }
}

fn list(ctx: &mut Ctx) -> CliResult {
    let s = read(ctx);
    let rows = themes::list()
        .into_iter()
        .map(|t| {
            let current = if s.follow_os {
                [&s.theme_light, &s.theme_dark].contains(&&t.name)
            } else {
                s.theme == t.name
            };
            row! {
                "name" => t.name, "source" => if t.builtin { "built-in" } else { "custom" },
                "current" => current && t.errors.is_empty(), "valid" => t.errors.is_empty(), "errors" => t.errors,
            }
        })
        .collect();
    fn flag(v: &str) -> Paint {
        if v == "no" {
            Paint::Dim
        } else {
            Paint::Plain
        }
    }
    ctx.out.rows(
        vec![
            Col::new("name", "NAME"),
            Col::new("source", "SOURCE"),
            Col::new("current", "CURRENT").paint(flag),
            Col::new("valid", "VALID").paint(flag),
        ],
        rows,
    );
    ctx.out.hint("perusal-cli theme check <FILE>");
    Ok(())
}

fn check(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    let file = m.get_one::<PathBuf>("file").expect("required");
    let errors = themes::check(file).map_err(session_err)?;
    let shown = file.display().to_string();
    if !errors.is_empty() {
        let lines = errors
            .iter()
            .map(|e| format!("\n  {e}"))
            .collect::<String>();
        return Err(
            CliError::invalid_input(format!("{shown} is not a valid theme:{lines}"))
                .item(json!({"file": shown, "errors": errors}))
                .hint("fix every message and check again; `perusal-cli theme docs` has the format"),
        );
    }
    ctx.out.doc(
        json!({"file": shown, "valid": true, "errors": []}),
        format!("{shown}: ok"),
    );
    Ok(())
}

fn docs(ctx: &mut Ctx) -> CliResult {
    let file = perusal_session::themes_dir().join("AGENTS.md");
    let text = if ctx.g.dry_run {
        std::fs::read_to_string(&file).unwrap_or_else(|_| themes::DOCS.to_string())
    } else {
        perusal_session::ensure_theme_docs();
        std::fs::read_to_string(&file)?
    };
    ctx.out.doc(
        json!({"path": file.display().to_string(), "text": text}),
        text.clone(),
    );
    Ok(())
}

fn choose(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    let name = m.get_one::<String>("name").expect("required");
    themes::require_usable(name).map_err(session_err)?;
    let (_, s, was) = edit(ctx, |s| Ok(std::mem::replace(&mut s.theme, name.clone())))?;
    if s.follow_os {
        ctx.out.warn(
            "follow_os",
            "follow_os is on, so the app uses theme_light and theme_dark instead (perusal-cli config set follow_os false)",
        );
    }
    let human = if ctx.g.dry_run {
        format!("dry run: would use the theme {name} (now {was})")
    } else {
        format!("theme = {name} (was {was}); {RESTART}")
    };
    ctx.out.doc(
        json!({"theme": name, "previous": was, "dry_run": ctx.g.dry_run}),
        human,
    );
    Ok(())
}
