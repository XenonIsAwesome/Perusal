//! `perusal-cli comment`: local draft comments. Add, list, show, edit, delete, import, export. Drafts live in the database the
//! desktop app uses, so what is written here shows in the app and the other way round. Only `publish` talks to a host
//! (it and `relocate` live in `comment/publish.rs`).
//!
//! The rules (anchors, ranges, suggestion blocks, severity prefixes, the import format, "is this line in the diff") are in
//! `perusal_session::drafts`; storage is `perusal_core::store::Store`. This file parses arguments, resolves the review and prints.
mod publish;

use crate::ctx::Ctx;
use crate::error::{CliError, CliResult};
use crate::meta::{ArgMeta, CommandMetaExt};
use crate::opened::session_err;
use crate::output::Col;
use crate::repo;
use crate::target::Target;
use clap::{Arg, ArgAction, ArgMatches, Command};
use perusal_core::store::{Draft, DraftScope, NewDraft, Store};
use perusal_session::local::{self, OpenOptions};
use perusal_session::{DiffIndex, Placement};
use serde_json::{json, Map, Value};
use std::io::Read;
use std::path::PathBuf;

pub fn command() -> Command {
    let id = || {
        Arg::new("id")
            .value_name("ID")
            .required(true)
            .value_parser(clap::value_parser!(i64).range(1..))
            .help("Draft number (see `comment list`)")
    };
    let body_file = || {
        Arg::new("body_file")
            .long("body-file")
            .value_name("FILE")
            .value_parser(clap::value_parser!(PathBuf))
            .help("Read the text from a file")
    };
    Command::new("comment")
        .about("Draft comments: add, list, edit, delete, import, export (local until `submit`)")
        .guide("comments")
        .subcommand_required(true)
        .arg_required_else_help(true)
        .subcommand(
            Command::new("add")
                .about("Save a draft. Drafts are local until `submit`")
                .arg(Arg::new("body").value_name("BODY").accepts_stdin().help("The comment (Markdown); `-` reads stdin. With --path and --line/--lines it is an inline comment, with --path alone a comment on the whole file, without --path a general comment"))
                .arg(Arg::new("path").long("path").value_name("PATH").help("File the comment is about; without --line or --lines the comment is on the whole file"))
                .arg(Arg::new("line").long("line").value_name("N").value_parser(clap::value_parser!(u32).range(1..)).conflicts_with("lines").requires("path").help("One line (new side unless --old)"))
                .arg(Arg::new("lines").long("lines").value_name("A-B").requires("path").help("A range of lines, e.g. 88-92"))
                .arg(Arg::new("old").long("old").action(ArgAction::SetTrue).help("The line numbers are old-side (a comment on a removed line)"))
                .arg(Arg::new("suggest").long("suggest").value_name("TEXT").help("Attach a suggestion block that replaces exactly the anchored lines; `-` reads stdin"))
                .arg(body_file().conflicts_with("body"))
                .arg(Arg::new("ai").long("ai").action(ArgAction::SetTrue).help("Tag the draft as AI-made, for the user to vet"))
                .arg(Arg::new("dedupe").long("dedupe").action(ArgAction::SetTrue).help("Do nothing if a draft with the same path, lines, side and body exists. Makes retries safe")),
        )
        .subcommand(
            Command::new("list")
                .about("List drafts with their anchors")
                .arg(Arg::new("path").long("path").value_name("GLOB").help("Only drafts on matching files"))
                .arg(Arg::new("ai").long("ai").action(ArgAction::SetTrue).conflicts_with("human").help("Only AI drafts"))
                .arg(Arg::new("human").long("human").action(ArgAction::SetTrue).help("Only drafts you wrote"))
                .arg(Arg::new("general").long("general").action(ArgAction::SetTrue).conflicts_with("path").help("Only comments without a file"))
                .arg(Arg::new("whole_file").long("whole-file").action(ArgAction::SetTrue).conflicts_with("general").help("Only comments on a whole file"))
                .arg(Arg::new("stale").long("stale").action(ArgAction::SetTrue).help("Only drafts whose lines are no longer in the diff")),
        )
        .subcommand(Command::new("show").about("Show one draft in full, with the lines it points at").arg(id()))
        .subcommand(
            Command::new("edit")
                .about("Replace a draft's body (AI drafts too)")
                .arg(id())
                .arg(Arg::new("body").value_name("BODY").accepts_stdin().help("The new text; `-` reads stdin"))
                .arg(body_file().conflicts_with("body")),
        )
        .subcommand(
            Command::new("delete")
                .about("Delete drafts by number, or every AI draft, or every draft")
                .needs_yes()
                .arg(Arg::new("ids").value_name("ID").num_args(1..).value_parser(clap::value_parser!(i64).range(1..)).required_unless_present_any(["ai", "all"]).conflicts_with_all(["ai", "all"]).help("Draft numbers"))
                .arg(Arg::new("ai").long("ai").action(ArgAction::SetTrue).conflicts_with("all").help("Delete every AI draft instead of naming ids (asks first)"))
                .arg(Arg::new("all").long("all").action(ArgAction::SetTrue).help("Delete every draft (asks first)")),
        )
        .subcommand(publish::publish_command())
        .subcommand(publish::relocate_command())
        .subcommand(
            Command::new("import")
                .about("Add many drafts at once from a JSON array (all or nothing)")
                .arg(Arg::new("file").value_name("FILE").required(true).accepts_stdin().value_parser(clap::value_parser!(PathBuf)).help("JSON file, or `-` for stdin: [{path, start_line, end_line, body, severity?, old_side?}]"))
                .arg(Arg::new("ai").long("ai").action(ArgAction::SetTrue).help("Tag every imported draft as AI-made"))
                .arg(Arg::new("dedupe").long("dedupe").action(ArgAction::SetTrue).help("Skip drafts that already exist. Makes retries safe")),
        )
        .subcommand(
            Command::new("export")
                .about("Write the drafts as Markdown (grouped by file) or JSON")
                .arg(Arg::new("format").long("format").value_name("FORMAT").value_parser(["md", "json"]).default_value("md").help("md or json"))
                .arg(Arg::new("out").long("out").value_name("FILE").value_parser(clap::value_parser!(PathBuf)).help("Write to a file instead of stdout")),
        )
}

