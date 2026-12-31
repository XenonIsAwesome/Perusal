//! `perusal-cli mr`: requests on the host, without opening a review. List yours, show one, find the one of the checked-out branch,
//! ask for a review, print or open its address.
//!
//! The first CLI's `mr <https URL> [--api BASE] [--token T]` stays as an alias of `mr show` (see `legacy::mr`) until it is removed:
//! a lone URL argument keeps its old output.
use crate::ctx::Ctx;
use crate::error::{CliError, CliResult};
use crate::meta::CommandMetaExt;
use crate::opened::{resolve_mr, session_err};
use crate::output::{Col, Paint, Row};
use crate::{legacy, row};
use clap::{Arg, ArgAction, ArgMatches, Command};
use perusal_app::settings::HostCfg;
use perusal_providers::{MrRef, StateFilter};
use perusal_session::mr_list::{self, Drafts, ListQuery, RoleArg};
use serde_json::json;

fn target_arg() -> Arg {
    Arg::new("target")
        .value_name("TARGET")
        .help("A request: URL, github.com/o/r#12, git.acme.dev/g/p!9, or a saved review (#14). Default: the current review")
}

pub fn command() -> Command {
    Command::new("mr")
        .about("Pull and merge requests on the host: list, show, find, request a review, print or open the address")
        .guide("reviews")
        .args_conflicts_with_subcommands(true)
        .arg(Arg::new("args").num_args(0..).value_name("URL").hide(true).help("Old form: mr <URL> prints title, state and CI (use `mr show`)"))
        .arg(Arg::new("api").long("api").value_name("BASE").hide(true).help("Override the API base URL (tests, mock hosts)"))
        .arg(Arg::new("token").long("token").value_name("TOKEN").env("PERUSAL_TOKEN").default_value("").hide(true).help("Access token (prefer the token store)"))
        .subcommand(
            Command::new("list")
                .about("List requests on your hosts: waiting for your review, yours, assigned to you, or everything you can review")
                .arg(Arg::new("scope").value_name("HOST/PROJECT").help("Only this project, e.g. github.com/rust-lang/rust"))
                .arg(Arg::new("role").long("role").value_name("ROLE").value_parser(["reviewer", "author", "assignee", "any"]).default_value("reviewer")
                    .help("reviewer: waiting for you; author: yours; assignee: assigned to you; any: every request in repositories you can review in. GitHub cannot list reviewer reliably, so it answers with any (a warning says so)"))
                .arg(Arg::new("state").long("state").value_name("STATE").value_parser(["open", "merged", "closed", "all"]).default_value("open").help("State of the request"))
                .arg(Arg::new("host").long("host").value_name("HOST").help("Only this host (see `host list`)"))
                .arg(Arg::new("author").long("author").value_name("LOGIN").help("Only requests by this login (@me is you)"))
                .arg(Arg::new("assignee").long("assignee").value_name("LOGIN").help("Only requests assigned to this login (@me is you)"))
                .arg(Arg::new("label").long("label").value_name("LABEL").action(ArgAction::Append).help("Only requests with this label (repeat: all of them)"))
                .arg(Arg::new("query").long("query").value_name("TEXT").help("Match title, description, project, author or #number"))
                .arg(Arg::new("draft").long("draft").value_name("MODE").value_parser(["include", "exclude", "only"]).default_value("include").help("Draft requests")),
        )
        .subcommand(
            Command::new("show")
                .about("Title, state, author, CI, reviewers and threads of one request, from the host")
                .arg(target_arg())
                .arg(Arg::new("description").long("description").action(ArgAction::SetTrue).help("Also print the description")),
        )
        .subcommand(
            Command::new("find")
                .about("The open request whose source branch is checked out (looked up through the origin remote)")
                .arg(Arg::new("branch").long("branch").value_name("BRANCH").help("Another branch than the checked-out one")),
        )
        .subcommand(
            Command::new("request-review")
                .about("Ask people to review the request (posts to the host)")
                .posts_to_host()
                .arg(Arg::new("users").value_name("USER").num_args(1..).required(true).help("Logins to ask"))
                .arg(Arg::new("target").long("mr").value_name("TARGET").help("The request (default: the current review)")),
        )
        .subcommand(
            Command::new("url")
                .about("Print the address of the request")
                .arg(target_arg())
                .arg(Arg::new("ci").long("ci").action(ArgAction::SetTrue).conflicts_with("deep").help("The pipeline / checks page"))
                .arg(Arg::new("deep").long("deep").action(ArgAction::SetTrue).help("A perusal:// link that opens the request in the desktop app")),
        )
        .subcommand(
            Command::new("open")
                .about("Open the request in the web browser")
                .arg(target_arg())
                .arg(Arg::new("ci").long("ci").action(ArgAction::SetTrue).help("Open the pipeline / checks page")),
        )
}

