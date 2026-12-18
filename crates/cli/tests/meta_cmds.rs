//! `skill`, `guide`, `commands`, `version`, `mcp install` and `dev gen|bench`, through the real binary or the in-process entry.
//! The `commands --json` snapshot lives in `snapshots/commands.json`; refresh it with
//! `UPDATE_GOLDEN=1 cargo test -p perusal-cli --test meta_cmds commands_json_matches_the_snapshot` and review the diff:
//! every command or option another ticket adds shows up there.
mod common;
use common::{assert_snapshot, cli};
use perusal_cli::app::{run, Io};
use perusal_cli::ctx::Tty;
use perusal_cli::output::SharedBuf;
use serde_json::Value;

fn invoke(args: &[&str]) -> (i32, String, String) {
    let (out, err) = (SharedBuf::default(), SharedBuf::default());
    let io = Io {
        out: Box::new(out.clone()),
        err: Box::new(err.clone()),
        tty: Tty::default(),
    };
    let code = run(
        std::iter::once("perusal-cli")
            .chain(args.iter().copied())
            .map(Into::into)
            .collect(),
        io,
    );
    (code, out.text(), err.text())
}

fn json(args: &[&str]) -> Value {
    let (code, out, err) = invoke(args);
    assert_eq!(code, 0, "{args:?}: {err}");
    serde_json::from_str(&out).unwrap_or_else(|e| panic!("{args:?}: {e}: {out}"))
}

#[test]
fn commands_json_matches_the_snapshot() {
    let mut v = json(&["commands", "--json"]);
    // the version changes with every release; the snapshot is about the command surface
    v["data"]["version"] = "<version>".into();
    assert_snapshot("commands", &v);
}

#[test]
fn commands_json_has_the_documented_shape() {
    let v = json(&["commands", "--json"]);
    let d = &v["data"];
    assert_eq!(
        (&d["schema"], &d["name"]),
        (&Value::from(1), &Value::from("perusal-cli"))
    );
    assert_eq!(d["version"], env!("CARGO_PKG_VERSION"));
    let longs: Vec<_> = d["global_options"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|o| o["long"].as_str())
        .collect();
    for l in ["--review", "--json", "--yes", "--dry-run", "--db"] {
        assert!(longs.contains(&l), "{l}");
    }
    let review = d["global_options"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["long"] == "--review")
        .unwrap();
    assert_eq!(
        (&review["short"], &review["value"], &review["env"]),
        (&"-r".into(), &"TARGET".into(), &"PERUSAL_REVIEW".into())
    );
    assert_eq!(d["exit_codes"]["7"], "needs_confirmation");
    let guide = d["commands"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["path"] == serde_json::json!(["guide", "search"]))
        .unwrap();
    for k in [
        "path",
        "summary",
        "args",
        "options",
        "posts_to_host",
        "needs_yes_without_tty",
        "guide",
        "exit_codes",
    ] {
        assert!(guide.get(k).is_some(), "{k}");
    }
    assert_eq!(
        guide["args"][0],
        serde_json::json!({"name": "TEXT", "required": true, "accepts_stdin": true})
    );
    // hidden legacy aliases are not part of the surface
    for c in d["commands"].as_array().unwrap() {
        assert!(
            !matches!(
                c["path"][0].as_str(),
                Some("gen" | "view" | "draft" | "bench" | "export")
            ),
            "{c}"
        );
    }
}

#[test]
fn commands_human_lists_commands_in_a_table() {
    let (code, out, _) = invoke(&["commands"]);
    assert_eq!(code, 0);
    assert!(out.starts_with("COMMAND"), "{out}");
    assert!(out.contains("guide search"));
}

#[test]
fn skill_prints_the_page_and_json_lists_the_subjects() {
    let (code, out, _) = invoke(&["skill"]);
    assert_eq!(code, 0);
    assert_eq!(out, perusal_cli::docs::SKILL);
    let v = json(&["skill", "--json"]);
    assert_eq!(v["data"]["subjects"].as_array().unwrap().len(), 15);
    assert_eq!(v["data"]["subjects"][0], "basics");
}

#[test]
fn skill_install_writes_creates_updates_and_is_idempotent() {
    let home = tempfile::tempdir().unwrap();
    let dir = home.path().join("agent/skills/perusal");
    let d = dir.to_str().unwrap();
    let dry = json(&["skill", "--install", "--dir", d, "--dry-run", "--json"]);
    assert_eq!(
        (&dry["data"]["action"], &dry["data"]["dry_run"]),
        (&"created".into(), &true.into())
    );
    assert!(!dir.exists(), "a dry run writes nothing");
    let made = json(&["skill", "--install", "--dir", d, "--json"]);
    assert_eq!(made["data"]["action"], "created");
    assert_eq!(
        std::fs::read_to_string(dir.join("SKILL.md")).unwrap(),
        perusal_cli::docs::SKILL
    );
    assert_eq!(
        json(&["skill", "--install", "--dir", d, "--json"])["data"]["action"],
        "unchanged"
    );
    std::fs::write(dir.join("SKILL.md"), "old").unwrap();
    assert_eq!(
        json(&["skill", "--install", "--dir", d, "--json"])["data"]["action"],
        "updated"
    );
    assert_eq!(
        std::fs::read_to_string(dir.join("SKILL.md")).unwrap(),
        perusal_cli::docs::SKILL
    );
    let (code, out, _) = invoke(&["skill", "--install", "--dir", d]);
    assert_eq!(code, 0);
    assert!(
        out.contains("already up to date") && out.contains("SKILL.md"),
        "{out}"
    );
}