pub fn run(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    match m.subcommand() {
        Some(("add", s)) => add(ctx, s),
        Some(("list", s)) => list(ctx, s),
        Some(("show", s)) => show(ctx, s),
        Some(("edit", s)) => edit(ctx, s),
        Some(("delete", s)) => delete(ctx, s),
        Some(("import", s)) => import(ctx, s),
        Some(("export", s)) => export(ctx, s),
        Some(("publish", s)) => publish::publish(ctx, s),
        Some(("relocate", s)) => publish::relocate(ctx, s),
        _ => unreachable!("subcommand_required"),
    }
}

// ---- the review a command works on ----

/// An opened review: the store, its number, and (when the code is on this machine) the diff to judge anchors against.
pub(crate) struct Opened {
    pub store: Store,
    pub id: i64,
    pub diff: Option<DiffIndex>,
}

fn db(e: impl std::fmt::Display) -> CliError {
    CliError::internal(format!("database: {e}"))
}

/// Resolves the target (see `guide basics`) and opens its review. A local branch gets its review row created exactly as the desktop app
/// does, so the drafts show there. A saved or remote review must already exist (`review open`); this command never touches the network.
fn open(ctx: &mut Ctx) -> CliResult<Opened> {
    let resolved = ctx.resolve_target()?;
    let store = ctx.open_store()?;
    let rows = store.recent_rows().map_err(db)?;
    let by_id = |id: i64| {
        rows.iter()
            .find(|r| r.id == id)
            .map(|r| (r.id, r.key.clone()))
    };
    let by_key = |key: &str| {
        rows.iter()
            .find(|r| r.key == key)
            .map(|r| (r.id, r.key.clone()))
    };
    let (id, key, label) = match &resolved.target {
        Target::Local { repo, branch } => {
            let dir = repo.clone().unwrap_or_else(|| ctx.repo_dir());
            let top = repo::top_level(&dir).unwrap_or(dir);
            let branch = match branch {
                Some(b) => b.clone(),
                None => repo::current_branch(&top).ok_or_else(|| {
                    CliError::invalid_input("HEAD is detached, so there is no branch to review")
                        .hint("name one: perusal-cli -r :BRANCH comment list")
                })?,
            };
            let key = local::local_key(&top, &branch);
            let label = format!("{}:{branch}", top.display());
            match by_key(&key) {
                Some((id, key)) => (id, key, label),
                None => {
                    // first use of this branch: create its review row exactly as `review open` and the desktop app do
                    let l = local::open_local(
                        &store,
                        &ctx.data_dir(),
                        &top,
                        &branch,
                        &OpenOptions::default(),
                    )
                    .map_err(session_err)?;
                    (l.id, key, label)
                }
            }
        }
        Target::Saved(n) => by_id(*n)
            .map(|(id, key)| (id, key.clone(), key))
            .ok_or_else(|| {
                CliError::not_found(format!("no saved review #{n}")).hint("perusal-cli review list")
            })?,
        Target::Last => {
            let n = ctx.state().last.ok_or_else(|| {
                CliError::not_found("no review was opened yet")
                    .hint("perusal-cli review open <TARGET>")
            })?;
            by_id(n)
                .map(|(id, key)| (id, key.clone(), key))
                .ok_or_else(|| {
                    CliError::not_found(format!("no saved review #{n}"))
                        .hint("perusal-cli review list")
                })?
        }
        Target::Remote(mr) => {
            let url = perusal_session::canonical(mr);
            match by_key(&format!("remote:{url}")) {
                Some((id, key)) => (id, key, url),
                None => {
                    return Err(CliError::not_found(format!("{url} is not opened yet"))
                        .hint(format!("perusal-cli review open {url}")))
                }
            }
        }
    };
    let head = store.pinned_head(id).map_err(db)?;
    let base_ref = if key.starts_with("remote:") {
        Some(store.base_of(id).map_err(db)?).filter(|b| !b.is_empty())
    } else {
        local::saved_base(&ctx.data_dir(), &key)
    };
    let diff = DiffIndex::for_key(&ctx.data_dir(), &key, &head, base_ref.as_deref());
    if let Some((repo, branch)) = local::parse_local_key(&key) {
        if local::is_pinned(&branch, &head) {
            if let Some(tip) = local::commit_of(&repo, &branch).filter(|t| *t != head) {
                crate::opened::warn_branch_moved(ctx, &repo, &branch, &head, &tip);
            }
        }
    }
    ctx.out.set_review(id, &label, &head);
    Ok(Opened { store, id, diff })
}

