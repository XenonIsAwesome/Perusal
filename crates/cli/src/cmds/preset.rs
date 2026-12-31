//! `perusal-cli preset`: saved filter and sort presets, global and per project. They live in `presets.toml`, the file the desktop
//! app reads and writes, through the `perusal-session` loaders. The project of a command is the one of the review it would work
//! on (`-r`, `PERUSAL_REVIEW`, the current review, the working directory): the origin remote, else the repository path.
use crate::ctx::Ctx;
use crate::error::{CliError, CliResult};
use crate::meta::CommandMetaExt;
use crate::opened::{self, open, session_err};
use crate::output::{Col, Paint};
use crate::row;
use crate::target::{self, Target};
use clap::{Arg, ArgAction, ArgMatches, Command};
use perusal_core::presets::{normalize_remote, Preset, Presets, Scope};
use perusal_session::local::{self, OpenOptions};
use perusal_session::remote_review;
use serde_json::{json, Value};

fn name_arg(required: bool, help: &'static str) -> Arg {
    Arg::new("name")
        .value_name("NAME")
        .required(required)
        .help(help)
}

fn flag(id: &'static str, help: &'static str) -> Arg {
    Arg::new(id).long(id).action(ArgAction::SetTrue).help(help)
}

/// `--project` / `--global`, mutually exclusive.
fn scoped(cmd: Command, project: &'static str, global: &'static str) -> Command {
    cmd.arg(flag("project", project).conflicts_with("global"))
        .arg(flag("global", global))
}

pub fn command() -> Command {
    Command::new("preset")
        .about("Saved filter and sort presets, global and per project")
        .guide("filter")
        .subcommand_required(true)
        .arg_required_else_help(true)
        .subcommand(scoped(
            Command::new("list").about("List the presets of both scopes with the defaults marked"),
            "Only this project's presets",
            "Only the global presets",
        ))
        .subcommand(scoped(
            Command::new("show").about("Print one preset's filter and sort").arg(name_arg(true, "A preset name, or `default`")),
            "Look in this project only",
            "Look in the global presets only",
        ))
        .subcommand(scoped(
            Command::new("save")
                .about("Save a filter and sort under a name (replaces a preset of that name)")
                .arg(name_arg(true, "The preset name"))
                .arg(Arg::new("filter").long("filter").value_name("EXPR").help("The filter"))
                .arg(Arg::new("sort").long("sort").value_name("EXPR").allow_hyphen_values(true).help("The sort")),
            "Save for this project",
            "Save globally (the default)",
        ))
        .subcommand(scoped(
            Command::new("delete").about("Remove a preset").needs_yes().arg(name_arg(true, "The preset to remove")),
            "Remove it from this project",
            "Remove it from the global presets (the default)",
        ))
        .subcommand(scoped(
            Command::new("default")
                .about("Show or set the preset that applies by itself; a project default wins over the global one")
                .arg(name_arg(false, "The preset to make the default; leave it out to show the defaults"))
                .arg(flag("clear", "Remove the default").conflicts_with("name")),
            "This project's default",
            "The global default (what setting and clearing change without --project)",
        ))
        .subcommand(scoped(
            Command::new("apply")
                .about("Make a preset the saved view of the current review")
                .arg(name_arg(true, "A preset name, or `default`")),
            "Take the project's preset",
            "Take the global preset",
        ))
        .subcommand(Command::new("resolve").about("Print the preset `default` means here: the project's default, else the global one"))
}

