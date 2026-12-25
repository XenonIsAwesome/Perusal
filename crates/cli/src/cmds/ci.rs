//! `perusal-cli ci`: the pipeline or checks of a request, and waiting for them. The logic is `perusal_session::ci`.
use crate::ctx::Ctx;
use crate::error::{CliError, CliResult, Code};
use crate::meta::CommandMetaExt;
use crate::opened::{resolve_mr, session_err};
use crate::output::Format;
use clap::{Arg, ArgMatches, Command};
use perusal_session::ci::{self, state_word, Outcome, Status, WaitOptions};
use serde_json::{json, Value};
use std::time::Duration;

/// Exit codes of the commands that read from a host.
pub const READ_EXITS: &[i32] = &[0, 1, 2, 3, 4, 5];
const WAIT_EXITS: &[i32] = &[0, 1, 2, 3, 4, 5, 10, 11];

pub fn target_arg() -> Arg {
    Arg::new("target")
        .value_name("TARGET")
        .help("A request: URL, github.com/o/r#12, git.acme.dev/g/p!9, or a saved review (#14). Default: the current review")
}

/// `--interval`: a duration of at least 100 ms.
pub fn interval_arg(help: &'static str) -> Arg {
    Arg::new("interval")
        .long("interval")
        .value_name("S")
        .value_parser(|s: &str| {
            ci::parse_duration(s).and_then(|d| {
                if d >= Duration::from_millis(100) {
                    Ok(d)
                } else {
                    Err("the interval is too short".into())
                }
            })
        })
        .help(help)
}

pub fn command() -> Command {
    Command::new("ci")
        .about("CI status of the request, and waiting for it")
        .subcommand_required(true)
        .guide("ci")
        .subcommand(
            Command::new("status")
                .about("The state of the pipeline or checks of the request's head, its jobs and the page address")
                .exit_codes(READ_EXITS)
                .arg(target_arg()),
        )
        .subcommand(
            Command::new("wait")
                .about("Block until CI finishes: exit 0 success, 10 failed or canceled, 11 timed out")
                .exit_codes(WAIT_EXITS)
                .arg(target_arg())
                .arg(interval_arg("Seconds between polls. Default: PERUSAL_POLL_SECS, else 15 while running and 60 otherwise"))
                .arg(
                    Arg::new("timeout")
                        .long("timeout")
                        .value_name("S")
                        .default_value("60m")
                        .value_parser(ci::parse_duration)
                        .help("Give up after this long: seconds, or 30s, 20m, 1h"),
                ),
        )
}

pub fn run(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    let (name, s) = m.subcommand().expect("subcommand_required");
    let mr = resolve_mr(ctx, s.get_one::<String>("target").map(String::as_str))?;
    ctx.require_network(&format!("ci {name}"))?;
    match name {
        "status" => {
            let st = ci::status(&mr).map_err(session_err)?;
            warn_unreadable(ctx, &st);
            let human = human(ctx, &st);
            ctx.out.doc(data(&st), human);
            Ok(())
        }
        _ => wait(ctx, s, &mr),
    }
}

fn data(s: &Status) -> Value {
    let jobs: Vec<Value> = s
        .jobs
        .iter()
        .map(|j| json!({"name": j.name, "state": state_word(&j.state), "detail": j.detail, "group": j.group, "url": j.url}))
        .collect();
    json!({
        "url": s.url, "ci_url": s.ci_url, "head": s.head, "request_state": s.request_state,
        "state": state_word(&s.state), "finished": s.finished, "jobs": jobs, "unreadable": s.unreadable,
    })
}

