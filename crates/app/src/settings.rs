//! User settings (TOML). Unknown keys are ignored on load and kept on save, missing keys take defaults.
use serde::{Deserialize, Serialize};
use toml_edit::{Array, ArrayOfTables, DocumentMut, Item, Table, TableLike};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DiffMode {
    #[default]
    Unified,
    Split,
}

/// What a pull/merge request review opens on: the overview (description and conversation) or the code.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FirstView {
    #[default]
    Overview,
    Code,
}

/// Which Home list is selected when the app starts (an empty Recent reviews list always starts on My reviews).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum HomeTab {
    #[default]
    Recent,
    Mine,
}

impl HomeTab {
    /// The tab to start on: the chosen one, except that with nothing in Recent reviews there is nothing to show there.
    pub fn start(self, recent_count: usize) -> HomeTab {
        if recent_count == 0 {
            HomeTab::Mine
        } else {
            self
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MdMode {
    #[default]
    Source,
    Rendered,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HostCfg {
    pub host: String,
    /// "github" or "gitlab"
    pub kind: String,
}
pub fn default_hosts() -> Vec<HostCfg> {
    vec![
        HostCfg {
            host: "github.com".into(),
            kind: "github".into(),
        },
        HostCfg {
            host: "gitlab.com".into(),
            kind: "gitlab".into(),
        },
    ]
}

pub const AGENTS: [(&str, &str); 4] = [
    ("claude", "Claude Code"),
    ("gemini", "Gemini CLI"),
    ("codex", "Codex"),
    ("opencode", "opencode"),
];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Batch related files (foo.h + foo.cpp, foo.ts + foo.test.ts) automatically.
    pub group_related: bool,
    /// Files panel as a directory tree instead of a flat list.
    pub files_tree: bool,
    /// Default diff layout for every file.
    pub diff_mode: DiffMode,
    /// Files of a batch (grouped by rule or by hand) open in split panes (default) or one after the other in a single column.
    pub batch_view: crate::panes::BatchView,
    /// How split panes are arranged.
    pub pane_arrangement: crate::panes::Arrangement,
    /// Screen a pull/merge request review opens on (local branch reviews have no overview and always open on the code).
    pub first_view: FirstView,
    pub home_tab: HomeTab,
    /// Markdown files open as rendered text or as a source diff.
    pub markdown: MdMode,
    /// Agent CLI used for Ask AI and AI review: claude, gemini, codex or opencode.
    pub agent: String,
    /// Theme name: a built-in (dark, light, github-dark, github-light) or a custom theme file name in the themes folder.
    pub theme: String,
    /// Follow the OS light/dark appearance, using `theme_light` and `theme_dark`.
    pub follow_os: bool,
    pub theme_light: String,
    pub theme_dark: String,
    /// Optional custom command (program and arguments); the prompt is appended as the last argument.
    pub agent_command: String,
    /// Full path of the agent executable (empty = find it on the PATH).
    pub agent_path: String,
    /// Model passed to the agent (empty = the agent's default).
    pub model: String,
    /// Reasoning effort / variant: empty (default), low, medium or high.
    pub effort: String,
    /// Minutes an AI agent run may take before it is stopped; 0 = no limit.
    pub agent_timeout_mins: u32,
    /// File grouping rules (built-in plus custom).
    pub group_rules: Vec<perusal_diff::GroupRule>,
    /// Hosts the user can sign in to (github.com and gitlab.com are always present).
    pub hosts: Vec<HostCfg>,
    /// OAuth app client ids per host for the device flow (optional; tokens and `gh`/`glab` login also work).
    pub oauth_client_ids: std::collections::BTreeMap<String, String>,
    /// First-run setup has been completed or skipped.
    pub onboarded: bool,
    /// Desktop notifications for important updates (master switch).
    pub desktop_notifications: bool,
    /// Per-event overrides of the master switch (key from `events::DESKTOP_EVENTS`); missing = on.
    pub desktop_events: std::collections::BTreeMap<String, bool>,
    /// Hide files whose changes are whitespace only.
    pub hide_whitespace: bool,
    /// Remote reviews: comments are published the moment they are added and the Finish review button is replaced (default off).
    pub publish_instantly: bool,
    /// Draw our own title bar and window buttons instead of the system's (restart-free where the platform allows).
    pub custom_titlebar: bool,
    /// Panel layout, remembered between sessions.
    /// Height the Commits section may take in the review panel (drag the divider below it).
    pub commits_height: Option<f32>,
    pub left_width: f32,
    pub right_width: f32,
    pub left_open: bool,
    pub right_open: bool,
    /// UI and code font families (empty = the built-in pick), code line height (multiplier) and ligatures.
    pub ui_font: String,
    pub code_font: String,
    pub line_height: f32,
    pub ligatures: bool,
    /// Zoom (Ctrl +/-/wheel) scales only the diff area; the side panels, bars and filter row keep their size.
    pub zoom_code_only: bool,
    /// Turn off breathing/pulsing animations (also honoured via `PERUSAL_REDUCED_MOTION=1`).
    pub reduced_motion: bool,
    /// Vim-style navigation preset (j/k for files) on top of keymap.toml.
    pub vim_keys: bool,
    /// Show a name next to each icon button; toolbars that are too narrow drop some back to icons.
    pub button_labels: bool,
    /// Review-screen buttons the user chose to hide (ids from `controls::CONTROLS`).
    pub hidden_controls: Vec<String>,
    /// Master switch for the AI features (AI review, Ask AI, generate with AI). Off hides every AI button and shortcut.
    pub ai_enabled: bool,
    /// Set once the easter egg shown the first time AI features are switched off has appeared. Has no UI control.
    pub ai_egg_seen: bool,
}

/// Agent to preselect at first run: keep `current` if it is installed, otherwise the first installed one in `AGENTS` order
/// (so a machine with only opencode does not start on Claude). With none installed, `current` stays.
pub fn pick_installed_agent(current: &str, installed: impl Fn(&str) -> bool) -> String {
    if installed(current) {
        return current.to_string();
    }
    AGENTS
        .iter()
        .map(|(k, _)| *k)
        .find(|k| installed(k))
        .unwrap_or(current)
        .to_string()
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            group_related: false,
            files_tree: false,
            diff_mode: DiffMode::Unified,
            batch_view: Default::default(),
            pane_arrangement: Default::default(),
            first_view: FirstView::Overview,
            home_tab: HomeTab::Recent,
            markdown: MdMode::Source,
            agent: "claude".into(),
            agent_command: String::new(),
            agent_path: String::new(),
            theme: "dark".into(),
            follow_os: false,
            theme_light: "github-light".into(),
            theme_dark: "dark".into(),
            model: String::new(),
            effort: String::new(),
            agent_timeout_mins: 15,
            hosts: default_hosts(),
            oauth_client_ids: Default::default(),
            onboarded: false,
            desktop_notifications: true,
            desktop_events: Default::default(),
            hide_whitespace: false,
            publish_instantly: false,
            custom_titlebar: true,
            group_rules: perusal_diff::rules::builtin_rules(),
            commits_height: None,
            left_width: 380.0,
            right_width: 340.0,
            left_open: true,
            right_open: true,
            ui_font: String::new(),
            code_font: String::new(),
            line_height: 1.0,
            zoom_code_only: true,
            ligatures: true,
            reduced_motion: false,
            vim_keys: false,
            button_labels: true,
            hidden_controls: vec![],
            ai_enabled: true,
            ai_egg_seen: false,
        }
    }
}

impl Settings {
    /// What the app uses for this text: the defaults when it does not load.
    pub fn from_toml(s: &str) -> Settings {
        Settings::parse(s).unwrap_or_else(|_| Settings::default().normalized())
    }
    /// The settings in `s`, or why it does not load (not TOML, or a value that does not fit its setting).
    pub fn parse(s: &str) -> Result<Settings, toml::de::Error> {
        toml::from_str::<Settings>(s).map(Settings::normalized)
    }
    fn normalized(self) -> Settings {
        let mut st = self;
        st.group_rules =
            perusal_diff::rules::merge_with_builtins(std::mem::take(&mut st.group_rules));
        for d in default_hosts() {
            if !st.hosts.iter().any(|h| h.host == d.host) {
                st.hosts.insert(0, d);
            }
        }
        st.hidden_controls = crate::controls::normalize(std::mem::take(&mut st.hidden_controls));
        st.line_height = st.line_height.clamp(0.8, 2.0);
        st.commits_height = st.commits_height.map(|h| h.clamp(60.0, 700.0));
        st.left_width = st.left_width.clamp(200.0, 700.0);
        st.right_width = st.right_width.clamp(220.0, 700.0);
        st
    }
    /// `onto` (what is on disk now) with the changes made from `base` to `mine` applied; everything else in `onto` is kept.
    /// Maps and lists (hosts, rules, hidden buttons) merge entry by entry.
    pub fn merged(base: &Settings, mine: &Settings, onto: &Settings) -> Settings {
        let value = |s: &Settings| toml::Value::try_from(s).ok();
        let (Some(b), Some(m), Some(o)) = (value(base), value(mine), value(onto)) else {
            return mine.clone();
        };
        merge(Some(&b), Some(&m), Some(&o))
            .and_then(|v| v.try_into::<Settings>().ok())
            .map(Settings::normalized)
            .unwrap_or_else(|| mine.clone())
    }
    pub fn to_toml(&self) -> String {
        toml::to_string_pretty(self).unwrap_or_default()
    }
    /// `text` (the file `before` was read from) with what changed from `before` to `self` written into it. Comments, unchanged
    /// settings and anything this build does not know (keys, fields of an entry, hidden button ids) stay as they were written.
    pub fn to_toml_over(&self, before: &Settings, text: &str) -> String {
        patch_toml(text, before, self).unwrap_or_else(|| self.to_toml())
    }
    /// Agent run limit; `None` when the user chose no timeout.
    pub fn agent_timeout(&self) -> Option<std::time::Duration> {
        (self.agent_timeout_mins > 0)
            .then(|| std::time::Duration::from_secs(self.agent_timeout_mins as u64 * 60))
    }
    pub fn agent_label(&self) -> &'static str {
        AGENTS
            .iter()
            .find(|(k, _)| *k == self.agent)
            .map(|(_, l)| *l)
            .unwrap_or("Claude Code")
    }
    /// Theme to use now: the chosen one, or the light/dark pair when following the OS.
    pub fn effective_theme(&self, os_dark: bool) -> &str {
        if self.follow_os {
            if os_dark {
                &self.theme_dark
            } else {
                &self.theme_light
            }
        } else {
            &self.theme
        }
    }
    /// Whether a desktop notification should be raised for this event key.
    pub fn desktop_event_on(&self, key: &str) -> bool {
        self.desktop_notifications && self.desktop_events.get(key).copied().unwrap_or(true)
    }
    /// Reduced motion from the setting or the environment.
    pub fn motion_reduced(&self) -> bool {
        self.reduced_motion
            || std::env::var("PERUSAL_REDUCED_MOTION")
                .map(|v| !v.is_empty() && v != "0")
                .unwrap_or(false)
    }
    /// Whether the review-screen control `id` is hidden by the user.
    pub fn hidden(&self, id: &str) -> bool {
        (!self.ai_enabled && crate::controls::is_ai(id))
            || self.hidden_controls.iter().any(|h| h == id)
    }
    /// Whether the AI features are on.
    pub fn ai_on(&self) -> bool {
        self.ai_enabled
    }
    /// Switches the AI features on or off; returns true when this is the first time they were turned off (the easter egg moment, shown once).
    pub fn set_ai(&mut self, on: bool) -> bool {
        let first_off = !on && self.ai_enabled && !self.ai_egg_seen;
        self.ai_enabled = on;
        if first_off {
            self.ai_egg_seen = true;
        }
        first_off
    }
    /// Hides or shows a control.
    pub fn set_hidden(&mut self, id: &str, hide: bool) {
        self.hidden_controls.retain(|h| h != id);
        if hide && crate::controls::is_known(id) {
            self.hidden_controls.push(id.to_string());
        }
    }
    pub fn next_agent(&mut self) {
        let i = AGENTS
            .iter()
            .position(|(k, _)| *k == self.agent)
            .unwrap_or(0);
        self.agent = AGENTS[(i + 1) % AGENTS.len()].0.to_string();
    }
}

