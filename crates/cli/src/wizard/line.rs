//! The command being built: read from the words already typed, filled in by the prompts, written back as a command line.
//! Everything comes from the clap tree; nothing here knows any particular command.
use clap::{Arg, ArgAction, Command};

/// Values collected so far, keyed by argument id. A flag is present with no values.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Line {
    pub path: Vec<String>,
    pub values: Vec<(String, Vec<String>)>,
}

impl Line {
    pub fn get(&self, id: &str) -> Option<&[String]> {
        self.values
            .iter()
            .find(|(i, _)| i == id)
            .map(|(_, v)| v.as_slice())
    }
    pub fn has(&self, id: &str) -> bool {
        self.get(id).is_some()
    }
    pub fn first(&self, id: &str) -> Option<&str> {
        self.get(id)?.first().map(String::as_str)
    }
    pub fn add(&mut self, id: &str, values: impl IntoIterator<Item = String>) {
        match self.values.iter_mut().find(|(i, _)| i == id) {
            Some((_, v)) => v.extend(values),
            None => self
                .values
                .push((id.to_string(), values.into_iter().collect())),
        }
    }

    /// The command the path names (the root when the path is empty).
    pub fn command<'a>(&self, root: &'a Command) -> &'a Command {
        self.path
            .iter()
            .fold(root, |c, n| c.find_subcommand(n).unwrap_or(c))
    }

    /// The argument vector after the program name.
    pub fn argv(&self, root: &Command) -> Vec<String> {
        let cmd = self.command(root);
        let mut out = self.path.clone();
        let mut positionals: Vec<&Arg> = cmd.get_positionals().collect();
        positionals.sort_by_key(|a| a.get_index());
        let pos: Vec<String> = positionals
            .iter()
            .filter_map(|a| self.get(a.get_id().as_str()))
            .flatten()
            .cloned()
            .collect();
        // a positional that looks like an option must come after `--`
        let tail = pos.iter().any(|v| v.starts_with('-') && v != "-");
        if !tail {
            out.extend(pos.iter().cloned());
        }
        let own = cmd.get_arguments().filter(|a| !a.is_global_set());
        let global = root.get_arguments().filter(|a| a.is_global_set());
        for a in own.chain(global).filter(|a| !a.is_positional()) {
            let Some(values) = self.get(a.get_id().as_str()) else {
                continue;
            };
            let flag = match (a.get_long(), a.get_short()) {
                (Some(l), _) => format!("--{l}"),
                (None, Some(s)) => format!("-{s}"),
                _ => continue,
            };
            if !takes_value(a) {
                out.push(flag);
                continue;
            }
            for v in values {
                if v.starts_with('-') && v != "-" {
                    out.push(format!("{flag}={v}"));
                } else {
                    out.push(flag.clone());
                    out.push(v.clone());
                }
            }
        }
        if tail {
            out.push("--".into());
            out.extend(pos);
        }
        out
    }

    /// Reads the words the user already typed (without the program name). Unlike clap it accepts an incomplete command.
    pub fn parse(root: &Command, words: &[String]) -> Result<Line, String> {
        let mut line = Line::default();
        let mut cmd = root;
        let mut positional = 0;
        let mut only_positionals = false;
        let mut i = 0;
        while i < words.len() {
            let w = words[i].as_str();
            i += 1;
            if !only_positionals && w == "--" {
                only_positionals = true;
                continue;
            }
            if !only_positionals && w.len() > 1 && w.starts_with('-') {
                let (arg, mut attached) = if let Some(long) = w.strip_prefix("--") {
                    let (name, v) = match long.split_once('=') {
                        Some((n, v)) => (n, Some(v.to_string())),
                        None => (long, None),
                    };
                    (find_option(root, cmd, |a| a.get_long() == Some(name)), v)
                } else {
                    let mut chars = w[1..].chars();
                    let short = chars.next();
                    let rest = chars.as_str();
                    let arg = find_option(root, cmd, |a| a.get_short() == short);
                    match arg {
                        // a cluster of flags: `-qv`
                        Some(a) if !takes_value(a) => {
                            line.add(a.get_id().as_str(), []);
                            for c in rest.chars() {
                                let f = find_option(root, cmd, |a| a.get_short() == Some(c))
                                    .ok_or_else(|| format!("unknown option '-{c}'"))?;
                                line.add(f.get_id().as_str(), []);
                            }
                            continue;
                        }
                        _ => (
                            arg,
                            (!rest.is_empty())
                                .then(|| rest.strip_prefix('=').unwrap_or(rest).to_string()),
                        ),
                    }
                };
                let arg = arg.ok_or_else(|| format!("unknown option '{w}'"))?;
                if takes_value(arg) {
                    if attached.is_none() {
                        attached = words.get(i).cloned();
                        i += 1;
                    }
                    let v = attached.ok_or_else(|| format!("'{w}' needs a value"))?;
                    line.add(arg.get_id().as_str(), [v]);
                } else {
                    line.add(arg.get_id().as_str(), []);
                }
                continue;
            }
            if !only_positionals && positional == 0 {
                if let Some(s) = cmd.find_subcommand(w) {
                    line.path.push(s.get_name().to_string());
                    cmd = s;
                    continue;
                }
            }
            let mut positionals: Vec<&Arg> = cmd.get_positionals().collect();
            positionals.sort_by_key(|a| a.get_index());
            let arg = positionals
                .get(positional)
                .ok_or_else(|| format!("unexpected argument '{w}'"))?;
            line.add(arg.get_id().as_str(), [w.to_string()]);
            if !repeats(arg) {
                positional += 1;
            }
        }
        Ok(line)
    }
}