// ---- how a draft is shown ----

fn lines_text(a: u32, b: u32) -> String {
    if a == b {
        a.to_string()
    } else {
        format!("{a}-{b}")
    }
}

fn side_name(old: bool) -> &'static str {
    if old {
        "old"
    } else {
        "new"
    }
}

/// What a draft is attached to: `line`, `file` or `general`.
fn scope_name(file: bool, lines: bool) -> &'static str {
    match (file, lines) {
        (false, _) => "general",
        (true, false) => "file",
        (true, true) => "line",
    }
}

/// `src/a.rs:88-92 (new side)`, `src/a.rs (whole file)`, or `general`.
fn place_text(file: Option<&str>, lines: Option<(u32, u32)>, old: bool) -> String {
    match (file, lines) {
        (Some(f), Some((a, b))) => format!("{f}:{} ({} side)", lines_text(a, b), side_name(old)),
        (Some(f), None) => format!("{f} (whole file)"),
        _ => "general".into(),
    }
}

fn lines_of(d: &Draft) -> Option<(u32, u32)> {
    match (d.start_line, d.end_line) {
        (Some(a), Some(b)) => Some((a, b)),
        (Some(a), None) => Some((a, a)),
        _ => None,
    }
}

/// A draft is stale when it lost its place on a head move, or when its file is no longer part of the review's diff.
fn is_stale(d: &Draft, diff: Option<&DiffIndex>) -> bool {
    d.stale || matches!((&d.file, diff), (Some(f), Some(ix)) if !ix.has_file(f))
}

