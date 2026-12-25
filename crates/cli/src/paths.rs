//! Where the CLI keeps things. The defaults are exactly the desktop app's (`crates/ui/src/model.rs`: `data_dir`, `db_path`),
//! so a review made in a terminal shows up in the app's Recent list and the other way round.
use std::path::{Path, PathBuf};

/// Data folder: `--home`/`PERUSAL_HOME`, else `$XDG_DATA_HOME/perusal`, else `~/.local/share/perusal`.
pub fn data_dir(home: Option<&Path>) -> PathBuf {
    let d = data_dir_path(home);
    let _ = std::fs::create_dir_all(&d);
    d
}

/// [`data_dir`] without creating it, for callers that only look (tab completion).
pub fn data_dir_path(home: Option<&Path>) -> PathBuf {
    home.map(Path::to_path_buf)
        .or_else(|| env_path("PERUSAL_HOME"))
        .or_else(|| env_path("XDG_DATA_HOME").map(|p| p.join("perusal")))
        .or_else(|| env_path("HOME").map(|h| h.join(".local/share/perusal")))
        .unwrap_or_else(|| PathBuf::from("."))
}

/// Database file: `--db`/`PERUSAL_DB`, else `perusal.sqlite` in the data folder. Never the current directory.
pub fn db_path(db: Option<&Path>, home: Option<&Path>) -> PathBuf {
    db.map(Path::to_path_buf)
        .or_else(|| env_path("PERUSAL_DB"))
        .unwrap_or_else(|| data_dir(home).join("perusal.sqlite"))
}

fn env_path(name: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}
