//! PER-63, PER-64, PER-65: what saving does to config files that do not parse, or that hold things this build does not know.
//! Its own binary, because it sets the config folder.
use perusal_app::mine::Saved;
use perusal_session::{config_dir, keymap_path, keys, save_mine_changes, update_settings};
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
    // Reset all, which used to delete the file
    assert!(keys::reset(false).is_err());
    // a rebind and putting one key back
    let why = keys::update(false, |m| keys::assign(m, "comment", "y")).unwrap_err();
    assert!(
        why.to_string().contains("keymap.toml does not load"),
        "{why}"
    );
    assert!(keys::update(false, |m| keys::restore(m, "comment", false)).is_err());
    assert_eq!(read(&keymap_path()), broken);
}

#[test]
fn a_key_change_keeps_what_others_bound() {
    let _env = sandbox();
    // another writer, after this one last looked
    std::fs::write(keymap_path(), "[keys]\nask_ai = \"i\"\n").unwrap();
    let (map, ()) = keys::update(false, |m| keys::assign(m, "comment", "y")).unwrap();
    assert_eq!(
        (map["ask_ai"].as_str(), map["comment"].as_str()),
        ("i", "y")
    );
    assert!(keys::update(false, |m| keys::assign(m, "finish", "i")).is_err());
    assert_eq!(keys::reset(false).unwrap()["ask_ai"], "a");
    assert!(!keymap_path().exists());
}

#[test]
fn filters_that_do_not_parse_are_not_overwritten() {
    let _env = sandbox();
    let path = config_dir().join("ui_state.toml");
    let broken = "query = \"mine\"\nthis is not toml\n";
    std::fs::write(&path, broken).unwrap();
    let seen = Saved::default();
    let shown = Saved {
        state: "all".into(),
        ..Default::default()
    };
    let why = save_mine_changes(&seen, &shown).unwrap_err();
    assert!(
        why.to_string().contains("ui_state.toml does not parse"),
        "{why}"
    );
    assert_eq!(read(&path), broken);
}

