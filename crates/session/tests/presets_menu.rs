//! PER-42: presets saved elsewhere show when the presets menu opens. Its own binary, because it sets the config folder.
use perusal_core::presets::Preset;
use perusal_session::{
    project_presets, save_presets, toggle_presets_menu, try_load_presets, Model,
};

#[test]
fn opening_the_presets_menu_reads_what_another_process_saved() {
    let d = tempfile::tempdir().unwrap();
    std::env::set_var("PERUSAL_HOME", d.path().join("data"));
    std::env::set_var("XDG_CONFIG_HOME", d.path().join("config"));
    let repo = d.path().join("repo");
    std::fs::create_dir(&repo).unwrap();
    for args in [
        &["init", "-q", "-b", "main"][..],
        &["commit", "-qm", "base", "--allow-empty"],
        &["checkout", "-qb", "work"],
        &["commit", "-qm", "work", "--allow-empty"],
    ] {
        let id = ["-c", "user.name=t", "-c", "user.email=t@t"];
        perusal_gitops::git(&repo, &[&id[..], args].concat()).unwrap();
    }
    let m = Model::open_local(&repo, "work", None).unwrap();
    let (mut presets, project) = project_presets(&m);
    let mut open = false;

    // the CLI or another window saves one while the review is on screen
    let mut other = try_load_presets().unwrap();
    other.save(Some(&project), "from-cli", Preset::default());
    other.save(None, "global-from-cli", Preset::default());
    save_presets(&other);

    toggle_presets_menu(&m, &mut open, &mut presets);
    assert!(open);
    let key = perusal_core::presets::normalize_remote(&project);
    assert!(presets.projects[&key].presets.contains_key("from-cli"));
    assert!(presets.global.presets.contains_key("global-from-cli"));

    // and one removed elsewhere is gone the next time
    toggle_presets_menu(&m, &mut open, &mut presets);
    assert!(!open);
    save_presets(&Default::default());
    toggle_presets_menu(&m, &mut open, &mut presets);
    assert!(presets.projects.is_empty() && presets.global.presets.is_empty());
}
