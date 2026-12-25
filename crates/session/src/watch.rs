//! `watch`: what changed about a request between two polls. Merge, close, reopen, new commits, force-push and failed checks are
//! detected by the desktop app's own [`perusal_app::events::diff`]; `ci_changed` and the thread events are added here.
//!
//! What was last seen is kept per request in a state file next to the database, so a restarted watch (or `--once` from cron)
//! reports what happened in between.
use crate::ci::{state_word, Host, OFFLINE_RETRIES};
use crate::remote::{canonical, norm_state};
use crate::{Error, Result};
use perusal_app::events::{self, Snapshot};
use perusal_app::settings::Settings;
use perusal_providers::{CiReport, MrInfo, MrRef, Thread};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::Path;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Every event name, in the order events of one poll are reported.
pub const EVENTS: [&str; 10] = [
    "merged",
    "closed",
    "reopened",
    "new_commits",
    "force_pushed",
    "ci_changed",
    "ci_failed",
    "new_thread",
    "thread_reply",
    "thread_resolved",
];

#[derive(Debug, Clone, PartialEq, Default)]
pub struct SeenThread {
    pub resolved: bool,
    pub comments: Vec<String>,
}

/// What the last poll saw.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Seen {
    pub state: String,
    pub head: String,
    /// A word of [`state_word`].
    pub ci: String,
    pub threads: BTreeMap<String, SeenThread>,
}

impl Seen {
    fn to_json(&self) -> Value {
        let threads: serde_json::Map<String, Value> = self
            .threads
            .iter()
            .map(|(id, t)| {
                (
                    id.clone(),
                    json!({"resolved": t.resolved, "comments": t.comments}),
                )
            })
            .collect();
        json!({"state": self.state, "head": self.head, "ci": self.ci, "threads": threads})
    }
    fn from_json(v: &Value) -> Option<Seen> {
        let s = |k: &str| v[k].as_str().map(String::from);
        let threads = v["threads"]
            .as_object()?
            .iter()
            .map(|(id, t)| {
                let comments = t["comments"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|c| c.as_str().map(String::from))
                    .collect();
                (
                    id.clone(),
                    SeenThread {
                        resolved: t["resolved"] == true,
                        comments,
                    },
                )
            })
            .collect();
        Some(Seen {
            state: s("state")?,
            head: s("head")?,
            ci: s("ci")?,
            threads,
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Event {
    pub name: &'static str,
    /// UTC, RFC 3339.
    pub at: String,
    /// The request.
    pub url: String,
    pub detail: Value,
    /// One line for a person, without time and request.
    pub text: String,
}

impl Event {
    pub fn to_json(&self) -> Value {
        json!({"event": self.name, "url": self.url, "at": self.at, "detail": self.detail})
    }
}

/// One poll of the host.
pub struct Poll<'a> {
    pub info: &'a MrInfo,
    pub ci: &'a CiReport,
    pub threads: &'a [Thread],
}

fn short(sha: &str) -> String {
    sha.chars().take(7).collect()
}

/// UTC time as `2026-01-31T12:00:00Z`.
pub fn rfc3339(t: SystemTime) -> String {
    let secs = t
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0) as i64;
    let (days, day) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    // civil-from-days (Howard Hinnant)
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        day / 3600,
        day % 3600 / 60,
        day % 60
    )
}

/// The events between `prev` and this poll, and what to remember. Without `prev` this is the baseline: no events.
/// `is_ancestor` tells whether the previous head is still in the new one's history.
pub fn changes(
    prev: Option<&Seen>,
    poll: &Poll,
    url: &str,
    is_ancestor: bool,
) -> (Vec<Event>, Seen) {
    let i = poll.info;
    let mut now = Seen {
        state: norm_state(&i.state),
        head: i.head_sha.clone(),
        ci: state_word(&poll.ci.state).into(),
        // threads once seen are kept: a list the host could not give this time must not read as new threads later
        threads: prev.map(|p| p.threads.clone()).unwrap_or_default(),
    };
    for t in poll.threads {
        let old = now.threads.remove(&t.id).unwrap_or_default();
        // GitHub reports resolution through a second, best-effort call; without its node id the flag is unknown
        let unknown = t.resolvable && t.node_id.is_none() && !t.resolved;
        let resolved = if unknown && old.resolved {
            true
        } else {
            t.resolved
        };
        let mut comments = old.comments;
        for id in &t.comment_ids {
            if !comments.contains(id) {
                comments.push(id.clone());
            }
        }
        now.threads
            .insert(t.id.clone(), SeenThread { resolved, comments });
    }
    let Some(prev) = prev else {
        return (vec![], now);
    };

    let at = rfc3339(SystemTime::now());
    let mut out: Vec<Event> = vec![];
    let mut push = |name: &'static str, text: String, detail: Value| {
        out.push(Event {
            name,
            at: at.clone(),
            url: url.into(),
            detail,
            text,
        })
    };

