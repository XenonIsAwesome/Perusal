//! `perusal-cli mcp`: an MCP server on stdio over the same engine as the CLI.
//!
//! This layer only adapts. A tool call becomes the command line of the matching command and runs it in this process
//! ([`crate::app::run`], output captured), so the rules, the database, the `--json` envelope and the error codes are the CLI's
//! own, which in turn are `perusal-session`'s. Nothing is spawned and nothing is quoted. Only the protocol goes to stdout;
//! logs go to stderr.
//!
//! [`tools`] is the curated tool list and its schemas, [`prompts`] the recipes, [`post`] the gate in front of posting.
//! The `post` group exists only with `--allow-post` and the `ai` group only with `--allow-ai`.
pub mod post;
pub mod prompts;
pub mod tools;

use crate::app::{self, Io};
use crate::ctx::Ctx;
use crate::docs;
use crate::error::{CliError, CliResult};
use crate::globals::Globals;
use crate::output::{buffered, Format, Options, SharedBuf};
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, GetPromptRequestParams,
    GetPromptResponse, Implementation, ListPromptsResult, ListResourceTemplatesResult,
    ListResourcesResult, ListToolsResult, PaginatedRequestParams, ProtocolVersion,
    ReadResourceRequestParams, ReadResourceResponse, ReadResourceResult, Resource,
    ResourceContents, ResourceTemplate, ServerCapabilities, ServerConfig, Tool, ToolAnnotations,
};
use rmcp::service::{RequestContext, RoleServer, ServiceExt};
use rmcp::{ErrorData, ServerHandler};
use serde_json::{json, Map, Value};
use std::borrow::Cow;
use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

/// Which optional tool groups the user turned on.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Allow {
    pub post: bool,
    pub ai: bool,
}

impl Allow {
    pub fn has(self, group: tools::Group) -> bool {
        match group {
            tools::Group::Post => self.post,
            tools::Group::Ai => self.ai,
            tools::Group::Read | tools::Group::Draft => true,
        }
    }
}

/// What a tool call came to: an envelope, or a post that still needs the user.
pub enum Outcome {
    Done(Value),
    Post(Box<post::Pending>),
}

/// The server's state: the options it was started with and what this session remembers.
pub struct Server {
    allow: Allow,
    /// Server-wide global options passed on to every command (`--db`, `--home`, `-C`, `--offline`, `--dry-run`).
    base: Vec<String>,
    /// `-r` given to the server: the default review.
    default_review: Option<String>,
    default_repo: Option<PathBuf>,
    tree: clap::Command,
    /// The review `review_open` made current in this session. Calls hold the lock while they run, so they never overlap.
    session: Mutex<Option<i64>>,
    temp_files: AtomicU64,
}

impl Server {
    pub fn new(g: &Globals, allow: Allow) -> Server {
        let mut base = vec![];
        if let Some(p) = &g.db {
            base.push(format!("--db={}", p.display()));
        }
        if let Some(p) = &g.home {
            base.push(format!("--home={}", p.display()));
        }
        if g.offline {
            base.push("--offline".into());
        }
        if g.dry_run {
            base.push("--dry-run".into());
        }
        Server {
            allow,
            base,
            default_review: g.review.clone().filter(|_| !g.review_from_env),
            default_repo: g.repo_dir.clone(),
            tree: tools::tree(),
            session: Mutex::new(None),
            temp_files: AtomicU64::new(0),
        }
    }

    /// The tools this server offers, as `tools/list` reports them.
    pub fn tools(&self) -> Vec<Tool> {
        tools::TOOLS
            .iter()
            .filter(|t| self.allow.has(t.group))
            .map(|t| {
                let (description, schema) = tools::describe(&self.tree, t);
                let schema = schema.as_object().cloned().unwrap_or_default();
                let annotations = ToolAnnotations::from_raw(
                    None,
                    Some(t.hints.read_only),
                    Some(t.hints.destructive),
                    None,
                    Some(t.hints.open_world),
                );
                Tool::new(t.name, description, Arc::new(schema)).with_annotations(annotations)
            })
            .collect()
    }

