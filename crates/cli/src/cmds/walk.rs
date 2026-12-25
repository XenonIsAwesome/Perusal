//! `perusal-cli walk`: a guided review for a person at a terminal, one batch at a time. It is `batch next` in a loop with the diff
//! shown: same view model, same saved position and viewed marks, so the desktop app continues where the walk stopped. As in the
//! app, moving on never marks a batch viewed; `v` does.
use crate::ctx::Ctx;
use crate::error::{CliError, CliResult};
use crate::meta::CommandMetaExt;
use crate::opened::{open, session_err, Opened};
use crate::output::Style;
use crate::wizard::prompt::{Item, Prompter, Stop, Terminal, TextPrompt};
use clap::{Arg, ArgAction, ArgMatches, Command};
use perusal_session::grouping::{self, Move};
use perusal_session::local::OpenOptions;
use perusal_session::reading::{self, DiffOptions, DraftNote, Scope, ScopeKind};
use perusal_session::{DiffIndex, Placement};
use std::io::Write;
use std::sync::Arc;

/// Diff rows shown per batch; `diff <PATH>` shows the rest.
const MAX_ROWS: usize = 2000;
const KEYS: &str = "Enter/n next · b back · v viewed · c comment · d diff again · q quit";

pub fn command() -> Command {
    Command::new("walk")
        .about("Review batch by batch in the terminal: diff, next, back, viewed, comment (people only)")
        .guide("files")
        .human_only()
        .exit_codes(&[0, 1, 2, 3])
        .arg(
            Arg::new("unviewed")
                .long("unviewed")
                .action(ArgAction::SetTrue)
                .help("Start at, and only stop on, batches with a file left to view"),
        )
        .arg(
            Arg::new("pager")
                .long("pager")
                .value_name("CMD")
                .help("Pager for long diffs (default: $PAGER)"),
        )
}

/// How a walk behaves.
#[derive(Debug, Default, Clone)]
pub struct WalkOptions {
    pub unviewed: bool,
    pub pager: Option<String>,
}

pub fn run(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    if !(ctx.tty.stdin && ctx.tty.stderr && ctx.tty.stdout) {
        return Err(CliError::needs_terminal("walk"));
    }
    if ctx.out.is_json() {
        return Err(
            CliError::invalid_input("walk is for people and has no JSON output")
                .hint("perusal-cli batch next --json"),
        );
    }
    let o = WalkOptions {
        unviewed: m.get_flag("unviewed"),
        pager: if ctx.g.no_pager {
            None
        } else {
            m.get_one::<String>("pager")
                .cloned()
                .or_else(|| std::env::var("PAGER").ok().filter(|p| !p.trim().is_empty()))
        },
    };
    let color = ctx.out.style().on;
    drive(ctx, &mut Terminal { color }, &o)
}

/// The loop itself, with the prompts behind a trait so tests can script them.
pub fn drive(ctx: &mut Ctx, prompter: &mut dyn Prompter, o: &WalkOptions) -> CliResult {
    let mut op = open(ctx, None, &OpenOptions::default())?;
    op.navigation(ctx, None)?;
    if op.local.vm.batch_count() == 0 {
        return Err(
            CliError::not_found("no files in the saved view, so there is nothing to walk")
                .hint("perusal-cli review view --clear"),
        );
    }
    let dry = ctx.g.dry_run;
    if dry {
        say(ctx, "dry run: nothing is saved")?;
    }
    if o.unviewed && batch_viewed(&op) {
        step(ctx, &mut op, true, o)?;
    }
    if !dry {
        grouping::save_position(&op.store, &op.local.vm).map_err(session_err)?;
    }
    let mut show = true;
    loop {
        if show {
            screen(ctx, &op, o)?;
        }
        show = true;
        let asked = prompter.text(TextPrompt {
            question: "walk",
            help: KEYS,
            validate: Arc::new(|s| match s.trim() {
                "" | "n" | "b" | "v" | "c" | "d" | "q" => Ok(()),
                _ => Err(format!("unknown key: {KEYS}")),
            }),
            path: false,
        });
        let key = match asked {
            Ok(k) => k,
            Err(Stop::Cancelled) => break,
            Err(Stop::Failed(m)) => return Err(CliError::internal(m)),
        };
        match key.trim() {
            "" | "n" => step(ctx, &mut op, true, o)?,
            "b" => step(ctx, &mut op, false, o)?,
            "d" => {}
            "v" => {
                toggle_viewed(ctx, &mut op)?;
                show = false;
            }
            "c" => {
                match comment(ctx, &op, prompter) {
                    Ok(m) => say(ctx, &m)?,
                    Err(Asked::Stop(Stop::Cancelled)) => say(ctx, "no comment saved")?,
                    Err(Asked::Stop(Stop::Failed(m))) => return Err(CliError::internal(m)),
                    Err(Asked::Cli(e)) => return Err(e),
                }
                show = false;
            }
            "q" => break,
            _ => {
                say(ctx, KEYS)?;
                show = false;
            }
        }
    }
    let (viewed, total) = op.progress(false);
    say(
        ctx,
        &format!("{viewed} of {total} files viewed. Drafts stay on this machine until `perusal-cli submit`."),
    )
}

