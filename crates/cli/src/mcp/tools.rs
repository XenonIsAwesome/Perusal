//! The curated MCP tools: which CLI command each one runs, which of its arguments it offers, and the input schema and argv
//! made from them.
//!
//! The arguments themselves are not written here. Each tool names a command of [`crate::app::root`] and an allowlist of its
//! argument ids; the type, help, choices and default come from that clap definition, so the schema cannot diverge from what
//! the command accepts. The allowlist (rather than "everything but ...") means a new CLI flag is never offered to an agent by
//! accident: nothing that posts to a host or writes to a path the agent picked is listed.
use clap::{Arg, ArgAction, Command};
use serde_json::{json, Map, Value};
use std::any::TypeId;

/// `read`: inspect a review. `draft`: write local drafts and dry runs. `post`: act as the user on a host, plus the reads that
/// only make sense there (`--allow-post`). `ai`: run the user's own agent CLI (`--allow-ai`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Group {
    Read,
    Draft,
    Post,
    Ai,
}

impl Group {
    pub fn as_str(self) -> &'static str {
        match self {
            Group::Read => "read",
            Group::Draft => "draft",
            Group::Post => "post",
            Group::Ai => "ai",
        }
    }
}

/// The MCP tool annotations of a tool.
#[derive(Debug, Clone, Copy)]
pub struct Hints {
    pub read_only: bool,
    pub destructive: bool,
    /// May talk to a GitHub or GitLab host.
    pub open_world: bool,
}

const READS: Hints = Hints {
    read_only: true,
    destructive: false,
    open_world: false,
};
/// Changes local state without losing anything.
const ADDS: Hints = Hints {
    read_only: false,
    destructive: false,
    open_world: false,
};
/// Removes or replaces something.
const REMOVES: Hints = Hints {
    read_only: false,
    destructive: true,
    open_world: false,
};

/// A read that asks a host.
const HOST_READS: Hints = Hints {
    read_only: true,
    destructive: false,
    open_world: true,
};
/// Posts, edits or deletes on a host, as the user.
const POSTS: Hints = Hints {
    read_only: false,
    destructive: true,
    open_world: true,
};

/// How a tool call is carried out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Runs the CLI command `path` in process.
    Command,
    /// `comment import`, with the findings passed inline instead of as a file.
    Import,
    /// A command that posts: needs `confirm: true` and, where the client can ask, the user's yes (`super::post`).
    Post,
    /// `mr show` cut down to the CI state (`ci` has no command of its own yet).
    Ci,
    /// An `ai` command: slow, so it does not hold up the other tools while the agent runs.
    Ai,
}

#[derive(Debug)]
pub struct Spec {
    pub name: &'static str,
    pub group: Group,
    pub kind: Kind,
    /// The command under `perusal-cli`.
    pub path: &'static [&'static str],
    /// Argument ids of that command the tool offers.
    pub args: &'static [&'static str],
    /// Global options the tool offers (`review`, `repo`, `limit`, `offset`, `fields`, `count`, `dry_run`).
    pub globals: &'static [&'static str],
    /// Arguments the tool requires beyond what clap requires.
    pub required: &'static [&'static str],
    /// Flags always passed (never offered).
    pub fixed: &'static [&'static str],
    /// Values used when the caller leaves the argument out (they differ from the CLI's: results must fit a tool call).
    pub defaults: &'static [(&'static str, Default_)],
    /// Replaces the command's `about` where that describes what the tool cannot do.
    pub about: &'static str,
    /// Added to the description.
    pub note: &'static str,
    pub hints: Hints,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Default_ {
    On,
    Number(u64),
}

const BASE: Spec = Spec {
    name: "",
    group: Group::Read,
    kind: Kind::Command,
    path: &[],
    args: &[],
    globals: &["review", "repo"],
    required: &[],
    fixed: &[],
    defaults: &[],
    about: "",
    note: "",
    hints: READS,
};

const PAGE: &[&str] = &["review", "repo", "limit", "offset", "fields", "count"];
const PAGED: &[(&str, Default_)] = &[("limit", Default_::Number(100))];