pub fn run(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    crate::cmds::config::warn_unreadable(ctx);
    match m.subcommand() {
        Some(("list", s)) => list(ctx, s),
        Some(("show", s)) => show(ctx, s),
        Some(("find", s)) => find(ctx, s),
        Some(("request-review", s)) => request_review(ctx, s),
        Some(("url", s)) => url(ctx, s),
        Some(("open", s)) => open(ctx, s),
        _ => {
            let args: Vec<&String> = m
                .get_many::<String>("args")
                .map(|a| a.collect())
                .unwrap_or_default();
            if let [url] = args[..] {
                if url.starts_with("https://") || url.starts_with("http://") {
                    return legacy::mr(
                        ctx,
                        url,
                        m.get_one::<String>("api").map(String::as_str),
                        m.get_one::<String>("token").expect("has a default"),
                    );
                }
            }
            Err(CliError::invalid_input(
                "mr needs a subcommand: list, show, find, request-review, url or open",
            )
            .hint("perusal-cli mr list --role reviewer"))
        }
    }
}

// ---- list ----

fn hosts_for(m: &ArgMatches, scope: &Option<(String, String)>) -> CliResult<Vec<HostCfg>> {
    let mut hosts = perusal_session::accounts::hosts();
    let want = m
        .get_one::<String>("host")
        .cloned()
        .or_else(|| scope.as_ref().map(|s| s.0.clone()));
    if let (Some(h), Some((sh, _))) = (m.get_one::<String>("host"), scope) {
        if h != sh {
            return Err(CliError::invalid_input(format!(
                "--host {h} and the scope {sh} name different hosts"
            )));
        }
    }
    if let Some(h) = want {
        if !hosts.iter().any(|x| x.host == h) {
            // a host that is not configured is still tried when the scope names it (token and kind guessed like the desktop app does)
            if scope.is_some() {
                hosts.push(HostCfg {
                    kind: if h.contains("gitlab") {
                        "gitlab".into()
                    } else {
                        "github".into()
                    },
                    host: h,
                });
            } else {
                return Err(CliError::not_found(format!("{h} is not a configured host"))
                    .hint(format!("perusal-cli host add {h}")));
            }
        }
    }
    Ok(hosts)
}