    let moved = !prev.head.is_empty() && prev.head != now.head;
    let ci_of = |c: &str| {
        Some(c.to_string()).filter(|c| c != "none").map(|c| {
            if c == "success" {
                "passed".into()
            } else {
                c
            }
        })
    };
    let before = Snapshot {
        state: prev.state.clone(),
        head: prev.head.clone(),
        // a new head has its own run: a failure there is news even if the old head had failed too
        ci: if moved { None } else { ci_of(&prev.ci) },
    };
    let after = Snapshot {
        state: now.state.clone(),
        head: now.head.clone(),
        ci: ci_of(&now.ci),
    };
    let found = events::diff(&before, &after, &i.title, &|_, _| is_ancestor);
    for key in ["merged", "closed", "reopened", "new_commits", "force_push"] {
        if found.iter().any(|e| e.key == key) {
            match key {
                "merged" => push("merged", "merged".into(), json!({})),
                "closed" => push("closed", "closed without merging".into(), json!({})),
                "reopened" => push("reopened", "reopened".into(), json!({})),
                _ => {
                    let (name, label) = if key == "force_push" {
                        ("force_pushed", "force-pushed")
                    } else {
                        ("new_commits", "new commits")
                    };
                    push(
                        name,
                        format!("{label}  {} → {}", short(&prev.head), short(&now.head)),
                        json!({"old": prev.head, "new": now.head}),
                    );
                }
            }
        }
    }
    if prev.ci != now.ci || (moved && now.ci != "none") {
        push(
            "ci_changed",
            format!("checks {} → {}", prev.ci, now.ci),
            json!({"from": prev.ci, "to": now.ci, "head": now.head}),
        );
    }
    if found.iter().any(|e| e.key == "ci_failed") {
        let failed: Vec<&str> = poll
            .ci
            .jobs
            .iter()
            .filter(|j| j.state == perusal_providers::Ci::Failed)
            .map(|j| j.name.as_str())
            .collect();
        let text = if failed.is_empty() {
            "checks failed".to_string()
        } else {
            format!("checks failed  {}", failed.join(", "))
        };
        push(
            "ci_failed",
            text,
            json!({"head": now.head, "failed_jobs": failed}),
        );
    }

