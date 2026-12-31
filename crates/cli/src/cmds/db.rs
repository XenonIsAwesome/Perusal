//! `perusal-cli db`: where the database is, what is in it, and compacting it.
use crate::cmds::cache::human_bytes;
use crate::ctx::Ctx;
use crate::error::{CliError, CliResult};
use crate::meta::CommandMetaExt;
use clap::{ArgMatches, Command};
use perusal_core::store::{is_locked, Store};
use serde_json::{json, Map, Value};
use std::path::Path;

pub fn command() -> Command {
    Command::new("db")
        .about("Inspect and compact the database")
        .guide("admin")
        .subcommand_required(true)
        .arg_required_else_help(true)
        .subcommand(Command::new("path").about("Print the database in use"))
        .subcommand(Command::new("stats").about("Row counts and size of the database"))
        .subcommand(
            Command::new("vacuum")
                .about("Compact the database (close the desktop app first)")
                .needs_yes(),
        )
}

pub fn run(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    match m.subcommand() {
        Some(("path", _)) => {
            let p = ctx.db_path();
            ctx.out.doc(
                json!({"path": p, "exists": p.is_file()}),
                p.display().to_string(),
            );
            Ok(())
        }
        Some(("stats", _)) => stats(ctx),
        Some(("vacuum", _)) => vacuum(ctx),
        _ => Err(CliError::invalid_input("db needs a subcommand")),
    }
}

/// The database must exist: looking at it must not create it.
fn existing(ctx: &mut Ctx) -> CliResult<Store> {
    let p = ctx.db_path();
    if !p.is_file() {
        return Err(CliError::not_found(format!(
            "no database at {}",
            p.display()
        )));
    }
    ctx.open_store()
}

/// Size of the database with its write-ahead log.
fn size(p: &Path) -> u64 {
    ["", "-wal"]
        .iter()
        .filter_map(|e| std::fs::metadata(format!("{}{e}", p.display())).ok())
        .map(|m| m.len())
        .sum()
}

fn db_err(e: impl std::fmt::Display) -> CliError {
    CliError::internal(format!("database: {e}"))
}

fn stats(ctx: &mut Ctx) -> CliResult {
    let p = ctx.db_path();
    let store = existing(ctx)?;
    let counts = store.table_counts().map_err(db_err)?;
    let bytes = size(&p);
    let mut tables = Map::new();
    let mut text = format!("{}\n{}\n", p.display(), human_bytes(bytes));
    let width = counts.iter().map(|(n, _)| n.len()).max().unwrap_or(0);
    for (name, n) in counts {
        text.push_str(&format!("{name:<width$}  {n:>8}\n"));
        tables.insert(name, json!(n));
    }
    ctx.out.doc(
        json!({"path": p, "bytes": bytes, "tables": Value::Object(tables)}),
        text,
    );
    Ok(())
}

fn locked() -> CliError {
    CliError::invalid_input("the database is in use, so it was not compacted")
        .hint("close the desktop app (and any other perusal-cli), then: perusal-cli db vacuum")
}

fn vacuum(ctx: &mut Ctx) -> CliResult {
    let p = ctx.db_path();
    if !p.is_file() {
        return Err(CliError::not_found(format!(
            "no database at {}",
            p.display()
        )));
    }
    if perusal_app::deeplink::is_running(&perusal_app::deeplink::socket_path(&ctx.data_dir())) {
        return Err(locked());
    }
    let before = size(&p);
    if ctx.g.dry_run {
        ctx.out.doc(
            json!({"path": p, "before_bytes": before, "dry_run": true}),
            format!(
                "dry run: would compact {} ({})",
                p.display(),
                human_bytes(before)
            ),
        );
        return Ok(());
    }
    ctx.confirm(&format!("Compact {}?", p.display()))?;
    let store = Store::open(&p.display().to_string()).map_err(|e| {
        if is_locked(&e) {
            locked()
        } else {
            db_err(e)
        }
    })?;
    store
        .vacuum()
        .map_err(|e| if is_locked(&e) { locked() } else { db_err(e) })?;
    drop(store);
    let after = size(&p);
    ctx.out.doc(
        json!({"path": p, "before_bytes": before, "after_bytes": after, "dry_run": false}),
        format!(
            "compacted {}: {} -> {}",
            p.display(),
            human_bytes(before),
            human_bytes(after)
        ),
    );
    Ok(())
}
