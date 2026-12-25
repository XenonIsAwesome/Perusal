//! `perusal-cli ai`: the user's own agent CLIs on a review. Ask about a selection, run a full review into AI drafts, generate
//! filters, sorts and grouping rules, read the chat and edit the prompt templates. Running agents, the code snapshot, importing
//! findings and validating answers live in `perusal_session::ai`; this group only parses arguments and prints.
use crate::ctx::Ctx;
use crate::error::{CliError, CliResult, Code};
use crate::meta::{ArgMeta, CommandMetaExt};
use crate::opened::{open, session_err, Opened};
use crate::output::{Col, Row};
use crate::row;
use clap::{Arg, ArgAction, ArgMatches, Command};
use perusal_agents::{CtxDraft, CtxThread, GenKind, PromptKind, ReviewContext};
use perusal_session::ai::{self, About, AgentEvent, AgentSpec, AiError, Replace};
use perusal_session::local::OpenOptions;
use perusal_session::select::{Fallback, Selection};
use perusal_session::Severity;
use serde_json::{json, Value};
use std::io::Read;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Duration;

const EXITS: &[i32] = &[0, 1, 2, 3, 5, 8];

fn value(id: &'static str, name: &'static str, help: &'static str) -> Arg {
    Arg::new(id).long(id).value_name(name).help(help)
}

fn flag(id: &'static str, help: &'static str) -> Arg {
    Arg::new(id).long(id).action(ArgAction::SetTrue).help(help)
}

/// `--agent`, `--model`, `--effort`, `--timeout`, shared by the commands that run an agent.
fn run_args(c: Command) -> Command {
    c.arg(value("agent", "NAME", "claude, gemini, codex or opencode (default: the setting)"))
        .arg(value("model", "NAME", "Model for this call (default: the setting)"))
        .arg(value("effort", "LEVEL", "low, medium, high, a thinking budget, or the agent's variant"))
        .arg(value(
            "timeout",
            "TIME",
            "Stop the agent after this long: minutes, or with a suffix like 90s; 0 is no limit (default: the setting)",
        ))
}

fn stream_arg() -> Arg {
    flag(
        "stream",
        "Print the agent's activity and partial answers as they arrive (always on with --jsonl)",
    )
}