/// `text` (the file `before` was read from) with what changed from `before` to `after` written into it. Comments, unchanged
/// values and anything this build does not know stay as they were written. `None` when there is nothing to keep.
pub fn patch_toml<T: serde::Serialize>(text: &str, before: &T, after: &T) -> Option<String> {
    if text.trim().is_empty() {
        return None;
    }
    let value = |s: &T| toml::Value::try_from(s).ok();
    let (
        Ok(mut doc),
        Ok(fresh),
        Some(toml::Value::Table(before)),
        Some(toml::Value::Table(after_table)),
    ) = (
        text.parse::<DocumentMut>(),
        toml::to_string_pretty(after).ok()?.parse::<DocumentMut>(),
        value(before),
        value(after),
    )
    else {
        return None;
    };
    patch_table(
        doc.as_table_mut(),
        Some(&before),
        &after_table,
        fresh.as_table(),
    );
    Some(doc.to_string())
}

/// Writes into `old` the keys that differ between `before` and `after` (`fresh` is `after` as TOML), adds the ones it lacks and
/// removes the ones `after` no longer has. Keys in neither are not ours and stay.
fn patch_table(
    old: &mut dyn TableLike,
    before: Option<&toml::Table>,
    after: &toml::Table,
    fresh: &dyn TableLike,
) {
    for (k, new) in fresh.iter() {
        let Some(a) = after.get(k) else { continue };
        let b = before.and_then(|b| b.get(k));
        match old.get_mut(k) {
            None => {
                old.insert(k, detached(new));
            }
            Some(item) if b != Some(a) => patch_item(item, b, a, new),
            Some(_) => {}
        }
    }
    for k in before
        .into_iter()
        .flat_map(|b| b.keys())
        .filter(|k| !after.contains_key(*k))
    {
        old.remove(k);
    }
}

