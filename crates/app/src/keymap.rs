//! Keymap with defaults, user overrides, vim preset and a fuzzy command palette.
use std::collections::BTreeMap;
use toml_edit::{DocumentMut, Item, Table, TableLike};

/// (action, default key, label). The single source for the defaults, the `?` overlay and the command palette.
pub const ACTIONS: &[(&str, &str, &str)] = &[
    ("next_file", "n", "Next file in the filtered order"),
    ("prev_file", "p", "Previous file"),
    (
        "toggle_viewed",
        "v",
        "Mark the current batch viewed / not viewed",
    ),
    ("next_batch", "Enter", "Next batch"),
    ("prev_batch", "Backspace", "Back to the previous batch"),
    ("comment", "c", "Comment on the selected lines"),
    ("ask_ai", "a", "Ask AI about the selection"),
    ("focus_filter", "/", "Focus the filter box"),
    ("toggle_grouping", "g", "Toggle grouping of related files"),
    ("toggle_tree", "t", "Files panel: tree / list"),
    ("toggle_split", "u", "Unified / split diff"),
    ("toggle_markdown", "m", "Markdown rendered / source"),
    (
        "toggle_panes",
        "w",
        "Batched files in split panes / one column",
    ),
    ("fullscreen", "F11", "Diff viewer full screen"),
    ("clear_scope", "x", "Clear the commit scope"),
    ("overview", "o", "Switch between the overview and the code"),
    ("refresh", "r", "Refresh commits, files, CI and comments"),
    ("finish", "f", "Finish review"),
    ("settings", "s", "Open settings"),
    ("palette", "Ctrl+p", "Command palette"),
    ("quick_open", "Ctrl+Shift+p", "Go to file…"),
    ("help", "?", "Show keyboard shortcuts"),
    ("next_tab", "Ctrl+Tab", "Next tab"),
];

/// What the Settings window says about keymap.toml. Its example has to load.
pub const FILE_HINT: &str = "Edit [keys] overrides, for example comment = \"z\"";

pub fn default_map() -> BTreeMap<String, String> {
    ACTIONS
        .iter()
        .map(|(a, k, _)| (a.to_string(), k.to_string()))
        .collect()
}

/// Label for an action id (falls back to the id).
pub fn label(action: &str) -> &str {
    ACTIONS
        .iter()
        .find(|(a, _, _)| *a == action)
        .map(|(_, _, l)| *l)
        .unwrap_or(action)
}

/// Canonical spelling of a key press: `Ctrl+`/`Alt+` prefixes, the typed character for printable keys (so `?` is `?`), otherwise the key name.
pub fn press_name(ctrl: bool, alt: bool, shift: bool, key: &str, typed: Option<&str>) -> String {
    let base = match typed {
        Some(t)
            if !ctrl && !alt && t.chars().count() == 1 && !t.chars().all(char::is_whitespace) =>
        {
            t.to_string()
        }
        _ => key.to_string(),
    };
    // Shift is part of the name only with Ctrl/Alt (alone it already changed the typed character)
    format!(
        "{}{}{}{base}",
        if ctrl { "Ctrl+" } else { "" },
        if alt { "Alt+" } else { "" },
        if shift && (ctrl || alt) { "Shift+" } else { "" }
    )
}

/// Whether two key names are the same key. Single characters are case sensitive (`n` and `N` are different presses); names such
/// as `Enter` or `Ctrl+P` are not. Every comparison of keys (dispatch, rebinding, loading) goes through this.
pub fn same_key(a: &str, b: &str) -> bool {
    if a.chars().count() == 1 {
        a == b
    } else {
        a.eq_ignore_ascii_case(b)
    }
}

/// Keys the app handles itself, so they cannot be bound: `Ctrl+Tab` switches tabs, `Ctrl+f` finds, `Ctrl+q` and `Ctrl+w` quit and
/// close, `Ctrl` with `=`, `+`, `-`, `0` zooms, `f5` refreshes and `escape` backs out. The window takes these before the keymap,
/// whatever other modifiers are held.
pub fn is_reserved(key: &str) -> bool {
    let (mut ctrl, mut rest) = (false, key);
    while let Some(m) = ["ctrl+", "alt+", "shift+"].iter().find(|m| {
        rest.len() > m.len()
            && rest
                .get(..m.len())
                .is_some_and(|x| x.eq_ignore_ascii_case(m))
    }) {
        ctrl |= *m == "ctrl+";
        rest = &rest[m.len()..];
    }
    let is = |k: &str| rest.eq_ignore_ascii_case(k);
    is("escape")
        || is("f5")
        || (ctrl
            && ["f", "q", "w", "tab", "=", "+", "-", "0"]
                .iter()
                .any(|k| is(k)))
}

