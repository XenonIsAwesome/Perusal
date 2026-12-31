//! The first CLI's seven commands (`gen files view draft mr bench export`), kept as hidden aliases for one release.
//! Each prints a one-line pointer to the new form on stderr (not with `--quiet`) and otherwise behaves as before, except that
//! they now share the desktop app's database, detect the default branch instead of assuming `main`, and fail with typed errors.
use crate::cmds::{comment, Group};
use crate::ctx::Ctx;
use crate::error::{CliError, CliResult};
use crate::repo;
use clap::{Arg, ArgAction, ArgMatches, Command};
use perusal_core::store::Store;
use perusal_session::local;
use serde_json::json;
use std::path::{Path, PathBuf};

/// Hidden top-level aliases that are not command groups of their own (`files` and `mr` are groups and carry the legacy form themselves).
pub const ALIASES: &[Group] = &[
    Group {
        name: "gen",
        command: gen_cmd,
        run: gen_run,
    },
    Group {
        name: "view",
        command: view_cmd,
        run: view_run,
    },
    Group {
        name: "draft",
        command: draft_cmd,
        run: draft_run,
    },
    Group {
        name: "bench",
        command: bench_cmd,
        run: bench_run,
    },
    Group {
        name: "export",
        command: export_cmd,
        run: export_run,
    },
];

/// `(old form, new form)`.
const POINTERS: &[(&str, &str)] = &[
    ("gen", "perusal-cli dev gen <DIR>"),
    ("bench", "perusal-cli dev bench"),
    ("files", "perusal-cli -r <REPO>:<BRANCH> files"),
    ("view", "perusal-cli -r <REPO>:<BRANCH> viewed mark <PATH>"),
    ("draft", "perusal-cli -r <REPO>:<BRANCH> comment add"),
    ("mr", "perusal-cli mr show <URL>"),
    ("export", "perusal-cli -r <REPO>:<BRANCH> comment export"),
];

fn pointer(ctx: &mut Ctx, old: &str) {
    if ctx.g.quiet {
        return;
    }
    let Some((_, new)) = POINTERS.iter().find(|(o, _)| *o == old) else {
        return;
    };
    let s = ctx.out.err_style();
    let note = s.dim(&format!(
        "note: `perusal-cli {old}` is the old form; use `{new}`"
    ));
    let _ = writeln!(ctx.out.stderr(), "{note}");
}
fn repo_branch_args(c: Command) -> Command {
    c.arg(
        Arg::new("repo_path")
            .required(true)
            .value_name("REPO")
            .value_parser(clap::value_parser!(PathBuf))
            .help("Local git repository"),
    )
    .arg(
        Arg::new("branch")
            .required(true)
            .value_name("BRANCH")
            .help("Branch to review"),
    )
}

fn rb(m: &ArgMatches) -> (PathBuf, String) {
    (
        m.get_one::<PathBuf>("repo_path").unwrap().clone(),
        m.get_one::<String>("branch").unwrap().clone(),
    )
}

/// Opens (or creates) the review row of a local branch exactly as the desktop app does and returns it with the commit it is read
/// at (the pinned one) and that commit's file stats.
fn open_local(
    ctx: &mut Ctx,
    repo_dir: &Path,
    branch: &str,
    base: Option<&str>,
) -> CliResult<(Store, i64, String, Vec<perusal_diff::FileStat>)> {
    let db = |e: &dyn std::fmt::Display| CliError::internal(format!("database: {e}"));
    let store = ctx.open_store()?;
    let key = repo::local_key(repo_dir, branch);
    let existing = local::find_review(&store, &key).map_err(crate::opened::session_err)?;
    let saved = match &existing {
        Some(r) => store.pinned_head(r.id).map_err(|e| db(&e))?,
        None => String::new(),
    };
    // without `--base`, the base the review was opened with, as every other command reads it
    let remembered = existing.and_then(|_| local::saved_base(&ctx.data_dir(), &key));
    let base = base.map(String::from).or(remembered);
    // a branch that does not exist is reported by `local_base` below
    let tip = local::commit_of(repo_dir, branch).unwrap_or_else(|| branch.to_string());
    let rev = local::pinned_commit(repo_dir, branch, &saved, &tip);
    let base_sha = repo::local_base(repo_dir, &rev, base.as_deref())?;
    ctx.out.verbose(&format!(
        "repository {} branch {branch} head {rev} base {base_sha}",
        repo_dir.display()
    ));
    let files = perusal_diff::index_range(repo_dir, &base_sha, &rev)
        .map_err(|e| CliError::internal(format!("cannot read the diff: {e}")))?;
    let id = store
        .open_review(&key, &format!("{branch} (local)"), &rev, files.len() as u32)
        .map_err(|e| db(&e))?;
    if !local::is_pinned(branch, &saved) {
        store.set_head(id, &rev).map_err(|e| db(&e))?;
    }
    if rev != tip {
        crate::opened::warn_branch_moved(ctx, repo_dir, branch, &rev, &tip);
    }
    let mut st = ctx.state();
    st.opened(id, true);
    ctx.save_state(&mut st)?;
    ctx.out
        .set_review(id, &format!("{}:{branch}", repo_dir.display()), &rev);
    Ok((store, id, rev, files))
}