/// The arguments of the shared "selecting files" options (`crate::select`), plus what a command adds.
macro_rules! selecting {
    ($($extra:literal),*) => {
        &["paths", "filter", "sort", "preset", "saved", "commit", "range", "batch", "all", "hide_ws", "unviewed", "exclude_noisy" $(, $extra)*]
    };
}

pub const TOOLS: &[Spec] = &[
    Spec {
        name: "guide",
        path: &["guide"],
        args: &["subject"],
        globals: &[],
        ..BASE
    },
    Spec {
        name: "review_open",
        path: &["review", "open"],
        args: &["target", "base", "head", "no_use", "no_fetch", "title"],
        globals: &["repo", "dry_run"],
        note: "A review opened here is the default for later tool calls of this session.",
        hints: Hints { open_world: true, ..ADDS },
        ..BASE
    },
    Spec {
        name: "review_list",
        path: &["review", "list"],
        args: &["status", "mr_state", "kind", "pinned", "unfinished", "query"],
        globals: &["limit", "offset", "fields", "count"],
        defaults: PAGED,
        ..BASE
    },
    Spec {
        name: "review_show",
        path: &["review", "show"],
        args: &["target", "refresh"],
        hints: Hints { open_world: true, ..READS },
        ..BASE
    },
    Spec {
        name: "review_current",
        path: &["review", "current"],
        globals: &[],
        ..BASE
    },
    Spec {
        name: "files_list",
        path: &["files"],
        args: selecting!("group", "tree", "fail_empty"),
        globals: PAGE,
        defaults: PAGED,
        ..BASE
    },
    Spec {
        name: "files_summary",
        path: &["files", "summary"],
        args: &["by", "depth", "top", "filter"],
        note: "Start here on a large review.",
        ..BASE
    },
    Spec {
        name: "batch_list",
        path: &["batch", "list"],
        args: &["group"],
        globals: PAGE,
        defaults: PAGED,
        ..BASE
    },
    Spec {
        name: "batch_next",
        path: &["batch", "next"],
        args: &["mark", "unviewed"],
        globals: &["review", "repo", "dry_run"],
        hints: ADDS,
        ..BASE
    },
    Spec {
        name: "batch_back",
        path: &["batch", "back"],
        globals: &["review", "repo", "dry_run"],
        hints: ADDS,
        ..BASE
    },
    Spec {
        name: "viewed_mark",
        path: &["viewed", "mark"],
        args: selecting!(),
        globals: &["review", "repo", "dry_run"],
        hints: ADDS,
        ..BASE
    },
    Spec {
        name: "viewed_unmark",
        path: &["viewed", "unmark"],
        args: selecting!(),
        globals: &["review", "repo", "dry_run"],
        hints: REMOVES,
        ..BASE
    },
    Spec {
        name: "viewed_progress",
        path: &["viewed", "progress"],
        args: &["exclude_noisy"],
        ..BASE
    },
    Spec {
        name: "diff",
        path: &["diff"],
        args: selecting!("context", "full", "ignore_ws", "words", "with_comments", "max_lines"),
        defaults: &[("max_lines", Default_::Number(500))],
        note: "Rows carry old_no, new_no and `commentable`. Without paths or a selection: the current batch.",
        ..BASE
    },
    Spec {
        name: "cat",
        path: &["cat"],
        args: &["path", "at", "lines", "max_lines"],
        defaults: &[("max_lines", Default_::Number(500))],
        ..BASE
    },
    Spec {
        name: "search",
        path: &["search"],
        args: selecting!("query", "fixed", "ignore_case", "side", "whole_files", "context", "fail_empty"),
        globals: PAGE,
        defaults: PAGED,
        ..BASE
    },
    Spec {
        name: "commits_list",
        path: &["commits", "list"],
        args: &["context"],
        globals: PAGE,
        defaults: PAGED,
        ..BASE
    },
    Spec {
        name: "filter_check",
        path: &["filter", "check"],
        args: &["expr", "sort"],
        globals: &[],
        ..BASE
    },
    Spec {
        name: "preset_list",
        path: &["preset", "list"],
        args: &["project", "global"],
        ..BASE
    },
    Spec {
        name: "comment_add",
        group: Group::Draft,
        path: &["comment", "add"],
        args: &["body", "path", "line", "lines", "old", "suggest", "ai", "dedupe"],
        globals: &["review", "repo", "dry_run"],
        required: &["body"],
        defaults: &[("ai", Default_::On)],
        note: "`ai` defaults to true, so the user sees which drafts are yours. Nothing is posted.",
        hints: ADDS,
        ..BASE
    },
    Spec {
        name: "comment_list",
        group: Group::Draft,
        path: &["comment", "list"],
        args: &["path", "ai", "human", "general", "whole_file", "stale"],
        globals: PAGE,
        defaults: PAGED,
        ..BASE
    },
    Spec {
        name: "comment_edit",
        group: Group::Draft,
        path: &["comment", "edit"],
        args: &["id", "body"],
        globals: &["review", "repo", "dry_run"],
        required: &["body"],
        hints: REMOVES,
        ..BASE
    },
    Spec {
        name: "comment_delete",
        group: Group::Draft,
        path: &["comment", "delete"],
        args: &["ids"],
        globals: &["review", "repo", "dry_run"],
        required: &["ids"],
        about: "Delete local drafts by number",
        hints: REMOVES,
        ..BASE
    },
    Spec {
        name: "comment_import",
        group: Group::Draft,
        kind: Kind::Import,
        path: &["comment", "import"],
        args: &["ai", "dedupe"],
        globals: &["review", "repo", "dry_run"],
        defaults: &[("ai", Default_::On), ("dedupe", Default_::On)],
        note: "`ai` and `dedupe` default to true.",
        hints: ADDS,
        ..BASE
    },
    Spec {
        name: "comment_export",
        group: Group::Draft,
        path: &["comment", "export"],
        args: &["format"],
        ..BASE
    },
    Spec {
        name: "submit_dry_run",
        group: Group::Draft,
        path: &["submit"],
        args: &["verdict", "summary", "keep_drafts"],
        fixed: &["--dry-run"],
        about: "Preflight of sending the review: counts and warnings. Always a dry run, nothing is posted or changed; the user submits",
        hints: Hints { open_world: true, ..READS },
        ..BASE
    },
    // ---- post group (--allow-post) ----
    Spec {
        name: "submit",
        group: Group::Post,
        kind: Kind::Post,
        path: &["submit"],
        args: &["verdict", "summary", "keep_drafts"],
        about: "Send the whole review to its host (a local branch: write the Markdown export), then delete the drafts",
        hints: POSTS,
        ..BASE
    },
    Spec {
        name: "comment_publish",
        group: Group::Post,
        kind: Kind::Post,
        path: &["comment", "publish"],
        args: &["id"],
        required: &["id"],
        hints: POSTS,
        ..BASE
    },
    Spec {
        name: "thread_reply",
        group: Group::Post,
        kind: Kind::Post,
        path: &["thread", "reply"],
        args: &["id", "body", "resolve"],
        required: &["body"],
        hints: POSTS,
        ..BASE
    },
    Spec {
        name: "thread_resolve",
        group: Group::Post,
        kind: Kind::Post,
        path: &["thread", "resolve"],
        args: &["id"],
        hints: POSTS,
        ..BASE
    },
    Spec {
        name: "thread_unresolve",
        group: Group::Post,
        kind: Kind::Post,
        path: &["thread", "unresolve"],
        args: &["id"],
        hints: POSTS,
        ..BASE
    },
    Spec {
        name: "thread_react",
        group: Group::Post,
        kind: Kind::Post,
        path: &["thread", "react"],
        args: &["id", "comment", "emoji"],
        hints: POSTS,
        ..BASE
    },
    Spec {
        name: "thread_edit",
        group: Group::Post,
        kind: Kind::Post,
        path: &["thread", "edit"],
        args: &["id", "body", "comment"],
        required: &["body"],
        hints: POSTS,
        ..BASE
    },
    Spec {
        name: "thread_delete",
        group: Group::Post,
        kind: Kind::Post,
        path: &["thread", "delete"],
        args: &["id", "comment"],
        hints: POSTS,
        ..BASE
    },
    Spec {
        name: "mr_request_review",
        group: Group::Post,
        kind: Kind::Post,
        path: &["mr", "request-review"],
        args: &["users", "target"],
        hints: POSTS,
        ..BASE
    },
    Spec {
        name: "mr_list",
        group: Group::Post,
        path: &["mr", "list"],
        args: &["scope", "role", "state", "host", "author", "assignee", "label", "query", "draft"],
        globals: &["limit", "offset", "fields", "count"],
        defaults: PAGED,
        hints: HOST_READS,
        ..BASE
    },
    Spec {
        name: "mr_show",
        group: Group::Post,
        path: &["mr", "show"],
        args: &["target", "description"],
        hints: HOST_READS,
        ..BASE
    },
    Spec {
        name: "ci_status",
        group: Group::Post,
        kind: Kind::Ci,
        path: &["mr", "show"],
        args: &["target"],
        about: "CI state of the pull or merge request (the head it ran on and the request's address)",
        hints: HOST_READS,
        ..BASE
    },
    Spec {
        name: "review_check",
        group: Group::Post,
        path: &["review", "check"],
        args: &["target", "strict"],
        hints: HOST_READS,
        ..BASE
    },
    Spec {
        name: "review_update",
        group: Group::Post,
        path: &["review", "update"],
        args: &["target", "to"],
        globals: &["review", "repo", "dry_run"],
        hints: Hints { open_world: true, ..ADDS },
        ..BASE
    },
    Spec {
        name: "review_refresh",
        group: Group::Post,
        path: &["review", "refresh"],
        args: &["target", "all"],
        globals: &["review", "repo", "dry_run"],
        hints: Hints { open_world: true, ..ADDS },
        ..BASE
    },
    Spec {
        name: "auth_status",
        group: Group::Post,
        path: &["auth", "status"],
        args: &["host"],
        globals: &[],
        note: "Never returns a token.",
        hints: HOST_READS,
        ..BASE
    },
    Spec {
        name: "thread_list",
        group: Group::Post,
        path: &["thread", "list"],
        args: &["state", "unresolved", "path", "author", "mine", "general"],
        globals: PAGE,
        defaults: PAGED,
        hints: HOST_READS,
        ..BASE
    },
    Spec {
        name: "thread_show",
        group: Group::Post,
        path: &["thread", "show"],
        args: &["id"],
        hints: HOST_READS,
        ..BASE
    },
    // ---- ai group (--allow-ai) ----
    Spec {
        name: "ai_ask",
        group: Group::Ai,
        kind: Kind::Ai,
        path: &["ai", "ask"],
        args: &["question", "path", "lines", "old", "commit", "as_draft", "agent", "model", "effort", "timeout"],
        globals: &["review", "repo", "dry_run"],
        note: "Runs the user's own agent CLI read-only and can take minutes; the answer comes back at once when it is done (streaming is CLI-only). Nothing is posted.",
        hints: Hints { open_world: true, ..ADDS },
        ..BASE
    },
    Spec {
        name: "ai_review",
        group: Group::Ai,
        kind: Kind::Ai,
        path: &["ai", "review"],
        args: &["path", "filter", "replace", "min_severity", "dedupe", "agent", "model", "effort", "timeout"],
        globals: &["review", "repo", "dry_run"],
        note: "Runs the user's own agent CLI read-only and can take many minutes (streaming is CLI-only). Findings become local drafts; nothing is posted.",
        hints: Hints { open_world: true, ..REMOVES },
        ..BASE
    },
];