pub fn command() -> Command {
    Command::new("ai")
        .about("Ask, review and generate with your own agent CLIs (read-only; nothing is ever posted)")
        .guide("ai")
        .exit_codes(EXITS)
        .subcommand_required(true)
        .arg_required_else_help(true)
        .subcommand(Command::new("agents").about("Which agent CLIs are installed, their versions, and the model and effort a run would use"))
        .subcommand(
            Command::new("models")
                .about("Models and effort levels of an agent")
                .arg(Arg::new("agent").value_name("AGENT").help("Default: the configured agent")),
        )
        .subcommand(run_args(
            Command::new("ask")
                .about("Ask the agent about the code, in a read-only copy of the reviewed head; the exchange is saved with the review")
                .arg(Arg::new("question").value_name("QUESTION").required(true).help("The question, or - to read it from stdin").accepts_stdin())
                .arg(value("path", "PATH", "The file the question is about"))
                .arg(value("lines", "A-B", "Selected lines (needs --path)").requires("path"))
                .arg(flag("old", "The line numbers are old-side (removed code)").requires("lines"))
                .arg(value("commit", "SHA", "Ask about one commit of the review"))
                .arg(flag("as_draft", "Save the answer as an AI draft on the selection").long("as-draft"))
                .arg(stream_arg())
                .arg(flag("prompt_only", "Print the prompt that would be sent and stop").long("prompt-only")),
        ))
        .subcommand(run_args(
            Command::new("review")
                .about("Full AI review: findings become drafts tagged AI; nothing is posted")
                .arg(value("path", "PATH", "Only these files: a path, folder or quoted glob (repeatable)").action(ArgAction::Append))
                .arg(value("filter", "EXPR", "Only files matching this filter"))
                .arg(flag("replace", "Replace earlier AI drafts (with --path or --filter: those on the reviewed files)"))
                .arg(value("min_severity", "LEVEL", "Keep findings at or above blocker, major, minor or nit").long("min-severity"))
                .arg(flag("dedupe", "Skip findings that are already drafts"))
                .arg(stream_arg())
                .arg(flag("prompt_only", "Print the prompt that would be sent and stop").long("prompt-only")),
        ))
        .subcommand(run_args(
            Command::new("generate")
                .about("Have the agent write a filter, sort or grouping rule; it is checked before it is shown")
                .arg(Arg::new("kind").value_name("KIND").required(true).value_parser(["filter", "sort", "rule"]).help("filter, sort or rule"))
                .arg(Arg::new("request").value_name("REQUEST").required(true).help("What you want, in plain words (- reads stdin)").accepts_stdin())
                .arg(flag("apply", "Save a filter or sort as the review's view, or add the rule to the grouping rules"))
                .arg(stream_arg()),
        ))
        .subcommand(
            Command::new("chat")
                .about("The saved conversation of the review, shared with the desktop app")
                .subcommand_required(true)
                .arg_required_else_help(true)
                .subcommand(Command::new("show").about("Print the conversation"))
                .subcommand(Command::new("new").about("Start a fresh conversation (earlier ones stay in the database)")),
        )
        .subcommand(
            Command::new("prompts")
                .about("The prompt templates sent to agents")
                .subcommand_required(true)
                .arg_required_else_help(true)
                .subcommand(Command::new("list").about("Templates, their placeholders and whether you changed them").arg(flag("path", "Print only the prompts folder")))
                .subcommand(Command::new("show").about("Print the template in effect").arg(kind_arg()))
                .subcommand(
                    Command::new("set")
                        .about("Replace a template with your own")
                        .arg(kind_arg())
                        .arg(Arg::new("text").value_name("TEXT").help("The new template, or - to read stdin").accepts_stdin())
                        .arg(value("file", "FILE", "Read the template from a file").conflicts_with("text")),
                )
                .subcommand(Command::new("reset").about("Go back to the built-in template").arg(kind_arg())),
        )
}

fn kind_arg() -> Arg {
    Arg::new("kind")
        .value_name("KIND")
        .required(true)
        .value_parser(PromptKind::ALL.map(PromptKind::name))
        .help("Which template")
}

pub fn run(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    crate::cmds::config::warn_unreadable(ctx);
    // an agent that Perusal started must not start another one
    let mut dirs = vec![std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))];
    dirs.push(ctx.repo_dir());
    if let Some(d) = ai::inside_snapshot(&dirs) {
        return Err(CliError::new(
            Code::AgentFailed,
            format!("`ai` commands do not run inside an AI snapshot ({}): this process was started by an agent run", d.display()),
        )
        .hint("answer from the files you have; only the user's own shell runs `perusal-cli ai`"));
    }
    match m.subcommand() {
        Some(("agents", _)) => agents(ctx),
        Some(("models", s)) => models(ctx, s),
        Some(("ask", s)) => ask(ctx, s),
        Some(("review", s)) => review(ctx, s),
        Some(("generate", s)) => generate(ctx, s),
        Some(("chat", s)) => chat(ctx, s),
        Some(("prompts", s)) => prompts(ctx, s),
        _ => Err(CliError::invalid_input("ai needs a subcommand")),
    }
}

// ---- errors and arguments ----

fn ai_err(e: AiError) -> CliError {
    match e {
        AiError::Invalid(m) => CliError::invalid_input(m),
        AiError::Missing(p) => CliError::new(
            Code::AgentMissing,
            format!("`{p}` is not installed or not executable"),
        )
        .hint("perusal-cli ai agents lists what is installed; --agent picks another"),
        AiError::Failed(m) => CliError::new(Code::AgentFailed, m).hint(
            "run the agent once by hand to check that it is signed in; --stream shows what it does",
        ),
        e @ AiError::TimedOut(_) => CliError::new(Code::AgentFailed, e.to_string())
            .hint("--timeout 30 (minutes) gives it longer; --path or --filter reviews less"),
        AiError::Cancelled => CliError::new(
            Code::AgentFailed,
            "stopped: the agent was ended and nothing was saved",
        ),
    }
}

