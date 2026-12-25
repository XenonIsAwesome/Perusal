//! PER-59: what saving does to a settings.toml that others write, or that does not load.
//! Its own binary, because it sets the config folder.
use perusal_session::{
    accounts, ai, load_settings, save_settings_changes, settings_path, try_load_settings,
    update_settings, ErrorKind,
};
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

#[test]
fn nothing_replaces_a_file_that_does_not_load() {
    let _env = sandbox();
    for broken in BROKEN {
        let _ = std::fs::remove_file(settings_path());
        let mut saved = load_settings();
        let mut shown = saved.clone();
        std::fs::write(settings_path(), broken).unwrap();
        shown.theme = "light".into();
        let why = save_settings_changes(&mut saved, &mut shown).unwrap_err();
        assert_eq!(why.kind(), ErrorKind::InvalidInput);
        assert!(
            why.to_string().contains("settings.toml does not load"),
            "{why}"
        );
        assert!(accounts::remove_host("git.corp").is_err());
        assert!(ai::add_generated_rule("x", "(?P<stem>x)").is_err());
        assert_eq!(text(), broken);
        // the change is still pending, and goes out once the file is fixed
        std::fs::write(settings_path(), "model = \"fixed\"\n").unwrap();
        save_settings_changes(&mut saved, &mut shown).unwrap();
        let disk = try_load_settings().unwrap();
        assert_eq!(
            (disk.theme.as_str(), disk.model.as_str()),
            ("light", "fixed")
        );
    }
}

#[test]
fn a_file_that_cannot_be_read_is_not_replaced() {
    let _env = sandbox();
    let bytes = [0xff, 0xfe, b'x'];
    std::fs::write(settings_path(), bytes).unwrap();
    assert_eq!(try_load_settings().unwrap_err().kind(), ErrorKind::Internal);
    assert!(accounts::add_host("git.corp", "gitlab").is_err());
    assert_eq!(std::fs::read(settings_path()).unwrap(), bytes);
}

#[test]
fn the_apps_save_keeps_what_was_changed_elsewhere() {
    let _env = sandbox();
    let mut saved = load_settings();
    let mut shown = saved.clone();
    accounts::add_host("git.corp", "gitlab").unwrap();
    update_settings(|s| {
        s.model = "from-cli".into();
        Ok(())
    })
    .unwrap();
    shown.theme = "light".into();
    save_settings_changes(&mut saved, &mut shown).unwrap();
    let disk = try_load_settings().unwrap();
    assert_eq!(
        (disk.theme.as_str(), disk.model.as_str()),
        ("light", "from-cli")
    );
    assert!(disk.hosts.iter().any(|h| h.host == "git.corp"));
    // and the app now shows both
    assert_eq!(shown, disk);
    assert_eq!(saved, disk);
}

#[test]
fn a_change_that_fails_or_changes_nothing_writes_nothing() {
    let _env = sandbox();
    assert!(accounts::remove_host("nope.example").is_err());
    let mut saved = load_settings();
    let mut shown = saved.clone();
    save_settings_changes(&mut saved, &mut shown).unwrap();
    assert!(!settings_path().exists());
}
