//! The list of saved reviews: what the Recent page shows, filtered the way `review list` filters it, plus the retention rule.
use crate::{Error, Result};
use perusal_core::store::{RecentRow, Store};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    /// Not submitted yet.
    Open,
    Submitted,
    All,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Local,
    Remote,
}

#[derive(Debug, Clone)]
pub struct ListFilter {
    pub status: Status,
    /// `open`, `merged`, `closed`; `None` is any. Local branches have no request, so they never match a state.
    pub mr_state: Option<String>,
    pub kind: Option<Kind>,
    pub pinned: bool,
    /// Only reviews that would trigger the quit prompt (drafts, or partly viewed).
    pub unfinished: bool,
    /// Case-insensitive text matched against the title, the target and `#id`.
    pub query: Option<String>,
}

impl Default for ListFilter {
    fn default() -> Self {
        ListFilter {
            status: Status::Open,
            mr_state: None,
            kind: None,
            pinned: false,
            unfinished: false,
            query: None,
        }
    }
}

pub fn kind_of(key: &str) -> Kind {
    if key.starts_with("remote:") {
        Kind::Remote
    } else {
        Kind::Local
    }
}

/// The review as a target a person can type: `/path/to/repo:branch`, or the request URL.
pub fn target_of(key: &str) -> String {
    if let Some((repo, branch)) = crate::local::parse_local_key(key) {
        return format!("{}:{branch}", repo.display());
    }
    key.strip_prefix("remote:").unwrap_or(key).to_string()
}

/// Saved reviews in the Recent order (pinned first, then most recently opened) that pass `f`.
pub fn list(store: &Store, f: &ListFilter) -> Result<Vec<RecentRow>> {
    let rows = store
        .recent_rows()
        .map_err(|e| Error::Internal(format!("database: {e}")))?;
    let q = f.query.as_deref().map(str::to_lowercase);
    let mut out = vec![];
    for r in rows {
        let status_ok = match f.status {
            Status::All => true,
            Status::Submitted => r.state == "submitted",
            Status::Open => r.state != "submitted",
        };
        let ok = status_ok
            && f.mr_state.as_deref().is_none_or(|s| r.mr_state == s)
            && f.kind.is_none_or(|k| kind_of(&r.key) == k)
            && (!f.pinned || r.pinned)
            && q.as_deref().is_none_or(|q| {
                r.title.to_lowercase().contains(q)
                    || target_of(&r.key).to_lowercase().contains(q)
                    || format!("#{}", r.id) == *q
                    || r.id.to_string() == *q
            });
        if !ok {
            continue;
        }
        if f.unfinished && !store.unfinished(r.id).unwrap_or(false) {
            continue;
        }
        out.push(r);
    }
    Ok(out)
}

/// The retention default: submitted or merged reviews older than this many days expire.
pub const DEFAULT_RETENTION_DAYS: i64 = 30;

pub fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> Store {
        let s = Store::memory().unwrap();
        let a = s
            .open_review("local:/r/a#feat", "feat (local)", "feat", 4)
            .unwrap();
        let b = s
            .open_review(
                "remote:https://github.com/o/r/pull/12",
                "Fix the cache",
                "h",
                2,
            )
            .unwrap();
        let c = s
            .open_review("local:/r/c#old", "old (local)", "old", 1)
            .unwrap();
        s.set_pinned(b, true).unwrap();
        s.set_mr_state(b, "open").unwrap();
        s.set_state(c, "submitted").unwrap();
        s.set_viewed(a, "x", true).unwrap(); // partly viewed: unfinished
        s
    }

    fn ids(s: &Store, f: &ListFilter) -> Vec<i64> {
        list(s, f).unwrap().iter().map(|r| r.id).collect()
    }

    #[test]
    fn status_kind_pinned_and_query() {
        let s = store();
        assert_eq!(ids(&s, &ListFilter::default()), [2, 1]); // pinned first, submitted left out
        let all = ListFilter {
            status: Status::All,
            ..Default::default()
        };
        assert_eq!(ids(&s, &all), [2, 3, 1]);
        let sub = ListFilter {
            status: Status::Submitted,
            ..Default::default()
        };
        assert_eq!(ids(&s, &sub), [3]);
        let local = ListFilter {
            kind: Some(Kind::Local),
            ..Default::default()
        };
        assert_eq!(ids(&s, &local), [1]);
        let pinned = ListFilter {
            pinned: true,
            status: Status::All,
            ..Default::default()
        };
        assert_eq!(ids(&s, &pinned), [2]);
        let q = |t: &str| ListFilter {
            query: Some(t.into()),
            status: Status::All,
            ..Default::default()
        };
        assert_eq!(ids(&s, &q("CACHE")), [2]);
        assert_eq!(ids(&s, &q("github.com/o/r")), [2]);
        assert_eq!(ids(&s, &q("#3")), [3]);
        assert_eq!(ids(&s, &q("/r/a")), [1]);
    }

    #[test]
    fn mr_state_and_unfinished() {
        let s = store();
        let open = ListFilter {
            mr_state: Some("open".into()),
            ..Default::default()
        };
        assert_eq!(ids(&s, &open), [2]);
        let unfinished = ListFilter {
            unfinished: true,
            ..Default::default()
        };
        assert_eq!(ids(&s, &unfinished), [1]);
    }

    #[test]
    fn targets_and_kinds() {
        assert_eq!(target_of("local:/r/a#feat/x"), "/r/a:feat/x");
        assert_eq!(
            target_of("remote:https://h/o/r/pull/1"),
            "https://h/o/r/pull/1"
        );
        assert_eq!(
            (kind_of("local:/a#b"), kind_of("remote:x")),
            (Kind::Local, Kind::Remote)
        );
    }
}
