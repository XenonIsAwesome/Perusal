//! The Setup panel: how to get the branch under test, the corpus and the local GitLab ready.
//!
//! The page runs nothing. It shows commands with this machine's paths in them, and reads what it can from the two
//! repositories on every request: the checkout's branch, and the corpus's own README, merge request table and numbers.
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

pub const CORPUS_URL: &str = "https://github.com/XenonIsAwesome/perusal-corpus";
/// Where the stack listens unless the corpus is told otherwise; `pulls.gitlab.json` wins once it exists.
const STACK_WEB: &str = "https://localhost:8929/root/perusal-corpus";

#[derive(Debug, Clone)]
pub struct Paths {
    /// The Perusal checkout that holds this helper.
    pub repo: PathBuf,
    /// A checkout of perusal-corpus; it may not exist yet.
    pub corpus: PathBuf,
}

/// The text under the heading `title` (any level), up to the next heading of the same or a higher level. With
/// `subsections` off it stops at the next heading of any level. Headings inside code fences do not count.
pub fn section(markdown: &str, title: &str, subsections: bool) -> Option<String> {
    let mut level = 0;
    let mut fenced = false;
    let mut out = String::new();
    for line in markdown.lines() {
        if line.trim_start().starts_with("```") {
            fenced = !fenced;
        }
        let hashes = line.chars().take_while(|&c| c == '#').count();
        let heading = (!fenced && hashes > 0)
            .then(|| line[hashes..].strip_prefix(' '))
            .flatten();
        match heading {
            Some(text) if level == 0 && text.trim() == title => level = hashes,
            Some(_) if level > 0 && (hashes <= level || !subsections) => break,
            _ if level > 0 => {
                out.push_str(line);
                out.push('\n');
            }
            _ => {}
        }
    }
    (level > 0).then(|| out.trim_matches('\n').to_string())
}

/// A branch name that can go into a shell command as it is.
pub fn is_branch_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('-')
        && !name.contains("..")
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "._/-".contains(c))
}

/// A path as one shell word.
fn quote(path: &Path) -> String {
    let p = path.display().to_string();
    if p.chars()
        .all(|c| c.is_ascii_alphanumeric() || "._/-".contains(c))
    {
        p
    } else {
        format!("'{}'", p.replace('\'', r"'\''"))
    }
}

fn git(dir: &Path, args: &[&str]) -> Option<String> {
    let o = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .ok()
        .filter(|o| o.status.success())?;
    Some(String::from_utf8_lossy(&o.stdout).trim().to_string())
}

fn read(path: PathBuf) -> Option<String> {
    std::fs::read_to_string(path).ok()
}

fn checkout(paths: &Paths, wanted: Option<&str>) -> String {
    let repo = quote(&paths.repo);
    let current =
        git(&paths.repo, &["symbolic-ref", "--short", "-q", "HEAD"]).filter(|b| is_branch_name(b));
    let wanted = wanted.map(str::trim).filter(|b| !b.is_empty());
    let mut out = String::from("### 1. The branch under test\n\n");
    match &current {
        Some(b) => out.push_str(&format!("This checkout, `{repo}`, is on `{b}`")),
        None => out.push_str(&format!("This checkout, `{repo}`, is on no branch")),
    }
    if git(&paths.repo, &["status", "--porcelain"]).is_some_and(|s| !s.is_empty()) {
        out.push_str(" and has uncommitted changes");
    }
    out.push_str(".\n\n");
    if wanted.is_some_and(|b| !is_branch_name(b)) {
        out.push_str(
            "**The branch typed above is not a branch name; showing this checkout's.**\n\n",
        );
    }
    let branch = wanted
        .filter(|b| is_branch_name(b))
        .or(current.as_deref())
        .unwrap_or("BRANCH");
    out.push_str(&format!(
        "```sh\ncd {repo}\ngit fetch origin\ngit switch {branch}\ngit pull --ff-only\ncargo build --release -p perusal-cli -p perusal-ui\nexport PATH=\"$PWD/target/release:$PATH\"\n```\n\n\
         If that changed the branch, stop this helper and start it again (`cargo run -p perusal-qa-manual`); progress stays in this tab.\n"
    ));
    out
}

