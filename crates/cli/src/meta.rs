//! Metadata the command tree carries beyond what clap needs, read by `commands --json` and the docs tests.
//!
//! A group tags its commands while it builds them:
//! ```ignore
//! use crate::meta::{ArgMeta, CommandMetaExt};
//! Command::new("reply").about("Reply to a thread").posts_to_host().guide("threads")
//!     .arg(Arg::new("body").value_name("BODY").accepts_stdin())
//! ```
//! * `posts_to_host()`: the command acts as the user on a host (posts, edits, deletes there). Implies `needs_yes_without_tty`.
//!   `guide basics` must name it (a test checks).
//! * `needs_yes()`: asks for a yes without posting (deleting local data). `posts_to_host()` already includes this.
//! * `guide("subject")`: the guide to read first. A subcommand inherits the guide of its group unless it sets its own.
//! * `exit_codes(&[..])`: the exit codes this command can end with (default: 0, 1, 2, plus 4-7 when it posts).
//! * `human_only()`: on a command or an option, it asks questions of a person at a terminal; agents must not use it.
//! * `accepts_stdin()` on a positional argument: it takes `-` to read standard input.
use clap::builder::{ArgExt, CommandExt};
use clap::{Arg, Command};

/// What a command tells `commands --json` about itself.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CommandMeta {
    pub posts_to_host: bool,
    pub needs_yes_without_tty: bool,
    pub guide: Option<&'static str>,
    pub exit_codes: Option<&'static [i32]>,
    pub human_only: bool,
}
impl CommandExt for CommandMeta {}

/// Marks an option only a person can use.
#[derive(Debug, Clone, Copy)]
pub struct HumanOnly;
impl ArgExt for HumanOnly {}

/// Marks a positional argument that reads standard input when given as `-`.
#[derive(Debug, Clone, Copy)]
pub struct AcceptsStdin;
impl ArgExt for AcceptsStdin {}

pub trait CommandMetaExt: Sized {
    fn posts_to_host(self) -> Self;
    fn needs_yes(self) -> Self;
    fn guide(self, subject: &'static str) -> Self;
    fn exit_codes(self, codes: &'static [i32]) -> Self;
    fn human_only(self) -> Self;
    /// The metadata set on this command (the default when none was set).
    fn meta(&self) -> CommandMeta;
}

fn update(c: Command, f: impl FnOnce(&mut CommandMeta)) -> Command {
    let mut m = c.get::<CommandMeta>().cloned().unwrap_or_default();
    f(&mut m);
    c.add(m)
}

impl CommandMetaExt for Command {
    fn posts_to_host(self) -> Self {
        update(self, |m| {
            m.posts_to_host = true;
            m.needs_yes_without_tty = true;
        })
    }
    fn needs_yes(self) -> Self {
        update(self, |m| m.needs_yes_without_tty = true)
    }
    fn guide(self, subject: &'static str) -> Self {
        update(self, |m| m.guide = Some(subject))
    }
    fn exit_codes(self, codes: &'static [i32]) -> Self {
        update(self, |m| m.exit_codes = Some(codes))
    }
    fn human_only(self) -> Self {
        update(self, |m| m.human_only = true)
    }
    fn meta(&self) -> CommandMeta {
        self.get::<CommandMeta>().cloned().unwrap_or_default()
    }
}

pub trait ArgMeta: Sized {
    fn accepts_stdin(self) -> Self;
    fn reads_stdin(&self) -> bool;
    fn human_only(self) -> Self;
    fn is_human_only(&self) -> bool;
}

impl ArgMeta for Arg {
    fn accepts_stdin(self) -> Self {
        self.add(AcceptsStdin)
    }
    fn reads_stdin(&self) -> bool {
        self.get::<AcceptsStdin>().is_some()
    }
    fn human_only(self) -> Self {
        self.add(HumanOnly)
    }
    fn is_human_only(&self) -> bool {
        self.get::<HumanOnly>().is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn posting_implies_a_yes_without_a_terminal() {
        let c = Command::new("x").posts_to_host().guide("submit");
        let m = c.meta();
        assert!(m.posts_to_host && m.needs_yes_without_tty);
        assert_eq!(m.guide, Some("submit"));
    }

    #[test]
    fn needs_yes_does_not_mean_posting() {
        let m = Command::new("x").needs_yes().meta();
        assert!(m.needs_yes_without_tty && !m.posts_to_host);
    }

    #[test]
    fn untagged_commands_have_the_default() {
        assert_eq!(Command::new("x").meta(), CommandMeta::default());
    }

    #[test]
    fn stdin_marker_sticks_to_the_argument() {
        assert!(Arg::new("b").accepts_stdin().reads_stdin());
        assert!(!Arg::new("b").reads_stdin());
    }
}
