//! `perusal-cli rules`: the file grouping rules (Settings, Files panel in the app). A rule is a regex with a `(?P<stem>...)` group naming
//! the shared part of the names; files with the same stem batch together. The rules live in `settings.toml`, shared with the app.
use crate::ctx::Ctx;
use crate::error::{CliError, CliResult};
use crate::meta::CommandMetaExt;
use crate::opened::{open, session_err};
use crate::output::{Col, Paint, Row};
use crate::row;
use clap::{Arg, ArgMatches, Command};
use perusal_diff::GroupRule;
use perusal_session::grouping;
use perusal_session::local::OpenOptions;
use serde_json::json;

fn id_arg(help: &'static str) -> Arg {
    Arg::new("id").value_name("ID").required(true).help(help)
}

pub fn command() -> Command {
    Command::new("rules")
        .about("File grouping rules: list, add, remove, enable, disable and test")
        .guide("files")
        .subcommand_required(true)
        .arg_required_else_help(true)
        .subcommand(Command::new("list").about("List grouping rules: id, label, pattern, enabled"))
        .subcommand(
            Command::new("add")
                .about("Add a custom grouping rule; the pattern needs a (?P<stem>...) group naming the shared part")
                .arg(id_arg("A new rule id: letters, digits, '-' and '_'"))
                .arg(Arg::new("label").long("label").value_name("TEXT").help("Description shown in lists"))
                .arg(Arg::new("pattern").long("pattern").value_name("REGEX").required(true).help("Regex with a named group `stem`")),
        )
        .subcommand(Command::new("remove").about("Remove a custom rule (built-in rules can only be disabled)").needs_yes().arg(id_arg("The rule to remove")))
        .subcommand(Command::new("enable").about("Turn a rule on").arg(id_arg("The rule to turn on")))
        .subcommand(Command::new("disable").about("Turn a rule off").arg(id_arg("The rule to turn off")))
        .subcommand(
            Command::new("test")
                .about("Show how a rule would group the files of the current review, before saving it")
                .arg(Arg::new("rule").value_name("PATTERN|ID").required(true).help("A rule id, or a regex with a (?P<stem>...) group")),
        )
}

pub fn run(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    match m.subcommand() {
        Some(("list", _)) => list(ctx),
        Some(("add", s)) => add(ctx, s),
        Some(("remove", s)) => remove(ctx, s),
        Some(("enable", s)) => switch(ctx, s, true),
        Some(("disable", s)) => switch(ctx, s, false),
        Some(("test", s)) => test(ctx, s),
        _ => Err(CliError::invalid_input("rules needs a subcommand")),
    }
}

/// settings.toml must parse before we rewrite it: the loader falls back to defaults on a broken file, and saving those would erase the user's settings.
fn save(settings: &perusal_app::settings::Settings) -> CliResult {
    if let Ok(text) = std::fs::read_to_string(perusal_session::settings_path()) {
        if let Err(e) = toml::from_str::<toml::Value>(&text) {
            return Err(CliError::invalid_input(format!(
                "{} does not parse ({e}), so it was not changed",
                perusal_session::settings_path().display()
            ))
            .hint("fix or delete that file first"));
        }
    }
    perusal_session::try_save_settings(settings).map_err(session_err)
}

fn rule_row(r: &GroupRule) -> Row {
    row! {"id" => r.id, "label" => r.label, "pattern" => r.pattern, "enabled" => r.enabled, "builtin" => r.builtin}
}

fn list(ctx: &mut Ctx) -> CliResult {
    let s = perusal_session::load_settings();
    fn dim_no(v: &str) -> Paint {
        if v == "no" {
            Paint::Dim
        } else {
            Paint::Plain
        }
    }
    ctx.out.rows(
        vec![
            Col::new("id", "ID"),
            Col::new("enabled", "ON").paint(dim_no),
            Col::new("builtin", "BUILT-IN").paint(dim_no),
            Col::new("label", "LABEL"),
            Col::new("pattern", "PATTERN"),
        ],
        s.group_rules.iter().map(rule_row).collect(),
    );
    ctx.out.hint("perusal-cli rules test <ID>");
    Ok(())
}

