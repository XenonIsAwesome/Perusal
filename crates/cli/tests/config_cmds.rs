//! `config`, `keys`, `theme`, `controls` and `notify` through the real binary: the files they write are the ones the app loads.
mod common;
use common::cli;
use perusal_app::settings::{DiffMode, Settings};
use serde_json::{json, Value};
use std::path::PathBuf;
use tempfile::TempDir;

struct Env {
    home: TempDir,
}

impl Env {
    fn new() -> Env {
        Env {
            home: TempDir::new().unwrap(),
        }
    }
    fn file(&self, name: &str) -> PathBuf {
        self.home.path().join(".config/perusal").join(name)
    }
    /// The settings as the desktop app's loader reads them (`perusal_session::load_settings` is this over the same file).
    fn app_settings(&self) -> Settings {
        Settings::from_toml(
            &std::fs::read_to_string(self.file("settings.toml")).unwrap_or_default(),
        )
    }
    fn run(&self, args: &[&str]) -> (i32, String, String) {
        let o = cli(self.home.path()).args(args).output().unwrap();
        (
            o.status.code().unwrap(),
            String::from_utf8(o.stdout).unwrap(),
            String::from_utf8(o.stderr).unwrap(),
        )
    }
    fn ok(&self, args: &[&str]) -> Value {
        let mut a = args.to_vec();
        a.push("--json");
        let (code, out, err) = self.run(&a);
        assert_eq!(code, 0, "{args:?}: {out}{err}");
        serde_json::from_str(&out).unwrap()
    }
    fn data(&self, args: &[&str]) -> Value {
        self.ok(args)["data"].clone()
    }
    fn refused(&self, args: &[&str], exit: i32, needle: &str) {
        let (code, out, err) = self.run(args);
        assert_eq!(code, exit, "{args:?}: {out}{err}");
        assert!(err.contains(needle), "{args:?}: {err}");
    }
}

#[test]
fn set_get_unset_round_trip() {
    let e = Env::new();
    assert_eq!(e.data(&["config", "get", "diff_mode"])["value"], "unified");
    let d = e.data(&["config", "set", "diff_mode", "split"]);
    assert_eq!(
        (&d["previous"], &d["value"], &d["changed"]),
        (&json!("unified"), &json!("split"), &json!(true))
    );
    assert_eq!(e.app_settings().diff_mode, DiffMode::Split);
    assert_eq!(e.run(&["config", "get", "diff_mode"]).1, "split\n");
    e.ok(&["config", "set", "line_height", "1.2"]);
    assert_eq!(
        e.data(&["config", "get", "line_height"])["value"],
        json!(1.2)
    );
    e.ok(&["config", "set", "model", "-x"]);
    assert_eq!(e.app_settings().model, "-x");
    e.ok(&["config", "unset", "diff_mode"]);
    assert_eq!(e.app_settings().diff_mode, DiffMode::Unified);
    let changed = e.data(&["config", "list", "--changed"]);
    let keys: Vec<&str> = changed
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["key"].as_str().unwrap())
        .collect();
    assert_eq!(keys, ["model", "line_height"]);
}

#[test]
fn list_shows_every_key_with_section_default_and_gui_only() {
    let e = Env::new();
    let all = e.data(&["config", "list"]);
    let all = all.as_array().unwrap();
    assert_eq!(all.len(), perusal_session::config::KEYS.len());
    let width = all.iter().find(|r| r["key"] == "left_width").unwrap();
    assert_eq!(
        (&width["section"], &width["gui_only"], &width["default"]),
        (&json!("interface"), &json!(true), &json!(380.0))
    );
    let ai = e.data(&["config", "list", "--section", "ai"]);
    assert!(ai.as_array().unwrap().iter().all(|r| r["section"] == "ai"));
    let (code, out, _) = e.run(&["config", "list"]);
    assert_eq!(code, 0);
    assert!(
        out.contains("GUI-ONLY") && out.contains("5 entries"),
        "{out}"
    );
}

