//! `perusal-cli config`: the desktop app's `settings.toml`, key by key. Keys, types and validation are `perusal_session::config`.
use crate::ctx::Ctx;
use crate::error::{CliError, CliResult};
use crate::meta::CommandMetaExt;
use crate::opened::session_err;
use crate::output::{Col, Paint, Row};
use crate::row;
use clap::{Arg, ArgAction, ArgMatches, Command};
use perusal_app::settings::Settings;
use perusal_session::config::{self, Key, Kind, KEYS, SECTIONS};
use serde_json::{json, Value};

/// Said after every change: a running app does not watch the file.
pub(crate) const RESTART: &str = "the desktop app shows it from its next start";

fn key_arg(help: &'static str) -> Arg {
    Arg::new("key").value_name("KEY").required(true).help(help)
}

pub fn command() -> Command {
    Command::new("config")
        .about("Read and change the settings the desktop app uses")
        .guide("config")
        .subcommand_required(true)
        .arg_required_else_help(true)
        .subcommand(
            Command::new("list")
                .about("Every setting with its value, default, type and whether only the window uses it")
                .arg(Arg::new("section").long("section").value_name("NAME").value_parser(SECTIONS).help("Only one section"))
                .arg(Arg::new("changed").long("changed").action(ArgAction::SetTrue).help("Only values that differ from the defaults")),
        )
        .subcommand(Command::new("get").about("Print one value").arg(key_arg("The setting, see `config list`")))
        .subcommand(
            Command::new("set")
                .about("Set a value (validated by type before saving)")
                .arg(key_arg("The setting, see `config list`"))
                .arg(Arg::new("value").value_name("VALUE").required(true).allow_hyphen_values(true).help("The new value; lists and objects take JSON")),
        )
        .subcommand(Command::new("unset").about("Put one setting back to its default").arg(key_arg("The setting to reset")))
        .subcommand(Command::new("path").about("Print the settings file, keymap, themes, prompts, data folder and database"))
        .subcommand(Command::new("reset").about("Reset every setting; hosts, tokens and reviews are kept").needs_yes())
}

pub fn run(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    match m.subcommand() {
        Some(("list", s)) => list(ctx, s),
        Some(("get", s)) => get(ctx, s),
        Some(("set", s)) => change(ctx, s, true),
        Some(("unset", s)) => change(ctx, s, false),
        Some(("path", _)) => path(ctx),
        Some(("reset", _)) => reset(ctx),
        _ => Err(CliError::invalid_input("config needs a subcommand")),
    }
}

/// The settings for reading: a file the app would ignore gives the defaults, with a warning.
pub(crate) fn read(ctx: &mut Ctx) -> Settings {
    perusal_session::try_load_settings().unwrap_or_else(|e| {
        ctx.out.warn("settings_unreadable", &e.to_string());
        perusal_session::load_settings()
    })
}

/// For commands that use settings without needing them all (hosts, agent): says when the defaults stand in.
pub(crate) fn warn_unreadable(ctx: &mut Ctx) {
    read(ctx);
}

/// Applies `change` to the settings on disk and saves the result (nothing is saved with `--dry-run`). A file that does not load
/// is refused and left as it is. Returns the settings before and after, and what `change` returned.
pub(crate) fn edit<T>(
    ctx: &Ctx,
    change: impl FnOnce(&mut Settings) -> perusal_session::Result<T>,
) -> CliResult<(Settings, Settings, T)> {
    if ctx.g.dry_run {
        let old = perusal_session::try_load_settings().map_err(session_err)?;
        let mut new = old.clone();
        let out = change(&mut new).map_err(session_err)?;
        return Ok((old, new, out));
    }
    let mut old = Settings::default();
    let (new, out) = perusal_session::update_settings(|s| {
        old = s.clone();
        change(s)
    })
    .map_err(session_err)?;
    Ok((old, new, out))
}

fn text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => "none".into(),
        other => other.to_string(),
    }
}

/// Long lists do not fit a table cell; `get` prints them in full.
fn cell(key: &Key, v: &Value) -> Value {
    let many = |n: usize| Value::String(format!("{n} entries"));
    match (key.kind, v) {
        (Kind::Hosts | Kind::Rules, Value::Array(a)) => many(a.len()),
        (Kind::Events | Kind::ClientIds, Value::Object(o)) => many(o.len()),
        (Kind::Controls, Value::Array(a)) => Value::String(
            a.iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(","),
        ),
        _ => Value::String(text(v)),
    }
}

fn entry(s: &Settings, d: &Settings, key: &Key) -> CliResult<Row> {
    let value = config::value(s, key.name).map_err(session_err)?;
    let default = config::value(d, key.name).map_err(session_err)?;
    Ok(row! {
        "key" => key.name, "section" => key.section, "value" => value, "default" => default,
        "type" => key.kind.name(), "choices" => key.kind.choices(), "gui_only" => key.gui_only, "doc" => key.doc,
    })
}

