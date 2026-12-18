//! The documentation that ships inside the binary: the agent skill, the guides, and the tools that read them
//! (search, and the extraction of the `perusal-cli ...` command lines the docs tests parse against the real command tree).
//!
//! Adding or filling a guide: edit `crates/cli/guides/<subject>.md` (it is embedded with `include_str!`; the subject list below is fixed).
//! Every `perusal-cli ...` line in a code block is parsed by `tests/docs.rs`, so write real commands there. A block whose info
//! string contains `no-parse` is skipped (output samples, pseudo code).

/// One guide page.
#[derive(Debug, Clone, Copy)]
pub struct Guide {
    pub subject: &'static str,
    /// One line for the index and for the skill.
    pub covers: &'static str,
    pub text: &'static str,
}

macro_rules! guide {
    ($subject:literal, $covers:literal) => {
        Guide {
            subject: $subject,
            covers: $covers,
            text: include_str!(concat!("../guides/", $subject, ".md")),
        }
    };
}

/// Every guide subject, in the order `guide` lists them.
pub const GUIDES: &[Guide] = &[
    guide!(
        "basics",
        "targets, global flags, JSON, exit codes, when --yes is needed"
    ),
    guide!(
        "auth",
        "tokens, device flow, gh/glab import, private CAs, doctor"
    ),
    guide!(
        "reviews",
        "open, list, rename, pin, discard, inbox, new commits"
    ),
    guide!(
        "files",
        "list, summarise, filter, sort, batches, viewed marks"
    ),
    guide!(
        "filter",
        "filter and sort language, presets, grouping rules"
    ),
    guide!(
        "diff",
        "read diffs and files, commit scope, search, anchors"
    ),
    guide!("comments", "local drafts, suggestions, bulk import, export"),
    guide!(
        "threads",
        "host discussion: list, reply, resolve, react, edit"
    ),
    guide!("submit", "verdicts, preflight, dry run, atomic posting"),
    guide!("ci", "pipeline status, wait, watch events"),
    guide!("ai", "ask, review, generate; agents, models, safety"),
    guide!(
        "config",
        "settings, keymap, themes, hidden buttons, notifications"
    ),
    guide!(
        "mcp",
        "run perusal as an MCP server: tools, resources, posting policy"
    ),
    guide!("recipes", "command sequences for common jobs"),
    guide!(
        "admin",
        "doctor, caches, database, completions, GUI hand-off"
    ),
];

/// The skill page `perusal-cli skill` prints and `skill --install` writes.
pub const SKILL: &str = include_str!("../skill/SKILL.md");

/// The prompt `mcp install` prints. `{SERVER_ARGS}`, `{POSTING_STEP}` and `{TIP}` are filled in by `cmds/mcp.rs`.
pub const MCP_INSTALL: &str = include_str!("../guides/mcp-install.txt");

pub fn guide(subject: &str) -> Option<&'static Guide> {
    GUIDES.iter().find(|g| g.subject == subject)
}

pub fn subjects() -> Vec<&'static str> {
    GUIDES.iter().map(|g| g.subject).collect()
}

/// The subjects named by the `### subject` headings of the skill's "Subjects" section.
pub fn skill_subjects(skill: &str) -> Vec<String> {
    let mut in_subjects = false;
    let mut out = vec![];
    for l in skill.lines() {
        if let Some(h) = l.strip_prefix("## ") {
            in_subjects = h.trim() == "Subjects";
        } else if let (true, Some(s)) = (in_subjects, l.strip_prefix("### ")) {
            out.push(s.trim().to_string());
        }
    }
    out
}

/// A line of a guide that contains a word.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hit {
    pub subject: &'static str,
    /// 1-based.
    pub line: usize,
    pub text: String,
}

/// Case-insensitive search over every guide.
pub fn search(text: &str) -> Vec<Hit> {
    let needle = text.to_lowercase();
    if needle.trim().is_empty() {
        return vec![];
    }
    let mut hits = vec![];
    for g in GUIDES {
        for (i, l) in g.text.lines().enumerate() {
            if l.to_lowercase().contains(&needle) {
                hits.push(Hit {
                    subject: g.subject,
                    line: i + 1,
                    text: l.trim().to_string(),
                });
            }
        }
    }
    hits
}

// ---- command lines in documentation ----