fn say(ctx: &mut Ctx, text: &str) -> CliResult {
    ctx.out.event(serde_json::Value::Null, text)
}

fn batch_viewed(op: &Opened) -> bool {
    let vm = &op.local.vm;
    vm.current_batch().iter().all(|&i| vm.files[i].viewed)
}

/// `next` or `back`, saved like `batch next|back`.
fn step(ctx: &mut Ctx, op: &mut Opened, forward: bool, o: &WalkOptions) -> CliResult {
    let dry = ctx.g.dry_run;
    let mv: Move = if forward {
        grouping::next(&mut op.local.vm, &op.store, false, o.unviewed, dry)
    } else {
        grouping::back(&mut op.local.vm, &op.store, dry)
    }
    .map_err(session_err)?;
    if mv.all_viewed {
        say(ctx, "every batch is viewed")?;
    } else if mv.at_start {
        say(ctx, "this is the first batch")?;
    } else if mv.stayed {
        say(ctx, "there is only one batch")?;
    } else if mv.wrapped {
        say(ctx, "past the last batch: back to the first")?;
    }
    Ok(())
}

/// The eye checkbox: the whole batch becomes viewed, or unviewed when all of it already is.
fn toggle_viewed(ctx: &mut Ctx, op: &mut Opened) -> CliResult {
    let v = !batch_viewed(op);
    let batch = op.local.vm.current_batch().to_vec();
    let n = batch.len();
    for i in batch {
        if ctx.g.dry_run {
            op.local.vm.files[i].viewed = v;
        } else {
            op.local.vm.set_viewed(&op.store, i, v);
        }
    }
    let (viewed, total) = op.progress(false);
    say(
        ctx,
        &format!(
            "{n} file{} {} · {viewed} of {total} viewed",
            if n == 1 { "" } else { "s" },
            if v { "viewed" } else { "not viewed" }
        ),
    )
}

fn db(e: impl std::fmt::Display) -> CliError {
    CliError::internal(format!("database: {e}"))
}

/// The revisions on screen: the whole review, or the saved commit scope.
fn saved_scope(op: &Opened) -> CliResult<Scope> {
    let l = &op.local;
    let saved = op.store.position(l.id).map_err(db)?.and_then(|(_, r)| r);
    reading::resolve_scope(&l.repo, &l.base, &l.rev, None, None, saved).map_err(session_err)
}

/// Prints the current batch and its diff.
fn screen(ctx: &mut Ctx, op: &Opened, o: &WalkOptions) -> CliResult {
    let l = &op.local;
    let scope = saved_scope(op)?;
    let whole = scope.kind == ScopeKind::Review;
    let opts = DiffOptions {
        context: Some(3),
        ignore_whitespace: op.settings.hide_whitespace,
        words: false,
        anchors: whole,
    };
    let in_scope = if whole {
        vec![]
    } else {
        reading::scope_files(&l.repo, &scope).map_err(session_err)?
    };
    let mut diffs: Vec<_> =
        l.vm.current_batch()
            .iter()
            .filter_map(|&i| {
                let f = &l.vm.files[i];
                let f = if whole {
                    Some(f)
                } else {
                    in_scope.iter().find(|x| x.path == f.path)
                }?;
                Some(reading::file_diff(
                    &l.repo,
                    &scope.base,
                    &scope.head,
                    f,
                    &opts,
                ))
            })
            .collect();
    if whole {
        let notes: Vec<DraftNote> = op
            .store
            .drafts(l.id)
            .map_err(db)?
            .into_iter()
            .map(|d| DraftNote {
                id: d.id,
                file: d.file,
                lines: d.start_line.zip(d.end_line),
                body: d.body,
                ai: d.ai,
                old_side: d.old_side,
                stale: d.stale,
            })
            .collect();
        for d in &mut diffs {
            reading::interleave_drafts(d, &notes);
        }
    }
    let omitted = reading::truncate(&mut diffs, MAX_ROWS);
    let s: Style = ctx.out.style();
    let (viewed, total) = op.progress(false);
    let mut text = format!(
        "\n{} {} / {}   {} of {} files viewed{}\n",
        s.bold("batch"),
        l.vm.cursor + 1,
        l.vm.batch_count(),
        viewed,
        total,
        if batch_viewed(op) {
            format!("   {}", s.green("✓ this batch is viewed"))
        } else {
            String::new()
        }
    );
    text.push_str(&crate::cmds::diff::render(
        &diffs, &scope, &s, false, 0, false,
    ));
    if omitted > 0 {
        text.push_str(&format!(
            "{omitted} rows left out: perusal-cli diff <PATH> --max-lines 0\n"
        ));
    }
    let long = text.lines().count()
        > std::env::var("LINES")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(50);
    if let (true, Some(pager)) = (long, &o.pager) {
        if page(pager, &text) {
            return Ok(());
        }
    }
    say(ctx, text.trim_end_matches('\n'))
}

