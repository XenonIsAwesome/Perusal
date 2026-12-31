//! A JSON-RPC client for `perusal-cli mcp` over its stdio, which also plays the user when the server asks (elicitation).
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

/// The result of one `elicitation/create`, e.g. `{"action": "decline"}`.
pub type Answer = Box<dyn FnOnce() -> Value + Send>;

pub struct Client {
    child: Child,
    stdin: Option<ChildStdin>,
    stdout: BufReader<ChildStdout>,
    id: u64,
    /// How to answer each `elicitation/create` of the server, in order; a question beyond these fails the test.
    pub answers: VecDeque<Answer>,
    /// The params of every question the server asked.
    pub asked: Vec<Value>,
}

impl Client {
    pub fn start(home: &Path, cwd: &Path, args: &[&str]) -> Client {
        Client::start_env(home, cwd, args, &[])
    }

    pub fn start_env(home: &Path, cwd: &Path, args: &[&str], env: &[(&str, String)]) -> Client {
        let mut c = Command::new(assert_cmd::cargo::cargo_bin("perusal-cli"));
        for (k, _) in std::env::vars() {
            if k.starts_with("PERUSAL_") || k.starts_with("XDG_") {
                c.env_remove(k);
            }
        }
        let mut child = c
            .env("HOME", home)
            .env("PERUSAL_DB", home.join("shared.sqlite"))
            .envs(env.iter().map(|(k, v)| (k, v)))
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
            answers: VecDeque::new(),
            asked: vec![],
        }
    }

    fn send(&mut self, v: Value) {
        let s = self.stdin.as_mut().unwrap();
        writeln!(s, "{v}").unwrap();
        s.flush().unwrap();
    }

    /// Starts a tool call without waiting for its answer.
    #[allow(dead_code)]
    pub fn begin(&mut self, tool: &str, args: Value) {
        self.id += 1;
        self.send(json!({"jsonrpc": "2.0", "id": self.id, "method": "tools/call", "params": {"name": tool, "arguments": args}}));
    }

    /// Sends the server a signal and returns the status it exits with.
    #[allow(dead_code)]
    pub fn signal(&mut self, name: &str) -> std::process::ExitStatus {
        let sent = Command::new("kill")
            .args([format!("-{name}"), self.child.id().to_string()])
            .status()
            .unwrap();
        assert!(sent.success());
        let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
        loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                return status;
            }
            assert!(
                std::time::Instant::now() < end,
                "SIG{name} did not stop the server"
            );
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }

    /// Sends a request and returns the whole response message.
    pub fn request(&mut self, method: &str, params: Value) -> Value {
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
            if v["method"] == "elicitation/create" {
                self.asked.push(v["params"].clone());
                let answer = self
                    .answers
                    .pop_front()
                    .unwrap_or_else(|| panic!("unexpected question: {v}"));
                let result = answer();
                self.send(json!({"jsonrpc": "2.0", "id": v["id"], "result": result}));
                continue;
            }
            if v["id"] == id && v["method"].is_null() {
                return v;
            }
        }
    }

    pub fn initialize(&mut self) -> Value {
        self.initialize_as("2025-06-18", json!({}))
    }

    pub fn initialize_as(&mut self, version: &str, capabilities: Value) -> Value {
        let r = self.request(
            "initialize",
            json!({"protocolVersion": version, "capabilities": capabilities, "clientInfo": {"name": "test", "version": "0"}}),
        );
        self.send(json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
        r["result"].clone()
    }

    pub fn call(&mut self, name: &str, arguments: Value) -> Value {
        let r = self.request("tools/call", json!({"name": name, "arguments": arguments}));
        assert!(r["error"].is_null(), "{name}: {r}");
        r["result"].clone()
    }

    /// The envelope of a call that must succeed.
    pub fn ok(&mut self, name: &str, arguments: Value) -> Value {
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
    pub fn err(&mut self, name: &str, arguments: Value) -> Value {
        let r = self.call(name, arguments);
        assert_eq!(r["isError"], true, "{name}: {r}");
        r["structuredContent"]["error"].clone()
    }

    /// Closing stdin ends the server with status 0 and no further output.
    pub fn close(mut self) {
        drop(self.stdin.take());
        let mut rest = String::new();
        std::io::Read::read_to_string(&mut self.stdout, &mut rest).unwrap();
        assert_eq!(rest, "");
        assert!(self.child.wait().unwrap().success());
    }
}