#[test]
fn skill_install_defaults_to_the_claude_code_folder_under_home() {
    let home = tempfile::tempdir().unwrap();
    let out = cli(home.path())
        .args(["skill", "--install"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let text = String::from_utf8(out).unwrap();
    assert!(text.contains(".claude/skills/perusal/SKILL.md"), "{text}");
    assert!(home
        .path()
        .join(".claude/skills/perusal/SKILL.md")
        .is_file());
    // `~` in --dir means the home folder
    cli(home.path())
        .args(["skill", "--install", "--dir", "~/other"])
        .assert()
        .success();
    assert!(home.path().join("other/SKILL.md").is_file());
}

#[test]
fn skill_dir_needs_install() {
    assert_eq!(invoke(&["skill", "--dir", "/tmp/x"]).0, 2);
}

#[test]
fn guide_lists_prints_searches_and_rejects_unknown_subjects() {
    let v = json(&["guide", "--json"]);
    let rows = v["data"].as_array().unwrap();
    assert_eq!(rows.len(), 15);
    assert_eq!(rows[0]["subject"], "basics");
    let (code, out, _) = invoke(&["guide", "basics"]);
    assert_eq!(
        (code, out.as_str()),
        (0, perusal_cli::docs::guide("basics").unwrap().text)
    );
    let one = json(&["guide", "basics", "--json"]);
    assert_eq!(one["data"]["subject"], "basics");
    assert!(one["data"]["commands"]
        .as_array()
        .unwrap()
        .iter()
        .any(|c| c.as_str().unwrap().starts_with("perusal-cli files")));
    let all = json(&["guide", "--all", "--json"]);
    assert_eq!(all["data"].as_array().unwrap().len(), 15);
    let (code, out, _) = invoke(&["guide", "--all"]);
    assert_eq!(code, 0);
    assert!(out.contains("# guide: basics") && out.contains("# guide: admin"));
    let hits = json(&["guide", "search", "NEEDS_TERMINAL", "--json"]);
    assert!(hits["data"]
        .as_array()
        .unwrap()
        .iter()
        .any(|h| h["subject"] == "basics" && h["line"].as_u64().unwrap() > 0));
    assert!(json(&["guide", "search", "zzzznotthere", "--json"])["data"]
        .as_array()
        .unwrap()
        .is_empty());
    let (code, out, _) = invoke(&["guide", "nonesuch", "--json"]);
    assert_eq!(code, 2);
    let e: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(e["error"]["code"], "invalid_input");
    assert!(e["error"]["hint"].as_str().unwrap().contains("basics"));
    assert_eq!(invoke(&["guide", "--all", "basics"]).0, 2);
}

#[test]
fn version_reports_build_info_and_schema() {
    let v = json(&["version", "--json"]);
    assert_eq!(v["data"]["version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(v["data"]["schema"], 1);
    assert!(!v["data"]["git_sha"].as_str().unwrap().is_empty());
    let (_, out, _) = invoke(&["version"]);
    assert!(
        out.starts_with(&format!("perusal-cli {}", env!("CARGO_PKG_VERSION"))),
        "{out}"
    );
}

#[test]
fn mcp_install_prints_a_prompt_and_changes_nothing() {
    let home = tempfile::tempdir().unwrap();
    let before: Vec<_> = std::fs::read_dir(home.path()).unwrap().collect();
    let out = cli(home.path())
        .args(["mcp", "install"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let text = String::from_utf8(out).unwrap();
    assert!(
        text.contains("perusal-cli version")
            && text.contains("perusal://skill")
            && text.contains("`mcp`"),
        "{text}"
    );
    assert!(!text.contains("--allow-post`, `") && text.contains("only if the user asked"));
    assert_eq!(
        std::fs::read_dir(home.path()).unwrap().count(),
        before.len(),
        "mcp install must not create files"
    );
    let v = json(&[
        "mcp",
        "install",
        "--client",
        "claude-code",
        "--allow-post",
        "--json",
    ]);
    assert_eq!(
        v["data"]["config"]["mcpServers"]["perusal"]["args"],
        serde_json::json!(["mcp", "--allow-post"])
    );
    assert!(v["data"]["prompt"]
        .as_str()
        .unwrap()
        .contains("claude mcp add perusal -- perusal-cli mcp --allow-post"));
    assert_eq!(invoke(&["mcp", "install", "--client", "nope"]).0, 2);
}

#[test]
fn the_mcp_server_itself_says_not_implemented() {
    let (code, out, _) = invoke(&["mcp", "--json"]);
    assert_eq!(code, 1);
    assert!(out.contains("not_implemented"));
}

#[test]
fn dev_gen_and_bench_are_the_new_homes_and_the_old_names_still_work() {
    let d = tempfile::tempdir().unwrap();
    let repo = d.path().join("r");
    let v = json(&[
        "dev",
        "gen",
        repo.to_str().unwrap(),
        "--files",
        "4",
        "--lines",
        "16",
        "--json",
    ]);
    assert_eq!(v["data"]["files"], 4);
    assert!(repo.join(".git").exists());
    let (code, _, err) = invoke(&[
        "gen",
        d.path().join("r2").to_str().unwrap(),
        "--files",
        "2",
        "--lines",
        "4",
    ]);
    assert_eq!(code, 0, "{err}");
    assert!(
        err.contains("dev gen"),
        "the old name points at the new one: {err}"
    );
    let (code, out, _) = invoke(&["dev", "bench", "--files", "20", "--lines", "200", "--jsonl"]);
    assert!(out.contains("\"event\":\"budget\""), "{out}");
    let _ = code; // the budget verdict depends on the machine and the build profile
}