    /// Runs one CLI command in process and returns its `--json` envelope.
    fn run_cli(&self, args: Vec<String>) -> Value {
        let mut argv: Vec<OsString> = vec!["perusal-cli".into(), "--json".into()];
        argv.extend(self.base.iter().map(OsString::from));
        argv.extend(args.into_iter().map(OsString::from));
        let (out, err) = (SharedBuf::default(), SharedBuf::default());
        app::run(
            argv,
            Io {
                out: Box::new(out.clone()),
                err: Box::new(err.clone()),
                tty: Default::default(),
            },
        );
        let log = err.text();
        if !log.is_empty() {
            eprint!("{log}");
        }
        serde_json::from_str(out.text().trim()).unwrap_or_else(|e| {
            failure(
                "",
                &CliError::internal(format!("the command printed no result: {e}")),
            )
        })
    }

    /// The review arguments of a call: what it names, else what this session opened, else the server's `-r`.
    fn with_review(&self, spec: &tools::Spec, args: &mut Map<String, Value>, pinned: Option<i64>) {
        if spec.globals.contains(&"repo") && args.get("repo").is_none() {
            if let Some(r) = &self.default_repo {
                args.insert("repo".into(), json!(r.display().to_string()));
            }
        }
        let names_review = args.get("review").is_some() || args.get("target").is_some();
        if spec.globals.contains(&"review") && !names_review {
            if let Some(r) = pinned
                .map(|id| format!("#{id}"))
                .or_else(|| self.default_review.clone())
            {
                args.insert("review".into(), json!(r));
            }
        }
    }

    /// One tool call. `None` when there is no such tool.
    pub fn call(&self, name: &str, args: Map<String, Value>) -> Option<Outcome> {
        let spec = tools::find(name)?;
        let command = spec.path.join(" ");
        if !self.allow.has(spec.group) {
            return Some(Outcome::Done(post::not_allowed(spec)));
        }
        let mut session = self.session.lock().unwrap_or_else(|e| e.into_inner());
        let (_, schema) = tools::describe(&self.tree, spec);
        let mut args = args;
        // only `confirm: true` confirms; anything else that claims the user already agreed is ignored
        let confirmed = spec.kind == tools::Kind::Post && post::take_confirmation(&mut args);
        if spec.kind == tools::Kind::Post {
            args.insert("confirm".into(), json!(true));
        }
        if let Err(m) = tools::check(spec, &schema, &args) {
            return Some(Outcome::Done(failure(
                &command,
                &CliError::invalid_input(m),
            )));
        }
        args.remove("confirm");
        args.retain(|_, v| !v.is_null());
        Some(Outcome::Done(match spec.kind {
            tools::Kind::Post => {
                self.with_review(spec, &mut args, *session);
                return Some(self.prepare(spec, args, confirmed));
            }
            tools::Kind::Ci => {
                self.with_review(spec, &mut args, *session);
                match tools::argv(&self.tree, spec, &args, None) {
                    Ok(argv) => post::ci_of(self.run_cli(argv)),
                    Err(m) => failure(&command, &CliError::invalid_input(m)),
                }
            }
            tools::Kind::Ai => {
                self.with_review(spec, &mut args, *session);
                // an agent runs for minutes: the other tools must not wait for it
                drop(session);
                match tools::argv(&self.tree, spec, &args, None) {
                    Ok(argv) => self.run_cli(argv),
                    Err(m) => failure(&command, &CliError::invalid_input(m)),
                }
            }
            tools::Kind::Command | tools::Kind::Import => {
                if let Some(bad) = legacy_files(spec, &args) {
                    return Some(Outcome::Done(failure(&command, &bad)));
                }
                // `review current` reads only the CLI's state file, which another terminal may have changed since
                if spec.name == "review_current" {
                    if let Some(id) = *session {
                        return Some(Outcome::Done(self.run_cli(vec![
                            format!("--review=#{id}"),
                            "review".into(),
                            "show".into(),
                        ])));
                    }
                }
                self.with_review(spec, &mut args, *session);
                let file = match spec.kind {
                    tools::Kind::Import => match self.write_findings(&args["findings"]) {
                        Ok(f) => Some(f),
                        Err(e) => return Some(Outcome::Done(failure(&command, &e))),
                    },
                    _ => None,
                };
                args.remove("findings");
                let envelope = match tools::argv(&self.tree, spec, &args, file.as_deref()) {
                    Ok(argv) => self.run_cli(argv),
                    Err(m) => failure(&command, &CliError::invalid_input(m)),
                };
                if let Some(f) = file {
                    let _ = std::fs::remove_file(f);
                }
                if spec.name == "review_open"
                    && envelope["ok"] == true
                    && args.get("no_use") != Some(&json!(true))
                    && args.get("dry_run") != Some(&json!(true))
                {
                    if let Some(id) = envelope["review"]["id"].as_i64() {
                        *session = Some(id);
                    }
                }
                envelope
            }
        }))
    }

