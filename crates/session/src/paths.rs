//! Where things live on disk, plus the settings, presets, keymap and token loaders.
use crate::{Error, Result};
use perusal_providers::auth::{FileStore, KeyringStore, TokenStore};
use std::path::PathBuf;

pub fn data_dir() -> PathBuf {
    let d = std::env::var_os("PERUSAL_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("XDG_DATA_HOME").map(|p| PathBuf::from(p).join("perusal")))
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share/perusal")))
        .unwrap_or_else(|| PathBuf::from("."));
    let _ = std::fs::create_dir_all(&d);
    d
}
pub fn config_dir() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(|p| PathBuf::from(p).join("perusal"))
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config/perusal")))
        .unwrap_or_else(|| PathBuf::from("."))
}
pub fn keymap_path() -> PathBuf {
    config_dir().join("keymap.toml")
}
pub fn themes_dir() -> PathBuf {
    config_dir().join("themes")
}
/// Editable prompt templates (`~/.config/perusal/prompts`); the defaults and an AGENTS.md are written there on first use.
pub fn prompts_dir() -> PathBuf {
    config_dir().join("prompts")
}
pub fn settings_path() -> PathBuf {
    config_dir().join("settings.toml")
}
pub fn presets_path() -> PathBuf {
    config_dir().join("presets.toml")
}
/// Where the read-only code snapshot for agents lives, per review and head.
pub fn snapshot_dir(review: i64, rev: &str) -> PathBuf {
    snapshot_dir_in(&data_dir(), review, rev)
}
/// Ends every snapshot folder's name. Folders without it were made in place by older versions and may be half made, so they are
/// never used again.
pub const SNAPSHOT_SUFFIX: &str = "-v2";
/// [`snapshot_dir`] under an explicit data folder (`--home`).
pub fn snapshot_dir_in(data: &std::path::Path, review: i64, rev: &str) -> PathBuf {
    data.join("snapshots").join(format!(
        "{review}-{}{SNAPSHOT_SUFFIX}",
        rev[..rev.len().min(12)].replace('/', "_")
    ))
}
pub fn db_path() -> String {
    std::env::var("PERUSAL_DB")
        .unwrap_or_else(|_| data_dir().join("perusal.sqlite").display().to_string())
}

fn write_config(path: PathBuf, text: String) -> Result<()> {
    std::fs::create_dir_all(config_dir()).map_err(|e| Error::Internal(e.to_string()))?;
    std::fs::write(&path, text)
        .map_err(|e| Error::Internal(format!("cannot write {}: {e}", path.display())))
}

/// The effective keymap (defaults, vim preset, keymap.toml overrides). A broken file falls back to the defaults and says why.
pub fn load_keymap(vim: bool) -> (std::collections::BTreeMap<String, String>, Option<String>) {
    let txt = std::fs::read_to_string(keymap_path()).unwrap_or_default();
    match perusal_app::keymap::load(&txt, vim) {
        Ok(m) => (m, None),
        Err(e) => (
            perusal_app::keymap::load("", vim)
                .unwrap_or_else(|_| perusal_app::keymap::default_map()),
            Some(format!("keymap.toml ignored: {e}")),
        ),
    }
}
/// Writes the overrides of `map` (keys differing from the defaults) to keymap.toml; no overrides removes the file.
pub fn save_keymap(map: &std::collections::BTreeMap<String, String>, vim: bool) -> Result<()> {
    let text = perusal_app::keymap::overrides_toml(map, vim);
    if text.is_empty() {
        let _ = std::fs::remove_file(keymap_path());
        return Ok(());
    }
    write_config(keymap_path(), text)
}

/// Prompt templates with the user's overrides. Creates the folder and missing default files once per run.
pub fn prompts() -> perusal_agents::Prompts {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| perusal_agents::ensure_prompt_files(&prompts_dir()));
    perusal_agents::Prompts::new(prompts_dir())
}