fn find_option<'a>(
    root: &'a Command,
    cmd: &'a Command,
    want: impl Fn(&Arg) -> bool,
) -> Option<&'a Arg> {
    cmd.get_arguments()
        .chain(root.get_arguments().filter(|a| a.is_global_set()))
        .find(|a| !a.is_positional() && want(a))
}

pub fn takes_value(a: &Arg) -> bool {
    matches!(a.get_action(), ArgAction::Set | ArgAction::Append)
}

/// Whether the argument accepts more than one value.
pub fn repeats(a: &Arg) -> bool {
    matches!(a.get_action(), ArgAction::Append)
        || a.get_num_args().is_some_and(|n| n.max_values() > 1)
}

/// The word as a POSIX shell reads it back.
pub fn quote(word: &str) -> String {
    let plain = !word.is_empty()
        && !word.starts_with(['#', '~', '!'])
        && word
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "_./:@%+=,-#!".contains(c));
    if plain {
        word.to_string()
    } else {
        format!("'{}'", word.replace('\'', r"'\''"))
    }
}

pub fn shell_line(argv: &[String]) -> String {
    std::iter::once("perusal-cli".to_string())
        .chain(argv.iter().map(|w| quote(w)))
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn root() -> Command {
        let mut c = crate::app::root();
        c.build();
        c
    }

    fn words(s: &str) -> Vec<String> {
        s.split_whitespace().map(String::from).collect()
    }

    #[test]
    fn reads_back_what_it_writes() {
        let root = root();
        let line = Line::parse(
            &root,
            &words("-q files src docs --filter x --hide-ws --limit=3"),
        )
        .unwrap();
        assert_eq!(line.path, ["files"]);
        assert_eq!(line.get("paths").unwrap(), ["src", "docs"]);
        let argv = line.argv(&root);
        assert_eq!(Line::parse(&root, &argv).unwrap().argv(&root), argv);
        assert_eq!(
            shell_line(&argv),
            "perusal-cli files src docs --filter x --hide-ws --limit 3 --quiet"
        );
    }

    #[test]
    fn values_that_start_with_a_dash_survive() {
        let root = root();
        let mut line = Line::parse(&root, &words("comment add")).unwrap();
        line.add("body", ["- a list".to_string()]);
        line.add("suggest", ["-x".to_string()]);
        let argv = line.argv(&root);
        assert_eq!(argv, ["comment", "add", "--suggest=-x", "--", "- a list"]);
        assert!(root
            .clone()
            .try_get_matches_from(std::iter::once("p".to_string()).chain(argv))
            .is_ok());
    }

    #[test]
    fn unknown_words_are_refused() {
        let root = root();
        for bad in ["bogus", "files --nope", "files --limit"] {
            assert!(Line::parse(&root, &words(bad)).is_err(), "{bad}");
        }
    }

    #[test]
    fn quoting_follows_the_shell() {
        assert_eq!(quote("src/a.rs"), "src/a.rs");
        assert_eq!(quote("#14"), "'#14'");
        assert_eq!(quote("it's !x"), r"'it'\''s !x'");
        assert_eq!(quote(""), "''");
    }
}
