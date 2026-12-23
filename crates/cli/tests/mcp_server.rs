//! `perusal-cli mcp`, driven by a JSON-RPC client over its stdio, on a repository made by `dev gen`.
mod common;
use common::{assert_snapshot, cli, gen_repo};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

struct Client {
    child: Child,
    stdin: Option<ChildStdin>,
    stdout: BufReader<ChildStdout>,
    id: u64,
}

impl Client {
    fn start(home: &Path, cwd: &Path, args: &[&str]) -> Client {
        let mut c = Command::new(assert_cmd::cargo::cargo_bin("perusal-cli"));
        for (k, _) in std::env::vars() {
            if k.starts_with("PERUSAL_") || k.starts_with("XDG_") {
                c.env_remove(k);
            }
        }
        let mut child = c
            .env("HOME", home)
            .env("PERUSAL_DB", home.join("shared.sqlite"))
            .current_dir(cwd)
            .arg("mcp")
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let stdin = child.stdin.take();
        let stdout = BufReader::new(child.stdout.take().unwrap());
        Client {
            child,
            stdin,
            stdout,
            id: 0,
        }
    }

    fn send(&mut self, v: Value) {
        let s = self.stdin.as_mut().unwrap();
        writeln!(s, "{v}").unwrap();
        s.flush().unwrap();
    }