/// The JSON of one draft: the same keys in `list`, `show` and `export --format json`.
fn draft_row(d: &Draft, diff: Option<&DiffIndex>) -> Map<String, Value> {
    let lines = lines_of(d);
    let commentable = match (&d.file, diff) {
        (None, _) => Some(true),
        (Some(f), Some(ix)) => ix.place(f, lines, d.old_side).commentable(),
        (Some(_), None) => None,
    };
    let mut r = Map::new();
    r.insert("id".into(), json!(d.id));
    r.insert("path".into(), json!(d.file));
    r.insert(
        "scope".into(),
        json!(scope_name(d.file.is_some(), lines.is_some())),
    );
    r.insert("start_line".into(), json!(lines.map(|l| l.0)));
    r.insert("end_line".into(), json!(lines.map(|l| l.1)));
    r.insert("lines".into(), json!(lines.map(|l| lines_text(l.0, l.1))));
    r.insert("side".into(), json!(lines.map(|_| side_name(d.old_side))));
    r.insert("author".into(), json!(if d.ai { "ai" } else { "you" }));
    r.insert("ai".into(), json!(d.ai));
    r.insert("stale".into(), json!(is_stale(d, diff)));
    r.insert("commentable".into(), json!(commentable));
    r.insert("body".into(), json!(d.body));
    r
}

fn first_line(body: &str, max: usize) -> String {
    let l = body.lines().next().unwrap_or("");
    if l.chars().count() > max {
        format!(
            "{}…",
            l.chars().take(max.saturating_sub(1)).collect::<String>()
        )
    } else {
        l.to_string()
    }
}

// ---- inputs ----

fn read_stdin() -> CliResult<String> {
    let mut s = String::new();
    std::io::stdin()
        .read_to_string(&mut s)
        .map_err(|e| CliError::invalid_input(format!("cannot read standard input: {e}")))?;
    Ok(s)
}

/// The text of a `--...-file` argument; `-` is standard input, as it is for the text arguments.
pub(crate) fn read_file(p: &std::path::Path) -> CliResult<String> {
    if p.as_os_str() == "-" {
        return read_stdin();
    }
    std::fs::read_to_string(p)
        .map_err(|e| CliError::not_found(format!("cannot read {}: {e}", p.display())))
}

/// The text of a body from `BODY` (`-` is stdin) or `--body-file`; `None` when neither was given.
fn body_input(m: &ArgMatches) -> CliResult<Option<String>> {
    let text = match (
        m.get_one::<String>("body"),
        m.get_one::<PathBuf>("body_file"),
    ) {
        (Some(b), _) if b == "-" => Some(read_stdin()?),
        (Some(b), _) => Some(b.clone()),
        (None, Some(f)) => Some(read_file(f)?),
        (None, None) => None,
    };
    Ok(text.map(|t| t.trim_end_matches(['\n', '\r']).to_string()))
}

fn clean_path(p: &str) -> CliResult<String> {
    let p = p.trim().trim_start_matches("./");
    if p.is_empty() || p.starts_with('/') {
        return Err(CliError::invalid_input(format!(
            "--path '{p}' must be a path inside the repository, like src/lib.rs"
        )));
    }
    Ok(p.to_string())
}

// ---- add ----

/// What `comment add` (and the old `draft`) writes.
pub(crate) struct AddSpec {
    pub path: Option<String>,
    pub lines: Option<(u32, u32)>,
    pub old_side: bool,
    pub body: String,
    pub suggest: Option<String>,
    pub ai: bool,
    pub dedupe: bool,
}

