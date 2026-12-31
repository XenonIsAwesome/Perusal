//! PER-48: a caller that runs `ai` in its own process gets Ctrl+C and SIGTERM back when the run ends. The signals end this
//! process, so the test runs itself again as a child and looks at how the child died.
mod common;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::ExitStatusExt;
use std::process::Command;

const CHILD: &str = "PERUSAL_TEST_SIGNAL_CHILD";

#[test]
fn signals_end_the_caller_again_after_an_ai_run() {
    if let Ok(signal) = std::env::var(CHILD) {
        let args = ["perusal-cli", "ai", "generate", "filter", "additions"];
        let code = perusal_cli::app::run(
            args.map(Into::into).to_vec(),
            perusal_cli::app::Io {
                out: Box::new(std::io::sink()),
                err: Box::new(std::io::stderr()),
                tty: Default::default(),
            },
        );
        assert_eq!(code, 0, "the run itself failed");
        let sent = Command::new("kill")
            .args([format!("-{signal}"), std::process::id().to_string()])
            .status()
            .unwrap();
        assert!(sent.success());
        std::thread::sleep(std::time::Duration::from_secs(2));
        return; // still alive: the parent fails
    }
    let home = tempfile::tempdir().unwrap();
    let agent = home.path().join("fake_agent.sh");
    std::fs::write(&agent, include_str!("fixtures/fake_agent.sh")).unwrap();
    std::fs::set_permissions(&agent, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::write(home.path().join("answer"), r#"{"filter": "additions > 0"}"#).unwrap();
    let config = home.path().join(".config/perusal");
    std::fs::create_dir_all(&config).unwrap();
    std::fs::write(
        config.join("settings.toml"),
        format!("agent = \"codex\"\nagent_path = \"{}\"\n", agent.display()),
    )
    .unwrap();
    for (signal, number) in [("INT", 2), ("TERM", 15), ("HUP", 1)] {
        let o = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "signals_end_the_caller_again_after_an_ai_run"])
            .env(CHILD, signal)
            .env("HOME", home.path())
            .env_remove("XDG_CONFIG_HOME")
            .env_remove("PERUSAL_HOME")
            .env_remove("PERUSAL_AI_SNAPSHOT")
            .current_dir(home.path())
            .output()
            .unwrap();
        assert_eq!(
            o.status.signal(),
            Some(number),
            "SIG{signal} no longer ends the caller: {}",
            String::from_utf8_lossy(&o.stderr)
        );
    }
}
