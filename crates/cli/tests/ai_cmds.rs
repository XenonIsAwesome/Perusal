//! `ai`: everything runs the real binary against a temporary repository with `fixtures/fake_agent.sh` as the agent, so no model
//! is ever called. Drafts and chat are read back through `Store`, which is how the desktop app sees them.
mod common;
use common::{cli, git};
use perusal_core::store::Store;
use serde_json::Value;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::time::{Duration, Instant};

struct Env {
    home: tempfile::TempDir,
    repo: PathBuf,
    db: PathBuf,
    agent: PathBuf,
}

const REVIEW: &str = r#"Here is what I found:
[{"file":"a.txt","start_line":10,"end_line":10,"severity":"major","body":"block_on can deadlock"},
 {"file":"b.txt","start_line":1,"end_line":1,"severity":"nit","body":"typo"}]"#;

fn env() -> Env {
    let home = tempfile::tempdir().unwrap();
    let repo = home.path().join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-q", "-b", "main"]);
    let body: String = (1..=30).map(|i| format!("line {i}\n")).collect();
    std::fs::write(repo.join("a.txt"), &body).unwrap();
    std::fs::write(repo.join("b.txt"), "one\n").unwrap();
    git(&repo, &["add", "-A"]);
    git(&repo, &["commit", "-q", "-m", "base"]);
    git(&repo, &["checkout", "-q", "-b", "feature"]);
    std::fs::write(
        repo.join("a.txt"),
        body.replace("line 10\n", "changed 10\n"),
    )
    .unwrap();
    std::fs::write(repo.join("b.txt"), "two\n").unwrap();
    git(&repo, &["commit", "-qam", "change both"]);
    let bin = home.path().join("fake");
    std::fs::create_dir_all(&bin).unwrap();
    let agent = bin.join("fake_agent.sh");
    std::fs::write(&agent, include_str!("fixtures/fake_agent.sh")).unwrap();
    std::fs::set_permissions(&agent, std::fs::Permissions::from_mode(0o755)).unwrap();
    let db = home.path().join("shared.sqlite");
    let e = Env {
        home,
        repo,
        db,
        agent,
    };
    e.settings("codex", &e.agent.display().to_string());
    e.say("answer", "All good.");
    e
}

impl Env {
    fn settings(&self, agent: &str, path: &str) {
        let dir = self.home.path().join(".config/perusal");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("settings.toml"),
            format!("agent = \"{agent}\"\nagent_path = \"{path}\"\nmodel = \"m-1\"\n"),
        )
        .unwrap();
    }
    fn fake(&self, name: &str) -> PathBuf {
        self.agent.with_file_name(name)
    }
    fn say(&self, name: &str, text: &str) {
        std::fs::write(self.fake(name), text).unwrap();
    }
    fn read(&self, name: &str) -> String {
        std::fs::read_to_string(self.fake(name)).unwrap_or_default()
    }
    fn cmd(&self, args: &[&str]) -> assert_cmd::Command {
        let mut c = cli(self.home.path());
        c.env("PERUSAL_DB", &self.db)
            .env("GITHUB_TOKEN", "sekrit")
            .env("PERUSAL_TOKEN", "sekrit")
            .arg("-C")
            .arg(&self.repo)
            .args(args);
        c
    }
    fn json(&self, args: &[&str]) -> (i32, Value) {
        let mut a = vec!["--json"];
        a.extend(args);
        let o = self.cmd(&a).output().unwrap();
        let v = serde_json::from_slice(&o.stdout).unwrap_or_else(|e| {
            panic!(
                "{args:?}: {e}: {} {}",
                String::from_utf8_lossy(&o.stdout),
                String::from_utf8_lossy(&o.stderr)
            )
        });
        (o.status.code().unwrap(), v)
    }
    fn ok(&self, args: &[&str]) -> Value {
        let (code, v) = self.json(args);
        assert_eq!(code, 0, "{args:?}: {v}");
        v["data"].clone()
    }
    fn store(&self) -> (Store, i64) {
        let s = Store::open(&self.db.display().to_string()).unwrap();
        let id = s.recent_rows().unwrap()[0].id;
        (s, id)
    }
    fn bodies(&self) -> Vec<(String, bool)> {
        let (s, id) = self.store();
        s.drafts(id)
            .unwrap()
            .into_iter()
            .map(|d| (d.body, d.ai))
            .collect()
    }
}

