//! Reading `qa/catalogue.md`. The format is described in `qa/README.md`.

/// One `## WF-NN: Title` section. `body` is its Markdown, without the heading.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Workflow {
    pub id: String,
    pub title: String,
    pub body: String,
}

#[derive(Debug, Default)]
pub struct Catalogue {
    /// The Markdown of the `## Setup` section.
    pub setup: String,
    pub workflows: Vec<Workflow>,
}

/// Splits the catalogue at its level 2 headings. A `## ` line inside a code fence is not a heading.
pub fn parse(src: &str) -> Catalogue {
    let mut cat = Catalogue::default();
    let mut sections: Vec<(&str, String)> = Vec::new();
    let mut fence: Option<&str> = None;
    for line in src.lines() {
        let t = line.trim_start();
        match fence {
            Some(f) if t.starts_with(f) && t.trim_end().chars().all(|c| f.starts_with(c)) => {
                fence = None
            }
            Some(_) => {}
            None => {
                let n = t.chars().take_while(|&c| c == '`' || c == '~').count();
                if n >= 3 {
                    fence = Some(&t[..n]);
                } else if let Some(heading) = line.strip_prefix("## ") {
                    sections.push((heading.trim(), String::new()));
                    continue;
                }
            }
        }
        if let Some((_, body)) = sections.last_mut() {
            body.push_str(line);
            body.push('\n');
        }
    }
    for (heading, body) in sections {
        let body = body.trim_matches('\n').to_string();
        if heading == "Setup" {
            cat.setup = body;
        } else if let Some((id, title)) = heading.split_once(": ") {
            if id.starts_with("WF-") {
                cat.workflows.push(Workflow {
                    id: id.to_string(),
                    title: title.to_string(),
                    body,
                });
            }
        }
    }
    cat
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_setup_and_workflows_and_ignores_headings_in_fences() {
        let cat = parse(
            "# QA\n\n## Setup\n\ns\n\n## Other\n\nx\n\n## WF-01: A: b\n\n- Type: gui\n\n```sh\n## not a heading\n```\n\n## WF-02: C\n\nd\n",
        );
        assert_eq!(cat.setup, "s");
        assert_eq!(cat.workflows.len(), 2);
        assert_eq!(cat.workflows[0].id, "WF-01");
        assert_eq!(cat.workflows[0].title, "A: b");
        assert!(cat.workflows[0].body.contains("## not a heading"));
        assert_eq!(cat.workflows[1].body, "d");
    }

    #[test]
    fn a_fence_closes_only_with_its_own_marker() {
        let cat = parse("## WF-01: A\n\n````md\n```\n## WF-09: x\n```\n````\n\n## WF-02: B\n");
        let ids: Vec<_> = cat.workflows.iter().map(|w| w.id.as_str()).collect();
        assert_eq!(ids, ["WF-01", "WF-02"]);
    }

    #[test]
    fn the_real_catalogue_is_read_whole() {
        let src = include_str!("../../catalogue.md");
        let cat = parse(src);
        assert!(cat.setup.contains("PERUSAL_HOME"));
        assert_eq!(cat.workflows.len(), src.matches("\n## WF-").count());
        for w in &cat.workflows {
            assert!(w.body.contains("### Steps"), "{}", w.id);
            assert!(w.body.contains("### Expected"), "{}", w.id);
        }
    }
}
