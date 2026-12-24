//! CI of a pull or merge request: one look at it (`ci status`), waiting for it (`ci wait`), and the host connection both share
//! with [`crate::watch`].
use crate::remote::{canonical, norm_state, provider, rt};
use crate::{token_for, Error, Result};
use perusal_app::ci::{poll_interval, CiState};
use perusal_providers::{Ci, CiReport, Job, MrInfo, MrRef, Provider, Thread};
use std::future::Future;
use std::time::{Duration, Instant};

/// Longest a single host call may take.
const CALL_LIMIT: Duration = Duration::from_secs(60);
/// Consecutive "offline" polls a long wait rides out before giving up.
pub const OFFLINE_RETRIES: u32 = 3;
/// Longest pause before a success is confirmed by a second look.
const CONFIRM_AFTER: Duration = Duration::from_secs(10);

/// The state words of `ci` and `watch`: none, pending, running, success, failed, canceled.
pub fn state_word(c: &Ci) -> &'static str {
    match c {
        Ci::None => "none",
        Ci::Pending => "pending",
        Ci::Running => "running",
        Ci::Passed => "success",
        Ci::Failed => "failed",
        Ci::Canceled => "canceled",
    }
}

/// `30`, `30s`, `20m`, `1h` or `500ms`. A bare number is seconds.
pub fn parse_duration(s: &str) -> std::result::Result<Duration, String> {
    let s = s.trim();
    let split = s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len());
    let bad = || format!("'{s}' is not a duration (30, 45s, 20m, 1h)");
    let n: u64 = s[..split].parse().map_err(|_| bad())?;
    match &s[split..] {
        "" | "s" => Ok(Duration::from_secs(n)),
        "ms" => Ok(Duration::from_millis(n)),
        "m" => Ok(Duration::from_secs(n.saturating_mul(60))),
        "h" => Ok(Duration::from_secs(n.saturating_mul(3600))),
        _ => Err(bad()),
    }
}

/// `PERUSAL_POLL_SECS`, when it is a positive number.
pub fn poll_secs_env() -> Option<Duration> {
    std::env::var("PERUSAL_POLL_SECS")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .filter(|n| *n > 0)
        .map(Duration::from_secs)
}

/// A connection to the host of one request.
pub(crate) struct Host {
    pub mr: MrRef,
    p: Box<dyn Provider>,
    rt: tokio::runtime::Runtime,
}

impl Host {
    pub(crate) fn new(mr: &MrRef) -> Result<Host> {
        let token = token_for(&mr.host).unwrap_or_default();
        Ok(Host {
            mr: mr.clone(),
            p: provider(mr, token)?,
            rt: rt()?,
        })
    }
    fn call<T>(
        &self,
        limit: Duration,
        f: impl Future<Output = perusal_providers::Result<T>>,
    ) -> Result<T> {
        match self
            .rt
            .block_on(async { tokio::time::timeout(limit, f).await })
        {
            Ok(r) => r.map_err(|e| Error::from_host(e, &self.mr.host)),
            Err(_) => Err(Error::Offline(format!(
                "{} did not answer in time",
                self.mr.host
            ))),
        }
    }
    pub(crate) fn info(&self, limit: Duration) -> Result<MrInfo> {
        self.call(limit, self.p.mr_info(&self.mr))
    }
    pub(crate) fn report(&self, limit: Duration, head: &str) -> Result<CiReport> {
        self.call(limit, self.p.ci_report(&self.mr, head))
    }
    pub(crate) fn threads(&self) -> Result<Vec<Thread>> {
        self.call(CALL_LIMIT, self.p.threads(&self.mr))
    }
    pub(crate) fn is_ancestor(&self, old: &str, new: &str) -> Result<bool> {
        self.call(CALL_LIMIT, self.p.is_ancestor(&self.mr, old, new))
    }
    fn status_within(&self, limit: Duration) -> Result<Status> {
        let info = self.info(limit)?;
        let r = self.report(limit, &info.head_sha)?;
        let url = canonical(&self.mr);
        let ci_url = r
            .url
            .unwrap_or_else(|| perusal_providers::ci_page(&self.mr.kind, &url));
        Ok(Status {
            url,
            ci_url,
            title: info.title,
            request_state: norm_state(&info.state),
            head: info.head_sha,
            state: r.state,
            finished: r.finished,
            jobs: r.jobs,
            unreadable: r.unreadable,
        })
    }
}

/// The CI of a request's current head.
#[derive(Debug, Clone, PartialEq)]
pub struct Status {
    pub url: String,
    pub ci_url: String,
    pub title: String,
    /// `open`, `merged` or `closed`.
    pub request_state: String,
    pub head: String,
    pub state: Ci,
    pub finished: bool,
    pub jobs: Vec<Job>,
    pub unreadable: Vec<&'static str>,
}

impl Status {
    pub fn done_jobs(&self) -> usize {
        self.jobs
            .iter()
            .filter(|j| !matches!(j.state, Ci::Running | Ci::Pending))
            .count()
    }
    pub fn failed_jobs(&self) -> Vec<String> {
        self.jobs
            .iter()
            .filter(|j| j.state == Ci::Failed)
            .map(|j| j.name.clone())
            .collect()
    }
}

/// One look, without waiting.
pub fn status(mr: &MrRef) -> Result<Status> {
    Host::new(mr)?.status_within(CALL_LIMIT)
}