/// The action other than `action` that already has `key`, if any: what a rebind is refused for.
pub fn conflict<'a>(m: &'a BTreeMap<String, String>, action: &str, key: &str) -> Option<&'a str> {
    m.iter()
        .find(|(o, v)| o.as_str() != action && same_key(v, key))
        .map(|(o, _)| o.as_str())
}

/// `text` (the keymap.toml that gave `before`) with the keys that differ in `after` written into its `[keys]`; a key back on its
/// default is removed. Comments, other lines and anything this build does not know stay. Empty when nothing is left to keep.
pub fn overrides_toml_over(
    before: &BTreeMap<String, String>,
    after: &BTreeMap<String, String>,
    vim: bool,
    text: &str,
) -> String {
    let base = load("", vim).unwrap_or_else(|_| default_map());
    edit_keys(text, |keys| {
        for (a, k) in after {
            if before.get(a) == Some(k) {
                continue;
            }
            if base.get(a) == Some(k) {
                keys.remove(a);
                continue;
            }
            match keys.get_mut(a).and_then(Item::as_value_mut) {
                Some(v) => {
                    let decor = v.decor().clone();
                    *v = k.as_str().into();
                    *v.decor_mut() = decor;
                }
                None => {
                    keys.insert(a, toml_edit::value(k.as_str()));
                }
            }
        }
    })
}

/// `text` without any key override (what Reset all leaves). Empty when nothing else is in it, or when it is not TOML.
pub fn without_overrides(text: &str) -> String {
    edit_keys(text, |keys| {
        let all: Vec<String> = keys.iter().map(|(k, _)| k.to_string()).collect();
        for k in all {
            keys.remove(&k);
        }
    })
}

fn edit_keys(text: &str, edit: impl FnOnce(&mut dyn TableLike)) -> String {
    let mut doc: DocumentMut = text.parse().unwrap_or_default();
    let keys = doc
        .as_table_mut()
        .entry("keys")
        .or_insert(Item::Table(Table::new()));
    if keys.as_table_like().is_none() {
        *keys = Item::Table(Table::new());
    }
    if let Some(t) = keys.as_table_like_mut() {
        edit(t);
    }
    let out = doc.to_string();
    if matches!(out.trim(), "" | "[keys]" | "keys = {}") {
        String::new()
    } else {
        out
    }
}

/// A key as it is shown: `Ctrl+p` is `Ctrl+P`; a plain character stays as typed, because `n` and `N` differ.
pub fn show(key: &str) -> String {
    match key.rsplit_once('+') {
        Some((pre, last)) if last.chars().count() == 1 && !pre.is_empty() => {
            format!("{pre}+{}", last.to_uppercase())
        }
        _ => key.to_string(),
    }
}

/// The shortcuts in the review screen's footer, as `(keys, what they do)`.
pub fn footer(m: &BTreeMap<String, String>, ai: bool) -> Vec<(String, &'static str)> {
    let key = |a: &str| m.get(a).map(|k| show(k)).unwrap_or_default();
    let mut v = vec![(
        format!("{} / {}", key("next_file"), key("prev_file")),
        "file",
    )];
    v.extend(
        [
            ("toggle_viewed", "viewed"),
            ("next_batch", "next"),
            ("focus_filter", "filter"),
            ("comment", "comment"),
            ("ask_ai", "ask AI"),
            ("finish", "finish"),
            ("toggle_split", "split"),
            ("toggle_markdown", "markdown"),
            ("toggle_tree", "tree"),
            ("toggle_grouping", "group"),
            ("overview", "overview"),
            ("settings", "settings"),
        ]
        .into_iter()
        .filter(|(a, _)| *a != "ask_ai" || ai)
        .map(|(a, l)| (key(a), l)),
    );
    v.push(("Esc".to_string(), "home"));
    v
}

/// A tooltip: `label` followed by the key that runs `action` now.
pub fn hint(m: &BTreeMap<String, String>, label: &str, action: &str) -> String {
    match m.get(action) {
        Some(k) if !k.is_empty() => format!("{label} ({})", show(k)),
        _ => label.to_string(),
    }
}

