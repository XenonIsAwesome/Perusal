//! `perusal-cli skill`: the one short page that teaches an agent to use this CLI; `--install` writes it to the agent's skills folder.
use crate::ctx::Ctx;
use crate::docs;
use crate::error::{CliError, CliResult};
use crate::meta::CommandMetaExt;
use clap::{Arg, ArgAction, ArgMatches, Command};
use serde_json::json;
use std::path::{Path, PathBuf};

/// Claude Code's folder for a personal skill, under the home folder.
const CLAUDE_DEFAULT: &str = ".claude/skills/perusal";

pub fn command() -> Command {
    Command::new("skill")
        .about("Print the skill for agents: ground rules, quick start and the guide subjects (--install writes it to an agent's skills folder)")
        .guide("basics")
        .arg(Arg::new("install").long("install").action(ArgAction::SetTrue)
            .help("Write SKILL.md into an agent's skills folder instead of printing it"))
        .arg(Arg::new("dir").long("dir").value_name("DIR").value_parser(clap::value_parser!(PathBuf)).requires("install")
            .help("Folder to write SKILL.md into (default: ~/.claude/skills/perusal, Claude Code's)"))
}

pub fn run(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    if m.get_flag("install") {
        return install(ctx, m.get_one::<PathBuf>("dir").map(PathBuf::as_path));
    }
    let subjects: Vec<_> = docs::skill_subjects(docs::SKILL);
    ctx.out.doc(
        json!({"name": "perusal", "subjects": subjects, "text": docs::SKILL}),
        docs::SKILL,
    );
    Ok(())
}

/// `~` and `~/...` at the start of a path mean the home folder (a shell does that for unquoted arguments only).
fn expand_home(p: &Path, home: Option<&Path>) -> PathBuf {
    match (p.strip_prefix("~"), home) {
        (Ok(rest), Some(h)) => h.join(rest),
        _ => p.to_path_buf(),
    }
}

fn install(ctx: &mut Ctx, dir: Option<&Path>) -> CliResult {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|h| !h.as_os_str().is_empty());
    let dir = match dir {
        Some(d) => expand_home(d, home.as_deref()),
        None => home
            .as_deref()
            .map(|h| h.join(CLAUDE_DEFAULT))
            .ok_or_else(|| {
                CliError::invalid_input("cannot find your home folder to install the skill into")
                    .hint("perusal-cli skill --install --dir <folder>")
            })?,
    };
    let file = dir.join("SKILL.md");
    let action = match std::fs::read_to_string(&file) {
        Ok(old) if old == docs::SKILL => "unchanged",
        Ok(_) => "updated",
        Err(_) => "created",
    };
    let dry = ctx.g.dry_run;
    if !dry && action != "unchanged" {
        std::fs::create_dir_all(&dir)
            .map_err(|e| CliError::internal(format!("cannot create {}: {e}", dir.display())))?;
        std::fs::write(&file, docs::SKILL)
            .map_err(|e| CliError::internal(format!("cannot write {}: {e}", file.display())))?;
    }
    let human = match (dry, action) {
        (true, "unchanged") => format!(
            "{} is already up to date; nothing would change",
            file.display()
        ),
        (true, a) => format!("dry run: would write {} (it would be {a})", file.display()),
        (false, "unchanged") => format!("{} is already up to date", file.display()),
        (false, a) => format!("{a} {} ({} bytes)", file.display(), docs::SKILL.len()),
    };
    ctx.out.doc(
        json!({"path": file.display().to_string(), "action": action, "dry_run": dry, "bytes": docs::SKILL.len()}),
        human,
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tilde_means_home_only_at_the_start() {
        let h = Path::new("/home/u");
        assert_eq!(
            expand_home(Path::new("~/x/y"), Some(h)),
            Path::new("/home/u/x/y")
        );
        assert_eq!(expand_home(Path::new("~"), Some(h)), Path::new("/home/u"));
        assert_eq!(
            expand_home(Path::new("/a/~/b"), Some(h)),
            Path::new("/a/~/b")
        );
        assert_eq!(expand_home(Path::new("~/x"), None), Path::new("~/x"));
    }
}