pub fn find(name: &str) -> Option<&'static Spec> {
    TOOLS.iter().find(|t| t.name == name)
}

/// Why a tool call cannot be turned into a command line (reported as `invalid_input`).
pub type Refusal = String;

/// The command tree with clap's defaults resolved, which the schemas are read from.
pub fn tree() -> Command {
    let mut root = crate::app::root();
    root.build();
    root
}

fn command_at<'a>(root: &'a Command, path: &[&str]) -> Option<&'a Command> {
    path.iter()
        .try_fold(root, |c, name| c.find_subcommand(name))
}

fn arg<'a>(cmd: &'a Command, id: &str) -> Option<&'a Arg> {
    cmd.get_arguments().find(|a| a.get_id() == id)
}

/// The clap id of a tool property (`repo` is `-C/--repo`, whose id is `repo_dir`).
fn global_id(name: &str) -> &str {
    match name {
        "repo" => "repo_dir",
        n => n,
    }
}

fn is_flag(a: &Arg) -> bool {
    matches!(a.get_action(), ArgAction::SetTrue | ArgAction::SetFalse)
}

fn is_list(a: &Arg) -> bool {
    matches!(a.get_action(), ArgAction::Append) || a.get_value_delimiter().is_some()
}

fn is_number(a: &Arg) -> bool {
    let id = a.get_value_parser().type_id();
    [
        TypeId::of::<u32>(),
        TypeId::of::<usize>(),
        TypeId::of::<i64>(),
    ]
    .iter()
    .any(|t| id == *t)
}

