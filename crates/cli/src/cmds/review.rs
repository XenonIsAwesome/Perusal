//! `perusal-cli review`: open, list, show and manage saved reviews (the Recent list of the desktop app, from a terminal).
//!
//! A local branch or a remote request. `review open <URL>` asks the host once (fetch into the partial-clone cache, pin the head, save
//! the host state); every other command reopens the saved review without the network. `check`, `update` and `refresh` are the only
//! commands that ask the host again: the pinned head never moves unless `review update` (or `review open --head`) says so.
use crate::ctx::Ctx;
use crate::error::{CliError, CliResult, Code};
use crate::meta::CommandMetaExt;
use crate::opened::{self, open, session_err, thousands, Opened};
use crate::output::{Col, Paint, Row};
use crate::row;
use crate::target;
use clap::{Arg, ArgAction, ArgMatches, Command};
use perusal_core::store::RecentRow;
use perusal_session::local::{self, OpenOptions};
use perusal_session::remote_review::{self, RemoteOpenOptions, Status as HeadStatus};
use perusal_session::reviews::{self, Kind, ListFilter, Status};
use serde_json::{json, Value};

fn target_arg(help: &'static str) -> Arg {
    Arg::new("target").value_name("TARGET").help(help)
}

pub fn command() -> Command {
    Command::new("review")
        .about("Open, list and manage saved reviews")
        .guide("reviews")
        .subcommand_required(true)
        .arg_required_else_help(true)
        .subcommand(
            Command::new("open")
                .about("Open or refresh a review and make it the current one")
                .arg(target_arg("A pull or merge request (URL, github.com/o/r#12, git.acme.dev/g/p!9) or a local branch (path:branch, :branch, '.')").required(true))
                .arg(Arg::new("base").long("base").value_name("REF").help("Base for a local branch (default: merge-base with the repository's default branch)"))
                .arg(Arg::new("head").long("head").value_name("SHA").help("Pin to this commit instead of the branch tip (a request: the host's head, or the pin kept from before)"))
                .arg(Arg::new("no_use").long("no-use").action(ArgAction::SetTrue).help("Do not make this the current review"))
                .arg(Arg::new("no_fetch").long("no-fetch").action(ArgAction::SetTrue).help("Do not ask the host: reopen a request from what is saved (local branches never use the network)"))
                .arg(Arg::new("title").long("title").value_name("TEXT").help("Name the review (same as the rename button)")),
        )
        .subcommand(
            Command::new("list")
                .about("List saved reviews, pinned first, then most recently opened")
                .arg(Arg::new("status").long("status").value_name("STATE").value_parser(["open", "submitted", "all"]).default_value("open").help("Review state"))
                .arg(Arg::new("mr_state").long("mr-state").value_name("STATE").value_parser(["open", "merged", "closed", "any"]).default_value("any").help("State of the request on the host, as last refreshed"))
                .arg(Arg::new("kind").long("kind").value_name("KIND").value_parser(["local", "remote"]).help("Only local branches or only remote requests"))
                .arg(Arg::new("pinned").long("pinned").action(ArgAction::SetTrue).help("Only pinned reviews"))
                .arg(Arg::new("unfinished").long("unfinished").action(ArgAction::SetTrue).help("Only reviews that would trigger the quit prompt (drafts, or partly viewed)"))
                .arg(Arg::new("query").long("query").value_name("TEXT").help("Match title, project, number or author")),
        )
        .subcommand(
            Command::new("show")
                .about("Everything about one review: pin, base, progress, drafts, saved view, position")
                .arg(target_arg("The review (default: the current one)"))
                .arg(Arg::new("refresh").long("refresh").action(ArgAction::SetTrue).help("Ask the host for fresh request state first (local branches have no host)")),
        )
        .subcommand(
            Command::new("check")
                .about("Ask the host whether the pinned head is still the request's head (up to date, new commits, force-pushed, merged, closed)")
                .arg(target_arg("The review (default: the current one)"))
                .arg(Arg::new("strict").long("strict").action(ArgAction::SetTrue).help("Exit 6 unless the review is up to date (for scripts and agents)")),
        )
        .subcommand(
            Command::new("update")
                .about("Move the pinned head to the host's newest commit; drafts follow their lines, viewed marks stay on unchanged files")
                .arg(target_arg("The review (default: the current one)"))
                .arg(Arg::new("to").long("to").value_name("SHA").help("Move to this commit of the request instead of the host's newest"))
            ,
        )
        .subcommand(
            Command::new("refresh")
                .about("Ask the host for the current state of the request (state, CI, head) and save it; the pin does not move")
                .arg(target_arg("The review (default: the current one)"))
                .arg(Arg::new("all").long("all").action(ArgAction::SetTrue).help("Every saved remote review that is not submitted, merged or closed")),
        )
        .subcommand(
            Command::new("use")
                .about("Make a review the current one, so later commands need no --review")
                .arg(target_arg("The review to make current").required(true)),
        )
        .subcommand(
            Command::new("current")
                .about("Print the current review")
                .arg(Arg::new("short").long("short").action(ArgAction::SetTrue).help("Print only the target, for scripts and prompts")),
        )
        .subcommand(Command::new("unuse").about("Forget the current review (the review itself is kept)"))
        .subcommand(
            Command::new("view")
                .about("Show or set the saved view: the filter and sort the desktop app restores and `batch next` follows")
                .arg(Arg::new("filter").long("filter").value_name("EXPR").help("Save this filter"))
                .arg(Arg::new("sort").long("sort").value_name("EXPR").help("Save this sort"))
                .arg(Arg::new("preset").long("preset").value_name("NAME").conflicts_with_all(["filter", "sort", "clear"]).help("Save a preset's filter and sort"))
                .arg(Arg::new("clear").long("clear").action(ArgAction::SetTrue).conflicts_with_all(["filter", "sort"]).help("Remove the saved view")),
        )
        .subcommand(
            Command::new("rename")
                .about("Give the review your own name (it survives reopening)")
                .arg(Arg::new("title").value_name("TITLE").required(true).help("The new name")),
        )
        .subcommand(Command::new("pin").about("Keep the review from expiring"))
        .subcommand(Command::new("unpin").about("Allow the review to expire after it is submitted or merged"))
        .subcommand(
            Command::new("discard")
                .about("Delete reviews with their drafts, viewed marks, chat and groups")
                .needs_yes()
                .arg(Arg::new("targets").value_name("TARGET").num_args(0..).help("Reviews to delete (default: the current one)"))
                .arg(Arg::new("submitted").long("submitted").action(ArgAction::SetTrue).help("Discard every submitted review (all, not only expired)")),
        )
        .subcommand(
            Command::new("expire")
                .about("Apply the retention rule now: submitted or merged reviews older than N days go, pinned ones never")
                .needs_yes()
                .arg(Arg::new("days").long("days").value_name("N").value_parser(clap::value_parser!(u32)).help("Age limit in days (default: 30)")),
        )
}

