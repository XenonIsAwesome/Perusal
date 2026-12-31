//! `perusal-cli auth`: sign in to hosts, show who you are, sign out.
//!
//! A token never travels on the command line: it comes from standard input (`--token-stdin`), from `PERUSAL_TOKEN`, from the
//! `gh`/`glab` login (`--from-cli`, `import`) or from the device flow. Tokens are stored by the desktop app's store
//! (keychain, else a 0600 file), so signing in here signs the app in, and the other way round. Nothing here prints a token.
//! Logic is in `perusal_session::accounts`; this file parses arguments and prints.
//!
//! Helpers for other commands: [`auth_required`], [`weak_token`], [`require_token`] and [`from_session`] give the exit-4 error with a
//! hint that points at `auth login`.
use crate::ctx::Ctx;
use crate::error::{CliError, CliResult, Code};
use crate::meta::CommandMetaExt;
use crate::output::Row;
use clap::{Arg, ArgAction, ArgMatches, Command};
use perusal_session::accounts::{self, Probe, TokenSource};
use perusal_session::Error as SessionError;
use serde_json::{json, Value};
use std::io::Read;

// ---- helpers for every command that needs an account ----

/// Exit 4 with a hint to sign in: `message` says what is wrong, `host` is what to sign in to.
pub fn auth_required(host: &str, message: impl Into<String>) -> CliError {
    CliError::new(Code::AuthRequired, message).hint(accounts::login_hint(host))
}

/// Exit 4 for a token that works but is too narrow. The hint points at the page that creates a token with the right scopes.
pub fn weak_token(host: &str, kind: &str, have: &[String]) -> CliError {
    CliError::new(
        Code::AuthRequired,
        accounts::weak_token(host, kind, have).to_string(),
    )
    .hint(format!(
        "perusal-cli auth token-page {host}, then {}",
        accounts::login_hint(host)
    ))
}

/// The token for `host`, or exit 4 telling the user to sign in. Call before any request that needs an account.
pub fn require_token(host: &str) -> CliResult<String> {
    accounts::require_token(host).map_err(from_session)
}

/// A session error as a CLI error; an auth failure gets the `auth login` hint (and the other kinds keep their code).
pub fn from_session(e: SessionError) -> CliError {
    match e {
        SessionError::AuthRequired { host, why } => auth_required(&host, why),
        other => crate::opened::session_err(other),
    }
}

// ---- command definitions ----

fn host_arg() -> Arg {
    Arg::new("host")
        .value_name("HOST")
        .required(true)
        .help("Host name such as github.com or git.example.com (no scheme)")
}
fn kind_arg() -> Arg {
    Arg::new("kind")
        .long("kind")
        .value_name("KIND")
        .value_parser(["github", "gitlab"])
        .help("Provider kind; needed for a host that is not configured yet (see `host add`)")
}
fn no_verify() -> Arg {
    Arg::new("no_verify")
        .long("no-verify")
        .action(ArgAction::SetTrue)
        .help("Save without asking the host who the token belongs to (works offline)")
}

