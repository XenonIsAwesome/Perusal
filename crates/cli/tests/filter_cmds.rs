//! `filter` and `preset`: positioned errors (human golden and JSON snapshot), the filter guide's examples and generated field
//! table, and a preset round trip through the same loaders the desktop app uses.
mod common;
use common::{assert_golden, assert_snapshot, cli, gen_repo};
use perusal_core::store::Store;
use serde_json::Value;
use std::path::PathBuf;

struct Env {
    h: tempfile::TempDir,
    repo: PathBuf,
    db: PathBuf,
}

fn env() -> Env {
    let h = tempfile::tempdir().unwrap();
    let repo = gen_repo(h.path(), 8).canonicalize().unwrap();
    let db = h.path().join("shared.sqlite");
    Env { h, repo, db }
}

impl Env {
    fn cmd(&self) -> assert_cmd::Command {
        let mut c = cli(self.h.path());
        c.env("PERUSAL_DB", &self.db).current_dir(&self.repo);
        c
    }
    fn run(&self, args: &[&str]) -> (i32, String, String) {
        let o = self.cmd().args(args).output().unwrap();
        (
            o.status.code().unwrap(),
            String::from_utf8_lossy(&o.stdout).into(),
            String::from_utf8_lossy(&o.stderr).into(),
        )
    }
    fn json(&self, args: &[&str]) -> Value {
        let mut a = args.to_vec();
        a.push("--json");
        let (code, out, err) = self.run(&a);
        assert_eq!(code, 0, "{args:?}: {out} {err}");
        serde_json::from_str(&out).unwrap()
    }
    fn open(&self) {
        let t = format!("{}:feature", self.repo.display());
        assert_eq!(self.run(&["review", "open", &t, "-q"]).0, 0);
    }
    /// Where the desktop app (and `perusal-session`) keeps presets for this HOME.
    fn presets_file(&self) -> PathBuf {
        self.h.path().join(".config/perusal/presets.toml")
    }
}

#[test]
fn check_points_at_the_error() {
    let h = tempfile::tempdir().unwrap();
    let run = |args: &[&str]| {
        let o = cli(h.path()).args(args).output().unwrap();
        (
            o.status.code().unwrap(),
            String::from_utf8_lossy(&o.stdout).into_owned(),
            String::from_utf8_lossy(&o.stderr).into_owned(),
        )
    };
    let (code, out, err) = run(&["filter", "check", "bogus >"]);
    assert_eq!((code, out.as_str()), (2, ""));
    assert_golden("filter_check_unknown_field", &err);
    let (code, _, err) = run(&["filter", "check", "viewed && additons >"]);
    assert_eq!(code, 2);
    assert_golden("filter_check_suggestion", &err);
    let (code, out, _) = run(&["filter", "check", "viewed && additons >", "--json"]);
    assert_eq!(code, 2);
    assert_snapshot("filter_check_error", &serde_json::from_str(&out).unwrap());
    let (code, _, err) = run(&["filter", "check", "--sort", "name, additions >"]);
    assert_eq!(code, 2);
    assert_golden("filter_check_sort", &err);
    assert_eq!(
        run(&["filter", "check", "additions > 5"]).1,
        "ok: a valid filter\n"
    );
    assert_eq!(run(&["filter", "check", "-additions", "--sort"]).0, 0);
    assert_eq!(run(&["filter", "check", ""]).0, 2);
}

#[test]
fn fields_reference_and_suggest() {
    let e = env();
    let f = e.json(&["filter", "fields"]);
    let rows = f["data"].as_array().unwrap();
    assert_eq!(rows.len(), perusal_filter::FIELDS.len());
    assert!(rows
        .iter()
        .any(|r| r["name"] == "additions" && r["type"] == "number"));
    assert_eq!(
        e.json(&["filter", "reference"])["data"]["text"],
        perusal_filter::reference()
    );
    let s = e.json(&["filter", "suggest", "viewed && addi"]);
    assert_eq!(s["data"][0]["result"], "viewed && additions");
    let s = e.json(&["filter", "suggest", "additions >"]);
    assert_eq!(s["data"][0]["result"], "additions >=");
}