#[test]
fn validation_errors_exit_2_and_save_nothing() {
    let e = Env::new();
    for (args, needle) in [
        (
            &["config", "set", "diff_mode", "sideways"][..],
            "unified, split",
        ),
        (&["config", "set", "left_width", "5"], "200 to 700"),
        (&["config", "set", "files_tree", "maybe"], "true or false"),
        (&["config", "set", "theme", "nope"], "no theme"),
        (&["config", "set", "nope", "1"], "unknown setting"),
        (&["config", "get", "nope"], "unknown setting"),
        (&["config", "unset", "nope"], "unknown setting"),
        (&["controls", "hide", "settings"], "cannot be hidden"),
        (&["controls", "hide", "sort", "bogus"], "unknown control"),
        (&["notify", "set", "bogus", "on"], "unknown event"),
        (&["keys", "set", "bogus", "z"], "unknown action"),
    ] {
        e.refused(args, 2, needle);
    }
    assert!(!e.file("settings.toml").exists());
}

#[test]
fn a_file_that_does_not_load_is_never_overwritten() {
    let e = Env::new();
    std::fs::create_dir_all(e.file("")).unwrap();
    let broken = "diff_mode = \"sideways\"\nmodel = \"keep\"\n";
    std::fs::write(e.file("settings.toml"), broken).unwrap();
    for args in [
        &["config", "set", "agent", "codex"][..],
        &["config", "reset", "--yes"],
        &["controls", "hide", "sort"],
        &["notify", "set", "all", "off"],
        &["theme", "use", "light"],
        &["host", "add", "git.corp", "--kind", "gitlab"],
        &["host", "remove", "git.corp", "--yes"],
        &["rules", "add", "mine", "--pattern", "(?P<stem>x)"],
        &["rules", "remove", "mine", "--yes"],
        &["rules", "disable", "c-header"],
    ] {
        e.refused(args, 2, "does not load");
    }
    assert_eq!(
        std::fs::read_to_string(e.file("settings.toml")).unwrap(),
        broken
    );
    let v = e.ok(&["config", "get", "model"]);
    assert_eq!(v["warnings"][0]["code"], "settings_unreadable");
    for args in [&["host", "list"][..], &["rules", "list"]] {
        assert_eq!(
            e.ok(args)["warnings"][0]["code"],
            "settings_unreadable",
            "{args:?}"
        );
    }
}

#[test]
fn reset_needs_confirmation_and_keeps_hosts() {
    let e = Env::new();
    e.ok(&["host", "add", "git.corp", "--kind", "gitlab"]);
    e.ok(&["config", "set", "diff_mode", "split"]);
    e.refused(&["config", "reset"], 7, "--yes");
    assert_eq!(e.app_settings().diff_mode, DiffMode::Split);
    assert_eq!(
        e.data(&["config", "reset", "--dry-run"])["reset"],
        json!(["diff_mode"])
    );
    assert_eq!(e.app_settings().diff_mode, DiffMode::Split);
    e.ok(&["config", "reset", "--yes"]);
    let s = e.app_settings();
    assert_eq!(s.diff_mode, DiffMode::Unified);
    assert!(s.hosts.iter().any(|h| h.host == "git.corp"));
}

#[test]
fn dry_run_changes_nothing() {
    let e = Env::new();
    e.ok(&["config", "set", "agent", "codex", "--dry-run"]);
    e.ok(&["controls", "hide", "sort", "--dry-run"]);
    e.ok(&["notify", "set", "all", "off", "--dry-run"]);
    e.ok(&["keys", "set", "comment", "z", "--dry-run"]);
    e.ok(&["theme", "use", "light", "--dry-run"]);
    assert!(!e.file("settings.toml").exists() && !e.file("keymap.toml").exists());
}