pub fn run(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    match m.subcommand() {
        Some(("open", s)) => open_cmd(ctx, s, true),
        Some(("use", s)) => open_cmd(ctx, s, false),
        Some(("check", s)) => check(ctx, s),
        Some(("update", s)) => update(ctx, s),
        Some(("refresh", s)) => refresh(ctx, s),
        Some(("list", s)) => list(ctx, s),
        Some(("show", s)) => show(ctx, s),
        Some(("current", s)) => current(ctx, s),
        Some(("unuse", _)) => unuse(ctx),
        Some(("view", s)) => view(ctx, s),
        Some(("rename", s)) => rename(ctx, s),
        Some(("pin", _)) => pin(ctx, true),
        Some(("unpin", _)) => pin(ctx, false),
        Some(("discard", s)) => discard(ctx, s),
        Some(("expire", s)) => expire(ctx, s),
        _ => Err(CliError::invalid_input("review needs a subcommand")),
    }
}

fn db(e: impl std::fmt::Display) -> CliError {
    CliError::internal(format!("database: {e}"))
}

// ---- open, use ----

fn open_cmd(ctx: &mut Ctx, m: &ArgMatches, is_open: bool) -> CliResult {
    let target = m.get_one::<String>("target").expect("required");
    let home = std::env::var_os("HOME").map(std::path::PathBuf::from);
    if is_open {
        if let Ok(target::Target::Remote(mr)) = target::parse_target(target, home.as_deref()) {
            return open_remote_cmd(ctx, m, &mr);
        }
    }
    let o = OpenOptions {
        base: m.try_get_one::<String>("base").ok().flatten().cloned(),
        head: m.try_get_one::<String>("head").ok().flatten().cloned(),
        title: m.try_get_one::<String>("title").ok().flatten().cloned(),
        repin: is_open,
    };
    if ctx.g.dry_run {
        return open_dry_run(ctx, target, &o);
    }
    let op = open(ctx, Some(target), &o)?;
    let make_current = !m
        .try_get_one::<bool>("no_use")
        .ok()
        .flatten()
        .copied()
        .unwrap_or(false);
    let mut st = ctx.state();
    st.opened(op.local.id, make_current);
    ctx.save_state(&mut st)?;
    let verb = if !is_open {
        "current review"
    } else if op.local.created {
        "opened review"
    } else {
        "reopened review"
    };
    let mut data = op.summary(make_current)?;
    let mut human = describe(ctx, &op, verb, true)?;
    if let Some(r) = &op.local.moved {
        data["moved"] = json!({"force_pushed": r.force_pushed, "kept": r.kept, "lost": r.lost, "unviewed": r.unviewed});
        human.push_str(&format!("  {}\n", perusal_app::movehead::summary(r)));
    }
    data["created"] = json!(op.local.created);
    if make_current {
        human.push_str("  this is now the current review, so the next commands need no --review\n");
    }
    ctx.out.hint("perusal-cli files summary");
    ctx.out.doc(data, human);
    Ok(())
}

