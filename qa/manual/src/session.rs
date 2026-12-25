//! The progress of one QA run: the queue, the verdicts and notes, saving, loading and the report.
use crate::catalogue::{Catalogue, Workflow};
use serde::{Deserialize, Serialize};

pub const FORMAT: &str = "perusal-qa-progress";
pub const VERSION: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    Working,
    NotWorking,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Item {
    pub id: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verdict: Option<Verdict>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub note: String,
    /// The commit that was checked out when the verdict was given.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub commit: String,
}

impl Item {
    fn new(w: &Workflow) -> Self {
        Item {
            id: w.id.clone(),
            title: w.title.clone(),
            verdict: None,
            note: String::new(),
            commit: String::new(),
        }
    }

    fn has_work(&self) -> bool {
        self.verdict.is_some() || !self.note.is_empty()
    }
}

/// What is saved, in session storage and in files. The order of `items` is the order of the queue.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Session {
    pub format: String,
    pub version: u32,
    pub items: Vec<Item>,
    /// Checked or annotated workflows that the catalogue no longer has. Kept so nothing is lost.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub removed: Vec<Item>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Action {
    Verdict {
        id: String,
        verdict: Verdict,
    },
    /// Moves a workflow to the end of the queue.
    Skip {
        id: String,
    },
    /// Sets the note; an empty text removes it.
    Note {
        id: String,
        text: String,
    },
    /// Takes a verdict back and puts the workflow at the front of the queue.
    Reopen {
        id: String,
    },
}

impl Session {
    pub fn new(cat: &Catalogue) -> Self {
        Session {
            format: FORMAT.into(),
            version: VERSION,
            items: cat.workflows.iter().map(Item::new).collect(),
            removed: Vec::new(),
        }
    }

    /// Reads a saved session. The caller still has to [`reconcile`](Self::reconcile) it.
    pub fn from_value(v: serde_json::Value) -> Result<Self, String> {
        if v.get("format").and_then(|f| f.as_str()) != Some(FORMAT) {
            return Err("this is not a QA progress file".into());
        }
        match v.get("version").and_then(|n| n.as_u64()) {
            Some(n) if n == u64::from(VERSION) => {}
            n => return Err(format!("unsupported progress file version {n:?}")),
        }
        serde_json::from_value(v).map_err(|e| format!("broken progress file: {e}"))
    }

    /// Fits the session to the catalogue as it is now. Workflows are matched by title first, because their ids are
    /// renumbered when one is removed, then by id. New workflows go to the end of the queue.
    pub fn reconcile(&mut self, cat: &Catalogue) {
        let mut old: Vec<Option<Item>> = self
            .items
            .drain(..)
            .chain(self.removed.drain(..))
            .map(Some)
            .collect();
        let mut found: Vec<Option<usize>> = vec![None; cat.workflows.len()];
        let mut used = vec![false; old.len()];
        for by_title in [true, false] {
            for (w, slot) in cat.workflows.iter().zip(&mut found) {
                if slot.is_some() {
                    continue;
                }
                let hit = old.iter().enumerate().position(|(i, item)| {
                    !used[i]
                        && item.as_ref().is_some_and(|x| {
                            if by_title {
                                x.title == w.title
                            } else {
                                x.id == w.id
                            }
                        })
                });
                if let Some(i) = hit {
                    used[i] = true;
                    *slot = Some(i);
                }
            }
        }
        // the queue keeps the saved order
        let mut kept: Vec<(usize, &Workflow)> = found
            .iter()
            .zip(&cat.workflows)
            .filter_map(|(i, w)| Some(((*i)?, w)))
            .collect();
        kept.sort_by_key(|(i, _)| *i);
        for (i, w) in kept {
            if let Some(mut item) = old[i].take() {
                item.id = w.id.clone();
                item.title = w.title.clone();
                self.items.push(item);
            }
        }
        for (i, w) in found.iter().zip(&cat.workflows) {
            if i.is_none() {
                self.items.push(Item::new(w));
            }
        }
        self.removed = old.into_iter().flatten().filter(Item::has_work).collect();
    }

    pub fn apply(&mut self, action: &Action, commit: &str) -> Result<(), String> {
        let id = match action {
            Action::Verdict { id, .. }
            | Action::Skip { id }
            | Action::Note { id, .. }
            | Action::Reopen { id } => id,
        };
        let i = self
            .items
            .iter()
            .position(|x| &x.id == id)
            .ok_or_else(|| format!("{id} is not in this run"))?;
        match action {
            Action::Verdict { verdict, .. } => {
                self.items[i].verdict = Some(*verdict);
                self.items[i].commit = commit.to_string();
            }
            Action::Skip { .. } => {
                let item = self.items.remove(i);
                self.items.push(item);
            }
            Action::Note { text, .. } => self.items[i].note = text.trim().to_string(),
            Action::Reopen { .. } => {
                let mut item = self.items.remove(i);
                item.verdict = None;
                item.commit.clear();
                self.items.insert(0, item);
            }
        }
        Ok(())
    }

