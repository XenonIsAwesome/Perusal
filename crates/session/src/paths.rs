//! Where things live on disk, plus the settings, presets, keymap and token loaders.
use crate::{Error, Result};
use perusal_app::settings::Settings;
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

/// The effective keymap (defaults, vim preset, keymap.toml overrides). A file that does not load gives the defaults and why.
/// For reading only: `keys::update` is the way to change it.
pub fn load_keymap(vim: bool) -> (std::collections::BTreeMap<String, String>, Option<String>) {
    match crate::keys::load(vim) {
        Ok(m) => (m, None),
        Err(e) => (crate::keys::base(vim), Some(e.to_string())),
    }
}

/// Prompt templates with the user's overrides. Creates the folder and missing default files once per run.
pub fn prompts() -> perusal_agents::Prompts {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| perusal_agents::ensure_prompt_files(&prompts_dir()));
    perusal_agents::Prompts::new(prompts_dir())
}

/// My reviews filters, remembered globally. A missing or broken file gives the defaults.
pub fn load_mine_state() -> perusal_app::mine::Saved {
    read_mine_state().map(|(_, s)| s).unwrap_or_default()
}
/// The text of ui_state.toml (empty when missing) and the filters in it.
fn read_mine_state() -> Result<(String, perusal_app::mine::Saved)> {
    let path = config_dir().join("ui_state.toml");
    let text = match std::fs::read_to_string(&path) {
        Ok(s) => s,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(cannot_read(&path, e)),
    };
    let saved = perusal_app::mine::Saved::parse(&text).map_err(|e| {
        Error::InvalidInput(format!(
            "{} does not parse ({}), so it was not changed: fix or delete it",
            path.display(),
            e.message()
        ))
    })?;
    Ok((text, saved))
}
/// The only way ui_state.toml is written: applies the filters that differ between `seen` (what the window showed before) and
/// `shown` onto what is on disk now, keeping its comments and unknown keys. A file that does not parse is an error and is left as it is.
pub fn save_mine_changes(
    seen: &perusal_app::mine::Saved,
    shown: &perusal_app::mine::Saved,
) -> Result<()> {
    let _lock = lock_config("ui_state")?;
    let (text, disk) = read_mine_state()?;
    let now = disk.clone().with_changes(seen, shown);
    if now != disk {
        write_locked(
            &config_dir().join("ui_state.toml"),
            &now.to_toml_over(&disk, &text),
        )?;
    }
    Ok(())
}

/// Settings from settings.toml; a missing or broken file gives the defaults. For reading only: use `try_load_settings` to tell the
/// user why.
pub fn load_settings() -> Settings {
    try_load_settings().unwrap_or_else(|_| Settings::from_toml(""))
}
/// Settings from settings.toml: a missing file is the defaults, a file that does not load is `invalid_input`.
pub fn try_load_settings() -> Result<Settings> {
    read_settings().map(|(_, s)| s)
}
/// The text of settings.toml (empty when missing) and the settings in it.
fn read_settings() -> Result<(String, Settings)> {
    let path = settings_path();
    let text = match std::fs::read_to_string(&path) {
        Ok(s) => s,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(cannot_read(&path, e)),
    };
    let settings = Settings::parse(&text).map_err(|e| {
        Error::InvalidInput(format!(
            "{} does not load ({}), so the app is using the defaults and the file was not changed: fix or delete it",
            path.display(),
            e.message()
        ))
    })?;
    Ok((text, settings))
}
/// The only way settings.toml is written: reads it again, applies `change` and writes the result, holding a lock so that the
/// app and the CLI cannot undo each other. Nothing is written when the file does not load, when `change` fails or when it
/// changes nothing. Comments and keys this build does not know are kept. Returns the settings as they now are and what `change` returned.
pub fn update_settings<T>(
    change: impl FnOnce(&mut Settings) -> Result<T>,
) -> Result<(Settings, T)> {
    let _lock = lock_config("settings")?;
    let (text, before) = read_settings()?;
    let mut settings = before.clone();
    let out = change(&mut settings)?;
    if settings != before {
        write_locked(&settings_path(), &settings.to_toml_over(&before, &text))?;
    }
    Ok((settings, out))
}
/// The desktop app's save: applies what changed from `saved` (the file as the caller last saw it) to `shown` (the copy on
/// screen) onto what is on disk now, then makes both match the file. On an error nothing is written and both are left alone,
/// so the next save still carries the change.
pub fn save_settings_changes(saved: &mut Settings, shown: &mut Settings) -> Result<()> {
    let (now, ()) = update_settings(|disk| {
        *disk = Settings::merged(saved, shown, disk);
        Ok(())
    })?;
    *saved = now.clone();
    *shown = now;
    Ok(())
}

/// Holds `<name>.lock` in the config folder until dropped, so that writers of `<name>.toml` take turns.
pub(crate) fn lock_config(name: &str) -> Result<std::fs::File> {
    let dir = config_dir();
    let failed = |e: std::io::Error| Error::Internal(format!("cannot lock {name}.toml: {e}"));
    std::fs::create_dir_all(&dir).map_err(failed)?;
    let lock = std::fs::File::create(dir.join(format!("{name}.lock"))).map_err(failed)?;
    lock.lock().map_err(failed)?;
    Ok(lock)
}
fn cannot_read(path: &std::path::Path, e: std::io::Error) -> Error {
    Error::Internal(format!("cannot read {}: {e}", path.display()))
}
pub(crate) fn write_locked(path: &std::path::Path, text: &str) -> Result<()> {
    replace_file(path, text)
        .map_err(|e| Error::Internal(format!("cannot write {}: {e}", path.display())))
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
        Err(e) => Err(cannot_read(&path, e)),
    }
}
/// The only way presets.toml is written: reads it again, applies `change` and writes the result, holding a lock so that the
/// app and the CLI cannot undo each other. A file that cannot be read is an error and is left as it is. Returns the presets
/// as written and what `change` returned.
pub fn update_presets<T>(
    change: impl FnOnce(&mut perusal_core::presets::Presets) -> T,
) -> Result<(perusal_core::presets::Presets, T)> {
    let _lock = lock_config("presets")?;
    let mut presets = try_load_presets()?;
    // the file as written, so that comments and keys this build does not know survive the save
    let text = std::fs::read_to_string(presets_path()).unwrap_or_default();
    let on_disk: perusal_core::presets::Presets = toml::from_str(&text).unwrap_or_default();
    let out = change(&mut presets);
    let written = perusal_app::settings::patch_toml(&text, &on_disk, &presets)
        .unwrap_or_else(|| presets.to_toml());
    write_locked(&presets_path(), &written)?;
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