fn db(e: impl std::fmt::Display) -> CliError {
    CliError::internal(format!("database: {e}"))
}

fn read_stdin() -> CliResult<String> {
    let mut s = String::new();
    std::io::stdin()
        .read_to_string(&mut s)
        .map_err(|e| CliError::internal(format!("cannot read standard input: {e}")))?;
    Ok(s)
}

fn arg_or_stdin(s: &str) -> CliResult<String> {
    let t = if s == "-" {
        read_stdin()?
    } else {
        s.to_string()
    };
    if t.trim().is_empty() {
        return Err(CliError::invalid_input("the text is empty"));
    }
    Ok(t.trim().to_string())
}

/// `15` is minutes, `90s` and `5m` say so themselves, `0` is no limit.
fn parse_timeout(s: &str) -> CliResult<Option<Duration>> {
    let (n, unit) = match s.strip_suffix('s') {
        Some(n) => (n, 1),
        None => (s.strip_suffix('m').unwrap_or(s), 60),
    };
    let n: u64 = n.parse().map_err(|_| {
        CliError::invalid_input(format!("--timeout: '{s}' is not a time (15, 15m or 90s)"))
    })?;
    Ok((n > 0).then(|| Duration::from_secs(n.saturating_mul(unit))))
}

/// The agent to run and its time limit, from the flags and the settings. Fails early when it is not installed.
fn agent_of(m: &ArgMatches) -> CliResult<(AgentSpec, Option<Duration>)> {
    let s = perusal_session::load_settings();
    let get = |id: &str| m.get_one::<String>(id).map(String::as_str);
    let spec = AgentSpec::from_settings(&s, get("agent"), get("model"), get("effort"))
        .map_err(session_err)?;
    let timeout = match get("timeout") {
        Some(t) => parse_timeout(t)?,
        None => s.agent_timeout(),
    };
    Ok((spec, timeout))
}

/// Set by Ctrl+C, SIGTERM or a closed terminal; the runner then ends the agent.
fn cancel_flag() -> Arc<AtomicBool> {
    let flag = Arc::new(AtomicBool::new(false));
    let f = flag.clone();
    let (ready, wait) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        use tokio::signal::unix::{signal, SignalKind};
        let Ok(rt) = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
        else {
            return;
        };
        rt.block_on(async move {
            let (Ok(mut int), Ok(mut term), Ok(mut hup)) = (
                signal(SignalKind::interrupt()),
                signal(SignalKind::terminate()),
                signal(SignalKind::hangup()),
            ) else {
                return;
            };
            let _ = ready.send(());
            tokio::select! { _ = int.recv() => {}, _ = term.recv() => {}, _ = hup.recv() => {} }
            f.store(true, std::sync::atomic::Ordering::Relaxed);
        });
    });
    let _ = wait.recv();
    flag
}

/// Activity goes to stderr; with `--stream`/`--jsonl` partial answers go to stdout too.
fn on_event(ctx: &mut Ctx, stream: bool, e: AgentEvent) {
    let (kind, text) = match e {
        AgentEvent::Activity(a) => ("activity", a),
        AgentEvent::Text(t) => ("text", t),
        AgentEvent::Final(_) => return,
    };
    if stream && ctx.out.is_json() {
        let _ = ctx.out.event(json!({"type": kind, "text": text}), &text);
    } else if stream && kind == "text" {
        let _ = ctx.out.event(Value::Null, &text);
    } else if stream {
        ctx.out.progress(&format!("  {text}"));
    }
}

// ---- agents, models ----