    /// `comment import` reads a file, so the inline findings go to a private temporary one.
    fn write_findings(&self, findings: &Value) -> CliResult<PathBuf> {
        let n = self.temp_files.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "perusal-mcp-{}-{n}-findings.json",
            std::process::id()
        ));
        let mut o = std::fs::OpenOptions::new();
        o.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            o.mode(0o600);
        }
        use std::io::Write;
        o.open(&path)?.write_all(findings.to_string().as_bytes())?;
        Ok(path)
    }

    /// A resource: the content and its mime type. `Err` carries the failed envelope, when a command produced one.
    fn resource(&self, uri: &str) -> Result<(String, &'static str), Option<Value>> {
        let rest = uri.strip_prefix("perusal://").ok_or(None)?;
        if rest == "skill" {
            return Ok((docs::SKILL.to_string(), "text/markdown"));
        }
        if let Some(subject) = rest.strip_prefix("guide/") {
            let g = docs::guide(subject).ok_or(None)?;
            return Ok((g.text.to_string(), "text/markdown"));
        }
        let rest = rest.strip_prefix("review/").ok_or(None)?;
        let (which, what) = rest.split_once('/').unwrap_or((rest, ""));
        let session = self.session.lock().unwrap_or_else(|e| e.into_inner());
        let review = match which {
            "current" => session
                .map(|id| format!("#{id}"))
                .or_else(|| self.default_review.clone()),
            id => Some(format!("#{}", id.parse::<i64>().map_err(|_| None)?)),
        };
        let command: &[&str] = match what {
            "" => &["review", "show"],
            "files" => &["files", "--limit=100"],
            "drafts" => &["comment", "list"],
            _ => return Err(None),
        };
        let mut argv: Vec<String> = review
            .map(|r| format!("--review={r}"))
            .into_iter()
            .collect();
        if let Some(r) = &self.default_repo {
            argv.push(format!("--repo={}", r.display()));
        }
        argv.extend(command.iter().map(|s| s.to_string()));
        let envelope = self.run_cli(argv);
        if envelope["ok"] == true {
            Ok((envelope.to_string(), "application/json"))
        } else {
            Err(Some(envelope))
        }
    }
}

/// The protocol is read from a duplicate of standard input, not through `std::io::stdin`. A command run in process (a post
/// asks for its confirmation) locks `std::io::stdin`, which a reader waiting for the next message would hold forever.
fn protocol_input() -> CliResult<tokio::fs::File> {
    use std::os::fd::AsFd;
    let fd = std::io::stdin().as_fd().try_clone_to_owned()?;
    Ok(tokio::fs::File::from_std(std::fs::File::from(fd)))
}