#[test]
fn test_counts_and_samples_the_current_review() {
    let e = env();
    e.open();
    let v = e.json(&[
        "filter",
        "test",
        "additions > 0",
        "--sort",
        "path desc",
        "--limit",
        "2",
    ]);
    assert_eq!(
        (&v["data"]["count"], &v["data"]["total"]),
        (&8.into(), &8.into())
    );
    assert_eq!(v["data"]["sample"].as_array().unwrap().len(), 2);
    assert_eq!(e.json(&["filter", "test", "viewed"])["data"]["count"], 0);
    let (code, out, _) = e.run(&["filter", "test", "nope > 1", "--json"]);
    assert_eq!(code, 2);
    let v: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["error"]["item"]["column"], 1);
}

#[test]
fn presets_round_trip_with_the_app_loaders() {
    let e = env();
    e.open();
    // what the app wrote is what the CLI lists
    std::fs::create_dir_all(e.presets_file().parent().unwrap()).unwrap();
    let mut app = perusal_core::presets::Presets::default();
    app.save(
        None,
        "from-app",
        perusal_core::presets::Preset {
            filter: "noisy".into(),
            sort: "name".into(),
        },
    );
    std::fs::write(e.presets_file(), app.to_toml()).unwrap();
    assert_eq!(
        e.json(&["preset", "show", "from-app"])["data"]["filter"],
        "noisy"
    );

    // what the CLI writes is what the app reads, under the key the app uses for a local repository
    let ok = |args: &[&str]| {
        let (code, out, err) = e.run(args);
        assert_eq!(code, 0, "{args:?}: {out} {err}");
    };
    ok(&[
        "preset",
        "save",
        "mine",
        "--filter",
        "path ~ /m1/",
        "--sort",
        "path desc",
        "--project",
    ]);
    ok(&["preset", "save", "all", "--filter", "additions > 0"]);
    ok(&["preset", "default", "all"]);
    ok(&["preset", "default", "mine", "--project"]);
    let saved = perusal_core::presets::Presets::from_toml(
        &std::fs::read_to_string(e.presets_file()).unwrap(),
    )
    .unwrap();
    let repo = e.repo.display().to_string();
    assert_eq!(
        saved.effective_default(&repo).unwrap().filter,
        "path ~ /m1/"
    );
    assert_eq!(
        saved.effective_default("https://other/a/b").unwrap().filter,
        "additions > 0"
    );
    assert!(
        saved.global.presets.contains_key("from-app"),
        "kept what was there"
    );

    assert_eq!(e.json(&["preset", "resolve"])["data"]["name"], "mine");
    assert_eq!(
        e.json(&["preset", "list"])["data"]
            .as_array()
            .unwrap()
            .len(),
        3
    );
    assert_eq!(
        e.json(&["preset", "list", "--global"])["data"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    // `apply` sets the saved view in the database the app opens
    ok(&["preset", "apply", "default"]);
    let store = Store::open(&e.db.display().to_string()).unwrap();
    let id = store.recent_rows().unwrap()[0].id;
    assert_eq!(
        store.ui(id).unwrap(),
        Some(("path ~ /m1/".into(), "path desc".into()))
    );

    // delete: needs a yes without a terminal, a dry run changes nothing
    assert_eq!(e.run(&["preset", "delete", "mine", "--project"]).0, 7);
    ok(&["preset", "delete", "mine", "--project", "--dry-run"]);
    assert_eq!(e.json(&["preset", "resolve"])["data"]["name"], "mine");
    ok(&["preset", "delete", "mine", "--project", "--yes"]);
    assert_eq!(e.json(&["preset", "resolve"])["data"]["name"], "all");
    ok(&["preset", "default", "--clear"]);
    assert_eq!(e.run(&["preset", "resolve"]).0, 3);
    assert_eq!(e.run(&["preset", "show", "mine"]).0, 3);
    // refusals
    assert_eq!(
        e.run(&["preset", "default", "all", "--project"]).0,
        3,
        "a default is a preset of its own scope"
    );
    assert_eq!(
        e.run(&["preset", "save", "default", "--filter", "noisy"]).0,
        2
    );
    assert_eq!(e.run(&["preset", "save", "x"]).0, 2);
    assert_eq!(e.run(&["preset", "save", "x", "--filter", "bogus"]).0, 2);
    // a broken file is reported, never overwritten
    std::fs::write(e.presets_file(), "not [ toml").unwrap();
    assert_eq!(e.run(&["preset", "save", "x", "--filter", "noisy"]).0, 2);
    assert_eq!(
        std::fs::read_to_string(e.presets_file()).unwrap(),
        "not [ toml"
    );
}

#[test]
fn the_guide_field_table_is_the_one_in_the_code() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/guides/filter.md");
    let text = std::fs::read_to_string(path).unwrap();
    let start = text.find("<!-- fields").expect("start marker");
    let start = start + text[start..].find('\n').unwrap() + 1;
    let end = text.find("<!-- /fields -->").expect("end marker");
    let want = perusal_filter::field_table_markdown();
    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        std::fs::write(path, format!("{}{want}{}", &text[..start], &text[end..])).unwrap();
        return;
    }
    assert_eq!(
        &text[start..end],
        want,
        "UPDATE_GOLDEN=1 regenerates the table"
    );
}