fn patch_item(old: &mut Item, before: Option<&toml::Value>, after: &toml::Value, fresh: &Item) {
    match after {
        toml::Value::Table(a) => {
            if let (Some(o), Some(f)) = (old.as_table_like_mut(), fresh.as_table_like()) {
                return patch_table(o, before.and_then(|b| b.as_table()), a, f);
            }
        }
        toml::Value::Array(a) => {
            let b = before
                .and_then(|b| b.as_array())
                .map(Vec::as_slice)
                .unwrap_or_default();
            if let Some(o) = old.as_array_of_tables_mut() {
                return patch_tables(o, b, a, fresh);
            }
            if let Some(o) = old.as_array_mut() {
                return patch_array(o, b, a, fresh);
            }
        }
        _ => {}
    }
    match (old.as_value_mut(), fresh.as_value()) {
        // keep the comment after the value
        (Some(o), Some(n)) => {
            let decor = o.decor().clone();
            *o = n.clone();
            *o.decor_mut() = decor;
        }
        _ => *old = detached(fresh),
    }
}

/// A copy that does not remember where it stood in the document it came from.
fn detached(item: &Item) -> Item {
    let table = |t: &Table| {
        let mut out = Table::new();
        for (k, v) in t.iter() {
            out.insert(k, detached(v));
        }
        out
    };
    match item {
        Item::Table(t) => Item::Table(table(t)),
        Item::ArrayOfTables(a) => Item::ArrayOfTables(a.iter().map(table).collect()),
        other => other.clone(),
    }
}