fn list(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    let s = read(ctx);
    let d = Settings::default();
    let section = m.get_one::<String>("section");
    let changed = m.get_flag("changed");
    let mut rows = vec![];
    for key in KEYS {
        if section.is_some_and(|x| x != key.section) {
            continue;
        }
        let mut r = entry(&s, &d, key)?;
        if changed && r["value"] == r["default"] {
            continue;
        }
        if !ctx.out.is_json() {
            for f in ["value", "default"] {
                let short = cell(key, &r[f]);
                r.insert(f.into(), short);
            }
        }
        rows.push(r);
    }
    fn dim_no(v: &str) -> Paint {
        if v == "no" {
            Paint::Dim
        } else {
            Paint::Plain
        }
    }
    ctx.out.rows(
        vec![
            Col::new("section", "SECTION"),
            Col::new("key", "KEY"),
            Col::new("value", "VALUE"),
            Col::new("default", "DEFAULT"),
            Col::new("type", "TYPE"),
            Col::new("gui_only", "GUI-ONLY").paint(dim_no),
        ],
        rows,
    );
    ctx.out.hint("perusal-cli config get <KEY>");
    Ok(())
}

fn get(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    let key = config::key(m.get_one::<String>("key").expect("required")).map_err(session_err)?;
    let s = read(ctx);
    let r = entry(&s, &Settings::default(), key)?;
    let human = text(&r["value"]);
    ctx.out.doc(
        Value::Object(r),
        if human.is_empty() { "\n".into() } else { human },
    );
    Ok(())
}

fn change(ctx: &mut Ctx, m: &ArgMatches, set: bool) -> CliResult {
    let name = m.get_one::<String>("key").expect("required");
    let key = config::key(name).map_err(session_err)?;
    let (old, new, ()) = edit(ctx, |s| {
        *s = if set {
            config::set(s, name, m.get_one::<String>("value").expect("required"))?
        } else {
            config::unset(s, name)?
        };
        Ok(())
    })?;
    let changed = new != old;
    let (was, now) = (
        config::value(&old, name).map_err(session_err)?,
        config::value(&new, name).map_err(session_err)?,
    );
    if name == "vim_keys" && changed {
        if let Err(e) = perusal_session::keys::load(new.vim_keys) {
            ctx.out.warn("keymap_conflict", &e.to_string());
        }
    }
    let shown = |v: &Value| text(&cell(key, v));
    let human = match (changed, ctx.g.dry_run) {
        (false, _) => format!("{name} is already {}", shown(&now)),
        (true, true) => format!(
            "dry run: would set {name} to {} (now {})",
            shown(&now),
            shown(&was)
        ),
        (true, false) => format!("{name} = {} (was {}); {RESTART}", shown(&now), shown(&was)),
    };
    ctx.out.doc(
        json!({"key": name, "value": now, "previous": was, "changed": changed, "gui_only": key.gui_only, "dry_run": ctx.g.dry_run}),
        human,
    );
    Ok(())
}

fn path(ctx: &mut Ctx) -> CliResult {
    let p = |x: std::path::PathBuf| x.display().to_string();
    let entries = [
        ("settings", p(perusal_session::settings_path())),
        ("keymap", p(perusal_session::keymap_path())),
        ("themes", p(perusal_session::themes_dir())),
        ("prompts", p(perusal_session::prompts_dir())),
        ("data", p(ctx.data_dir())),
        ("database", p(ctx.db_path())),
    ];
    let human: String = entries
        .iter()
        .map(|(k, v)| format!("{k:<9} {v}\n"))
        .collect();
    let data: Row = entries
        .iter()
        .map(|(k, v)| (k.to_string(), json!(v)))
        .collect();
    ctx.out.doc(Value::Object(data), human);
    Ok(())
}

fn reset(ctx: &mut Ctx) -> CliResult {
    let old = perusal_session::try_load_settings().map_err(session_err)?;
    let new = config::reset(&old);
    let keys = config::changed_keys(&old, &new).map_err(session_err)?;
    let list = keys.join(", ");
    let human = if keys.is_empty() {
        "every setting is already at its default".to_string()
    } else if ctx.g.dry_run {
        format!("dry run: would reset {list}")
    } else {
        ctx.confirm(&format!(
            "Reset {} setting(s) to their defaults ({list})",
            keys.len()
        ))?;
        edit(ctx, |s| {
            *s = config::reset(s);
            Ok(())
        })?;
        format!("reset {list}; {RESTART}")
    };
    ctx.out.doc(
        json!({"reset": keys, "kept": config::KEPT_BY_RESET, "dry_run": ctx.g.dry_run}),
        human,
    );
    Ok(())
}