fn agents(ctx: &mut Ctx) -> CliResult {
    let s = perusal_session::load_settings();
    let rows: Vec<Row> = ai::agents(&s)
        .into_iter()
        .map(|a| {
            row! {
                "agent" => a.agent,
                "label" => a.label,
                "installed" => a.path.is_some(),
                "version" => a.version,
                "configured" => a.configured,
                "model" => a.model,
                "effort" => a.effort,
                "efforts" => a.efforts,
                "path" => a.path,
                "command" => a.command,
            }
        })
        .collect();
    ctx.out.rows(
        vec![
            Col::new("agent", "AGENT"),
            Col::new("installed", "INSTALLED"),
            Col::new("version", "VERSION"),
            Col::new("configured", "CONFIGURED"),
            Col::new("model", "MODEL"),
            Col::new("effort", "EFFORT"),
            Col::new("path", "PATH"),
        ],
        rows,
    );
    ctx.out.hint("perusal-cli ai models <AGENT>");
    Ok(())
}

fn models(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    let s = perusal_session::load_settings();
    let spec = AgentSpec::from_settings(
        &s,
        m.get_one::<String>("agent").map(String::as_str),
        None,
        None,
    )
    .map_err(session_err)?;
    let models = ai::models(&spec).map_err(ai_err)?;
    let efforts = perusal_agents::effort_suggestions(&spec.agent);
    let or_default = |v: &str| {
        if v.is_empty() {
            "(the agent's default)".to_string()
        } else {
            v.to_string()
        }
    };
    let human = format!(
        "{}\n  model    {}\n  effort   {}\n  models   {}\n  efforts  {}\n",
        spec.agent,
        or_default(&spec.model),
        or_default(&spec.effort),
        if models.is_empty() {
            "(none listed; any name the agent accepts)".into()
        } else {
            models.join("  ")
        },
        if efforts.is_empty() {
            "(no effort control)".into()
        } else {
            efforts.join("  ")
        },
    );
    ctx.out.doc(
        json!({"agent": spec.agent, "model": spec.model, "effort": spec.effort, "models": models, "efforts": efforts}),
        human,
    );
    Ok(())
}

// ---- ask ----

fn ask(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    let question = arg_or_stdin(m.get_one::<String>("question").expect("required"))?;
    let lines = m
        .get_one::<String>("lines")
        .map(|r| {
            perusal_session::parse_lines(r)
                .map_err(|e| CliError::invalid_input(format!("--lines: {e}")))
        })
        .transpose()?;
    let about = About {
        path: m
            .get_one::<String>("path")
            .map(|p| p.trim_start_matches("./").to_string()),
        lines,
        old_side: m.get_flag("old"),
        commit: m.get_one::<String>("commit").cloned(),
    };
    let (spec, timeout) = agent_of(m)?;
    let o = open(ctx, None, &OpenOptions::default())?;
    let l = &o.local;
    let asked = ai::resolve_about(&l.repo, &l.base, &l.rev, &about).map_err(session_err)?;
    let history = o.store.messages(l.id).map_err(db)?;
    let prompt = perusal_session::prompts().chat(
        asked.selection.as_ref(),
        &history,
        &format!("{question}{}", asked.context),
    );
    if m.get_flag("prompt_only") {
        ctx.out.doc(json!({"prompt": prompt}), prompt.clone());
        return Ok(());
    }
    ctx.require_network("asking an agent")?;
    spec.program().map_err(ai_err)?;
    let cancel = cancel_flag();
    let dir = ai::prepare_snapshot(&o.data_dir, l.id, &l.repo, &l.rev).map_err(session_err)?;
    let stream = m.get_flag("stream") || ctx.g.jsonl;
    ctx.out
        .progress(&format!("asking {} (Ctrl+C stops it)", spec.agent));
    let answer = ai::run_agent(&spec, &prompt, &dir, timeout, &cancel, &mut |e| {
        on_event(ctx, stream, e)
    })
    .map_err(ai_err)?;

    let as_draft = m.get_flag("as_draft");
    let mut draft = None;
    if !ctx.g.dry_run {
        o.store.add_message(l.id, "user", &question).map_err(db)?;
        o.store.add_message(l.id, "agent", &answer).map_err(db)?;
        if as_draft {
            let (file, range) = (asked.draft_file.as_deref(), asked.draft_lines);
            let old = file.is_some() && about.old_side;
            if lines.is_some() && range.is_none() {
                ctx.out.warn(
                    "lines_not_anchored",
                    "the file changed after that commit, so the draft is not anchored on lines",
                );
            }
            draft = Some(
                o.store
                    .add_draft_side(l.id, file, range, &answer, true, old)
                    .map_err(db)?,
            );
        }
    }
    let note = match (draft, ctx.g.dry_run, as_draft) {
        (Some(id), ..) => format!("saved as AI draft #{id}; nothing was posted"),
        (None, true, _) => "dry run: nothing was saved".to_string(),
        _ => "saved to the review chat; --as-draft turns an answer into a draft on the selection"
            .to_string(),
    };
    // a streamed answer is already on the screen
    let human = if stream && !ctx.out.is_json() {
        String::new()
    } else {
        format!("{answer}\n")
    };
    ctx.out.doc(
        json!({"agent": spec.agent, "question": question, "answer": answer, "draft": draft, "saved": !ctx.g.dry_run}),
        human,
    );
    ctx.out.progress(&note);
    if draft.is_some() {
        ctx.out.hint("perusal-cli comment list --ai");
    }
    Ok(())
}

