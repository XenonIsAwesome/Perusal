//! Themes as `theme` sees them: the built-ins and the TOML files in the themes folder.
use crate::{themes_dir, Error, Result};
use perusal_app::theme::{self, BUILTIN_NAMES};
use std::path::Path;

/// The `AGENTS.md` written into the themes folder: how to make a theme.
pub const DOCS: &str = include_str!("../../app/themes/AGENTS.md");

#[derive(Debug, Clone, PartialEq)]
pub struct ThemeInfo {
    pub name: String,
    pub builtin: bool,
    /// Why the app would not use this file; empty when it is fine.
    pub errors: Vec<String>,
}

/// Every problem of a theme file.
pub fn check(path: &Path) -> Result<Vec<String>> {
    let src = std::fs::read_to_string(path).map_err(|e| {
        let msg = format!("cannot read {}: {e}", path.display());
        if e.kind() == std::io::ErrorKind::NotFound {
            Error::NotFound(msg)
        } else {
            Error::InvalidInput(msg)
        }
    })?;
    Ok(theme::validate(&src))
}

/// Built-ins first, then every `.toml` file in the folder, valid or not.
pub fn list() -> Vec<ThemeInfo> {
    let mut out: Vec<ThemeInfo> = BUILTIN_NAMES
        .iter()
        .map(|n| ThemeInfo {
            name: n.to_string(),
            builtin: true,
            errors: vec![],
        })
        .collect();
    let mut custom: Vec<ThemeInfo> = std::fs::read_dir(themes_dir())
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            if p.extension()? != "toml" {
                return None;
            }
            let name = p.file_stem()?.to_str()?.to_string();
            let errors = if BUILTIN_NAMES.contains(&name.as_str()) {
                vec!["a built-in theme has this name, so the file is ignored: rename it".into()]
            } else {
                check(&p).unwrap_or_else(|e| vec![e.to_string()])
            };
            Some(ThemeInfo {
                name,
                builtin: false,
                errors,
            })
        })
        .collect();
    custom.sort_by(|a, b| a.name.cmp(&b.name));
    out.extend(custom);
    out
}

/// Fails unless the app can show the theme called `name`.
pub fn require_usable(name: &str) -> Result<()> {
    if BUILTIN_NAMES.contains(&name) {
        return Ok(());
    }
    match list().into_iter().find(|t| !t.builtin && t.name == name) {
        Some(t) if t.errors.is_empty() => Ok(()),
        Some(t) => Err(Error::InvalidInput(format!(
            "theme '{name}' is not valid: {}",
            t.errors.join("; ")
        ))),
        None => Err(Error::InvalidInput(format!(
            "there is no theme '{name}': `perusal-cli theme list` shows them"
        ))),
    }
}