/// Indices of `paths` matching `query`, best first: file-name substring, then path substring, then a loose subsequence.
pub fn fuzzy_files(paths: &[&str], query: &str) -> Vec<usize> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return (0..paths.len()).collect();
    }
    let qc: Vec<char> = q.chars().filter(|c| !c.is_whitespace()).collect();
    let mut hits: Vec<(u8, usize, usize)> = paths
        .iter()
        .enumerate()
        .filter_map(|(i, p)| {
            let lp = p.to_lowercase();
            let name = lp.rsplit('/').next().unwrap_or(&lp);
            let rank = if name.contains(&q) {
                0
            } else if lp.contains(&q) {
                1
            } else {
                let mut it = lp.chars();
                if qc.iter().all(|x| it.any(|y| y == *x)) {
                    2
                } else {
                    return None;
                }
            };
            Some((rank, p.len(), i))
        })
        .collect();
    hits.sort();
    hits.into_iter().map(|h| h.2).collect()
}

/// Applies `[keys]` overrides from keymap.toml text. Errors on unknown actions or duplicate keys.
pub fn load(user_toml: &str, vim: bool) -> Result<BTreeMap<String, String>, String> {
    let mut m = default_map();
    if vim {
        for (a, k) in [("next_file", "j"), ("prev_file", "k")] {
            m.insert(a.into(), k.into());
        }
    }
    let t: toml::Table = user_toml
        .parse()
        .map_err(|e: toml::de::Error| e.to_string())?;
    if let Some(k) = t.get("keys").and_then(|v| v.as_table()) {
        for (a, v) in k {
            if !m.contains_key(a) {
                return Err(format!("unknown action '{a}'"));
            }
            m.insert(
                a.clone(),
                v.as_str()
                    .ok_or(format!("key for '{a}' must be a string"))?
                    .to_string(),
            );
        }
    }
    let mut seen: Vec<(&String, &String)> = vec![];
    for (a, k) in &m {
        if let Some((o, _)) = seen.iter().find(|(_, x)| same_key(x, k)) {
            return Err(format!("key '{k}' is bound to both '{o}' and '{a}'"));
        }
        seen.push((a, k));
    }
    Ok(m)
}

pub fn action_for<'a>(m: &'a BTreeMap<String, String>, key: &str) -> Option<&'a str> {
    m.iter()
        .find(|(_, k)| *k == key)
        .or_else(|| m.iter().find(|(_, k)| same_key(k, key)))
        .map(|(a, _)| a.as_str())
}

