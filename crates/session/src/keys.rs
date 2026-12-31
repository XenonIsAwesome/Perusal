//! The keymap as `keys` sees it: the same `keymap.toml` and the same rules as the Keyboard tab of the app.
use crate::paths::{lock_config, write_locked};
use crate::{keymap_path, Error, Result};
use perusal_app::keymap::{self, ACTIONS};
use std::collections::BTreeMap;

/// Handled by the window itself, never through the keymap.
const FIXED_ACTIONS: [&str; 1] = ["next_tab"];
/// Key names (besides single characters and f1 to f24) the window reports, as they are spelled in the file.
const NAMED: [&str; 13] = [
    "Enter",
    "Backspace",
    "Tab",
    "Space",
    "Delete",
    "Insert",
    "Home",
    "End",
    "PageUp",
    "PageDown",
    "Up",
    "Down",
    "Left",
];

fn bad(msg: impl Into<String>) -> Error {
    Error::InvalidInput(msg.into())
}

/// The keymap in effect. A keymap.toml the app would ignore is an error here, so it is never overwritten.
pub fn load(vim: bool) -> Result<BTreeMap<String, String>> {
    parse(&read()?, vim)
}

/// The text of keymap.toml, empty when missing.
fn read() -> Result<String> {
    match std::fs::read_to_string(keymap_path()) {
        Ok(t) => Ok(t),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(Error::Internal(e.to_string())),
    }
}

fn parse(text: &str, vim: bool) -> Result<BTreeMap<String, String>> {
    keymap::load(text, vim).map_err(|e| {
        bad(format!(
            "{} does not load ({e}), so the app is using the defaults: fix it, or run `perusal-cli keys reset`",
            keymap_path().display()
        ))
    })
}

/// The keymap without any override.
pub fn base(vim: bool) -> BTreeMap<String, String> {
    keymap::load("", vim).unwrap_or_else(|_| keymap::default_map())
}

/// The spelling the window produces for `key`: `ctrl+shift+P` is `Ctrl+Shift+p`, `enter` is `Enter`.
pub fn canonical(key: &str) -> Result<String> {
    let (mut ctrl, mut alt, mut shift) = (false, false, false);
    let mut rest = key;
    loop {
        let lower = rest.to_ascii_lowercase();
        let strip = |p: &str| (lower.starts_with(p) && rest.len() > p.len()).then_some(p.len());
        if let Some(n) = strip("ctrl+") {
            (ctrl, rest) = (true, &rest[n..]);
        } else if let Some(n) = strip("alt+") {
            (alt, rest) = (true, &rest[n..]);
        } else if let Some(n) = strip("shift+") {
            (shift, rest) = (true, &rest[n..]);
        } else {
            break;
        }
    }
    let modified = ctrl || alt;
    let lower = rest.to_ascii_lowercase();
    let single = rest.chars().count() == 1 && !rest.chars().all(char::is_whitespace);
    let function = lower
        .strip_prefix('f')
        .and_then(|n| n.parse::<u8>().ok())
        .filter(|n| (1..=24).contains(n));
    let base = if single {
        if modified {
            rest.to_lowercase()
        } else {
            rest.to_string()
        }
    } else if let Some(n) = function {
        format!("F{n}")
    } else if lower == "escape" {
        "escape".into()
    } else if let Some(n) = NAMED
        .iter()
        .chain(["Right"].iter())
        .find(|n| n.eq_ignore_ascii_case(rest))
    {
        n.to_string()
    } else {
        return Err(bad(format!(
            "'{key}' is not a key: use a character, F1-F24 or a name such as Enter, Space or PageDown, with Ctrl+, Alt+ or Shift+"
        )));
    };
    if shift && !modified {
        return Err(bad(format!(
            "'{key}' never happens: Shift alone is not part of a key name (type the character it produces, for example '?' or 'A')"
        )));
    }
    Ok(format!(
        "{}{}{}{base}",
        if ctrl { "Ctrl+" } else { "" },
        if alt { "Alt+" } else { "" },
        if shift { "Shift+" } else { "" }
    ))
}

pub fn check_action(action: &str) -> Result<()> {
    if FIXED_ACTIONS.contains(&action) {
        return Err(bad(format!(
            "{action} is handled by the app itself and cannot be rebound"
        )));
    }
    if ACTIONS.iter().any(|a| a.0 == action) {
        return Ok(());
    }
    Err(bad(format!(
        "unknown action '{action}': `perusal-cli keys list` shows them"
    )))
}

fn check_free(map: &BTreeMap<String, String>, action: &str, key: &str) -> Result<()> {
    if let Some(other) = keymap::conflict(map, action, key) {
        return Err(bad(format!(
            "key '{key}' is already used by {other} ({}): rebind that one first",
            keymap::label(other)
        )));
    }
    Ok(())
}