/// Saves one draft (or reports the existing one with `dedupe`) and prints the result. Warns `anchor_not_in_diff` when the lines are
/// not rows of the diff; the draft is saved anyway.
pub(crate) fn add_draft(ctx: &mut Ctx, o: &Opened, spec: AddSpec) -> CliResult {
    let body = match &spec.suggest {
        Some(s) => perusal_session::with_suggestion(&spec.body, s),
        None => spec.body.clone(),
    };
    let side = spec.lines.is_some() && spec.old_side;
    let place = match (&spec.path, &o.diff) {
        (None, _) => Placement::General,
        (Some(p), Some(ix)) => ix.place(p, spec.lines, side),
        (Some(_), None) => Placement::Unknown,
    };
    let what = place_text(spec.path.as_deref(), spec.lines, side);
    match place {
        Placement::OutsideDiff => ctx.out.warn("anchor_not_in_diff", &format!("{what} is not a row of the diff; the draft is kept and `submit` folds it into the summary")),
        Placement::FileNotInDiff => ctx.out.warn("anchor_not_in_diff", &format!("{} is not changed by this review; the draft is kept and `submit` folds it into the summary", spec.path.as_deref().unwrap_or(""))),
        _ => {}
    }
    let commentable = place.commentable();
    let mut v = json!({"path": spec.path, "start_line": spec.lines.map(|l| l.0), "end_line": spec.lines.map(|l| l.1),
        "side": spec.lines.map(|_| side_name(side)), "scope": scope_name(spec.path.is_some(), spec.lines.is_some()), "ai": spec.ai, "commentable": commentable, "body": body});
    let tail = match commentable {
        Some(true) if spec.path.is_some() => " · commentable",
        Some(false) => " · not in the diff",
        _ => "",
    };
    let st = ctx.out.style();
    if spec.dedupe {
        if let Some(id) = o
            .store
            .find_draft(o.id, spec.path.as_deref(), spec.lines, &body, side)
            .map_err(db)?
        {
            v["id"] = json!(id);
            v["created"] = json!(false);
            v["duplicate"] = json!(true);
            ctx.out.doc(
                v,
                format!("= draft #{id} already exists, nothing added  {what}\n"),
            );
            return Ok(());
        }
    }
    if ctx.g.dry_run {
        v["created"] = json!(false);
        v["dry_run"] = json!(true);
        ctx.out
            .doc(v, format!("dry run: would add a draft on {what}{tail}\n"));
        return Ok(());
    }
    let id = o
        .store
        .add_draft_side(o.id, spec.path.as_deref(), spec.lines, &body, spec.ai, side)
        .map_err(db)?;
    v["id"] = json!(id);
    v["created"] = json!(true);
    v["duplicate"] = json!(false);
    ctx.out.doc(
        v,
        format!(
            "{} draft {}  {what}{tail}\n",
            st.green("✓"),
            st.bold(&format!("#{id}"))
        ),
    );
    ctx.out.hint("perusal-cli comment list");
    Ok(())
}

fn add(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    let path = m
        .get_one::<String>("path")
        .map(|p| clean_path(p))
        .transpose()?;
    let old_side = m.get_flag("old");
    let lines = match (m.get_one::<u32>("line"), m.get_one::<String>("lines")) {
        (Some(n), _) => Some((*n, *n)),
        (None, Some(r)) => Some(perusal_session::parse_lines(r).map_err(|e| {
            CliError::invalid_input(format!("--lines: {e}"))
                .hint("a line (--line 44) or a range (--lines 88-92)")
        })?),
        (None, None) => None,
    };
    if old_side && lines.is_none() {
        return Err(
            CliError::invalid_input("--old needs the lines it refers to")
                .hint("e.g. --path src/a.rs --line 12 --old"),
        );
    }
    let suggest = match m.get_one::<String>("suggest") {
        None => None,
        Some(_) if lines.is_none() => return Err(CliError::invalid_input(
            "a suggestion replaces the anchored lines, so it needs --path and --line or --lines",
        )
        .hint("--path src/a.rs --lines 88-92 --suggest 'new code'")),
        Some(_) if old_side => {
            return Err(CliError::invalid_input(
                "a suggestion replaces lines of the new code; it cannot go on the old side",
            ))
        }
        Some(s) if s == "-" => {
            if m.get_one::<String>("body").is_some_and(|b| b == "-") {
                return Err(CliError::invalid_input(
                    "only one of BODY and --suggest can read standard input",
                ));
            }
            Some(read_stdin()?)
        }
        Some(s) => Some(s.clone()),
    };
    let body = body_input(m)?.unwrap_or_default();
    if body.trim().is_empty() && suggest.is_none() {
        return Err(CliError::invalid_input("a comment needs text").hint("perusal-cli comment add --path src/a.rs --line 44 'text'  (or `-` to read stdin, or --body-file FILE)"));
    }
    let o = open(ctx)?;
    add_draft(
        ctx,
        &o,
        AddSpec {
            path,
            lines,
            old_side,
            body,
            suggest,
            ai: m.get_flag("ai"),
            dedupe: m.get_flag("dedupe"),
        },
    )
}

