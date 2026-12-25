//! `perusal-cli notify`: which events raise a desktop notification. The desktop app and `watch` send them; `test` sends one from here.
use crate::cmds::config::{edit, read, RESTART};
use crate::ctx::Ctx;
use crate::error::{CliError, CliResult};
use crate::meta::CommandMetaExt;
use crate::opened::session_err;
use crate::output::{Col, Paint};
use crate::row;
use clap::{Arg, ArgMatches, Command};
use perusal_app::events::DESKTOP_EVENTS;
use perusal_session::config;
use serde_json::json;

pub fn command() -> Command {
    Command::new("notify")
        .about("Choose which events send desktop notifications")
        .guide("config")
        .subcommand_required(true)
        .arg_required_else_help(true)
        .subcommand(Command::new("list").about("Events and whether each one notifies"))
        .subcommand(
            Command::new("set")
                .about("Turn one event on or off; the event `all` is the master switch")
                .arg(
                    Arg::new("event")
                        .value_name("EVENT")
                        .required(true)
                        .help("An event from `notify list`, or all"),
                )
                .arg(
                    Arg::new("state")
                        .value_name("on|off")
                        .required(true)
                        .value_parser(["on", "off"]),
                ),
        )
        .subcommand(Command::new("test").about("Send a test notification"))
}

pub fn run(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    match m.subcommand() {
        Some(("list", _)) => list(ctx),
        Some(("set", s)) => set(ctx, s),
        Some(("test", _)) => test(ctx),
        _ => Err(CliError::invalid_input("notify needs a subcommand")),
    }
}

fn list(ctx: &mut Ctx) -> CliResult {
    let s = read(ctx);
    let mut rows = vec![row! {
        "event" => "all", "on" => s.desktop_notifications, "set" => s.desktop_notifications,
        "label" => "Master switch", "description" => "Desktop notifications at all",
    }];
    rows.extend(DESKTOP_EVENTS.iter().map(|(key, label, description)| {
        row! {
            "event" => key, "on" => s.desktop_event_on(key), "set" => s.desktop_events.get(*key).copied().unwrap_or(true),
            "label" => label, "description" => description,
        }
    }));
    fn flag(v: &str) -> Paint {
        if v == "no" {
            Paint::Dim
        } else {
            Paint::Plain
        }
    }
    ctx.out.rows(
        vec![
            Col::new("event", "EVENT"),
            Col::new("on", "NOTIFIES").paint(flag),
            Col::new("set", "OWN SETTING").paint(flag),
            Col::new("description", "WHEN"),
        ],
        rows,
    );
    Ok(())
}

fn set(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    let event = m.get_one::<String>("event").expect("required");
    let on = m.get_one::<String>("state").expect("required") == "on";
    let (_, s, changed) = edit(ctx, |s| config::set_event(s, event, on))?;
    if on && !s.desktop_notifications {
        ctx.out.warn(
            "notifications_off",
            "the master switch is off (perusal-cli notify set all on)",
        );
    }
    let word = if on { "on" } else { "off" };
    let human = match (changed, ctx.g.dry_run) {
        (false, _) => format!("{event} was already {word}"),
        (true, true) => format!("dry run: would turn {event} {word}"),
        (true, false) => format!("{event} is {word}; {RESTART}"),
    };
    ctx.out.doc(
        json!({"event": event, "on": on, "changed": changed, "dry_run": ctx.g.dry_run}),
        human,
    );
    Ok(())
}

fn test(ctx: &mut Ctx) -> CliResult {
    let s = read(ctx);
    if !s.desktop_notifications {
        ctx.out.warn(
            "notifications_off",
            "the master switch is off, so the app sends none",
        );
    }
    if ctx.g.dry_run {
        ctx.out.doc(
            json!({"sent": false, "dry_run": true}),
            "dry run: would send a test notification",
        );
        return Ok(());
    }
    perusal_session::send_notification("Test", "Notifications from Perusal work.")
        .map_err(|e| session_err(e).hint("on Linux install notify-send (libnotify)"))?;
    ctx.out.doc(
        json!({"sent": true, "dry_run": false}),
        "sent a test notification",
    );
    Ok(())
}
