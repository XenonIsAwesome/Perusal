//! PER-63, PER-64, PER-65: what saving does to config files that do not parse, or that hold things this build does not know.
//! Its own binary, because it sets the config folder.
use perusal_session::{config_dir, keymap_path, save_keymap, save_mine_state, update_settings};
use std::sync::{Mutex, MutexGuard};

static ENV: Mutex<()> = Mutex::new(());

fn sandbox() -> (MutexGuard<'static, ()>, tempfile::TempDir) {
    let lock = ENV.lock().unwrap_or_else(|e| e.into_inner());
    let d = tempfile::tempdir().unwrap();
    std::env::set_var("PERUSAL_HOME", d.path().join("data"));
    std::env::set_var("XDG_CONFIG_HOME", d.path().join("config"));
    std::fs::create_dir_all(config_dir()).unwrap();
    (lock, d)
}

fn read(p: &std::path::Path) -> String {
    std::fs::read_to_string(p).unwrap_or_default()
}

#[test]
fn a_keymap_that_does_not_load_is_neither_replaced_nor_deleted() {
    let _env = sandbox();
    let broken = "[keys]\ncomment = \"z\"\nthis is not toml\n";
    std::fs::write(keymap_path(), broken).unwrap();
    let mut map = perusal_app::keymap::default_map();
    // Reset all: the map has no overrides, which used to delete the file
    assert!(save_keymap(&map, false).is_err());
    assert_eq!(read(&keymap_path()), broken);
    // a rebind
    map.insert("comment".into(), "y".into());
    assert!(save_keymap(&map, false).is_err());
    assert_eq!(read(&keymap_path()), broken);
}

#[test]
fn filters_that_do_not_parse_are_not_overwritten() {
    let _env = sandbox();
    let path = config_dir().join("ui_state.toml");
    let broken = "query = \"mine\"\nthis is not toml\n";
    std::fs::write(&path, broken).unwrap();
    save_mine_state(&Default::default());
    assert_eq!(read(&path), broken);
}

#[test]
fn a_settings_save_keeps_comments_and_unknown_keys() {
    let _env = sandbox();
    let path = perusal_session::settings_path();
    let kept = [
        "# my settings",
        "from_a_newer_build = 7",
        "theme = \"light\" # easy on the eyes",
        "\"future_control\"",
        "# the work host",
        "proxy = \"http://proxy.corp\"",
        "[future_table]",
        "answer = 42",
    ];
    std::fs::write(
        &path,
        "# my settings\nfrom_a_newer_build = 7\ntheme = \"dark\" # easy on the eyes\nhidden_controls = [\"future_control\"]\n\n\
         # the work host\n[[hosts]]\nhost = \"git.corp\"\nkind = \"gitlab\"\nproxy = \"http://proxy.corp\"\n\n[future_table]\nanswer = 42\n",
    )
    .unwrap();
    update_settings(|s| {
        s.theme = "light".into();
        s.set_hidden("sort", true);
        s.hosts.push(perusal_app::settings::HostCfg {
            host: "git.new".into(),
            kind: "github".into(),
        });
        Ok(())
    })
    .unwrap();
    let text = read(&path);
    for line in kept {
        assert!(text.contains(line), "lost {line:?} in:\n{text}");
    }
    let s = perusal_session::try_load_settings().unwrap();
    assert_eq!(s.theme, "light");
    assert!(s.hidden("sort"));
    assert!(["git.corp", "git.new"]
        .iter()
        .all(|h| s.hosts.iter().any(|x| x.host == *h)));
}
