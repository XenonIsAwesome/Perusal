//! PER-56, PER-57: what the app's preset edits do to a presets.toml that others write, or that does not parse.
//! Its own binary, because it sets the config folder.
use perusal_core::presets::{Preset, Presets};
use perusal_session::{
    delete_preset, load_presets, presets_path, save_preset, set_preset_default, try_load_presets,
};
use std::sync::{Mutex, MutexGuard};

static ENV: Mutex<()> = Mutex::new(());

fn sandbox() -> (MutexGuard<'static, ()>, tempfile::TempDir) {
    let lock = ENV.lock().unwrap_or_else(|e| e.into_inner());
    let d = tempfile::tempdir().unwrap();
    std::env::set_var("PERUSAL_HOME", d.path().join("data"));
    std::env::set_var("XDG_CONFIG_HOME", d.path().join("config"));
    std::fs::create_dir_all(presets_path().parent().unwrap()).unwrap();
    (lock, d)
}

fn preset(filter: &str) -> Preset {
    Preset {
        filter: filter.into(),
        sort: String::new(),
    }
}

/// The CLI or another window writes the file while the app holds an older copy.
fn elsewhere(change: impl FnOnce(&mut Presets)) {
    let mut p = try_load_presets().unwrap();
    change(&mut p);
    std::fs::write(presets_path(), p.to_toml()).unwrap();
}

fn names(p: &Presets) -> Vec<&str> {
    p.global.presets.keys().map(String::as_str).collect()
}

#[test]
fn saving_keeps_what_was_saved_elsewhere() {
    let _env = sandbox();
    let mut shown = load_presets();
    elsewhere(|p| p.save(None, "from-cli", preset("a")));
    save_preset(&mut shown, None, "from-app", preset("b")).unwrap();
    assert_eq!(
        names(&try_load_presets().unwrap()),
        ["from-app", "from-cli"]
    );
    // and the app now shows both
    assert_eq!(names(&shown), ["from-app", "from-cli"]);
}

#[test]
fn starring_keeps_what_was_saved_elsewhere() {
    let _env = sandbox();
    let mut shown = load_presets();
    save_preset(&mut shown, None, "mine", preset("a")).unwrap();
    elsewhere(|p| p.save(None, "from-cli", preset("b")));
    set_preset_default(&mut shown, None, "mine", true).unwrap();
    let disk = try_load_presets().unwrap();
    assert_eq!(names(&disk), ["from-cli", "mine"]);
    assert_eq!(disk.global.default.as_deref(), Some("mine"));
}

#[test]
fn unstarring_leaves_a_default_chosen_elsewhere() {
    let _env = sandbox();
    let mut shown = load_presets();
    save_preset(&mut shown, None, "mine", preset("a")).unwrap();
    set_preset_default(&mut shown, None, "mine", true).unwrap();
    elsewhere(|p| {
        p.save(None, "from-cli", preset("b"));
        p.set_default(None, Some("from-cli"));
    });
    set_preset_default(&mut shown, None, "mine", false).unwrap();
    let disk = try_load_presets().unwrap();
    assert_eq!(disk.global.default.as_deref(), Some("from-cli"));
}

#[test]
fn starring_a_preset_deleted_elsewhere_sets_no_default() {
    let _env = sandbox();
    let mut shown = load_presets();
    save_preset(&mut shown, None, "gone", preset("a")).unwrap();
    elsewhere(|p| p.global.presets.clear());
    set_preset_default(&mut shown, None, "gone", true).unwrap();
    assert_eq!(try_load_presets().unwrap().global.default, None);
    assert!(names(&shown).is_empty());
}

#[test]
fn deleting_keeps_what_was_saved_elsewhere() {
    let _env = sandbox();
    let mut shown = load_presets();
    save_preset(&mut shown, Some("https://h/o/r"), "mine", preset("a")).unwrap();
    elsewhere(|p| {
        p.save(Some("https://h/o/r"), "from-cli", preset("b"));
        p.save(None, "global-from-cli", preset("c"));
    });
    delete_preset(&mut shown, Some("https://h/o/r"), "mine").unwrap();
    let disk = try_load_presets().unwrap();
    let project: Vec<_> = disk.projects["h/o/r"].presets.keys().collect();
    assert_eq!(project, ["from-cli"]);
    assert_eq!(names(&disk), ["global-from-cli"]);
}

#[test]
fn no_edit_replaces_a_file_that_does_not_parse() {
    let _env = sandbox();
    // one stray bracket in an otherwise full file
    let broken = "[global.presets.precious]\nfilter = \"a\"\nsort = [\n";
    std::fs::write(presets_path(), broken).unwrap();
    let mut shown = load_presets();
    let results = [
        save_preset(&mut shown, None, "new", preset("b")),
        set_preset_default(&mut shown, None, "new", true),
        delete_preset(&mut shown, None, "new"),
    ];
    assert_eq!(std::fs::read_to_string(presets_path()).unwrap(), broken);
    for r in results {
        let message = r.unwrap_err().to_string();
        assert!(message.contains("presets.toml"), "{message}");
    }
}

#[test]
fn writers_at_the_same_time_all_survive() {
    let _env = sandbox();
    std::thread::scope(|s| {
        for i in 0..16 {
            s.spawn(move || {
                save_preset(&mut Presets::default(), None, &format!("p{i}"), preset("a")).unwrap()
            });
        }
    });
    assert_eq!(try_load_presets().unwrap().global.presets.len(), 16);
}

#[test]
fn a_symlinked_presets_file_stays_a_symlink() {
    let (_lock, d) = sandbox();
    let real = d.path().join("dotfiles.toml");
    std::fs::write(&real, "").unwrap();
    std::os::unix::fs::symlink(&real, presets_path()).unwrap();
    save_preset(&mut Presets::default(), None, "mine", preset("a")).unwrap();
    assert!(presets_path().is_symlink());
    assert!(std::fs::read_to_string(real).unwrap().contains("mine"));
}

#[test]
fn a_save_keeps_comments_and_keys_this_build_does_not_know() {
    let _env = sandbox();
    let mut shown = load_presets();
    save_preset(&mut shown, None, "old", preset("a")).unwrap();
    let written = std::fs::read_to_string(presets_path()).unwrap();
    std::fs::write(
        presets_path(),
        format!(
            "# mine\nunknown_key = 1\n{written}\n[global.presets.old.extra]\nnote = \"later\"\n"
        ),
    )
    .unwrap();
    save_preset(&mut shown, None, "new", preset("b")).unwrap();
    let text = std::fs::read_to_string(presets_path()).unwrap();
    for kept in ["# mine", "unknown_key = 1", "note = \"later\""] {
        assert!(text.contains(kept), "lost {kept}: {text}");
    }
    assert_eq!(names(&try_load_presets().unwrap()), ["new", "old"]);
}
