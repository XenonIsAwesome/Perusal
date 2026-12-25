//! The requests of the page. [`handle`] is the whole server without the sockets.
use crate::catalogue::{self, Catalogue};
use crate::session::{Action, Session, Verdict};
use crate::setup;
use pulldown_cmark::{html, Event, Options, Parser, Tag, TagEnd};
use serde::Deserialize;
use serde_json::{json, Value};
use std::path::Path;

const PAGE: &str = include_str!("../assets/index.html");

#[derive(Debug)]
pub struct Reply {
    pub status: u16,
    pub content_type: &'static str,
    pub body: String,
}

fn reply(status: u16, content_type: &'static str, body: impl Into<String>) -> Reply {
    Reply {
        status,
        content_type,
        body: body.into(),
    }
}

fn error(status: u16, message: impl Into<String>) -> Reply {
    let body = json!({ "error": message.into() }).to_string();
    reply(status, "application/json", body)
}

/// The body of `POST /api/state`. Without a session a new run is started.
#[derive(Deserialize)]
struct Request {
    #[serde(default)]
    session: Option<Value>,
    #[serde(default)]
    action: Option<Action>,
    /// The branch under test, as typed into the Setup panel.
    #[serde(default)]
    branch: Option<String>,
}

/// `catalogue_path` is read on every request, so edits and branch switches show up on the next click.
pub fn handle(
    method: &str,
    url: &str,
    body: &str,
    catalogue_path: &Path,
    paths: &setup::Paths,
    commit: &str,
) -> Reply {
    match (method, url.split('?').next().unwrap_or_default()) {
        ("GET", "/") => reply(200, "text/html; charset=utf-8", PAGE),
        ("POST", "/api/state") => match std::fs::read_to_string(catalogue_path) {
            Ok(src) => state(&catalogue::parse(&src), body, paths, commit),
            Err(e) => error(500, format!("{}: {e}", catalogue_path.display())),
        },
        _ => error(404, "not found"),
    }
}

fn state(cat: &Catalogue, body: &str, paths: &setup::Paths, commit: &str) -> Reply {
    if cat.workflows.is_empty() {
        return error(500, "the catalogue has no workflows");
    }
    let request: Request = match serde_json::from_str(body) {
        Ok(r) => r,
        Err(e) => return error(400, format!("bad request: {e}")),
    };
    let mut session = match request.session {
        Some(v) => match Session::from_value(v) {
            Ok(s) => s,
            Err(e) => return error(400, e),
        },
        None => Session::new(cat),
    };
    // The action names a workflow by the id the page showed, so it is applied before a changed catalogue renumbers them.
    if let Some(action) = &request.action {
        if let Err(e) = session.apply(action, commit) {
            return error(400, e);
        }
    }
    session.reconcile(cat);
    let current = session.current().and_then(|item| {
        let w = cat.workflows.iter().find(|w| w.id == item.id)?;
        Some(json!({
            "id": item.id,
            "title": item.title,
            "note": item.note,
            "html": render(&format!("{}\n{}", setup::workflow_requests(paths, &w.body), w.body)),
        }))
    });
    let view = json!({
        "session": session,
        "current": current,
        "commit": commit,
        "setup": render(&cat.setup),
        "helper": render(&setup::guide(paths, request.branch.as_deref())),
        "total": session.items.len(),
        "working": session.count(Some(Verdict::Working)),
        "not_working": session.count(Some(Verdict::NotWorking)),
        "report": session.report(commit),
    });
    reply(200, "application/json", view.to_string())
}

