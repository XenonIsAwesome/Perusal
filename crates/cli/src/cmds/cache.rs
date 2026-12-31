//! `perusal-cli cache`: the partial clones and agent snapshots on disk. The logic is `perusal_session::cache`.
use crate::ctx::Ctx;
use crate::error::{CliError, CliResult};
use crate::meta::CommandMetaExt;
use crate::output::{Col, Row};
use crate::row;
use clap::{Arg, ArgMatches, Command};
use perusal_session::cache::{self, Entry, Owner};
use serde_json::json;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub fn command() -> Command {
    Command::new("cache")
        .about("Clone caches and AI snapshots")
        .guide("admin")
        .subcommand_required(true)
        .arg_required_else_help(true)
        .subcommand(
            Command::new("list").about(
                "Clone caches and AI snapshots with their sizes and the reviews that use them",
            ),
        )
        .subcommand(
            Command::new("prune")
                .about("Remove the caches and snapshots no saved review uses")
                .needs_yes()
                .arg(
                    Arg::new("older_than")
                        .long("older-than")
                        .value_name("DUR")
                        .value_parser(age)
                        .help("Only entries unchanged for this long, e.g. 12h or 30d"),
                ),
        )
        .subcommand(Command::new("path").about("Print the cache and snapshot folders"))
}

/// `30d`, `12h`, `45m`, `90s` or plain seconds.
fn age(s: &str) -> Result<Duration, String> {
    match s.trim().strip_suffix('d') {
        Some(n) => n
            .parse::<u64>()
            .ok()
            .and_then(|n| n.checked_mul(86_400))
            .map(Duration::from_secs)
            .ok_or_else(|| format!("'{s}' is not a number of days")),
        None => perusal_session::ci::parse_duration(s),
    }
}

pub fn run(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    match m.subcommand() {
        Some(("list", _)) => list(ctx),
        Some(("prune", s)) => prune(ctx, s),
        Some(("path", _)) => {
            let data = ctx.data_dir();
            let (c, s) = (cache::clone_root(&data), cache::snapshot_root(&data));
            ctx.out.doc(
                json!({"cache": c, "snapshots": s}),
                format!("{}\n{}\n", c.display(), s.display()),
            );
            Ok(())
        }
        _ => Err(CliError::invalid_input("cache needs a subcommand")),
    }
}

/// The saved reviews of the database, without creating one.
fn owners(ctx: &mut Ctx) -> CliResult<Option<Vec<Owner>>> {
    if !ctx.db_path().is_file() {
        return Ok(None);
    }
    let store = ctx.open_store()?;
    let db = |e: &dyn std::fmt::Display| CliError::internal(format!("database: {e}"));
    let mut out = vec![];
    for r in store.recent_rows().map_err(|e| db(&e))? {
        out.push(Owner {
            head: store.pinned_head(r.id).map_err(|e| db(&e))?,
            id: r.id,
            key: r.key,
        });
    }
    Ok(Some(out))
}

/// `1.5 MB`.
pub(crate) fn human_bytes(n: u64) -> String {
    let mut v = n as f64;
    for unit in ["B", "KB", "MB", "GB"] {
        if v < 1000.0 || unit == "GB" {
            return if unit == "B" {
                format!("{n} B")
            } else {
                format!("{v:.1} {unit}")
            };
        }
        v /= 1000.0;
    }
    unreachable!()
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn rows(entries: &[Entry]) -> Vec<Row> {
    let now = now();
    entries
        .iter()
        .map(|e| {
            let reviews: Vec<String> = e.reviews.iter().map(|i| format!("#{i}")).collect();
            row! {
                "kind" => e.kind.as_str(),
                "name" => e.name,
                "bytes" => e.bytes,
                "size" => human_bytes(e.bytes),
                "idle_days" => now.saturating_sub(e.used) / 86_400,
                "reviews" => e.reviews,
                "used_by" => reviews.join(" "),
                "path" => e.path,
            }
        })
        .collect()
}

fn cols() -> Vec<Col> {
    vec![
        Col::new("kind", "KIND"),
        Col::new("name", "NAME"),
        Col::new("size", "SIZE").right(),
        Col::new("idle_days", "IDLE DAYS").right(),
        Col::new("used_by", "USED BY"),
    ]
}

fn list(ctx: &mut Ctx) -> CliResult {
    let owners = owners(ctx)?.unwrap_or_default();
    let entries = cache::list(&ctx.data_dir(), &owners);
    let total: u64 = entries.iter().map(|e| e.bytes).sum();
    ctx.out
        .progress(&format!("{} in total", human_bytes(total)));
    ctx.out.rows(cols(), rows(&entries));
    ctx.out.hint("perusal-cli cache prune --dry-run");
    Ok(())
}

fn prune(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    let data = ctx.data_dir();
    let older = m.get_one::<Duration>("older_than").map(Duration::as_secs);
    let owners = owners(ctx)?;
    // without the database everything would look unused: that is a wrong --db far more often than an empty install
    let Some(owners) = owners else {
        if cache::list(&data, &[]).is_empty() {
            ctx.out.rows(cols(), vec![]);
            return Ok(());
        }
        return Err(CliError::not_found(format!(
            "no database at {}, so there is no telling which caches are in use",
            ctx.db_path().display()
        ))
        .hint("check --db / PERUSAL_DB"));
    };
    let gone = cache::unused(cache::list(&data, &owners), now(), older);
    let total: u64 = gone.iter().map(|e| e.bytes).sum();
    let summary = format!(
        "{} entr{}, {}",
        gone.len(),
        if gone.len() == 1 { "y" } else { "ies" },
        human_bytes(total)
    );
    if ctx.g.dry_run {
        ctx.out
            .progress(&format!("dry run: would remove {summary}"));
    } else if !gone.is_empty() {
        ctx.confirm(&format!("Delete {summary} of caches no saved review uses?"))?;
        for e in &gone {
            cache::remove(e).map_err(crate::opened::session_err)?;
        }
        ctx.out.progress(&format!("removed {summary}"));
    }
    ctx.out.rows(cols(), rows(&gone));
    Ok(())
}