/// An `ai` run listens for Ctrl+C and SIGTERM to stop its agent, and that listener outlives the run, so the signals would no
/// longer end the server by themselves. Give a running agent a moment to be stopped, then exit.
fn exit_on_signal() {
    use tokio::signal::unix::{signal, SignalKind};
    for kind in [
        SignalKind::interrupt(),
        SignalKind::terminate(),
        SignalKind::hangup(),
    ] {
        if let Ok(mut s) = signal(kind) {
            tokio::spawn(async move {
                s.recv().await;
                tokio::time::sleep(std::time::Duration::from_secs(2)).await;
                std::process::exit(130);
            });
        }
    }
}

/// The first CLI's `files <REPO> <BRANCH>` form still exists; a tool call must not slip into it.
fn legacy_files(spec: &tools::Spec, args: &Map<String, Value>) -> Option<CliError> {
    if spec.name != "files_list" {
        return None;
    }
    let paths = args.get("paths")?.as_array()?;
    let first = std::path::Path::new(paths.first()?.as_str()?);
    (first.is_absolute() || first.join(".git").exists()).then(|| {
        CliError::invalid_input("paths are relative to the repository root, like src/**/*.rs")
    })
}

/// The envelope of an error found before or instead of running a command.
fn failure(command: &str, e: &CliError) -> Value {
    let opts = Options {
        format: Format::Json,
        ..Options::default()
    };
    let (mut o, out, _) = buffered(opts, command);
    o.fail(e);
    serde_json::from_str(out.text().trim()).unwrap_or(Value::Null)
}

#[derive(Clone)]
struct Handler(Arc<Server>);

impl Handler {
    /// The rest of a post: the user's yes (when the client can ask for one), then the post itself.
    async fn post(
        &self,
        pending: post::Pending,
        context: &RequestContext<RoleServer>,
    ) -> Result<Value, ErrorData> {
        if let Err(refusal) = post::ask_user(context, &pending).await {
            return Ok(refusal);
        }
        self.blocking(move |s| s.publish(pending)).await
    }
}

impl Handler {
    /// Commands block (git, the database, the hosts), so they run off the protocol's threads.
    async fn blocking<T: Send + 'static>(
        &self,
        f: impl FnOnce(&Server) -> T + Send + 'static,
    ) -> Result<T, ErrorData> {
        let server = self.0.clone();
        tokio::task::spawn_blocking(move || f(&server))
            .await
            .map_err(|e| ErrorData::internal_error(format!("the call failed: {e}"), None))
    }
}