fn add(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    let id = m.get_one::<String>("id").expect("required");
    let mut s = perusal_session::load_settings();
    grouping::add_rule(
        &mut s.group_rules,
        id,
        m.get_one::<String>("label").map(String::as_str).unwrap_or(""),
        m.get_one::<String>("pattern").expect("required"),
    )
    .map_err(|e| session_err(e).hint("perusal-cli rules test '<PATTERN>' checks a pattern against the current review"))?;
    if !ctx.g.dry_run {
        save(&s)?;
    }
    let rule = s.group_rules.last().expect("just added");
    let human = format!("{}added rule {id}", if ctx.g.dry_run { "dry run: would have " } else { "" });
    ctx.out.doc(json!({"rule": rule_row(rule), "dry_run": ctx.g.dry_run}), human);
    ctx.out.hint(&format!("perusal-cli rules test {id}"));
    Ok(())
}

fn remove(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    let id = m.get_one::<String>("id").expect("required");
    let mut s = perusal_session::load_settings();
    // refuse a built-in rule before asking anything
    let mut probe = s.group_rules.clone();
    let rule = grouping::remove_rule(&mut probe, id).map_err(session_err)?;
    if ctx.g.dry_run {
        ctx.out.doc(json!({"removed": rule_row(&rule), "dry_run": true}), format!("dry run: would remove rule {id}"));
        return Ok(());
    }
    ctx.confirm(&format!("Remove the grouping rule '{id}' ({})", rule.label))?;
    s.group_rules = probe;
    save(&s)?;
    ctx.out.doc(json!({"removed": rule_row(&rule), "dry_run": false}), format!("removed rule {id}"));
    Ok(())
}

fn switch(ctx: &mut Ctx, m: &ArgMatches, on: bool) -> CliResult {
    let id = m.get_one::<String>("id").expect("required");
    let mut s = perusal_session::load_settings();
    let changed = grouping::set_rule_enabled(&mut s.group_rules, id, on).map_err(session_err)?;
    if changed && !ctx.g.dry_run {
        save(&s)?;
    }
    let word = if on { "enabled" } else { "disabled" };
    let human = match (changed, ctx.g.dry_run) {
        (false, _) => format!("rule {id} was already {word}"),
        (true, true) => format!("dry run: would have {word} rule {id}"),
        (true, false) => format!("{word} rule {id}"),
    };
    ctx.out.doc(json!({"id": id, "enabled": on, "changed": changed, "dry_run": ctx.g.dry_run}), human);
    Ok(())
}

fn test(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    let what = m.get_one::<String>("rule").expect("required");
    let settings = perusal_session::load_settings();
    let rule = match settings.group_rules.iter().find(|r| &r.id == what) {
        Some(r) => r.clone(),
        None => GroupRule { id: "(pattern)".into(), label: "the pattern you gave".into(), pattern: what.clone(), enabled: true, builtin: false },
    };
    let op = open(ctx, None, &OpenOptions::default())?;
    let files = &op.local.vm.files;
    let t = grouping::test_rule(files, &rule).map_err(|e| {
        let ce = session_err(e);
        if settings.group_rules.iter().any(|r| &r.id == what) { ce } else { ce.hint("pass a rule id from `perusal-cli rules list`, or a regex with a (?P<stem>...) group") }
    })?;
    let grouped: usize = t.groups.iter().map(|g| g.files.len()).sum();
    let mut text = format!(
        "{} matches {} of {} files and puts {} of them in {} batch{}\n",
        rule.id,
        t.matched,
        files.len(),
        grouped,
        t.groups.len(),
        if t.groups.len() == 1 { "" } else { "es" }
    );
    for g in &t.groups {
        text.push_str(&format!("  {}\n", ctx.out.style().bold(&g.stem)));
        for &i in &g.files {
            text.push_str(&format!("    {}\n", files[i].path));
        }
    }
    let data = json!({
        "rule": {"id": rule.id, "pattern": rule.pattern, "enabled": rule.enabled},
        "files": files.len(), "matched": t.matched, "grouped": grouped,
        "groups": t.groups.iter().map(|g| json!({"stem": g.stem, "files": g.files.iter().map(|&i| files[i].path.clone()).collect::<Vec<_>>()})).collect::<Vec<_>>(),
    });
    ctx.out.doc(data, text);
    Ok(())
}