#[test]
fn keys_set_reset_and_refusals() {
    let e = Env::new();
    e.ok(&["keys", "set", "comment", "z", "--dry-run"]);
    e.refused(&["keys", "set", "comment", "m"], 2, "toggle_markdown");
    e.refused(&["keys", "set", "comment", "ctrl+f"], 2, "app itself");
    e.refused(&["keys", "set", "comment", "Shift+x"], 2, "never happens");
    e.ok(&["keys", "set", "comment", "ctrl+shift+K"]);
    let text = std::fs::read_to_string(e.file("keymap.toml")).unwrap();
    let map = perusal_app::keymap::load(&text, false).unwrap();
    assert_eq!(map["comment"], "Ctrl+Shift+k");
    let rows = e.data(&["keys", "list"]);
    let row = rows
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["action"] == "comment")
        .unwrap();
    assert_eq!(
        (&row["custom"], &row["default"]),
        (&json!(true), &json!("c"))
    );
    e.ok(&["keys", "reset", "comment"]);
    assert!(!e.file("keymap.toml").exists());

    std::fs::write(e.file("keymap.toml"), "[keys]\nbogus = \"z\"\n").unwrap();
    e.refused(&["keys", "set", "comment", "z"], 2, "does not load");
    e.ok(&["keys", "reset"]);
    assert!(!e.file("keymap.toml").exists());
}

#[test]
fn themes_check_use_list_and_docs() {
    let e = Env::new();
    let docs = e.data(&["theme", "docs"]);
    assert!(
        docs["text"].as_str().unwrap().contains("Schema") && e.file("themes/AGENTS.md").exists()
    );
    let dir = PathBuf::from(e.data(&["theme", "path"])["path"].as_str().unwrap());
    let good = dir.join("warm.toml");
    std::fs::write(&good, perusal_app::theme::DARK).unwrap();
    let bad = dir.join("broken.toml");
    std::fs::write(
        &bad,
        perusal_app::theme::DARK.replace("added = ", "adde = "),
    )
    .unwrap();

    assert_eq!(
        e.data(&["theme", "check", good.to_str().unwrap()])["valid"],
        true
    );
    let (code, out, _) = e.run(&["theme", "check", bad.to_str().unwrap(), "--json"]);
    assert_eq!(code, 2, "{out}");
    let v: Value = serde_json::from_str(&out).unwrap();
    let errors = v["error"]["item"]["errors"].to_string();
    assert!(
        errors.contains("missing key 'added'") && errors.contains("unknown key 'adde'"),
        "{errors}"
    );
    e.refused(&["theme", "check", "missing.toml"], 3, "cannot read");

    let list = e.data(&["theme", "list"]);
    let valid = |n: &str| {
        list.as_array()
            .unwrap()
            .iter()
            .find(|t| t["name"] == n)
            .unwrap()["valid"]
            .clone()
    };
    assert_eq!(
        (valid("dark"), valid("warm"), valid("broken")),
        (json!(true), json!(true), json!(false))
    );
    e.refused(&["theme", "use", "broken"], 2, "not valid");
    e.refused(&["theme", "use", "../warm"], 2, "no theme");
    e.ok(&["theme", "use", "warm"]);
    assert_eq!(e.app_settings().theme, "warm");
}

#[test]
fn controls_and_notify_reach_the_app() {
    let e = Env::new();
    e.ok(&["controls", "hide", "sort", "finish"]);
    assert!(e.app_settings().hidden("sort") && e.app_settings().hidden("finish"));
    e.ok(&["controls", "show", "sort"]);
    assert_eq!(e.app_settings().hidden_controls, ["finish"]);
    e.ok(&["controls", "reset"]);
    assert!(e.app_settings().hidden_controls.is_empty());

    e.ok(&["notify", "set", "ci_failed", "off"]);
    assert!(
        !e.app_settings().desktop_event_on("ci_failed")
            && e.app_settings().desktop_event_on("merged")
    );
    e.ok(&["notify", "set", "all", "off"]);
    assert!(!e.app_settings().desktop_event_on("merged"));
    let rows = e.data(&["notify", "list"]);
    assert_eq!(
        rows.as_array().unwrap().len(),
        perusal_app::events::DESKTOP_EVENTS.len() + 1
    );
}