// ---- list, show ----

fn list(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    let o = open(ctx)?;
    let glob = m.get_one::<String>("path");
    let whole_file = m.get_flag("whole_file");
    let (ai, human, general, stale) = (
        m.get_flag("ai"),
        m.get_flag("human"),
        m.get_flag("general"),
        m.get_flag("stale"),
    );
    let mut rows = vec![];
    for d in o.store.drafts(o.id).map_err(db)? {
        if glob.is_some_and(|g| {
            !d.file
                .as_deref()
                .is_some_and(|f| perusal_session::glob_match(g, f))
        }) || (ai && !d.ai)
            || (human && d.ai)
            || (general && d.file.is_some())
            || (whole_file && (d.file.is_none() || d.start_line.is_some()))
            || (stale && !is_stale(&d, o.diff.as_ref()))
        {
            continue;
        }
        rows.push(draft_row(&d, o.diff.as_ref()));
    }
    for r in &mut rows {
        let place = match (r["path"].as_str(), r["lines"].as_str()) {
            (Some(p), Some(l)) => {
                format!("{p}:{l}{}", if r["side"] == "old" { " (old)" } else { "" })
            }
            (Some(p), None) => format!("{p} (whole file)"),
            _ => "general".into(),
        };
        r.insert("where".into(), json!(place));
        r.insert(
            "text".into(),
            json!(first_line(r["body"].as_str().unwrap_or(""), 70)),
        );
    }
    ctx.out.rows(
        vec![
            Col::new("id", "ID").right(),
            Col::new("where", "WHERE"),
            Col::new("author", "BY"),
            Col::new("text", "COMMENT"),
        ],
        rows,
    );
    ctx.out.hint("perusal-cli comment show <ID>");
    Ok(())
}

fn find(o: &Opened, id: i64) -> CliResult<Draft> {
    o.store.draft(o.id, id).map_err(db)?.ok_or_else(|| {
        CliError::not_found(format!("no draft #{id} in this review"))
            .hint("perusal-cli comment list")
    })
}

fn show(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    let o = open(ctx)?;
    let d = find(&o, *m.get_one::<i64>("id").unwrap())?;
    let mut v = Value::Object(draft_row(&d, o.diff.as_ref()));
    let code = match (&d.file, lines_of(&d), &o.diff) {
        (Some(f), Some(l), Some(ix)) => ix.excerpt(f, l, d.old_side),
        _ => vec![],
    };
    v["code"] = json!(code
        .iter()
        .map(|(n, t)| json!({"line": n, "text": t}))
        .collect::<Vec<_>>());
    let st = ctx.out.style();
    let mut h = format!(
        "{}  {}{}{}\n",
        st.bold(&format!("draft #{}", d.id)),
        place_text(d.file.as_deref(), lines_of(&d), d.old_side),
        if d.ai { "  (AI)" } else { "" },
        if is_stale(&d, o.diff.as_ref()) {
            "  (stale: needs a new place)"
        } else {
            ""
        }
    );
    if !code.is_empty() {
        let w = code.last().map_or(1, |(n, _)| n.to_string().len());
        h.push('\n');
        for (n, t) in &code {
            h.push_str(&st.dim(&format!("  {n:>w$} | {t}\n")));
        }
    }
    h.push_str(&format!("\n{}\n", d.body));
    ctx.out.doc(v, h);
    Ok(())
}

// ---- edit, delete ----