pub fn command() -> Command {
    Command::new("auth")
        .about("Sign in to hosts: tokens, device flow, gh/glab import")
        .guide("auth")
        .subcommand_required(true)
        .arg_required_else_help(true)
        .subcommand(
            Command::new("status")
                .about("Hosts, who you are on each, where the token lives and what it can do (with HOST: exit 4 unless the token works)")
                .arg(Arg::new("host").value_name("HOST").help("Only this host")),
        )
        .subcommand(
            Command::new("login")
                .about("Save a token for a host (stdin, PERUSAL_TOKEN, --device or --from-cli); the app is signed in too")
                .arg(host_arg())
                .arg(kind_arg())
                .arg(Arg::new("token_stdin").long("token-stdin").action(ArgAction::SetTrue).help("Read the token from standard input (pipe it in; a terminal is refused)"))
                .arg(Arg::new("device").long("device").action(ArgAction::SetTrue).help("Sign in in the browser with the OAuth device flow (needs an OAuth app: --client-id or the one in settings)"))
                .arg(Arg::new("client_id").long("client-id").value_name("ID").requires("device").help("OAuth client id for --device (not a secret)"))
                .arg(Arg::new("from_cli").long("from-cli").action(ArgAction::SetTrue).help("Take the token of the gh (GitHub) or glab (GitLab) login for this host"))
                .arg(no_verify())
                // a token typed as a word: caught so the error never repeats it (clap would echo the unknown argument)
                .arg(Arg::new("stray").num_args(0..).hide(true))
                .group(clap::ArgGroup::new("how").args(["token_stdin", "device", "from_cli"]).multiple(false)),
        )
        .subcommand(
            Command::new("import")
                .about("Import every login of the gh and glab CLIs (GitHub Enterprise and self-hosted GitLab included)")
                .arg(Arg::new("host").long("host").value_name("HOST").help("Only this host"))
                .arg(no_verify()),
        )
        .subcommand(
            Command::new("logout")
                .about("Delete the saved token of a host (the desktop app is signed out of it too)")
                .needs_yes()
                .arg(host_arg()),
        )
        .subcommand(
            Command::new("token-page")
                .about("Print the address of the page that creates a token with the right scopes (GitHub repo, GitLab api)")
                .arg(host_arg())
                .arg(kind_arg())
                .arg(Arg::new("open").long("open").action(ArgAction::SetTrue).help("Also open it in the browser")),
        )
}

pub fn run(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    crate::cmds::config::warn_unreadable(ctx);
    match m.subcommand() {
        Some(("status", s)) => status(ctx, s),
        Some(("login", s)) => login(ctx, s),
        Some(("import", s)) => import(ctx, s),
        Some(("logout", s)) => logout(ctx, s),
        Some(("token-page", s)) => token_page(ctx, s),
        _ => Err(CliError::invalid_input(
            "auth needs a subcommand: status, login, import, logout or token-page",
        )),
    }
}

// ---- shared pieces ----

fn host_of(m: &ArgMatches, key: &str) -> CliResult<String> {
    accounts::normalize_host(m.get_one::<String>(key).map(String::as_str).unwrap_or(""))
        .map_err(from_session)
}

/// The kind of `host`: the configured one, else `--kind`; an unknown host without `--kind` is an error that says how to add it.
/// A `--kind` for an unknown host adds it (as `host add` does).
fn kind_for(m: &ArgMatches, host: &str) -> CliResult<String> {
    let given = m.get_one::<String>("kind").cloned();
    match (accounts::host_kind(host), given) {
        (Some(k), None) => Ok(k),
        (Some(k), Some(g)) if k == g => Ok(k),
        (_, Some(g)) => {
            accounts::add_host(host, &g).map_err(from_session)?;
            Ok(g)
        }
        (None, None) => Err(CliError::invalid_input(format!(
            "{host} is not a configured host, so its kind is unknown"
        ))
        .hint(format!(
            "perusal-cli host add {host} --kind github|gitlab  (or pass --kind to this command)"
        ))),
    }
}

/// Reads a whole token from stdin; a terminal is refused so a pasted token is never echoed on screen.
fn token_from_stdin(ctx: &Ctx) -> CliResult<String> {
    if ctx.tty.stdin {
        return Err(CliError::invalid_input("--token-stdin reads the token from a pipe, and standard input is a terminal (a typed token would show on screen)")
            .hint("printf %s \"$TOKEN\" | perusal-cli auth login <host> --token-stdin   (or use --device, --from-cli, or PERUSAL_TOKEN)"));
    }
    let mut s = String::new();
    std::io::stdin().take(64 * 1024).read_to_string(&mut s)?;
    let t = s.trim().to_string();
    if t.is_empty() {
        return Err(CliError::invalid_input(
            "standard input was empty: no token to save",
        ));
    }
    Ok(t)
}