#[test]
fn ask_saves_the_chat_and_can_make_a_draft() {
    let e = env();
    e.say("answer", "No, the guard is held across an await.");
    let d = e.ok(&[
        "ai",
        "ask",
        "Is this safe?",
        "--path",
        "a.txt",
        "--lines",
        "9-11",
        "--as-draft",
    ]);
    assert_eq!(d["answer"], "No, the guard is held across an await.");
    let args = e.read("args");
    assert!(
        args.contains("a.txt:9-11")
            && args.contains("changed 10")
            && args.contains("Is this safe?"),
        "{args}"
    );
    assert!(
        args.starts_with("exec\n--sandbox\nread-only\n-m\nm-1\n"),
        "{args}"
    );
    let (s, id) = e.store();
    assert_eq!(s.messages(id).unwrap().len(), 2);
    let drafts = s.drafts(id).unwrap();
    assert_eq!(
        (drafts[0].start_line, drafts[0].end_line, drafts[0].ai),
        (Some(9), Some(11), true)
    );
}

#[test]
fn ask_reads_stdin_history_and_commits_and_chat_new_forgets() {
    let e = env();
    e.ok(&["ai", "ask", "first question"]);
    e.cmd(&["ai", "ask", "-", "--commit", "feature"])
        .write_stdin("what changed here?\n")
        .assert()
        .success();
    let args = e.read("args");
    assert!(
        args.contains("Reviewer: first question")
            && args.contains("change both")
            && args.contains("what changed here?"),
        "{args}"
    );
    assert_eq!(
        e.ok(&["ai", "chat", "show"])["messages"]
            .as_array()
            .unwrap()
            .len(),
        4
    );
    e.ok(&["ai", "chat", "new"]);
    assert_eq!(
        e.ok(&["ai", "chat", "show"])["messages"]
            .as_array()
            .unwrap()
            .len(),
        0
    );
    let (code, v) = e.json(&["ai", "ask", "q", "--commit", "main"]);
    assert_eq!(code, 2, "{v}");
    let (code, _) = e.json(&["ai", "ask", "q", "--path", "a.txt", "--lines", "99"]);
    assert_eq!(code, 2);
}

#[test]
fn the_agent_gets_a_snapshot_of_the_pinned_head_and_no_tokens() {
    let e = env();
    e.ok(&["ai", "ask", "q"]);
    let env = e.read("env");
    assert!(
        !env.contains("sekrit") && env.contains("PERUSAL_AI_SNAPSHOT=1"),
        "{env}"
    );
    let cwd = e.read("cwd");
    assert!(cwd.contains("snapshots"), "{cwd}");
    let files = e.read("files");
    assert!(
        files.contains(".perusal-snapshot")
            && files.contains("a.txt")
            && !files.lines().any(|l| l == ".git"),
        "{files}"
    );
}

#[test]
fn review_imports_findings_as_ai_drafts_only() {
    let e = env();
    e.ok(&["comment", "add", "mine"]);
    e.say("answer", REVIEW);
    let d = e.ok(&["ai", "review"]);
    assert_eq!(d["added"], 2);
    assert_eq!(
        e.bodies(),
        [
            ("mine".into(), false),
            ("[major] block_on can deadlock".into(), true),
            ("[nit] typo".into(), true)
        ]
    );
    let args = e.read("args");
    assert!(
        args.contains("+changed 10") && args.contains("mine"),
        "{args}"
    );
    // dedupe skips, replace swaps, min-severity filters
    assert_eq!(e.ok(&["ai", "review", "--dedupe"])["duplicates"], 2);
    let d = e.ok(&["ai", "review", "--replace", "--min-severity", "major"]);
    assert_eq!(
        (
            d["replaced"].as_i64(),
            d["below_severity"].as_i64(),
            d["added"].as_i64()
        ),
        (Some(2), Some(1), Some(1))
    );
    assert_eq!(e.bodies().len(), 2);
    // a subset reviews and replaces only those files; a dry run writes nothing
    e.say(
        "answer",
        r#"[{"file":"b.txt","start_line":1,"end_line":1,"severity":"minor","body":"b only"}]"#,
    );
    let d = e.ok(&["ai", "review", "--path", "b.txt", "--replace"]);
    assert_eq!(
        (d["files"].as_i64(), d["replaced"].as_i64()),
        (Some(1), Some(0))
    );
    let args = e.read("args");
    assert!(
        args.contains("+two") && !args.contains("+changed 10"),
        "{args}"
    );
    let before = e.bodies();
    e.ok(&["--dry-run", "ai", "review", "--replace"]);
    assert_eq!(e.bodies(), before);
}