fn list(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    ctx.require_network("mr list")?;
    let scope = m
        .get_one::<String>("scope")
        .map(|s| mr_list::parse_scope(s))
        .transpose()
        .map_err(session_err)?;
    let hosts = hosts_for(m, &scope)?;
    let role = RoleArg::parse(m.get_one::<String>("role").expect("default")).expect("validated");
    let q = ListQuery {
        role,
        state: match m.get_one::<String>("state").map(String::as_str) {
            Some("merged") => StateFilter::Merged,
            Some("closed") => StateFilter::Closed,
            Some("all") => StateFilter::All,
            _ => StateFilter::Open,
        },
        host: m
            .get_one::<String>("host")
            .cloned()
            .or_else(|| scope.as_ref().map(|s| s.0.clone())),
        project: scope.map(|s| s.1),
        author: m.get_one::<String>("author").cloned(),
        assignee: m.get_one::<String>("assignee").cloned(),
        labels: m
            .get_many::<String>("label")
            .map(|v| v.cloned().collect())
            .unwrap_or_default(),
        text: m.get_one::<String>("query").cloned(),
        drafts: Drafts::parse(m.get_one::<String>("draft").expect("default")).expect("validated"),
    };
    let out = mr_list::list(&hosts, &q).map_err(session_err)?;
    for h in &out.fell_back {
        ctx.out.warn("role_fallback", &format!("{h} cannot say reliably which pull requests wait for your review, so this lists every pull request you can review (--role any)"));
    }
    for h in &out.signed_out {
        ctx.out.warn(
            "signed_out",
            &format!(
                "{h} was skipped: no token saved ({})",
                perusal_session::accounts::login_hint(h)
            ),
        );
    }
    for (h, e) in &out.failed {
        ctx.out.warn("host_failed", &format!("{h}: {e}"));
    }
    let rows: Vec<Row> = out
        .rows
        .iter()
        .map(|r| {
            row! {
                "host" => r.host, "project" => r.project, "number" => r.number, "title" => r.title, "author" => r.author,
                "state" => r.state, "draft" => r.draft, "updated" => r.updated, "role" => role.as_str(),
                "labels" => r.labels, "assignees" => r.assignees.iter().map(|p| p.login.clone()).collect::<Vec<_>>(),
                "reviewers" => r.reviewers.iter().map(|p| p.login.clone()).collect::<Vec<_>>(), "url" => r.url,
            }
        })
        .collect();
    fn dim_no(s: &str) -> Paint {
        if s == "no" {
            Paint::Dim
        } else {
            Paint::Plain
        }
    }
    ctx.out.rows(
        vec![
            Col::new("project", "PROJECT"),
            Col::new("number", "#").right(),
            Col::new("title", "TITLE"),
            Col::new("author", "AUTHOR"),
            Col::new("state", "STATE"),
            Col::new("draft", "DRAFT").paint(dim_no),
            Col::new("updated", "UPDATED"),
            Col::new("url", "URL"),
        ],
        rows,
    );
    ctx.out.hint("perusal-cli review open <URL>");
    Ok(())
}

// ---- show ----

fn target_of(ctx: &mut Ctx, m: &ArgMatches) -> CliResult<MrRef> {
    let t = m.get_one::<String>("target").cloned();
    resolve_mr(ctx, t.as_deref())
}

fn show(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    let mr = target_of(ctx, m)?;
    let url = perusal_session::canonical(&mr);
    ctx.require_network(&format!("asking the host about {url}"))?;
    let st = perusal_session::fetch_remote_state(&mr).map_err(session_err)?;
    let i = &st.info;
    let state = perusal_session::norm_state(&i.state);
    let unresolved = st.threads.iter().filter(|t| !t.resolved).count();
    let names =
        |v: &[perusal_providers::Person]| v.iter().map(|p| p.login.clone()).collect::<Vec<_>>();
    let mut data = json!({
        "url": url, "host": mr.host, "project": mr.project, "number": mr.number,
        "title": i.title, "state": state, "draft": i.draft, "labels": i.labels, "author": i.author,
        "head": i.head_sha, "source_branch": i.source_ref, "target_branch": i.base_ref,
        "ci": perusal_session::ci_label(&st.ci), "web_url": i.web_url,
        "assignees": names(&i.assignees), "reviewers": names(&i.reviewers),
        "threads": {"total": st.threads.len(), "unresolved": unresolved},
        "me": st.me,
    });
    let s = ctx.out.style();
    let draft = if i.draft { ", draft" } else { "" };
    let mut human = format!("{}  [{state}{draft}]  {url}\n", s.bold(&i.title));
    human.push_str(&format!("  author     {}\n", i.author));
    human.push_str(&format!("  branches   {} → {}\n", i.source_ref, i.base_ref));
    human.push_str(&format!(
        "  head       {}   CI {}\n",
        i.head_sha.chars().take(7).collect::<String>(),
        perusal_session::ci_label(&st.ci)
    ));
    if !i.reviewers.is_empty() {
        human.push_str(&format!(
            "  reviewers  {}\n",
            names(&i.reviewers).join(", ")
        ));
    }
    if !i.assignees.is_empty() {
        human.push_str(&format!(
            "  assignees  {}\n",
            names(&i.assignees).join(", ")
        ));
    }
    if !i.labels.is_empty() {
        human.push_str(&format!("  labels     {}\n", i.labels.join(", ")));
    }
    human.push_str(&format!(
        "  threads    {} ({} unresolved)\n",
        st.threads.len(),
        unresolved
    ));
    if m.get_flag("description") {
        data["description"] = json!(i.description);
        human.push_str(&format!("\n{}\n", i.description.trim_end()));
    }
    ctx.out.hint(&format!("perusal-cli review open {url}"));
    ctx.out.doc(data, human.trim_end().to_string());
    Ok(())
}

