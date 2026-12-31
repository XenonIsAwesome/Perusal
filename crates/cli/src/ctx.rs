//! Per-invocation context handed to every command: parsed globals, the output layer, and lazy access to the database,
//! the current-review state, the target resolver and the confirmation gate.
use crate::confirm::confirm_with;
use crate::error::{CliError, CliResult};
use crate::globals::Globals;
use crate::output::Output;
use crate::state::CliState;
use crate::target::{self, Resolved, Sources};
use perusal_core::store::Store;
use std::io::IsTerminal;
use std::path::PathBuf;

/// Which standard streams are terminals (injectable, so tests do not depend on how they are run).
#[derive(Debug, Clone, Copy, Default)]
pub struct Tty {
    pub stdin: bool,
    pub stdout: bool,
    pub stderr: bool,
}

impl Tty {
    pub fn detect() -> Tty {
        Tty {
            stdin: std::io::stdin().is_terminal(),
            stdout: std::io::stdout().is_terminal(),
            stderr: std::io::stderr().is_terminal(),
        }
    }
}

pub struct Ctx {
    pub g: Globals,
    pub out: Output,
    pub tty: Tty,
    pub command: String,
}

impl Ctx {
    pub fn new(g: Globals, out: Output, tty: Tty) -> Ctx {
        Ctx {
            g,
            out,
            tty,
            command: String::new(),
        }
    }

    pub fn data_dir(&self) -> PathBuf {
        crate::paths::data_dir(self.g.home.as_deref())
    }
    pub fn db_path(&self) -> PathBuf {
        crate::paths::db_path(self.g.db.as_deref(), self.g.home.as_deref())
    }

    /// Opens the shared database (the desktop app's unless `--db`/`PERUSAL_DB` says otherwise), creating its folder on first use.
    pub fn open_store(&mut self) -> CliResult<Store> {
        let p = self.db_path();
        self.out.verbose(&format!("database: {}", p.display()));
        if let Some(parent) = p.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        Store::open(&p.display().to_string()).map_err(|e| {
            CliError::internal(format!("cannot open the database {}: {e}", p.display()))
        })
    }

    pub fn state(&self) -> CliState {
        CliState::load(&self.data_dir(), &self.db_path())
    }
    pub fn save_state(&self, s: &mut CliState) -> CliResult {
        s.save(&self.data_dir(), &self.db_path())
            .map_err(|e| CliError::internal(format!("cannot write cli_state.toml: {e}")))
    }

    /// The repository directory for local targets: `-C DIR`, else the working directory.
    pub fn repo_dir(&self) -> PathBuf {
        self.g
            .repo_dir
            .clone()
            .or_else(|| std::env::current_dir().ok())
            .unwrap_or_else(|| PathBuf::from("."))
    }

    /// Resolves the review this command works on (see [`target::resolve`]). Does not open it. Exits 2 listing the choices when nothing resolves.
    pub fn resolve_target(&mut self) -> CliResult<Resolved> {
        let dir = self.repo_dir();
        let top = crate::repo::top_level(&dir);
        let src = Sources {
            flag: self.g.review.clone().filter(|_| !self.g.review_from_env),
            env: self.g.review.clone().filter(|_| self.g.review_from_env),
            current: self.state().current,
            repo_dir: Some(top.clone().unwrap_or(dir.clone())),
            in_repo: top.is_some(),
            branch: top.as_deref().and_then(crate::repo::current_branch),
            home: std::env::var_os("HOME").map(PathBuf::from),
        };
        let r = target::resolve(&src)?;
        self.out
            .verbose(&format!("target {:?} (from {})", r.target, r.origin));
        Ok(r)
    }

    /// Asks before posting as the user or deleting. See [`confirm_with`]. Commands call it after `--dry-run` has been handled.
    pub fn confirm(&mut self, prompt: &str) -> CliResult {
        let interactive = self.tty.stdin && self.tty.stderr;
        confirm_with(
            prompt,
            self.g.yes,
            interactive,
            // standard input is touched only for an answer: others in the process may be holding it
            |line| std::io::stdin().read_line(line),
            self.out.stderr(),
        )
    }

    /// Fails with `offline` when `--offline` / `PERUSAL_OFFLINE` is set. Call before any network access.
    pub fn require_network(&self, what: &str) -> CliResult {
        if self.g.offline {
            Err(CliError::offline(what))
        } else {
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::output::{buffered, Options};
    use std::sync::mpsc::channel;
    use std::time::Duration;

    /// PER-47: something else in the process (a reader of a protocol, say) holds standard input while it waits.
    #[test]
    fn confirm_leaves_stdin_alone_when_it_does_not_prompt() {
        let (locked, is_locked) = channel();
        let (release, released) = channel::<()>();
        let holder = std::thread::spawn(move || {
            let _lock = std::io::stdin().lock();
            locked.send(()).unwrap();
            let _ = released.recv();
        });
        is_locked.recv().unwrap();
        let (done, result) = channel();
        std::thread::spawn(move || {
            for yes in [true, false] {
                let mut argv = vec!["x"];
                argv.extend(yes.then_some("--yes"));
                let m = crate::globals::add(clap::Command::new("x")).get_matches_from(argv);
                let g = Globals::from_matches(&m);
                let (out, ..) = buffered(Options::default(), "test");
                let asked = Ctx::new(g, out, Tty::default()).confirm("Post this");
                done.send(asked.is_ok()).unwrap();
            }
        });
        for expected in [true, false] {
            let got = result.recv_timeout(Duration::from_secs(5));
            assert_eq!(got, Ok(expected), "confirm waited for standard input");
        }
        release.send(()).unwrap();
        holder.join().unwrap();
    }
}