fn edit(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    let id = *m.get_one::<i64>("id").unwrap();
    let body = body_input(m)?.ok_or_else(|| {
        CliError::invalid_input("edit needs the new text").hint(format!(
            "perusal-cli comment edit {id} 'new text'  (or `-` for stdin, or --body-file FILE)"
        ))
    })?;
    if body.trim().is_empty() {
        return Err(CliError::invalid_input(
            "the new text is empty; use `comment delete` to remove a draft",
        ));
    }
    let o = open(ctx)?;
    find(&o, id)?;
    if ctx.g.dry_run {
        ctx.out.doc(
            json!({"id": id, "updated": false, "dry_run": true}),
            format!("dry run: would replace the text of draft #{id}\n"),
        );
        return Ok(());
    }
    o.store.edit_draft_in(o.id, id, &body).map_err(db)?;
    ctx.out.doc(
        json!({"id": id, "updated": true}),
        format!("{} draft #{id} updated\n", ctx.out.style().green("✓")),
    );
    Ok(())
}

fn delete(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    let o = open(ctx)?;
    let (ai, all) = (m.get_flag("ai"), m.get_flag("all"));
    let drafts = o.store.drafts(o.id).map_err(db)?;
    if ai || all {
        let n = drafts.iter().filter(|d| all || d.ai).count();
        let (scope, word) = if all {
            (DraftScope::All, "draft")
        } else {
            (DraftScope::Ai, "AI draft")
        };
        if n == 0 {
            ctx.out
                .doc(json!({"deleted": 0}), format!("no {word}s to delete\n"));
            return Ok(());
        }
        if ctx.g.dry_run {
            ctx.out.doc(
                json!({"deleted": 0, "would_delete": n, "dry_run": true}),
                format!(
                    "dry run: would delete {n} {word}{}\n",
                    if n == 1 { "" } else { "s" }
                ),
            );
            return Ok(());
        }
        ctx.confirm(&format!(
            "Delete {n} {word}{} of this review",
            if n == 1 { "" } else { "s" }
        ))?;
        let n = o.store.delete_drafts(o.id, scope).map_err(db)?;
        ctx.out.doc(
            json!({"deleted": n}),
            format!(
                "{} deleted {n} {word}{}\n",
                ctx.out.style().green("✓"),
                if n == 1 { "" } else { "s" }
            ),
        );
        return Ok(());
    }
    let ids: Vec<i64> = m.get_many::<i64>("ids").unwrap().copied().collect();
    let missing: Vec<String> = ids
        .iter()
        .filter(|i| !drafts.iter().any(|d| d.id == **i))
        .map(|i| format!("#{i}"))
        .collect();
    if !missing.is_empty() {
        return Err(CliError::not_found(format!(
            "no draft {} in this review; nothing was deleted",
            missing.join(", ")
        ))
        .hint("perusal-cli comment list"));
    }
    if ctx.g.dry_run {
        ctx.out.doc(
            json!({"deleted": 0, "would_delete": ids, "dry_run": true}),
            format!(
                "dry run: would delete {} draft{}\n",
                ids.len(),
                if ids.len() == 1 { "" } else { "s" }
            ),
        );
        return Ok(());
    }
    let mut gone = vec![];
    for id in ids {
        if o.store.delete_draft_in(o.id, id).map_err(db)? {
            gone.push(id);
        }
    }
    ctx.out.doc(
        json!({"deleted": gone.len(), "ids": gone}),
        format!(
            "{} deleted {} draft{}\n",
            ctx.out.style().green("✓"),
            gone.len(),
            if gone.len() == 1 { "" } else { "s" }
        ),
    );
    Ok(())
}

// ---- import, export ----