impl ServerHandler for Handler {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(
            ServerCapabilities::builder()
                .enable_tools()
                .enable_resources()
                .enable_prompts()
                .build(),
        )
        .with_server_info(Implementation::new("perusal", env!("CARGO_PKG_VERSION")))
        .with_instructions(prompts::instructions(self.0.allow))
    }

    /// Protocol 2026-07-28 forbids a server asking the client anything, and posting needs that question: with `--allow-post`
    /// only versions that can carry it are negotiated.
    fn supported_protocol_versions(&self) -> Cow<'static, [ProtocolVersion]> {
        Cow::Borrowed(if self.0.allow.post {
            ProtocolVersion::known_up_to(&ProtocolVersion::V_2025_11_25)
        } else {
            ProtocolVersion::KNOWN_VERSIONS
        })
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        Ok(ListToolsResult::with_all_items(self.0.tools()))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let name = request.name.to_string();
        let args = request.arguments.unwrap_or_default();
        let outcome = self
            .blocking({
                let name = name.clone();
                move |s| s.call(&name, args)
            })
            .await?
            .ok_or_else(|| ErrorData::invalid_params(format!("no tool named '{name}'"), None))?;
        let envelope = match outcome {
            Outcome::Done(v) => v,
            Outcome::Post(pending) => self.post(*pending, &context).await?,
        };
        Ok(if envelope["ok"] == true {
            CallToolResult::structured(envelope)
        } else {
            CallToolResult::structured_error(envelope)
        }
        .into())
    }

    async fn list_resources(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListResourcesResult, ErrorData> {
        let resource = |uri: String, name: String, about: &str, mime: &str| {
            Resource::new(uri, name)
                .with_description(about)
                .with_mime_type(mime)
        };
        let mut all = vec![
            resource(
                "perusal://skill".into(),
                "skill".into(),
                "Ground rules and quick start",
                "text/markdown",
            ),
            resource(
                "perusal://review/current".into(),
                "current review".into(),
                "Target, head, progress and drafts of the current review",
                "application/json",
            ),
        ];
        all.extend(docs::GUIDES.iter().map(|g| {
            resource(
                format!("perusal://guide/{}", g.subject),
                format!("guide {}", g.subject),
                g.covers,
                "text/markdown",
            )
        }));
        Ok(ListResourcesResult::with_all_items(all))
    }

    async fn list_resource_templates(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListResourceTemplatesResult, ErrorData> {
        let template = |uri: &str, name: &str, about: &str| {
            ResourceTemplate::new(uri, name)
                .with_description(about)
                .with_mime_type("application/json")
        };
        Ok(ListResourceTemplatesResult::with_all_items(vec![
            template(
                "perusal://review/{id}",
                "review",
                "Summary of a saved review",
            ),
            template(
                "perusal://review/{id}/files",
                "review files",
                "Changed files of a review (first 100; `current` works as the id)",
            ),
            template(
                "perusal://review/{id}/drafts",
                "review drafts",
                "Draft comments of a review",
            ),
        ]))
    }

    async fn read_resource(
        &self,
        request: ReadResourceRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<ReadResourceResponse, ErrorData> {
        let uri = request.uri.clone();
        let (text, mime) = self
            .blocking(move |s| s.resource(&uri))
            .await?
            .map_err(|envelope| {
                ErrorData::resource_not_found(format!("cannot read {}", request.uri), envelope)
            })?;
        let contents = ResourceContents::text(text, request.uri).with_mime_type(mime);
        Ok(ReadResourceResult::new(vec![contents]).into())
    }

    async fn list_prompts(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListPromptsResult, ErrorData> {
        Ok(ListPromptsResult::with_all_items(prompts::list()))
    }

    async fn get_prompt(
        &self,
        request: GetPromptRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<GetPromptResponse, ErrorData> {
        prompts::get(&request.name, request.arguments.as_ref())
            .map(Into::into)
            .map_err(|m| ErrorData::invalid_params(m, None))
    }
}

/// Serves MCP on stdin and stdout until the client closes stdin.
pub fn serve(ctx: &mut Ctx, allow: Allow) -> CliResult {
    // stdout belongs to the protocol: the CLI's own closing envelope must not follow it
    ctx.out.opts.format = Format::Human;
    if allow.post {
        eprintln!("perusal mcp: posting tools are on; each call needs confirm: true, and clients with elicitation ask you");
    }
    let server = Arc::new(Server::new(&ctx.g, allow));
    eprintln!(
        "perusal mcp {}: {} tools on stdio",
        env!("CARGO_PKG_VERSION"),
        server.tools().len()
    );
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map_err(|e| CliError::internal(format!("cannot start the server: {e}")))?;
    runtime.block_on(async move {
        if allow.ai {
            exit_on_signal();
        }
        let transport = (protocol_input()?, rmcp::transport::io::stdio().1);
        let running = match Handler(server).serve(transport).await {
            Ok(r) => r,
            // the client closed stdin before initialising: a normal end
            Err(rmcp::service::ServerInitializeError::ConnectionClosed(_)) => return Ok(()),
            Err(e) => return Err(CliError::internal(format!("MCP handshake failed: {e}"))),
        };
        running
            .waiting()
            .await
            .map(|_| ())
            .map_err(|e| CliError::internal(format!("the MCP server stopped: {e}")))
    })
}