/// Checks the token with the host (unless `--no-verify`). A rejected or too narrow token is exit 4 and is not saved.
fn verify(
    ctx: &mut Ctx,
    m: &ArgMatches,
    host: &str,
    kind: &str,
    token: &str,
) -> CliResult<Option<Probe>> {
    if m.get_flag("no_verify") {
        return Ok(None);
    }
    ctx.require_network("checking the token with the host")
        .map_err(|e| e.hint("add --no-verify to save it without checking"))?;
    let p = accounts::probe(host, kind, token).map_err(from_session)?;
    if p.enough(kind) == Some(false) {
        return Err(weak_token(host, kind, p.scopes.as_deref().unwrap_or(&[])));
    }
    Ok(Some(p))
}

fn source_name(s: TokenSource) -> &'static str {
    s.as_str()
}

// ---- login ----

fn login(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    if m.get_many::<String>("stray").is_some() {
        return Err(CliError::invalid_input(
            "a token is never given as an argument (it would show in ps, shell history and logs)",
        )
        .hint("printf %s \"$TOKEN\" | perusal-cli auth login <host> --token-stdin"));
    }
    let host = host_of(m, "host")?;
    let kind = kind_for(m, &host)?;
    let token = if m.get_flag("token_stdin") {
        token_from_stdin(ctx)?
    } else if m.get_flag("device") {
        ctx.require_network("the device flow")?;
        let id = accounts::client_id_for(&host, m.get_one::<String>("client_id").map(String::as_str)).ok_or_else(|| {
            CliError::invalid_input(format!("the device flow needs an OAuth client id for {host}, and none is configured"))
                .hint(format!("perusal-cli auth login {host} --device --client-id ID   (or sign in with a token: perusal-cli auth token-page {host})"))
        })?;
        let t = accounts::device_login(&host, &kind, &id, &mut |code, uri| {
            let line = format!("open {uri} and enter the code {code}");
            ctx.out.progress(&line);
        })
        .map_err(from_session)?;
        t
    } else if m.get_flag("from_cli") {
        accounts::import_cli(&host, &kind).map_err(from_session)?
    } else if let Some(t) = std::env::var("PERUSAL_TOKEN")
        .ok()
        .filter(|t| !t.trim().is_empty())
    {
        ctx.out.verbose("token taken from PERUSAL_TOKEN");
        t.trim().to_string()
    } else {
        return Err(CliError::invalid_input("no token to save: say where it comes from")
            .hint(format!("printf %s \"$TOKEN\" | perusal-cli auth login {host} --token-stdin   (or --device, --from-cli; the page to create one: perusal-cli auth token-page {host})")));
    };
    let probe = verify(ctx, m, &host, &kind, &token)?;
    if ctx.g.dry_run {
        ctx.out.doc(
            json!({"host": host, "kind": kind, "saved": false, "dry_run": true, "user": probe.as_ref().map(|p| p.user.clone())}),
            format!("dry run: the token for {host} is valid and would be saved"),
        );
        return Ok(());
    }
    let src = accounts::store_token(&host, &token).map_err(from_session)?;
    let user = probe.as_ref().map(|p| p.user.clone());
    let human = format!(
        "{} signed in to {host}{} (token in {})",
        ctx.out.style().green("✓"),
        user.as_ref()
            .map(|u| format!(" as {u}"))
            .unwrap_or_default(),
        describe_source(src),
    );
    ctx.out.doc(
        json!({
            "host": host, "kind": kind, "saved": true, "user": user, "source": source_name(src),
            "scopes": probe.as_ref().and_then(|p| p.scopes.clone()),
            "verified": probe.is_some(),
        }),
        human,
    );
    Ok(())
}

fn describe_source(s: TokenSource) -> &'static str {
    match s {
        TokenSource::Keychain => "the OS keychain",
        TokenSource::File => "a 0600 file in ~/.config/perusal/tokens",
        TokenSource::Env => "PERUSAL_TOKEN",
    }
}

// ---- import ----

