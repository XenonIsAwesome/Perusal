use perusal_qa_manual::{setup, web};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;
use tiny_http::{Header, Response, Server};

const USAGE: &str =
    "usage: cargo run -p perusal-qa-manual -- [--port N] [--catalogue FILE] [--corpus DIR]";
/// A progress file is a few kilobytes; anything far larger is not one.
const MAX_BODY: u64 = 4 * 1024 * 1024;

fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    // The page's session storage belongs to the address, so the port stays the same between runs.
    let mut port: u16 = 8797;
    let mut catalogue = Path::new(env!("CARGO_MANIFEST_DIR")).join("../catalogue.md");
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let repo = manifest
        .ancestors()
        .nth(2)
        .unwrap_or(manifest)
        .to_path_buf();
    let mut paths = setup::Paths {
        // next to the Perusal checkout, where `git clone` would put it
        corpus: repo.parent().unwrap_or(&repo).join("perusal-corpus"),
        repo,
    };
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match (arg.as_str(), args.next()) {
            ("--port", Some(v)) => port = v.parse()?,
            ("--catalogue", Some(v)) => catalogue = PathBuf::from(v),
            ("--corpus", Some(v)) => paths.corpus = std::path::absolute(v)?,
            _ => return Err(USAGE.into()),
        }
    }
    std::fs::metadata(&catalogue).map_err(|e| format!("{}: {e}", catalogue.display()))?;
    // loopback only: the page is for the person at this machine
    let server = Server::http(("127.0.0.1", port))?;
    println!("Manual QA helper: http://127.0.0.1:{port}/  (Ctrl+C to stop)");
    for mut request in server.incoming_requests() {
        let mut body = String::new();
        if let Err(e) = request.as_reader().take(MAX_BODY).read_to_string(&mut body) {
            eprintln!("reading a request: {e}");
            continue;
        }
        let reply = web::handle(
            request.method().as_str(),
            request.url(),
            &body,
            &catalogue,
            &paths,
            &commit(&catalogue),
        );
        let header = Header::from_bytes("Content-Type", reply.content_type)
            .map_err(|()| "bad content type")?;
        let response = Response::from_string(reply.body)
            .with_status_code(reply.status)
            .with_header(header);
        if let Err(e) = request.respond(response) {
            eprintln!("answering a request: {e}");
        }
    }
    Ok(())
}

/// The commit of the checkout that holds the catalogue, or nothing when it is not in one.
fn commit(catalogue: &Path) -> String {
    let dir = catalogue
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["rev-parse", "--short", "HEAD"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default()
}