pub fn run(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    match m.subcommand() {
        Some(("list", s)) => list(ctx, s),
        Some(("show", s)) => show(ctx, s),
        Some(("save", s)) => save(ctx, s),
        Some(("delete", s)) => delete(ctx, s),
        Some(("default", s)) => default(ctx, s),
        Some(("apply", s)) => apply(ctx, s),
        Some(("resolve", _)) => resolve(ctx),
        _ => Err(CliError::invalid_input("preset needs a subcommand")),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Which {
    Project,
    Global,
}

impl Which {
    fn word(self) -> &'static str {
        match self {
            Which::Project => "project",
            Which::Global => "global",
        }
    }
}

fn which(m: &ArgMatches) -> Option<Which> {
    if m.get_flag("project") {
        Some(Which::Project)
    } else if m.get_flag("global") {
        Some(Which::Global)
    } else {
        None
    }
}

/// The project key of the review a command would work on, without opening (indexing) it. `None` when nothing names a review.
fn project_key(ctx: &mut Ctx) -> CliResult<Option<String>> {
    let found = target::resolve(&opened::sources(ctx, None));
    let resolved = match found {
        Ok(r) => r,
        Err(e) if ctx.g.review.is_some() => return Err(e),
        Err(_) => return Ok(None),
    };
    let project = match &resolved.target {
        Target::Remote(mr) => Some(remote_review::project_of(mr)),
        Target::Local { repo, .. } => repo.as_deref().map(local::project_of_repo),
        t @ (Target::Saved(_) | Target::Last) => {
            let store = ctx.open_store()?;
            let row = opened::row_of(ctx, &store, t)?;
            match local::parse_local_key(&row.key) {
                Some((repo, _)) => Some(local::project_of_repo(&repo)),
                None => Some(remote_review::project_of(
                    &remote_review::mr_of_key(&row.key).map_err(session_err)?,
                )),
            }
        }
    };
    Ok(project.map(|p| normalize_remote(&p)))
}

fn need_project(ctx: &mut Ctx) -> CliResult<String> {
    project_key(ctx)?.ok_or_else(|| {
        CliError::invalid_input("no project here: --project needs a repository or a review")
            .hint("run it inside a repository, or name a review with -r")
    })
}

fn preset_err(e: perusal_session::Error) -> CliError {
    let broken = e.kind() == perusal_session::ErrorKind::InvalidInput;
    let e = session_err(e);
    if broken {
        e.hint(format!(
            "fix or delete {}",
            perusal_session::presets_path().display()
        ))
    } else {
        e
    }
}

fn load() -> CliResult<Presets> {
    perusal_session::try_load_presets().map_err(preset_err)
}

/// Applies one change to presets.toml; `--dry-run` applies it to a copy and writes nothing.
fn edit<T>(ctx: &Ctx, change: impl FnOnce(&mut Presets) -> T) -> CliResult<(Presets, T)> {
    if ctx.g.dry_run {
        let mut p = load()?;
        let out = change(&mut p);
        return Ok((p, out));
    }
    perusal_session::update_presets(change).map_err(preset_err)
}

fn scope<'a>(p: &'a Presets, project: Option<&str>) -> Option<&'a Scope> {
    match project {
        Some(k) => p.projects.get(k),
        None => Some(&p.global),
    }
}

/// A preset by name, the project's own first; `default` is what applies here. `only` restricts the search to one scope.
fn find(
    p: &Presets,
    project: Option<&str>,
    only: Option<Which>,
    name: &str,
) -> CliResult<(Which, String, Preset)> {
    let project = project.filter(|_| only != Some(Which::Global));
    let scopes = [
        (Which::Project, project.and_then(|k| p.projects.get(k))),
        (
            Which::Global,
            (only != Some(Which::Project)).then_some(&p.global),
        ),
    ];
    for (w, s) in scopes {
        let Some(s) = s else { continue };
        let wanted = if name == "default" {
            s.default.as_deref()
        } else {
            Some(name)
        };
        if let Some((n, pr)) = wanted.and_then(|n| s.presets.get_key_value(n)) {
            return Ok((w, n.clone(), pr.clone()));
        }
    }
    let message = if name == "default" {
        "there is no default preset (neither for this project nor global)".to_string()
    } else {
        format!("there is no preset named '{name}'")
    };
    Err(CliError::not_found(message).hint("perusal-cli preset list"))
}

fn value(w: Which, name: &str, p: &Preset, s: &Presets, project: Option<&str>) -> Value {
    let default = scope(s, project.filter(|_| w == Which::Project))
        .and_then(|s| s.default.as_deref())
        == Some(name);
    json!({"name": name, "scope": w.word(), "default": default, "filter": p.filter, "sort": p.sort})
}

fn text(w: Which, name: &str, p: &Preset) -> String {
    let or_none = |s: &str| {
        if s.is_empty() {
            "(none)".to_string()
        } else {
            s.to_string()
        }
    };
    format!(
        "{name} ({})\n  filter  {}\n  sort    {}",
        w.word(),
        or_none(&p.filter),
        or_none(&p.sort)
    )
}

