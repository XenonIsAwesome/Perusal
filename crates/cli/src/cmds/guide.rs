//! `perusal-cli guide [SUBJECT]`, `guide --all`, `guide search TEXT`: the guides embedded in the binary (`crates/cli/guides/`).
use crate::ctx::Ctx;
use crate::docs::{self, Guide};
use crate::error::{CliError, CliResult};
use crate::meta::{ArgMeta, CommandMetaExt};
use crate::output::Col;
use clap::{Arg, ArgAction, ArgMatches, Command};
use serde_json::{json, Map, Value};

pub fn command() -> Command {
    Command::new("guide")
        .about(
            "Short guides for agents and people: without a subject lists them, with one prints it",
        )
        .guide("basics")
        .args_conflicts_with_subcommands(true)
        .arg(
            Arg::new("subject").value_name("SUBJECT").help(
                "The subject to print (basics, auth, reviews, ...); leave it out to list them",
            ),
        )
        .arg(
            Arg::new("all")
                .long("all")
                .action(ArgAction::SetTrue)
                .conflicts_with("subject")
                .help("Print every guide"),
        )
        .subcommand(
            Command::new("search")
                .about("Search every guide for a word and print the subject and line")
                .guide("basics")
                .arg(
                    Arg::new("text")
                        .value_name("TEXT")
                        .required(true)
                        .accepts_stdin()
                        .help("The word or phrase (case does not matter)"),
                ),
        )
}

/// What a guide looks like in JSON: its text and the `perusal-cli ...` commands written in it.
fn guide_json(g: &Guide) -> Value {
    let commands: Vec<String> = docs::invocations(g.text)
        .into_iter()
        .map(|w| w.join(" "))
        .collect();
    json!({"subject": g.subject, "covers": g.covers, "text": g.text, "commands": commands})
}

pub fn run(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    if let Some(("search", s)) = m.subcommand() {
        return search(ctx, s.get_one::<String>("text").unwrap());
    }
    if m.get_flag("all") {
        let all: Vec<Value> = docs::GUIDES.iter().map(guide_json).collect();
        let text = docs::GUIDES
            .iter()
            .map(|g| g.text.trim_end())
            .collect::<Vec<_>>()
            .join("\n\n---\n\n");
        ctx.out.doc(Value::Array(all), text);
        return Ok(());
    }
    match m.get_one::<String>("subject") {
        Some(subject) => {
            let g = docs::guide(subject).ok_or_else(|| {
                CliError::invalid_input(format!("no guide named '{subject}'")).hint(format!(
                    "the subjects are: {} (perusal-cli guide lists them)",
                    docs::subjects().join(", ")
                ))
            })?;
            ctx.out.doc(guide_json(g), g.text);
        }
        None => {
            let rows = docs::GUIDES
                .iter()
                .map(|g| {
                    let mut r = Map::new();
                    r.insert("subject".into(), json!(g.subject));
                    r.insert("covers".into(), json!(g.covers));
                    r
                })
                .collect();
            ctx.out.rows(
                vec![Col::new("subject", "SUBJECT"), Col::new("covers", "COVERS")],
                rows,
            );
            ctx.out.hint("perusal-cli guide basics");
        }
    }
    Ok(())
}

fn search(ctx: &mut Ctx, text: &str) -> CliResult {
    if text.trim().is_empty() {
        return Err(CliError::invalid_input(
            "guide search needs some text to look for",
        ));
    }
    let rows = docs::search(text)
        .into_iter()
        .map(|h| {
            let mut r = Map::new();
            r.insert("subject".into(), json!(h.subject));
            r.insert("line".into(), json!(h.line));
            r.insert("text".into(), json!(h.text));
            r
        })
        .collect();
    ctx.out.rows(
        vec![
            Col::new("subject", "SUBJECT"),
            Col::new("line", "LINE").right(),
            Col::new("text", "TEXT"),
        ],
        rows,
    );
    Ok(())
}
