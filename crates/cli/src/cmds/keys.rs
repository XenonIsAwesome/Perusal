//! `perusal-cli keys`: the keymap (`keymap.toml`), with the rules of the app's Keyboard tab (`perusal_session::keys`).
use crate::cmds::config::{read, RESTART};
use crate::ctx::Ctx;
use crate::error::{CliError, CliResult};
use crate::meta::CommandMetaExt;
use crate::opened::session_err;
use crate::output::{Col, Paint};
use crate::row;
use clap::{Arg, ArgMatches, Command};
use perusal_app::keymap::ACTIONS;
use perusal_session::keys;
use serde_json::json;

pub fn command() -> Command {
    Command::new("keys")
        .about("Show and rebind keyboard shortcuts")
        .guide("config")
        .subcommand_required(true)
        .arg_required_else_help(true)
        .subcommand(Command::new("list").about("Actions with their key, default and whether you changed it"))
        .subcommand(
            Command::new("set")
                .about("Bind a key to an action; reserved and taken keys are refused")
                .arg(Arg::new("action").value_name("ACTION").required(true).help("An action from `keys list`"))
                .arg(Arg::new("key").value_name("KEY").required(true).allow_hyphen_values(true).help("Such as m, N, Enter, F4 or Ctrl+Shift+p")),
        )
        .subcommand(
            Command::new("reset")
                .about("Put one action, or all of them, back on the default key")
                .arg(Arg::new("action").value_name("ACTION").help("Default: every action")),
        )
}

pub fn run(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    match m.subcommand() {
        Some(("list", _)) => list(ctx),
        Some(("set", s)) => set(ctx, s),
        Some(("reset", s)) => reset(ctx, s),
        _ => Err(CliError::invalid_input("keys needs a subcommand")),
    }
}

fn list(ctx: &mut Ctx) -> CliResult {
    let vim = read(ctx).vim_keys;
    let base = keys::base(vim);
    let map = keys::load(vim).unwrap_or_else(|e| {
        ctx.out.warn("keymap_unreadable", &e.to_string());
        base.clone()
    });
    let rows = ACTIONS
        .iter()
        .map(|(action, _, label)| {
            row! {"action" => action, "key" => map[*action], "default" => base[*action], "custom" => map[*action] != base[*action], "label" => label}
        })
        .collect();
    fn dim_no(v: &str) -> Paint {
        if v == "no" {
            Paint::Dim
        } else {
            Paint::Plain
        }
    }
    ctx.out.rows(
        vec![
            Col::new("action", "ACTION"),
            Col::new("key", "KEY"),
            Col::new("default", "DEFAULT"),
            Col::new("custom", "CHANGED").paint(dim_no),
            Col::new("label", "WHAT IT DOES"),
        ],
        rows,
    );
    Ok(())
}

fn set(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    let action = m.get_one::<String>("action").expect("required");
    let vim = read(ctx).vim_keys;
    keys::check_action(action).map_err(session_err)?;
    let mut map = keys::load(vim).map_err(session_err)?;
    let was = map[action.as_str()].clone();
    let key = keys::bind(&mut map, action, m.get_one::<String>("key").expect("required")).map_err(session_err)?;
    if !ctx.g.dry_run {
        keys::save(&map, vim).map_err(session_err)?;
    }
    let human = if ctx.g.dry_run {
        format!("dry run: would bind {key} to {action} (now {was})")
    } else {
        format!("{action} = {key} (was {was}); {RESTART}")
    };
    ctx.out.doc(json!({"action": action, "key": key, "previous": was, "dry_run": ctx.g.dry_run}), human);
    Ok(())
}

fn reset(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    let vim = read(ctx).vim_keys;
    let dry = ctx.g.dry_run;
    let Some(action) = m.get_one::<String>("action") else {
        if !dry {
            keys::reset_all().map_err(session_err)?;
        }
        let human = if dry { "dry run: would reset every key".to_string() } else { format!("every key is back on its default; {RESTART}") };
        ctx.out.doc(json!({"reset": "all", "dry_run": dry}), human);
        return Ok(());
    };
    keys::check_action(action).map_err(session_err)?;
    let mut map = keys::load(vim).map_err(session_err)?;
    let key = keys::restore(&mut map, action, vim).map_err(session_err)?;
    if !dry {
        keys::save(&map, vim).map_err(session_err)?;
    }
    let human = if dry { format!("dry run: would put {action} back on {key}") } else { format!("{action} = {key}; {RESTART}") };
    ctx.out.doc(json!({"reset": action, "key": key, "dry_run": dry}), human);
    Ok(())
}