fn import(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    let only = match m.get_one::<String>("host") {
        Some(h) => Some(accounts::normalize_host(h).map_err(from_session)?),
        None => None,
    };
    let found: Vec<_> = accounts::import_all_cli()
        .into_iter()
        .filter(|(h, _, _)| only.as_ref().is_none_or(|o| o == h))
        .collect();
    if found.is_empty() {
        let have: Vec<&str> = ["gh", "glab"]
            .into_iter()
            .filter(|p| accounts::program_installed(p))
            .collect();
        return Err(CliError::new(
            Code::Empty,
            if have.is_empty() {
                "neither gh nor glab is installed, so there is nothing to import".to_string()
            } else {
                format!(
                    "{} {} no login{} to import",
                    have.join(" and "),
                    if have.len() == 1 { "has" } else { "have" },
                    only.as_ref()
                        .map(|h| format!(" for {h}"))
                        .unwrap_or_default()
                )
            },
        )
        .hint(accounts::login_hint("<host>")));
    }
    let mut rows: Vec<Row> = vec![];
    let (mut saved, mut refused) = (0, 0);
    for (host, kind, token) in found {
        let mut row = Row::new();
        row.insert("host".into(), json!(host));
        row.insert("kind".into(), json!(kind));
        let outcome = (|| -> CliResult<(Option<Probe>, Option<TokenSource>)> {
            if accounts::host_kind(&host).is_none() {
                accounts::add_host(&host, &kind).map_err(from_session)?;
            }
            let p = verify(ctx, m, &host, &kind, &token)?;
            if ctx.g.dry_run {
                return Ok((p, None));
            }
            Ok((
                p,
                Some(accounts::store_token(&host, &token).map_err(from_session)?),
            ))
        })();
        match outcome {
            Ok((p, src)) => {
                row.insert("user".into(), json!(p.as_ref().map(|p| p.user.clone())));
                row.insert("source".into(), json!(src.map(source_name)));
                row.insert(
                    "state".into(),
                    json!(if ctx.g.dry_run {
                        "would_import"
                    } else if p.is_some() {
                        "imported"
                    } else {
                        "imported_unverified"
                    }),
                );
                saved += 1;
            }
            Err(e) => {
                row.insert("user".into(), Value::Null);
                row.insert("source".into(), Value::Null);
                row.insert(
                    "state".into(),
                    json!(if e.code == Code::AuthRequired {
                        "rejected"
                    } else {
                        "failed"
                    }),
                );
                row.insert("detail".into(), json!(e.message));
                refused += 1;
            }
        }
        rows.push(row);
    }
    use crate::output::Col;
    let cols = vec![
        Col::new("host", "HOST"),
        Col::new("kind", "KIND"),
        Col::new("user", "USER"),
        Col::new("source", "SOURCE"),
        Col::new("state", "STATE"),
    ];
    ctx.out.rows(cols, rows);
    if saved == 0 && refused > 0 {
        return Err(auth_required(
            "<host>",
            "no imported token was accepted by its host",
        ));
    }
    Ok(())
}

// ---- status ----