/// What a list entry is known by: a host's `host`, a rule's `id`, a plain string itself.
fn name_of(v: &toml::Value) -> Option<&str> {
    v.get("host").or_else(|| v.get("id")).unwrap_or(v).as_str()
}
fn table_name(t: &dyn TableLike) -> Option<&str> {
    t.get("host").or_else(|| t.get("id")).and_then(Item::as_str)
}
fn value_name(v: &toml_edit::Value) -> Option<&str> {
    match v.as_inline_table() {
        Some(t) => table_name(t),
        None => v.as_str(),
    }
}
fn named<'a>(list: &'a [toml::Value], name: Option<&str>) -> Option<(usize, &'a toml::Value)> {
    list.iter()
        .enumerate()
        .find(|(_, x)| name.is_some() && name_of(x) == name)
}
/// Where in a list of `names` the new entry `after[i]` goes: after the nearest one before it in `after`.
fn place(names: &[Option<String>], after: &[toml::Value], i: usize) -> usize {
    after[..i]
        .iter()
        .rev()
        .find_map(|p| {
            names
                .iter()
                .position(|n| n.as_deref().is_some() && n.as_deref() == name_of(p))
        })
        .map_or(0, |p| p + 1)
}

/// `[[hosts]]` and `[[group_rules]]`: entries are patched, dropped or added one by one.
fn patch_tables(
    old: &mut ArrayOfTables,
    before: &[toml::Value],
    after: &[toml::Value],
    fresh: &Item,
) {
    let fresh: Vec<&Table> = fresh
        .as_array_of_tables()
        .map(|a| a.iter().collect())
        .unwrap_or_default();
    let mut out: Vec<Table> = vec![];
    for t in old.iter() {
        let name = table_name(t);
        let (b, a) = (named(before, name), named(after, name));
        if a.is_none() && b.is_some() {
            continue;
        }
        let mut t = t.clone();
        if let (Some((_, a)), Some(f)) = (a, a.and_then(|(i, _)| fresh.get(i))) {
            let b = b.map(|(_, b)| b);
            if b != Some(a) {
                if let Some(a) = a.as_table() {
                    patch_table(&mut t, b.and_then(|b| b.as_table()), a, *f);
                }
            }
        }
        out.push(t);
    }
    let mut names: Vec<Option<String>> = out
        .iter()
        .map(|t| table_name(t).map(str::to_string))
        .collect();
    for (i, a) in after.iter().enumerate() {
        if names.iter().any(|n| n.as_deref() == name_of(a)) {
            continue;
        }
        let Some(Item::Table(new)) = fresh.get(i).map(|t| detached(&Item::Table((*t).clone())))
        else {
            continue;
        };
        let at = place(&names, after, i);
        out.insert(at, new);
        names.insert(at, name_of(a).map(str::to_string));
    }
    old.clear();
    out.into_iter().for_each(|t| old.push(t));
}