fn human(ctx: &Ctx, s: &Status) -> String {
    let style = ctx.out.style();
    let paint = |word: &str| match word {
        "success" => style.green(word),
        "failed" | "canceled" => style.red(word),
        "none" => style.dim(word),
        _ => style.yellow(word),
    };
    let mut out = format!(
        "checks {}  head {}  {}",
        paint(state_word(&s.state)),
        s.head.chars().take(7).collect::<String>(),
        s.ci_url
    );
    let width = s
        .jobs
        .iter()
        .map(|j| j.name.chars().count())
        .max()
        .unwrap_or(0);
    for j in &s.jobs {
        let word = state_word(&j.state);
        // the colour codes would count as width, so pad first
        let shown = paint(word) + &" ".repeat(8usize.saturating_sub(word.len()));
        out.push_str(&format!("\n  {shown}  {:width$}  {}", j.name, j.url));
    }
    out
}

fn warn_unreadable(ctx: &mut Ctx, s: &Status) {
    if !s.unreadable.is_empty() {
        ctx.out.warn(
            "ci_incomplete",
            &format!(
                "the token may not read the {}, so results may be missing",
                s.unreadable.join(" and the ")
            ),
        );
    }
}

fn wait(ctx: &mut Ctx, m: &ArgMatches, mr: &perusal_providers::MrRef) -> CliResult {
    let o = WaitOptions {
        interval: m
            .get_one::<Duration>("interval")
            .copied()
            .or_else(ci::poll_secs_env),
        timeout: *m.get_one::<Duration>("timeout").expect("has a default"),
    };
    let stream = ctx.out.opts.format == Format::Jsonl;
    let started = std::time::Instant::now();
    let now = || perusal_session::watch::rfc3339(std::time::SystemTime::now());
    let (outcome, st) = ci::wait(mr, &o, |s| -> Result<(), WaitError> {
        let word = state_word(&s.state);
        ctx.out.progress(&format!("checks {word}: {} of {} done", s.done_jobs(), s.jobs.len()));
        if stream {
            let ev = json!({"event": "ci_state", "url": s.url, "at": now(), "state": word, "head": s.head,
                "done": s.done_jobs(), "total": s.jobs.len()});
            ctx.out.event(ev, "").map_err(WaitError)?;
        }
        Ok(())
    })
    .map_err(|e| e.0)?;
    warn_unreadable(ctx, &st);
    let word = state_word(&st.state);
    if stream {
        let ev = json!({"event": "ci_finished", "url": st.url, "at": now(), "state": word, "head": st.head,
            "timed_out": outcome == Outcome::TimedOut, "failed_jobs": st.failed_jobs(), "ci_url": st.ci_url});
        ctx.out.event(ev, "")?;
    }
    let failed = st.failed_jobs();
    let jobs = if failed.is_empty() {
        String::new()
    } else {
        format!(" ({})", failed.join(", "))
    };
    let error = match outcome {
        Outcome::Success => {
            if !stream {
                let human = format!(
                    "{} checks passed after {}s  {}",
                    ctx.out.style().green("✓"),
                    started.elapsed().as_secs(),
                    st.ci_url
                );
                ctx.out.doc(data(&st), human);
            }
            return Ok(());
        }
        Outcome::Failed => CliError::new(Code::CiFailed, format!("checks failed{jobs}")),
        Outcome::Canceled => CliError::new(Code::CiFailed, "checks were canceled"),
        Outcome::Incomplete => CliError::new(
            Code::AuthRequired,
            format!(
                "the visible checks passed, but the token may not read the {}",
                st.unreadable.join(" and the ")
            ),
        ),
        Outcome::TimedOut => {
            let why = if st.state == perusal_providers::Ci::None {
                "no checks appeared".to_string()
            } else {
                format!("checks still {word}")
            };
            CliError::new(
                Code::Timeout,
                format!("gave up after {}s: {why}", o.timeout.as_secs()),
            )
        }
    };
    Err(error.hint(format!("open {}", st.ci_url)).item(data(&st)))
}

/// The session's failures as CLI errors, and the CLI's own (printing) passed through.
struct WaitError(CliError);
impl From<perusal_session::Error> for WaitError {
    fn from(e: perusal_session::Error) -> Self {
        WaitError(session_err(e))
    }
}