fn list(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    let only = which(m);
    let project = match only {
        Some(Which::Project) => Some(need_project(ctx)?),
        Some(Which::Global) => None,
        None => project_key(ctx)?,
    };
    let p = load()?;
    let mut rows = vec![];
    let scopes = [
        (
            Which::Project,
            project.as_deref().and_then(|k| p.projects.get(k)),
        ),
        (
            Which::Global,
            (only != Some(Which::Project)).then_some(&p.global),
        ),
    ];
    for (w, s) in scopes {
        let Some(s) = s else { continue };
        for (name, pr) in &s.presets {
            rows.push(row! {"scope" => w.word(), "name" => name, "default" => s.default.as_ref() == Some(name), "filter" => pr.filter, "sort" => pr.sort});
        }
    }
    fn dim_no(v: &str) -> Paint {
        if v == "no" {
            Paint::Dim
        } else {
            Paint::Plain
        }
    }
    ctx.out.rows(
        vec![
            Col::new("scope", "SCOPE"),
            Col::new("name", "NAME"),
            Col::new("default", "DEFAULT").paint(dim_no),
            Col::new("filter", "FILTER"),
            Col::new("sort", "SORT"),
        ],
        rows,
    );
    Ok(())
}

fn show(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    let name = m.get_one::<String>("name").expect("required");
    let only = which(m);
    let project = match only {
        Some(Which::Project) => Some(need_project(ctx)?),
        Some(Which::Global) => None,
        None => project_key(ctx)?,
    };
    let p = load()?;
    let (w, name, pr) = find(&p, project.as_deref(), only, name)?;
    ctx.out.doc(
        value(w, &name, &pr, &p, project.as_deref()),
        text(w, &name, &pr),
    );
    Ok(())
}

fn resolve(ctx: &mut Ctx) -> CliResult {
    let project = project_key(ctx)?;
    let p = load()?;
    let (w, name, pr) = find(&p, project.as_deref(), None, "default")?;
    let mut v = value(w, &name, &pr, &p, project.as_deref());
    v["project"] = json!(project);
    ctx.out.doc(v, text(w, &name, &pr));
    Ok(())
}

/// The scope a writing command changes: global unless `--project`.
fn write_scope(ctx: &mut Ctx, m: &ArgMatches) -> CliResult<(Which, Option<String>)> {
    Ok(if which(m) == Some(Which::Project) {
        (Which::Project, Some(need_project(ctx)?))
    } else {
        (Which::Global, None)
    })
}

fn save(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    let name = m
        .get_one::<String>("name")
        .expect("required")
        .trim()
        .to_string();
    if name.is_empty() || name == "default" {
        return Err(CliError::invalid_input(
            "a preset needs a name other than `default`, which means \"the one that applies\"",
        ));
    }
    let get = |id: &str| {
        m.get_one::<String>(id)
            .map(|s| s.trim().to_string())
            .unwrap_or_default()
    };
    let pr = Preset {
        filter: get("filter"),
        sort: get("sort"),
    };
    if pr.filter.is_empty() && pr.sort.is_empty() {
        return Err(CliError::invalid_input(
            "nothing to save: give --filter, --sort or both",
        ));
    }
    perusal_filter::check_filter(&pr.filter)
        .map_err(|e| super::filter::parse_failure(ctx, &pr.filter, e))?;
    perusal_filter::check_sort(&pr.sort)
        .map_err(|e| super::filter::parse_failure(ctx, &pr.sort, e))?;
    let (w, project) = write_scope(ctx, m)?;
    let (p, replaced) = edit(ctx, |p| {
        let replaced = scope(p, project.as_deref()).is_some_and(|s| s.presets.contains_key(&name));
        p.save(project.as_deref(), &name, pr.clone());
        replaced
    })?;
    let mut v = value(w, &name, &pr, &p, project.as_deref());
    v["replaced"] = json!(replaced);
    v["dry_run"] = json!(ctx.g.dry_run);
    let verb = match (ctx.g.dry_run, replaced) {
        (true, _) => "dry run: would save",
        (false, true) => "replaced",
        (false, false) => "saved",
    };
    ctx.out.doc(v, format!("{verb} {}", text(w, &name, &pr)));
    Ok(())
}

