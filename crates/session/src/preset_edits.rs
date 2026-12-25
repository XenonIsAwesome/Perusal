//! The edits the desktop app makes to presets.toml: save, star and delete, from the review's presets menu and from Settings.
//! `shown` is the copy on screen.
use crate::{try_save_presets, Result};
use perusal_core::presets::{normalize_remote, Preset, Presets};

/// Saves a preset in the project's scope, or globally.
pub fn save_preset(
    shown: &mut Presets,
    project: Option<&str>,
    name: &str,
    preset: Preset,
) -> Result<()> {
    shown.save(project, name, preset);
    try_save_presets(shown)
}

/// Makes `name` its scope's default (`on`), or stops it being the default.
pub fn set_preset_default(
    shown: &mut Presets,
    project: Option<&str>,
    name: &str,
    on: bool,
) -> Result<()> {
    shown.set_default(project, on.then_some(name));
    try_save_presets(shown)
}

/// Deletes a preset; a default that named it is cleared.
pub fn delete_preset(shown: &mut Presets, project: Option<&str>, name: &str) -> Result<()> {
    let scope = match project {
        Some(k) => shown.projects.get_mut(&normalize_remote(k)),
        None => Some(&mut shown.global),
    };
    if let Some(s) = scope {
        s.presets.remove(name);
        if s.default.as_deref() == Some(name) {
            s.default = None;
        }
    }
    try_save_presets(shown)
}