fn property(a: &Arg) -> Value {
    let mut p = Map::new();
    if is_flag(a) {
        p.insert("type".into(), json!("boolean"));
    } else {
        let mut item = Map::new();
        item.insert(
            "type".into(),
            json!(if is_number(a) { "integer" } else { "string" }),
        );
        let choices: Vec<String> = a
            .get_possible_values()
            .iter()
            .map(|v| v.get_name().to_string())
            .collect();
        if !choices.is_empty() {
            item.insert("enum".into(), json!(choices));
        }
        if is_list(a) {
            p.insert("type".into(), json!("array"));
            p.insert("items".into(), Value::Object(item));
        } else {
            p = item;
            if let Some(d) = a.get_default_values().first() {
                let d = d.to_string_lossy();
                let v = if is_number(a) {
                    d.parse::<u64>().map(Value::from).unwrap_or(json!(d))
                } else {
                    json!(d)
                };
                p.insert("default".into(), v);
            }
        }
    }
    if let Some(h) = a.get_help() {
        // there is no standard input to read over MCP
        let h = h.to_string().replace("; `-` reads stdin", "");
        p.insert("description".into(), json!(h));
    }
    Value::Object(p)
}

fn findings_schema() -> Value {
    json!({
        "type": "array",
        "description": "Review findings, saved all or nothing: one bad item rejects the whole list",
        "items": {
            "type": "object",
            "properties": {
                "path": {"type": "string", "description": "File the finding is about, never a directory. With start_line: an inline comment; without: a comment on the whole file; leave out for a global comment"},
                "start_line": {"type": "integer"},
                "end_line": {"type": "integer"},
                "body": {"type": "string", "description": "The comment (Markdown)"},
                "severity": {"type": "string", "enum": ["blocker", "major", "minor", "nit"]},
                "old_side": {"type": "boolean", "description": "The lines are old-side (removed) lines"}
            },
            "required": ["body"],
            "additionalProperties": false
        }
    })
}