#[test]
fn a_filter_change_keeps_what_another_window_saved() {
    let _env = sandbox();
    let path = config_dir().join("ui_state.toml");
    std::fs::write(&path, "query = \"theirs\"\n").unwrap();
    let shown = Saved {
        state: "all".into(),
        ..Default::default()
    };
    save_mine_changes(&Saved::default(), &shown).unwrap();
    let now = perusal_session::load_mine_state();
    assert_eq!((now.query.as_str(), now.state.as_str()), ("theirs", "all"));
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

#[test]
fn a_change_to_one_entry_leaves_the_rest_as_written() {
    let _env = sandbox();
    let path = perusal_session::settings_path();
    let text = "hidden_controls = [\n    \"finish\", # too easy to hit\n    \"sort\",\n]\ncommits_height = 100.0\n\n[desktop_events]\nfrom_later = false # keep\n\n\
                [[hosts]]\nhost = \"git.gone\"\nkind = \"gitlab\"\n\n[[hosts]]\nhost = \"git.corp\"\nkind = \"gitlab\" # ours\nextra = 1\n\n\
                [[group_rules]]\nid = \"mine\"\nlabel = \"m\"\npattern = \"(?P<stem>x)\"\nenabled = true\ncolour = \"red\"\n";
    std::fs::write(&path, text).unwrap();
    let (changed, ()) = update_settings(|s| {
        s.set_hidden("sort", false);
        s.commits_height = None;
        s.desktop_events.insert("merged".into(), false);
        s.hosts.retain(|h| h.host != "git.gone");
        s.hosts
            .iter_mut()
            .filter(|h| h.host == "git.corp")
            .for_each(|h| h.kind = "github".into());
        s.group_rules
            .iter_mut()
            .filter(|r| r.id == "mine")
            .for_each(|r| r.enabled = false);
        Ok(())
    })
    .unwrap();
    let after = read(&path);
    for kept in [
        "# too easy to hit",
        "from_later = false # keep",
        "kind = \"github\" # ours",
        "extra = 1",
        "colour = \"red\"",
    ] {
        assert!(after.contains(kept), "lost {kept:?} in:\n{after}");
    }
    for gone in ["git.gone", "commits_height", "\"sort\""] {
        assert!(!after.contains(gone), "kept {gone:?} in:\n{after}");
    }
    assert_eq!(perusal_session::try_load_settings().unwrap(), changed);
}

#[test]
fn inline_lists_stay_readable_and_a_new_file_is_complete() {
    let _env = sandbox();
    let path = perusal_session::settings_path();
    let (made, ()) = update_settings(|s| {
        s.theme = "light".into();
        Ok(())
    })
    .unwrap();
    assert_eq!(read(&path), made.to_toml());
    std::fs::write(
        &path,
        "hosts = [{ host = \"git.corp\", kind = \"gitlab\", extra = 1 }]\n",
    )
    .unwrap();
    let (changed, ()) = update_settings(|s| {
        s.hosts.push(perusal_app::settings::HostCfg {
            host: "git.new".into(),
            kind: "github".into(),
        });
        Ok(())
    })
    .unwrap();
    assert!(read(&path).contains("extra = 1"), "{}", read(&path));
    assert_eq!(perusal_session::try_load_settings().unwrap(), changed);
}

// PER-70: what a successful save does to the parts of these files it did not change.

#[test]
fn a_key_change_keeps_comments_and_unknown_keys() {
    let _env = sandbox();
    std::fs::write(
        keymap_path(),
        "# my keys\nfrom_a_newer_build = 7\n\n[keys] # overrides\n# assistant\nask_ai = \"i\" # for insight\n\n[future_table]\nanswer = 42\n",
    )
    .unwrap();
    let kept = [
        "# my keys",
        "from_a_newer_build = 7",
        "[keys] # overrides",
        "# assistant",
        "ask_ai = \"i\" # for insight",
        "[future_table]",
        "answer = 42",
    ];
    let check = |step: &str| {
        let text = read(&keymap_path());
        for line in kept {
            assert!(text.contains(line), "{step} lost {line:?} in:\n{text}");
        }
    };
    let (map, ()) = keys::update(false, |m| keys::assign(m, "comment", "y")).unwrap();
    check("a rebind");
    assert_eq!(keys::load(false).unwrap(), map);
    let (map, _) = keys::update(false, |m| keys::restore(m, "comment", false)).unwrap();
    check("putting one key back");
    assert!(!read(&keymap_path()).contains("comment ="));
    assert_eq!(keys::load(false).unwrap(), map);
}

#[test]
fn resetting_keys_removes_the_overrides_and_keeps_the_rest() {
    let _env = sandbox();
    let text = "# my keys\n\n[keys]\ncomment = \"z\"\n\n[future_table]\nanswer = 42\n";
    for by_name in [false, true] {
        std::fs::write(keymap_path(), text).unwrap();
        if by_name {
            keys::reset_all().unwrap();
        } else {
            keys::reset(false).unwrap();
        }
        let after = read(&keymap_path());
        assert!(!after.contains("comment"), "{after}");
        for line in ["# my keys", "answer = 42"] {
            assert!(after.contains(line), "lost {line:?} in:\n{after}");
        }
    }
    // a file that does not load: `keys reset` drops its overrides
    std::fs::write(keymap_path(), "# mine\n[keys]\nbogus = \"z\"\n").unwrap();
    keys::reset_all().unwrap();
    assert!(read(&keymap_path()).contains("# mine"));
    assert!(keys::load(false).is_ok());
    // and removes one that is not TOML
    std::fs::write(keymap_path(), "this is not toml").unwrap();
    keys::reset_all().unwrap();
    assert!(!keymap_path().exists());
}

#[test]
fn inline_and_dotted_key_tables_stay_loadable() {
    let _env = sandbox();
    for text in [
        "keys = { ask_ai = \"i\" } # short\n",
        "keys.ask_ai = \"i\" # short\n",
    ] {
        std::fs::write(keymap_path(), text).unwrap();
        let (map, ()) = keys::update(false, |m| keys::assign(m, "comment", "y")).unwrap();
        assert_eq!(keys::load(false).unwrap(), map, "{}", read(&keymap_path()));
        assert!(read(&keymap_path()).contains("# short"));
        keys::reset(false).unwrap();
        assert_eq!(keys::load(false).unwrap(), keys::base(false));
    }
}

#[test]
fn a_rebind_from_the_window_is_spelled_as_the_cli_spells_it() {
    let _env = sandbox();
    // the window reports Enter as `enter`: putting it back must not count as a change
    keys::update(false, |m| keys::assign(m, "next_batch", "space")).unwrap();
    assert!(read(&keymap_path()).contains("next_batch = \"Space\""));
    let (map, ()) = keys::update(false, |m| keys::assign(m, "next_batch", "enter")).unwrap();
    assert_eq!(map, keys::base(false));
    assert!(!keymap_path().exists());
}

#[test]
fn a_filter_change_keeps_comments_and_unknown_keys() {
    let _env = sandbox();
    let path = config_dir().join("ui_state.toml");
    std::fs::write(
        &path,
        "# my filters\nfrom_a_newer_build = 7\nstate = \"open\" # default\nlabels = [\n    \"bug\", # first\n    \"ui\",\n]\n\n[future_table]\nanswer = 42\n",
    )
    .unwrap();
    let seen = perusal_session::load_mine_state();
    let mut shown = seen.clone();
    shown.state = "all".into();
    shown.labels = vec!["bug".into(), "docs".into()];
    shown.query = "x".into();
    save_mine_changes(&seen, &shown).unwrap();
    let text = read(&path);
    for line in [
        "# my filters",
        "from_a_newer_build = 7",
        "state = \"all\" # default",
        "# first",
        "[future_table]",
        "answer = 42",
    ] {
        assert!(text.contains(line), "lost {line:?} in:\n{text}");
    }
    assert_eq!(perusal_session::load_mine_state(), shown);
}