// ---- files ----

pub fn files(
    ctx: &mut Ctx,
    repo_dir: &str,
    branch: &str,
    base: Option<&str>,
    filter: &str,
    sort: &str,
    group: bool,
) -> CliResult {
    pointer(ctx, "files");
    let repo_dir = PathBuf::from(repo_dir);
    let (store, r, _, mut files) = open_local(ctx, &repo_dir, branch, base)?;
    let viewed = store
        .viewed(r)
        .map_err(|e| CliError::internal(format!("database: {e}")))?;
    for f in &mut files {
        f.viewed = viewed.contains(&f.path);
    }
    let mut idx = perusal_filter::filter(&files, filter).map_err(|e| {
        CliError::invalid_input(format!("filter: {e}")).hint("perusal-cli filter fields")
    })?;
    perusal_filter::sort(&files, &mut idx, sort).map_err(|e| {
        CliError::invalid_input(format!("sort: {e}")).hint("perusal-cli filter fields")
    })?;
    let (v, t) = store
        .progress(r)
        .map_err(|e| CliError::internal(format!("database: {e}")))?;
    let mut human = format!("viewed {v}/{t}\n");
    let value = if group {
        let sel: Vec<_> = idx.iter().map(|&i| files[i].clone()).collect();
        let mut batches = vec![];
        for (n, g) in perusal_diff::group_files(&sel, &perusal_diff::rules::builtin_rules())
            .iter()
            .enumerate()
        {
            let paths: Vec<&str> = g.iter().map(|&i| sel[i].path.as_str()).collect();
            human.push_str(&format!("batch {n}: {}\n", paths.join(", ")));
            batches.push(json!({"batch": n, "paths": paths}));
        }
        json!({"viewed": v, "total": t, "batches": batches})
    } else {
        let mut rows = vec![];
        for i in idx {
            let f = &files[i];
            human.push_str(&format!(
                "{} {:>6} +{} -{} {}{}\n",
                if f.viewed { "v" } else { " " },
                f.status.as_str(),
                f.additions,
                f.deletions,
                f.path,
                if f.noisy() { " [noisy]" } else { "" }
            ));
            rows.push(json!({"path": f.path, "status": f.status.as_str(), "additions": f.additions, "deletions": f.deletions, "viewed": f.viewed, "noisy": f.noisy()}));
        }
        json!({"viewed": v, "total": t, "files": rows})
    };
    ctx.out.doc(value, human);
    Ok(())
}

// ---- mr ----

pub fn mr(ctx: &mut Ctx, url: &str, api: Option<&str>, token: &str) -> CliResult {
    use perusal_providers::{github::GitHub, gitlab::GitLab, Kind, Provider};
    pointer(ctx, "mr");
    ctx.require_network("mr")?;
    let r = perusal_providers::parse_mr_url(url)
        .map_err(|e| CliError::invalid_input(format!("{url}: {e}")))?;
    let ca = perusal_providers::auth::ca_file();
    let http = perusal_providers::auth::client(ca.as_deref()).map_err(CliError::internal)?;
    let p: Box<dyn Provider> = match r.kind {
        Kind::GitHub => Box::new(GitHub {
            http,
            api: api.map(String::from).unwrap_or(GitHub::api_base(&r.host)),
            token: token.into(),
        }),
        Kind::GitLab => Box::new(GitLab {
            http,
            api: api.map(String::from).unwrap_or(GitLab::api_base(&r.host)),
            token: token.into(),
        }),
    };
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let i = rt
        .block_on(p.mr_info(&r))
        .map_err(|e| host_error(e, &r.host))?;
    let ci = rt
        .block_on(p.ci(&r, &i.head_sha))
        .map_err(|e| host_error(e, &r.host))?;
    ctx.out.doc(json!({"title": i.title, "state": i.state, "author": i.author, "head_sha": i.head_sha, "ci": format!("{ci:?}")}),
        format!("{} [{}] by {} @ {}\nci: {ci:?}", i.title, i.state, i.author, i.head_sha));
    Ok(())
}

fn host_error(e: perusal_providers::Error, host: &str) -> CliError {
    let mut e = CliError::from(e);
    if e.code == crate::error::Code::AuthRequired {
        e.hint = Some(perusal_session::accounts::login_hint(host));
    }
    e
}

// ---- gen, bench ----