#[test]
fn every_expression_in_the_guide_is_valid() {
    let text = perusal_cli::docs::guide("filter").unwrap().text;
    let (mut block, mut n) = (None, 0);
    for line in text.lines() {
        if let Some(info) = line.strip_prefix("```") {
            block = match block {
                None => Some(info.to_string()),
                Some(_) => None,
            };
            continue;
        }
        let check = match block.as_deref() {
            Some("filter") => perusal_filter::check_filter(line),
            Some("sort") => perusal_filter::check_sort(line),
            _ => continue,
        };
        assert!(check.is_ok(), "{line}: {check:?}");
        n += 1;
    }
    assert!(n >= 15, "only {n} expressions found");
    // and the expressions written inside the command lines
    for argv in perusal_cli::docs::invocations(text) {
        let sort_command =
            argv.iter().any(|a| a == "--sort") && argv.get(2).is_some_and(|a| a == "check");
        for (i, w) in argv.iter().enumerate() {
            let prev = argv[i.saturating_sub(1)].as_str();
            let positional =
                argv.get(1).is_some_and(|a| a == "filter") && i == 3 && argv[2] != "suggest";
            let r = if prev == "--filter" || positional && !sort_command {
                perusal_filter::check_filter(w)
            } else if (prev == "--sort" && !sort_command) || positional {
                perusal_filter::check_sort(w)
            } else {
                continue;
            };
            assert!(r.is_ok(), "{}: {r:?}", argv.join(" "));
        }
    }
}

#[test]
fn a_presets_file_that_does_not_parse_is_reported_and_never_replaced() {
    let e = env();
    e.open();
    std::fs::create_dir_all(e.presets_file().parent().unwrap()).unwrap();
    let broken = "[global.presets.precious]\nfilter = \"noisy\"\nsort = [\n";
    std::fs::write(e.presets_file(), broken).unwrap();
    for args in [
        &["preset", "list"][..],
        &["preset", "save", "new", "--filter", "noisy"],
        &["preset", "delete", "precious", "--yes"],
        &["preset", "default", "precious"],
        &["preset", "default", "--clear"],
    ] {
        let (code, out, err) = e.run(args);
        assert_eq!(code, 2, "{args:?}: {out} {err}");
        assert!(
            err.contains("presets.toml does not parse"),
            "{args:?}: {err}"
        );
    }
    // commands that only read a review go on, and say that the presets are not applied
    let (code, _, err) = e.run(&["files"]);
    assert_eq!(code, 0, "{err}");
    assert!(err.contains("presets are ignored"), "{err}");
    assert_eq!(std::fs::read_to_string(e.presets_file()).unwrap(), broken);
}
