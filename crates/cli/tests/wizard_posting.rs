//! The ready step of a command that posts: where and as whom, and that the wizard's yes is the confirmation.
//! One test, alone in its file, because it points the providers at a mock host through the environment.
use perusal_cli::ctx::Tty;
use perusal_cli::output::SharedBuf;
use perusal_cli::wizard::prompt::{Asked, Item, Prompter, TextPrompt};
use perusal_cli::wizard::{self, Outcome};
use wiremock::matchers::{method, path_regex};
use wiremock::{Mock, MockServer, ResponseTemplate};

/// Answers every question with "leave it out", and yes only to the last one.
struct Yes;
impl Prompter for Yes {
    fn select(&mut self, _: &str, _: &str, items: &[Item], _: usize) -> Asked<usize> {
        Ok(items.iter().position(|i| i.label == "approve").unwrap_or(0))
    }
    fn multi_select(&mut self, _: &str, _: &str, _: &[Item]) -> Asked<Vec<usize>> {
        Ok(vec![])
    }
    fn text(&mut self, _: TextPrompt) -> Asked<String> {
        Ok(String::new())
    }
    fn confirm(&mut self, q: &str, _: &str, _: bool) -> Asked<bool> {
        Ok(q.starts_with("Run"))
    }
}

#[test]
fn says_where_and_as_whom_and_passes_the_yes_on() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let server = rt.block_on(MockServer::start());
    rt.block_on(
        Mock::given(method("GET"))
            .and(path_regex("/user$"))
            .respond_with(ResponseTemplate::new(200).set_body_string(r#"{"login":"sam-r"}"#))
            .mount(&server),
    );
    let d = tempfile::tempdir().unwrap();
    std::env::set_var("PERUSAL_API_BASE", server.uri());
    std::env::set_var("PERUSAL_TOKEN", "t");
    std::env::set_var("PERUSAL_NO_KEYRING", "1");
    std::env::set_var("HOME", d.path());
    std::env::set_var("PERUSAL_HOME", d.path());

    let db = d.path().join("db.sqlite");
    let argv = [
        "perusal-cli",
        "submit",
        "-r",
        "github.com/acme/web#12",
        "--db",
        db.to_str().unwrap(),
        "--wizard",
    ]
    .map(Into::into);
    let (mut out, mut err) = (SharedBuf::default(), SharedBuf::default());
    let tty = Tty {
        stdin: true,
        stdout: true,
        stderr: true,
    };
    let outcome = wizard::run(&argv, &mut out, &mut err, tty, &mut Yes);
    let text = err.text();
    assert!(
        text.contains("This posts to github.com/acme/web #12 as sam-r."),
        "{text}"
    );
    let Outcome::Run(argv) = outcome else {
        panic!("{outcome:?}\n{text}");
    };
    assert!(argv.iter().any(|a| a == "--yes"), "{argv:?}");
    // the command that is shown does not carry the yes: running it by hand asks
    assert!(!text.contains("--yes"));
}