fn gen_cmd() -> Command {
    Command::new("gen")
        .hide(true)
        .about("Generate a synthetic MR repository (old form of `dev gen`)")
        .arg(
            Arg::new("dir")
                .required(true)
                .value_parser(clap::value_parser!(PathBuf)),
        )
        .arg(
            Arg::new("files")
                .long("files")
                .value_parser(clap::value_parser!(usize))
                .default_value("10000"),
        )
        .arg(
            Arg::new("lines")
                .long("lines")
                .value_parser(clap::value_parser!(usize))
                .default_value("500000"),
        )
}
fn gen_run(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    pointer(ctx, "gen");
    crate::cmds::dev::generate(
        ctx,
        m.get_one::<PathBuf>("dir").unwrap(),
        *m.get_one("files").unwrap(),
        *m.get_one("lines").unwrap(),
    )
}
fn bench_cmd() -> Command {
    Command::new("bench")
        .hide(true)
        .about("Benchmark open/filter/sort (old form of `dev bench`)")
        .arg(
            Arg::new("files")
                .long("files")
                .value_parser(clap::value_parser!(usize))
                .default_value("10000"),
        )
        .arg(
            Arg::new("lines")
                .long("lines")
                .value_parser(clap::value_parser!(usize))
                .default_value("500000"),
        )
}
fn bench_run(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    pointer(ctx, "bench");
    crate::cmds::dev::bench(
        ctx,
        *m.get_one("files").unwrap(),
        *m.get_one("lines").unwrap(),
    )
}

// ---- view, draft, export ----

fn view_cmd() -> Command {
    repo_branch_args(
        Command::new("view")
            .hide(true)
            .about("Mark a file viewed (old form of `viewed mark`)"),
    )
    .arg(Arg::new("path").required(true).help("File path"))
    .arg(
        Arg::new("unset")
            .long("unset")
            .action(ArgAction::SetTrue)
            .help("Clear the mark instead"),
    )
}
fn view_run(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    pointer(ctx, "view");
    let (repo_dir, branch) = rb(m);
    let (store, r, _, _) = open_local(ctx, &repo_dir, &branch, None)?;
    let (path, unset) = (m.get_one::<String>("path").unwrap(), m.get_flag("unset"));
    if ctx.g.dry_run {
        ctx.out.doc(
            json!({"review": r, "path": path, "viewed": !unset, "dry_run": true}),
            format!(
                "dry run: would mark {path} {}",
                if unset { "unviewed" } else { "viewed" }
            ),
        );
        return Ok(());
    }
    store
        .set_viewed(r, path, !unset)
        .map_err(|e| CliError::internal(format!("database: {e}")))?;
    ctx.out
        .doc(json!({"review": r, "path": path, "viewed": !unset}), "");
    Ok(())
}

fn draft_cmd() -> Command {
    repo_branch_args(
        Command::new("draft")
            .hide(true)
            .about("Add a draft comment (old form of `comment add`)"),
    )
    .arg(Arg::new("body").required(true).help("Comment text"))
    .arg(
        Arg::new("file")
            .long("file")
            .value_name("PATH")
            .help("File the comment is about"),
    )
    .arg(
        Arg::new("line")
            .long("line")
            .value_parser(clap::value_parser!(u32))
            .help("Line number (new side)"),
    )
    .arg(
        Arg::new("ai")
            .long("ai")
            .action(ArgAction::SetTrue)
            .help("Tag the draft as AI-made"),
    )
}
fn draft_run(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    pointer(ctx, "draft");
    let (repo_dir, branch) = rb(m);
    let (store, id, rev, _) = open_local(ctx, &repo_dir, &branch, None)?;
    let key = repo::local_key(&repo_dir, &branch);
    let diff = perusal_session::DiffIndex::for_key(
        &ctx.data_dir(),
        &key,
        &rev,
        perusal_session::local::saved_base(&ctx.data_dir(), &key).as_deref(),
    );
    let line = m.get_one::<u32>("line").copied();
    // the same code as `comment add`; the old form only knew one line on the new side
    comment::add_draft(
        ctx,
        &comment::Opened { store, id, diff },
        comment::AddSpec {
            path: m.get_one::<String>("file").cloned(),
            lines: line.map(|l| (l, l)),
            old_side: false,
            body: m.get_one::<String>("body").unwrap().clone(),
            suggest: None,
            ai: m.get_flag("ai"),
            dedupe: false,
        },
    )
}

fn export_cmd() -> Command {
    repo_branch_args(
        Command::new("export")
            .hide(true)
            .about("Export drafts as Markdown (old form of `comment export`)"),
    )
}
fn export_run(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    pointer(ctx, "export");
    let (repo_dir, branch) = rb(m);
    let (store, id, _, _) = open_local(ctx, &repo_dir, &branch, None)?;
    comment::export_to(
        ctx,
        &comment::Opened {
            store,
            id,
            diff: None,
        },
        "md",
        None,
    )
}