/// The JSON Schema of a tool's arguments, and the command's `about`.
pub fn describe(root: &Command, spec: &Spec) -> (String, Value) {
    let mut props = Map::new();
    let mut required: Vec<&str> = spec.required.to_vec();
    let cmd = command_at(root, spec.path).expect("every tool names a real command");
    let about = match spec.about {
        "" => cmd.get_about().map(|s| s.to_string()).unwrap_or_default(),
        a => a.to_string(),
    };
    if spec.kind == Kind::Import {
        props.insert("findings".into(), findings_schema());
        required.push("findings");
    }
    for id in spec.args {
        let a = arg(cmd, id).unwrap_or_else(|| panic!("{}: no argument {id}", spec.name));
        if a.is_required_set() && !required.contains(id) {
            required.push(id);
        }
        props.insert((*id).to_string(), property(a));
    }
    for name in spec.globals {
        let a = arg(root, global_id(name)).expect("a global option");
        let mut p = property(a);
        if *name == "repo" {
            p["description"] =
                json!("Git repository for local targets (default: where the server runs)");
        }
        props.insert((*name).to_string(), p);
    }
    for (name, d) in spec.defaults {
        if let Some(p) = props.get_mut(*name) {
            p["default"] = match d {
                Default_::On => json!(true),
                Default_::Number(n) => json!(n),
            };
        }
    }
    if spec.kind == Kind::Post {
        props.insert(
            "confirm".into(),
            json!({"type": "boolean", "description": "Must be true. Set it only when the user asked for exactly this action; without it the call returns what would be posted and posts nothing"}),
        );
        required.push("confirm");
    }
    required.sort_unstable();
    required.dedup();
    let mut description = about;
    if !spec.note.is_empty() {
        if !description.is_empty() {
            description.push_str(". ");
        }
        description.push_str(spec.note);
    }
    let schema = json!({
        "type": "object",
        "properties": props,
        "required": required,
        "additionalProperties": false,
    });
    (description, schema)
}