fn delete(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    let name = m.get_one::<String>("name").expect("required");
    let (w, project) = write_scope(ctx, m)?;
    let p = load()?;
    if !scope(&p, project.as_deref()).is_some_and(|s| s.presets.contains_key(name)) {
        return Err(
            CliError::not_found(format!("there is no {} preset named '{name}'", w.word()))
                .hint("perusal-cli preset list (--project removes a project preset)"),
        );
    }
    if !ctx.g.dry_run {
        ctx.confirm(&format!("Delete the {} preset '{name}'", w.word()))?;
        // `edit` reads the file again: the desktop app may have written it while we were asking
        edit(ctx, |p| p.remove(project.as_deref(), name))?;
    }
    let verb = if ctx.g.dry_run {
        "dry run: would delete"
    } else {
        "deleted"
    };
    ctx.out.doc(
        json!({"name": name, "scope": w.word(), "dry_run": ctx.g.dry_run}),
        format!("{verb} {} preset {name}", w.word()),
    );
    Ok(())
}

fn default(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    let name = m.get_one::<String>("name");
    if name.is_none() && !m.get_flag("clear") {
        return show_defaults(ctx, which(m));
    }
    let (w, project) = write_scope(ctx, m)?;
    let missing = |n: &String| {
        CliError::not_found(format!("there is no {} preset named '{n}'", w.word())).hint(format!(
            "a default must be a preset of the same scope: perusal-cli preset save <NAME> --{}",
            w.word()
        ))
    };
    let exists = |p: &Presets, n: &str| {
        scope(p, project.as_deref()).is_some_and(|s| s.presets.contains_key(n))
    };
    let p = load()?;
    if let Some(n) = name.filter(|n| !exists(&p, n)) {
        return Err(missing(n));
    }
    let (_, set) = edit(ctx, |p| {
        // it may have been deleted since it was checked
        if name.is_some_and(|n| !exists(p, n)) {
            return false;
        }
        p.set_default(project.as_deref(), name.map(String::as_str));
        p.projects
            .retain(|_, s| !s.presets.is_empty() || s.default.is_some());
        true
    })?;
    if let Some(n) = name.filter(|_| !set) {
        return Err(missing(n));
    }
    let done = match name {
        Some(n) => format!("{n} is the {} default", w.word()),
        None => format!("cleared the {} default", w.word()),
    };
    let human = if ctx.g.dry_run {
        format!("dry run, not saved: {done}")
    } else {
        done
    };
    ctx.out.doc(
        json!({"scope": w.word(), "default": name, "dry_run": ctx.g.dry_run}),
        human,
    );
    Ok(())
}

fn show_defaults(ctx: &mut Ctx, only: Option<Which>) -> CliResult {
    let project = match only {
        Some(Which::Project) => Some(need_project(ctx)?),
        Some(Which::Global) => None,
        None => project_key(ctx)?,
    };
    let p = load()?;
    let of_project = project
        .as_deref()
        .and_then(|k| p.projects.get(k))
        .and_then(|s| s.default.clone());
    let global = p
        .global
        .default
        .clone()
        .filter(|_| only != Some(Which::Project));
    let line = |d: &Option<String>| d.clone().unwrap_or_else(|| "(none)".into());
    let human = match only {
        Some(Which::Project) => format!("project  {}", line(&of_project)),
        Some(Which::Global) => format!("global   {}", line(&global)),
        None => format!("project  {}\nglobal   {}", line(&of_project), line(&global)),
    };
    ctx.out
        .doc(json!({"project": of_project, "global": global}), human);
    Ok(())
}

fn apply(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    let name = m.get_one::<String>("name").expect("required");
    let p = load()?;
    let op = open(ctx, None, &OpenOptions::default())?;
    let project = normalize_remote(&op.project);
    let (w, name, pr) = find(&p, Some(&project), which(m), name)?;
    perusal_session::select::validate(&op.local.vm.files, &pr.filter, &pr.sort)
        .map_err(|e| session_err(e).hint("perusal-cli filter check <EXPR> shows where"))?;
    if !ctx.g.dry_run {
        op.store
            .set_ui(op.local.id, &pr.filter, &pr.sort)
            .map_err(|e| CliError::internal(format!("database: {e}")))?;
    }
    let mut v = value(w, &name, &pr, &p, Some(&project));
    v["dry_run"] = json!(ctx.g.dry_run);
    let verb = if ctx.g.dry_run {
        "dry run: would apply"
    } else {
        "applied"
    };
    ctx.out.doc(v, format!("{verb} {}", text(w, &name, &pr)));
    ctx.out.hint("perusal-cli files --saved");
    Ok(())
}