    let detail_of = |t: &Thread, i: usize| {
        let (author, body) = t.comments.get(i).cloned().unwrap_or_default();
        json!({"thread": t.id, "path": t.path, "line": t.line.or(t.old_line), "comment": t.comment_ids.get(i), "author": author, "body": body})
    };
    let place = |t: &Thread| match (&t.path, t.line.or(t.old_line)) {
        (Some(p), Some(l)) => format!("{p}:{l}"),
        (Some(p), None) => p.clone(),
        _ => "the request".into(),
    };
    let who = |t: &Thread, i: usize| t.comments.get(i).map(|c| c.0.clone()).unwrap_or_default();
    for t in poll
        .threads
        .iter()
        .filter(|t| !prev.threads.contains_key(&t.id))
    {
        push(
            "new_thread",
            format!("new thread {} on {} by {}", t.id, place(t), who(t, 0)),
            detail_of(t, 0),
        );
    }
    for t in poll.threads {
        let Some(old) = prev.threads.get(&t.id) else {
            continue;
        };
        for (i, id) in t.comment_ids.iter().enumerate() {
            if !old.comments.contains(id) {
                push(
                    "thread_reply",
                    format!("reply in thread {} by {}", t.id, who(t, i)),
                    detail_of(t, i),
                );
            }
        }
    }
    for t in poll.threads {
        let Some(old) = prev.threads.get(&t.id) else {
            continue;
        };
        if t.resolved && !old.resolved {
            push(
                "thread_resolved",
                format!("thread {} on {} resolved", t.id, place(t)),
                json!({"thread": t.id, "path": t.path}),
            );
        }
    }
    (out, now)
}

/// Whether `e` is what `--until` waits for. A run that was canceled counts as a failed one.
pub fn satisfies(e: &Event, until: &str) -> bool {
    e.name == until
        || (until == "ci_failed" && e.name == "ci_changed" && e.detail["to"] == "canceled")
}

/// Whether `e` should raise a desktop notification: the switches of `notify`, which the desktop app uses too. A CI change that
/// is not a result (a run started or restarted) has no switch of its own, so it follows the two CI ones: silent when both are
/// off. Thread events have no switch and never notify.
pub fn notifies(e: &Event, s: &Settings) -> bool {
    let on = |key| s.desktop_event_on(key);
    match e.name {
        "merged" | "closed" | "reopened" | "new_commits" | "ci_failed" => on(e.name),
        "force_pushed" => on("force_push"),
        "ci_changed" => match e.detail["to"].as_str() {
            Some("success") => on("ci_passed"),
            Some("canceled") => on("ci_failed"),
            // a failure is announced by `ci_failed`, and "no checks" is no run
            Some("pending" | "running") => on("ci_passed") || on("ci_failed"),
            _ => false,
        },
        _ => false,
    }
}

fn read_state(file: &Path) -> Value {
    std::fs::read_to_string(file)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({}))
}

/// What the last watch of this request saw.
pub fn load(file: &Path, url: &str) -> Option<Seen> {
    Seen::from_json(&read_state(file)[url])
}

pub fn save(file: &Path, url: &str, seen: &Seen) -> Result<()> {
    let mut all = read_state(file);
    all[url] = seen.to_json();
    let fail = |e: std::io::Error| Error::Internal(format!("{}: {e}", file.display()));
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir).map_err(fail)?;
    }
    let tmp = file.with_extension(format!("json.{}", std::process::id()));
    std::fs::write(&tmp, all.to_string()).map_err(fail)?;
    std::fs::rename(&tmp, file).map_err(fail)
}

