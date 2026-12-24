//! Shared helpers: golden text files and JSON snapshots. Run with `UPDATE_GOLDEN=1` to (re)write them, then review the diff.
#![allow(dead_code)]
pub mod mcp;
pub mod remote;
use serde_json::Value;
use std::path::PathBuf;

fn dir(sub: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join(sub)
}

/// ANSI escapes are shown as `<ESC>` so golden files stay readable.
fn visible(s: &str) -> String {
    s.replace('\x1b', "<ESC>")
}

pub fn assert_golden(name: &str, actual: &str) {
    let path = dir("golden").join(format!("{name}.txt"));
    let actual = visible(actual);
    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        std::fs::write(&path, &actual).unwrap();
        return;
    }
    let expected = std::fs::read_to_string(&path).unwrap_or_else(|_| {
        panic!(
            "missing golden file {}; run with UPDATE_GOLDEN=1",
            path.display()
        )
    });
    assert_eq!(
        actual, expected,
        "golden {name} differs (UPDATE_GOLDEN=1 to accept)"
    );
}

pub fn assert_snapshot(name: &str, actual: &Value) {
    let path = dir("snapshots").join(format!("{name}.json"));
    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        std::fs::write(&path, serde_json::to_string_pretty(actual).unwrap() + "\n").unwrap();
        return;
    }
    let expected: Value =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap_or_else(|_| {
            panic!(
                "missing snapshot {}; run with UPDATE_GOLDEN=1",
                path.display()
            )
        }))
        .unwrap();
    assert_eq!(
        actual, &expected,
        "snapshot {name} differs (UPDATE_GOLDEN=1 to accept)"
    );
}

use std::path::Path;

/// The CLI binary with a clean environment: no PERUSAL_* or XDG_* leaking in from the machine, `HOME` pointing at `home`.
pub fn cli(home: &Path) -> assert_cmd::Command {
    let mut c = assert_cmd::Command::cargo_bin("perusal-cli").unwrap();
    for (k, _) in std::env::vars() {
        if k.starts_with("PERUSAL_") || k.starts_with("XDG_") || k == "NO_COLOR" {
            c.env_remove(k);
        }
    }
    c.env("HOME", home).current_dir(home);
    c
}

/// A generated repository (`main` + `feature`, `files` changed files) under `dir/repo`.
pub fn gen_repo(dir: &Path, files: usize) -> std::path::PathBuf {
    let r = dir.join("repo");
    perusal_cli::generate(&r, files, files * 4).unwrap();
    r
}

pub fn git(dir: &Path, args: &[&str]) {
    let s = std::process::Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(args)
        .current_dir(dir)
        .status()
        .unwrap();
    assert!(s.success(), "git {args:?}");
}