/// Binds `key` to `action` in `map`. Returns the canonical spelling.
pub fn bind(map: &mut BTreeMap<String, String>, action: &str, key: &str) -> Result<String> {
    check_action(action)?;
    let key = canonical(key)?;
    if keymap::is_reserved(&key) {
        return Err(bad(format!(
            "key '{key}' is used by the app itself and cannot be bound"
        )));
    }
    check_free(map, action, &key)?;
    map.insert(action.into(), key.clone());
    Ok(key)
}

/// Puts `action` back on its default. Returns that key.
pub fn restore(map: &mut BTreeMap<String, String>, action: &str, vim: bool) -> Result<String> {
    check_action(action)?;
    let key = base(vim)[action].clone();
    check_free(map, action, &key)?;
    map.insert(action.into(), key.clone());
    Ok(key)
}

/// Puts `key`, a name the window produced, on `action`, spelled as [`canonical`] spells it (the window reports `enter`, the file
/// says `Enter`). A key `canonical` does not know is kept as the window named it.
pub fn assign(map: &mut BTreeMap<String, String>, action: &str, key: &str) -> Result<()> {
    let key = canonical(key).unwrap_or_else(|_| key.into());
    check_free(map, action, &key)?;
    map.insert(action.into(), key);
    Ok(())
}

/// The only way keys are changed: reads keymap.toml again, applies `change` and writes what changed into it (a file with nothing
/// left in it is removed), holding a lock so that the app and the CLI cannot undo each other. Comments and unknown keys stay. A
/// file that does not load is an error and is left as it is. Returns the keymap as it now is and what `change` returned.
pub fn update<T>(
    vim: bool,
    change: impl FnOnce(&mut BTreeMap<String, String>) -> Result<T>,
) -> Result<(BTreeMap<String, String>, T)> {
    let _lock = lock_config("keymap")?;
    let text = read()?;
    let before = parse(&text, vim)?;
    let mut map = before.clone();
    let out = change(&mut map)?;
    if map != before {
        save(&keymap::overrides_toml_over(&before, &map, vim, &text))?;
    }
    Ok((map, out))
}

/// Writes keymap.toml, or removes it when there is nothing to put in it.
fn save(text: &str) -> Result<()> {
    if text.is_empty() {
        remove()
    } else {
        write_locked(&keymap_path(), text)
    }
}

/// The app's Reset all: removes every override, unless the file does not load. Returns the keymap without overrides.
pub fn reset(vim: bool) -> Result<BTreeMap<String, String>> {
    let _lock = lock_config("keymap")?;
    let text = read()?;
    parse(&text, vim)?;
    if !text.is_empty() {
        save(&keymap::without_overrides(&text))?;
    }
    Ok(base(vim))
}

/// `perusal-cli keys reset`, asked for by name: removes every override, also from a file that does not load. A file that is not
/// TOML at all is removed.
pub fn reset_all() -> Result<()> {
    let _lock = lock_config("keymap")?;
    match read() {
        Ok(text) if text.is_empty() => Ok(()),
        Ok(text) => save(&keymap::without_overrides(&text)),
        Err(_) => remove(),
    }
}

fn remove() -> Result<()> {
    match std::fs::remove_file(keymap_path()) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(Error::Internal(e.to_string())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spellings_follow_the_window() {
        for (i, o) in [
            ("enter", "Enter"),
            ("ctrl+shift+P", "Ctrl+Shift+p"),
            ("N", "N"),
            ("?", "?"),
            ("f11", "F11"),
            ("ctrl++", "Ctrl++"),
            ("right", "Right"),
            ("Alt+Ctrl+x", "Ctrl+Alt+x"),
        ] {
            assert_eq!(canonical(i).unwrap(), o, "{i}");
        }
        for k in ["", "Shift+a", "Shift+Enter", "Hyper+x", "nonsense", "f99"] {
            assert!(canonical(k).is_err(), "{k}");
        }
        for (a, k, _) in ACTIONS {
            assert_eq!(&canonical(k).unwrap(), k, "{a}: the default is canonical");
        }
    }

    #[test]
    fn reserved_and_taken_keys_are_refused() {
        let mut m = keymap::default_map();
        for k in ["Escape", "F5", "ctrl+f", "Ctrl+=", "ctrl+shift+0"] {
            assert!(
                bind(&mut m, "comment", k)
                    .unwrap_err()
                    .to_string()
                    .contains("app itself"),
                "{k}"
            );
        }
        assert!(bind(&mut m, "comment", "v")
            .unwrap_err()
            .to_string()
            .contains("toggle_viewed"));
        assert!(bind(&mut m, "comment", "ENTER")
            .unwrap_err()
            .to_string()
            .contains("next_batch"));
        assert!(bind(&mut m, "next_tab", "z").is_err() && bind(&mut m, "bogus", "z").is_err());
        assert_eq!(bind(&mut m, "comment", "N").unwrap(), "N", "N is not n");
        assert_eq!(restore(&mut m, "comment", false).unwrap(), "c");
        bind(&mut m, "comment", "z").unwrap();
        bind(&mut m, "ask_ai", "c").unwrap();
        assert!(restore(&mut m, "comment", false).is_err());
    }
}