/// Removes one value, but not the comments before it: the first of them is usually the end of the previous line.
fn remove_value(list: &mut Array, i: usize) {
    let gone = list.remove(i);
    let Some((comments, _)) = gone
        .decor()
        .prefix()
        .and_then(|p| p.as_str())
        .filter(|p| p.contains('#'))
        .and_then(|p| p.rsplit_once('\n'))
    else {
        return;
    };
    // whatever follows a comment has to start on a new line, or the comment swallows it
    let join = |rest: &str| {
        format!(
            "{comments}{}{rest}",
            if rest
                .trim_start_matches([' ', '\t'])
                .starts_with(['\r', '\n'])
            {
                ""
            } else {
                "\n"
            }
        )
    };
    match list.get_mut(i) {
        Some(next) => {
            let rest = next
                .decor()
                .prefix()
                .and_then(|p| p.as_str())
                .unwrap_or_default()
                .to_string();
            next.decor_mut().set_prefix(join(&rest));
        }
        None => {
            let rest = list.trailing().as_str().unwrap_or_default().to_string();
            list.set_trailing(join(&rest));
        }
    }
}

/// Lists written inline, such as `hidden_controls`.
fn patch_array(old: &mut Array, before: &[toml::Value], after: &[toml::Value], fresh: &Item) {
    // `fresh` writes a list of tables as `[[..]]`, so it is turned back into inline values
    let fresh: Vec<toml_edit::Value> = match fresh {
        Item::ArrayOfTables(a) => a
            .iter()
            .map(|t| toml_edit::Value::InlineTable(t.clone().into_inline_table()))
            .collect(),
        other => other
            .as_array()
            .map(|a| a.iter().cloned().collect())
            .unwrap_or_default(),
    };
    for i in (0..old.len()).rev() {
        let Some(v) = old.get_mut(i) else { continue };
        let name = value_name(v).map(str::to_string);
        let (b, a) = (
            named(before, name.as_deref()),
            named(after, name.as_deref()),
        );
        if a.is_none() && b.is_some() {
            remove_value(old, i);
            continue;
        }
        let Some((j, a)) = a else { continue };
        let b = b.map(|(_, b)| b);
        if b == Some(a) {
            continue;
        }
        if let (Some(o), Some(a), Some(f)) = (
            v.as_inline_table_mut(),
            a.as_table(),
            fresh.get(j).and_then(|f| f.as_inline_table()),
        ) {
            patch_table(o, b.and_then(|b| b.as_table()), a, f);
        }
    }
    let mut names: Vec<Option<String>> = old
        .iter()
        .map(|v| value_name(v).map(str::to_string))
        .collect();
    for (i, a) in after.iter().enumerate() {
        if names.iter().any(|n| n.as_deref() == name_of(a)) {
            continue;
        }
        let Some(new) = fresh.get(i) else { continue };
        let at = place(&names, after, i);
        old.insert(at, new.clone().decorated("", ""));
        if at > 0 {
            if let Some(v) = old.get_mut(at) {
                v.decor_mut().set_prefix(" ");
            }
        }
        names.insert(at, name_of(a).map(str::to_string));
    }
}