fn type_ok(schema: &Value, v: &Value) -> bool {
    match schema["type"].as_str() {
        Some("boolean") => v.is_boolean(),
        Some("integer") => v.as_u64().is_some(),
        Some("string") => v.is_string(),
        Some("array") => v
            .as_array()
            .is_some_and(|a| a.iter().all(|i| type_ok(&schema["items"], i))),
        Some("object") => v.is_object(),
        _ => false,
    }
}

/// Checks `args` against the tool's schema: unknown names, wrong types and missing required arguments are refused.
pub fn check(spec: &Spec, schema: &Value, args: &Map<String, Value>) -> Result<(), Refusal> {
    let props = schema["properties"].as_object().expect("object schema");
    for (k, v) in args {
        let Some(p) = props.get(k) else {
            return Err(format!("{}: unknown argument '{k}'", spec.name));
        };
        if !v.is_null() && !type_ok(p, v) {
            return Err(format!(
                "{}: '{k}' must be of type {}",
                spec.name,
                p["type"].as_str().unwrap_or("?")
            ));
        }
    }
    for r in schema["required"].as_array().into_iter().flatten() {
        let r = r.as_str().unwrap_or_default();
        if args.get(r).is_none_or(Value::is_null) {
            return Err(format!("{}: '{r}' is required", spec.name));
        }
    }
    Ok(())
}

fn text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