// ---- review ----

/// The host's discussion for the prompt, so the review does not repeat it. Best effort: offline or signed out means none.
fn host_threads(ctx: &mut Ctx, o: &Opened) -> Vec<CtxThread> {
    let Some(r) = &o.remote else { return vec![] };
    if ctx.g.offline {
        return vec![];
    }
    match perusal_session::threads::fetch(&r.mr) {
        Ok(t) => t
            .iter()
            .map(|t| CtxThread {
                path: t.path.clone(),
                line: t.line,
                resolved: t.resolved,
                comments: t.comments.clone(),
            })
            .collect(),
        Err(e) => {
            ctx.out.warn(
                "threads_unavailable",
                &format!("reviewing without the host's discussion: {e}"),
            );
            vec![]
        }
    }
}

fn review(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    let min = m
        .get_one::<String>("min_severity")
        .map(|s| {
            Severity::parse(s).ok_or_else(|| {
                CliError::invalid_input(format!(
                    "--min-severity: '{s}' is not one of {}",
                    Severity::ALL.join(", ")
                ))
            })
        })
        .transpose()?;
    let sel = Selection {
        paths: m
            .get_many::<String>("path")
            .map(|v| v.cloned().collect())
            .unwrap_or_default(),
        filter: m.get_one::<String>("filter").cloned(),
        ..Default::default()
    };
    let subset = !sel.paths.is_empty() || sel.filter.is_some();
    let (spec, timeout) = agent_of(m)?;
    let mut o = open(ctx, None, &OpenOptions::default())?;
    let picked = o.select(ctx, &sel, Fallback::All)?;
    let files: Vec<&perusal_diff::FileStat> =
        picked.idx.iter().map(|&i| &o.local.vm.files[i]).collect();
    if files.is_empty() {
        return Err(CliError::not_found(
            "no file of the review matches, so there is nothing to review",
        )
        .hint("perusal-cli files --filter <EXPR> shows what matches"));
    }
    let changed: Vec<String> = files.iter().map(|f| f.path.clone()).collect();
    let in_patch: Vec<String> = files
        .iter()
        .flat_map(|f| f.old_path.clone().into_iter().chain([f.path.clone()]))
        .collect();
    let replace = match (m.get_flag("replace"), subset) {
        (false, _) => Replace::No,
        (true, false) => Replace::All,
        (true, true) => Replace::Files(changed.iter().cloned().collect()),
    };
    let l = &o.local;
    let patch = if subset {
        ai::patch_of(&l.repo, &l.base, &l.rev, &in_patch).map_err(session_err)?
    } else {
        perusal_gitops::patch(&l.repo, &l.base, &l.rev).map_err(CliError::internal)?
    };
    let drafts: Vec<CtxDraft> = o
        .store
        .drafts(l.id)
        .map_err(db)?
        .into_iter()
        .filter(|d| !replace.removes(d))
        .map(|d| CtxDraft {
            file: d.file,
            start: d.start_line,
            end: d.end_line,
            body: d.body,
            ai: d.ai,
        })
        .collect();
    let prompt_only = m.get_flag("prompt_only");
    let rctx = ReviewContext {
        mr_url: o.remote.as_ref().map(|r| perusal_session::canonical(&r.mr)),
        threads: if prompt_only {
            vec![]
        } else {
            host_threads(ctx, &o)
        },
        drafts,
    };
    let l = &o.local;
    let prompt = perusal_session::prompts().review(&rctx, &changed, &patch);
    if prompt_only {
        ctx.out.doc(json!({"prompt": prompt}), prompt.clone());
        return Ok(());
    }
    if patch.chars().count() > 60_000 {
        ctx.out.warn("patch_truncated", "the patch is longer than the prompt takes; the agent reads the rest from the files, or review in parts with --path or --filter");
    }
    ctx.require_network("running an AI review")?;
    spec.program().map_err(ai_err)?;
    let cancel = cancel_flag();
    ctx.out.progress("preparing a read-only copy of the code");
    let dir = ai::prepare_snapshot(&o.data_dir, l.id, &l.repo, &l.rev).map_err(session_err)?;
    let stream = m.get_flag("stream") || ctx.g.jsonl;
    ctx.out.progress(&format!(
        "reviewing {} files with {} (Ctrl+C stops it)",
        changed.len(),
        spec.agent
    ));
    let answer = ai::run_agent(&spec, &prompt, &dir, timeout, &cancel, &mut |e| {
        on_event(ctx, stream, e)
    })
    .map_err(ai_err)?;
    let got = ai::import_review(
        &o.store,
        l.id,
        &answer,
        min,
        &replace,
        m.get_flag("dedupe"),
        ctx.g.dry_run,
    )
    .map_err(ai_err)?;
    for f in &got.added {
        if !o.local.vm.files.iter().any(|x| x.path == f.comment.file) {
            ctx.out.warn(
                "anchor_not_in_diff",
                &format!(
                    "{} is not changed by this review; `submit` folds that draft into the summary",
                    f.comment.file
                ),
            );
        }
    }
    let n = got.added.len();
    let plural = if n == 1 { "" } else { "s" };
    if !ctx.g.dry_run {
        let msg = if n == 0 {
            "AI review finished with nothing to flag.".to_string()
        } else {
            format!("AI review added {n} draft comment{plural}, tagged AI. Review, edit or remove them in Drafts.")
        };
        o.store.add_message(l.id, "agent", &msg).map_err(db)?;
    }
    let st = ctx.out.style();
    let mut human = if ctx.g.dry_run {
        format!("dry run: the review found {n} comment{plural}; nothing was saved\n")
    } else {
        format!(
            "{} AI review finished: {n} draft{plural} tagged AI\n",
            st.green("✓")
        )
    };
    for f in &got.added {
        let c = &f.comment;
        let id = f.id.map_or_else(|| "  ".to_string(), |i| format!("#{i}"));
        let first = c.body.lines().next().unwrap_or("");
        human.push_str(&format!(
            "  {id}  {:<7}  {}:{}  {first}\n",
            c.severity, c.file, c.start_line
        ));
    }
    for (count, what) in [
        (got.replaced, "earlier AI drafts replaced"),
        (got.below_severity, "findings below --min-severity left out"),
        (got.duplicates, "duplicates skipped"),
    ] {
        if count > 0 {
            human.push_str(&format!("  {count} {what}\n"));
        }
    }
    let comments: Vec<Value> = got
        .added
        .iter()
        .map(|f| {
            json!({"id": f.id, "path": f.comment.file, "start_line": f.comment.start_line, "end_line": f.comment.end_line,
                "severity": f.comment.severity, "body": f.comment.body})
        })
        .collect();
    ctx.out.doc(
        json!({"agent": spec.agent, "files": changed.len(), "added": if ctx.g.dry_run { 0 } else { n }, "comments": comments,
            "replaced": got.replaced, "below_severity": got.below_severity, "duplicates": got.duplicates, "dry_run": ctx.g.dry_run}),
        human,
    );
    if n > 0 && !ctx.g.dry_run {
        ctx.out.hint("perusal-cli comment list --ai");
    }
    Ok(())
}