/// Three-way merge of one value; `None` is "not there".
fn merge(
    base: Option<&toml::Value>,
    mine: Option<&toml::Value>,
    onto: Option<&toml::Value>,
) -> Option<toml::Value> {
    use toml::Value::{Array, Table};
    if base == mine {
        return onto.cloned();
    }
    match (base, mine, onto) {
        (Some(Table(b)), Some(Table(m)), Some(Table(o))) => {
            let keys: std::collections::BTreeSet<&String> =
                b.keys().chain(m.keys()).chain(o.keys()).collect();
            Some(Table(
                keys.into_iter()
                    .filter_map(|k| merge(b.get(k), m.get(k), o.get(k)).map(|v| (k.clone(), v)))
                    .collect(),
            ))
        }
        (Some(Array(b)), Some(Array(m)), Some(Array(o))) => Some(Array(merge_list(b, m, o))),
        _ => mine.cloned(),
    }
}

/// Hosts are known by `host`, rules by `id`, plain strings by themselves. A new entry goes after the one it follows in `mine`.
fn merge_list(
    base: &[toml::Value],
    mine: &[toml::Value],
    onto: &[toml::Value],
) -> Vec<toml::Value> {
    fn key(v: &toml::Value) -> &toml::Value {
        v.get("host").or_else(|| v.get("id")).unwrap_or(v)
    }
    let find = |list: &[toml::Value], k: &toml::Value| list.iter().position(|x| key(x) == k);
    let mut out: Vec<toml::Value> = onto
        .iter()
        .filter(|x| find(base, key(x)).is_none() || find(mine, key(x)).is_some())
        .cloned()
        .collect();
    for (i, x) in mine.iter().enumerate() {
        if find(base, key(x)).is_some_and(|b| &base[b] == x) {
            continue;
        }
        match find(&out, key(x)) {
            Some(at) => out[at] = x.clone(),
            None => {
                let at = mine[..i]
                    .iter()
                    .rev()
                    .find_map(|p| find(&out, key(p)))
                    .map_or(0, |p| p + 1);
                out.insert(at, x.clone());
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn button_labels_are_on_by_default_and_for_older_files() {
        assert!(Settings::default().button_labels);
        assert!(Settings::from_toml("theme = \"light\"\n").button_labels);
        assert!(!Settings::from_toml("button_labels = false\n").button_labels);
    }
    #[test]
    fn merged_applies_only_my_changes() {
        let base = Settings::default();
        let mut mine = base.clone();
        mine.theme = "light".into();
        mine.hosts.push(HostCfg {
            host: "git.app".into(),
            kind: "gitlab".into(),
        });
        mine.desktop_events.insert("merged".into(), false);
        let mut disk = base.clone();
        disk.model = "m".into();
        disk.commits_height = Some(100.0);
        disk.hosts.push(HostCfg {
            host: "git.cli".into(),
            kind: "github".into(),
        });
        disk.desktop_events.insert("closed".into(), false);
        let out = Settings::merged(&base, &mine, &disk);
        assert_eq!(
            (out.theme.as_str(), out.model.as_str(), out.commits_height),
            ("light", "m", Some(100.0))
        );
        assert!(["git.app", "git.cli"]
            .iter()
            .all(|h| out.hosts.iter().any(|x| x.host == *h)));
        assert!(!out.desktop_event_on("merged") && !out.desktop_event_on("closed"));
        assert_eq!(Settings::merged(&base, &base, &disk), disk);
    }
    #[test]
    fn merged_keeps_removals_on_either_side() {
        let mut base = Settings::default();
        for h in ["a", "b"] {
            base.hosts.push(HostCfg {
                host: h.into(),
                kind: "gitlab".into(),
            });
        }
        base.commits_height = Some(100.0);
        base.hidden_controls = vec!["sort".into()];
        let mut mine = base.clone();
        mine.hosts.retain(|h| h.host != "a");
        mine.commits_height = None;
        mine.set_hidden("sort", false);
        mine.set_hidden("finish", true);
        let mut disk = base.clone();
        disk.hosts.retain(|h| h.host != "b");
        let out = Settings::merged(&base, &mine, &disk);
        assert!(!out.hosts.iter().any(|h| h.host == "a" || h.host == "b"));
        assert_eq!(
            (out.commits_height, out.hidden_controls),
            (None, vec!["finish".to_string()])
        );
    }
    #[test]
    fn merged_places_a_new_rule_after_its_neighbour() {
        let rule = |id: &str| perusal_diff::GroupRule {
            id: id.into(),
            label: id.into(),
            pattern: "(?P<stem>x)".into(),
            enabled: true,
            builtin: false,
        };
        let mut base = Settings::default();
        base.group_rules.extend([rule("one"), rule("two")]);
        let mut mine = base.clone();
        let at = mine.group_rules.iter().position(|r| r.id == "two").unwrap();
        mine.group_rules.insert(at, rule("copy"));
        let custom: Vec<String> = Settings::merged(&base, &mine, &base)
            .group_rules
            .into_iter()
            .filter(|r| !r.builtin)
            .map(|r| r.id)
            .collect();
        assert_eq!(custom, ["one", "copy", "two"]);
    }
    #[test]
    fn parse_says_why() {
        assert!(
            Settings::parse("not toml {{").is_err()
                && Settings::parse("diff_mode = \"sideways\"\n").is_err()
        );
        assert_eq!(Settings::parse("").unwrap(), Settings::from_toml("junk {{"));
    }
    #[test]
    fn defaults_roundtrip_and_tolerance() {
        let s = Settings::default();
        assert_eq!(Settings::from_toml(&s.to_toml()), s);
        let t =
            Settings::from_toml("diff_mode = \"split\"\nmarkdown = \"rendered\"\nunknown = 3\n");
        assert_eq!(t.diff_mode, DiffMode::Split);
        assert_eq!(t.markdown, MdMode::Rendered);
        assert!(!t.group_related);
        assert_eq!(
            Settings::from_toml("not toml {{").diff_mode,
            DiffMode::Unified
        );
    }
    #[test]
    fn rules_merge_and_layout_clamp() {
        let t = Settings::from_toml("left_width = 5000.0\nright_width = 1.0\n[[group_rules]]\nid = \"mine\"\nlabel = \"m\"\npattern = \"(?P<stem>x)\"\nenabled = true\n");
        assert_eq!((t.left_width, t.right_width), (700.0, 220.0));
        assert_eq!(
            Settings::from_toml("commits_height = 5.0\n").commits_height,
            Some(60.0)
        );
        assert_eq!(Settings::default().commits_height, None);
        assert_eq!(t.group_rules.len(), 6);
        assert!(t.group_rules.iter().any(|r| r.id == "mine" && !r.builtin));
        assert!(Settings::from_toml("")
            .group_rules
            .iter()
            .all(|r| r.builtin));
    }
    #[test]
    fn hosts_always_include_the_cloud_hosts() {
        let t = Settings::from_toml("[[hosts]]\nhost = \"git.corp\"\nkind = \"gitlab\"\n");
        assert_eq!(
            t.hosts.iter().map(|h| h.host.as_str()).collect::<Vec<_>>(),
            vec!["gitlab.com", "github.com", "git.corp"]
        );
        assert!(!Settings::default().onboarded && Settings::default().desktop_notifications);
    }
    #[test]
    fn desktop_event_choices() {
        let mut s = Settings::default();
        assert!(s.desktop_event_on("merged"));
        s.desktop_events.insert("merged".into(), false);
        assert!(!s.desktop_event_on("merged") && s.desktop_event_on("closed"));
        s.desktop_notifications = false;
        assert!(!s.desktop_event_on("closed"));
        assert!(
            Settings::default().custom_titlebar
                && !Settings::default().hide_whitespace
                && !Settings::default().publish_instantly
        );
        assert_eq!(Settings::from_toml(&s.to_toml()), s);
    }
    #[test]
    fn theme_choice() {
        let mut s = Settings::default();
        assert_eq!(s.effective_theme(false), "dark");
        s.follow_os = true;
        assert_eq!(s.effective_theme(false), "github-light");
        assert_eq!(s.effective_theme(true), "dark");
    }
    #[test]
    fn home_tab_choice_and_empty_recent() {
        assert_eq!(Settings::default().home_tab, HomeTab::Recent);
        assert_eq!(
            Settings::from_toml("home_tab = \"mine\"\n").home_tab,
            HomeTab::Mine
        );
        assert_eq!(HomeTab::Recent.start(3), HomeTab::Recent);
        assert_eq!(HomeTab::Mine.start(3), HomeTab::Mine);
        assert_eq!(HomeTab::Recent.start(0), HomeTab::Mine);
        assert_eq!(HomeTab::Mine.start(0), HomeTab::Mine);
    }
    #[test]
    fn first_view_defaults_to_overview() {
        assert_eq!(Settings::default().first_view, FirstView::Overview);
        assert_eq!(
            Settings::from_toml("first_view = \"code\"\n").first_view,
            FirstView::Code
        );
        assert_eq!(
            Settings::from_toml("first_view = \"bogus\"\n").first_view,
            FirstView::Overview
        );
    }
    #[test]
    fn agent_timeout_setting() {
        assert_eq!(
            Settings::default().agent_timeout(),
            Some(std::time::Duration::from_secs(900))
        );
        assert_eq!(
            Settings::from_toml("agent_timeout_mins = 0\n").agent_timeout(),
            None
        );
        assert_eq!(
            Settings::from_toml("agent_timeout_mins = 2\n").agent_timeout(),
            Some(std::time::Duration::from_secs(120))
        );
    }
    #[test]
    fn hidden_controls_roundtrip() {
        let mut s = Settings::default();
        assert!(!s.hidden("sort"));
        s.set_hidden("sort", true);
        s.set_hidden("nope", true);
        assert!(s.hidden("sort") && !s.hidden("nope"));
        assert_eq!(Settings::from_toml(&s.to_toml()), s);
        s.set_hidden("sort", false);
        assert!(s.hidden_controls.is_empty());
        assert_eq!(
            Settings::from_toml("hidden_controls = [\"finish\", \"gone\"]\n").hidden_controls,
            vec!["finish"]
        );
    }
    #[test]
    fn ai_switch_hides_ai_controls() {
        let mut s = Settings::default();
        assert!(s.ai_on() && !s.hidden("ai_review"));
        s.ai_enabled = false;
        assert!(s.hidden("ai_review") && s.hidden("sel_ask_ai") && !s.hidden("sort"));
        assert!(!Settings::from_toml("ai_enabled = false\n").ai_on());
    }
    #[test]
    fn ai_egg_only_the_first_time() {
        let mut s = Settings::default();
        assert!(!s.set_ai(true));
        assert!(s.set_ai(false) && s.ai_egg_seen);
        assert!(!s.set_ai(true));
        assert!(!s.set_ai(false));
        assert!(Settings::from_toml(&s.to_toml()).ai_egg_seen);
    }
    #[test]
    fn agent_cycle() {
        let mut s = Settings::default();
        assert_eq!(s.agent_label(), "Claude Code");
        for _ in 0..4 {
            s.next_agent();
        }
        assert_eq!(s.agent, "claude");
        s.next_agent();
        assert_eq!(s.agent_label(), "Gemini CLI");
    }
    #[test]
    fn first_run_agent_follows_what_is_installed() {
        assert_eq!(
            pick_installed_agent("claude", |a| a == "opencode"),
            "opencode"
        );
        assert_eq!(
            pick_installed_agent("claude", |a| a == "gemini" || a == "opencode"),
            "gemini"
        );
        assert_eq!(pick_installed_agent("claude", |_| true), "claude");
        assert_eq!(
            pick_installed_agent("codex", |a| a == "codex" || a == "gemini"),
            "codex"
        );
        assert_eq!(pick_installed_agent("claude", |_| false), "claude");
    }
}