fn page(pager: &str, text: &str) -> bool {
    use std::process::{Command, Stdio};
    let Ok(mut child) = Command::new("sh")
        .args(["-c", pager])
        .env(
            "LESS",
            std::env::var("LESS").unwrap_or_else(|_| "FRX".into()),
        )
        .stdin(Stdio::piped())
        .spawn()
    else {
        return false;
    };
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(text.as_bytes());
    }
    child.wait().is_ok_and(|s| s.success())
}

enum Asked {
    Stop(Stop),
    Cli(CliError),
}
impl From<Stop> for Asked {
    fn from(s: Stop) -> Asked {
        Asked::Stop(s)
    }
}

/// Asks for a file, lines and text, and saves one draft (as `comment add` does).
fn comment(ctx: &mut Ctx, op: &Opened, prompter: &mut dyn Prompter) -> Result<String, Asked> {
    let l = &op.local;
    let paths: Vec<String> =
        l.vm.current_batch()
            .iter()
            .map(|&i| l.vm.files[i].path.clone())
            .collect();
    let mut items: Vec<Item> = paths.iter().map(Item::new).collect();
    items.push(Item::new("general comment (no file)"));
    let path = paths
        .get(prompter.select("Comment on", "", &items, 0)?)
        .cloned();
    let mut lines = None;
    let mut old = false;
    if path.is_some() {
        let text = prompter.text(TextPrompt {
            question: "Line or range (empty: the whole file)",
            help: "44 or 88-92",
            validate: Arc::new(|s| perusal_session::parse_lines(s).map(drop)),
            path: false,
        })?;
        if !text.trim().is_empty() {
            lines = Some(
                perusal_session::parse_lines(&text)
                    .map_err(|e| Asked::Cli(CliError::invalid_input(e)))?,
            );
            old = prompter.confirm("On the old (removed) side?", "", false)?;
        }
        // drafts are anchored to the review's head, the numbers on screen to the scoped commit
        let scope = saved_scope(op).map_err(Asked::Cli)?;
        if let (true, Some(range), Some(p)) = (scope.kind != ScopeKind::Review, lines, &path) {
            let mapped = (!old)
                .then(|| reading::lines_at_head(&l.repo, &scope.head, &l.rev, p, range))
                .flatten();
            if mapped.is_none() {
                return Ok("not saved: those lines are not in the review's head (a later commit changed them). \
                           Clear the scope with `perusal-cli commits scope --clear` and comment there"
                    .into());
            }
            lines = mapped;
        }
    }
    let body = prompter.text(TextPrompt {
        question: "Comment (empty: cancel)",
        help: "",
        validate: Arc::new(|_| Ok(())),
        path: false,
    })?;
    if body.trim().is_empty() {
        return Ok("no comment saved".into());
    }
    if ctx.g.dry_run {
        return Ok("dry run: the comment is not saved".into());
    }
    let id = op
        .store
        .add_draft_side(l.id, path.as_deref(), lines, body.trim_end(), false, old)
        .map_err(|e| Asked::Cli(db(e)))?;
    let outside = path.as_deref().is_some_and(|p| {
        matches!(
            DiffIndex::new(&l.repo, &l.base, &l.rev).place(p, lines, old),
            Placement::OutsideDiff
        )
    });
    Ok(format!(
        "draft #{id} saved{}",
        if outside {
            " (not a row of the diff: `submit` folds it into the summary)"
        } else {
            ""
        }
    ))
}