// ---- find ----

fn find(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    let dir = ctx.repo_dir();
    let top = crate::repo::top_level(&dir).ok_or_else(|| {
        CliError::invalid_input(format!("{} is not inside a git repository", dir.display()))
            .hint("run it inside the repository, or pass -C DIR")
    })?;
    let branch = match m.get_one::<String>("branch") {
        Some(b) => b.clone(),
        None => crate::repo::current_branch(&top).ok_or_else(|| {
            CliError::invalid_input("HEAD is detached, so there is no checked-out branch")
                .hint("perusal-cli mr find --branch <BRANCH>")
        })?,
    };
    ctx.require_network("mr find")?;
    let hosts = perusal_session::accounts::hosts();
    match perusal_session::remote_review::find_branch_mr(&top, &branch, &hosts)
        .map_err(session_err)?
    {
        Some((mr, url)) => {
            ctx.out.hint(&format!("perusal-cli review open {url}"));
            ctx.out.doc(
                json!({"found": true, "branch": branch, "url": url, "host": mr.host, "project": mr.project, "number": mr.number}),
                url,
            );
            Ok(())
        }
        None => Err(CliError::not_found(format!(
            "no open request has {branch} as its source branch on the origin host"
        ))
        .hint("push the branch and open a request, or pass --branch <BRANCH>")),
    }
}

// ---- request-review ----

fn request_review(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    let users: Vec<String> = m
        .get_many::<String>("users")
        .expect("required")
        .map(|u| u.trim().trim_start_matches('@').to_string())
        .filter(|u| !u.is_empty())
        .collect();
    if users.is_empty() {
        return Err(CliError::invalid_input("no login given"));
    }
    let mr = target_of(ctx, m)?;
    let url = perusal_session::canonical(&mr);
    if ctx.g.dry_run {
        ctx.out.doc(
            json!({"dry_run": true, "url": url, "users": users}),
            format!("dry run: would ask {} to review {url}", users.join(", ")),
        );
        return Ok(());
    }
    ctx.require_network("mr request-review")?;
    ctx.confirm(&format!(
        "Ask {} to review {url} (the host notifies them)",
        users.join(", ")
    ))?;
    perusal_session::remote_review::request_review(&mr, &users).map_err(session_err)?;
    ctx.out.doc(
        json!({"dry_run": false, "url": url, "users": users, "requested": users.len()}),
        format!(
            "{} asked {} to review {url}",
            ctx.out.style().green("✓"),
            users.join(", ")
        ),
    );
    Ok(())
}

// ---- url, open ----

fn address(mr: &MrRef, ci: bool, deep: bool) -> (String, &'static str) {
    let web = perusal_session::canonical(mr);
    if deep {
        (perusal_core::brand::deep_link_for(&web), "deep")
    } else if ci {
        (perusal_providers::ci_page(&mr.kind, &web), "ci")
    } else {
        (web, "web")
    }
}

fn url(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    let mr = target_of(ctx, m)?;
    let (u, kind) = address(&mr, m.get_flag("ci"), m.get_flag("deep"));
    ctx.out.doc(json!({"url": u, "kind": kind}), u);
    Ok(())
}

fn open(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    let mr = target_of(ctx, m)?;
    let (u, kind) = address(&mr, m.get_flag("ci"), false);
    if ctx.g.dry_run {
        ctx.out.doc(
            json!({"dry_run": true, "url": u, "kind": kind}),
            format!("dry run: would open {u}"),
        );
        return Ok(());
    }
    perusal_session::open_url(&u).map_err(|e| {
        let ce = session_err(e);
        ce.hint(format!("open it yourself: {u}"))
    })?;
    ctx.out.doc(
        json!({"dry_run": false, "url": u, "kind": kind}),
        format!("{} opened {u}", ctx.out.style().green("✓")),
    );
    Ok(())
}
