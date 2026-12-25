//! `perusal-cli thread`: the discussion on the host. `list` and `show` read; every other command posts at once, outside the
//! pending review, through [`gate`] (dry run, else a confirmation). Filtering, ids, ownership and emoji names are in
//! `perusal_session::threads`; this file only parses and prints.
use crate::ctx::Ctx;
use crate::error::{CliError, CliResult};
use crate::meta::{ArgMeta, CommandMetaExt};
use crate::opened::{self, session_err};
use crate::output::Col;
use clap::{Arg, ArgAction, ArgMatches, Command};
use perusal_providers::{MrRef, Thread};
use perusal_session::threads::{self, Filter, State};
use perusal_session::{host_action, DiffIndex, HostAct};
use serde_json::{json, Map, Value};
use std::io::Read;
use std::path::PathBuf;

/// Lines of code shown on each side of a thread's line.
const AROUND: u32 = 3;

pub fn command() -> Command {
    let id = || {
        Arg::new("id")
            .value_name("ID")
            .required(true)
            .help("Thread id (see `thread list`)")
    };
    let body = || {
        Arg::new("body")
            .value_name("BODY")
            .accepts_stdin()
            .help("The text (Markdown); `-` reads stdin")
    };
    let body_file = || {
        Arg::new("body_file")
            .long("body-file")
            .value_name("FILE")
            .value_parser(clap::value_parser!(PathBuf))
            .conflicts_with("body")
            .help("Read the text from a file")
    };
    let comment = |help: &'static str| {
        Arg::new("comment")
            .long("comment")
            .value_name("CID")
            .help(help)
    };
    let react = |name: &'static str, about: &'static str| {
        Command::new(name)
            .about(about)
            .posts_to_host()
            .arg(id())
            .arg(comment(
                "Comment id inside the thread (default: its first comment)",
            ))
            .arg(
                Arg::new("emoji")
                    .long("emoji")
                    .value_name("NAME")
                    .help("Reaction (default: thumbs up; +1 on GitHub, thumbsup on GitLab)"),
            )
    };
    let resolve = |name: &'static str, about: &'static str| {
        Command::new(name)
            .about(about)
            .posts_to_host()
            .arg(id().num_args(1..))
    };
    Command::new("thread")
        .about("Discussion threads on the host: list, show, reply, resolve, react, edit, delete")
        .guide("threads")
        .subcommand_required(true)
        .arg_required_else_help(true)
        .subcommand(
            Command::new("list")
                .about("List the host's discussion threads")
                .arg(
                    Arg::new("state")
                        .long("state")
                        .value_name("STATE")
                        .value_parser(["open", "resolved", "all"])
                        .default_value("all")
                        .help("Which threads"),
                )
                .arg(
                    Arg::new("unresolved")
                        .long("unresolved")
                        .action(ArgAction::SetTrue)
                        .conflicts_with("state")
                        .help("Same as --state open"),
                )
                .arg(
                    Arg::new("path")
                        .long("path")
                        .value_name("GLOB")
                        .conflicts_with("general")
                        .help("Only threads on matching files"),
                )
                .arg(
                    Arg::new("author")
                        .long("author")
                        .value_name("USER")
                        .help("Threads started by this user"),
                )
                .arg(
                    Arg::new("mine")
                        .long("mine")
                        .action(ArgAction::SetTrue)
                        .help("Threads where you wrote a comment"),
                )
                .arg(
                    Arg::new("general")
                        .long("general")
                        .action(ArgAction::SetTrue)
                        .help("Only the general conversation"),
                ),
        )
        .subcommand(
            Command::new("show")
                .about("One thread with every comment and the code it points at")
                .arg(id()),
        )
        .subcommand(
            Command::new("reply")
                .about("Reply to a thread (posts at once)")
                .posts_to_host()
                .arg(id())
                .arg(body())
                .arg(body_file())
                .arg(
                    Arg::new("resolve")
                        .long("resolve")
                        .action(ArgAction::SetTrue)
                        .help("Resolve the thread after replying"),
                ),
        )
        .subcommand(resolve("resolve", "Mark threads resolved (posts at once)"))
        .subcommand(resolve(
            "unresolve",
            "Reopen resolved threads (posts at once)",
        ))
        .subcommand(react("react", "React to a comment (posts at once)"))
        .subcommand(react("unreact", "Remove your reaction (posts at once)"))
        .subcommand(
            Command::new("edit")
                .about("Edit one of your own comments (posts at once)")
                .posts_to_host()
                .arg(id())
                .arg(body())
                .arg(body_file())
                .arg(comment(
                    "Comment id (default: your last comment in the thread)",
                )),
        )
        .subcommand(
            Command::new("delete")
                .about("Delete one of your own comments (posts at once)")
                .posts_to_host()
                .arg(id())
                .arg(comment(
                    "Comment id (default: your last comment in the thread)",
                )),
        )
}

