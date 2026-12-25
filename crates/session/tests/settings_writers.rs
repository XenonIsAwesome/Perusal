//! PER-59: what saving does to a settings.toml that others write, or that does not load.
//! Its own binary, because it sets the config folder.
use perusal_session::{accounts, settings_path};
use std::sync::{Mutex, MutexGuard};

static ENV: Mutex<()> = Mutex::new(());

fn sandbox() -> (MutexGuard<'static, ()>, tempfile::TempDir) {
    let lock = ENV.lock().unwrap_or_else(|e| e.into_inner());
    let d = tempfile::tempdir().unwrap();
    std::env::set_var("PERUSAL_HOME", d.path().join("data"));
    std::env::set_var("XDG_CONFIG_HOME", d.path().join("config"));
    std::fs::create_dir_all(settings_path().parent().unwrap()).unwrap();
    (lock, d)
}

/// Not TOML, and TOML with a value that does not fit: both load as the defaults.
const BROKEN: [&str; 2] = [
    "model = \"keep\"\nthis is not toml\n",
    "model = \"keep\"\ndiff_mode = \"sideways\"\n",
];

fn text() -> String {
    std::fs::read_to_string(settings_path()).unwrap()
}

#[test]
fn a_host_change_never_replaces_a_file_that_does_not_load() {
    let _env = sandbox();
    for broken in BROKEN {
        std::fs::write(settings_path(), broken).unwrap();
        assert!(accounts::add_host("git.corp", "gitlab").is_err());
        assert_eq!(text(), broken);
    }
}