// ---- generate ----

fn generate(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    let word = m.get_one::<String>("kind").expect("required").as_str();
    let kind = match word {
        "filter" => GenKind::Filter,
        "sort" => GenKind::Sort,
        _ => GenKind::GroupRule,
    };
    let request = arg_or_stdin(m.get_one::<String>("request").expect("required"))?;
    let (spec, timeout) = agent_of(m)?;
    let apply = m.get_flag("apply");
    // open before the agent runs, so a missing review is said at once
    let view = if apply && kind != GenKind::GroupRule {
        Some(open(ctx, None, &OpenOptions::default())?)
    } else {
        None
    };
    ctx.require_network("asking an agent")?;
    spec.program().map_err(ai_err)?;
    let cancel = cancel_flag();
    let stream = m.get_flag("stream") || ctx.g.jsonl;
    ctx.out
        .progress(&format!("asking {} (Ctrl+C stops it)", spec.agent));
    let v = ai::generate(&spec, kind, &request, timeout, &cancel, &mut |e| {
        on_event(ctx, stream, e)
    })
    .map_err(ai_err)?;
    let applied = apply && !ctx.g.dry_run;
    let mut data = json!({"kind": word, "applied": applied});
    let mut human;
    if kind == GenKind::GroupRule {
        let (label, pattern) = (&v[0], &v[1]);
        data["label"] = json!(label);
        data["pattern"] = json!(pattern);
        human = format!("{label}\n{pattern}\n");
        if applied {
            let id = ai::add_generated_rule(label, pattern).map_err(session_err)?;
            data["id"] = json!(id);
            human.push_str(&format!("added grouping rule {id}\n"));
            ctx.out.hint(&format!("perusal-cli rules test {id}"));
        } else {
            ctx.out.hint("--apply adds it to the grouping rules");
        }
    } else {
        let expr = &v[0];
        data["expr"] = json!(expr);
        human = format!("{expr}\n");
        if let Some(o) = view.filter(|_| applied) {
            let (mut filter, mut sort) = o.store.ui(o.local.id).map_err(db)?.unwrap_or_default();
            if kind == GenKind::Filter {
                filter = expr.clone();
            } else {
                sort = expr.clone();
            }
            o.store.set_ui(o.local.id, &filter, &sort).map_err(db)?;
            human.push_str("saved as the review's view\n");
            ctx.out.hint("perusal-cli files --saved");
        } else if !apply {
            ctx.out.hint("--apply saves it as the review's view");
        }
    }
    ctx.out.doc(data, human);
    Ok(())
}

