//! The prompt layer behind a trait, so tests drive the wizard with a scripted fake and the terminal uses `inquire`.
//!
//! `inquire` was picked over `dialoguer`: its select lists filter as you type without an extra feature, it has multi-select,
//! validators and autocompletion, draws on stderr, and reports Ctrl+C as its own error (`dialoguer` leaves that to the caller).
use inquire::autocompletion::{Autocomplete, Replacement};
use inquire::validator::Validation;
use inquire::{Confirm, CustomUserError, InquireError, MultiSelect, Select, Text};
use std::sync::Arc;

/// Checks a typed value; `Err` is the message shown under the prompt.
pub type Validator = Arc<dyn Fn(&str) -> Result<(), String> + Send + Sync>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Stop {
    /// Ctrl+C or Esc: the wizard ends, nothing has run.
    Cancelled,
    /// The terminal could not be used.
    Failed(String),
}

pub type Asked<T> = Result<T, Stop>;

#[derive(Debug, Clone)]
pub struct Item {
    pub label: String,
    /// Why this choice cannot be taken (shown greyed).
    pub refused: Option<String>,
}

impl Item {
    pub fn new(label: impl Into<String>) -> Item {
        Item {
            label: label.into(),
            refused: None,
        }
    }
    pub fn text(&self) -> String {
        match &self.refused {
            Some(why) => format!("{}   ({why}: unavailable)", self.label),
            None => self.label.clone(),
        }
    }
}

pub struct TextPrompt<'a> {
    pub question: &'a str,
    pub help: &'a str,
    pub validate: Validator,
    /// Offer file system completion (Tab).
    pub path: bool,
}

pub trait Prompter {
    /// A searchable list; returns the index into `items`.
    fn select(&mut self, question: &str, help: &str, items: &[Item], start: usize) -> Asked<usize>;
    /// A checklist; returns the checked indexes (may be none).
    fn multi_select(&mut self, question: &str, help: &str, items: &[Item]) -> Asked<Vec<usize>>;
    /// One line of text; an empty answer means "leave it out".
    fn text(&mut self, prompt: TextPrompt) -> Asked<String>;
    fn confirm(&mut self, question: &str, help: &str, default: bool) -> Asked<bool>;
}

/// The real terminal.
pub struct Terminal {
    /// Grey out refused choices with ANSI codes.
    pub color: bool,
}

fn stop(e: InquireError) -> Stop {
    match e {
        InquireError::OperationCanceled | InquireError::OperationInterrupted => Stop::Cancelled,
        other => Stop::Failed(other.to_string()),
    }
}

impl Terminal {
    fn labels(&self, items: &[Item]) -> Vec<String> {
        items
            .iter()
            .map(|i| match (&i.refused, self.color) {
                (Some(_), true) => format!("\x1b[2m{}\x1b[0m", i.text()),
                _ => i.text(),
            })
            .collect()
    }
}

impl Prompter for Terminal {
    fn select(&mut self, question: &str, help: &str, items: &[Item], start: usize) -> Asked<usize> {
        Select::new(question, self.labels(items))
            .with_help_message(help)
            .with_starting_cursor(start.min(items.len().saturating_sub(1)))
            .with_page_size(12)
            .raw_prompt()
            .map(|o| o.index)
            .map_err(stop)
    }

    fn multi_select(&mut self, question: &str, help: &str, items: &[Item]) -> Asked<Vec<usize>> {
        MultiSelect::new(question, self.labels(items))
            .with_help_message(help)
            .with_page_size(12)
            .raw_prompt()
            .map(|v| v.into_iter().map(|o| o.index).collect())
            .map_err(stop)
    }

    fn text(&mut self, p: TextPrompt) -> Asked<String> {
        let check = p.validate.clone();
        let live = Live {
            check: p.validate,
            path: p.path,
        };
        let mut t = Text::new(p.question)
            .with_autocomplete(live)
            .with_validator(move |s: &str| {
                Ok::<_, CustomUserError>(match (s.is_empty(), check(s)) {
                    (true, _) | (_, Ok(())) => Validation::Valid,
                    (false, Err(e)) => Validation::Invalid(e.into()),
                })
            });
        if !p.help.is_empty() {
            t = t.with_help_message(p.help);
        }
        t.prompt().map_err(stop)
    }

    fn confirm(&mut self, question: &str, help: &str, default: bool) -> Asked<bool> {
        let mut c = Confirm::new(question).with_default(default);
        if !help.is_empty() {
            c = c.with_help_message(help);
        }
        c.prompt().map_err(stop)
    }
}

/// Shows the validator's complaint under the input while typing (as a suggestion line), and completes file paths.
#[derive(Clone)]
struct Live {
    check: Validator,
    path: bool,
}

impl Autocomplete for Live {
    fn get_suggestions(&mut self, input: &str) -> Result<Vec<String>, CustomUserError> {
        if input.is_empty() {
            return Ok(vec![]);
        }
        if let Err(e) = (self.check)(input) {
            return Ok(vec![format!("✗ {e}")]);
        }
        Ok(if self.path {
            complete_path(input)
        } else {
            vec![]
        })
    }

    fn get_completion(
        &mut self,
        input: &str,
        highlighted: Option<String>,
    ) -> Result<Replacement, CustomUserError> {
        if !self.path {
            return Ok(None);
        }
        Ok(highlighted.or_else(|| complete_path(input).into_iter().next()))
    }
}

fn complete_path(input: &str) -> Vec<String> {
    let (dir, stem) = match input.rfind('/') {
        Some(i) => input.split_at(i + 1),
        None => ("", input),
    };
    let Ok(rd) = std::fs::read_dir(if dir.is_empty() { "." } else { dir }) else {
        return vec![];
    };
    let mut out: Vec<String> = rd
        .filter_map(Result::ok)
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let slash = if e.path().is_dir() { "/" } else { "" };
            name.starts_with(stem)
                .then(|| format!("{dir}{name}{slash}"))
        })
        .collect();
    out.sort();
    out.truncate(20);
    out
}