fn import(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    let file = m.get_one::<PathBuf>("file").unwrap();
    let text = read_file(file)?;
    let items = perusal_session::parse_import(&text, m.get_flag("ai")).map_err(|e| {
        let mut item = json!({"index": e.index, "path": e.path});
        if e.index.is_none() {
            item = Value::Null;
        }
        let msg = match e.index {
            Some(i) => format!("items[{i}]{}: {}; nothing was imported", e.path.as_deref().map(|p| format!(" ({p})")).unwrap_or_default(), e.message),
            None => format!("{}; nothing was imported", e.message),
        };
        let err = CliError::invalid_input(msg).hint("each item: {\"path\":\"src/a.rs\",\"start_line\":44,\"end_line\":44,\"body\":\"...\",\"severity\":\"major\"}  (perusal-cli guide comments)");
        if item.is_null() { err } else { err.item(item) }
    })?;
    let o = open(ctx)?;
    let dedupe = m.get_flag("dedupe");
    let existing = o.store.drafts(o.id).map_err(db)?;
    let mut keep: Vec<NewDraft> = vec![];
    let mut skipped = 0;
    for (i, d) in items.into_iter().enumerate() {
        if dedupe {
            let same = |e: &Draft| {
                e.file == d.file
                    && lines_of(e) == d.lines
                    && e.body == d.body
                    && (e.old_side == d.old_side || d.file.is_none())
            };
            let in_batch = keep.iter().any(|k| {
                k.file == d.file
                    && k.lines == d.lines
                    && k.body == d.body
                    && k.old_side == d.old_side
            });
            if existing.iter().any(same) || in_batch {
                skipped += 1;
                continue;
            }
        }
        if let (Some(p), Some(ix)) = (&d.file, &o.diff) {
            match ix.place(p, d.lines, d.old_side) {
                Placement::OutsideDiff | Placement::FileNotInDiff => ctx.out.warn("anchor_not_in_diff", &format!("items[{i}] {} is not a row of the diff; kept, `submit` folds it into the summary", place_text(Some(p), d.lines, d.old_side))),
                _ => {}
            }
        }
        keep.push(d);
    }
    if ctx.g.dry_run {
        ctx.out.doc(
            json!({"added": 0, "would_add": keep.len(), "skipped": skipped, "dry_run": true}),
            format!(
                "dry run: would add {} draft{} ({skipped} skipped as duplicates)\n",
                keep.len(),
                if keep.len() == 1 { "" } else { "s" }
            ),
        );
        return Ok(());
    }
    let ids = o.store.add_drafts(o.id, &keep).map_err(db)?;
    let n = ids.len();
    let extra = if skipped > 0 {
        format!(" ({skipped} skipped as duplicates)")
    } else {
        String::new()
    };
    ctx.out.doc(
        json!({"added": n, "skipped": skipped, "ids": ids}),
        format!(
            "{} added {n} draft{}{extra}\n",
            ctx.out.style().green("✓"),
            if n == 1 { "" } else { "s" }
        ),
    );
    ctx.out.hint("perusal-cli comment list");
    Ok(())
}

fn export(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    let o = open(ctx)?;
    export_to(
        ctx,
        &o,
        m.get_one::<String>("format").map_or("md", |s| s.as_str()),
        m.get_one::<PathBuf>("out"),
    )
}

/// Writes the drafts as Markdown or JSON to stdout or `out`. The Markdown is the format the first CLI's `export` wrote.
pub(crate) fn export_to(
    ctx: &mut Ctx,
    o: &Opened,
    format: &str,
    out: Option<&PathBuf>,
) -> CliResult {
    let drafts = o.store.drafts(o.id).map_err(db)?;
    let (data, text) = if format == "json" {
        let rows: Vec<Value> = drafts
            .iter()
            .map(|d| Value::Object(draft_row(d, o.diff.as_ref())))
            .collect();
        let text = serde_json::to_string_pretty(&rows)? + "\n";
        (Value::Array(rows), text)
    } else {
        let md = o.store.export_markdown(o.id).map_err(db)?;
        (json!({"markdown": md, "count": drafts.len()}), md)
    };
    match out {
        Some(p) => {
            std::fs::write(p, &text)
                .map_err(|e| CliError::internal(format!("cannot write {}: {e}", p.display())))?;
            ctx.out.doc(
                json!({"path": p, "count": drafts.len()}),
                format!(
                    "{} wrote {} draft{} to {}\n",
                    ctx.out.style().green("✓"),
                    drafts.len(),
                    if drafts.len() == 1 { "" } else { "s" },
                    p.display()
                ),
            );
        }
        None => ctx.out.doc(data, text),
    }
    Ok(())
}
