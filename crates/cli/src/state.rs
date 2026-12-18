//! `cli_state.toml` in the data folder: which review is "current" (set by `review open` / `review use`) and which was opened last (`@last`).
//! The state remembers the database it belongs to, so a temporary `--db` never inherits ids from the real one.
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CliState {
    /// Database file these ids belong to.
    #[serde(default)]
    pub db: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last: Option<i64>,
}

pub fn state_path(data_dir: &Path) -> PathBuf {
    data_dir.join("cli_state.toml")
}

impl CliState {
    /// Loads the state for `db`. A missing, unreadable or foreign file is an empty state (never an error: it is only a convenience).
    pub fn load(data_dir: &Path, db: &Path) -> CliState {
        let s: CliState = std::fs::read_to_string(state_path(data_dir))
            .ok()
            .and_then(|t| toml::from_str(&t).ok())
            .unwrap_or_default();
        if s.db == db.display().to_string() {
            s
        } else {
            CliState::default()
        }
    }

    /// Writes the state next to the data (temp file + rename, so a crash never leaves half a file).
    pub fn save(&mut self, data_dir: &Path, db: &Path) -> std::io::Result<()> {
        self.db = db.display().to_string();
        std::fs::create_dir_all(data_dir)?;
        let p = state_path(data_dir);
        let tmp = p.with_extension("toml.tmp");
        std::fs::write(&tmp, toml::to_string(self).map_err(std::io::Error::other)?)?;
        std::fs::rename(tmp, p)
    }

    /// Records that `id` was just opened: it becomes both `@last` and, unless `make_current` is false, the current review.
    pub fn opened(&mut self, id: i64, make_current: bool) {
        self.last = Some(id);
        if make_current {
            self.current = Some(id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_and_is_bound_to_its_database() {
        let d = tempfile::tempdir().unwrap();
        let db = d.path().join("a.sqlite");
        let mut s = CliState::default();
        s.opened(14, true);
        s.opened(15, false);
        s.save(d.path(), &db).unwrap();
        assert_eq!(
            CliState::load(d.path(), &db),
            CliState {
                db: db.display().to_string(),
                current: Some(14),
                last: Some(15)
            }
        );
        // another database must not see these ids
        assert_eq!(
            CliState::load(d.path(), &d.path().join("other.sqlite")),
            CliState::default()
        );
    }

    #[test]
    fn a_broken_file_is_an_empty_state() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(state_path(d.path()), "current = [[[").unwrap();
        assert_eq!(
            CliState::load(d.path(), Path::new("x")),
            CliState::default()
        );
    }
}
