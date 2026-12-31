//! The last commands run through the wizard, offered again by the command picker. Only the wizard records them (a command run
//! directly, by a person or an agent, is not written down), and only after the yes.
use std::io::Write;
use std::path::{Path, PathBuf};

/// How many commands are kept, and how many the picker shows.
const KEEP: usize = 20;
pub const SHOWN: usize = 3;

fn path(data_dir: &Path) -> PathBuf {
    data_dir.join("wizard_history.json")
}

/// Newest first. A missing or unreadable file is an empty history.
pub fn load(data_dir: &Path) -> Vec<Vec<String>> {
    std::fs::read_to_string(path(data_dir))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

/// Puts `argv` first. The file holds comment texts, so it is private to the user.
pub fn push(data_dir: &Path, argv: &[String]) -> std::io::Result<()> {
    let mut all = load(data_dir);
    all.retain(|c| c != argv);
    all.insert(0, argv.to_vec());
    all.truncate(KEEP);
    std::fs::create_dir_all(data_dir)?;
    let tmp = path(data_dir).with_extension("json.tmp");
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    o.open(&tmp)?
        .write_all(serde_json::to_string(&all).unwrap_or_default().as_bytes())?;
    std::fs::rename(tmp, path(data_dir))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn newest_first_without_repeats() {
        let d = tempfile::tempdir().unwrap();
        let c = |s: &str| vec![s.to_string()];
        for x in ["a", "b", "a"] {
            push(d.path(), &c(x)).unwrap();
        }
        assert_eq!(load(d.path()), [c("a"), c("b")]);
    }
}
