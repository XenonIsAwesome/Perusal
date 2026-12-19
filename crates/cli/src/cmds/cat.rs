//! `perusal-cli cat PATH`: a file's content at the head, the base or any commit, optionally a window of lines.
use crate::ctx::Ctx;
use crate::error::{CliError, CliResult};
use crate::meta::CommandMetaExt;
use crate::opened::{open, session_err};
use clap::{Arg, ArgAction, ArgMatches, Command};
use perusal_session::local::OpenOptions;
use perusal_session::reading;
use serde_json::json;

pub fn command() -> Command {
    Command::new("cat")
        .about("Print a file at the head, the base or a commit, whole or a range of lines")
        .guide("diff")
        .arg(
            Arg::new("path")
                .value_name("PATH")
                .required(true)
                .help("Path from the repository root, like src/lib.rs"),
        )
        .arg(
            Arg::new("at")
                .long("at")
                .value_name("head|base|SHA")
                .default_value("head")
                .help("The version to read: the review's head or base, or any commit"),
        )
        .arg(
            Arg::new("lines")
                .long("lines")
                .value_name("N|A-B")
                .help("Only these lines (1-based, both ends included)"),
        )
        .arg(
            Arg::new("numbers")
                .long("numbers")
                .short('n')
                .action(ArgAction::SetTrue)
                .help("Put the line number in front of each line"),
        )
        .arg(
            Arg::new("max_lines")
                .long("max-lines")
                .value_name("N")
                .value_parser(clap::value_parser!(usize))
                .default_value("2000")
                .help("Print at most N lines and say how many were left out; 0 for no limit"),
        )
}

fn repo_path(p: &str) -> CliResult<String> {
    let p = p.trim_start_matches("./");
    let bad = p.is_empty() || p.starts_with('/') || p.split('/').any(|c| c == "..");
    if bad {
        return Err(CliError::invalid_input(format!(
            "'{p}' must be a path inside the repository, like src/lib.rs"
        )));
    }
    Ok(p.to_string())
}

pub fn run(ctx: &mut Ctx, m: &ArgMatches) -> CliResult {
    let path = repo_path(m.get_one::<String>("path").expect("required"))?;
    let at = m.get_one::<String>("at").expect("default").as_str();
    let window = match m.get_one::<String>("lines") {
        Some(l) => Some(perusal_session::parse_lines(l).map_err(CliError::invalid_input)?),
        None => None,
    };
    let max = *m.get_one::<usize>("max_lines").expect("default");
    let op = open(ctx, None, &OpenOptions::default())?;
    let l = &op.local;
    let head = reading::resolve_commit(&l.repo, &l.rev).unwrap_or_else(|_| l.rev.clone());
    let rev = reading::rev_of(&l.repo, &l.base, &head, at).map_err(session_err)?;
    // a renamed file is called something else at the base
    let name = if at == "base" {
        l.vm.files
            .iter()
            .find(|f| f.path == path)
            .and_then(|f| f.old_path.clone())
            .unwrap_or_else(|| path.clone())
    } else {
        path.clone()
    };
    let bytes = perusal_gitops::show_bytes(&l.repo, &rev, &name).ok_or_else(|| {
        CliError::not_found(format!("{name} does not exist at {at} ({})", short(&rev)))
            .hint("perusal-cli files --all shows the changed files; use --at head or --at base")
    })?;
    if bytes.iter().take(8000).any(|&b| b == 0) {
        return Err(CliError::invalid_input(format!(
            "{name} is a binary file ({} bytes) and is not printed",
            bytes.len()
        )));
    }
    let text = String::from_utf8_lossy(&bytes);
    let t = reading::file_text(&text, window.map(|w| w.0), window.map(|w| w.1), max);
    let first = t.lines.first().map(|l| l.0).unwrap_or(0);
    let last = t.lines.last().map(|l| l.0).unwrap_or(0);
    if t.omitted_after > 0 {
        ctx.out.warn(
            "truncated",
            &format!(
                "{} more lines not shown (--max-lines {max})",
                t.omitted_after
            ),
        );
        ctx.out.hint(&format!(
            "perusal-cli cat '{path}' --at {at} --lines {}-{}",
            last + 1,
            last as usize + max
        ));
    }
    let numbers = m.get_flag("numbers");
    let w = perusal_diff::digits(last.max(1));
    let mut human = String::new();
    for (n, line) in &t.lines {
        if numbers {
            human.push_str(&format!("{n:>w$}  {line}\n"));
        } else {
            human.push_str(line);
            human.push('\n');
        }
    }
    let data = json!({
        "path": name,
        "at": at,
        "rev": rev,
        "total_lines": t.total_lines,
        "first_line": (first > 0).then_some(first),
        "last_line": (last > 0).then_some(last),
        "truncated": t.omitted_after > 0,
        "omitted_after": t.omitted_after,
        "lines": t.lines.iter().map(|(n, s)| json!({"no": n, "text": s})).collect::<Vec<_>>(),
    });
    ctx.out.doc(data, human);
    Ok(())
}

fn short(rev: &str) -> String {
    rev.chars().take(8).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_stay_inside_the_repository() {
        assert_eq!(repo_path("./src/a.rs").unwrap(), "src/a.rs");
        for bad in ["", "/etc/passwd", "../x", "a/../../x"] {
            assert!(repo_path(bad).is_err(), "{bad}");
        }
    }
}