fn corpus(paths: &Paths) -> String {
    let dir = quote(&paths.corpus);
    let mut out = String::from("### 2. The corpus\n\n");
    match read(paths.corpus.join("README.md")) {
        None => out.push_str(&format!(
            "No checkout at `{dir}`. Clone it (with full history), or start this helper with `--corpus DIR`:\n\n\
             ```sh\ngit clone {CORPUS_URL} {dir}\n```\n"
        )),
        Some(readme) => {
            out.push_str(&format!(
                "Found at `{dir}`. To bring it up to date:\n\n```sh\ngit -C {dir} pull --ff-only\n```\n\n"
            ));
            match section(&readme, "Using it for QA", false) {
                Some(s) => out.push_str(&s),
                None => out.push_str("See its `README.md`."),
            }
            out.push('\n');
        }
    }
    out
}

fn gitlab(paths: &Paths) -> String {
    let mut out = String::from("### 3. The local GitLab\n\n");
    let Some(readme) = read(paths.corpus.join("README.md")) else {
        out.push_str("Clone the corpus first (step 2).\n");
        return out;
    };
    out.push_str(&format!(
        "Needs Docker. Run these from the corpus:\n\n```sh\ncd {}\n```\n\n",
        quote(&paths.corpus)
    ));
    let about = section(&readme, "Local GitLab in Docker", false);
    let steps = section(&readme, "Manual QA setup", true);
    if about.is_none() && steps.is_none() {
        out.push_str("The corpus README no longer describes it here; see `GITLAB.md` there.\n");
    }
    for part in [about, steps].into_iter().flatten() {
        out.push_str(&part);
        out.push_str("\n\n");
    }
    out
}

fn requests(paths: &Paths) -> String {
    let mut out = String::from("### 4. Merge requests to open\n\n");
    // `recreate` writes a copy with links for this GitLab; the committed one has names only
    let table = read(paths.corpus.join(".build/FEATURES-GITLAB.md"))
        .or_else(|| read(paths.corpus.join("FEATURES-GITLAB.md")))
        .and_then(|t| section(&t, "Requests", true));
    out.push_str("Each workflow below names its own. All of them:\n\n");
    out.push_str(
        table
            .as_deref()
            .unwrap_or("Clone the corpus first (step 2)."),
    );
    out.push('\n');
    out
}

/// The whole panel as Markdown. `branch` is the one typed into the page.
pub fn guide(paths: &Paths, branch: Option<&str>) -> String {
    [
        checkout(paths, branch),
        corpus(paths),
        gitlab(paths),
        requests(paths),
    ]
    .join("\n")
}

/// The request numbers of a workflow's `- Corpus: #6, #21` line (GitHub's, which is how the catalogue names them).
fn corpus_numbers(workflow: &str) -> Vec<u64> {
    workflow
        .lines()
        .find_map(|l| l.strip_prefix("- Corpus:"))
        .into_iter()
        .flat_map(|l| l.split(','))
        .filter_map(|n| n.trim().strip_prefix('#')?.parse().ok())
        .collect()
}

/// `name -> number` of a `pulls*.json` of the corpus.
fn pulls(json: &Value) -> BTreeMap<&str, u64> {
    json["pulls"]
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(name, n)| Some((name.as_str(), n.as_u64()?)))
        .collect()
}

