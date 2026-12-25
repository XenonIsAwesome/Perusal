//! `perusal-cli host`: the hosts the app and the CLI know (github.com and gitlab.com always, plus self-hosted GitHub Enterprise and GitLab).
//! Stored in settings.toml, so the desktop app shows the same list. A host behind a private CA needs `PERUSAL_CA_FILE` (see `guide auth`).
use crate::cmds::auth::from_session;
use crate::ctx::Ctx;
use crate::error::{CliError, CliResult};
use crate::meta::CommandMetaExt;
use crate::output::{Col, Row};
use clap::{Arg, ArgMatches, Command};
use perusal_session::accounts;
use serde_json::json;

pub fn command() -> Command {
    let host = || {
        Arg::new("host")
            .value_name("HOST")
            .required(true)
            .help("Host name such as git.example.com or git.example.com:8443 (no scheme)")
    };
    Command::new("host")
        .about("List, add and remove configured hosts")
        .guide("auth")
        .subcommand_required(true)
        .arg_required_else_help(true)
        .subcommand(
            Command::new("list")
                .about("Configured hosts with their kind and whether a token is saved"),
        )
        .subcommand(
            Command::new("add")
                .about("Add a self-hosted GitHub Enterprise or GitLab host (or change its kind)")
                .arg(host())
                .arg(
                    Arg::new("kind")
                        .long("kind")
                        .value_name("KIND")
                        .required(true)
                        .value_parser(["github", "gitlab"])
                        .help("Provider kind"),
                ),
        )
        .subcommand(
            Command::new("remove")
                .about("Remove a self-hosted host (its token stays until `auth logout`)")
                .needs_yes()
                .arg(host()),
        )
}

pub fn run(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    match m.subcommand() {
        Some(("list", _)) => list(ctx),
        Some(("add", s)) => add(ctx, s),
        Some(("remove", s)) => remove(ctx, s),
        _ => Err(CliError::invalid_input(
            "host needs a subcommand: list, add or remove",
        )),
    }
}

fn list(ctx: &mut Ctx) -> CliResult {
    crate::cmds::config::warn_unreadable(ctx);
    let rows: Vec<Row> = accounts::hosts()
        .into_iter()
        .map(|h| {
            let mut r = Row::new();
            r.insert("builtin".into(), json!(accounts::is_builtin(&h.host)));
            r.insert(
                "signed_in".into(),
                json!(accounts::token_source(&h.host).is_some()),
            );
            r.insert(
                "source".into(),
                json!(accounts::token_source(&h.host).map(|s| s.as_str())),
            );
            let mut o = Row::new();
            o.insert("host".into(), json!(h.host));
            o.insert("kind".into(), json!(h.kind));
            o.extend(r);
            o
        })
        .collect();
    ctx.out.rows(
        vec![
            Col::new("host", "HOST"),
            Col::new("kind", "KIND"),
            Col::new("source", "TOKEN"),
            Col::new("builtin", "BUILTIN"),
        ],
        rows,
    );
    Ok(())
}

fn add(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    let host =
        accounts::normalize_host(m.get_one::<String>("host").unwrap()).map_err(from_session)?;
    let kind = m.get_one::<String>("kind").unwrap();
    if ctx.g.dry_run {
        ctx.out.doc(
            json!({"host": host, "kind": kind, "added": false, "dry_run": true}),
            format!("dry run: would add {host} as {kind}"),
        );
        return Ok(());
    }
    let new = accounts::add_host(&host, kind).map_err(from_session)?;
    ctx.out.hint(&perusal_session::accounts::login_hint(&host));
    ctx.out.doc(
        json!({"host": host, "kind": kind, "added": new}),
        format!(
            "{} {} {host} ({kind})",
            ctx.out.style().green("✓"),
            if new { "added" } else { "updated" }
        ),
    );
    Ok(())
}

fn remove(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    let host =
        accounts::normalize_host(m.get_one::<String>("host").unwrap()).map_err(from_session)?;
    if ctx.g.dry_run {
        ctx.out.doc(
            json!({"host": host, "removed": false, "dry_run": true}),
            format!("dry run: would remove {host}"),
        );
        return Ok(());
    }
    if accounts::is_builtin(&host) {
        return Err(from_session(accounts::remove_host(&host).unwrap_err()));
    }
    ctx.confirm(&format!("Remove the host {host}?"))?;
    accounts::remove_host(&host).map_err(from_session)?;
    if accounts::token_source(&host).is_some() {
        ctx.out.hint(&format!("perusal-cli auth logout {host}"));
    }
    ctx.out.doc(
        json!({"host": host, "removed": true}),
        format!("{} removed {host}", ctx.out.style().green("✓")),
    );
    Ok(())
}