pub fn run(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    match m.subcommand() {
        Some(("list", s)) => list(ctx, s),
        Some(("show", s)) => show(ctx, s),
        Some(("reply", s)) => reply(ctx, s),
        Some(("resolve", s)) => resolve(ctx, s, true),
        Some(("unresolve", s)) => resolve(ctx, s, false),
        Some(("react", s)) => react(ctx, s, true),
        Some(("unreact", s)) => react(ctx, s, false),
        Some(("edit", s)) => edit(ctx, s),
        Some(("delete", s)) => delete(ctx, s),
        _ => unreachable!("subcommand_required"),
    }
}

/// The one door to a post: `--dry-run` prints `preview` and stops, otherwise the user is asked (exit 7 without a terminal
/// unless `--yes`). `true` means go ahead.
pub(crate) fn gate(
    ctx: &mut Ctx,
    prompt: &str,
    mut preview: Value,
    text: String,
) -> CliResult<bool> {
    if ctx.g.dry_run {
        preview["dry_run"] = json!(true);
        ctx.out.doc(preview, text);
        return Ok(false);
    }
    ctx.confirm(prompt)?;
    Ok(true)
}

/// The request the command works on and its threads.
fn load(ctx: &mut Ctx, what: &str) -> CliResult<(MrRef, Vec<Thread>)> {
    let mr = opened::resolve_mr(ctx, None)?;
    ctx.require_network(what)?;
    let threads = threads::fetch(&mr).map_err(session_err)?;
    Ok((mr, threads))
}

fn find<'a>(all: &'a [Thread], id: &str) -> CliResult<&'a Thread> {
    threads::find(all, id).map_err(|e| session_err(e).hint("perusal-cli thread list"))
}

fn place(t: &Thread) -> String {
    match (&t.path, threads::anchor(t)) {
        (Some(p), Some((l, old))) => format!("{p}:{l}{}", if old { " (old)" } else { "" }),
        (Some(p), None) if t.file_level => p.clone(),
        (Some(p), None) => format!("{p} (outdated)"),
        (None, _) => "general".into(),
    }
}

fn state_word(t: &Thread) -> &'static str {
    match (t.resolved, t.resolvable) {
        (true, _) => "resolved",
        (false, true) => "open",
        (false, false) => "-",
    }
}

fn thread_json(t: &Thread) -> Map<String, Value> {
    let a = threads::anchor(t);
    let comments: Vec<Value> = t
        .comments
        .iter()
        .enumerate()
        .map(|(i, (who, body))| json!({"id": t.comment_ids.get(i), "author": who, "body": body}))
        .collect();
    let v = json!({
        "id": t.id,
        "path": t.path,
        "line": a.map(|a| a.0),
        "side": a.map(|a| if a.1 { "old" } else { "new" }),
        "resolved": t.resolved,
        "resolvable": t.resolvable,
        "general": t.path.is_none(),
        "file_level": t.file_level,
        "author": t.comments.first().map(|c| &c.0),
        "comments": comments,
    });
    match v {
        Value::Object(o) => o,
        _ => unreachable!("an object literal"),
    }
}