    /// The workflow to check next: the first one in the queue without a verdict.
    pub fn current(&self) -> Option<&Item> {
        self.items.iter().find(|x| x.verdict.is_none())
    }

    pub fn count(&self, verdict: Option<Verdict>) -> usize {
        self.items.iter().filter(|x| x.verdict == verdict).count()
    }

    /// The results as Markdown, failures first.
    pub fn report(&self, commit: &str) -> String {
        let mut out = format!(
            "# Manual QA results\n\n- Commit: {}\n- Working: {}\n- Not working: {}\n- Not checked: {}\n",
            if commit.is_empty() { "unknown" } else { commit },
            self.count(Some(Verdict::Working)),
            self.count(Some(Verdict::NotWorking)),
            self.count(None),
        );
        let groups = [
            ("Not working", Some(Verdict::NotWorking)),
            ("Working", Some(Verdict::Working)),
            ("Not checked", None),
        ];
        for (name, verdict) in groups {
            let items = self.items.iter().filter(|x| x.verdict == verdict);
            section(&mut out, name, items.collect(), commit);
        }
        section(
            &mut out,
            "No longer in the catalogue",
            self.removed.iter().collect(),
            commit,
        );
        out
    }
}

fn section(out: &mut String, name: &str, items: Vec<&Item>, commit: &str) {
    if items.is_empty() {
        return;
    }
    out.push_str(&format!("\n## {name}\n\n"));
    for x in items {
        out.push_str(&format!("- {}: {}", x.id, x.title));
        if !x.commit.is_empty() && x.commit != commit {
            out.push_str(&format!(" (checked at {})", x.commit));
        }
        out.push('\n');
        for line in x.note.lines() {
            out.push_str(&format!("  > {line}\n"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalogue::parse;

    fn cat(titles: &[&str]) -> Catalogue {
        let src: String = titles
            .iter()
            .enumerate()
            .map(|(i, t)| format!("## WF-{:02}: {t}\n\nbody\n\n", i + 1))
            .collect();
        parse(&src)
    }

    fn queue(s: &Session) -> Vec<&str> {
        s.items.iter().map(|x| x.title.as_str()).collect()
    }

    fn verdict(s: &mut Session, id: &str, verdict: Verdict) {
        let id = id.to_string();
        s.apply(&Action::Verdict { id, verdict }, "abc").unwrap();
    }

    fn note(s: &mut Session, id: &str, text: &str) {
        let (id, text) = (id.to_string(), text.to_string());
        s.apply(&Action::Note { id, text }, "abc").unwrap();
    }

    fn skip(s: &mut Session, id: &str) {
        s.apply(&Action::Skip { id: id.into() }, "abc").unwrap();
    }

    fn current(s: &Session) -> Option<&str> {
        s.current().map(|x| x.title.as_str())
    }

    fn round_trip(s: &Session) -> Session {
        Session::from_value(serde_json::to_value(s).unwrap()).unwrap()
    }

    #[test]
    fn verdicts_advance_the_queue() {
        let mut s = Session::new(&cat(&["a", "b"]));
        assert_eq!(current(&s), Some("a"));
        verdict(&mut s, "WF-01", Verdict::Working);
        assert_eq!(current(&s), Some("b"));
        verdict(&mut s, "WF-02", Verdict::NotWorking);
        assert_eq!(current(&s), None);
        assert_eq!(s.count(None), 0);
        assert_eq!(s.count(Some(Verdict::Working)), 1);
        assert_eq!(s.items[0].commit, "abc");
    }

    #[test]
    fn skip_moves_to_the_end_of_the_queue() {
        let mut s = Session::new(&cat(&["a", "b", "c"]));
        skip(&mut s, "WF-01");
        assert_eq!(queue(&s), ["b", "c", "a"]);
        assert_eq!(current(&s), Some("b"));
        verdict(&mut s, "WF-02", Verdict::Working);
        skip(&mut s, "WF-03");
        assert_eq!(current(&s), Some("a"));
        // the only one left comes round again
        verdict(&mut s, "WF-01", Verdict::Working);
        skip(&mut s, "WF-03");
        assert_eq!(current(&s), Some("c"));
    }

    #[test]
    fn a_note_does_not_advance_and_empty_text_removes_it() {
        let mut s = Session::new(&cat(&["a"]));
        note(&mut s, "WF-01", "  odd\nthing \n");
        assert_eq!(s.items[0].note, "odd\nthing");
        assert_eq!(current(&s), Some("a"));
        note(&mut s, "WF-01", " ");
        assert_eq!(s.items[0].note, "");
    }

    #[test]
    fn reopen_takes_a_verdict_back() {
        let mut s = Session::new(&cat(&["a", "b", "c"]));
        verdict(&mut s, "WF-02", Verdict::Working);
        s.apply(&Action::Reopen { id: "WF-02".into() }, "abc")
            .unwrap();
        assert_eq!(current(&s), Some("b"));
        assert_eq!(s.count(None), 3);
        assert_eq!(s.items[0].commit, "");
    }

    #[test]
    fn an_unknown_id_is_an_error() {
        let mut s = Session::new(&cat(&["a"]));
        let e = s.apply(&Action::Skip { id: "WF-09".into() }, "");
        assert!(e.unwrap_err().contains("WF-09"));
    }

    #[test]
    fn save_and_load_keep_order_verdicts_and_notes() {
        let c = cat(&["a", "b", "c"]);
        let mut s = Session::new(&c);
        skip(&mut s, "WF-01");
        verdict(&mut s, "WF-02", Verdict::NotWorking);
        note(&mut s, "WF-03", "n");
        let mut loaded = round_trip(&s);
        loaded.reconcile(&c);
        assert_eq!(loaded, s);
        assert_eq!(queue(&loaded), ["b", "c", "a"]);
    }

    #[test]
    fn load_rejects_other_files() {
        for v in [
            serde_json::json!({}),
            serde_json::json!([1]),
            serde_json::json!({"format": "x", "version": 1, "items": []}),
            serde_json::json!({"format": FORMAT, "version": 2, "items": []}),
            serde_json::json!({"format": FORMAT, "version": 1}),
            serde_json::json!({"format": FORMAT, "version": 1, "items": [{"id": "WF-01"}]}),
        ] {
            assert!(Session::from_value(v.clone()).is_err(), "{v}");
        }
    }

    #[test]
    fn a_changed_catalogue_keeps_results_with_their_workflow() {
        let mut s = Session::new(&cat(&["a", "b", "c"]));
        verdict(&mut s, "WF-01", Verdict::Working);
        verdict(&mut s, "WF-03", Verdict::NotWorking);
        note(&mut s, "WF-03", "broken");
        // "a" is removed, so "b" and "c" are renumbered, and "d" is new
        let after = cat(&["b", "c", "d"]);
        s.reconcile(&after);
        assert_eq!(queue(&s), ["b", "c", "d"]);
        assert_eq!(s.items[1].id, "WF-02");
        assert_eq!(s.items[1].note, "broken");
        assert_eq!(s.removed.len(), 1);
        assert_eq!(s.removed[0].title, "a");
        // on a checkout that still has "a", its result comes back
        let mut back = round_trip(&s);
        back.reconcile(&cat(&["a", "b", "c"]));
        assert!(back.removed.is_empty());
        let a = back.items.iter().find(|x| x.title == "a").unwrap();
        assert_eq!(a.verdict, Some(Verdict::Working));
    }

    #[test]
    fn a_retitled_workflow_is_matched_by_id_and_untouched_removals_are_forgotten() {
        let mut s = Session::new(&cat(&["a", "b"]));
        verdict(&mut s, "WF-01", Verdict::Working);
        s.reconcile(&cat(&["a, reworded"]));
        assert_eq!(queue(&s), ["a, reworded"]);
        assert_eq!(s.items[0].verdict, Some(Verdict::Working));
        assert!(s.removed.is_empty());
    }

    #[test]
    fn the_report_lists_failures_first_with_notes() {
        let mut s = Session::new(&cat(&["a", "b", "c"]));
        verdict(&mut s, "WF-01", Verdict::Working);
        verdict(&mut s, "WF-02", Verdict::NotWorking);
        note(&mut s, "WF-02", "one\ntwo");
        let r = s.report("def");
        assert!(r.contains("- Commit: def\n- Working: 1\n- Not working: 1\n- Not checked: 1\n"));
        assert!(r.contains("## Not working\n\n- WF-02: b (checked at abc)\n  > one\n  > two\n"));
        assert!(r.find("## Not working") < r.find("## Working"));
        assert!(r.contains("## Not checked\n\n- WF-03: c\n"));
    }
}
