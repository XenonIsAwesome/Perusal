//! Filter/sort presets, global and per project (keyed by normalized remote URL).
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Preset {
    #[serde(default)]
    pub filter: String,
    #[serde(default)]
    pub sort: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Scope {
    #[serde(default)]
    pub default: Option<String>,
    #[serde(default)]
    pub presets: BTreeMap<String, Preset>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Presets {
    #[serde(default)]
    pub global: Scope,
    #[serde(default)]
    pub projects: BTreeMap<String, Scope>,
}

/// `git@host:o/r.git`, `https://user@Host/o/r/` -> `host/o/r`
pub fn normalize_remote(url: &str) -> String {
    let mut u = url.trim().to_string();
    if let Some(rest) = u.strip_prefix("git@") {
        u = rest.replacen(':', "/", 1);
    }
    for p in ["https://", "http://", "ssh://", "git://"] {
        if let Some(r) = u.strip_prefix(p) {
            u = r.to_string();
            break;
        }
    }
    if let Some((_, r)) = u.split_once('@') {
        if !r.starts_with('/') {
            u = r.to_string();
        }
    }
    u.trim_end_matches('/')
        .trim_end_matches(".git")
        .to_lowercase()
}

/// `host/o/r/pull/12` or `host/g/p/-/merge_requests/9` -> (`host/o/r`, `#12`). `None` for anything else, paths included.
fn request_key(key: &str) -> Option<(&str, String)> {
    if key.starts_with('/') {
        return None;
    }
    let (head, n) = key.rsplit_once('/')?;
    let number: u64 = n.parse().ok()?;
    if let Some(repo) = head.strip_suffix("/pull") {
        return Some((repo, format!("#{number}")));
    }
    head.strip_suffix("/-/merge_requests")
        .map(|repo| (repo, format!("!{number}")))
}

impl Scope {
    /// Takes over `from` without losing a preset: a name already taken by a different preset gets `(tag)` appended.
    /// An existing default wins.
    fn absorb(&mut self, from: Scope, tag: &str) {
        for (name, preset) in from.presets {
            let mut new_name = name.clone();
            while self.presets.get(&new_name).is_some_and(|p| *p != preset) {
                new_name = format!("{new_name} ({tag})");
            }
            if self.default.is_none() && from.default.as_ref() == Some(&name) {
                self.default = Some(new_name.clone());
            }
            self.presets.insert(new_name, preset);
        }
    }
}

impl Presets {
    pub fn from_toml(s: &str) -> Result<Self, String> {
        let mut p: Self = toml::from_str(s).map_err(|e| e.to_string())?;
        p.fold_request_keys();
        Ok(p)
    }
    /// The app used to key a request's project presets by the request's URL; move those to the repository's key.
    fn fold_request_keys(&mut self) {
        let mut old: Vec<(String, String, String)> = self
            .projects
            .keys()
            .filter_map(|k| request_key(k).map(|(repo, tag)| (k.clone(), repo.to_string(), tag)))
            .collect();
        // the highest number first, so its default is the one the repository gets
        old.sort_by_key(|(_, _, tag)| std::cmp::Reverse(tag[1..].parse::<u64>().unwrap_or(0)));
        for (key, repo, tag) in old {
            if let Some(scope) = self.projects.remove(&key) {
                self.projects.entry(repo).or_default().absorb(scope, &tag);
            }
        }
    }
    /// Moves the project presets saved under `old` to `new`, e.g. from a symlinked path to the canonical one.
    /// True when there was something to move.
    pub fn adopt_project(&mut self, old: &str, new: &str) -> bool {
        let (old_key, new_key) = (normalize_remote(old), normalize_remote(new));
        if old_key == new_key {
            return false;
        }
        let Some(scope) = self.projects.remove(&old_key) else {
            return false;
        };
        self.projects
            .entry(new_key)
            .or_default()
            .absorb(scope, &old_key);
        true
    }
    pub fn to_toml(&self) -> String {
        toml::to_string_pretty(self).unwrap_or_default()
    }
    /// Project default if set, else global default.
    pub fn effective_default(&self, remote: &str) -> Option<&Preset> {
        let key = normalize_remote(remote);
        if let Some(s) = self.projects.get(&key) {
            if let Some(p) = s.default.as_ref().and_then(|n| s.presets.get(n)) {
                return Some(p);
            }
        }
        self.global
            .default
            .as_ref()
            .and_then(|n| self.global.presets.get(n))
    }
    pub fn save(&mut self, project: Option<&str>, name: &str, p: Preset) {
        let scope = match project {
            Some(r) => self.projects.entry(normalize_remote(r)).or_default(),
            None => &mut self.global,
        };
        scope.presets.insert(name.into(), p);
    }
    /// Deletes a preset, clearing a default that named it. A project left with nothing is dropped.
    pub fn remove(&mut self, project: Option<&str>, name: &str) {
        let key = project.map(normalize_remote);
        let Some(scope) = (match &key {
            Some(k) => self.projects.get_mut(k),
            None => Some(&mut self.global),
        }) else {
            return;
        };
        scope.presets.remove(name);
        if scope.default.as_deref() == Some(name) {
            scope.default = None;
        }
        let empty = scope.presets.is_empty() && scope.default.is_none();
        if let Some(k) = key.filter(|_| empty) {
            self.projects.remove(&k);
        }
    }
    pub fn set_default(&mut self, project: Option<&str>, name: Option<&str>) {
        let scope = match project {
            Some(r) => self.projects.entry(normalize_remote(r)).or_default(),
            None => &mut self.global,
        };
        scope.default = name.map(String::from);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn normalizes() {
        assert_eq!(
            normalize_remote("git@GitHub.com:Foo/bar.git"),
            "github.com/foo/bar"
        );
        assert_eq!(
            normalize_remote("https://tok@github.com/foo/bar/"),
            "github.com/foo/bar"
        );
    }
    #[test]
    fn project_default_beats_global_and_roundtrips() {
        let mut p = Presets::default();
        p.save(
            None,
            "g",
            Preset {
                filter: "!viewed".into(),
                sort: String::new(),
            },
        );
        p.set_default(None, Some("g"));
        assert_eq!(
            p.effective_default("https://x/y/z").unwrap().filter,
            "!viewed"
        );
        p.save(
            Some("git@h:a/b.git"),
            "mine",
            Preset {
                filter: "noisy".into(),
                sort: "name".into(),
            },
        );
        p.set_default(Some("git@h:a/b.git"), Some("mine"));
        assert_eq!(
            p.effective_default("https://h/a/b").unwrap().filter,
            "noisy"
        );
        let again = Presets::from_toml(&p.to_toml()).unwrap();
        assert_eq!(
            again.effective_default("https://h/a/b").unwrap().sort,
            "name"
        );
        assert_eq!(
            again.effective_default("https://other/a/b").unwrap().filter,
            "!viewed"
        );
    }
    #[test]
    fn remove_clears_the_default_and_drops_an_empty_project() {
        let mut p = Presets::default();
        for n in ["a", "b"] {
            p.save(Some("https://h/o/r"), n, Preset::default());
        }
        p.set_default(Some("https://h/o/r"), Some("a"));
        p.remove(Some("git@h:o/r.git"), "a");
        assert_eq!(p.projects["h/o/r"].default, None);
        p.remove(Some("https://h/o/r"), "b");
        p.remove(None, "nothing");
        assert!(p.projects.is_empty());
    }
    #[test]
    fn presets_saved_per_request_move_to_the_repository() {
        let pr = |f: &str| Preset {
            filter: f.into(),
            sort: String::new(),
        };
        let mut old = Presets::default();
        for (project, name, filter) in [
            ("https://h/o/r", "mine", "repo"),
            ("https://h/o/r/pull/9", "mine", "nine"),
            ("https://h/o/r/pull/12", "mine", "twelve"),
            ("https://h/o/r/pull/12", "other", "noisy"),
            ("https://h/g/s/p/-/merge_requests/3", "mr", "viewed"),
            ("/home/u/pull/7", "local", "path"),
        ] {
            old.save(Some(project), name, pr(filter));
        }
        old.set_default(Some("https://h/o/r/pull/9"), Some("mine"));
        old.set_default(Some("https://h/o/r/pull/12"), Some("other"));
        let p = Presets::from_toml(&old.to_toml()).unwrap();
        assert_eq!(
            p.projects.keys().collect::<Vec<_>>(),
            ["/home/u/pull/7", "h/g/s/p", "h/o/r"]
        );
        let r = &p.projects["h/o/r"];
        assert_eq!(
            (
                &r.presets["mine"],
                &r.presets["mine (#12)"],
                &r.presets["mine (#9)"]
            ),
            (&pr("repo"), &pr("twelve"), &pr("nine"))
        );
        assert_eq!(
            p.effective_default("https://h/o/r").unwrap().filter,
            "noisy"
        );
        assert_eq!(p.projects["h/g/s/p"].presets["mr"], pr("viewed"));
    }
}