/// The lines of code blocks (fenced, or indented by 4 spaces or a tab), with `\` continuations joined.
/// Blocks whose fence info string contains `no-parse` are left out.
pub fn code_lines(md: &str) -> Vec<String> {
    let mut raw: Vec<String> = vec![];
    let mut fence: Option<bool> = None; // Some(skip)
    for l in md.lines() {
        let t = l.trim_start();
        if let Some(info) = t.strip_prefix("```") {
            fence = match fence {
                None => Some(info.contains("no-parse")),
                Some(_) => None,
            };
            continue;
        }
        match fence {
            Some(true) => {}
            Some(false) => raw.push(l.to_string()),
            None if l.starts_with("    ") || l.starts_with('\t') => raw.push(l.to_string()),
            None => {}
        }
    }
    let mut out: Vec<String> = vec![];
    let mut carry = String::new();
    for l in raw {
        let t = l.trim_end();
        if let Some(head) = t.strip_suffix('\\') {
            carry.push_str(head.trim());
            carry.push(' ');
            continue;
        }
        if carry.is_empty() {
            out.push(t.to_string());
        } else {
            out.push(format!("{carry}{}", t.trim_start()));
            carry.clear();
        }
    }
    if !carry.is_empty() {
        out.push(carry);
    }
    out
}

struct Splitter {
    segs: Vec<Vec<String>>,
    cur: Vec<String>,
    word: String,
    has: bool,
    /// the next word is the target of a redirection and is dropped
    skip: bool,
}

impl Splitter {
    fn end_word(&mut self) {
        if self.has {
            let w = std::mem::take(&mut self.word);
            if self.skip {
                self.skip = false;
            } else {
                self.cur.push(w);
            }
            self.has = false;
        }
    }
    fn end_seg(&mut self) {
        self.end_word();
        if !self.cur.is_empty() {
            self.segs.push(std::mem::take(&mut self.cur));
        }
    }
}

/// Splits a shell line into commands, each a list of words. Quotes and backslashes are honoured; `|`, `&&`, `;`, `$(` and `)`
/// start a new command, a word starting with `#` ends the line, redirections (`> file`, `2>&1`, `< file`) are dropped.
/// It is a reader for documentation examples, not a shell.
pub fn shell_segments(line: &str) -> Vec<Vec<String>> {
    let c: Vec<char> = line.chars().collect();
    let mut s = Splitter {
        segs: vec![],
        cur: vec![],
        word: String::new(),
        has: false,
        skip: false,
    };
    let mut i = 0;
    while i < c.len() {
        let ch = c[i];
        match ch {
            '\'' => {
                s.has = true;
                i += 1;
                while i < c.len() && c[i] != '\'' {
                    s.word.push(c[i]);
                    i += 1;
                }
            }
            '"' => {
                s.has = true;
                i += 1;
                while i < c.len() && c[i] != '"' {
                    if c[i] == '\\' && i + 1 < c.len() && matches!(c[i + 1], '"' | '\\' | '$') {
                        i += 1;
                    }
                    s.word.push(c[i]);
                    i += 1;
                }
            }
            '\\' => {
                if i + 1 < c.len() {
                    i += 1;
                    s.word.push(c[i]);
                    s.has = true;
                }
            }
            ' ' | '\t' => s.end_word(),
            '#' if !s.has => break,
            '$' if c.get(i + 1) == Some(&'(') => {
                s.end_seg();
                i += 1;
            }
            '|' | '&' | ';' | '(' | ')' => {
                s.end_seg();
                while i + 1 < c.len() && c[i + 1] == ch && matches!(ch, '|' | '&') {
                    i += 1;
                }
            }
            '>' if !s.has || s.word.chars().all(|d| d.is_ascii_digit()) => {
                s.word.clear();
                s.has = false;
                while i + 1 < c.len() && c[i + 1] == '>' {
                    i += 1;
                }
                // `2>&1` has no target word; `> file` has one
                if c.get(i + 1) == Some(&'&') {
                    i += 1;
                    while i + 1 < c.len() && c[i + 1].is_ascii_digit() {
                        i += 1;
                    }
                } else {
                    s.skip = true;
                }
            }
            '<' if !s.has && c.get(i + 1).is_none_or(|n| n.is_whitespace() || *n == '<') => {
                while i + 1 < c.len() && c[i + 1] == '<' {
                    i += 1;
                }
                s.skip = true;
            }
            _ => {
                s.word.push(ch);
                s.has = true;
            }
        }
        i += 1;
    }
    s.end_seg();
    s.segs
}

