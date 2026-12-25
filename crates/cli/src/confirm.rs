//! The yes/no gate in front of anything that posts as the user or deletes data.
//!
//! On a terminal it asks `Post this ...? [y/N]` on stderr. Without one it refuses with `needs_confirmation` (exit 7) unless `--yes` /
//! `PERUSAL_YES=1` was given. `--dry-run` commands never reach it: they print what would happen and stop first.
use crate::error::{CliError, CliResult, Code};
use std::io::Write;

/// `read_line` is called only after the question was asked.
/// `prompt` is the question without the `[y/N]` suffix, e.g. `Post this review to github.com/acme/web#12 as sam-r`.
pub fn confirm_with(
    prompt: &str,
    yes: bool,
    interactive: bool,
    read_line: impl FnOnce(&mut String) -> std::io::Result<usize>,
    err: &mut dyn Write,
) -> CliResult {
    if yes {
        return Ok(());
    }
    if !interactive {
        return Err(CliError::new(
            Code::NeedsConfirmation,
            format!("{} and stdin is not a terminal", prompt_subject(prompt)),
        )
        .hint("add --yes if the user asked for exactly this action, or --dry-run to preview it"));
    }
    write!(err, "{prompt}? [y/N] ")?;
    err.flush()?;
    let mut line = String::new();
    read_line(&mut line)?;
    if matches!(line.trim().to_ascii_lowercase().as_str(), "y" | "yes") {
        Ok(())
    } else {
        Err(CliError::new(
            Code::NeedsConfirmation,
            "not confirmed, nothing was changed",
        ))
    }
}

/// "Post this review to X as Y" -> "this would post this review to X as Y"; keeps the refusal readable without a terminal.
fn prompt_subject(prompt: &str) -> String {
    let mut c = prompt.chars();
    match c.next() {
        // a prompt that is already a sentence ("This posts to ...") needs no "would"
        Some(_) if prompt.starts_with("This ") => format!("t{}", &prompt[1..]),
        Some(f) => format!("this would {}{}", f.to_ascii_lowercase(), c.as_str()),
        None => "this needs confirmation".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(yes: bool, tty: bool, typed: &str) -> (CliResult, String) {
        let mut err = Vec::new();
        let r = confirm_with(
            "Post this review to github.com/o/r#1",
            yes,
            tty,
            |line| std::io::BufRead::read_line(&mut typed.as_bytes(), line),
            &mut err,
        );
        (r, String::from_utf8(err).unwrap())
    }

    #[test]
    fn yes_flag_skips_the_question() {
        let (r, asked) = run(true, false, "");
        assert!(r.is_ok() && asked.is_empty());
    }

    #[test]
    fn terminal_asks_and_accepts_y_or_yes_only() {
        for ok in ["y\n", "Y\n", "yes\n", " YES \n"] {
            assert!(run(false, true, ok).0.is_ok(), "{ok:?}");
        }
        let (r, asked) = run(false, true, "y\n");
        assert!(r.is_ok());
        assert_eq!(asked, "Post this review to github.com/o/r#1? [y/N] ");
        for no in ["\n", "n\n", "no\n", "maybe\n", ""] {
            let e = run(false, true, no).0.unwrap_err();
            assert_eq!((e.code, e.exit()), (Code::NeedsConfirmation, 7), "{no:?}");
        }
    }

    #[test]
    fn without_a_terminal_it_exits_7_and_says_how_to_proceed() {
        let (r, asked) = run(false, false, "y\n");
        let e = r.unwrap_err();
        assert_eq!(e.exit(), 7);
        assert!(asked.is_empty(), "must not prompt without a terminal");
        assert!(
            e.message.contains("this would post this review") && e.hint.unwrap().contains("--yes")
        );
    }

    #[test]
    fn a_sentence_prompt_reads_well_without_a_terminal() {
        let e = confirm_with(
            "This posts to h/o/r #1 as me. Continue",
            false,
            false,
            |_| Ok(0),
            &mut Vec::new(),
        )
        .unwrap_err();
        assert!(
            e.message.starts_with("this posts to h/o/r #1"),
            "{}",
            e.message
        );
    }
}
