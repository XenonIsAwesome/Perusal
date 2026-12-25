//! The edits the desktop app makes to presets.toml: save, star and delete, from the review's presets menu and from Settings.
//! Each applies that one change to what is on disk now and then makes `shown`, the copy on screen, match the file.
//! On an error nothing is written and `shown` is left alone.
use crate::{update_presets, Result};
use perusal_core::presets::{normalize_remote, Preset, Presets};

fn edit(shown: &mut Presets, change: impl FnOnce(&mut Presets)) -> Result<()> {
    *shown = update_presets(change)?.0;
    Ok(())
}

/// Saves a preset in the project's scope, or globally.
pub fn save_preset(
    shown: &mut Presets,
    project: Option<&str>,
    name: &str,
    preset: Preset,
) -> Result<()> {
    edit(shown, |p| p.save(project, name, preset))
}

/// Makes `name` its scope's default (`on`), or stops it being the default. `on` is what the user asked for by the star they
/// saw: a preset deleted elsewhere does not become the default, and a default chosen elsewhere is not cleared.
pub fn set_preset_default(
    shown: &mut Presets,
    project: Option<&str>,
    name: &str,
    on: bool,
) -> Result<()> {
    edit(shown, |p| {
        let scope = match project {
            Some(k) => p.projects.get(&normalize_remote(k)),
            None => Some(&p.global),
        };
        let Some(scope) = scope else { return };
        if on && scope.presets.contains_key(name) {
            p.set_default(project, Some(name));
        } else if !on && scope.default.as_deref() == Some(name) {
            p.set_default(project, None);
        }
    })
}

/// Deletes a preset; a default that named it is cleared.
pub fn delete_preset(shown: &mut Presets, project: Option<&str>, name: &str) -> Result<()> {
    edit(shown, |p| p.remove(project, name))
}