/// `review open --dry-run`: checks that the repository, branch and base exist and says what would be opened; writes nothing.
fn open_dry_run(ctx: &mut Ctx, target: &str, o: &OpenOptions) -> CliResult {
    let home = std::env::var_os("HOME").map(std::path::PathBuf::from);
    if let Ok(target::Target::Remote(mr)) = target::parse_target(target, home.as_deref()) {
        return remote_dry_run(ctx, &mr, o);
    }
    let (repo, branch) = opened::resolve_local(ctx, Some(target))?;
    let base = crate::repo::local_base(&repo, &branch, o.base.as_deref())?;
    let rev = o.head.as_deref().unwrap_or(&branch);
    let files = perusal_diff::index_range(&repo, &base, rev)
        .map_err(|e| CliError::internal(format!("cannot read the diff: {e}")))?
        .len();
    let t = format!("{}:{branch}", repo.display());
    let human = format!(
        "dry run: would open {t} (base {}, {files} files)",
        base.chars().take(7).collect::<String>()
    );
    ctx.out.doc(
        json!({"dry_run": true, "target": t, "base": base, "head": rev, "files": files}),
        human,
    );
    Ok(())
}

/// The review as the human text of `open`, `use` and `show`.
fn describe(ctx: &Ctx, op: &Opened, verb: &str, with_target_line: bool) -> CliResult<String> {
    let s = ctx.out.style();
    let l = &op.local;
    let t = opened::totals(&l.vm.files);
    let (viewed, total) = op.progress(false);
    let drafts = op.store.drafts(l.id).map_err(db)?.len();
    let against = match &op.remote {
        Some(r) => r.host.base_ref.clone(),
        None => l
            .base_ref
            .clone()
            .or_else(|| perusal_gitops::default_branch(&l.repo).ok())
            .unwrap_or_default(),
    };
    let mut out = format!(
        "{} {} {}  {}\n",
        s.green("✓"),
        verb,
        s.bold(&format!("#{}", l.id)),
        l.title
    );
    if with_target_line {
        match &op.remote {
            Some(r) => out.push_str(&format!(
                "  target    {}  {} by {} · {} · CI {}\n",
                op.target(),
                if r.mr.kind == perusal_providers::Kind::GitHub {
                    "pull request"
                } else {
                    "merge request"
                },
                r.host.author,
                r.host.state,
                if r.host.ci.is_empty() {
                    "unknown"
                } else {
                    &r.host.ci
                },
            )),
            None => out.push_str(&format!("  target    {}  local branch\n", op.target())),
        }
    }
    let short_base = l.base.chars().take(7).collect::<String>();
    let head: String = l.rev.chars().take(7).collect();
    out.push_str(&format!(
        "  base      {short_base} (merge-base with {against})   head {head}\n"
    ));
    if let Some(r) = op.remote.as_ref().filter(|r| r.behind) {
        out.push_str(&format!(
            "  host      has {} (this review is pinned to {head}): perusal-cli review update\n",
            r.host.host_head.chars().take(7).collect::<String>()
        ));
    }
    if let Some(tip) = &l.behind {
        out.push_str(&format!(
            "  branch    is at {} (this review is pinned to {head}): perusal-cli review open {}\n",
            tip.chars().take(7).collect::<String>(),
            op.target()
        ));
    }
    out.push_str(&format!(
        "  files     {}   {} {}    noisy {} · generated {} · binary {}\n",
        thousands(t.files as u64),
        s.green(&format!("+{}", thousands(t.additions))),
        s.red(&format!("-{}", thousands(t.deletions))),
        t.noisy,
        t.generated,
        t.binary
    ));
    out.push_str(&format!(
        "  progress  {} / {} viewed · {} draft{}\n",
        thousands(viewed as u64),
        thousands(total as u64),
        drafts,
        if drafts == 1 { "" } else { "s" }
    ));
    Ok(out)
}

// ---- remote open ----

fn remote_options(ctx: &Ctx, m: &ArgMatches) -> CliResult<RemoteOpenOptions> {
    if m.get_one::<String>("base").is_some() {
        return Err(CliError::invalid_input(
            "--base is for local branches: the base of a request is the target branch the host names",
        ));
    }
    Ok(RemoteOpenOptions {
        head: m.get_one::<String>("head").cloned(),
        no_fetch: m.get_flag("no_fetch"),
        offline: ctx.g.offline,
        title: m.get_one::<String>("title").cloned(),
    })
}