fn list(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    let state = match m.get_one::<String>("state").map(String::as_str) {
        _ if m.get_flag("unresolved") => State::Open,
        Some("open") => State::Open,
        Some("resolved") => State::Resolved,
        _ => State::All,
    };
    let (mr, all) = load(ctx, "thread list")?;
    let f = Filter {
        state,
        path: m.get_one::<String>("path").cloned(),
        author: m.get_one::<String>("author").cloned(),
        participant: if m.get_flag("mine") {
            Some(threads::me(&mr).map_err(session_err)?)
        } else {
            None
        },
        general: m.get_flag("general"),
    };
    let rows = all
        .iter()
        .filter(|t| threads::matches(t, &f))
        .map(|t| {
            let mut r = thread_json(t);
            r.insert("where".into(), json!(place(t)));
            r.insert("state".into(), json!(state_word(t)));
            r.insert("replies".into(), json!(t.comments.len().saturating_sub(1)));
            let first = t
                .comments
                .first()
                .map_or("", |c| c.1.lines().next().unwrap_or(""));
            let short: String = first.chars().take(60).collect();
            r.insert(
                "text".into(),
                json!(if short.len() < first.len() {
                    format!("{short}…")
                } else {
                    short
                }),
            );
            r
        })
        .collect();
    ctx.out.rows(
        vec![
            Col::new("id", "ID"),
            Col::new("where", "WHERE"),
            Col::new("state", "STATE"),
            Col::new("author", "BY"),
            Col::new("replies", "REPLIES").right(),
            Col::new("text", "COMMENT"),
        ],
        rows,
    );
    ctx.out.hint("perusal-cli thread show <ID>");
    Ok(())
}

/// The code around the thread's line at the pinned head (old side: the base), when the review's cache is on this machine.
fn code_of(ctx: &mut Ctx, mr: &MrRef, t: &Thread) -> CliResult<Vec<(u32, String)>> {
    let (Some(path), Some((line, old))) = (&t.path, threads::anchor(t)) else {
        return Ok(vec![]);
    };
    let store = ctx.open_store()?;
    let key = perusal_session::remote_review::review_key(mr);
    let head = perusal_session::local::find_review(&store, &key)
        .map_err(session_err)?
        .map(|r| store.pinned_head(r.id).map(|h| (r.id, h)))
        .transpose()
        .map_err(|e| CliError::internal(format!("database: {e}")))?;
    let found = head.and_then(|(id, head)| {
        threads::review_code(&ctx.data_dir(), mr, &head).map(|(repo, base)| (id, head, repo, base))
    });
    let Some((id, head, repo, base)) = found else {
        ctx.out.warn(
            "no_code",
            "the request is not opened here, so the code cannot be shown (perusal-cli review open <URL>)",
        );
        return Ok(vec![]);
    };
    ctx.out
        .set_review(id, &perusal_session::canonical(mr), &head);
    let lines = (line.saturating_sub(AROUND).max(1), line + AROUND);
    Ok(DiffIndex::new(&repo, &base, &head).excerpt(path, lines, old))
}

fn show(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    let id = m.get_one::<String>("id").expect("required");
    let (mr, all) = load(ctx, "thread show")?;
    let t = find(&all, id)?;
    let code = code_of(ctx, &mr, t)?;
    let line = threads::anchor(t).map(|a| a.0);
    let mut v = Value::Object(thread_json(t));
    v["code"] = code
        .iter()
        .map(|(n, s)| json!({"line": n, "text": s}))
        .collect();
    let st = ctx.out.style();
    let mut h = format!(
        "{}  {}  {}\n",
        st.bold(&format!("thread {}", t.id)),
        place(t),
        state_word(t)
    );
    if !code.is_empty() {
        let w = code.last().map_or(1, |(n, _)| n.to_string().len());
        h.push('\n');
        for (n, s) in &code {
            if Some(*n) == line {
                h.push_str(&format!("> {n:>w$} | {s}\n"));
            } else {
                h.push_str(&st.dim(&format!("  {n:>w$} | {s}\n")));
            }
        }
    }
    for (i, (who, body)) in t.comments.iter().enumerate() {
        let cid = t
            .comment_ids
            .get(i)
            .map_or(String::new(), |c| format!("  (comment {c})"));
        h.push_str(&format!("\n{}{}\n", st.bold(who), st.dim(&cid)));
        for l in body.lines() {
            h.push_str(&format!("  {l}\n"));
        }
    }
    ctx.out.doc(v, h);
    Ok(())
}

/// The text from `BODY` (`-` is stdin) or `--body-file`, required and non-empty.
fn body_of(m: &ArgMatches, usage: &str) -> CliResult<String> {
    let text = match (
        m.get_one::<String>("body"),
        m.get_one::<PathBuf>("body_file"),
    ) {
        (Some(b), _) if b == "-" => {
            let mut s = String::new();
            std::io::stdin()
                .read_to_string(&mut s)
                .map_err(|e| CliError::invalid_input(format!("cannot read standard input: {e}")))?;
            s
        }
        (Some(b), _) => b.clone(),
        (None, Some(f)) => std::fs::read_to_string(f)
            .map_err(|e| CliError::not_found(format!("cannot read {}: {e}", f.display())))?,
        (None, None) => String::new(),
    };
    let text = text.trim_end_matches(['\n', '\r']).to_string();
    if text.trim().is_empty() {
        return Err(CliError::invalid_input("this needs text")
            .hint(format!("{usage}  (or `-` for stdin, or --body-file FILE)")));
    }
    Ok(text)
}