#[derive(Debug, Clone)]
pub struct WatchOptions {
    pub interval: Duration,
    /// One poll, then return.
    pub once: bool,
    /// Return after the poll that saw this event.
    pub until: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WatchEnd {
    /// The `--until` event was seen.
    pub matched: bool,
    pub events: usize,
}

fn poll_once(host: &Host, prev: Option<&Seen>) -> Result<(Vec<Event>, Seen)> {
    let limit = Duration::from_secs(60);
    let info = host.info(limit)?;
    let ci = host.report(limit, &info.head_sha)?;
    let threads = host.threads()?;
    let ancestor = match prev {
        Some(p) if !p.head.is_empty() && p.head != info.head_sha => {
            host.is_ancestor(&p.head, &info.head_sha)?
        }
        _ => true,
    };
    let poll = Poll {
        info: &info,
        ci: &ci,
        threads: &threads,
    };
    Ok(changes(prev, &poll, &canonical(&host.mr), ancestor))
}

/// Polls the request, handing each event to `on_event`. `on_baseline` is called when there is nothing to compare the first poll
/// with. Runs until `--once` or `--until` is satisfied, or a call fails (a rate limit ends it; being offline is retried).
pub fn watch<E: From<Error>>(
    mr: &MrRef,
    state_file: &Path,
    o: &WatchOptions,
    mut on_baseline: impl FnMut(&Seen),
    mut on_event: impl FnMut(&Event) -> std::result::Result<(), E>,
) -> std::result::Result<WatchEnd, E> {
    let host = Host::new(mr)?;
    let url = canonical(mr);
    let mut prev = load(state_file, &url);
    let mut events = 0;
    let mut offline = 0;
    loop {
        let started = Instant::now();
        match poll_once(&host, prev.as_ref()) {
            Ok((found, now)) => {
                offline = 0;
                if prev.is_none() {
                    on_baseline(&now);
                }
                for e in &found {
                    on_event(e)?;
                }
                events += found.len();
                // only after they were handed over: an event that could not be printed is reported again next time
                if prev.as_ref() != Some(&now) {
                    save(state_file, &url, &now)?;
                }
                prev = Some(now);
                let matched = o
                    .until
                    .as_deref()
                    .is_some_and(|u| found.iter().any(|e| satisfies(e, u)));
                if matched || o.once {
                    return Ok(WatchEnd { matched, events });
                }
            }
            Err(Error::Offline(m)) if !o.once => {
                offline += 1;
                if offline > OFFLINE_RETRIES {
                    return Err(Error::Offline(m).into());
                }
            }
            Err(e) => return Err(e.into()),
        }
        std::thread::sleep(o.interval.saturating_sub(started.elapsed()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use perusal_providers::Ci;

    fn info(state: &str, head: &str) -> MrInfo {
        MrInfo {
            title: "T".into(),
            state: state.into(),
            author: "a".into(),
            head_sha: head.into(),
            base_ref: "main".into(),
            base_sha: String::new(),
            web_url: String::new(),
            description: String::new(),
            source_ref: "f".into(),
            author_avatar: String::new(),
            assignees: vec![],
            reviewers: vec![],
            labels: vec![],
            draft: false,
        }
    }
    fn ci(state: Ci) -> CiReport {
        CiReport {
            state,
            finished: true,
            jobs: vec![],
            url: None,
            unreadable: vec![],
        }
    }
    fn thread(id: &str, resolved: bool, node: bool, comments: &[&str]) -> Thread {
        Thread {
            id: id.into(),
            path: Some("a.rs".into()),
            line: Some(3),
            resolved,
            old_line: None,
            resolvable: true,
            file_level: false,
            comments: comments
                .iter()
                .map(|c| ("bob".to_string(), c.to_string()))
                .collect(),
            comment_ids: comments.iter().map(|c| c.to_string()).collect(),
            node_id: node.then(|| "n".into()),
            avatars: vec![],
        }
    }
    fn step(
        prev: Option<&Seen>,
        state: &str,
        head: &str,
        c: Ci,
        threads: &[Thread],
        ancestor: bool,
    ) -> (Vec<&'static str>, Seen) {
        let (i, c) = (info(state, head), ci(c));
        let (ev, seen) = changes(
            prev,
            &Poll {
                info: &i,
                ci: &c,
                threads,
            },
            "u",
            ancestor,
        );
        (ev.iter().map(|e| e.name).collect(), seen)
    }

    #[test]
    fn the_first_poll_is_the_baseline_and_events_come_in_a_fixed_order() {
        let (none, a) = step(
            None,
            "open",
            "a",
            Ci::Running,
            &[thread("1", false, true, &["x"])],
            true,
        );
        assert!(none.is_empty());
        let t = [
            thread("1", true, true, &["x", "y"]),
            thread("2", false, true, &["z"]),
        ];
        let (names, b) = step(Some(&a), "open", "b", Ci::Failed, &t, true);
        assert_eq!(
            names,
            [
                "new_commits",
                "ci_changed",
                "ci_failed",
                "new_thread",
                "thread_reply",
                "thread_resolved"
            ]
        );
        assert!(step(Some(&b), "open", "b", Ci::Failed, &t, true)
            .0
            .is_empty());
        assert_eq!(
            step(Some(&b), "open", "c", Ci::Failed, &t, false).0,
            ["force_pushed", "ci_changed", "ci_failed"]
        );
        assert_eq!(
            step(Some(&b), "merged", "b", Ci::Failed, &t, true).0,
            ["merged"]
        );
        assert_eq!(
            step(Some(&b), "closed", "b", Ci::Passed, &t, true).0,
            ["closed", "ci_changed"]
        );
    }

    #[test]
    fn a_list_the_host_could_not_give_does_not_repeat_events() {
        let t = [thread("1", true, true, &["x"])];
        let (_, a) = step(None, "open", "a", Ci::None, &t, true);
        // resolution unknown (no node id), then the thread missing altogether
        let (n, b) = step(
            Some(&a),
            "open",
            "a",
            Ci::None,
            &[thread("1", false, false, &["x"])],
            true,
        );
        assert!(n.is_empty());
        let (n, c) = step(Some(&b), "open", "a", Ci::None, &[], true);
        assert!(n.is_empty());
        assert!(step(Some(&c), "open", "a", Ci::None, &t, true).0.is_empty());
    }

    #[test]
    fn state_file_round_trip_and_until() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("s.json");
        let (_, a) = step(
            None,
            "open",
            "a",
            Ci::Passed,
            &[thread("1", false, true, &["x"])],
            true,
        );
        assert_eq!(load(&f, "u"), None);
        save(&f, "u", &a).unwrap();
        save(&f, "v", &Seen::default()).unwrap();
        assert_eq!(load(&f, "u"), Some(a.clone()));
        let (i, c) = (info("open", "a"), ci(Ci::Canceled));
        let ev = changes(
            Some(&a),
            &Poll {
                info: &i,
                ci: &c,
                threads: &[],
            },
            "u",
            true,
        )
        .0;
        assert!(
            satisfies(&ev[0], "ci_failed")
                && satisfies(&ev[0], "ci_changed")
                && !satisfies(&ev[0], "merged")
        );
    }

    #[test]
    fn times_are_utc_rfc3339() {
        assert_eq!(rfc3339(UNIX_EPOCH), "1970-01-01T00:00:00Z");
        assert_eq!(
            rfc3339(UNIX_EPOCH + Duration::from_secs(951_782_401)),
            "2000-02-29T00:00:01Z"
        );
    }

    #[test]
    fn notifications_follow_the_switches_of_each_event() {
        let e = |name: &'static str, to: &str| Event {
            name,
            at: String::new(),
            url: String::new(),
            detail: json!({ "to": to }),
            text: String::new(),
        };
        let mut s = Settings::default();
        for name in [
            "merged",
            "closed",
            "reopened",
            "new_commits",
            "force_pushed",
            "ci_failed",
        ] {
            assert!(notifies(&e(name, ""), &s), "{name}");
        }
        for to in ["success", "canceled", "pending", "running"] {
            assert!(notifies(&e("ci_changed", to), &s), "{to}");
        }
        for quiet in [
            e("ci_changed", "failed"),
            e("ci_changed", "none"),
            e("new_thread", ""),
            e("thread_reply", ""),
        ] {
            assert!(!notifies(&quiet, &s), "{quiet:?}");
        }
        s.desktop_events.insert("force_push".into(), false);
        s.desktop_events.insert("ci_failed".into(), false);
        assert!(!notifies(&e("force_pushed", ""), &s));
        assert!(
            !notifies(&e("ci_changed", "canceled"), &s)
                && notifies(&e("ci_changed", "running"), &s)
        );
        s.desktop_events.insert("ci_passed".into(), false);
        assert!(!notifies(&e("ci_changed", "running"), &s));
        s.desktop_events.clear();
        s.desktop_notifications = false;
        assert!(EVENTS.iter().all(|n| !notifies(&e(n, "success"), &s)));
    }
}