/// Every `perusal-cli ...` invocation in the code lines of `md`, as an argv (starting with `perusal-cli`).
/// A leading `$` prompt and leading `NAME=value` words are ignored.
pub fn invocations(md: &str) -> Vec<Vec<String>> {
    let mut out = vec![];
    for l in code_lines(md) {
        for seg in shell_segments(&l) {
            let mut w = seg.as_slice();
            while let Some(first) = w.first() {
                if first == "$" || (first.contains('=') && !first.starts_with('-')) {
                    w = &w[1..];
                } else {
                    break;
                }
            }
            if w.first().map(String::as_str) == Some("perusal-cli") {
                out.push(w.to_vec());
            }
        }
    }
    out
}

/// Inline code spans (`` `like this` ``) outside code blocks that start with `perusal-cli`.
pub fn inline_commands(md: &str) -> Vec<String> {
    let mut out = vec![];
    let mut fenced = false;
    for l in md.lines() {
        if l.trim_start().starts_with("```") {
            fenced = !fenced;
            continue;
        }
        if fenced {
            continue;
        }
        for (i, span) in l.split('`').enumerate() {
            if i % 2 == 1 && (span == "perusal-cli" || span.starts_with("perusal-cli ")) {
                out.push(span.to_string());
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(line: &str) -> Vec<Vec<String>> {
        shell_segments(line)
    }

    #[test]
    fn splits_quotes_pipes_and_comments() {
        assert_eq!(
            words("echo 'a b' | perusal-cli comment add - # note"),
            vec![
                vec!["echo", "a b"],
                vec!["perusal-cli", "comment", "add", "-"]
            ]
        );
        assert_eq!(
            words(r#"perusal-cli files --filter "!noisy && x" --sort 'a desc'"#),
            vec![vec![
                "perusal-cli",
                "files",
                "--filter",
                "!noisy && x",
                "--sort",
                "a desc"
            ]]
        );
    }

    #[test]
    fn placeholders_are_words_and_redirects_are_dropped() {
        assert_eq!(
            words("perusal-cli auth login <host> --token-stdin < token.txt 2>&1"),
            vec![vec![
                "perusal-cli",
                "auth",
                "login",
                "<host>",
                "--token-stdin"
            ]]
        );
        assert_eq!(
            words("perusal-cli diff x --format patch > out.patch"),
            vec![vec!["perusal-cli", "diff", "x", "--format", "patch"]]
        );
    }

    #[test]
    fn subshells_and_assignments_find_the_command() {
        let md = "```\nexport PERUSAL_REVIEW=$(perusal-cli review current --short)\n$ perusal-cli version && echo ok\n```\n";
        let inv = invocations(md);
        assert_eq!(inv.len(), 2);
        assert_eq!(inv[0], ["perusal-cli", "review", "current", "--short"]);
        assert_eq!(inv[1], ["perusal-cli", "version"]);
    }

    #[test]
    fn code_blocks_fenced_and_indented_but_not_no_parse() {
        let md = "text perusal-cli nope\n\n```text\nperusal-cli a \\\n  --b\n```\n\n```text no-parse\nperusal-cli skipped\n```\n\n    perusal-cli indented\n";
        let l = code_lines(md);
        assert_eq!(l, ["perusal-cli a --b", "    perusal-cli indented"]);
        let inv = invocations(md);
        assert_eq!(inv.len(), 2);
    }

    #[test]
    fn inline_commands_skip_code_blocks() {
        let md = "Run `perusal-cli guide basics` and `ls`.\n```\n`perusal-cli no`\n```\n";
        assert_eq!(inline_commands(md), ["perusal-cli guide basics"]);
    }

    #[test]
    fn skill_subjects_come_from_the_subjects_section_only() {
        let md = "## Ground\n### nope\n## Subjects\n### basics\ntext\n### auth\n## Staying current\n### also nope\n";
        assert_eq!(skill_subjects(md), ["basics", "auth"]);
    }

    #[test]
    fn search_is_case_insensitive_and_numbers_lines() {
        let hits = search("EXIT CODES");
        assert!(hits.iter().any(|h| h.subject == "basics" && h.line > 0));
        assert!(search("   ").is_empty());
    }
}
