//! perusal:// deep links and single-instance hand-off over a Unix socket.
use perusal_core::brand::DEEP_LINK_SCHEME;
use std::io::{Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;

fn unpercent(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            out.push(u8::from_str_radix(s.get(i + 1..i + 3)?, 16).ok()?);
            i += 3
        } else {
            out.push(b[i]);
            i += 1
        }
    }
    String::from_utf8(out).ok()
}

/// A deep link only opens an https MR URL for viewing; anything else is rejected.
pub fn parse(link: &str) -> Result<String, String> {
    let rest = link
        .strip_prefix(&format!("{DEEP_LINK_SCHEME}://open?url="))
        .ok_or("not a perusal://open link")?;
    let url = unpercent(rest).ok_or("bad percent-encoding")?;
    if !url.starts_with("https://") || url.contains(char::is_whitespace) {
        return Err("only https MR URLs are accepted".into());
    }
    perusal_providers_check(&url)?;
    Ok(url)
}
fn perusal_providers_check(url: &str) -> Result<(), String> {
    if url.contains("/pull/") || url.contains("/-/merge_requests/") {
        Ok(())
    } else {
        Err("not a merge request or pull request URL".into())
    }
}

/// Tries to hand `link` to a running instance. Returns Ok(true) if one accepted it (caller should exit).
pub fn send_to_running(sock: &Path, link: &str) -> std::io::Result<bool> {
    match UnixStream::connect(sock) {
        Ok(mut s) => {
            s.write_all(link.as_bytes())?;
            Ok(true)
        }
        Err(_) => Ok(false),
    }
}

/// What `perusal-cli gui` says to a running instance over the socket. Only links come from outside (the `perusal://` handler passes
/// through [`url_from_arg`] in the app's `main`), so the other messages cannot be sent by a web page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Message {
    /// Open this https MR/PR URL.
    Open(String),
    /// Open a local branch review.
    OpenLocal {
        repo: String,
        branch: String,
        base: Option<String>,
    },
    /// The shared database changed: read it again.
    Refresh,
    /// A connection that said nothing (somebody checking whether the app is running).
    Nothing,
}

const REFRESH: &str = "perusal:refresh";
const LOCAL: &str = "perusal:local";

impl Message {
    /// The text sent over the socket.
    pub fn encode(&self) -> String {
        match self {
            Message::Open(url) => url.clone(),
            Message::OpenLocal { repo, branch, base } => format!(
                "{LOCAL}\t{repo}\t{branch}\t{}",
                base.as_deref().unwrap_or("")
            ),
            Message::Refresh => REFRESH.into(),
            Message::Nothing => String::new(),
        }
    }

    pub fn parse(text: &str) -> Result<Message, String> {
        let t = text.trim_end_matches(['\n', '\r']);
        if t.is_empty() {
            return Ok(Message::Nothing);
        }
        if t == REFRESH {
            return Ok(Message::Refresh);
        }
        if let Some(rest) = t.strip_prefix(LOCAL).and_then(|r| r.strip_prefix('\t')) {
            let mut p = rest.split('\t');
            return match (p.next(), p.next(), p.next()) {
                (Some(r), Some(b), base) if !r.is_empty() && !b.is_empty() => {
                    Ok(Message::OpenLocal {
                        repo: r.into(),
                        branch: b.into(),
                        base: base.filter(|s| !s.is_empty()).map(String::from),
                    })
                }
                _ => Err("incomplete local review message".into()),
            };
        }
        url_from_arg(t.trim()).map(Message::Open)
    }
}

/// Whether an instance is listening. It receives an empty message, which it ignores.
pub fn is_running(sock: &Path) -> bool {
    UnixStream::connect(sock).is_ok()
}

/// Becomes the running instance: returns a listener (stale socket files are replaced).
pub fn listen(sock: &Path) -> std::io::Result<UnixListener> {
    let _ = std::fs::remove_file(sock);
    UnixListener::bind(sock)
}

pub fn accept_one(l: &UnixListener) -> std::io::Result<String> {
    let (s, _) = l.accept()?;
    let mut b = String::new();
    s.take(8192).read_to_string(&mut b)?;
    Ok(b)
}

/// What a second launch hands over: a `perusal://` link or a plain https MR URL. Returns the https URL to open.
pub fn url_from_arg(arg: &str) -> Result<String, String> {
    if arg.starts_with(&format!("{DEEP_LINK_SCHEME}://")) {
        parse(arg)
    } else if arg.starts_with("https://") && !arg.contains(char::is_whitespace) {
        perusal_providers_check(arg).map(|_| arg.to_string())
    } else {
        Err("not a link Perusal opens".into())
    }
}

/// Where the running instance listens (mode 0600 inside the user's data dir).
pub fn socket_path(data_dir: &Path) -> std::path::PathBuf {
    data_dir.join("perusal.sock")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parses_and_rejects() {
        let l = perusal_core::brand::deep_link_for("https://github.com/o/r/pull/3");
        assert_eq!(parse(&l).unwrap(), "https://github.com/o/r/pull/3");
        assert!(parse("perusal://open?url=http%3A%2F%2Fgithub.com%2Fo%2Fr%2Fpull%2F3").is_err());
        assert!(parse("perusal://open?url=javascript%3Aalert(1)").is_err());
        assert!(parse("perusal://submit?url=x").is_err());
        assert!(parse("perusal://open?url=https%3A%2F%2Fgithub.com%2Fo%2Fr").is_err());
    }
    #[test]
    fn args_are_validated() {
        assert_eq!(
            url_from_arg("https://gitlab.com/g/p/-/merge_requests/9").unwrap(),
            "https://gitlab.com/g/p/-/merge_requests/9"
        );
        assert!(url_from_arg("https://example.com/x").is_err());
        assert!(url_from_arg("file:///etc/passwd").is_err());
        assert!(
            url_from_arg("perusal://open?url=https%3A%2F%2Fgithub.com%2Fo%2Fr%2Fpull%2F1").is_ok()
        );
    }
    #[test]
    fn messages_round_trip() {
        for m in [
            Message::Refresh,
            Message::Nothing,
            Message::OpenLocal {
                repo: "/a b/r".into(),
                branch: "f/x".into(),
                base: None,
            },
            Message::OpenLocal {
                repo: "/r".into(),
                branch: "f".into(),
                base: Some("abc".into()),
            },
            Message::Open("https://github.com/o/r/pull/1".into()),
        ] {
            assert_eq!(Message::parse(&m.encode()).unwrap(), m);
        }
        assert!(Message::parse("perusal:local\tonly").is_err());
        assert!(Message::parse("nonsense").is_err());
        // a web link can never turn into a refresh or a local open
        assert!(url_from_arg("perusal:refresh").is_err());
        assert!(url_from_arg("perusal:local\t/r\tb\t").is_err());
    }
    #[test]
    fn second_launch_hands_over() {
        let sock = std::env::temp_dir().join(format!("perusal-{}.sock", std::process::id()));
        assert!(!send_to_running(&sock, "x").unwrap()); // no instance yet
        let l = listen(&sock).unwrap();
        let s2 = sock.clone();
        let h = std::thread::spawn(move || send_to_running(&s2, "perusal://open?url=a").unwrap());
        assert_eq!(accept_one(&l).unwrap(), "perusal://open?url=a");
        assert!(h.join().unwrap());
        let _ = std::fs::remove_file(&sock);
    }
}
