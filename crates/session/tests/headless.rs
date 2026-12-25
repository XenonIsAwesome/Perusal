//! Headless behaviour of the session layer against a temp directory. The functions read process-wide environment variables, so the
//! tests share one lock and each points PERUSAL_HOME / XDG_CONFIG_HOME / PERUSAL_DB at its own folder.
use perusal_session as s;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

static ENV: Mutex<()> = Mutex::new(());

fn sandbox(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("perusal-session-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    std::fs::create_dir_all(d.join("data")).unwrap();
    std::env::set_var("PERUSAL_HOME", d.join("data"));
    std::env::set_var("XDG_CONFIG_HOME", d.join("config"));
    std::env::set_var("PERUSAL_DB", d.join("data").join("test.sqlite"));
    std::env::remove_var("PERUSAL_TOKEN");
    d
}
fn git(dir: &Path, a: &[&str]) {
    let o = std::process::Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@t"])
        .args(a)
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(
        o.status.success(),
        "git {a:?}: {}",
        String::from_utf8_lossy(&o.stderr)
    );
}
fn repo(root: &Path) -> PathBuf {
    let dir = root.join("repo");
    std::fs::create_dir_all(&dir).unwrap();
    git(&dir, &["init", "-q", "-b", "main"]);
    std::fs::write(dir.join("a.txt"), "one\n").unwrap();
    git(&dir, &["add", "."]);
    git(&dir, &["commit", "-qm", "base"]);
    git(&dir, &["checkout", "-qb", "feature"]);
    std::fs::write(dir.join("a.txt"), "one\ntwo\n").unwrap();
    std::fs::write(dir.join("b.txt"), "new\n").unwrap();
    git(&dir, &["add", "."]);
    git(&dir, &["commit", "-qm", "change"]);
    dir
}

#[test]
fn open_local_opens_a_branch_review() {
    let _g = ENV.lock().unwrap_or_else(|e| e.into_inner());
    let root = sandbox("open-local");
    let dir = repo(&root);
    let m = s::Model::open_local(&dir, "feature", None).unwrap();
    assert_eq!(m.branch, "feature");
    assert_eq!(m.title, "feature (local)");
    assert!(m.mr.is_none() && m.remote.is_none());
    let mut paths: Vec<_> = m.vm.files.iter().map(|f| f.path.clone()).collect();
    paths.sort();
    assert_eq!(paths, ["a.txt", "b.txt"]);
    // the same review comes back through its stored key
    let key = format!("local:{}#feature", dir.canonicalize().unwrap().display());
    assert_eq!(s::Model::reopen(&key).unwrap().vm.review, m.vm.review);
}

#[test]
fn open_local_errors_are_typed() {
    let _g = ENV.lock().unwrap_or_else(|e| e.into_inner());
    let root = sandbox("open-local-err");
    let plain = root.join("plain");
    std::fs::create_dir_all(&plain).unwrap();
    assert_eq!(
        s::Model::open_local(&plain, "x", None)
            .err()
            .unwrap()
            .kind(),
        s::ErrorKind::InvalidInput
    );
    assert_eq!(
        s::Model::open_local(&root.join("missing"), "x", None)
            .err()
            .unwrap()
            .kind(),
        s::ErrorKind::NotFound
    );
    let dir = repo(&root);
    let e = s::Model::open_local(&dir, "no-such-branch", None)
        .err()
        .unwrap();
    assert_eq!(e.kind(), s::ErrorKind::InvalidInput, "{e}");
    assert_eq!(
        s::Model::reopen("weird:key").err().unwrap().kind(),
        s::ErrorKind::InvalidInput
    );
    assert_eq!(
        s::Model::open_remote("http://x/y").err().unwrap().kind(),
        s::ErrorKind::InvalidInput
    );
}

#[test]
fn settings_round_trip() {
    let _g = ENV.lock().unwrap_or_else(|e| e.into_inner());
    sandbox("settings");
    assert_eq!(
        s::load_settings().to_toml(),
        perusal_app::settings::Settings::default().to_toml()
    );
    let mut st = s::load_settings();
    st.theme = "midnight".into();
    st.model = "some-model".into();
    s::update_settings(|disk| {
        *disk = st.clone();
        Ok(())
    })
    .unwrap();
    assert!(s::settings_path().exists());
    let back = s::load_settings();
    assert_eq!(
        (back.theme.as_str(), back.model.as_str()),
        ("midnight", "some-model")
    );
}

#[test]
fn presets_round_trip_and_bad_file() {
    let _g = ENV.lock().unwrap_or_else(|e| e.into_inner());
    sandbox("presets");
    assert!(s::try_load_presets().unwrap().global.presets.is_empty());
    let mut p = s::load_presets();
    p.save(
        None,
        "big",
        perusal_core::presets::Preset {
            filter: "additions > 100".into(),
            sort: "path".into(),
        },
    );
    p.set_default(None, Some("big"));
    s::update_presets(|disk| *disk = p.clone()).unwrap();
    let back = s::try_load_presets().unwrap();
    assert_eq!(back.global.presets["big"].filter, "additions > 100");
    assert_eq!(back.global.default.as_deref(), Some("big"));
    std::fs::write(s::presets_path(), "global = [").unwrap();
    assert_eq!(
        s::try_load_presets().unwrap_err().kind(),
        s::ErrorKind::InvalidInput
    );
    assert!(s::load_presets().global.presets.is_empty());
}

#[test]
fn keymap_round_trip() {
    let _g = ENV.lock().unwrap_or_else(|e| e.into_inner());
    sandbox("keymap");
    let (mut map, warn) = s::load_keymap(false);
    assert!(warn.is_none());
    let (k, _) = map
        .iter()
        .next()
        .map(|(k, v)| (k.clone(), v.clone()))
        .unwrap();
    map.insert(k.clone(), "ctrl-alt-9".into());
    s::save_keymap(&map, false).unwrap();
    assert_eq!(s::load_keymap(false).0[&k], "ctrl-alt-9");
}

#[test]
fn tokens_come_from_the_store_then_the_environment() {
    let _g = ENV.lock().unwrap_or_else(|e| e.into_inner());
    sandbox("tokens");
    assert_eq!(s::token_for("example.test"), None);
    std::env::set_var("PERUSAL_TOKEN", "from-env");
    assert_eq!(s::token_for("example.test").as_deref(), Some("from-env"));
    std::env::remove_var("PERUSAL_TOKEN");
    // without a token a host action says which host to sign in to
    let mr = perusal_providers::MrRef {
        kind: perusal_providers::Kind::GitHub,
        host: "example.test".into(),
        project: "o/r".into(),
        number: 1,
    };
    match s::host_action(
        &mr,
        s::HostAct::Resolve {
            thread: "t".into(),
            resolved: true,
        },
    ) {
        Err(s::Error::AuthRequired { host, .. }) => assert_eq!(host, "example.test"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn error_codes_are_stable() {
    let codes: Vec<_> = [
        s::ErrorKind::InvalidInput,
        s::ErrorKind::NotFound,
        s::ErrorKind::AuthRequired,
        s::ErrorKind::Offline,
        s::ErrorKind::RateLimited,
        s::ErrorKind::HeadMoved,
        s::ErrorKind::HostRefused,
        s::ErrorKind::Internal,
    ]
    .iter()
    .map(|k| k.code())
    .collect();
    assert_eq!(
        codes,
        [
            "invalid_input",
            "not_found",
            "auth_required",
            "offline",
            "rate_limited",
            "head_moved",
            "host_refused",
            "internal"
        ]
    );
}

#[test]
fn run_gen_rejects_an_empty_request() {
    let st = perusal_app::settings::Settings::default();
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let e = s::run_gen(&st, perusal_agents::GenKind::Filter, "   ", &cancel).unwrap_err();
    assert_eq!(e.kind(), s::ErrorKind::InvalidInput);
}

#[test]
fn project_of_a_local_repo_without_origin_is_its_path() {
    let _g = ENV.lock().unwrap_or_else(|e| e.into_inner());
    let root = sandbox("project");
    let dir = repo(&root);
    let m = s::Model::open_local(&dir, "feature", None).unwrap();
    assert_eq!(s::project_of(&m), dir.display().to_string());
}

/// The app saves a project preset, the CLI looks it up (and the other way round) through the shared presets.toml.
fn assert_preset_crosses(app_project: &str, cli_project: &str) {
    use perusal_core::presets::{normalize_remote, Preset};
    for (saver, loader) in [(app_project, cli_project), (cli_project, app_project)] {
        let preset = Preset {
            filter: "!viewed".into(),
            sort: "name".into(),
        };
        let mut p = perusal_core::presets::Presets::default();
        p.save(Some(saver), "mine", preset.clone());
        s::update_presets(|disk| *disk = p.clone()).unwrap();
        let loaded = s::try_load_presets().unwrap();
        let found = loaded
            .projects
            .get(&normalize_remote(loader))
            .and_then(|scope| scope.presets.get("mine"));
        assert_eq!(
            found,
            Some(&preset),
            "saved as {saver}, looked up as {loader}"
        );
    }
}

#[test]
fn project_preset_of_a_remote_request_crosses_between_app_and_cli() {
    let _g = ENV.lock().unwrap_or_else(|e| e.into_inner());
    let root = sandbox("preset-remote");
    let dir = repo(&root);
    for url in [
        "https://github.com/Octo/Repo/pull/12",
        "https://git.acme.dev/g/sub/p/-/merge_requests/9",
    ] {
        // what `Model::open_remote` sets on the model, without a host to talk to
        let mr = perusal_providers::parse_mr_url(url).unwrap();
        let mut m = s::Model::open_local(&dir, "feature", None).unwrap();
        m.remote = Some(s::canonical(&mr));
        m.mr = Some(mr.clone());
        assert_preset_crosses(&s::project_of(&m), &s::remote_review::project_of(&mr));
    }
}

#[test]
fn project_preset_of_a_repo_without_origin_crosses_however_the_path_is_spelled() {
    let _g = ENV.lock().unwrap_or_else(|e| e.into_inner());
    let root = sandbox("preset-local");
    let dir = repo(&root).canonicalize().unwrap();
    let link = root.join("link");
    std::os::unix::fs::symlink(&dir, &link).unwrap();
    let up = "../".repeat(std::env::current_dir().unwrap().components().count() - 1);
    let relative = PathBuf::from(up).join(dir.strip_prefix("/").unwrap());
    assert!(relative.is_relative() && relative.is_dir());
    // the CLI works on the canonical path of the repository it is in
    let cli = s::local::project_of_repo(&dir);
    for spelling in [relative, link] {
        let m = s::Model::open_local(&spelling, "feature", None).unwrap();
        assert_preset_crosses(&s::project_of(&m), &cli);
        // and the CLI given that same spelling (`-r <path>:<branch>`) agrees
        assert_eq!(s::local::project_of_repo(&spelling), cli);
    }
}

#[test]
fn project_presets_saved_under_a_symlinked_path_are_still_found() {
    let _g = ENV.lock().unwrap_or_else(|e| e.into_inner());
    let root = sandbox("preset-legacy");
    let dir = repo(&root).canonicalize().unwrap();
    let link = root.join("link");
    std::os::unix::fs::symlink(&dir, &link).unwrap();
    let mut old = perusal_core::presets::Presets::default();
    old.save(
        Some(&link.display().to_string()),
        "mine",
        Default::default(),
    );
    s::update_presets(|disk| *disk = old.clone()).unwrap();
    let m = s::Model::open_local(&link, "feature", None).unwrap();
    let (presets, project, _) = s::project_presets(&m);
    assert_eq!(project, dir.display().to_string());
    let key = perusal_core::presets::normalize_remote(&project);
    assert!(presets.projects[&key].presets.contains_key("mine"));
    assert_eq!(presets.projects.len(), 1);
    // written back, so the CLI (which never sees the symlink) finds them
    assert!(s::load_presets().projects[&key]
        .presets
        .contains_key("mine"));
}