fn act(mr: &MrRef, a: HostAct) -> CliResult {
    host_action(mr, a).map_err(session_err)
}

fn done(ctx: &mut Ctx, data: Value, what: String) {
    let ok = ctx.out.style().green("✓");
    ctx.out.doc(data, format!("{ok} {what}\n"));
}

fn reply(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    let id = m.get_one::<String>("id").expect("required");
    let body = body_of(m, "perusal-cli thread reply <ID> 'text'")?;
    let resolve = m.get_flag("resolve");
    let (mr, all) = load(ctx, "thread reply")?;
    let t = find(&all, id)?;
    // checked before anything is posted
    let resolve_id = resolve
        .then(|| threads::resolve_id(mr.kind, t))
        .transpose()
        .map_err(session_err)?;
    let me = threads::me(&mr).map_err(session_err)?;
    let url = perusal_session::canonical(&mr);
    let also = if resolve { " and resolve it" } else { "" };
    if !gate(
        ctx,
        &format!("Post this reply to thread {id}{also} on {url} as {me}"),
        json!({"action": "reply", "to": url, "as": me, "thread": id, "where": place(t), "body": body, "resolve": resolve}),
        format!(
            "dry run: would reply to thread {id} ({}){also} on {url} as {me}\n\n{body}\n",
            place(t)
        ),
    )? {
        return Ok(());
    }
    act(
        &mr,
        HostAct::Reply {
            thread: t.id.clone(),
            body,
        },
    )?;
    if let Some(r) = resolve_id {
        act(
            &mr,
            HostAct::Resolve {
                thread: r,
                resolved: true,
            },
        )
        .map_err(|mut e| {
            e.message = format!(
                "the reply was posted, but the thread was not resolved: {}",
                e.message
            );
            e.hint(format!("perusal-cli thread resolve {id}"))
        })?;
    }
    done(
        ctx,
        json!({"thread": id, "replied": true, "resolved": resolve, "as": me}),
        format!(
            "replied to thread {id}{}",
            if resolve { " · resolved" } else { "" }
        ),
    );
    Ok(())
}