/// One line of Markdown linking the local GitLab's merge requests for a workflow, or nothing when the corpus is not here.
pub fn workflow_requests(paths: &Paths, workflow: &str) -> String {
    let json = |name: &str| -> Option<Value> {
        serde_json::from_str(&read(paths.corpus.join(name))?).ok()
    };
    let Some(github) = json("pulls.json") else {
        return String::new();
    };
    let local = json("pulls.gitlab.json");
    let web = local
        .as_ref()
        .and_then(|l| l["web"].as_str())
        .filter(|w| w.starts_with("https://") && !w.starts_with("https://gitlab.com/"))
        .unwrap_or(STACK_WEB);
    let github = pulls(&github);
    let gitlab = local.as_ref().map(pulls).unwrap_or_default();
    let links: Vec<String> = corpus_numbers(workflow)
        .into_iter()
        .filter_map(|n| {
            let name = github.iter().find(|(_, &v)| v == n)?.0;
            // a new project numbers them as GitHub does
            let number = gitlab.get(name).copied().unwrap_or(n);
            Some(format!(
                "[!{number}]({web}/-/merge_requests/{number}) {name}"
            ))
        })
        .collect();
    if links.is_empty() {
        String::new()
    } else {
        format!("**On the local GitLab:** {}\n", links.join(", "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const README: &str = "# C\n\n## Using it for QA\n\nsign in\n\n## Local GitLab in Docker\n\nup and down\n\n```sh\n# not a heading\n```\n\n### Automated tests\n\nrobots\n\n### Manual QA setup\n\n1. step\n\n## License\n\nMIT\n";

    fn world(readme: Option<&str>) -> (PathBuf, Paths) {
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let root = std::env::temp_dir().join(format!(
            "qa setup {} {}",
            std::process::id(),
            N.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
        ));
        let paths = Paths {
            repo: root.join("repo"),
            corpus: root.join("corpus"),
        };
        std::fs::create_dir_all(&paths.repo).unwrap();
        git(&paths.repo, &["init", "-q", "-b", "cli/x"]);
        if let Some(text) = readme {
            std::fs::create_dir_all(paths.corpus.join(".build")).unwrap();
            std::fs::write(paths.corpus.join("README.md"), text).unwrap();
        }
        (root, paths)
    }

    #[test]
    fn sections_end_at_the_next_heading_of_their_level() {
        let whole = section(README, "Local GitLab in Docker", true).unwrap();
        assert!(whole.contains("# not a heading") && whole.contains("robots"));
        assert!(whole.ends_with("1. step"), "{whole}");
        let own = section(README, "Local GitLab in Docker", false).unwrap();
        assert!(own.ends_with("# not a heading\n```"), "{own}");
        assert_eq!(section(README, "Manual QA setup", true).unwrap(), "1. step");
        assert_eq!(section(README, "Nothing", true), None);
    }

    #[test]
    fn only_plain_branch_names_reach_the_commands() {
        for ok in ["main", "cli/B3-files.x", "claude/a_b"] {
            assert!(is_branch_name(ok), "{ok}");
        }
        for bad in ["", "-f", "a b", "a;rm", "$(x)", "a..b", "a`b`"] {
            assert!(!is_branch_name(bad), "{bad}");
        }
    }

    #[test]
    fn the_guide_uses_this_checkout_and_the_corpus_as_they_are() {
        let (root, paths) = world(Some(README));
        let text = guide(&paths, None);
        assert!(text.contains("git switch cli/x\n"), "{text}");
        // a folder with a space is one shell word
        assert!(text.contains(&format!("cd '{}'", paths.repo.display())));
        for part in ["sign in", "up and down", "1. step"] {
            assert!(text.contains(part), "{part}: {text}");
        }
        assert!(!text.contains("robots") && !text.contains("MIT"), "{text}");
        assert!(guide(&paths, Some("feat/y")).contains("git switch feat/y\n"));
        let odd = guide(&paths, Some("y; rm -rf ~"));
        assert!(
            odd.contains("not a branch name") && !odd.contains("rm -rf"),
            "{odd}"
        );
        std::fs::write(
            paths.corpus.join("FEATURES-GITLAB.md"),
            "## Requests\n\nnames only\n",
        )
        .unwrap();
        assert!(guide(&paths, None).contains("names only"));
        std::fs::write(
            paths.corpus.join(".build/FEATURES-GITLAB.md"),
            "## Requests\n\nwith links\n",
        )
        .unwrap();
        assert!(guide(&paths, None).contains("with links"));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn without_a_corpus_the_guide_says_how_to_get_one() {
        let (root, paths) = world(None);
        let text = guide(&paths, None);
        assert!(text.contains(&format!("git clone {CORPUS_URL}")), "{text}");
        assert!(text.contains("Clone the corpus first"), "{text}");
        assert_eq!(workflow_requests(&paths, "- Corpus: #1\n"), "");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_workflow_links_the_merge_requests_under_their_gitlab_numbers() {
        let (root, paths) = world(Some(README));
        std::fs::write(
            paths.corpus.join("pulls.json"),
            r#"{"pulls": {"small-fix": 1, "renames": 4}}"#,
        )
        .unwrap();
        let body = "- Type: gui\n- Corpus: #4, #1, #99\n";
        let new = workflow_requests(&paths, body);
        assert_eq!(
            new,
            format!("**On the local GitLab:** [!4]({STACK_WEB}/-/merge_requests/4) renames, [!1]({STACK_WEB}/-/merge_requests/1) small-fix\n")
        );
        std::fs::write(
            paths.corpus.join("pulls.gitlab.json"),
            r#"{"web": "https://gitlab.lan:1/root/c", "pulls": {"renames": 7}}"#,
        )
        .unwrap();
        let seeded = workflow_requests(&paths, body);
        assert!(
            seeded.contains("[!7](https://gitlab.lan:1/root/c/-/merge_requests/7) renames"),
            "{seeded}"
        );
        std::fs::remove_dir_all(root).unwrap();
    }
}