#[cfg(target_os = "linux")]
#[test]
fn notify_test_runs_notify_send_and_reports_when_it_is_missing() {
    use std::os::unix::fs::PermissionsExt;
    let e = Env::new();
    let bin = e.home.path().join("bin");
    std::fs::create_dir(&bin).unwrap();
    let o = cli(e.home.path())
        .args(["notify", "test"])
        .env("PATH", &bin)
        .output()
        .unwrap();
    assert_eq!(
        o.status.code(),
        Some(3),
        "{}",
        String::from_utf8_lossy(&o.stderr)
    );
    let fake = bin.join("notify-send");
    std::fs::write(&fake, "#!/bin/sh\necho \"$@\" > \"$HOME/sent\"\n").unwrap();
    std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
    cli(e.home.path())
        .args(["notify", "test"])
        .env("PATH", &bin)
        .assert()
        .success();
    assert!(std::fs::read_to_string(e.home.path().join("sent"))
        .unwrap()
        .contains("Perusal: Test"));
}

#[test]
fn config_path_names_the_files() {
    let e = Env::new();
    let p = e.data(&["config", "path"]);
    assert_eq!(p["settings"], e.file("settings.toml").to_str().unwrap());
    assert_eq!(p["keymap"], e.file("keymap.toml").to_str().unwrap());
    for k in ["themes", "prompts", "data", "database"] {
        assert!(p[k].is_string(), "{k}");
    }
}

#[test]
fn keys_tell_n_and_shift_n_apart_as_the_app_does() {
    let e = Env::new();
    e.ok(&["keys", "set", "comment", "N"]);
    let map = perusal_app::keymap::load(
        &std::fs::read_to_string(e.file("keymap.toml")).unwrap(),
        false,
    )
    .unwrap();
    assert_eq!(perusal_app::keymap::action_for(&map, "N"), Some("comment"));
    assert_eq!(
        perusal_app::keymap::action_for(&map, "n"),
        Some("next_file")
    );
    e.refused(
        &["keys", "set", "ask_ai", "N"],
        2,
        "already used by comment",
    );
    e.refused(
        &["keys", "set", "ask_ai", "n"],
        2,
        "already used by next_file",
    );
    e.refused(&["keys", "set", "ask_ai", "ctrl+shift+f"], 2, "app itself");
}

#[test]
fn keys_set_and_reset_keep_comments_in_keymap_toml() {
    let e = Env::new();
    std::fs::create_dir_all(e.file("")).unwrap();
    std::fs::write(
        e.file("keymap.toml"),
        "# mine\n[keys]\nask_ai = \"i\" # insight\n",
    )
    .unwrap();
    e.ok(&["keys", "set", "comment", "z"]);
    e.ok(&["keys", "reset", "comment"]);
    let text = std::fs::read_to_string(e.file("keymap.toml")).unwrap();
    assert!(
        text.contains("# mine") && text.contains("# insight"),
        "{text}"
    );
    e.ok(&["keys", "reset"]);
    let text = std::fs::read_to_string(e.file("keymap.toml")).unwrap();
    assert!(
        text.contains("# mine") && !text.contains("ask_ai"),
        "{text}"
    );
}

#[test]
fn button_labels_can_be_listed_read_set_and_reset() {
    let e = Env::new();
    assert_eq!(e.data(&["config", "get", "button_labels"])["value"], true);
    e.ok(&["config", "set", "button_labels", "false"]);
    assert!(!e.app_settings().button_labels);
    assert_eq!(e.data(&["config", "get", "button_labels"])["value"], false);
    let (code, list, err) = e.run(&["config", "list"]);
    assert!(code == 0 && list.contains("button_labels"), "{list}{err}");
    e.ok(&["config", "unset", "button_labels"]);
    assert!(e.app_settings().button_labels);
    e.ok(&["config", "set", "button_labels", "false"]);
    e.ok(&["config", "reset", "--yes"]);
    assert!(e.app_settings().button_labels);
}