fn open_remote_cmd(ctx: &mut Ctx, m: &ArgMatches, mr: &perusal_providers::MrRef) -> CliResult {
    let o = remote_options(ctx, m)?;
    if ctx.g.dry_run {
        return remote_dry_run(ctx, mr, &OpenOptions::default());
    }
    let op = opened::open_remote_url(ctx, mr, &o)?;
    let make_current = !m.get_flag("no_use");
    let mut st = ctx.state();
    st.opened(op.local.id, make_current);
    ctx.save_state(&mut st)?;
    let verb = if op.local.created {
        "opened review"
    } else {
        "reopened review"
    };
    let mut data = op.summary(make_current)?;
    let mut human = describe(ctx, &op, verb, true)?;
    if let Some(r) = &op.local.moved {
        data["moved"] = json!({"force_pushed": r.force_pushed, "kept": r.kept, "lost": r.lost, "unviewed": r.unviewed});
        human.push_str(&format!("  {}\n", perusal_app::movehead::summary(r)));
    }
    data["created"] = json!(op.local.created);
    data["fetched"] = json!(op.remote.as_ref().is_some_and(|r| r.fetched));
    if make_current {
        human.push_str("  this is now the current review, so the next commands need no --review\n");
    }
    if op.remote.as_ref().is_some_and(|r| r.behind) {
        ctx.out.hint("perusal-cli review update");
    } else {
        ctx.out.hint("perusal-cli files summary");
    }
    ctx.out.doc(data, human);
    Ok(())
}

/// `review open <URL> --dry-run`: asks the host what it would open (read only: no clone, nothing saved).
fn remote_dry_run(ctx: &mut Ctx, mr: &perusal_providers::MrRef, _o: &OpenOptions) -> CliResult {
    let url = perusal_session::canonical(mr);
    ctx.require_network(&format!("looking up {url}"))?;
    let (info, ci) = remote_review::peek(mr).map_err(session_err)?;
    let human = format!(
        "dry run: would open {url}  {} by {} ({}, head {}, base {})",
        info.title,
        info.author,
        perusal_session::norm_state(&info.state),
        info.head_sha.chars().take(7).collect::<String>(),
        info.base_ref
    );
    ctx.out.doc(
        json!({"dry_run": true, "target": url, "title": info.title, "author": info.author,
               "state": perusal_session::norm_state(&info.state), "ci": perusal_session::ci_label(&ci),
               "head": info.head_sha, "base_ref": info.base_ref}),
        human,
    );
    Ok(())
}

// ---- check, update, refresh ----

/// The saved remote review the command works on (explicit target, `-r`, the current review), without opening it.
fn remote_row(ctx: &mut Ctx, m: &ArgMatches) -> CliResult<RecentRow> {
    let flag = m.get_one::<String>("target").cloned();
    let src = opened::sources(ctx, flag.as_deref());
    let r = target::resolve(&src)?;
    let store = ctx.open_store()?;
    let row = opened::row_of(ctx, &store, &r.target).map_err(|e| {
        if e.hint.is_none() {
            e.hint("perusal-cli review open <URL>")
        } else {
            e
        }
    })?;
    if !local::is_remote_key(&row.key) {
        return Err(CliError::invalid_input(format!(
            "review #{} is a local branch; a local branch has no host to ask",
            row.id
        ))
        .hint("perusal-cli review list --kind remote"));
    }
    Ok(row)
}

fn short(sha: &str) -> String {
    sha.chars().take(7).collect()
}

fn status_text(r: &remote_review::CheckReport) -> String {
    let (p, h) = (short(&r.pinned), short(&r.host_head));
    match r.status {
        HeadStatus::UpToDate => format!("up to date (head {p})"),
        HeadStatus::NewCommits => format!(
            "{} new commit{} on the host (pinned {p}, host {h})",
            r.new_commits,
            if r.new_commits == 1 { "" } else { "s" }
        ),
        HeadStatus::ForcePushed => {
            format!("force-pushed: the host's head {h} does not contain the pinned {p}")
        }
        HeadStatus::Merged => format!("merged (pinned {p}, host {h})"),
        HeadStatus::Closed => format!("closed without merging (pinned {p}, host {h})"),
    }
}

fn check_json(r: &remote_review::CheckReport) -> Value {
    json!({
        "id": r.id, "target": r.target, "status": r.status.as_str(), "up_to_date": r.status == HeadStatus::UpToDate,
        "pinned": r.pinned, "host_head": r.host_head, "new_commits": r.new_commits, "mr_state": r.mr_state, "ci": r.ci,
    })
}

fn check(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    let row = remote_row(ctx, m)?;
    ctx.require_network("review check")?;
    let store = ctx.open_store()?;
    let rep = remote_review::check(&store, &ctx.data_dir(), row.id).map_err(session_err)?;
    let text = status_text(&rep);
    if m.get_flag("strict") && rep.status != HeadStatus::UpToDate {
        return Err(CliError::new(
            Code::HeadMoved,
            format!("review #{} is not up to date: {text}", row.id),
        )
        .hint(match rep.status {
            HeadStatus::Merged | HeadStatus::Closed => {
                "perusal-cli review discard, or keep the review as it is"
            }
            _ => "perusal-cli review update",
        }));
    }
    let human = format!(
        "{} review #{}  {text}  ·  request {}  ·  CI {}",
        if rep.status == HeadStatus::UpToDate {
            ctx.out.style().green("✓")
        } else {
            ctx.out.style().yellow("!")
        },
        row.id,
        rep.mr_state,
        rep.ci
    );
    if matches!(rep.status, HeadStatus::NewCommits | HeadStatus::ForcePushed) {
        ctx.out.hint("perusal-cli review update --dry-run");
    }
    ctx.out.doc(check_json(&rep), human);
    Ok(())
}

