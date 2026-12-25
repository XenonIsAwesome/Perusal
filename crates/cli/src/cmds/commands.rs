//! `perusal-cli commands`: the machine-readable command tree, generated from the same clap definitions as `--help`.
//!
//! Schema 1 (inside the usual `--json` envelope, under `data`): `schema`, `name`, `version`, `global_options[{long, short?, value?, env?}]`,
//! `exit_codes{"0": "ok", ...}` and `commands[{path, summary, args[{name, required, accepts_stdin}], options[{long, short?, value?}],
//! posts_to_host, needs_yes_without_tty, human_only, guide, exit_codes[]}]`. An option only a person can use also has `human_only: true`. Only additive changes happen within one schema number.
//! The metadata comes from `crate::meta` (groups set it on their clap commands).
use crate::ctx::Ctx;
use crate::error::{CliResult, Code};
use crate::meta::{ArgMeta, CommandMetaExt};
use crate::output::{Col, Row, SCHEMA};
use clap::{Arg, ArgAction, ArgMatches, Command};
use serde_json::{json, Map, Value};

pub fn command() -> Command {
    Command::new("commands").about("Machine-readable command tree: names, arguments, options, exit codes and which commands post to a host").guide("basics")
}

pub fn run(ctx: &mut Ctx, _m: &ArgMatches) -> CliResult {
    let schema = schema(&crate::app::root());
    if ctx.out.is_json() {
        ctx.out.doc(schema, "");
        return Ok(());
    }
    // human: one line per command with the flags worth seeing
    let rows: Vec<Row> = schema["commands"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|c| {
            let path = c["path"]
                .as_array()
                .map(|p| {
                    p.iter()
                        .filter_map(Value::as_str)
                        .collect::<Vec<_>>()
                        .join(" ")
                })
                .unwrap_or_default();
            let mut flags = vec![];
            if c["posts_to_host"] == true {
                flags.push("posts");
            } else if c["needs_yes_without_tty"] == true {
                flags.push("needs --yes");
            }
            if c["human_only"] == true {
                flags.push("people only");
            }
            let mut r = Map::new();
            r.insert("command".into(), json!(path));
            r.insert("flags".into(), json!(flags.join(", ")));
            r.insert("summary".into(), c["summary"].clone());
            r
        })
        .collect();
    ctx.out.rows(
        vec![
            Col::new("command", "COMMAND"),
            Col::new("flags", "FLAGS"),
            Col::new("summary", "SUMMARY"),
        ],
        rows,
    );
    ctx.out.hint("perusal-cli commands --json");
    Ok(())
}

/// The value name shown for an option or argument: its declared value name, else the id.
fn value_name(a: &Arg) -> String {
    a.get_value_names()
        .and_then(|v| v.first())
        .map(|s| s.to_string())
        .unwrap_or_else(|| a.get_id().as_str().to_uppercase())
}

fn takes_value(a: &Arg) -> bool {
    !matches!(
        a.get_action(),
        ArgAction::SetTrue
            | ArgAction::SetFalse
            | ArgAction::Count
            | ArgAction::Help
            | ArgAction::HelpShort
            | ArgAction::HelpLong
            | ArgAction::Version
    )
}

fn option_json(a: &Arg, with_env: bool) -> Value {
    let mut o = Map::new();
    if let Some(l) = a.get_long() {
        o.insert("long".into(), json!(format!("--{l}")));
    }
    if let Some(s) = a.get_short() {
        o.insert("short".into(), json!(format!("-{s}")));
    }
    if takes_value(a) {
        o.insert("value".into(), json!(value_name(a)));
    }
    if with_env {
        if let Some(e) = a.get_env() {
            o.insert("env".into(), json!(e.to_string_lossy()));
        }
    }
    if a.is_human_only() {
        o.insert("human_only".into(), json!(true));
    }
    Value::Object(o)
}

fn exit_code_names() -> Value {
    let mut m = Map::new();
    m.insert("0".into(), json!("ok"));
    let mut by: std::collections::BTreeMap<i32, Vec<&str>> = Default::default();
    for c in Code::ALL {
        by.entry(c.exit()).or_default().push(c.as_str());
    }
    for (exit, names) in by {
        m.insert(exit.to_string(), json!(names.join(", ")));
    }
    Value::Object(m)
}

/// The exit codes a command can end with: its own list, else 0, 1, 2 and (when it posts) 4 to 7.
fn exit_codes(meta: &crate::meta::CommandMeta) -> Vec<i32> {
    let mut v: Vec<i32> = match meta.exit_codes {
        Some(c) => c.to_vec(),
        None if meta.posts_to_host => vec![0, 1, 2, 4, 5, 6, 7],
        None if meta.needs_yes_without_tty => vec![0, 1, 2, 7],
        None => vec![0, 1, 2],
    };
    v.sort_unstable();
    v.dedup();
    v
}