/// Markdown to HTML. Raw HTML shows as text, and only web links stay links (relative ones lead nowhere here).
pub fn render(markdown: &str) -> String {
    let mut dropped = Vec::new();
    let events =
        Parser::new_ext(markdown, Options::ENABLE_TABLES).filter_map(|event| match event {
            Event::Html(t) | Event::InlineHtml(t) => Some(Event::Text(t)),
            Event::Start(Tag::Link { ref dest_url, .. } | Tag::Image { ref dest_url, .. }) => {
                let web = dest_url.starts_with("https://") || dest_url.starts_with("http://");
                dropped.push(!web);
                web.then_some(event)
            }
            Event::End(TagEnd::Link | TagEnd::Image) => {
                (!dropped.pop().unwrap_or(false)).then_some(event)
            }
            _ => Some(event),
        });
    let mut out = String::new();
    html::push_html(&mut out, events);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn catalogue_file(name: &str, text: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!("qa-{}-{name}.md", std::process::id()));
        std::fs::write(&path, text).unwrap();
        path
    }

    /// Folders that do not exist: the Setup panel says so and the workflows carry no links.
    fn nowhere() -> setup::Paths {
        setup::Paths {
            repo: "/nonexistent/repo".into(),
            corpus: "/nonexistent/corpus".into(),
        }
    }

    fn post(path: &Path, body: Value) -> (u16, Value) {
        let r = handle(
            "POST",
            "/api/state",
            &body.to_string(),
            path,
            &nowhere(),
            "abc",
        );
        (r.status, serde_json::from_str(&r.body).unwrap())
    }

    #[test]
    fn a_run_from_start_to_report_reading_the_file_each_time() {
        let path = catalogue_file("run", "## WF-01: a\n\nfirst\n\n## WF-02: b\n\nsecond\n");
        let (status, view) = post(&path, json!({}));
        assert_eq!(status, 200);
        assert_eq!(view["current"]["id"], "WF-01");
        assert_eq!(view["current"]["html"], "<p>first</p>\n");
        let (_, view) = post(
            &path,
            json!({"session": view["session"], "action": {"type": "skip", "id": "WF-01"}}),
        );
        assert_eq!(view["current"]["id"], "WF-02");
        std::fs::write(&path, "## WF-01: a\n\nedited\n\n## WF-02: b\n\nsecond\n").unwrap();
        let (_, view) = post(
            &path,
            json!({"session": view["session"],
                   "action": {"type": "verdict", "id": "WF-02", "verdict": "not_working"}}),
        );
        assert_eq!(view["current"]["html"], "<p>edited</p>\n");
        assert_eq!(view["not_working"], 1);
        assert_eq!(view["total"], 2);
        assert!(view["report"].as_str().unwrap().contains("WF-02: b"));
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn a_verdict_stays_with_the_workflow_on_screen_when_ids_are_renumbered() {
        let path = catalogue_file("renumber", "## WF-01: a\n\n## WF-02: b\n\n## WF-03: c\n");
        let (_, view) = post(&path, json!({}));
        let (_, view) = post(
            &path,
            json!({"session": view["session"], "action": {"type": "skip", "id": "WF-01"}}),
        );
        assert_eq!(view["current"]["title"], "b");
        std::fs::write(&path, "## WF-01: b\n\n## WF-02: c\n").unwrap();
        let (_, view) = post(
            &path,
            json!({"session": view["session"],
                   "action": {"type": "verdict", "id": "WF-02", "verdict": "working"}}),
        );
        assert_eq!(view["session"]["items"][0]["title"], "b");
        assert_eq!(view["session"]["items"][0]["verdict"], "working");
        assert_eq!(view["current"]["title"], "c");
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn the_setup_panel_comes_with_the_typed_branch() {
        let path = catalogue_file("panel", "## WF-01: a\n\nx\n");
        let (status, view) = post(&path, json!({"branch": "cli/y"}));
        assert_eq!(status, 200);
        let helper = view["helper"].as_str().unwrap();
        assert!(helper.contains("git switch cli/y"), "{helper}");
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn bad_requests_are_refused() {
        let path = catalogue_file("bad", "## WF-01: a\n\nx\n");
        for body in [
            json!({"session": {"format": "nope"}}),
            json!({"action": {"type": "dance"}}),
            json!({"action": {"type": "skip", "id": "WF-07"}}),
        ] {
            let (status, view) = post(&path, body);
            assert_eq!(status, 400);
            assert!(view["error"].is_string());
        }
        assert_eq!(
            handle("GET", "/nope", "", &path, &nowhere(), "").status,
            404
        );
        std::fs::remove_file(&path).unwrap();
        assert_eq!(post(&path, json!({})).0, 500);
    }

    #[test]
    fn markdown_is_rendered_without_raw_html_or_dead_links() {
        let html = render(
            "<script>x</script>\n\na <b>b</b> [web](https://e.com) [rel](README.md) [js](javascript:x)\n",
        );
        assert!(!html.contains("<script>") && !html.contains("<b>"));
        assert!(html.contains("<a href=\"https://e.com\">web</a>"));
        assert!(html.contains("rel js"), "{html}");
        assert!(render("| a |\n|---|\n| 1 |\n").contains("<table>"));
    }
}
