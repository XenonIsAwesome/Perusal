//! `perusal-cli filter`: check, try and explain the filter and sort language. The language and everything said about it
//! (positions, field table, reference, completion) live in `perusal-filter`; this group only parses arguments and prints.
use crate::ctx::Ctx;
use crate::error::{CliError, CliResult};
use crate::meta::CommandMetaExt;
use crate::opened::open;
use crate::output::{render_table, Col};
use crate::row;
use clap::{Arg, ArgAction, ArgMatches, Command};
use perusal_session::local::OpenOptions;
use perusal_session::select::{Fallback, Selection};
use serde_json::json;

/// Rows of the sample `filter test` prints when `--limit` is not given.
const SAMPLE: usize = 5;

fn expr_arg(name: &'static str, help: &'static str) -> Arg {
    // `-additions` is a valid sort expression, so a leading dash is not an option here
    Arg::new("expr")
        .value_name(name)
        .required(true)
        .allow_hyphen_values(true)
        .help(help)
}

fn sort_flag(help: &'static str) -> Arg {
    Arg::new("sort")
        .long("sort")
        .action(ArgAction::SetTrue)
        .help(help)
}

pub fn command() -> Command {
    Command::new("filter")
        .about("Check, test and explain the filter and sort language")
        .guide("filter")
        .subcommand_required(true)
        .arg_required_else_help(true)
        .subcommand(
            Command::new("check")
                .about("Parse a filter and say what is wrong and where (exit 2 when invalid)")
                .arg(expr_arg("EXPR", "The filter expression, quoted"))
                .arg(sort_flag("Treat EXPR as a sort (comma separated tiers)")),
        )
        .subcommand(
            Command::new("test")
                .about("Run a filter against the current review: match count and a sample (--limit, default 5)")
                .arg(expr_arg("EXPR", "The filter expression, quoted"))
                .arg(Arg::new("sort").long("sort").value_name("EXPR").allow_hyphen_values(true).help("Sort the sample")),
        )
        .subcommand(Command::new("fields").about("List the fields with their type and a one-line description"))
        .subcommand(Command::new("functions").about("List the aggregate functions"))
        .subcommand(Command::new("reference").about("Print the full language reference (the text the AI prompts use)"))
        .subcommand(
            Command::new("suggest")
                .about("What would complete the end of PARTIAL: fields, functions, values and operators")
                .arg(expr_arg("PARTIAL", "The start of an expression, quoted"))
                .arg(sort_flag("Complete a sort instead of a filter")),
        )
}

pub fn run(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    match m.subcommand() {
        Some(("check", s)) => check(ctx, s),
        Some(("test", s)) => test(ctx, s),
        Some(("fields", _)) => fields(ctx),
        Some(("functions", _)) => functions(ctx),
        Some(("reference", _)) => {
            let text = perusal_filter::reference();
            ctx.out.doc(json!({ "text": text }), text.clone());
            Ok(())
        }
        Some(("suggest", s)) => suggest(ctx, s),
        _ => Err(CliError::invalid_input("filter needs a subcommand")),
    }
}

fn arg<'a>(m: &'a ArgMatches, id: &str) -> &'a str {
    m.get_one::<String>(id).map(String::as_str).unwrap_or("")
}

/// A positioned parse error as a CLI error: `error.item` carries `{code, column, length, message, suggestions}` in JSON, a person
/// gets the expression with a caret under the mistake.
pub(crate) fn parse_failure(ctx: &Ctx, src: &str, e: perusal_filter::ParseError) -> CliError {
    let item = json!({
        "code": e.kind.code(), "column": e.column, "length": e.length, "message": e.message, "suggestions": e.suggestions,
    });
    let message = if ctx.out.is_json() {
        e.message.clone()
    } else {
        caret(src, &e)
    };
    CliError::invalid_input(message)
        .item(item)
        .hint("perusal-cli filter fields")
}

fn caret(src: &str, e: &perusal_filter::ParseError) -> String {
    // one output column per character, so the caret lines up even with newlines or tabs in the expression
    let shown: String = src
        .chars()
        .map(|c| if c.is_whitespace() { ' ' } else { c })
        .collect();
    let mut s = format!(
        "{}\n  {shown}\n  {}{} column {}",
        e.message,
        " ".repeat(e.column - 1),
        "^".repeat(e.length),
        e.column
    );
    if !e.suggestions.is_empty() {
        let lead = match e.kind {
            perusal_filter::ErrorKind::UnexpectedEnd | perusal_filter::ErrorKind::ExpectedParen => {
                "could follow"
            }
            _ => "did you mean",
        };
        s.push_str(&format!("\n  {lead}: {}", e.suggestions.join("  ")));
    }
    s
}