fn update(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    let row = remote_row(ctx, m)?;
    let store = ctx.open_store()?;
    let dry = ctx.g.dry_run;
    let to = m.get_one::<String>("to").map(String::as_str);
    let rep = remote_review::update(&store, &ctx.data_dir(), row.id, to, dry, ctx.g.offline)
        .map_err(session_err)?;
    let lost: Vec<String> = rep.lost.iter().map(|d| format!("#{d}")).collect();
    let mut human = String::new();
    if !rep.changed {
        human.push_str(&format!(
            "{} review #{} is already on {}: nothing to move",
            ctx.out.style().green("✓"),
            rep.id,
            short(&rep.to)
        ));
    } else {
        human.push_str(&format!(
            "{}review #{}: {} {} → {}{}\n",
            if dry { "dry run: would move " } else { "" },
            rep.id,
            if rep.force_pushed {
                "force-pushed head"
            } else {
                "new commits"
            },
            short(&rep.from),
            short(&rep.to),
            if dry { "" } else { "  (moved)" }
        ));
        human.push_str(&format!(
            "  drafts    {} kept · {} need a new place{}\n",
            rep.kept,
            rep.lost.len(),
            if lost.is_empty() {
                String::new()
            } else {
                format!(" ({})", lost.join(", "))
            }
        ));
        human.push_str(&format!(
            "  viewed    {} kept · {} changed and unmarked{}\n",
            rep.viewed_kept,
            rep.unviewed.len(),
            if rep.unviewed.is_empty() {
                String::new()
            } else {
                format!(": {}", rep.unviewed.join(", "))
            }
        ));
        human.push_str(&format!(
            "  files     {} in the review now",
            opened::thousands(rep.files as u64)
        ));
        if !lost.is_empty() && !dry {
            ctx.out.warn(
                "drafts_need_a_place",
                &format!(
                    "{} draft{} could not follow their lines and stay marked stale: {}",
                    lost.len(),
                    if lost.len() == 1 { "" } else { "s" },
                    lost.join(", ")
                ),
            );
        }
    }
    ctx.out.doc(
        json!({
            "id": rep.id, "target": rep.target, "from": rep.from, "to": rep.to, "changed": rep.changed, "dry_run": dry,
            "force_pushed": rep.force_pushed, "base": rep.base, "files": rep.files,
            "drafts": {"kept": rep.kept, "lost": rep.lost},
            "viewed": {"kept": rep.viewed_kept, "unmarked": rep.unviewed},
        }),
        human,
    );
    Ok(())
}

fn refresh(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    let store = ctx.open_store()?;
    let ids = if m.get_flag("all") {
        if m.get_one::<String>("target").is_some() {
            return Err(CliError::invalid_input(
                "name a review or pass --all, not both",
            ));
        }
        remote_review::open_remote_ids(&store).map_err(session_err)?
    } else {
        vec![remote_row(ctx, m)?.id]
    };
    if ids.is_empty() {
        ctx.out.rows(refresh_cols(), vec![]);
        return Ok(());
    }
    ctx.require_network("review refresh")?;
    let results = remote_review::refresh(&store, &ctx.data_dir(), &ids);
    if let [(_, Err(_))] = results.as_slice() {
        let (_, r) = results.into_iter().next().expect("one result");
        return Err(session_err(r.expect_err("checked")));
    }
    let all_failed = results.iter().all(|(_, r)| r.is_err());
    let mut rows = vec![];
    let mut first_err = None;
    for (id, r) in results {
        match r {
            Ok(c) => rows.push(row! {
                "id" => id, "target" => c.target, "status" => c.status.as_str(), "state" => c.mr_state, "ci" => c.ci,
                "new_commits" => c.new_commits, "pinned" => short(&c.pinned), "host_head" => short(&c.host_head), "error" => "",
            }),
            Err(e) => {
                let target = store.recent_rows().ok().and_then(|rs| rs.into_iter().find(|r| r.id == id)).map(|r| reviews::target_of(&r.key)).unwrap_or_default();
                rows.push(row! {
                    "id" => id, "target" => target, "status" => "error", "state" => "", "ci" => "",
                    "new_commits" => 0, "pinned" => "", "host_head" => "", "error" => format!("{}: {e}", e.kind().code()),
                });
                first_err.get_or_insert(e);
            }
        }
    }
    if all_failed {
        if let Some(e) = first_err {
            return Err(session_err(e));
        }
    }
    ctx.out.rows(refresh_cols(), rows);
    Ok(())
}