fn resolve(ctx: &mut Ctx, m: &ArgMatches, resolved: bool) -> CliResult {
    let mut ids: Vec<&String> = vec![];
    for i in m.get_many::<String>("id").expect("required") {
        if !ids.contains(&i) {
            ids.push(i);
        }
    }
    let verb = if resolved { "resolve" } else { "unresolve" };
    let (mr, all) = load(ctx, &format!("thread {verb}"))?;
    // every id is checked before the first one is changed
    let mut targets = vec![];
    for id in &ids {
        let t = find(&all, id)?;
        targets.push((
            t.id.clone(),
            threads::resolve_id(mr.kind, t).map_err(session_err)?,
        ));
    }
    let me = threads::me(&mr).map_err(session_err)?;
    let url = perusal_session::canonical(&mr);
    let list = targets
        .iter()
        .map(|t| t.0.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    let cap = if resolved { "Resolve" } else { "Reopen" };
    if !gate(
        ctx,
        &format!("{cap} thread {list} on {url} as {me}"),
        json!({"action": verb, "to": url, "as": me, "threads": targets.iter().map(|t| &t.0).collect::<Vec<_>>()}),
        format!(
            "dry run: would {} thread {list} on {url} as {me}\n",
            cap.to_lowercase()
        ),
    )? {
        return Ok(());
    }
    let mut ok: Vec<String> = vec![];
    for (id, host_id) in targets {
        act(
            &mr,
            HostAct::Resolve {
                thread: host_id,
                resolved,
            },
        )
        .map_err(|mut e| {
            e.message = format!(
                "thread {id}: {}{}",
                e.message,
                if ok.is_empty() {
                    String::new()
                } else {
                    format!(" (already done: {})", ok.join(", "))
                }
            );
            e
        })?;
        ok.push(id);
    }
    let word = if resolved { "resolved" } else { "reopened" };
    done(
        ctx,
        json!({"threads": ok, "resolved": resolved, "as": me}),
        format!("{word} thread {}", ok.join(", ")),
    );
    Ok(())
}

fn react(ctx: &mut Ctx, m: &ArgMatches, add: bool) -> CliResult {
    let id = m.get_one::<String>("id").expect("required");
    let verb = if add { "react" } else { "unreact" };
    let (mr, all) = load(ctx, &format!("thread {verb}"))?;
    let t = find(&all, id)?;
    let c = threads::pick_comment(t, m.get_one::<String>("comment").map(String::as_str))
        .map_err(session_err)?;
    let emoji = threads::emoji(mr.kind, m.get_one::<String>("emoji").map(String::as_str))
        .map_err(session_err)?;
    let me = threads::me(&mr).map_err(session_err)?;
    let url = perusal_session::canonical(&mr);
    let cap = if add {
        format!("Add the reaction {emoji} to")
    } else {
        format!("Remove your reaction {emoji} from")
    };
    if !gate(
        ctx,
        &format!("{cap} comment {} ({}) on {url} as {me}", c.id, c.author),
        json!({"action": verb, "to": url, "as": me, "thread": id, "comment": c.id, "emoji": emoji}),
        format!(
            "dry run: would {} comment {} by {} on {url} as {me}\n",
            cap.to_lowercase(),
            c.id,
            c.author
        ),
    )? {
        return Ok(());
    }
    let (thread, comment) = (t.id.clone(), c.id.clone());
    act(
        &mr,
        if add {
            HostAct::React {
                thread,
                comment,
                emoji: emoji.clone(),
            }
        } else {
            HostAct::Unreact {
                thread,
                comment,
                emoji: emoji.clone(),
            }
        },
    )?;
    done(
        ctx,
        json!({"thread": id, "comment": c.id, "emoji": emoji, "reacted": add, "as": me}),
        format!(
            "{} {emoji} on comment {}",
            if add { "added" } else { "removed" },
            c.id
        ),
    );
    Ok(())
}

fn edit(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    let id = m.get_one::<String>("id").expect("required");
    let body = body_of(m, "perusal-cli thread edit <ID> 'new text'")?;
    let (mr, all) = load(ctx, "thread edit")?;
    let t = find(&all, id)?;
    let me = threads::me(&mr).map_err(session_err)?;
    let c = threads::own_comment(t, &me, m.get_one::<String>("comment").map(String::as_str))
        .map_err(session_err)?;
    let url = perusal_session::canonical(&mr);
    if !gate(
        ctx,
        &format!("Replace your comment {} on {url} as {me}", c.id),
        json!({"action": "edit", "to": url, "as": me, "thread": id, "comment": c.id, "old_body": c.body, "body": body}),
        format!(
            "dry run: would replace comment {} on {url} as {me}\n\nnow:\n{}\n\nnew:\n{body}\n",
            c.id, c.body
        ),
    )? {
        return Ok(());
    }
    act(
        &mr,
        HostAct::Edit {
            thread: t.id.clone(),
            comment: c.id.clone(),
            body,
        },
    )?;
    done(
        ctx,
        json!({"thread": id, "comment": c.id, "edited": true, "as": me}),
        format!("edited comment {}", c.id),
    );
    Ok(())
}

fn delete(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    let id = m.get_one::<String>("id").expect("required");
    let (mr, all) = load(ctx, "thread delete")?;
    let t = find(&all, id)?;
    let me = threads::me(&mr).map_err(session_err)?;
    let c = threads::own_comment(t, &me, m.get_one::<String>("comment").map(String::as_str))
        .map_err(session_err)?;
    let url = perusal_session::canonical(&mr);
    if !gate(
        ctx,
        &format!("Delete your comment {} on {url} as {me}", c.id),
        json!({"action": "delete", "to": url, "as": me, "thread": id, "comment": c.id, "body": c.body}),
        format!(
            "dry run: would delete comment {} on {url} as {me}\n\n{}\n",
            c.id, c.body
        ),
    )? {
        return Ok(());
    }
    act(
        &mr,
        HostAct::Delete {
            thread: t.id.clone(),
            comment: c.id.clone(),
        },
    )?;
    done(
        ctx,
        json!({"thread": id, "comment": c.id, "deleted": true, "as": me}),
        format!("deleted comment {}", c.id),
    );
    Ok(())
}
