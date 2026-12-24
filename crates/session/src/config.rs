//! The settings file (`settings.toml`) seen as a list of keys, for `config`, `controls` and `notify`.
//!
//! The desktop app reads and writes the same file, so a change made here is what the app shows the next time it starts.
use crate::{load_settings, settings_path, try_save_settings, Error, Result};
use perusal_app::controls::{self, CONTROLS};
use perusal_app::events::DESKTOP_EVENTS;
use perusal_app::settings::{Settings, AGENTS};
use serde_json::{Map, Value};

/// The sections of `config list`, in order.
pub const SECTIONS: [&str; 5] = ["review", "ai", "hosts", "notifications", "interface"];

/// What a value may be. `set` rejects anything else before the file is touched.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    Bool,
    Text,
    Enum(&'static [&'static str]),
    /// A built-in theme or a valid theme file in the themes folder.
    Theme,
    Int,
    Float(f64, f64),
    /// A float, or `none`.
    OptFloat(f64, f64),
    /// Comma-separated control ids (or a JSON array).
    Controls,
    /// A JSON object of event name to true/false.
    Events,
    /// A JSON object of host to OAuth client id.
    ClientIds,
    /// A JSON array of `{"host", "kind"}`.
    Hosts,
    /// A JSON array of `{"id", "label", "pattern", "enabled"}`.
    Rules,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Kind::Bool => "bool",
            Kind::Text | Kind::Theme => "string",
            Kind::Enum(_) => "enum",
            Kind::Int => "integer",
            Kind::Float(..) => "number",
            Kind::OptFloat(..) => "number|none",
            Kind::Controls => "list",
            Kind::Events | Kind::ClientIds => "object",
            Kind::Hosts | Kind::Rules => "array",
        }
    }
    /// The allowed values or range, for listings and error messages.
    pub fn choices(self) -> Vec<String> {
        match self {
            Kind::Bool => vec!["true".into(), "false".into()],
            Kind::Enum(c) => c.iter().map(|s| s.to_string()).collect(),
            Kind::Float(a, b) | Kind::OptFloat(a, b) => vec![format!("{a} to {b}")],
            _ => vec![],
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Key {
    pub name: &'static str,
    pub section: &'static str,
    pub kind: Kind,
    /// Only the window uses it: it can be read and set, but changes nothing in a terminal.
    pub gui_only: bool,
    pub doc: &'static str,
}

const fn k(
    name: &'static str,
    section: &'static str,
    kind: Kind,
    gui_only: bool,
    doc: &'static str,
) -> Key {
    Key {
        name,
        section,
        kind,
        gui_only,
        doc,
    }
}

const AGENT_NAMES: [&str; 4] = [AGENTS[0].0, AGENTS[1].0, AGENTS[2].0, AGENTS[3].0];

/// Every field of `Settings` (a test keeps this complete), grouped by section.
pub const KEYS: &[Key] = &[
    k(
        "group_related",
        "review",
        Kind::Bool,
        false,
        "Batch related files (name stems) automatically",
    ),
    k(
        "group_rules",
        "review",
        Kind::Rules,
        false,
        "File grouping rules (see also `rules`)",
    ),
    k(
        "hide_whitespace",
        "review",
        Kind::Bool,
        false,
        "Hide files whose changes are whitespace only",
    ),
    k(
        "files_tree",
        "review",
        Kind::Bool,
        false,
        "Files panel as a directory tree (also the order of batches)",
    ),
    k(
        "publish_instantly",
        "review",
        Kind::Bool,
        true,
        "Publish comments on remote reviews the moment they are added",
    ),
    k(
        "diff_mode",
        "review",
        Kind::Enum(&["unified", "split"]),
        true,
        "Default diff layout",
    ),
    k(
        "markdown",
        "review",
        Kind::Enum(&["source", "rendered"]),
        true,
        "Markdown files open as source or rendered",
    ),
    k(
        "first_view",
        "review",
        Kind::Enum(&["overview", "code"]),
        true,
        "Screen a pull/merge request review opens on",
    ),
    k(
        "batch_view",
        "review",
        Kind::Enum(&["panes", "stacked"]),
        true,
        "Batched files in split panes or one column",
    ),
    k(
        "pane_arrangement",
        "review",
        Kind::Enum(&["auto", "columns", "rows", "grid"]),
        true,
        "How split panes are arranged",
    ),
    k(
        "ai_enabled",
        "ai",
        Kind::Bool,
        true,
        "AI buttons and shortcuts in the app",
    ),
    k(
        "agent",
        "ai",
        Kind::Enum(&AGENT_NAMES),
        false,
        "Agent CLI for Ask AI and AI review",
    ),
    k(
        "agent_path",
        "ai",
        Kind::Text,
        false,
        "Full path of the agent executable (empty: find it)",
    ),
    k(
        "agent_command",
        "ai",
        Kind::Text,
        false,
        "Custom agent command; the prompt is appended",
    ),
    k(
        "model",
        "ai",
        Kind::Text,
        false,
        "Model passed to the agent (empty: its default)",
    ),
    k(
        "effort",
        "ai",
        Kind::Text,
        false,
        "Reasoning effort or variant (empty: default)",
    ),
    k(
        "agent_timeout_mins",
        "ai",
        Kind::Int,
        false,
        "Minutes before an agent run is stopped (0: no limit)",
    ),
    k(
        "ai_egg_seen",
        "ai",
        Kind::Bool,
        true,
        "Internal: the one-time note shown when AI is first switched off",
    ),
    k(
        "hosts",
        "hosts",
        Kind::Hosts,
        false,
        "Hosts you can sign in to (see also `host`)",
    ),
    k(
        "oauth_client_ids",
        "hosts",
        Kind::ClientIds,
        false,
        "OAuth app client id per host, for the device flow",
    ),
    k(
        "desktop_notifications",
        "notifications",
        Kind::Bool,
        true,
        "Master switch for desktop notifications (see also `notify`)",
    ),
    k(
        "desktop_events",
        "notifications",
        Kind::Events,
        true,
        "Per-event overrides of the master switch",
    ),
    k(
        "theme",
        "interface",
        Kind::Theme,
        true,
        "Theme: built-in or a file in the themes folder",
    ),
    k(
        "follow_os",
        "interface",
        Kind::Bool,
        true,
        "Follow the OS light/dark appearance",
    ),
    k(
        "theme_light",
        "interface",
        Kind::Theme,
        true,
        "Theme used in light mode when following the OS",
    ),
    k(
        "theme_dark",
        "interface",
        Kind::Theme,
        true,
        "Theme used in dark mode when following the OS",
    ),
    k(
        "home_tab",
        "interface",
        Kind::Enum(&["recent", "mine"]),
        true,
        "Home list selected at start",
    ),
    k(
        "onboarded",
        "interface",
        Kind::Bool,
        true,
        "First-run setup is done",
    ),
    k(
        "custom_titlebar",
        "interface",
        Kind::Bool,
        true,
        "Draw the app's own title bar",
    ),
    k(
        "commits_height",
        "interface",
        Kind::OptFloat(60.0, 700.0),
        true,
        "Height of the Commits section",
    ),
    k(
        "left_width",
        "interface",
        Kind::Float(200.0, 700.0),
        true,
        "Width of the left panel",
    ),
    k(
        "right_width",
        "interface",
        Kind::Float(220.0, 700.0),
        true,
        "Width of the right panel",
    ),
    k(
        "left_open",
        "interface",
        Kind::Bool,
        true,
        "Left panel is open",
    ),
    k(
        "right_open",
        "interface",
        Kind::Bool,
        true,
        "Right panel is open",
    ),
    k(
        "ui_font",
        "interface",
        Kind::Text,
        true,
        "UI font family (empty: built-in pick)",
    ),
    k(
        "code_font",
        "interface",
        Kind::Text,
        true,
        "Code font family (empty: built-in pick)",
    ),
    k(
        "line_height",
        "interface",
        Kind::Float(0.8, 2.0),
        true,
        "Code line height multiplier",
    ),
    k("ligatures", "interface", Kind::Bool, true, "Font ligatures"),
    k(
        "zoom_code_only",
        "interface",
        Kind::Bool,
        true,
        "Zoom scales only the diff area",
    ),
    k(
        "reduced_motion",
        "interface",
        Kind::Bool,
        true,
        "No breathing or pulsing animations",
    ),
    k(
        "vim_keys",
        "interface",
        Kind::Bool,
        true,
        "Vim-style keys preset on top of keymap.toml",
    ),
    k(
        "hidden_controls",
        "interface",
        Kind::Controls,
        true,
        "Hidden review-screen buttons (see also `controls`)",
    ),
];

fn bad(msg: impl Into<String>) -> Error {
    Error::InvalidInput(msg.into())
}

pub fn key(name: &str) -> Result<&'static Key> {
    KEYS.iter().find(|k| k.name == name).ok_or_else(|| {
        bad(format!(
            "unknown setting '{name}': `perusal-cli config list` shows every key"
        ))
    })
}

/// A missing file is fine; one that does not load as settings would be replaced by defaults on save, so it is refused.
pub fn check_file() -> Result<()> {
    let path = settings_path();
    match std::fs::read_to_string(&path) {
        Ok(text) => toml::from_str::<Settings>(&text).map(|_| ()).map_err(|e| {
            bad(format!(
                "{} does not load ({}), so the app is using the defaults and the file was not changed: fix or delete it",
                path.display(),
                e.message()
            ))
        }),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(Error::Internal(format!("cannot read {}: {e}", path.display()))),
    }
}

/// The settings, ready to be changed and saved: fails on a file that does not load.
pub fn load_for_edit() -> Result<Settings> {
    check_file()?;
    Ok(load_settings())
}

pub fn save(s: &Settings) -> Result<()> {
    try_save_settings(s)
}

/// f32 fields would otherwise print as 1.2000000476837158.
fn tidy(v: Value) -> Value {
    match v.as_f64() {
        Some(f) if v.is_f64() => serde_json::json!((f * 10_000.0).round() / 10_000.0),
        _ => v,
    }
}

fn to_map(s: &Settings) -> Result<Map<String, Value>> {
    match serde_json::to_value(s) {
        Ok(Value::Object(m)) => Ok(m),
        _ => Err(Error::Internal("cannot serialise the settings".into())),
    }
}

/// The value of `name` in `s`, as JSON.
pub fn value(s: &Settings, name: &str) -> Result<Value> {
    Ok(tidy(to_map(s)?.remove(name).unwrap_or(Value::Null)))
}

/// Puts a JSON value into one field and returns the settings the app would load back.
fn with(s: &Settings, name: &str, v: Value) -> Result<Settings> {
    let mut m = to_map(s)?;
    m.insert(name.into(), v);
    let new: Settings =
        serde_json::from_value(Value::Object(m)).map_err(|e| bad(format!("{name}: {e}")))?;
    Ok(Settings::from_toml(&new.to_toml()))
}

fn json<T: serde::de::DeserializeOwned>(name: &str, text: &str, shape: &str) -> Result<T> {
    serde_json::from_str(text).map_err(|e| bad(format!("{name} needs {shape}: {e}")))
}

fn parse_value(key: &Key, text: &str) -> Result<Value> {
    let n = key.name;
    let t = text.trim();
    let number = |min: f64, max: f64| -> Result<Value> {
        t.parse::<f64>()
            .ok()
            .filter(|f| *f >= min && *f <= max)
            .map(|f| serde_json::json!(f))
            .ok_or_else(|| {
                bad(format!(
                    "{n} must be a number from {min} to {max}, not '{text}'"
                ))
            })
    };
    Ok(match key.kind {
        Kind::Bool => match t.to_ascii_lowercase().as_str() {
            "true" | "on" | "yes" => Value::Bool(true),
            "false" | "off" | "no" => Value::Bool(false),
            _ => return Err(bad(format!("{n} must be true or false, not '{text}'"))),
        },
        Kind::Text => Value::String(text.into()),
        Kind::Enum(c) => {
            if !c.contains(&t) {
                return Err(bad(format!(
                    "{n} must be one of {}, not '{text}'",
                    c.join(", ")
                )));
            }
            Value::String(t.into())
        }
        Kind::Theme => {
            crate::themes::require_usable(t)?;
            Value::String(t.into())
        }
        Kind::Int => t
            .parse::<u32>()
            .map(|v| serde_json::json!(v))
            .map_err(|_| {
                bad(format!(
                    "{n} must be a whole number of 0 or more, not '{text}'"
                ))
            })?,
        Kind::Float(a, b) => number(a, b)?,
        Kind::OptFloat(a, b) => {
            if t.eq_ignore_ascii_case("none") {
                Value::Null
            } else {
                number(a, b)?
            }
        }
        Kind::Controls => {
            let ids: Vec<String> = if t.starts_with('[') {
                json(n, t, "a JSON array of control ids")?
            } else {
                t.split(',')
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect()
            };
            for id in &ids {
                check_control(id)?;
            }
            serde_json::json!(controls::normalize(ids))
        }
        Kind::Events => {
            let m: std::collections::BTreeMap<String, bool> =
                json(n, t, r#"a JSON object such as {"merged": false}"#)?;
            for e in m.keys() {
                check_event(e)?;
            }
            serde_json::json!(m)
        }
        Kind::ClientIds => {
            let m: std::collections::BTreeMap<String, String> =
                json(n, t, r#"a JSON object such as {"git.corp": "abc123"}"#)?;
            let mut out = std::collections::BTreeMap::new();
            for (h, id) in m {
                out.insert(crate::accounts::normalize_host(&h)?, id);
            }
            serde_json::json!(out)
        }
        Kind::Hosts => {
            let list: Vec<perusal_app::settings::HostCfg> = json(
                n,
                t,
                r#"a JSON array such as [{"host": "git.corp", "kind": "gitlab"}]"#,
            )?;
            let mut out: Vec<perusal_app::settings::HostCfg> = vec![];
            for h in list {
                let host = crate::accounts::normalize_host(&h.host)?;
                let kind = crate::accounts::kind_name(&h.kind)?;
                if let Some(d) = perusal_app::settings::default_hosts()
                    .iter()
                    .find(|d| d.host == host)
                {
                    if d.kind != kind {
                        return Err(bad(format!("{host} is always a {} host", d.kind)));
                    }
                }
                if out.iter().any(|o| o.host == host) {
                    return Err(bad(format!("{host} is listed twice")));
                }
                out.push(perusal_app::settings::HostCfg {
                    host,
                    kind: kind.into(),
                });
            }
            serde_json::json!(out)
        }
        Kind::Rules => serde_json::json!(parse_rules(t)?),
    })
}

fn parse_rules(text: &str) -> Result<Vec<perusal_diff::GroupRule>> {
    let list: Vec<perusal_diff::GroupRule> = json(
        "group_rules",
        text,
        r#"a JSON array of {"id", "label", "pattern", "enabled"}"#,
    )?;
    let builtin = perusal_diff::rules::builtin_rules();
    let mut out: Vec<perusal_diff::GroupRule> = vec![];
    for mut r in list {
        if !crate::grouping::rule_id_ok(&r.id) {
            return Err(bad(format!(
                "'{}' is not a usable rule id: use letters, digits, '-' and '_'",
                r.id
            )));
        }
        if out.iter().any(|o| o.id == r.id) {
            return Err(bad(format!("rule '{}' is listed twice", r.id)));
        }
        match builtin.iter().find(|b| b.id == r.id) {
            Some(b) if b.pattern != r.pattern => {
                return Err(bad(format!(
                    "built-in rule '{}' can only be enabled or disabled",
                    r.id
                )));
            }
            Some(_) => r.builtin = true,
            None => {
                perusal_diff::rules::validate_pattern(&r.pattern).map_err(bad)?;
                r.builtin = false;
            }
        }
        out.push(r);
    }
    Ok(out)
}

/// `s` with `name` set from the text of a command line.
pub fn set(s: &Settings, name: &str, text: &str) -> Result<Settings> {
    let key = key(name)?;
    with(s, name, parse_value(key, text)?)
}

/// `s` with `name` back at its default.
pub fn unset(s: &Settings, name: &str) -> Result<Settings> {
    key(name)?;
    with(s, name, value(&Settings::default(), name)?)
}

/// What `config reset` keeps: the hosts you sign in to (and their client ids) and that first-run setup is done.
pub const KEPT_BY_RESET: [&str; 4] = ["hosts", "oauth_client_ids", "onboarded", "ai_egg_seen"];

/// Every setting at its default, except [`KEPT_BY_RESET`].
pub fn reset(s: &Settings) -> Settings {
    Settings {
        hosts: s.hosts.clone(),
        oauth_client_ids: s.oauth_client_ids.clone(),
        onboarded: s.onboarded,
        ai_egg_seen: s.ai_egg_seen,
        ..Settings::default()
    }
}

/// The keys whose values differ between two settings.
pub fn changed_keys(a: &Settings, b: &Settings) -> Result<Vec<&'static str>> {
    let mut out = vec![];
    for k in KEYS {
        if value(a, k.name)? != value(b, k.name)? {
            out.push(k.name);
        }
    }
    Ok(out)
}

// ---- review-screen buttons ----

fn check_control(id: &str) -> Result<()> {
    if controls::is_known(id) {
        return Ok(());
    }
    if id == "settings" || id == "home" {
        return Err(bad(format!(
            "{id} cannot be hidden: it must always be reachable"
        )));
    }
    Err(bad(format!(
        "unknown control '{id}': one of {}",
        CONTROLS.iter().map(|c| c.id).collect::<Vec<_>>().join(", ")
    )))
}

/// Hides or shows buttons, all or nothing. Returns the ids that changed.
pub fn set_hidden(s: &mut Settings, ids: &[String], hide: bool) -> Result<Vec<String>> {
    for id in ids {
        check_control(id)?;
    }
    let mut changed = vec![];
    for id in ids {
        if s.hidden_controls.contains(id) != hide {
            s.set_hidden(id, hide);
            changed.push(id.clone());
        }
    }
    Ok(changed)
}

// ---- desktop notifications ----

fn check_event(e: &str) -> Result<()> {
    if DESKTOP_EVENTS.iter().any(|d| d.0 == e) {
        return Ok(());
    }
    Err(bad(format!(
        "unknown event '{e}': one of all, {}",
        DESKTOP_EVENTS
            .iter()
            .map(|d| d.0)
            .collect::<Vec<_>>()
            .join(", ")
    )))
}

/// Turns one event on or off; `all` is the master switch. Returns whether anything changed.
pub fn set_event(s: &mut Settings, event: &str, on: bool) -> Result<bool> {
    if event == "all" {
        let changed = s.desktop_notifications != on;
        s.desktop_notifications = on;
        return Ok(changed);
    }
    check_event(event)?;
    let was = s.desktop_events.get(event).copied().unwrap_or(true);
    if on {
        s.desktop_events.remove(event);
    } else {
        s.desktop_events.insert(event.into(), false);
    }
    Ok(was != on)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_exactly_the_fields_of_settings() {
        let fields = to_map(&Settings::default()).unwrap();
        let mut a: Vec<&str> = fields.keys().map(String::as_str).collect();
        let mut b: Vec<&str> = KEYS.iter().map(|k| k.name).collect();
        a.sort();
        b.sort();
        assert_eq!(a, b);
        assert!(KEYS.iter().all(|k| SECTIONS.contains(&k.section)));
    }

    #[test]
    fn every_default_value_is_accepted_and_every_key_round_trips() {
        let d = Settings::default();
        for k in KEYS {
            let v = value(&d, k.name).unwrap();
            let text = match &v {
                Value::String(s) => s.clone(),
                Value::Null => "none".into(),
                Value::Array(a) if k.kind == Kind::Controls && a.is_empty() => String::new(),
                other => other.to_string(),
            };
            assert_eq!(set(&d, k.name, &text).unwrap(), d, "{}", k.name);
            assert_eq!(unset(&d, k.name).unwrap(), d, "{}", k.name);
        }
    }

    #[test]
    fn bad_values_are_refused() {
        let d = Settings::default();
        for (k, v) in [
            ("diff_mode", "side"),
            ("files_tree", "maybe"),
            ("line_height", "3"),
            ("left_width", "wide"),
            ("left_width", "NaN"),
            ("agent_timeout_mins", "-1"),
            ("agent", "vim"),
            ("hidden_controls", "settings"),
            ("desktop_events", r#"{"nope": true}"#),
            ("hosts", r#"[{"host": "github.com", "kind": "gitlab"}]"#),
            (
                "group_rules",
                r#"[{"id": "x", "label": "x", "pattern": "a", "enabled": true}]"#,
            ),
            ("nope", "1"),
        ] {
            let e = set(&d, k, v).unwrap_err();
            assert_eq!(e.kind(), crate::ErrorKind::InvalidInput, "{k}={v}: {e}");
        }
    }

    #[test]
    fn values_reach_the_file_the_app_loads() {
        let d = Settings::default();
        let s = set(&d, "line_height", "1.2").unwrap();
        assert_eq!(value(&s, "line_height").unwrap(), serde_json::json!(1.2));
        let s = set(&s, "commits_height", "300").unwrap();
        assert_eq!(Settings::from_toml(&s.to_toml()), s);
        assert_eq!(unset(&s, "commits_height").unwrap().commits_height, None);
        let s = set(
            &s,
            "hosts",
            r#"[{"host": "https://Git.Corp/", "kind": "gitlab"}]"#,
        )
        .unwrap();
        assert_eq!(s.hosts.len(), 3, "the cloud hosts stay");
        assert!(s.hosts.iter().any(|h| h.host == "git.corp"));
    }

    #[test]
    fn reset_keeps_the_hosts() {
        let mut s = set(
            &Settings::default(),
            "hosts",
            r#"[{"host": "git.corp", "kind": "github"}]"#,
        )
        .unwrap();
        s.diff_mode = perusal_app::settings::DiffMode::Split;
        s.onboarded = true;
        let r = reset(&s);
        assert_eq!((r.hosts.clone(), r.onboarded), (s.hosts.clone(), true));
        assert_eq!(changed_keys(&s, &r).unwrap(), vec!["diff_mode"]);
    }
}