// ---- chat ----

fn chat(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    let o = open(ctx, None, &OpenOptions::default())?;
    match m.subcommand_name() {
        Some("new") => {
            if !ctx.g.dry_run {
                o.store.new_chat(o.local.id).map_err(db)?;
            }
            let human = if ctx.g.dry_run {
                "dry run: would start a new chat\n"
            } else {
                "started a new chat\n"
            };
            ctx.out.doc(json!({"new": !ctx.g.dry_run}), human);
        }
        _ => {
            let messages = o.store.messages(o.local.id).map_err(db)?;
            let st = ctx.out.style();
            let mut human = String::new();
            for (role, text) in &messages {
                let who = if role == "user" { "You" } else { "Agent" };
                human.push_str(&format!("{}\n{text}\n\n", st.bold(who)));
            }
            if messages.is_empty() {
                human = "no messages yet\n".into();
                ctx.out.hint("perusal-cli ai ask <QUESTION>");
            }
            let data: Vec<Value> = messages
                .iter()
                .map(|(r, t)| json!({"role": r, "text": t}))
                .collect();
            ctx.out.doc(json!({"messages": data}), human);
        }
    }
    Ok(())
}

// ---- prompts ----

fn kind_of(m: &ArgMatches) -> PromptKind {
    PromptKind::parse(m.get_one::<String>("kind").expect("required")).expect("value_parser")
}