/// My reviews filters, remembered globally.
pub fn load_mine_state() -> perusal_app::mine::Saved {
    std::fs::read_to_string(config_dir().join("ui_state.toml"))
        .map(|s| perusal_app::mine::Saved::from_toml(&s))
        .unwrap_or_default()
}
pub fn save_mine_state(s: &perusal_app::mine::Saved) {
    let _ = write_config(config_dir().join("ui_state.toml"), s.to_toml());
}

/// Settings from settings.toml; a missing or unreadable file gives the defaults.
pub fn load_settings() -> perusal_app::settings::Settings {
    std::fs::read_to_string(settings_path())
        .map(|s| perusal_app::settings::Settings::from_toml(&s))
        .unwrap_or_default()
}
/// Writes settings.toml, reporting a failure.
pub fn try_save_settings(s: &perusal_app::settings::Settings) -> Result<()> {
    write_config(settings_path(), s.to_toml())
}
/// Like `try_save_settings` but best effort (the desktop app saves on every change and never blocks on it).
pub fn save_settings(s: &perusal_app::settings::Settings) {
    let _ = try_save_settings(s);
}

/// Presets from presets.toml; a missing or broken file gives none. For reading only: use `try_load_presets` to tell the user why.
pub fn load_presets() -> perusal_core::presets::Presets {
    try_load_presets().unwrap_or_default()
}
/// Presets from presets.toml: a missing file is empty, a file that does not parse is `invalid_input`.
pub fn try_load_presets() -> Result<perusal_core::presets::Presets> {
    let path = presets_path();
    match std::fs::read_to_string(&path) {
        Ok(s) => perusal_core::presets::Presets::from_toml(&s)
            .map_err(|e| Error::InvalidInput(format!("{} does not parse: {e}", path.display()))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Default::default()),
        Err(e) => Err(Error::Internal(format!(
            "cannot read {}: {e}",
            path.display()
        ))),
    }
}
/// The only way presets.toml is written: reads it again, applies `change` and writes the result, holding a lock so that the
/// app and the CLI cannot undo each other. A file that cannot be read is an error and is left as it is. Returns the presets
/// as written and what `change` returned.
pub fn update_presets<T>(
    change: impl FnOnce(&mut perusal_core::presets::Presets) -> T,
) -> Result<(perusal_core::presets::Presets, T)> {
    let dir = config_dir();
    let failed = |e: std::io::Error| Error::Internal(format!("cannot lock presets.toml: {e}"));
    std::fs::create_dir_all(&dir).map_err(failed)?;
    let lock = std::fs::File::create(dir.join("presets.lock")).map_err(failed)?;
    lock.lock().map_err(failed)?;
    let mut presets = try_load_presets()?;
    let out = change(&mut presets);
    let path = presets_path();
    replace_file(&path, &presets.to_toml())
        .map_err(|e| Error::Internal(format!("cannot write {}: {e}", path.display())))?;
    Ok((presets, out))
}
/// Writes through a temporary file, so a reader never sees half a file. A symlinked file stays a symlink.
fn replace_file(path: &std::path::Path, text: &str) -> std::io::Result<()> {
    let target = match std::fs::canonicalize(path) {
        Ok(t) => t,
        // a link to a file that is not there yet: write through it
        Err(_) if path.is_symlink() => return std::fs::write(path, text),
        Err(_) => path.to_path_buf(),
    };
    let tmp = target.with_extension("toml.tmp");
    std::fs::write(&tmp, text)?;
    if let Ok(m) = std::fs::metadata(&target) {
        std::fs::set_permissions(&tmp, m.permissions())?;
    }
    std::fs::rename(&tmp, &target)
}

pub fn token_store() -> KeyringStore {
    KeyringStore::detect(FileStore {
        dir: config_dir().join("tokens"),
    })
}
/// The token for `host`: the token store first, then `PERUSAL_TOKEN`.
pub fn token_for(host: &str) -> Option<String> {
    token_store().get(host).or_else(|| {
        std::env::var("PERUSAL_TOKEN")
            .ok()
            .filter(|t| !t.is_empty())
    })
}