fn entry(cmd: &Command, path: &[String], guide: Option<&str>) -> Value {
    let meta = cmd.meta();
    let visible = |a: &&Arg| !a.is_hide_set() && !a.is_global_set();
    let args: Vec<Value> = cmd.get_arguments().filter(visible).filter(|a| a.is_positional()).map(|a| {
        json!({"name": value_name(a), "required": a.is_required_set(), "accepts_stdin": a.reads_stdin()})
    }).collect();
    let options: Vec<Value> = cmd
        .get_arguments()
        .filter(visible)
        .filter(|a| !a.is_positional())
        .map(|a| option_json(a, false))
        .collect();
    let summary = cmd.get_about().map(|s| s.to_string()).unwrap_or_default();
    json!({
        "path": path,
        "summary": summary.lines().next().unwrap_or(""),
        "args": args,
        "options": options,
        "posts_to_host": meta.posts_to_host,
        "needs_yes_without_tty": meta.needs_yes_without_tty,
        "human_only": meta.human_only,
        "guide": guide,
        "exit_codes": exit_codes(&meta),
    })
}

/// Commands people can run: every visible command without subcommands, and every group that also runs on its own.
fn walk(cmd: &Command, path: &mut Vec<String>, guide: Option<&str>, out: &mut Vec<Value>) {
    for sub in cmd.get_subcommands().filter(|s| !s.is_hide_set()) {
        path.push(sub.get_name().to_string());
        let g = sub.meta().guide.or(guide);
        let has_subs = sub.get_subcommands().any(|s| !s.is_hide_set());
        if !has_subs || !sub.is_subcommand_required_set() {
            out.push(entry(sub, path, g));
        }
        walk(sub, path, g, out);
        path.pop();
    }
}

/// The schema document for the command tree rooted at `root` (hidden commands and arguments are left out).
pub fn schema(root: &Command) -> Value {
    let globals: Vec<Value> = root
        .get_arguments()
        .filter(|a| a.is_global_set() && !a.is_hide_set())
        .map(|a| option_json(a, true))
        .collect();
    let mut commands = vec![];
    walk(root, &mut vec![], None, &mut commands);
    json!({
        "schema": SCHEMA,
        "name": root.get_name(),
        "version": env!("CARGO_PKG_VERSION"),
        "global_options": globals,
        "exit_codes": exit_code_names(),
        "commands": commands,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::meta::{ArgMeta, CommandMetaExt};

    fn tree() -> Command {
        Command::new("tool")
            .arg(
                Arg::new("json")
                    .long("json")
                    .global(true)
                    .action(ArgAction::SetTrue)
                    .env("T_JSON"),
            )
            .subcommand(
                Command::new("grp")
                    .about("A group. More text.")
                    .guide("g1")
                    .subcommand_required(true)
                    .subcommand(
                        Command::new("post")
                            .posts_to_host()
                            .about("Posts")
                            .arg(Arg::new("body").required(true).accepts_stdin())
                            .arg(Arg::new("to").long("to").short('t').value_name("WHO")),
                    )
                    .subcommand(Command::new("own").guide("g2").about("Own guide")),
            )
            .subcommand(
                Command::new("both")
                    .about("Runs alone and has a child")
                    .subcommand(Command::new("child")),
            )
            .subcommand(Command::new("secret").hide(true))
    }

    fn cmd<'a>(s: &'a Value, path: &[&str]) -> &'a Value {
        s["commands"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["path"] == json!(path))
            .unwrap_or_else(|| panic!("{path:?} missing"))
    }

    #[test]
    fn leaves_and_self_running_groups_are_listed_hidden_ones_are_not() {
        let s = schema(&tree());
        let paths: Vec<_> = s["commands"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c["path"].to_string())
            .collect();
        assert_eq!(
            paths,
            [
                r#"["grp","post"]"#,
                r#"["grp","own"]"#,
                r#"["both"]"#,
                r#"["both","child"]"#
            ]
        );
    }

    #[test]
    fn metadata_arguments_options_and_inherited_guide() {
        let s = schema(&tree());
        let p = cmd(&s, &["grp", "post"]);
        assert_eq!(
            (
                &p["posts_to_host"],
                &p["needs_yes_without_tty"],
                &p["guide"]
            ),
            (&json!(true), &json!(true), &json!("g1"))
        );
        assert_eq!(
            p["args"],
            json!([{"name": "BODY", "required": true, "accepts_stdin": true}])
        );
        assert_eq!(
            p["options"],
            json!([{"long": "--to", "short": "-t", "value": "WHO"}])
        );
        assert_eq!(p["exit_codes"], json!([0, 1, 2, 4, 5, 6, 7]));
        assert_eq!(cmd(&s, &["grp", "own"])["guide"], "g2");
        assert_eq!(cmd(&s, &["both"])["guide"], Value::Null);
        assert_eq!(cmd(&s, &["grp", "own"])["exit_codes"], json!([0, 1, 2]));
        assert_eq!(cmd(&s, &["grp", "own"])["summary"], "Own guide");
    }

    #[test]
    fn global_options_carry_their_environment_variable() {
        let s = schema(&tree());
        assert_eq!(
            s["global_options"],
            json!([{"long": "--json", "env": "T_JSON"}])
        );
    }

    #[test]
    fn exit_code_names_group_codes_that_share_a_status() {
        let s = schema(&tree());
        assert_eq!(s["exit_codes"]["0"], "ok");
        assert_eq!(s["exit_codes"]["2"], "invalid_input, needs_terminal");
        assert_eq!(s["exit_codes"]["11"], "timeout");
    }
}