/// The options and positionals of one tool call, to follow `perusal-cli <global server options>`.
///
/// Options are written `--name=value` and positionals after `--`, so a value can never be read as another option. A lone `-`
/// would make a command read standard input, which here is the protocol stream, so it is refused.
pub fn argv(
    root: &Command,
    spec: &Spec,
    args: &Map<String, Value>,
    file: Option<&std::path::Path>,
) -> Result<Vec<String>, Refusal> {
    let cmd = command_at(root, spec.path).expect("every tool names a real command");
    let mut options: Vec<String> = vec![];
    // by clap index: the allowlist's order is not the command line's (`search` takes QUERY before PATH)
    let mut positional: Vec<(usize, String)> = vec![];
    let names = spec.globals.iter().chain(spec.args);
    for name in names {
        let default = spec.defaults.iter().find(|d| d.0 == *name).map(|d| d.1);
        let value = match args.get(*name).filter(|v| !v.is_null()) {
            Some(v) => v.clone(),
            None => match default {
                Some(Default_::On) => json!(true),
                Some(Default_::Number(n)) => json!(n),
                None => continue,
            },
        };
        let a = arg(cmd, global_id(name))
            .or_else(|| arg(root, global_id(name)))
            .ok_or_else(|| format!("{}: unknown argument '{name}'", spec.name))?;
        let values: Vec<String> = match &value {
            Value::Array(items) => items.iter().map(text).collect(),
            v => vec![text(v)],
        };
        if values.iter().any(|v| v == "-") {
            return Err(format!(
                "{}: '{name}' cannot be '-': there is no standard input here",
                spec.name
            ));
        }
        if is_flag(a) {
            if value == json!(true) {
                options.push(format!(
                    "--{}",
                    a.get_long().expect("a flag has a long name")
                ));
            }
        } else if a.is_positional() {
            let at = a.get_index().expect("a built positional has an index");
            positional.extend(values.into_iter().map(|v| (at, v)));
        } else {
            let long = a.get_long().expect("an option has a long name");
            if a.get_value_delimiter().is_some() {
                options.push(format!("--{long}={}", values.join(",")));
            } else {
                options.extend(values.iter().map(|v| format!("--{long}={v}")));
            }
        }
    }
    let mut out: Vec<String> = spec.path.iter().map(|s| s.to_string()).collect();
    out.extend(spec.fixed.iter().map(|s| s.to_string()));
    out.extend(options);
    if let Some(f) = file {
        positional.push((usize::MAX, f.display().to_string()));
    }
    if !positional.is_empty() {
        out.push("--".into());
        positional.sort_by_key(|p| p.0);
        out.extend(positional.into_iter().map(|p| p.1));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn obj(v: Value) -> Map<String, Value> {
        v.as_object().cloned().unwrap()
    }

    #[test]
    fn every_tool_names_real_commands_and_arguments() {
        let root = tree();
        let mut names = std::collections::BTreeSet::new();
        for t in TOOLS {
            assert!(names.insert(t.name), "{} twice", t.name);
            let (description, schema) = describe(&root, t);
            assert!(!description.is_empty(), "{}", t.name);
            assert_eq!(schema["type"], "object", "{}", t.name);
        }
    }

    #[test]
    fn nothing_that_posts_or_writes_a_chosen_path_is_offered() {
        // `publish` posts, so its `id` is a plain number; nothing else gets a path or a confirmation flag
        for t in TOOLS {
            for a in t.args {
                assert!(
                    !["yes", "sync", "out", "body_file", "summary_file"].contains(a),
                    "{}: {a}",
                    t.name
                );
            }
        }
        assert!(find("submit_dry_run").unwrap().fixed.contains(&"--dry-run"));
    }

    #[test]
    fn every_command_that_posts_is_behind_the_gate_or_a_dry_run() {
        use crate::meta::CommandMetaExt;
        let root = tree();
        for t in TOOLS {
            let posts = command_at(&root, t.path).unwrap().meta().posts_to_host;
            if posts {
                assert!(
                    t.kind == Kind::Post || t.fixed.contains(&"--dry-run"),
                    "{} posts without the gate",
                    t.name
                );
            }
            assert_eq!(
                t.kind == Kind::Post,
                posts && t.fixed.is_empty(),
                "{}",
                t.name
            );
            if t.kind == Kind::Post {
                assert_eq!(t.group, Group::Post, "{}", t.name);
                assert!(t.hints.destructive && t.hints.open_world, "{}", t.name);
            }
        }
    }

    #[test]
    fn values_cannot_become_options_or_read_the_protocol_stream() {
        let root = tree();
        let t = find("comment_add").unwrap();
        let v = argv(
            &root,
            t,
            &obj(json!({"body": "--yes", "path": "a.rs", "line": 3})),
            None,
        )
        .unwrap();
        assert_eq!(
            v,
            [
                "comment",
                "add",
                "--path=a.rs",
                "--line=3",
                "--ai",
                "--",
                "--yes"
            ]
        );
        assert!(argv(&root, t, &obj(json!({"body": "-"})), None).is_err());
        assert!(argv(&root, t, &obj(json!({"body": "x", "suggest": "-"})), None).is_err());
    }

    #[test]
    fn submit_is_always_a_dry_run_and_lists_get_a_page() {
        let root = tree();
        let v = argv(
            &root,
            find("submit_dry_run").unwrap(),
            &obj(json!({"verdict": "approve"})),
            None,
        )
        .unwrap();
        assert_eq!(v, ["submit", "--dry-run", "--verdict=approve"]);
        let v = argv(&root, find("files_list").unwrap(), &obj(json!({})), None).unwrap();
        assert_eq!(v, ["files", "--limit=100"]);
    }

    #[test]
    fn positionals_follow_the_commands_order() {
        let root = tree();
        let v = argv(
            &root,
            find("search").unwrap(),
            &obj(json!({"query": "todo", "paths": ["a.rs", "b.rs"]})),
            None,
        )
        .unwrap();
        assert_eq!(v, ["search", "--limit=100", "--", "todo", "a.rs", "b.rs"]);
    }

    #[test]
    fn arguments_are_checked_against_the_schema() {
        let root = tree();
        let t = find("comment_delete").unwrap();
        let (_, schema) = describe(&root, t);
        assert!(check(t, &schema, &obj(json!({"ids": [1, 2]}))).is_ok());
        for bad in [
            json!({}),
            json!({"ids": "1"}),
            json!({"ids": [-1]}),
            json!({"ids": [1], "all": true}),
        ] {
            assert!(check(t, &schema, &obj(bad.clone())).is_err(), "{bad}");
        }
    }
}
