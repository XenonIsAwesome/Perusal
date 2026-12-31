//! `cargo fmt` only visits files it can reach through a literal `mod name;` line: declarations written by a macro are
//! invisible to it, so such files are skipped while `cargo fmt --check` still passes.

use std::path::Path;

#[test]
fn every_command_module_is_declared_where_rustfmt_can_see_it() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/cmds");
    let mod_rs = std::fs::read_to_string(dir.join("mod.rs")).unwrap();
    let mut hidden = Vec::new();
    for entry in std::fs::read_dir(&dir).unwrap() {
        let path = entry.unwrap().path();
        let Some(name) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        if name == "mod" || path.extension().is_none_or(|e| e != "rs") {
            continue;
        }
        let line = format!("pub mod {name};");
        if !mod_rs.lines().any(|l| l == line) {
            hidden.push(name.to_string());
        }
    }
    hidden.sort();
    assert!(
        hidden.is_empty(),
        "add `pub mod <name>;` to cmds/mod.rs for: {hidden:?}"
    );
}