fn refresh_cols() -> Vec<Col> {
    vec![
        Col::new("id", "ID").right(),
        Col::new("target", "TARGET"),
        Col::new("status", "STATUS"),
        Col::new("state", "REQUEST"),
        Col::new("ci", "CI"),
        Col::new("new_commits", "NEW").right(),
        Col::new("pinned", "PINNED"),
        Col::new("host_head", "HOST"),
        Col::new("error", "ERROR"),
    ]
}

// ---- list ----

fn list(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    let store = ctx.open_store()?;
    let f = ListFilter {
        status: match m.get_one::<String>("status").map(String::as_str) {
            Some("submitted") => Status::Submitted,
            Some("all") => Status::All,
            _ => Status::Open,
        },
        mr_state: m
            .get_one::<String>("mr_state")
            .filter(|s| s.as_str() != "any")
            .cloned(),
        kind: m.get_one::<String>("kind").map(|k| {
            if k == "remote" {
                Kind::Remote
            } else {
                Kind::Local
            }
        }),
        pinned: m.get_flag("pinned"),
        unfinished: m.get_flag("unfinished"),
        query: m.get_one::<String>("query").cloned(),
    };
    let current = ctx.state().current;
    let rows: Vec<Row> = reviews::list(&store, &f)
        .map_err(session_err)?
        .into_iter()
        .map(|r| review_row(&r, current))
        .collect();
    fn dim_no(s: &str) -> Paint {
        if s == "no" {
            Paint::Dim
        } else {
            Paint::Plain
        }
    }
    ctx.out.rows(
        vec![
            Col::new("id", "ID").right(),
            Col::new("current", "CUR").paint(dim_no),
            Col::new("kind", "KIND"),
            Col::new("title", "TITLE"),
            Col::new("viewed", "VIEWED").right(),
            Col::new("total", "TOTAL").right(),
            Col::new("drafts", "DRAFTS").right(),
            Col::new("pinned", "PIN").paint(dim_no),
            Col::new("state", "STATE"),
            // the request's own state on the host (open, merged, closed), as last refreshed; empty for a local branch
            Col::new("mr_state", "REQUEST"),
            Col::new("target", "TARGET"),
        ],
        rows,
    );
    ctx.out.hint("perusal-cli review use <ID>");
    Ok(())
}

fn review_row(r: &RecentRow, current: Option<i64>) -> Row {
    row! {
        "id" => r.id,
        "current" => current == Some(r.id),
        "kind" => if reviews::kind_of(&r.key) == Kind::Remote { "remote" } else { "local" },
        "title" => r.title,
        "viewed" => r.viewed,
        "total" => r.total,
        "drafts" => r.drafts,
        "pinned" => r.pinned,
        "state" => r.state,
        "mr_state" => r.mr_state,
        "target" => reviews::target_of(&r.key),
    }
}

// ---- show, current, use, unuse ----

fn show(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    let target = m.get_one::<String>("target").cloned();
    let mut op = open(ctx, target.as_deref(), &OpenOptions::default())?;
    if m.get_flag("refresh") {
        if op.remote.is_none() {
            ctx.out.warn(
                "refresh_not_applicable",
                "--refresh asks the host, and a local branch has no host",
            );
        } else {
            ctx.require_network("review show --refresh")?;
            remote_review::check(&op.store, &op.data_dir, op.local.id).map_err(session_err)?;
            op = open(ctx, target.as_deref(), &OpenOptions::default())?;
        }
    }
    let current = ctx.state().current == Some(op.local.id);
    let data = op.summary(current)?;
    let mut human = describe(ctx, &op, "review", true)?;
    if current {
        human.push_str("  this is the current review\n");
    }
    if let Some(v) = data["saved_view"].as_object() {
        human.push_str(&format!(
            "  view      filter `{}`  sort `{}`\n",
            v["filter"].as_str().unwrap_or(""),
            v["sort"].as_str().unwrap_or("")
        ));
    }
    if let Some(f) = data["position"]["file"].as_str() {
        human.push_str(&format!("  position  {f}\n"));
    }
    if op.local.vm.manual.is_empty() {
        // nothing to add
    } else {
        human.push_str(&format!(
            "  groups    {} manual batches\n",
            op.local.vm.manual.len()
        ));
    }
    ctx.out.doc(data, human);
    Ok(())
}

fn current(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    let Some(id) = ctx.state().current else {
        return Err(CliError::not_found("there is no current review")
            .hint("perusal-cli review open <target>, or perusal-cli review use <target>"));
    };
    let store = ctx.open_store()?;
    let row = local::find_review_by_id(&store, id).map_err(|_| {
        CliError::not_found(format!("the current review #{id} no longer exists"))
            .hint("perusal-cli review unuse")
    })?;
    let target = reviews::target_of(&row.key);
    let human = if m.get_flag("short") {
        target.clone()
    } else {
        format!("#{}  {}  {}", row.id, row.title, target)
    };
    ctx.out.doc(
        json!({"id": row.id, "target": target, "title": row.title, "kind": if reviews::kind_of(&row.key) == Kind::Remote { "remote" } else { "local" }}),
        human,
    );
    Ok(())
}