#[test]
fn an_unusable_or_failing_agent_exits_8_and_changes_nothing() {
    let e = env();
    e.say("answer", "I could not do that.");
    let (code, v) = e.json(&["ai", "review", "--replace"]);
    assert_eq!(
        (code, v["error"]["code"].as_str()),
        (8, Some("agent_failed")),
        "{v}"
    );
    e.say("mode", "fail");
    let (code, v) = e.json(&["ai", "ask", "q"]);
    assert_eq!(code, 8);
    assert!(
        v["error"]["message"]
            .as_str()
            .unwrap()
            .contains("not signed in"),
        "{v}"
    );
    let (s, id) = e.store();
    assert!(s.messages(id).unwrap().is_empty() && s.drafts(id).unwrap().is_empty());
    e.settings("codex", "/nowhere/codex");
    let (code, v) = e.json(&["ai", "ask", "q"]);
    assert_eq!(
        (code, v["error"]["code"].as_str()),
        (8, Some("agent_missing")),
        "{v}"
    );
}

#[test]
fn generate_checks_the_answer_retries_once_and_applies() {
    let e = env();
    e.say("answer.1", r#"{"filter": "bogus >"}"#);
    e.say(
        "answer.2",
        r#"```json
{"filter": "additions > 0"}
```"#,
    );
    let d = e.ok(&[
        "ai",
        "generate",
        "filter",
        "files with additions",
        "--apply",
    ]);
    assert_eq!(
        (d["expr"].as_str(), d["applied"].as_bool()),
        (Some("additions > 0"), Some(true))
    );
    assert_eq!(e.read("calls").trim(), "2");
    assert!(e.read("args").contains("previous answer was not usable"));
    let (s, id) = e.store();
    assert_eq!(s.ui(id).unwrap().unwrap().0, "additions > 0");
    e.say("calls", "0");
    std::fs::remove_file(e.fake("answer.1")).unwrap();
    std::fs::remove_file(e.fake("answer.2")).unwrap();
    e.say("answer", r#"{"sort": "nonsense +"}"#);
    let (code, v) = e.json(&["ai", "generate", "sort", "biggest first"]);
    assert_eq!((code, e.read("calls").trim()), (8, "2"), "{v}");
    e.say(
        "answer",
        r#"{"label": "Go with tests", "pattern": "^(?P<stem>.+?)(_test)?\\.go$"}"#,
    );
    let d = e.ok(&["ai", "generate", "rule", "go tests", "--apply"]);
    assert_eq!(d["id"], "go-with-tests");
    let rules = e.ok(&["rules", "list"]);
    assert!(rules
        .as_array()
        .unwrap()
        .iter()
        .any(|r| r["id"] == "go-with-tests"));
}

#[test]
fn a_timeout_exits_8_and_leaves_no_process() {
    let e = env();
    e.say("mode", "sleep");
    let t = Instant::now();
    let (code, v) = e.json(&["ai", "ask", "q", "--timeout", "1s"]);
    assert_eq!(
        (code, v["error"]["code"].as_str()),
        (8, Some("agent_failed")),
        "{v}"
    );
    assert!(t.elapsed() < Duration::from_secs(20));
    assert_gone(e.read("child").trim());
}

fn assert_gone(pid: &str) {
    assert!(!pid.is_empty());
    let end = Instant::now() + Duration::from_secs(5);
    loop {
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default();
        if stat.is_empty() || stat.contains(") Z ") {
            return;
        }
        assert!(
            Instant::now() < end,
            "process {pid} is still running: {stat}"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn ctrl_c_stops_the_agent_and_what_it_started() {
    let e = env();
    e.say("mode", "sleep");
    let bin = assert_cmd::cargo::cargo_bin("perusal-cli");
    let mut c = std::process::Command::new(bin);
    c.env_remove("XDG_CONFIG_HOME")
        .env("HOME", e.home.path())
        .env("PERUSAL_DB", &e.db)
        .current_dir(&e.repo);
    let mut child = c
        .args(["ai", "ask", "q"])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let end = Instant::now() + Duration::from_secs(20);
    while !e.fake("child").exists() {
        assert!(Instant::now() < end, "the agent never started");
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(std::process::Command::new("kill")
        .args(["-INT", &child.id().to_string()])
        .status()
        .unwrap()
        .success());
    let status = loop {
        if let Some(s) = child.try_wait().unwrap() {
            break s;
        }
        assert!(Instant::now() < end, "perusal-cli did not stop");
        std::thread::sleep(Duration::from_millis(50));
    };
    assert_eq!(status.code(), Some(8));
    assert_gone(e.read("child").trim());
}

#[test]
fn ai_refuses_to_run_from_inside_an_agent_run() {
    let e = env();
    e.say("mode", "nested");
    e.say(
        "bin",
        &assert_cmd::cargo::cargo_bin("perusal-cli")
            .display()
            .to_string(),
    );
    e.ok(&["ai", "ask", "q"]);
    assert_eq!(e.read("nested.code").trim(), "8");
    assert!(
        e.read("nested.out").contains("inside an AI snapshot"),
        "{}",
        e.read("nested.out")
    );
    // the marker alone (no environment variable) is enough
    let d = e.home.path().join("copy/src");
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(e.home.path().join("copy/.perusal-snapshot"), "1").unwrap();
    let o = cli(e.home.path())
        .current_dir(&d)
        .args(["ai", "agents"])
        .output()
        .unwrap();
    assert_eq!(o.status.code(), Some(8));
}

#[test]
fn streaming_emits_events_and_prompt_only_runs_nothing() {
    let e = env();
    e.settings("claude", &e.agent.display().to_string());
    e.say(
        "answer",
        r#"{"type":"assistant","message":{"content":[{"type":"tool_use","name":"Read","input":{"file_path":"/x/a.txt"}},{"type":"text","text":"partial"}]}}
{"type":"result","result":"done"}
"#,
    );
    let o = e.cmd(&["--jsonl", "ai", "ask", "q"]).output().unwrap();
    let lines: Vec<Value> = String::from_utf8_lossy(&o.stdout)
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(
        (lines[0]["type"].as_str(), lines[0]["text"].as_str()),
        (Some("activity"), Some("Reading a.txt"))
    );
    assert_eq!(lines[1]["type"], "text");
    assert_eq!(lines.last().unwrap()["answer"], "done");
    std::fs::remove_file(e.fake("calls")).unwrap();
    let d = e.ok(&["ai", "ask", "why?", "--prompt-only"]);
    assert!(d["prompt"].as_str().unwrap().contains("why?"));
    let d = e.ok(&["ai", "review", "--prompt-only"]);
    assert!(d["prompt"].as_str().unwrap().contains("+changed 10"));
    assert!(e.read("calls").is_empty());
}

#[test]
fn agents_and_models_report_the_configured_one() {
    let e = env();
    let rows = e.ok(&["ai", "agents"]);
    let codex = rows
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["agent"] == "codex")
        .unwrap();
    assert_eq!(
        (
            codex["installed"].as_bool(),
            codex["version"].as_str(),
            codex["model"].as_str()
        ),
        (Some(true), Some("fake-agent 1.2.3"), Some("m-1"))
    );
    let m = e.ok(&["ai", "models"]);
    assert_eq!(
        (m["agent"].as_str(), m["model"].as_str()),
        (Some("codex"), Some("m-1"))
    );
    assert_eq!(e.ok(&["ai", "models", "claude"])["model"], "");
    assert_eq!(e.json(&["ai", "models", "nope"]).0, 2);
}

#[test]
fn prompts_can_be_listed_overridden_and_reset() {
    let e = env();
    assert_eq!(
        e.ok(&["ai", "prompts", "list"]).as_array().unwrap().len(),
        5
    );
    let d = e.ok(&["ai", "prompts", "set", "chat", "Q: {{question}} {{patch}}"]);
    assert_eq!(d["unknown_placeholders"][0], "patch");
    let d = e.ok(&["ai", "prompts", "show", "chat"]);
    assert_eq!(
        (d["overridden"].as_bool(), d["text"].as_str()),
        (Some(true), Some("Q: {{question}} {{patch}}"))
    );
    e.ok(&["ai", "ask", "hello"]);
    assert!(e.read("args").contains("Q: hello"));
    e.ok(&["ai", "prompts", "reset", "chat"]);
    assert_eq!(
        e.ok(&["ai", "prompts", "show", "chat"])["overridden"],
        false
    );
}

#[test]
fn a_commit_selection_that_moved_since_is_not_anchored_on_lines() {
    let e = env();
    let old = std::fs::read_to_string(e.repo.join("a.txt")).unwrap();
    std::fs::write(e.repo.join("a.txt"), format!("new\n{old}")).unwrap();
    git(&e.repo, &["commit", "-qam", "shift"]);
    e.ok(&[
        "ai",
        "ask",
        "why?",
        "--commit",
        "feature~1",
        "--path",
        "a.txt",
        "--lines",
        "10",
        "--as-draft",
    ]);
    let (s, id) = e.store();
    let d = &s.drafts(id).unwrap()[0];
    assert_eq!(
        (d.file.as_deref(), d.start_line, d.end_line),
        (Some("a.txt"), None, None)
    );
}

/// Some sandboxes' `tar` unpacks a link that leads outside the folder as a plain file, so a `tar` in front of the real one
/// makes the marker a symlink to `victim` itself, whatever was unpacked.
#[test]
fn a_marker_symlink_in_the_branch_is_not_written_through() {
    let e = env();
    let victim = e.home.path().join("victim");
    std::fs::write(&victim, "keep me").unwrap();
    std::os::unix::fs::symlink(&victim, e.repo.join(".perusal-snapshot")).unwrap();
    git(&e.repo, &["add", "-A"]);
    git(&e.repo, &["commit", "-qm", "symlink"]);
    // only the commit keeps it: left in the checkout it marks the repo as a snapshot, and `ai` refuses to run there
    std::fs::remove_file(e.repo.join(".perusal-snapshot")).unwrap();
    let bin = e.home.path().join("tar-bin");
    let planted = bin.join("planted");
    std::fs::create_dir(&bin).unwrap();
    // called as `tar -x -C <folder>`; `${PATH#*:}` drops this script's own folder
    let script = format!(
        "#!/bin/sh\nPATH=\"${{PATH#*:}}\" tar \"$@\" || exit\nln -sfn '{}' \"$3/.perusal-snapshot\" && : > '{}'\n",
        victim.display(),
        planted.display()
    );
    std::fs::write(bin.join("tar"), script).unwrap();
    std::fs::set_permissions(bin.join("tar"), std::fs::Permissions::from_mode(0o755)).unwrap();
    let path = std::env::var_os("PATH").unwrap();
    let path = std::env::join_paths(std::iter::once(bin).chain(std::env::split_paths(&path)));
    e.cmd(&["ai", "ask", "hello"])
        .env("PATH", path.unwrap())
        .assert()
        .success();
    assert!(planted.exists(), "the stand-in tar did not run");
    assert_eq!(std::fs::read_to_string(&victim).unwrap(), "keep me");
    let marker = PathBuf::from(e.read("cwd").trim()).join(".perusal-snapshot");
    assert!(marker.symlink_metadata().unwrap().is_file());
}

/// PER-62: the repository tracks a folder with the marker's name.
#[test]
fn a_tracked_folder_named_like_the_marker_does_not_stop_ai_runs() {
    let e = env();
    std::fs::create_dir(e.repo.join(".perusal-snapshot")).unwrap();
    std::fs::write(e.repo.join(".perusal-snapshot/notes"), "tracked").unwrap();
    git(&e.repo, &["add", "-A"]);
    git(&e.repo, &["commit", "-qm", "folder"]);
    assert_eq!(e.ok(&["ai", "ask", "q"])["answer"], "All good.");
    assert!(e.ok(&["ai", "review", "--prompt-only"])["prompt"].is_string());
    // the copy the agent got is marked, so it still cannot call back
    assert!(e.read("files").contains(".perusal-snapshot"));
}

/// PER-71: the branch tracks a file with the marker's name, which is then in the checkout and above every folder of it.
#[test]
fn a_tracked_file_named_like_the_marker_does_not_stop_ai_runs() {
    let e = env();
    std::fs::write(e.repo.join(".perusal-snapshot"), "1").unwrap();
    std::fs::create_dir(e.repo.join("sub")).unwrap();
    std::fs::write(e.repo.join("sub/b.txt"), "b").unwrap();
    git(&e.repo, &["add", "-A"]);
    git(&e.repo, &["commit", "-qm", "marker file"]);
    for dir in [e.repo.clone(), e.repo.join("sub")] {
        let o = cli(e.home.path())
            .current_dir(&dir)
            .args(["ai", "agents"])
            .output()
            .unwrap();
        assert_eq!(o.status.code(), Some(0), "{dir:?}: {o:?}");
    }
    assert_eq!(e.ok(&["ai", "ask", "q"])["answer"], "All good.");
    // the copy the agent got has our marker in place of the tracked file, so it still cannot call back
    let copy = PathBuf::from(e.read("cwd").trim());
    let o = cli(e.home.path())
        .current_dir(&copy)
        .args(["ai", "agents"])
        .output()
        .unwrap();
    assert_eq!(o.status.code(), Some(8));
}

#[test]
fn a_review_starts_its_own_chat() {
    let e = env();
    e.ok(&["ai", "ask", "first question"]);
    e.say("answer", "[]");
    e.ok(&["ai", "review"]);
    let messages = e.ok(&["ai", "chat", "show"])["messages"].clone();
    assert_eq!(messages.as_array().unwrap().len(), 1, "{messages}");
    assert_eq!(
        messages[0]["text"],
        "AI review finished with nothing to flag."
    );
}