fn check(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    let (src, sort) = (arg(m, "expr"), m.get_flag("sort"));
    let result = if sort {
        perusal_filter::check_sort(src)
    } else {
        // unlike the filter row, `check` calls an empty expression a mistake
        perusal_filter::parse(src).map(|_| ())
    };
    result.map_err(|e| parse_failure(ctx, src, e))?;
    let kind = if sort { "sort" } else { "filter" };
    ctx.out.doc(
        json!({"valid": true, "kind": kind, "expression": src, "uses_content": perusal_filter::uses_content(src)}),
        format!("ok: a valid {kind}"),
    );
    Ok(())
}

fn test(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    let (src, sort) = (arg(m, "expr"), arg(m, "sort"));
    perusal_filter::check_filter(src).map_err(|e| parse_failure(ctx, src, e))?;
    perusal_filter::check_sort(sort).map_err(|e| parse_failure(ctx, sort, e))?;
    let mut op = open(ctx, None, &OpenOptions::default())?;
    let sel = Selection {
        filter: Some(src.to_string()),
        sort: Some(sort.to_string()),
        ..Default::default()
    };
    let picked = op.select(ctx, &sel, Fallback::All)?;
    let (matches, total) = (picked.idx.len(), op.local.vm.files.len());
    if ctx.g.count {
        ctx.out
            .doc(json!({ "count": matches }), matches.to_string());
        return Ok(());
    }
    let rows: Vec<_> = picked
        .idx
        .iter()
        .skip(ctx.g.offset)
        .take(ctx.g.limit.unwrap_or(SAMPLE))
        .map(|&i| {
            let f = &op.local.vm.files[i];
            row! {"path" => f.path, "status" => f.status.as_str(), "additions" => f.additions, "deletions" => f.deletions}
        })
        .collect();
    let mut human = format!(
        "{matches} of {total} file{} match{}",
        if total == 1 { "" } else { "s" },
        if matches == 1 { "es" } else { "" }
    );
    if !rows.is_empty() {
        let cols = [
            Col::new("status", "STATUS"),
            Col::new("path", "PATH"),
            Col::new("additions", "+").right(),
            Col::new("deletions", "-").right(),
        ];
        human.push('\n');
        human.push_str(&render_table(&cols, &rows, ctx.out.style()));
        if rows.len() < matches {
            human.push_str(&format!(
                "{} of {matches} shown (--limit for more)",
                rows.len()
            ));
        }
    }
    ctx.out.doc(
        json!({"filter": src, "sort": sort, "count": matches, "total": total, "sample": rows}),
        human,
    );
    Ok(())
}

fn fields(ctx: &mut Ctx) -> CliResult {
    let rows = perusal_filter::field_table()
        .into_iter()
        .map(|(n, t, d)| row! {"name" => n, "type" => t, "description" => d})
        .collect();
    ctx.out.rows(
        vec![
            Col::new("name", "FIELD"),
            Col::new("type", "TYPE"),
            Col::new("description", "DESCRIPTION"),
        ],
        rows,
    );
    Ok(())
}

fn functions(ctx: &mut Ctx) -> CliResult {
    let rows = perusal_filter::function_table()
        .into_iter()
        .map(|(n, d)| row! {"name" => n, "description" => d})
        .collect();
    ctx.out.rows(
        vec![
            Col::new("name", "FUNCTION"),
            Col::new("description", "DESCRIPTION"),
        ],
        rows,
    );
    Ok(())
}

fn suggest(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    let partial = arg(m, "expr");
    let (found, replace) = if m.get_flag("sort") {
        perusal_filter::suggest_sort(partial)
    } else {
        perusal_filter::complete_at(partial)
    };
    let chars: Vec<char> = partial.chars().collect();
    let kept: String = chars[..chars.len() - replace.min(chars.len())]
        .iter()
        .collect();
    let rows = found
        .into_iter()
        .map(|s| row! {"insert" => s.insert, "kind" => s.kind, "description" => s.detail, "replace" => replace, "result" => format!("{kept}{}", s.insert)})
        .collect();
    ctx.out.rows(
        vec![
            Col::new("insert", "INSERT"),
            Col::new("kind", "KIND"),
            Col::new("description", "DESCRIPTION"),
        ],
        rows,
    );
    Ok(())
}