fn unuse(ctx: &mut Ctx) -> CliResult {
    let mut st = ctx.state();
    let had = st.current.take();
    if had.is_some() && !ctx.g.dry_run {
        ctx.save_state(&mut st)?;
    }
    let human = match had {
        Some(id) => format!("no current review any more (#{id} is kept)"),
        None => "there was no current review".into(),
    };
    ctx.out
        .doc(json!({"previous": had, "dry_run": ctx.g.dry_run}), human);
    Ok(())
}

// ---- view ----

fn view(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    let mut op = open(ctx, None, &OpenOptions::default())?;
    let id = op.local.id;
    let (filter, sort) = (m.get_one::<String>("filter"), m.get_one::<String>("sort"));
    let (preset, clear) = (m.get_one::<String>("preset"), m.get_flag("clear"));
    let old = op.store.ui(id).map_err(db)?.unwrap_or_default();
    let changing = filter.is_some() || sort.is_some() || preset.is_some() || clear;
    let (mut f, mut s) = old.clone();
    if clear {
        (f, s) = Default::default();
    }
    if let Some(name) = preset {
        op.presets = perusal_session::try_load_presets().map_err(session_err)?;
        let p = perusal_session::select::resolve_preset(&op.presets, &op.project, name)
            .map_err(session_err)?;
        (f, s) = (p.filter, p.sort);
    }
    if let Some(x) = filter {
        f = x.clone();
    }
    if let Some(x) = sort {
        s = x.clone();
    }
    if changing {
        perusal_session::select::validate(&op.local.vm.files, &f, &s)
            .map_err(|e| session_err(e).hint("perusal-cli filter fields"))?;
        if !ctx.g.dry_run {
            op.store.set_ui(id, &f, &s).map_err(db)?;
        }
    }
    // what the view shows now: files and batches
    let (files, batches, grouping) = {
        let l = &mut op.local;
        let env = perusal_session::select::Env {
            store: &op.store,
            id,
            repo: &l.repo,
            base: &l.base,
            rev: &l.rev,
            settings: &op.settings,
            presets: &op.presets,
            project: &op.project,
        };
        // a dry run previews the new view without saving it
        l.vm.filter = f.clone();
        l.vm.sort = s.clone();
        perusal_session::select::navigation_view(&mut l.vm, &env, None).map_err(session_err)?;
        l.vm.filter = f.clone();
        l.vm.sort = s.clone();
        l.vm.refresh().map_err(CliError::invalid_input)?;
        (l.vm.visible.len(), l.vm.batch_count(), l.vm.grouping)
    };
    let total = op.local.vm.files.len();
    let empty = f.trim().is_empty() && s.trim().is_empty();
    let text = if empty {
        "no saved view (every file, in the order git lists them)".to_string()
    } else {
        format!("filter `{f}`  sort `{s}`")
    };
    let verb = match (changing, ctx.g.dry_run, clear) {
        (false, _, _) => "saved view:".to_string(),
        (true, true, _) => "dry run, would save:".to_string(),
        (true, false, true) => "cleared the saved view:".to_string(),
        (true, false, false) => "saved view:".to_string(),
    };
    let human = format!(
        "{verb} {text}\n{} of {} files · grouping {} → {} batch{}",
        thousands(files as u64),
        thousands(total as u64),
        if grouping { "on" } else { "off" },
        thousands(batches as u64),
        if batches == 1 { "" } else { "es" }
    );
    ctx.out.hint("perusal-cli files --saved");
    ctx.out.doc(
        json!({
            "filter": f, "sort": s, "set": !empty, "changed": changing && (f.as_str(), s.as_str()) != (old.0.as_str(), old.1.as_str()),
            "files": files, "of": total, "batches": batches, "grouping": grouping, "dry_run": ctx.g.dry_run && changing,
        }),
        human,
    );
    Ok(())
}

// ---- rename, pin ----

fn rename(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    let title = m.get_one::<String>("title").expect("required").trim();
    if title.is_empty() {
        return Err(CliError::invalid_input("the title is empty"));
    }
    let op = open(ctx, None, &OpenOptions::default())?;
    if !ctx.g.dry_run {
        op.store.rename_review(op.local.id, title).map_err(db)?;
    }
    let human = format!(
        "{}review #{} is now called {title}",
        if ctx.g.dry_run { "dry run: " } else { "" },
        op.local.id
    );
    ctx.out
        .doc(json!({"id": op.local.id, "title": title, "previous": op.local.title, "dry_run": ctx.g.dry_run}), human);
    Ok(())
}

fn pin(ctx: &mut Ctx, on: bool) -> CliResult {
    let op = open(ctx, None, &OpenOptions::default())?;
    if !ctx.g.dry_run {
        op.store.set_pinned(op.local.id, on).map_err(db)?;
    }
    let human = format!(
        "{}review #{} is {}",
        if ctx.g.dry_run { "dry run: " } else { "" },
        op.local.id,
        if on {
            "pinned and will not expire"
        } else {
            "unpinned and can expire once submitted or merged"
        }
    );
    ctx.out.doc(
        json!({"id": op.local.id, "pinned": on, "dry_run": ctx.g.dry_run}),
        human,
    );
    Ok(())
}

