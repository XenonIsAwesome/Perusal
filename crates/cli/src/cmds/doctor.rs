//! `perusal-cli doctor`: checks the environment and says how to fix each problem. `--fix` repairs what is safe
//! (creates folders, tightens token file permissions). The checks live in `perusal_session::doctor`.
use crate::ctx::Ctx;
use crate::error::{CliError, CliResult};
use crate::meta::CommandMetaExt;
use clap::{Arg, ArgAction, ArgMatches, Command};
use perusal_session::accounts;
use perusal_session::doctor::{self as d, Check, Status};
use serde_json::json;

pub fn command() -> Command {
    Command::new("doctor")
        .about("Check git, database, folders, hosts, tokens, agent CLIs and the terminal, and say how to fix each problem")
        .guide("auth")
        .arg(Arg::new("fix").long("fix").action(ArgAction::SetTrue).help("Repair what is safe: create missing folders, chmod 0600 the token files"))
        .arg(Arg::new("strict").long("strict").action(ArgAction::SetTrue).help("Exit 1 when a check fails (the report is then only in the error message)"))
}

fn terminal(ctx: &Ctx) -> Check {
    let t = ctx.tty;
    let term = std::env::var("TERM").unwrap_or_default();
    let utf8 = ["LC_ALL", "LC_CTYPE", "LANG"]
        .iter()
        .filter_map(|k| std::env::var(k).ok())
        .find(|v| !v.is_empty())
        .is_some_and(|v| v.to_lowercase().contains("utf"));
    let color =
        t.stdout && term != "dumb" && std::env::var_os("NO_COLOR").is_none_or(|v| v.is_empty());
    let summary = format!(
        "stdin {}, stdout {}, stderr {}; colour {}; TERM={}; {}",
        if t.stdin { "tty" } else { "pipe" },
        if t.stdout { "tty" } else { "pipe" },
        if t.stderr { "tty" } else { "pipe" },
        if color { "on" } else { "off" },
        if term.is_empty() { "unset" } else { &term },
        if utf8 {
            "UTF-8 locale"
        } else {
            "no UTF-8 locale"
        },
    );
    let mut c = Check {
        id: "terminal".into(),
        status: if utf8 || !t.stdout {
            Status::Ok
        } else {
            Status::Warn
        },
        summary,
        fix: None,
        fixed: false,
    };
    if c.status == Status::Warn {
        c.fix = Some("set LANG to a UTF-8 locale (for example en_US.UTF-8) so tables and marks draw correctly".into());
    }
    c
}

pub fn run(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    let fix = m.get_flag("fix") && !ctx.g.dry_run;
    crate::cmds::config::warn_unreadable(ctx);
    let mut checks = vec![
        d::git(),
        d::database(&ctx.db_path(), fix),
        d::folders(&ctx.data_dir(), fix),
        d::token_files(fix),
        d::keychain(),
    ];
    checks.extend(d::ca_file());
    for h in accounts::hosts() {
        if ctx.g.offline {
            checks.push(Check {
                id: format!("host:{}", h.host),
                status: Status::Skipped,
                summary: "--offline: not asked".into(),
                fix: None,
                fixed: false,
            });
            continue;
        }
        let reach = d::host_reachable(&h.host, &h.kind);
        let ok = reach.status == Status::Ok;
        checks.push(reach);
        if ok {
            checks.push(d::token_valid(&h.host, &h.kind));
        }
    }
    checks.extend(d::agents());
    if !checks
        .iter()
        .any(|c| c.id.starts_with("agent:") && c.status == Status::Ok)
    {
        checks.push(Check {
            id: "agents".into(),
            status: Status::Warn,
            summary: "no agent CLI installed: the ai commands cannot run".into(),
            fix: Some("install claude, gemini, codex or opencode".into()),
            fixed: false,
        });
    }
    checks.push(terminal(ctx));
    let fails: Vec<&Check> = checks.iter().filter(|c| c.status == Status::Fail).collect();
    let ok = fails.is_empty();
    let st = ctx.out.style();
    let mut human = String::new();
    for c in &checks {
        let mark = match c.status {
            Status::Ok => st.green("✓"),
            Status::Warn => st.yellow("!"),
            Status::Fail => st.red("✗"),
            Status::Skipped => "-".to_string(),
        };
        human.push_str(&format!(
            "{mark} {:<22} {}{}\n",
            c.id,
            c.summary,
            if c.fixed { "  (fixed)" } else { "" }
        ));
        if let (Some(f), true) = (&c.fix, c.status != Status::Ok && !c.fixed) {
            human.push_str(&format!("    fix: {f}\n"));
        }
    }
    human.push_str(&if ok {
        "no problems found".to_string()
    } else {
        format!("{} problem(s) found", fails.len())
    });
    let docs: Vec<_> = checks.iter().map(|c| json!({"id": c.id, "status": c.status.as_str(), "summary": c.summary, "fix": c.fix, "fixed": c.fixed})).collect();
    if m.get_flag("strict") && !ok {
        let names: Vec<String> = fails
            .iter()
            .map(|c| format!("{}: {}", c.id, c.summary))
            .collect();
        return Err(CliError::internal(format!(
            "doctor found {} problem(s): {}",
            fails.len(),
            names.join("; ")
        ))
        .hint("perusal-cli doctor --fix"));
    }
    ctx.out.doc(
        json!({"ok": ok, "checks": docs}),
        human.trim_end().to_string(),
    );
    Ok(())
}