/// Subsequence fuzzy match, best (shortest) first.
pub fn palette<'a>(commands: &[&'a str], query: &str) -> Vec<&'a str> {
    let q: Vec<char> = query.to_lowercase().chars().collect();
    let mut hits: Vec<&str> = commands
        .iter()
        .copied()
        .filter(|c| {
            let mut it = c.to_lowercase().chars().collect::<Vec<_>>().into_iter();
            q.iter().all(|x| it.any(|y| y == *x))
        })
        .collect();
    hits.sort_by_key(|c| c.len());
    hits
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn overrides_conflicts_vim() {
        let m = load("[keys]\ncomment = \"z\"\n", false).unwrap();
        assert_eq!(action_for(&m, "z"), Some("comment"));
        assert_eq!(action_for(&m, "c"), None);
        assert!(load("[keys]\ncomment = \"v\"\n", false)
            .unwrap_err()
            .contains("bound to both"));
        assert!(load("[keys]\nbogus = \"z\"\n", false)
            .unwrap_err()
            .contains("unknown action"));
        assert_eq!(load("", true).unwrap()["next_file"], "j");
    }
    #[test]
    fn press_names() {
        assert_eq!(press_name(false, false, true, "/", Some("?")), "?");
        assert_eq!(press_name(true, false, false, "p", Some("p")), "Ctrl+p");
        assert_eq!(press_name(false, false, false, "enter", None), "enter");
        let m = default_map();
        assert_eq!(action_for(&m, "enter"), Some("next_batch"));
        assert_eq!(action_for(&m, "?"), Some("help"));
        assert_eq!(action_for(&m, "Ctrl+p"), Some("palette"));
        assert_eq!(action_for(&m, "N"), None);
    }
    #[test]
    fn shift_and_files_and_overrides() {
        assert_eq!(
            press_name(true, false, true, "p", Some("P")),
            "Ctrl+Shift+p"
        );
        assert_eq!(
            action_for(&default_map(), "Ctrl+Shift+p"),
            Some("quick_open")
        );
        assert!(is_reserved("ctrl+f") && !is_reserved("Ctrl+p"));
        let paths = [
            "src/deep/render.rs",
            "src/main.rs",
            "README.md",
            "docs/main_notes.md",
        ];
        assert_eq!(fuzzy_files(&paths, "main"), vec![1, 3]); // file name hits first, shorter first
        assert_eq!(fuzzy_files(&paths, "deep"), vec![0]);
        assert_eq!(fuzzy_files(&paths, "srm"), vec![1]);
        assert!(fuzzy_files(&paths, "zzz").is_empty());
        let mut m = default_map();
        assert_eq!(overrides_toml_over(&default_map(), &m, false, ""), "");
        m.insert("comment".into(), "z".into());
        let t = overrides_toml_over(&default_map(), &m, false, "");
        assert_eq!(t, "[keys]\ncomment = \"z\"\n");
        assert_eq!(load(&t, false).unwrap()["comment"], "z");
        assert_eq!(overrides_toml_over(&m, &default_map(), false, &t), "");
    }
    #[test]
    fn hints_follow_the_keymap() {
        let mut vim = load("[keys]\ncomment = \"C\"\n", true).unwrap();
        let f = footer(&vim, false);
        assert_eq!(
            (
                f[0].0.as_str(),
                f.iter().find(|x| x.1 == "comment").unwrap().0.as_str(),
                f.iter().any(|x| x.1 == "ask AI")
            ),
            ("j / k", "C", false)
        );
        vim.clear();
        assert_eq!(footer(&vim, true).last().unwrap().0, "Esc");
        let mut m = default_map();
        assert_eq!(hint(&m, "Refresh", "refresh"), "Refresh (r)");
        assert_eq!(hint(&m, "Go", "quick_open"), "Go (Ctrl+Shift+P)");
        m.insert("settings".into(), "S".into());
        assert_eq!(hint(&m, "Settings", "settings"), "Settings (S)");
        assert_eq!(hint(&m, "X", "bogus"), "X");
    }
    #[test]
    fn single_characters_are_case_sensitive_when_rebinding_and_loading() {
        // PER-69: dispatch tells `n` and `N` apart, so rebinding must too
        let m = default_map();
        assert_eq!(conflict(&m, "comment", "N"), None);
        assert_eq!(conflict(&m, "comment", "n"), Some("next_file"));
        assert_eq!(
            conflict(&m, "comment", "enter"),
            Some("next_batch"),
            "names are not case sensitive"
        );
        let m = load("[keys]\ncomment = \"N\"\n", false).unwrap();
        assert_eq!(
            (action_for(&m, "N"), action_for(&m, "n")),
            (Some("comment"), Some("next_file"))
        );
    }
    #[test]
    fn a_name_bound_twice_in_two_spellings_does_not_load() {
        assert!(load("[keys]\ncomment = \"enter\"\n", false)
            .unwrap_err()
            .contains("bound to both"));
        assert!(load("[keys]\ncomment = \"ctrl+P\"\n", false)
            .unwrap_err()
            .contains("bound to both"));
    }
    #[test]
    fn keys_the_window_takes_first_are_reserved_with_any_modifier() {
        for k in [
            "Ctrl+Shift+f",
            "Ctrl+Alt+w",
            "Ctrl+Shift+q",
            "Ctrl+Alt+=",
            "Ctrl+f5",
            "Alt+escape",
            "Ctrl+Shift+tab",
        ] {
            assert!(is_reserved(k), "{k}");
        }
        for k in ["f", "Alt+f", "Ctrl+p", "Ctrl+Shift+p", "-", "Alt+-"] {
            assert!(!is_reserved(k), "{k}");
        }
    }
    #[test]
    fn the_example_loads() {
        let line = FILE_HINT.split_once("for example ").unwrap().1;
        for vim in [false, true] {
            assert!(load(&format!("[keys]\n{line}\n"), vim).is_ok());
        }
    }
    #[test]
    fn defaults_have_no_conflicts() {
        assert!(load("", false).is_ok());
        assert!(load("", true).is_ok());
    }
    #[test]
    fn fuzzy() {
        let c = ["toggle_viewed", "next_batch", "next_tab"];
        assert_eq!(palette(&c, "ntb"), vec!["next_tab", "next_batch"]);
        assert_eq!(palette(&c, "tv"), vec!["toggle_viewed"]);
        assert!(palette(&c, "zzz").is_empty());
    }
}