fn status(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    let only = match m.get_one::<String>("host") {
        Some(h) => Some(accounts::normalize_host(h).map_err(from_session)?),
        None => None,
    };
    let mut hosts = accounts::hosts();
    if let Some(o) = &only {
        hosts.retain(|h| &h.host == o);
        if hosts.is_empty() {
            return Err(CliError::not_found(format!("{o} is not a configured host"))
                .hint(format!("perusal-cli host add {o} --kind github|gitlab")));
        }
    }
    let check = !ctx.g.offline;
    let mut docs = vec![];
    let mut human = String::new();
    let mut worst: Option<CliError> = None;
    for h in &hosts {
        let src = accounts::token_source(&h.host);
        let (mut state, mut user, mut scopes, mut enough, mut detail) = (
            "not_signed_in",
            None,
            None::<Vec<String>>,
            None::<bool>,
            None::<String>,
        );
        if src.is_some() {
            state = "unchecked";
            if check {
                let (t, _) =
                    accounts::resolve_token(&h.host).expect("source says there is a token");
                match accounts::probe(&h.host, &h.kind, &t) {
                    Ok(p) => {
                        enough = p.enough(&h.kind);
                        state = if enough == Some(false) { "weak" } else { "ok" };
                        user = Some(p.user.clone());
                        scopes = p.scopes.clone();
                    }
                    Err(SessionError::AuthRequired { .. }) => state = "rejected",
                    Err(e) => {
                        state = "unreachable";
                        detail = Some(e.to_string());
                    }
                }
            }
        }
        if only.is_some() {
            worst = match state {
                "not_signed_in" => Some(auth_required(
                    &h.host,
                    format!("not signed in to {}", h.host),
                )),
                "rejected" => Some(auth_required(
                    &h.host,
                    format!("{} rejected the saved token", h.host),
                )),
                "weak" => Some(weak_token(
                    &h.host,
                    &h.kind,
                    scopes.as_deref().unwrap_or(&[]),
                )),
                "unreachable" => Some(CliError::new(
                    Code::Offline,
                    detail.clone().unwrap_or_default(),
                )),
                _ => None,
            };
        }
        let scope_txt = scopes
            .as_ref()
            .map(|s| {
                if s.is_empty() {
                    "none".to_string()
                } else {
                    s.join(", ")
                }
            })
            .unwrap_or_else(|| "not reported".into());
        human.push_str(&format!(
            "{:<24} {:<7} {:<14} {:<10} {:<14} {}\n",
            h.host,
            h.kind,
            user.clone().unwrap_or_else(|| "-".into()),
            src.map(|s| s.as_str()).unwrap_or("-"),
            state,
            if src.is_some() && check {
                format!("scopes: {scope_txt}")
            } else {
                String::new()
            },
        ));
        docs.push(json!({
            "host": h.host, "kind": h.kind, "signed_in": src.is_some(), "state": state, "user": user,
            "source": src.map(|s| s.as_str()), "scopes": scopes, "scopes_enough": enough,
            "needs_scope": accounts::needed_scope(&h.kind), "detail": detail,
        }));
    }
    let header = format!(
        "{:<24} {:<7} {:<14} {:<10} {}\n",
        "HOST", "KIND", "USER", "SOURCE", "STATE"
    );
    ctx.out.doc(
        json!({"hosts": docs, "checked": check}),
        format!("{header}{}", human.trim_end()),
    );
    if !check {
        ctx.out.warn(
            "not_checked",
            "--offline: the hosts were not asked, so users and scopes are not shown",
        );
    }
    if let Some(e) = worst {
        return Err(e);
    }
    Ok(())
}

// ---- logout ----

fn logout(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    let host = host_of(m, "host")?;
    let src = accounts::token_source(&host);
    if src.is_none() {
        ctx.out.doc(
            json!({"host": host, "removed": false}),
            format!("no saved token for {host}: nothing to remove"),
        );
        return Ok(());
    }
    if ctx.g.dry_run {
        ctx.out.doc(
            json!({"host": host, "removed": false, "dry_run": true}),
            format!("dry run: would delete the saved token of {host}"),
        );
        return Ok(());
    }
    ctx.confirm(&format!(
        "Delete the saved token for {host} (the desktop app is signed out of it too)?"
    ))?;
    let removed = accounts::forget_token(&host);
    let still_env = accounts::token_source(&host) == Some(TokenSource::Env);
    if still_env {
        ctx.out.warn("env_token_remains", "PERUSAL_TOKEN is still set in the environment and is used for every host; unset it to be fully signed out");
    }
    ctx.out.doc(
        json!({"host": host, "removed": removed, "env_token_still_set": still_env}),
        format!("{} signed out of {host}", ctx.out.style().green("✓")),
    );
    Ok(())
}

// ---- token-page ----

fn token_page(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    let host = host_of(m, "host")?;
    let kind = kind_for(m, &host)?;
    let url = accounts::token_page(&host, &kind);
    let scope = accounts::needed_scope(&kind);
    let what = if kind == "gitlab" {
        "scope api (and read_repository)"
    } else {
        "scope repo (fine-grained token: Pull requests read and write, Contents read)"
    };
    if m.get_flag("open") {
        accounts::open_page(&url).map_err(from_session)?;
    }
    ctx.out.doc(json!({"host": host, "kind": kind, "url": url, "scopes": [scope]}), format!("{url}\ncreate a token with {what}, then: printf %s \"$TOKEN\" | perusal-cli auth login {host} --token-stdin"));
    Ok(())
}
