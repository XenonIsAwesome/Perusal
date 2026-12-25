//! `perusal-cli dev gen|bench`: the synthetic merge-request generator and the performance budget check (moved from the first CLI).
use crate::ctx::Ctx;
use crate::error::{CliError, CliResult};
use clap::{Arg, ArgMatches, Command};
use serde_json::json;
use std::path::PathBuf;

fn num(name: &'static str, help: &'static str) -> Arg {
    Arg::new(name)
        .long(name)
        .value_name("N")
        .value_parser(clap::value_parser!(usize))
        .default_value(if name == "files" { "10000" } else { "500000" })
        .help(help)
}

pub fn command() -> Command {
    Command::new("dev").about("Development helpers: synthetic requests and benchmarks").subcommand_required(true)
        .subcommand(Command::new("gen").about("Generate a synthetic request: main plus a feature branch")
            .arg(Arg::new("dir").required(true).value_parser(clap::value_parser!(PathBuf)).help("Directory to create the repository in"))
            .arg(num("files", "Number of changed files")).arg(num("lines", "Number of changed lines in total")))
        .subcommand(Command::new("bench").about("Benchmark open, filter and sort and check the budgets (open under 1 s, a second open under 200 ms, filter and sort under 100 ms; use a release build)")
            .arg(num("files", "Number of changed files")).arg(num("lines", "Number of changed lines in total")))
}

pub fn run(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    match m.subcommand() {
        Some(("gen", s)) => generate(
            ctx,
            s.get_one::<PathBuf>("dir").unwrap(),
            *s.get_one("files").unwrap(),
            *s.get_one("lines").unwrap(),
        ),
        Some(("bench", s)) => bench(
            ctx,
            *s.get_one("files").unwrap(),
            *s.get_one("lines").unwrap(),
        ),
        _ => Err(CliError::invalid_input(
            "dev needs a subcommand: gen or bench",
        )),
    }
}

pub fn generate(ctx: &mut Ctx, dir: &std::path::Path, files: usize, lines: usize) -> CliResult {
    if files == 0 {
        return Err(CliError::invalid_input("--files must be at least 1"));
    }
    crate::generate(dir, files, lines)
        .map_err(|e| CliError::internal(format!("cannot generate the repository: {e}")))?;
    ctx.out.doc(json!({"dir": dir.display().to_string(), "files": files, "lines": lines, "base": "main", "branch": "feature"}),
        format!("generated {files} files in {} (branches main and feature)", dir.display()));
    Ok(())
}

pub fn bench(ctx: &mut Ctx, files: usize, lines: usize) -> CliResult {
    let d = std::env::temp_dir().join(format!("perusal-bench-{}", std::process::id()));
    crate::generate(&d, files, lines)
        .map_err(|e| CliError::internal(format!("cannot generate the repository: {e}")))?;
    let t = std::time::Instant::now();
    let idx = perusal_diff::index_range(&d, "main", "feature")
        .map_err(|e| CliError::internal(e.to_string()))?;
    let open = t.elapsed();
    let t = std::time::Instant::now();
    let mut sel = perusal_filter::filter(
        &idx,
        "additions > avg(additions) && path ~ /m4/ || top(50, additions + deletions)",
    )
    .map_err(CliError::internal)?;
    let filt = t.elapsed();
    let t = std::time::Instant::now();
    perusal_filter::sort(&idx, &mut sel, "additions + deletions desc, name asc")
        .map_err(CliError::internal)?;
    let srt = t.elapsed();
    // The CPU side of drawing one very large file: line diff, syntax highlighting and split pairing (what the window does
    // before it can show the first row). GPU painting and scroll rate need a display and are checked with screenshots.
    let old: String = (0..50_000)
        .map(|i| format!("fn item_{i}(x: u32) -> u32 {{ x + {i} }} // line {i}\n"))
        .collect();
    let new: String = (0..50_000)
        .map(|i| {
            if i % 7 == 0 {
                format!("fn item_{i}(x: u32) -> u32 {{ x * {i} + 1 }} // changed {i}\n")
            } else {
                format!("fn item_{i}(x: u32) -> u32 {{ x + {i} }} // line {i}\n")
            }
        })
        .collect();
    let t = std::time::Instant::now();
    let ls = perusal_diff::text::diff_lines(&old, &new, 3);
    let diff_t = t.elapsed();
    let t = std::time::Instant::now();
    let hl = perusal_diff::text::highlight("rust", &new);
    let hl_t = t.elapsed();
    let t = std::time::Instant::now();
    let pairs = perusal_diff::text::split_pairs(&ls);
    let pair_t = t.elapsed();
    let rss_mb = std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| {
            s.lines()
                .find(|l| l.starts_with("VmHWM"))
                .and_then(|l| l.split_whitespace().nth(1)?.parse::<u64>().ok())
        })
        .unwrap_or(0)
        / 1024;
    let warm = warm_open(&d);
    let _ = std::fs::remove_dir_all(&d);
    let warm = warm?;
    let ok = open.as_millis() < 1000
        && filt.as_millis() < 100
        && srt.as_millis() < 100
        && warm.as_millis() < 200
        && rss_mb < 1024
        && (diff_t + hl_t + pair_t).as_millis() < 1500;
    let l1 = format!("large file (50k lines): diff={diff_t:?} ({} rows) highlight={hl_t:?} ({} spans) split={pair_t:?} ({} pairs)", ls.len(), hl.len(), pairs.len());
    let l2 = format!(
        "files={} open={open:?} warm_open={warm:?} filter={filt:?} sort={srt:?} peak_rss={rss_mb}MB",
        idx.len()
    );
    let l3 = format!(
        "budget (open<1s, warm open<200ms, filter<100ms, sort<100ms, mem<1GB, 50k-line file prepared<1.5s): {}",
        if ok { "PASS" } else { "FAIL" }
    );
    ctx.out.event(json!({"event": "large_file", "diff_ms": diff_t.as_millis() as u64, "highlight_ms": hl_t.as_millis() as u64, "split_ms": pair_t.as_millis() as u64}), &l1)?;
    ctx.out.event(json!({"event": "index", "files": idx.len(), "open_ms": open.as_millis() as u64, "warm_open_ms": warm.as_millis() as u64, "filter_ms": filt.as_millis() as u64, "sort_ms": srt.as_millis() as u64, "peak_rss_mb": rss_mb}), &l2)?;
    ctx.out.event(json!({"event": "budget", "pass": ok}), &l3)?;
    if ok {
        Ok(())
    } else {
        Err(CliError::internal(format!(
            "performance budget failed: {l2}"
        )))
    }
}

/// What a second command line call pays to open the same review: the second `open_local`, with the file index cached.
fn warm_open(repo: &std::path::Path) -> Result<std::time::Duration, CliError> {
    let data = repo.join(".perusal-bench");
    std::fs::create_dir_all(&data)?;
    let store = perusal_core::store::Store::open(&data.join("db.sqlite").display().to_string())
        .map_err(|e| CliError::internal(format!("database: {e}")))?;
    let open = || {
        perusal_session::local::open_local(&store, &data, repo, "feature", &Default::default())
            .map_err(crate::opened::session_err)
    };
    open()?;
    let t = std::time::Instant::now();
    open()?;
    Ok(t.elapsed())
}