    /// Sends a request and returns the whole response message.
    fn request(&mut self, method: &str, params: Value) -> Value {
        self.id += 1;
        let id = self.id;
        self.send(json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        loop {
            let mut line = String::new();
            assert!(
                self.stdout.read_line(&mut line).unwrap() > 0,
                "the server closed stdout during {method}"
            );
            // nothing but the protocol may be on stdout
            let v: Value = serde_json::from_str(&line)
                .unwrap_or_else(|e| panic!("not JSON-RPC ({e}): {line}"));
            assert_eq!(v["jsonrpc"], "2.0", "{line}");
            if v["id"] == id {
                return v;
            }
        }
    }

    fn initialize(&mut self) -> Value {
        let r = self.request(
            "initialize",
            json!({"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "test", "version": "0"}}),
        );
        self.send(json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
        r["result"].clone()
    }

    fn call(&mut self, name: &str, arguments: Value) -> Value {
        let r = self.request("tools/call", json!({"name": name, "arguments": arguments}));
        assert!(r["error"].is_null(), "{name}: {r}");
        r["result"].clone()
    }

    /// The envelope of a call that must succeed.
    fn ok(&mut self, name: &str, arguments: Value) -> Value {
        let r = self.call(name, arguments);
        assert_ne!(r["isError"], true, "{name}: {r}");
        let v = r["structuredContent"].clone();
        assert_eq!(v["ok"], true, "{name}: {v}");
        // text content carries the same document for clients that read only text
        let text: Value = serde_json::from_str(r["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(text, v);
        v
    }

    /// The `error` object of a call that must fail.
    fn err(&mut self, name: &str, arguments: Value) -> Value {
        let r = self.call(name, arguments);
        assert_eq!(r["isError"], true, "{name}: {r}");
        r["structuredContent"]["error"].clone()
    }

    /// Closing stdin ends the server with status 0 and no further output.
    fn close(mut self) {
        drop(self.stdin.take());
        let mut rest = String::new();
        std::io::Read::read_to_string(&mut self.stdout, &mut rest).unwrap();
        assert_eq!(rest, "");
        assert!(self.child.wait().unwrap().success());
    }
}

fn env(files: usize) -> (tempfile::TempDir, PathBuf) {
    let h = tempfile::tempdir().unwrap();
    let repo = gen_repo(h.path(), files).canonicalize().unwrap();
    (h, repo)
}

#[test]
fn a_full_local_review_over_stdio() {
    let (h, repo) = env(6);
    let mut c = Client::start(h.path(), &repo, &[]);
    let init = c.initialize();
    assert_eq!(init["serverInfo"]["name"], "perusal");
    assert!(init["instructions"]
        .as_str()
        .unwrap()
        .contains("perusal://skill"));
    for cap in ["tools", "resources", "prompts"] {
        assert!(init["capabilities"][cap].is_object(), "{cap}");
    }

    let tools = c.request("tools/list", json!({}))["result"]["tools"].clone();
    let names: Vec<&str> = tools
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    for want in [
        "review_open",
        "files_list",
        "diff",
        "comment_add",
        "comment_list",
        "submit_dry_run",
    ] {
        assert!(names.contains(&want), "{want} missing from {names:?}");
    }
    assert!(
        !names
            .iter()
            .any(|n| *n == "submit" || n.contains("publish")),
        "{names:?}"
    );

    let opened = c.ok(
        "review_open",
        json!({"target": format!("{}:feature", repo.display())}),
    );
    let id = opened["review"]["id"].as_i64().unwrap();

    let summary = c.ok("files_summary", json!({}));
    assert_eq!(summary["data"]["totals"]["files"], 6);
    let files = c.ok("files_list", json!({"sort": "path asc", "limit": 2}));
    assert_eq!(files["command"], "files");
    assert_eq!(files["page"]["total"], 6);
    assert_eq!(files["page"]["next_offset"], 2);
    let path = files["data"][0]["path"].as_str().unwrap().to_string();

    let diff = c.ok("diff", json!({"paths": [path]}));
    assert!(diff["data"]["files"][0]["rows"]
        .as_array()
        .unwrap()
        .iter()
        .any(|r| r["commentable"] == true));

    let found = c.ok("search", json!({"query": ".", "paths": [path]}));
    let found = found["data"].as_array().unwrap();
    assert!(!found.is_empty() && found.iter().all(|m| m["path"] == path.as_str()));

    c.ok(
        "comment_add",
        json!({"path": path, "line": 1, "body": "--yes looks like a flag but is text"}),
    );
    let imported = c.ok(
        "comment_import",
        json!({"findings": [{"path": path, "start_line": 2, "end_line": 2, "body": "leak", "severity": "major"}]}),
    );
    assert_eq!(imported["data"]["added"], 1);
    let again = c.ok(
        "comment_import",
        json!({"findings": [{"path": path, "start_line": 2, "end_line": 2, "body": "leak", "severity": "major"}]}),
    );
    assert_eq!(again["data"]["skipped"], 1, "dedupe is on by default");
    let list = c.ok("comment_list", json!({}));
    let drafts = list["data"].as_array().unwrap();
    assert_eq!(drafts.len(), 2);
    assert!(drafts.iter().all(|d| d["ai"] == true));
    assert_eq!(drafts[0]["body"], "--yes looks like a flag but is text");

    let dry = c.ok(
        "submit_dry_run",
        json!({"verdict": "comment", "summary": "Two findings."}),
    );
    assert_eq!(dry["data"]["dry_run"], true);
    assert_eq!(dry["data"]["submitted"], false);
    assert_eq!(dry["data"]["payload"]["comments"], 2);
    let still = c.ok("comment_list", json!({}));
    assert_eq!(still["data"].as_array().unwrap().len(), 2);
    let shown = c.ok("review_current", json!({}));
    assert_eq!(shown["review"]["id"], id);

    // resources
    let listed = c.request("resources/list", json!({}))["result"]["resources"].clone();
    assert!(listed
        .as_array()
        .unwrap()
        .iter()
        .any(|r| r["uri"] == "perusal://review/current"));
    let templates =
        c.request("resources/templates/list", json!({}))["result"]["resourceTemplates"].clone();
    assert_eq!(templates.as_array().unwrap().len(), 3);
    for uri in [
        "perusal://skill".to_string(),
        "perusal://guide/mcp".to_string(),
        "perusal://review/current".to_string(),
        format!("perusal://review/{id}/files"),
        format!("perusal://review/{id}/drafts"),
    ] {
        let r = c.request("resources/read", json!({"uri": uri}));
        let text = r["result"]["contents"][0]["text"].as_str();
        assert!(text.is_some_and(|t| !t.is_empty()), "{uri}: {r}");
    }
    let missing = c.request("resources/read", json!({"uri": "perusal://review/999"}));
    assert_eq!(
        missing["error"]["data"]["error"]["code"], "not_found",
        "{missing}"
    );

    // prompts
    let prompts = c.request("prompts/list", json!({}))["result"]["prompts"].clone();
    assert_eq!(prompts.as_array().unwrap().len(), 2);
    let p = c.request("prompts/get", json!({"name": "review_branch"}));
    let text = p["result"]["messages"][0]["content"]["text"]
        .as_str()
        .unwrap();
    assert!(
        text.contains("submit_dry_run") && text.contains("review_open"),
        "{text}"
    );
    c.close();

    // the drafts are in the database the CLI (and the app) use
    let out = cli(h.path())
        .env("PERUSAL_DB", h.path().join("shared.sqlite"))
        .args(["-r", &format!("#{id}"), "comment", "list", "--json"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let v: Value = serde_json::from_slice(&out).unwrap();
    assert_eq!(v["data"].as_array().unwrap().len(), 2);
}

#[test]
fn errors_keep_the_cli_codes() {
    let (h, repo) = env(3);
    let mut c = Client::start(h.path(), &repo, &["--allow-post"]);
    c.initialize();
    c.ok("review_open", json!({"target": ":feature"}));

    let e = c.err("cat", json!({"path": "nope.txt"}));
    assert_eq!((&e["code"], &e["exit"]), (&json!("not_found"), &json!(3)));
    let e = c.err("files_list", json!({"filter": "bogus > 1"}));
    assert_eq!(
        (&e["code"], &e["exit"]),
        (&json!("invalid_input"), &json!(2))
    );
    assert!(e["message"].as_str().unwrap().contains("bogus"));
    let e = c.err("filter_check", json!({"filter": "additions >"}));
    assert_eq!(e["code"], "invalid_input");
    let e = c.err("comment_delete", json!({"ids": [42]}));
    assert_eq!(e["code"], "not_found");
    // values the schema does not allow, and attempts to reach other options or standard input
    for (tool, args) in [
        ("comment_add", json!({})),
        ("comment_add", json!({"body": "-"})),
        ("comment_add", json!({"body": "x", "line": "1"})),
        ("comment_delete", json!({"ids": [1], "all": true})),
        (
            "submit_dry_run",
            json!({"verdict": "approve", "dry_run": false}),
        ),
        ("submit_dry_run", json!({"verdict": "yolo"})),
        ("viewed_mark", json!({"sync": true})),
        ("files_list", json!({"paths": ["/etc", "x"]})),
    ] {
        let e = c.err(tool, args.clone());
        assert_eq!(e["code"], "invalid_input", "{tool} {args}: {e}");
    }
    let e = c.err(
        "comment_import",
        json!({"findings": [{"path": "a", "start_line": 3, "end_line": 1, "body": "x"}]}),
    );
    assert_eq!(e["item"]["index"], 0, "{e}");

    let presets = c.ok("preset_list", json!({}));
    assert!(presets["data"].is_array());
    c.ok(
        "filter_check",
        json!({"filter": "!viewed", "sort": "path desc"}),
    );
    c.ok("guide", json!({"subject": "mcp"}));

    let unknown = c.request("tools/call", json!({"name": "submit", "arguments": {}}));
    assert!(unknown["error"]["message"]
        .as_str()
        .unwrap()
        .contains("no tool named"));
    c.close();
}

#[test]
fn closing_stdin_before_initialising_is_a_clean_exit_with_nothing_on_stdout() {
    let h = tempfile::tempdir().unwrap();
    for args in [vec!["mcp"], vec!["mcp", "--json"]] {
        cli(h.path())
            .args(&args)
            .write_stdin("")
            .assert()
            .success()
            .stdout("");
    }
}

#[test]
fn mcp_tools_lists_what_the_server_registers_and_the_schemas_are_stable() {
    let h = tempfile::tempdir().unwrap();
    let run = |args: &[&str]| {
        let o = cli(h.path())
            .args(args)
            .assert()
            .success()
            .get_output()
            .stdout
            .clone();
        String::from_utf8(o).unwrap()
    };
    let human = run(&["mcp", "tools"]);
    for want in ["TOOL", "files_list", "submit_dry_run", "draft"] {
        assert!(human.contains(want), "{want}: {human}");
    }
    let v: Value = serde_json::from_str(&run(&["mcp", "tools", "--json"])).unwrap();
    let listed = v["data"].as_array().unwrap();

    let mut c = Client::start(h.path(), h.path(), &[]);
    c.initialize();
    let served = c.request("tools/list", json!({}))["result"]["tools"].clone();
    c.close();
    let served = served.as_array().unwrap();
    assert_eq!(served.len(), listed.len());
    for (s, l) in served.iter().zip(listed) {
        assert_eq!(s["name"], l["name"]);
        assert_eq!(s["inputSchema"], l["input_schema"], "{}", s["name"]);
        assert_eq!(s["annotations"], l["annotations"]);
    }
    let by_name = |n: &str| served.iter().find(|t| t["name"] == n).unwrap();
    assert_eq!(by_name("diff")["annotations"]["readOnlyHint"], true);
    assert_eq!(
        by_name("comment_delete")["annotations"]["destructiveHint"],
        true
    );
    assert_eq!(by_name("comment_add")["annotations"]["readOnlyHint"], false);

    // the install prompt names exactly the registered tools
    let prompt = run(&["mcp", "install"]);
    for t in listed {
        let name = t["name"].as_str().unwrap();
        assert!(prompt.contains(name), "{name} not in the install prompt");
    }

    assert_snapshot("mcp_tools", &Value::Array(served.clone()));
}