// ---- discard, expire ----

fn forget(ctx: &Ctx, store_rows: &[RecentRow]) {
    let mut st = ctx.state();
    let before = (st.current, st.last);
    for r in store_rows {
        let _ = local::save_base(&ctx.data_dir(), &r.key, None);
        remote_review::forget_state(&ctx.data_dir(), &r.key);
        if st.current == Some(r.id) {
            st.current = None;
        }
        if st.last == Some(r.id) {
            st.last = None;
        }
    }
    if before != (st.current, st.last) {
        let _ = ctx.save_state(&mut st);
    }
}

fn describe_rows(rows: &[RecentRow]) -> String {
    match rows {
        [r] => format!(
            "review #{} \"{}\" ({} draft{}, {} viewed)",
            r.id,
            r.title,
            r.drafts,
            if r.drafts == 1 { "" } else { "s" },
            r.viewed
        ),
        many => {
            let drafts: u32 = many.iter().map(|r| r.drafts).sum();
            format!(
                "{} reviews ({}) with {drafts} draft{} in total",
                many.len(),
                many.iter()
                    .map(|r| format!("#{}", r.id))
                    .collect::<Vec<_>>()
                    .join(", "),
                if drafts == 1 { "" } else { "s" }
            )
        }
    }
}

fn removed_doc(rows: &[RecentRow], dry: bool) -> Value {
    json!({
        "dry_run": dry,
        "count": rows.len(),
        "reviews": rows.iter().map(|r| json!({"id": r.id, "title": r.title, "target": reviews::target_of(&r.key), "drafts": r.drafts, "state": r.state})).collect::<Vec<_>>(),
    })
}

fn discard(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    let store = ctx.open_store()?;
    let mut rows: Vec<RecentRow> = vec![];
    let add = |r: RecentRow, rows: &mut Vec<RecentRow>| {
        if !rows.iter().any(|x| x.id == r.id) {
            rows.push(r);
        }
    };
    let named: Vec<String> = m
        .get_many::<String>("targets")
        .map(|v| v.cloned().collect())
        .unwrap_or_default();
    for t in &named {
        let src = opened::sources(ctx, Some(t));
        let r = target::resolve(&src)?;
        add(opened::row_of(ctx, &store, &r.target)?, &mut rows);
    }
    if m.get_flag("submitted") {
        let f = ListFilter {
            status: Status::Submitted,
            ..Default::default()
        };
        for r in reviews::list(&store, &f).map_err(session_err)? {
            add(r, &mut rows);
        }
    } else if named.is_empty() {
        let src = opened::sources(ctx, None);
        let r = target::resolve(&src)?;
        add(opened::row_of(ctx, &store, &r.target)?, &mut rows);
    }
    if rows.is_empty() {
        ctx.out
            .doc(removed_doc(&rows, ctx.g.dry_run), "nothing to discard");
        return Ok(());
    }
    if ctx.g.dry_run {
        let text = format!("dry run: would discard {}", describe_rows(&rows));
        ctx.out.doc(removed_doc(&rows, true), text);
        return Ok(());
    }
    ctx.confirm(&format!("Discard {}", describe_rows(&rows)))?;
    for r in &rows {
        store.discard(r.id).map_err(db)?;
    }
    forget(ctx, &rows);
    let text = format!("discarded {}", describe_rows(&rows));
    ctx.out.doc(removed_doc(&rows, false), text);
    Ok(())
}

fn expire(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    let store = ctx.open_store()?;
    let days = m
        .get_one::<u32>("days")
        .map(|d| i64::from(*d))
        .unwrap_or(reviews::DEFAULT_RETENTION_DAYS);
    let now = reviews::now();
    let ids = store.expirable(now, days).map_err(db)?;
    let rows: Vec<RecentRow> = store
        .recent_rows()
        .map_err(db)?
        .into_iter()
        .filter(|r| ids.contains(&r.id))
        .collect();
    let mut doc = removed_doc(&rows, ctx.g.dry_run);
    doc["days"] = json!(days);
    if rows.is_empty() {
        ctx.out.doc(doc, format!("nothing to expire: no unpinned submitted or merged review is older than {days} days"));
        return Ok(());
    }
    if ctx.g.dry_run {
        ctx.out.doc(
            doc,
            format!("dry run: would remove {}", describe_rows(&rows)),
        );
        return Ok(());
    }
    ctx.confirm(&format!(
        "Remove {} (submitted or merged, older than {days} days)",
        describe_rows(&rows)
    ))?;
    store.expire(now, days).map_err(db)?;
    forget(ctx, &rows);
    ctx.out
        .doc(doc, format!("removed {}", describe_rows(&rows)));
    Ok(())
}
