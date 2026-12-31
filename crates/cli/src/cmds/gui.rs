//! `perusal-cli gui`: hand a review over to the desktop app. A running window is told over its socket (the one a second launch of the
//! app uses); otherwise the app is started. `refresh` tells it that the shared database changed.
use crate::ctx::Ctx;
use crate::error::{CliError, CliResult};
use crate::meta::CommandMetaExt;
use crate::opened::{self, session_err, Opening};
use clap::{Arg, ArgMatches, Command};
use perusal_app::deeplink::{self, Message};
use perusal_session::local;
use serde_json::json;
use std::path::PathBuf;

pub fn command() -> Command {
    Command::new("gui")
        .about("Hand a review over to the desktop app")
        .guide("admin")
        .subcommand_required(true)
        .arg_required_else_help(true)
        .subcommand(
            Command::new("open")
                .about("Open a review in the desktop app: a running window gets it, otherwise the app starts")
                .arg(Arg::new("target").value_name("TARGET").help("Review to open (default: the current one)")),
        )
        .subcommand(Command::new("refresh").about("Tell a running app to re-read the database, so CLI changes show without reopening"))
        .subcommand(Command::new("register").about("Register the desktop app as the perusal:// link handler (Linux)"))
}

pub fn run(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    match m.subcommand() {
        Some(("open", s)) => open(ctx, s),
        Some(("refresh", _)) => refresh(ctx),
        Some(("register", _)) => register(ctx),
        _ => Err(CliError::invalid_input("gui needs a subcommand")),
    }
}

/// The desktop program: `PERUSAL_GUI`, else `perusal` next to this program, else `perusal` on the search path.
fn app_program() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("PERUSAL_GUI").filter(|p| !p.is_empty()) {
        return Some(PathBuf::from(p));
    }
    std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(|d| d.join("perusal")))
        .filter(|p| p.is_file())
        .or_else(|| perusal_agents::find_program("perusal"))
}

fn no_app() -> CliError {
    CliError::not_found("the desktop app (the `perusal` program) was not found")
        .hint("install Perusal, or set PERUSAL_GUI to its path")
}

fn socket(ctx: &Ctx) -> PathBuf {
    deeplink::socket_path(&ctx.data_dir())
}

fn send(ctx: &Ctx, msg: &Message) -> CliResult<bool> {
    deeplink::send_to_running(&socket(ctx), &msg.encode())
        .map_err(|e| CliError::internal(format!("cannot talk to the running app: {e}")))
}

/// Starts the app on its own, detached from this terminal, with the same data folder and database as this command.
fn start(ctx: &Ctx, program: &PathBuf, args: &[String]) -> CliResult {
    let mut c = std::process::Command::new(program);
    c.args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    if let Some(h) = &ctx.g.home {
        c.env("PERUSAL_HOME", h);
    }
    if let Some(db) = &ctx.g.db {
        c.env("PERUSAL_DB", db);
    }
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut c, 0);
    c.spawn()
        .map(drop)
        .map_err(|e| CliError::internal(format!("cannot start {}: {e}", program.display())))
}

fn open(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    let flag = m.get_one::<String>("target").map(String::as_str);
    let (message, args, what) = match opened::opening(ctx, flag)? {
        Opening::Remote(mr) => {
            let url = perusal_session::canonical(&mr);
            (Message::Open(url.clone()), vec![url.clone()], url)
        }
        Opening::Local(repo, branch) => {
            let repo = crate::repo::top_level(&repo).ok_or_else(|| {
                CliError::not_found(format!("{} is not a git repository", repo.display()))
            })?;
            let commit = format!("{branch}^{{commit}}");
            if perusal_gitops::git(&repo, &["rev-parse", "--verify", "-q", &commit]).is_err() {
                return Err(CliError::not_found(format!(
                    "{} has no branch or commit {branch}",
                    repo.display()
                )));
            }
            // a review deleted in the app leaves its base behind: only a saved review's counts
            let key = local::local_key(&repo, &branch);
            let store = ctx.open_store()?;
            let base = local::find_review(&store, &key)
                .map_err(crate::opened::session_err)?
                .and_then(|_| local::saved_base(&ctx.data_dir(), &key));
            let dir = repo.display().to_string();
            let mut args = vec![dir.clone(), branch.clone()];
            if let Some(b) = &base {
                args.extend(["--base".to_string(), b.clone()]);
            }
            let what = format!("{dir}:{branch}");
            (
                Message::OpenLocal {
                    repo: dir,
                    branch,
                    base,
                },
                args,
                what,
            )
        }
    };
    let running = deeplink::is_running(&socket(ctx));
    if ctx.g.dry_run {
        let action = if running { "would_send" } else { "would_start" };
        ctx.out.doc(
            json!({"target": what, "action": action, "dry_run": true}),
            format!(
                "dry run: would {} {what}",
                if running {
                    "hand the running app"
                } else {
                    "start the app on"
                }
            ),
        );
        return Ok(());
    }
    if send(ctx, &message)? {
        ctx.out.doc(
            json!({"target": what, "action": "sent", "dry_run": false}),
            format!("the running app is opening {what}"),
        );
        return Ok(());
    }
    let program = app_program().ok_or_else(no_app)?;
    start(ctx, &program, &args)?;
    ctx.out.doc(
        json!({"target": what, "action": "started", "program": program, "dry_run": false}),
        format!("started the app on {what}"),
    );
    Ok(())
}

fn refresh(ctx: &mut Ctx) -> CliResult {
    let dry = ctx.g.dry_run;
    let running = if dry {
        deeplink::is_running(&socket(ctx))
    } else {
        send(ctx, &Message::Refresh)?
    };
    let text = match (running, dry) {
        (false, _) => "no running app: it reads the database when it opens a review",
        (true, false) => "told the running app to re-read the database",
        (true, true) => "dry run: would tell the running app to re-read the database",
    };
    ctx.out.doc(
        json!({"running": running, "sent": running && !dry, "dry_run": dry}),
        text,
    );
    Ok(())
}

fn register(ctx: &mut Ctx) -> CliResult {
    if !cfg!(target_os = "linux") {
        return Err(CliError::invalid_input(
            "registering perusal:// links is only supported on Linux, as in the desktop app",
        ));
    }
    let program = app_program().ok_or_else(no_app)?;
    // the desktop entry is read from anywhere, so a relative path would not work
    let program = program
        .canonicalize()
        .map_err(|e| CliError::not_found(format!("cannot find {}: {e}", program.display())))?;
    let dry = ctx.g.dry_run;
    let entry = if dry {
        perusal_session::link_handler_path()
    } else {
        perusal_session::register_link_handler_for(&program)
    }
    .map_err(session_err)?;
    ctx.out.doc(
        json!({"entry": entry, "program": program, "dry_run": dry}),
        format!(
            "{} {} as the perusal:// handler ({})",
            if dry {
                "dry run: would register"
            } else {
                "registered"
            },
            program.display(),
            entry.display()
        ),
    );
    Ok(())
}