/// How a wait ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Success,
    Failed,
    Canceled,
    /// It would be a success, but the token may not read every result.
    Incomplete,
    TimedOut,
}

/// The verdict on a status, or `None` to keep waiting. No checks at all is not a success: right after a push the host has not
/// created them yet.
pub fn verdict(s: &Status) -> Option<Outcome> {
    if !s.finished {
        return None;
    }
    match s.state {
        Ci::Failed => Some(Outcome::Failed),
        Ci::Canceled => Some(Outcome::Canceled),
        Ci::Passed if !s.unreadable.is_empty() => Some(Outcome::Incomplete),
        Ci::Passed => Some(Outcome::Success),
        Ci::None | Ci::Pending | Ci::Running => None,
    }
}

#[derive(Debug, Clone)]
pub struct WaitOptions {
    /// `None`: the desktop app's cadence (15 s while running, else 60 s).
    pub interval: Option<Duration>,
    pub timeout: Duration,
}

/// Whether `now` repeats a success seen by the previous poll. Hosts can create checks (jobs behind `needs:`, external statuses)
/// after the earlier ones finish, so one green look is not enough.
fn confirmed(prev: Option<&Status>, now: &Status) -> bool {
    prev.is_some_and(|p| {
        verdict(p) == verdict(now) && p.head == now.head && p.jobs.len() == now.jobs.len()
    })
}

/// Polls until CI finishes or `timeout` passes. A success counts once two polls in a row agree on it. `on_change` is called for the first status and whenever the head, the state or the
/// number of finished jobs changes.
pub fn wait<E: From<Error>>(
    mr: &MrRef,
    o: &WaitOptions,
    mut on_change: impl FnMut(&Status) -> std::result::Result<(), E>,
) -> std::result::Result<(Outcome, Status), E> {
    let host = Host::new(mr)?;
    let start = Instant::now();
    let mut last: Option<Status> = None;
    let mut offline = 0;
    loop {
        let left = o.timeout.saturating_sub(start.elapsed());
        let limit = left.clamp(Duration::from_secs(5), CALL_LIMIT);
        let mut confirming = false;
        match host.status_within(limit) {
            Ok(s) => {
                offline = 0;
                let changed = last.as_ref().is_none_or(|p| {
                    (p.state != s.state)
                        || p.head != s.head
                        || p.done_jobs() != s.done_jobs()
                        || p.jobs.len() != s.jobs.len()
                });
                if changed {
                    on_change(&s)?;
                }
                match verdict(&s) {
                    Some(Outcome::Success | Outcome::Incomplete)
                        if !confirmed(last.as_ref(), &s) =>
                    {
                        confirming = true
                    }
                    Some(v) => return Ok((v, s)),
                    None => {}
                }
                last = Some(s);
            }
            Err(Error::Offline(m)) => {
                offline += 1;
                if offline > OFFLINE_RETRIES {
                    return Err(Error::Offline(m).into());
                }
            }
            Err(e) => return Err(e.into()),
        }
        let left = o.timeout.saturating_sub(start.elapsed());
        if left.is_zero() {
            return match last {
                Some(s) => Ok((Outcome::TimedOut, s)),
                None => Err(Error::Offline(
                    "the host could not be reached before the timeout".into(),
                )
                .into()),
            };
        }
        let running = last.as_ref().is_some_and(|s| s.state == Ci::Running);
        let cadence = o.interval.unwrap_or_else(|| {
            let st = if running {
                CiState::Running
            } else {
                CiState::Pending
            };
            poll_interval(st, true, true).expect("a focused window always polls")
        });
        let pause = if confirming {
            o.interval.map_or(CONFIRM_AFTER, |i| i.min(CONFIRM_AFTER))
        } else {
            cadence
        };
        std::thread::sleep(pause.min(left));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn status_of(state: Ci, finished: bool) -> Status {
        Status {
            url: String::new(),
            ci_url: String::new(),
            title: String::new(),
            request_state: "open".into(),
            head: "h".into(),
            state,
            finished,
            jobs: vec![],
            unreadable: vec![],
        }
    }

    #[test]
    fn only_a_finished_run_has_a_verdict_and_no_checks_is_not_success() {
        assert_eq!(
            verdict(&status_of(Ci::Passed, true)),
            Some(Outcome::Success)
        );
        assert_eq!(verdict(&status_of(Ci::Failed, true)), Some(Outcome::Failed));
        assert_eq!(verdict(&status_of(Ci::Failed, false)), None);
        assert_eq!(
            verdict(&status_of(Ci::Canceled, true)),
            Some(Outcome::Canceled)
        );
        assert_eq!(verdict(&status_of(Ci::None, true)), None);
        assert_eq!(verdict(&status_of(Ci::Running, false)), None);
        let mut s = status_of(Ci::Passed, true);
        s.unreadable = vec!["check runs"];
        assert_eq!(verdict(&s), Some(Outcome::Incomplete));
    }

    #[test]
    fn durations() {
        assert_eq!(parse_duration("30"), Ok(Duration::from_secs(30)));
        assert_eq!(parse_duration("20m"), Ok(Duration::from_secs(1200)));
        assert_eq!(parse_duration("1h"), Ok(Duration::from_secs(3600)));
        assert_eq!(parse_duration("5ms"), Ok(Duration::from_millis(5)));
        for bad in ["", "m", "-1", "3d", "1.5"] {
            assert!(parse_duration(bad).is_err(), "{bad}");
        }
    }
}
