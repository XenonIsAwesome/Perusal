//! `perusal-cli controls`: the review-screen buttons the user may hide (Settings, Interface, Customize in the app).
use crate::cmds::config::{edit, read, RESTART};
use crate::ctx::Ctx;
use crate::error::{CliError, CliResult};
use crate::meta::CommandMetaExt;
use crate::opened::session_err;
use crate::output::{Col, Paint};
use crate::row;
use clap::{Arg, ArgAction, ArgMatches, Command};
use perusal_app::controls::{self, CONTROLS};
use perusal_session::config;
use serde_json::json;

fn ids_arg() -> Arg {
    Arg::new("id")
        .value_name("ID")
        .required(true)
        .num_args(1..)
        .help("Ids from `controls list`")
}

pub fn command() -> Command {
    Command::new("controls")
        .about("Hide and show review-screen buttons")
        .guide("config")
        .subcommand_required(true)
        .arg_required_else_help(true)
        .subcommand(
            Command::new("list")
                .about("Buttons that can be hidden, with their zone and whether they are hidden")
                .arg(
                    Arg::new("ai")
                        .long("ai")
                        .action(ArgAction::SetTrue)
                        .help("Only the AI buttons"),
                ),
        )
        .subcommand(
            Command::new("hide")
                .about("Hide buttons (Settings and Home cannot be hidden)")
                .arg(ids_arg()),
        )
        .subcommand(
            Command::new("show")
                .about("Show buttons again")
                .arg(ids_arg()),
        )
        .subcommand(Command::new("reset").about("Show every button"))
}

pub fn run(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    match m.subcommand() {
        Some(("list", s)) => list(ctx, s.get_flag("ai")),
        Some(("hide", s)) => change(ctx, ids(s), true),
        Some(("show", s)) => change(ctx, ids(s), false),
        Some(("reset", _)) => {
            let all = perusal_session::try_load_settings()
                .map_err(session_err)?
                .hidden_controls;
            change(ctx, all, false)
        }
        _ => Err(CliError::invalid_input("controls needs a subcommand")),
    }
}

fn ids(m: &ArgMatches) -> Vec<String> {
    m.get_many::<String>("id")
        .expect("required")
        .cloned()
        .collect()
}

fn list(ctx: &mut Ctx, only_ai: bool) -> CliResult {
    let s = read(ctx);
    let rows = CONTROLS
        .iter()
        .filter(|c| !only_ai || controls::is_ai(c.id))
        .map(|c| {
            // the app also hides the AI buttons while AI features are off
            row! {
                "id" => c.id, "zone" => format!("{:?}", c.zone), "label" => c.label, "ai" => controls::is_ai(c.id),
                "hidden" => s.hidden(c.id), "hidden_by_user" => s.hidden_controls.iter().any(|h| h == c.id),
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
            Col::new("id", "ID"),
            Col::new("zone", "ZONE"),
            Col::new("hidden", "HIDDEN").paint(flag),
            Col::new("ai", "AI").paint(flag),
            Col::new("label", "LABEL"),
        ],
        rows,
    );
    Ok(())
}

fn change(ctx: &mut Ctx, ids: Vec<String>, hide: bool) -> CliResult {
    let (_, s, changed) = edit(ctx, |s| config::set_hidden(s, &ids, hide))?;
    let word = if hide { "hidden" } else { "shown" };
    let human = if changed.is_empty() {
        format!("nothing to change: already {word}")
    } else if ctx.g.dry_run {
        format!("dry run: would have {word}: {}", changed.join(", "))
    } else {
        format!("{word}: {}; {RESTART}", changed.join(", "))
    };
    ctx.out.doc(
        json!({"changed": changed, "hidden_controls": s.hidden_controls, "dry_run": ctx.g.dry_run}),
        human,
    );
    Ok(())
}
