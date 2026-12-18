//! The command registry: one module per group, registered once, every group reachable, stubs fail the same way.
use perusal_cli::app::{root, run, Io};
use perusal_cli::cmds::GROUPS;
use perusal_cli::ctx::Tty;
use perusal_cli::output::SharedBuf;
use std::collections::HashSet;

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

#[test]
fn the_command_tree_is_valid_clap() {
    root().debug_assert();
}

#[test]
fn every_group_registers_the_name_of_its_command_once() {
    let mut seen = HashSet::new();
    for g in GROUPS {
        assert_eq!(
            (g.command)().get_name(),
            g.name,
            "group {} registers a command with another name",
            g.name
        );
        assert!(seen.insert(g.name), "{} is registered twice", g.name);
    }
    for want in [
        "review", "files", "batch", "rules", "viewed", "diff", "comment", "thread", "mr", "ci",
        "ai", "auth", "config",
    ] {
        assert!(seen.contains(want), "group {want} is missing");
    }
}

#[test]
fn every_global_option_is_accepted_on_any_command() {
    let cmd = root();
    for long in [
        "review", "repo", "json", "jsonl", "fields", "limit", "offset", "count", "quiet",
        "verbose", "color", "no-pager", "yes", "dry-run", "wizard", "offline", "db", "home",
    ] {
        assert!(
            cmd.get_arguments()
                .any(|a| a.get_long() == Some(long) && a.is_global_set()),
            "--{long} is not a global option"
        );
    }
    let (code, _, err) = invoke(&[
        "-r",
        "#1",
        "-C",
        ".",
        "--json",
        "--fields",
        "a,b",
        "--limit",
        "2",
        "--offset",
        "1",
        "--count",
        "-q",
        "-v",
        "--color",
        "never",
        "--no-pager",
        "--yes",
        "--dry-run",
        "--offline",
        "--db",
        "/x/y",
        "--home",
        "/x",
        "review",
        "list",
    ]);
    assert_eq!(code, 1, "{err}"); // parsed fine, then the stub says not implemented
}

#[test]
fn stubs_exit_1_not_implemented_and_never_panic() {
    for g in [
        "review",
        "batch",
        "rules",
        "viewed",
        "diff",
        "cat",
        "search",
        "commits",
        "comment",
        "thread",
        "submit",
        "ci",
        "watch",
        "ai",
        "auth",
        "host",
        "filter",
        "preset",
        "config",
        "keys",
        "theme",
        "controls",
        "notify",
        "gui",
        "doctor",
        "cache",
        "db",
        "mcp",
        "skill",
        "guide",
        "commands",
        "completions",
        "version",
        "walk",
    ] {
        let (code, out, err) = invoke(&[g, "sub", "arg", "--json"]);
        assert_eq!(code, 1, "{g}");
        let d: serde_json::Value =
            serde_json::from_str(&out).unwrap_or_else(|e| panic!("{g}: {e}: {out} {err}"));
        assert_eq!(d["error"]["code"], "not_implemented", "{g}");
        assert_eq!(d["command"], g);
    }
}

#[test]
fn the_wizard_is_declared_and_refuses_without_a_terminal() {
    let (code, out, _) = invoke(&["files", "--wizard", "--json"]);
    assert_eq!(code, 2);
    assert!(out.contains("needs_terminal"));
    // with a terminal it is still the wizard ticket's job
    let io = Io {
        out: Box::new(SharedBuf::default()),
        err: Box::new(SharedBuf::default()),
        tty: Tty {
            stdin: true,
            stdout: true,
            stderr: true,
        },
    };
    assert_eq!(
        run(
            vec!["perusal-cli".into(), "files".into(), "--wizard".into()],
            io
        ),
        1
    );
}

#[test]
fn dev_needs_a_subcommand() {
    assert_eq!(invoke(&["dev"]).0, 2);
}