fn prompts(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    match m.subcommand() {
        Some(("list", s)) => {
            if s.get_flag("path") {
                let dir = perusal_session::prompts_dir();
                ctx.out
                    .doc(json!({"path": dir}), format!("{}\n", dir.display()));
                return Ok(());
            }
            let rows = PromptKind::ALL
                .into_iter()
                .map(|k| {
                    let p = ai::prompt_info(k);
                    row! {"kind" => k.name(), "overridden" => p.overridden, "placeholders" => k.fields(), "path" => p.path}
                })
                .collect();
            ctx.out.rows(
                vec![
                    Col::new("kind", "KIND"),
                    Col::new("overridden", "CHANGED"),
                    Col::new("placeholders", "PLACEHOLDERS"),
                    Col::new("path", "FILE"),
                ],
                rows,
            );
            ctx.out.hint("perusal-cli ai prompts show <KIND>");
        }
        Some(("show", s)) => {
            let k = kind_of(s);
            let (p, text) = (ai::prompt_info(k), ai::prompt_text(k));
            ctx.out.doc(
                json!({"kind": k.name(), "overridden": p.overridden, "placeholders": k.fields(), "path": p.path, "text": text}),
                text.clone(),
            );
        }
        Some(("set", s)) => {
            let k = kind_of(s);
            let text = match (s.get_one::<String>("file"), s.get_one::<String>("text")) {
                (Some(f), _) => std::fs::read_to_string(f)
                    .map_err(|e| CliError::not_found(format!("cannot read {f}: {e}")))?,
                (None, Some(t)) if t == "-" => read_stdin()?,
                (None, Some(t)) => t.clone(),
                (None, None) => {
                    return Err(CliError::invalid_input(
                        "set needs the new template: TEXT, - or --file",
                    ))
                }
            };
            let unknown = ai::set_prompt(k, &text, ctx.g.dry_run).map_err(session_err)?;
            for u in &unknown {
                ctx.out.warn(
                    "unknown_placeholder",
                    &format!("{{{{{u}}}}} is not filled in by the {} template", k.name()),
                );
            }
            let verb = if ctx.g.dry_run {
                "dry run: would replace"
            } else {
                "replaced"
            };
            ctx.out.doc(
                json!({"kind": k.name(), "unknown_placeholders": unknown, "dry_run": ctx.g.dry_run}),
                format!("{verb} the {} template\n", k.name()),
            );
        }
        Some(("reset", s)) => {
            let k = kind_of(s);
            if !ctx.g.dry_run {
                ai::reset_prompt(k).map_err(session_err)?;
            }
            let verb = if ctx.g.dry_run {
                "dry run: would reset"
            } else {
                "reset"
            };
            ctx.out.doc(
                json!({"kind": k.name(), "dry_run": ctx.g.dry_run}),
                format!("{verb} the {} template to the built-in one\n", k.name()),
            );
        }
        _ => return Err(CliError::invalid_input("ai prompts needs a subcommand")),
    }
    Ok(())
}
