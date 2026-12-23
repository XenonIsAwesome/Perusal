//! `perusal-cli mcp` runs the MCP server on stdio (`crate::mcp`); `mcp tools` lists what it offers; `mcp install` prints the
//! prompt an agent follows to register it in its own configuration. It edits nothing.
use crate::ctx::Ctx;
use crate::docs;
use crate::error::CliResult;
use crate::mcp::{self, tools};
use crate::meta::CommandMetaExt;
use crate::output::{Col, Row};
use clap::{Arg, ArgAction, ArgMatches, Command};
use serde_json::{json, Value};

const CLIENTS: [&str; 5] = ["claude-code", "claude-desktop", "codex", "gemini", "opencode"];

pub fn command() -> Command {
    let allow_post = || {
        Arg::new("allow_post")
            .long("allow-post")
            .action(ArgAction::SetTrue)
            .help("Also offer the posting tools (none exist yet)")
    };
    Command::new("mcp")
        .about("Run Perusal as an MCP server on stdio; `mcp tools` lists its tools, `mcp install` prints how an agent adds it")
        .guide("mcp")
        .subcommand_required(false)
        .args_conflicts_with_subcommands(true)
        .arg(allow_post())
        .subcommand(Command::new("tools").guide("mcp").about("List the tools the server offers: name, group and description"))
        .subcommand(Command::new("install").guide("mcp")
            .about("Print a prompt that tells an agent how to add the Perusal MCP server to its own configuration (edits nothing)")
            .arg(Arg::new("client").long("client").value_name("NAME").value_parser(CLIENTS).help("Tailor the wording to one client (default: generic)"))
            .arg(Arg::new("allow_post").long("allow-post").action(ArgAction::SetTrue).help("Tell the agent to add --allow-post to the server arguments")))
}

pub fn run(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    match m.subcommand() {
        Some(("install", s)) => install(ctx, s.get_one::<String>("client").map(String::as_str), s.get_flag("allow_post")),
        Some(("tools", _)) => list_tools(ctx),
        _ => mcp::serve(ctx, m.get_flag("allow_post")),
    }
}

fn list_tools(ctx: &mut Ctx) -> CliResult {
    let server = mcp::Server::new(&ctx.g);
    let rows: Vec<Row> = server
        .tools()
        .into_iter()
        .map(|t| {
            let group = tools::find(&t.name).map_or("", |s| s.group.as_str());
            crate::row! {
                "name" => t.name,
                "group" => group,
                "description" => t.description,
                "input_schema" => Value::Object((*t.input_schema).clone()),
                "annotations" => t.annotations,
            }
        })
        .collect();
    ctx.out.rows(
        vec![Col::new("name", "TOOL"), Col::new("group", "GROUP"), Col::new("description", "DESCRIPTION")],
        rows,
    );
    ctx.out.hint("perusal-cli mcp tools --json");
    Ok(())
}

/// `review_list, diff, ...` of one group, for the install prompt.
fn group_names(group: tools::Group) -> String {
    tools::TOOLS
        .iter()
        .filter(|t| t.group == group)
        .map(|t| t.name)
        .collect::<Vec<_>>()
        .join(", ")
}

/// The arguments the agent registers after `perusal-cli`.
fn server_args(allow_post: bool) -> Vec<&'static str> {
    if allow_post { vec!["mcp", "--allow-post"] } else { vec!["mcp"] }
}

fn config(args: &[&str]) -> Value {
    json!({"mcpServers": {"perusal": {"command": "perusal-cli", "args": args}}})
}

/// A one-line example in the client's own format. Generic: none.
fn tip(client: Option<&str>, args: &[&str]) -> String {
    let joined = args.join(" ");
    let json_cfg = config(args).to_string();
    match client {
        Some("claude-code") => format!("Tip for Claude Code: claude mcp add perusal -- perusal-cli {joined}"),
        Some("claude-desktop") => format!("Tip for Claude Desktop: add to claude_desktop_config.json: {json_cfg}"),
        Some("gemini") => format!("Tip for Gemini CLI: add to its settings.json: {json_cfg}"),
        Some("codex") => format!(
            "Tip for Codex: add to ~/.codex/config.toml:\n[mcp_servers.perusal]\ncommand = \"perusal-cli\"\nargs = [{}]",
            args.iter().map(|a| format!("\"{a}\"")).collect::<Vec<_>>().join(", ")
        ),
        Some("opencode") => format!(
            "Tip for opencode: add to opencode.json: {}",
            json!({"mcp": {"perusal": {"type": "local", "command": std::iter::once("perusal-cli").chain(args.iter().copied()).collect::<Vec<_>>()}}})
        ),
        _ => String::new(),
    }
}

/// The prompt text (pure, so the docs tests can check it).
pub fn prompt(client: Option<&str>, allow_post: bool) -> String {
    let args = server_args(allow_post);
    let shown = args.iter().map(|a| format!("`{a}`")).collect::<Vec<_>>().join(", ");
    let posting = if allow_post {
        "The user asked for posting tools: register the server with the argument `--allow-post`."
    } else {
        "Posting tools are off by default (this version has none). Add the argument `--allow-post` only if the user asked for it."
    };
    let text = docs::MCP_INSTALL
        .replace("{SERVER_ARGS}", &shown)
        .replace("{POSTING_STEP}", posting)
        .replace("{TIP}", &tip(client, &args))
        .replace("{READ_TOOLS}", &group_names(tools::Group::Read))
        .replace("{DRAFT_TOOLS}", &group_names(tools::Group::Draft));
    format!("{}\n", text.trim_end())
}

fn install(ctx: &mut Ctx, client: Option<&str>, allow_post: bool) -> CliResult {
    let text = prompt(client, allow_post);
    let args = server_args(allow_post);
    ctx.out.doc(json!({"prompt": text, "command": "perusal-cli", "args": args, "config": config(&args)}), text);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_prompt_has_no_unfilled_placeholders() {
        for c in [None, Some("claude-code"), Some("codex"), Some("opencode"), Some("gemini"), Some("claude-desktop")] {
            for p in [false, true] {
                let t = prompt(c, p);
                for ph in ["{SERVER_ARGS}", "{POSTING_STEP}", "{TIP}", "{READ_TOOLS}", "{DRAFT_TOOLS}"] {
                    assert!(!t.contains(ph), "{c:?}: {ph} left in {t}");
                }
            }
        }
    }

    #[test]
    fn allow_post_changes_the_arguments_and_the_step() {
        assert!(prompt(None, true).contains("`mcp`, `--allow-post`"));
        assert!(prompt(None, true).contains("register the server with the argument `--allow-post`"));
        assert!(prompt(None, false).contains("only if the user asked"));
        assert!(prompt(Some("claude-code"), false).contains("claude mcp add perusal -- perusal-cli mcp"));
    }
}
