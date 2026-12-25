//! `perusal-cli watch`: one line per change of a request, and a desktop notification where `notify` asks for one. The logic is
//! `perusal_session::watch`.
use super::ci::{interval_arg, target_arg};
use crate::ctx::Ctx;
use crate::error::{CliError, CliResult, Code};
use crate::meta::CommandMetaExt;
use crate::opened::{resolve_mr, session_err};
use crate::output::Format;
use clap::builder::PossibleValuesParser;
use clap::{Arg, ArgAction, ArgMatches, Command};
use perusal_session::watch::{self, Event, WatchOptions, EVENTS};
use serde_json::{json, Value};
use std::time::Duration;

const EXITS: &[i32] = &[0, 1, 2, 3, 4, 5, 10];
/// Without `--interval` and `PERUSAL_POLL_SECS`.
const INTERVAL: Duration = Duration::from_secs(30);

pub fn command() -> Command {
    Command::new("watch")
        .about("Poll a request and print one event per change")
        .guide("ci")
        .exit_codes(EXITS)
        .arg(target_arg())
        .arg(interval_arg(
            "Seconds between polls. Default: PERUSAL_POLL_SECS, else 30",
        ))
        .arg(
            Arg::new("until")
                .long("until")
                .value_name("EVENT")
                .value_parser(PossibleValuesParser::new(EVENTS))
                .help("Exit once this event is seen: 0, or 10 for ci_failed"),
        )
        .arg(
            Arg::new("once")
                .long("once")
                .action(ArgAction::SetTrue)
                .help(
                    "Poll once, report what changed since the last watch of this request, and exit",
                ),
        )
}

/// The session's failures as CLI errors, and the CLI's own (printing) passed through.
struct WatchError(CliError);
impl From<perusal_session::Error> for WatchError {
    fn from(e: perusal_session::Error) -> Self {
        WatchError(session_err(e))
    }
}

pub fn run(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    let mr = resolve_mr(ctx, m.get_one::<String>("target").map(String::as_str))?;
    ctx.require_network("watch")?;
    let o = WatchOptions {
        interval: m
            .get_one::<Duration>("interval")
            .copied()
            .or_else(perusal_session::ci::poll_secs_env)
            .unwrap_or(INTERVAL),
        once: m.get_flag("once"),
        until: m.get_one::<String>("until").cloned(),
    };
    let state = ctx.db_path().with_file_name("cli_watch_state.json");
    let name = format!(
        "{}{}{}",
        mr.project,
        if mr.kind == perusal_providers::Kind::GitHub {
            "#"
        } else {
            "!"
        },
        mr.number
    );
    if !o.once {
        ctx.out.progress(&format!(
            "watching {name} every {}s. Ctrl+C to stop.",
            o.interval.as_secs()
        ));
    }
    // says so once if the file cannot be read; it is read again for each event, so `notify set` reaches a running watch
    crate::cmds::config::read(ctx);
    let dry_run = ctx.g.dry_run;
    let mut unsent: Option<String> = None;
    let mut seen_events: Vec<Value> = vec![];
    let quiet = ctx.g.quiet;
    let mut baseline = false;
    let result = watch::watch(
        &mr,
        &state,
        &o,
        |_| baseline = true,
        |e: &Event| -> Result<(), WatchError> {
            seen_events.push(e.to_json());
            let time = e.at.get(11..19).unwrap_or(&e.at);
            ctx.out
                .event(e.to_json(), &format!("{time}  {name}  {}", e.text))
                .map_err(WatchError)?;
            // after printing, and never fatal: the watch is still useful where nothing can show a notification
            if !dry_run && watch::notifies(e, &perusal_session::load_settings()) {
                if let Err(err) = perusal_session::send_notification(&name, &e.text) {
                    if unsent.is_none() {
                        ctx.out
                            .progress(&format!("cannot send desktop notifications: {err}"));
                        unsent = Some(err.to_string());
                    }
                }
            }
            Ok(())
        },
    );
    if baseline && o.once && !quiet {
        ctx.out
            .progress("nothing to compare with yet: this state is now the starting point");
    }
    if let Some(err) = &unsent {
        ctx.out.warn("notification_failed", err);
    }
    let end = result.map_err(|e| e.0)?;
    if ctx.out.opts.format == Format::Json && end.events == 0 {
        ctx.out.doc(json!([]), "");
    }
    if end.matched && o.until.as_deref() == Some("ci_failed") {
        return Err(
            CliError::new(Code::CiFailed, "checks failed or were canceled")
                .item(json!({"events": seen_events})),
        );
    }
    Ok(())
}
