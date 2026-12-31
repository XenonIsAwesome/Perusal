//! Choosers: lists from the user's data in place of typed values, registered by clap `value_name`.
//!
//! # Adding a chooser
//! Write a function `fn(&mut ChooseCtx) -> Option<Vec<Choice>>` and add `("VALUE_NAME", function)` to [`CHOOSERS`]; give the
//! argument that value name (`.value_name("THREAD")`). A key `group.VALUE_NAME` (e.g. `preset.NAME`) applies to one command
//! group only. Return `None` when there is nothing to list (no review, offline, a name that must be new): the wizard then asks
//! for text. The list always ends with "type a value", so a chooser does not have to be complete. A choice the host would
//! refuse sets `refused` to the reason. A chooser only reads: the wizard promises that nothing runs before the last step.
use super::line::Line;
use crate::ctx::Ctx;
use crate::opened;
use clap::Arg;
use perusal_session::local::{self, OpenOptions};
use perusal_session::submit;

#[derive(Debug, Clone)]
pub struct Choice {
    pub value: String,
    pub label: String,
    pub refused: Option<String>,
}

impl Choice {
    fn new(value: impl Into<String>, label: impl Into<String>) -> Choice {
        Choice {
            value: value.into(),
            label: label.into(),
            refused: None,
        }
    }
}

pub struct ChooseCtx<'a> {
    pub ctx: &'a mut Ctx,
    pub line: &'a Line,
}

impl ChooseCtx<'_> {
    /// The review named on the command so far (`-r` is already in `ctx`).
    pub fn target(&self) -> Option<String> {
        self.line.first("target").map(String::from)
    }
}

pub type Chooser = fn(&mut ChooseCtx) -> Option<Vec<Choice>>;

pub const CHOOSERS: &[(&str, Chooser)] = &[
    ("TARGET", targets),
    ("PATH", paths),
    ("PRESET", presets),
    ("preset.NAME", presets),
    ("VERDICT", verdicts),
];

/// The chooser of an argument: `group.VALUE_NAME`, then `VALUE_NAME`, then the argument id (`--preset <NAME>` is a preset).
pub fn find(group: &str, arg: &Arg) -> Option<Chooser> {
    let name = arg
        .get_value_names()
        .and_then(|n| n.first())
        .map(|n| n.to_string())
        .unwrap_or_default();
    let keys = [
        format!("{group}.{name}"),
        name,
        arg.get_id().as_str().to_ascii_uppercase(),
    ];
    keys.iter()
        .find_map(|k| CHOOSERS.iter().find(|(c, _)| c == k).map(|(_, f)| *f))
}

fn targets(c: &mut ChooseCtx) -> Option<Vec<Choice>> {
    let store = c.ctx.open_store().ok()?;
    let rows = store.recent_rows().ok()?;
    Some(
        rows.iter()
            .map(|r| {
                Choice::new(
                    format!("#{}", r.id),
                    format!(
                        "#{:<4} {}   {}/{} viewed, {} drafts",
                        r.id, r.title, r.viewed, r.total, r.drafts
                    ),
                )
            })
            .collect(),
    )
}

/// The changed files of the review. A saved review is read as the app would; a branch that was never opened is only indexed,
/// so listing it does not create a review.
fn paths(c: &mut ChooseCtx) -> Option<Vec<Choice>> {
    let flag = c.target();
    let src = opened::sources(c.ctx, flag.as_deref());
    let resolved = crate::target::resolve(&src).ok()?;
    let store = c.ctx.open_store().ok()?;
    let files = if opened::row_of(c.ctx, &store, &resolved.target).is_ok() {
        drop(store);
        opened::open(c.ctx, flag.as_deref(), &OpenOptions::default())
            .ok()?
            .local
            .vm
            .files
    } else {
        let crate::target::Target::Local {
            repo: Some(repo),
            branch: Some(branch),
        } = resolved.target
        else {
            return None;
        };
        let repo = crate::repo::top_level(&repo)?;
        let base = crate::repo::local_base(&repo, &branch, None).ok()?;
        perusal_diff::index_range(&repo, &base, &branch).ok()?
    };
    Some(
        files
            .iter()
            .map(|f| {
                Choice::new(
                    f.path.clone(),
                    format!(
                        "{}   +{} -{}{}",
                        f.path,
                        f.additions,
                        f.deletions,
                        if f.viewed { "   viewed" } else { "" }
                    ),
                )
            })
            .collect(),
    )
}

fn presets(c: &mut ChooseCtx) -> Option<Vec<Choice>> {
    // `preset save` names a new preset
    if c.line.path == ["preset", "save"] {
        return None;
    }
    let all = perusal_session::try_load_presets().ok()?;
    let project = crate::repo::top_level(&c.ctx.repo_dir())
        .map(|r| perusal_core::presets::normalize_remote(&local::project_of_repo(&r)));
    let mut out = vec![];
    if let Some(p) = project.as_ref().and_then(|p| all.projects.get(p)) {
        out.extend(
            p.presets
                .keys()
                .map(|n| Choice::new(n, format!("{n}   (this project)"))),
        );
    }
    out.extend(
        all.global
            .presets
            .keys()
            .map(|n| Choice::new(n, format!("{n}   (global)"))),
    );
    Some(out)
}

fn verdicts(c: &mut ChooseCtx) -> Option<Vec<Choice>> {
    let flag = c.target();
    let kind = opened::resolve_mr(c.ctx, flag.as_deref())
        .ok()
        .map(|m| m.kind);
    Some(
        ["comment", "approve", "request-changes"]
            .iter()
            .map(|v| {
                let mut choice = Choice::new(*v, *v);
                if let (Some(kind), Ok(verdict)) = (kind, submit::parse_verdict(v)) {
                    if submit::check_host_verdict(kind, verdict).is_err() {
                        choice.refused = Some("GitLab has no \"request changes\"".into());
                    }
                }
                choice
            })
            .collect(),
    )
}
