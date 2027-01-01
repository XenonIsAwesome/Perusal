use crate::*;
use serde_json::{json, Value};

pub struct GitHub {
    pub http: reqwest::Client,
    pub api: String,
    pub token: String,
}

impl GitHub {
    /// github.com uses api.github.com; Enterprise Server serves the API at https://host/api/v3.
    pub fn api_base(host: &str) -> String {
        if host == "github.com" {
            "https://api.github.com".into()
        } else {
            format!("https://{host}/api/v3")
        }
    }
    fn req(&self, m: reqwest::Method, path: &str) -> reqwest::RequestBuilder {
        let r = self
            .http
            .request(m, format!("{}{path}", self.api))
            .header("accept", "application/vnd.github+json");
        // an empty token must not send `Authorization: Bearer ` (GitHub answers 401 to it, even for public repositories)
        if self.token.is_empty() {
            r
        } else {
            r.bearer_auth(&self.token)
        }
    }
}

impl GitHub {
    /// Every item of a list endpoint that wraps it in an object under `key`.
    async fn wrapped_pages(&self, path: &str, key: &str) -> Result<Vec<Value>> {
        let mut out = vec![];
        for page in 1..=MAX_PAGES {
            let v: Value = check(
                self.req(
                    reqwest::Method::GET,
                    &format!("{path}?per_page={PAGE}&page={page}"),
                )
                .send()
                .await,
            )
            .await?
            .json()
            .await
            .map_err(|e| Error::Offline(e.to_string()))?;
            let items = v[key].as_array().cloned().unwrap_or_default();
            let full = items.len() >= PAGE;
            out.extend(items);
            if !full {
                break;
            }
        }
        Ok(out)
    }
    async fn check_runs(&self, r: &MrRef, sha: &str) -> Result<Vec<Job>> {
        let runs = self
            .wrapped_pages(
                &format!("/repos/{}/commits/{sha}/check-runs", r.project),
                "check_runs",
            )
            .await?;
        Ok(runs
            .iter()
            .map(|x| {
                let s = |k: &str| x[k].as_str().unwrap_or("").to_string();
                let (status, conclusion) = (s("status"), s("conclusion"));
                let state = match (status.as_str(), conclusion.as_str()) {
                    (_, "failure" | "timed_out" | "action_required" | "startup_failure") => {
                        Ci::Failed
                    }
                    ("in_progress", _) => Ci::Running,
                    ("queued" | "pending" | "waiting" | "requested", _) => Ci::Pending,
                    (_, "cancelled" | "stale") => Ci::Canceled,
                    (_, "skipped") => Ci::None,
                    _ => Ci::Passed,
                };
                Job {
                    name: s("name"),
                    state,
                    detail: if conclusion.is_empty() {
                        status
                    } else {
                        conclusion
                    },
                    group: "check".into(),
                    url: s("html_url"),
                }
            })
            .collect())
    }
    /// The latest commit status of each context.
    async fn statuses(&self, r: &MrRef, sha: &str) -> Result<Vec<Job>> {
        let list = self
            .wrapped_pages(
                &format!("/repos/{}/commits/{sha}/status", r.project),
                "statuses",
            )
            .await?;
        Ok(list
            .iter()
            .map(|x| {
                let s = |k: &str| x[k].as_str().unwrap_or("").to_string();
                let detail = s("state");
                let state = match detail.as_str() {
                    "success" => Ci::Passed,
                    "pending" => Ci::Pending,
                    _ => Ci::Failed,
                };
                Job {
                    name: s("context"),
                    state,
                    detail,
                    group: "status".into(),
                    url: s("target_url"),
                }
            })
            .collect())
    }
    /// Every item of a list endpoint (`path` without paging parameters).
    async fn pages(&self, path: &str) -> Result<Vec<Value>> {
        let mut out = vec![];
        for page in 1..=MAX_PAGES {
            let v: Vec<Value> = check(
                self.req(
                    reqwest::Method::GET,
                    &format!("{path}?per_page={PAGE}&page={page}"),
                )
                .send()
                .await,
            )
            .await?
            .json()
            .await
            .map_err(|e| Error::Offline(e.to_string()))?;
            let full = v.len() >= PAGE;
            out.extend(v);
            if !full {
                break;
            }
        }
        Ok(out)
    }
    /// The REST path of one comment. Ids of conversation (issue) comments carry an `i` prefix, review comments are bare numbers.
    fn comment_path(r: &MrRef, comment: &str) -> String {
        match comment.strip_prefix('i') {
            Some(id) => format!("/repos/{}/issues/comments/{id}", r.project),
            None => format!("/repos/{}/pulls/comments/{comment}", r.project),
        }
    }
    /// Every pull request in the repositories you can push to (the ones you can review with effect), newest activity first.
    /// Capped at the 40 most recently pushed repositories with 100 pull requests each; repositories are queried concurrently
    /// and one failing repository is skipped.
    async fn reviewable(&self, host: &str, state: StateFilter) -> Result<Vec<RemoteMr>> {
        let repos: Vec<Value> = check(self.req(reqwest::Method::GET, "/user/repos?affiliation=owner,collaborator,organization_member&sort=pushed&per_page=100").send().await).await?.json().await.map_err(|e| Error::Offline(e.to_string()))?;
        let names: Vec<String> = repos
            .iter()
            .filter(|r| {
                r["archived"].as_bool() != Some(true)
                    && r.pointer("/permissions/push")
                        .and_then(|x| x.as_bool())
                        .unwrap_or(false)
            })
            .filter_map(|r| r["full_name"].as_str().map(String::from))
            .take(40)
            .collect();
        let st = match state {
            StateFilter::Open => "open",
            StateFilter::All => "all",
            _ => "closed",
        };
        // Queried in small waves: firing 40 requests at once trips GitHub's abuse limits, and the repositories that then fail would silently be missing.
        let mut results = vec![];
        for wave in names.chunks(8) {
            let mut set = tokio::task::JoinSet::new();
            for n in wave.iter().cloned() {
                let (http, api, token) = (self.http.clone(), self.api.clone(), self.token.clone());
                set.spawn(async move {
                    let g = GitHub { http, api, token };
                    let url = format!(
                        "/repos/{n}/pulls?state={st}&sort=updated&direction=desc&per_page={PAGE}"
                    );
                    let mut last = None;
                    for attempt in 0..2 {
                        if attempt > 0 {
                            tokio::time::sleep(std::time::Duration::from_millis(400)).await;
                        }
                        match check(g.req(reqwest::Method::GET, &url).send().await).await {
                            Ok(r) => {
                                return match r.json::<Vec<Value>>().await {
                                    Ok(v) => Ok((n, v)),
                                    Err(e) => Err(Error::Offline(e.to_string())),
                                }
                            }
                            Err(Error::Unauthorized) => return Err(Error::Unauthorized),
                            Err(e) => last = Some(e),
                        }
                    }
                    Err(last.unwrap_or(Error::Offline("no answer".into())))
                });
            }
            while let Some(r) = set.join_next().await {
                if let Ok(r) = r {
                    results.push(r);
                }
            }
        }
        let (mut out, mut requested, mut first_err, mut ok_any) = (vec![], vec![], None, false);
        let mut search_err = None;
        // Pull requests that ask for your review in repositories outside the capped list (or where you cannot push) come from search.
        // (an unreachable search is kept as the error to report when nothing else came back)
        {
            let st_q = match state {
                StateFilter::Open => "+is:open",
                StateFilter::Merged => "+is:merged",
                StateFilter::Closed => "+is:closed+is:unmerged",
                StateFilter::All => "",
            };
            let q = format!("/search/issues?q=is:pr+review-requested:@me{st_q}&sort=updated&order=desc&per_page=50");
            match check(self.req(reqwest::Method::GET, &q).send().await).await {
                Ok(resp) => match resp.json::<Value>().await {
                    Ok(v) => requested.extend(
                        v["items"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .map(|i| search_row(i, host)),
                    ),
                    Err(e) => {
                        search_err = Some(Error::Offline(e.to_string()));
                    }
                },
                Err(e) => {
                    search_err = Some(e);
                }
            }
        }
        for r in results {
            let (project, list) = match r {
                Ok(v) => v,
                Err(e) => {
                    first_err.get_or_insert(e);
                    continue;
                }
            };
            ok_any = true;
            for p in list {
                let merged = !p["merged_at"].is_null();
                let state_s = if merged {
                    "merged"
                } else if p["state"] == "open" {
                    "open"
                } else {
                    "closed"
                };
                if (state == StateFilter::Merged && !merged)
                    || (state == StateFilter::Closed && merged)
                {
                    continue;
                }
                out.push(RemoteMr {
                    url: p["html_url"].as_str().unwrap_or("").into(),
                    title: p["title"].as_str().unwrap_or("").into(),
                    project: project.clone(),
                    number: p["number"].as_u64().unwrap_or(0),
                    author: p
                        .pointer("/user/login")
                        .and_then(|x| x.as_str())
                        .unwrap_or("")
                        .into(),
                    state: state_s.into(),
                    updated: p["updated_at"].as_str().unwrap_or("").into(),
                    host: host.into(),
                    kind: Kind::GitHub,
                    author_avatar: p
                        .pointer("/user/avatar_url")
                        .and_then(|x| x.as_str())
                        .unwrap_or("")
                        .into(),
                    assignees: people(&p["assignees"], "login"),
                    reviewers: people(&p["requested_reviewers"], "login"),
                    labels: p["labels"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|l| l["name"].as_str().map(String::from))
                        .collect(),
                    description: p["body"].as_str().unwrap_or("").into(),
                    draft: p["draft"].as_bool() == Some(true),
                });
            }
        }
        // the same pull request can come from both sources: keep the repository listing's richer row (it has the reviewer list)
        let mut seen = std::collections::HashSet::new();
        out.extend(requested);
        out.retain(|m| seen.insert(m.url.clone()));
        // every repository failing (rate limit, expired token) is an error, not an empty list; the repositories' error is the more telling one
        let first_err = first_err.or(search_err);
        match first_err {
            Some(e) if !ok_any && out.is_empty() => Err(e),
            _ => Ok(out),
        }
    }
    fn graphql_url(&self) -> String {
        if self.api.ends_with("/api/v3") {
            self.api.replace("/api/v3", "/api/graphql")
        } else {
            format!("{}/graphql", self.api)
        }
    }
    /// Review threads by the database id of their first comment: (GraphQL node id, resolved). Paged (capped at 50 pages); empty on any failure.
    /// A review that has comments on whole files: a pending review with the line comments, each file comment added to it
    /// (only GraphQL can), then submitted. Nothing is visible before the last step, and a failure deletes the pending review.
    async fn submit_pending(
        &self,
        r: &MrRef,
        s: &Submission,
        event: &str,
        lines: &[Value],
        files: &[&InlineComment],
    ) -> Result<()> {
        let reviews = format!("/repos/{}/pulls/{}/reviews", r.project, r.number);
        let pending: Value = check(
            self.req(reqwest::Method::POST, &reviews)
                .json(&json!({"commit_id": s.head_sha, "comments": lines}))
                .send()
                .await,
        )
        .await?
        .json()
        .await
        .map_err(|e| Error::Offline(e.to_string()))?;
        let (Some(id), Some(node)) = (pending["id"].as_u64(), pending["node_id"].as_str()) else {
            return Err(Error::Http(
                0,
                "GitHub did not name the review it created".into(),
            ));
        };
        let sent: Result<()> = async {
            let query = "mutation($r:ID!,$p:String!,$b:String!){addPullRequestReviewThread(input:{pullRequestReviewId:$r,path:$p,body:$b,subjectType:FILE}){thread{id}}}";
            for c in files {
                let v: Value = check(
                    self.http
                        .post(self.graphql_url())
                        .bearer_auth(&self.token)
                        .json(&json!({"query": query, "variables": {"r": node, "p": c.path, "b": c.body}}))
                        .send()
                        .await,
                )
                .await?
                .json()
                .await
                .map_err(|e| Error::Offline(e.to_string()))?;
                // GraphQL reports failures inside a 200 answer
                let added = v.pointer("/data/addPullRequestReviewThread/thread/id");
                if added.and_then(Value::as_str).is_none() {
                    let why = v.pointer("/errors/0/message").and_then(Value::as_str);
                    return Err(Error::Http(
                        422,
                        json!({"message": format!("the comment on {} was refused: {}", c.path, why.unwrap_or("no reason given"))}).to_string(),
                    ));
                }
            }
            check(
                self.req(reqwest::Method::POST, &format!("{reviews}/{id}/events"))
                    .json(&json!({"event": event, "body": s.summary}))
                    .send()
                    .await,
            )
            .await
            .map(|_| ())
        }
        .await;
        if sent.is_err() {
            let _ = self
                .req(reqwest::Method::DELETE, &format!("{reviews}/{id}"))
                .send()
                .await;
        }
        sent
    }

    async fn graphql_threads(
        &self,
        r: &MrRef,
    ) -> std::collections::HashMap<String, (Option<String>, bool)> {
        let mut m = std::collections::HashMap::new();
        let Some((owner, name)) = r.project.split_once('/') else {
            return m;
        };
        let gql = self.graphql_url();
        let mut cursor = Value::Null;
        for _ in 0..50 {
            let q = json!({"query": "query($o:String!,$n:String!,$p:Int!,$c:String){repository(owner:$o,name:$n){pullRequest(number:$p){reviewThreads(first:100,after:$c){pageInfo{hasNextPage endCursor} nodes{id isResolved comments(first:1){nodes{databaseId}}}}}}}",
                "variables": {"o": owner, "n": name, "p": r.number, "c": cursor}});
            let Ok(resp) = check(
                self.http
                    .post(&gql)
                    .bearer_auth(&self.token)
                    .json(&q)
                    .send()
                    .await,
            )
            .await
            else {
                break;
            };
            let Ok(v) = resp.json::<Value>().await else {
                break;
            };
            let Some(rt) = v.pointer("/data/repository/pullRequest/reviewThreads") else {
                break;
            };
            for n in rt["nodes"].as_array().into_iter().flatten() {
                if let Some(db) = n
                    .pointer("/comments/nodes/0/databaseId")
                    .and_then(|x| x.as_u64())
                {
                    m.insert(
                        db.to_string(),
                        (
                            n["id"].as_str().map(String::from),
                            n["isResolved"].as_bool() == Some(true),
                        ),
                    );
                }
            }
            if rt
                .pointer("/pageInfo/hasNextPage")
                .and_then(|x| x.as_bool())
                != Some(true)
            {
                break;
            }
            cursor = rt
                .pointer("/pageInfo/endCursor")
                .cloned()
                .unwrap_or(Value::Null);
            if cursor.is_null() {
                break;
            }
        }
        m
    }
}

#[async_trait::async_trait]
impl Provider for GitHub {
    async fn mr_info(&self, r: &MrRef) -> Result<MrInfo> {
        let v: Value = check(
            self.req(
                reqwest::Method::GET,
                &format!("/repos/{}/pulls/{}", r.project, r.number),
            )
            .send()
            .await,
        )
        .await?
        .json()
        .await
        .map_err(|e| Error::Offline(e.to_string()))?;
        let s = |p: &str| {
            v.pointer(p)
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .to_string()
        };
        let state = if v["merged"].as_bool() == Some(true) {
            "merged".into()
        } else {
            s("/state")
        };
        Ok(MrInfo {
            title: s("/title"),
            state,
            author: s("/user/login"),
            head_sha: s("/head/sha"),
            base_ref: s("/base/ref"),
            base_sha: s("/base/sha"),
            web_url: s("/html_url"),
            description: s("/body"),
            source_ref: s("/head/ref"),
            author_avatar: s("/user/avatar_url"),
            assignees: people(&v["assignees"], "login"),
            reviewers: people(&v["requested_reviewers"], "login"),
            labels: v["labels"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|l| l["name"].as_str().map(String::from))
                .collect(),
            draft: v["draft"].as_bool() == Some(true),
        })
    }
    async fn threads(&self, r: &MrRef) -> Result<Vec<Thread>> {
        let v = self
            .pages(&format!("/repos/{}/pulls/{}/comments", r.project, r.number))
            .await?;
        let mut out: Vec<Thread> = Vec::new();
        for c in v {
            let root = c["in_reply_to_id"]
                .as_u64()
                .map(|x| x.to_string())
                .unwrap_or(c["id"].to_string());
            let who = c["user"]["login"].as_str().unwrap_or("").to_string();
            let body = c["body"].as_str().unwrap_or("").to_string();
            let av = c["user"]["avatar_url"].as_str().unwrap_or("").to_string();
            let cid = c["id"].to_string();
            if let Some(t) = out.iter_mut().find(|t| t.id == root) {
                t.comments.push((who, body));
                t.avatars.push(av);
                t.comment_ids.push(cid);
            } else {
                let line = c["line"].as_u64().map(|l| l as u32);
                out.push(Thread {
                    id: root,
                    path: c["path"].as_str().map(String::from),
                    line,
                    old_line: line.filter(|_| c["side"] == "LEFT"),
                    file_level: c["subject_type"] == "file",
                    resolvable: true,
                    resolved: false,
                    comments: vec![(who, body)],
                    avatars: vec![av],
                    comment_ids: vec![cid],
                    node_id: None,
                });
            }
        }
        // the REST API does not say which review threads are resolved nor gives their GraphQL ids; ask GraphQL (best effort)
        for (root, (node, done)) in self.graphql_threads(r).await {
            if let Some(t) = out.iter_mut().find(|t| t.id == root) {
                t.node_id = node;
                t.resolved = done;
            }
        }
        // general conversation on the pull request (issue comments); optional, so a failure here keeps the inline threads
        if let Ok(list) = self
            .pages(&format!(
                "/repos/{}/issues/{}/comments",
                r.project, r.number
            ))
            .await
        {
            for c in list {
                out.push(Thread {
                    id: format!("i{}", c["id"]),
                    path: None,
                    line: None,
                    old_line: None,
                    file_level: false,
                    resolvable: false,
                    resolved: false,
                    comments: vec![(
                        c["user"]["login"].as_str().unwrap_or("").to_string(),
                        c["body"].as_str().unwrap_or("").to_string(),
                    )],
                    avatars: vec![c["user"]["avatar_url"].as_str().unwrap_or("").to_string()],
                    comment_ids: vec![format!("i{}", c["id"])],
                    node_id: None,
                });
            }
        }
        Ok(out)
    }
    /// One review call carrying all comments, so a failure leaves nothing posted. With comments on whole files, which that
    /// call does not take, the review is built as a pending one and submitted at the end (see `submit_pending`).
    async fn submit(&self, r: &MrRef, s: &Submission) -> Result<()> {
        let event = match s.verdict {
            Verdict::Approve => "APPROVE",
            Verdict::RequestChanges => "REQUEST_CHANGES",
            Verdict::Comment => "COMMENT",
        };
        let (files, lines): (Vec<&InlineComment>, Vec<&InlineComment>) =
            s.comments.iter().partition(|c| c.is_file());
        let comments: Vec<Value> = lines.iter().map(|c| if c.start_line != c.end_line {
            json!({"path": c.path, "start_line": c.start_line, "line": c.end_line, "side": if c.old_side { "LEFT" } else { "RIGHT" }, "start_side": if c.old_side { "LEFT" } else { "RIGHT" }, "body": c.body})
        } else { json!({"path": c.path, "line": c.end_line, "side": if c.old_side { "LEFT" } else { "RIGHT" }, "body": c.body}) }).collect();
        let body = json!({"commit_id": s.head_sha, "body": s.summary, "event": event, "comments": comments});
        if !files.is_empty() {
            self.submit_pending(r, s, event, &comments, &files).await?;
        }
        // A review with nothing to say (no summary, no inline comments, a plain Comment verdict) is rejected by GitHub; skip it when only general comments remain.
        else if !(s.verdict == Verdict::Comment
            && s.summary.is_empty()
            && s.comments.is_empty()
            && !s.general.is_empty())
        {
            check(
                self.req(
                    reqwest::Method::POST,
                    &format!("/repos/{}/pulls/{}/reviews", r.project, r.number),
                )
                .json(&body)
                .send()
                .await,
            )
            .await?;
        }
        // General comments are conversation threads (issue comments), posted after the review that carries the verdict.
        for g in &s.general {
            check(
                self.req(
                    reqwest::Method::POST,
                    &format!("/repos/{}/issues/{}/comments", r.project, r.number),
                )
                .json(&json!({"body": g}))
                .send()
                .await,
            )
            .await?;
        }
        Ok(())
    }
    async fn ci(&self, r: &MrRef, sha: &str) -> Result<Ci> {
        Ok(self.ci_report(r, sha).await?.state)
    }
    async fn ci_report(&self, r: &MrRef, sha: &str) -> Result<CiReport> {
        let mut unreadable = vec![];
        let mut jobs = vec![];
        let mut refused = None;
        match self.check_runs(r, sha).await {
            Ok(v) => jobs = v,
            Err(e @ Error::Http(403, _)) => {
                unreadable.push("check runs");
                refused = Some(e)
            }
            Err(e) => return Err(e),
        }
        match self.statuses(r, sha).await {
            Ok(v) => jobs.extend(v),
            Err(Error::Http(404, _)) => {}
            Err(e @ Error::Http(403, _)) => {
                if refused.is_some() {
                    return Err(e);
                }
                unreadable.push("commit statuses")
            }
            Err(e) => return Err(e),
        }
        let state = aggregate(&jobs);
        let finished = !jobs
            .iter()
            .any(|j| matches!(j.state, Ci::Running | Ci::Pending));
        Ok(CiReport {
            state,
            finished,
            jobs,
            url: None,
            unreadable,
        })
    }
    async fn is_ancestor(&self, r: &MrRef, old: &str, new: &str) -> Result<bool> {
        match check(
            self.req(
                reqwest::Method::GET,
                &format!("/repos/{}/compare/{old}...{new}?per_page=1", r.project),
            )
            .send()
            .await,
        )
        .await
        {
            Ok(resp) => {
                let v: Value = resp
                    .json()
                    .await
                    .map_err(|e| Error::Offline(e.to_string()))?;
                Ok(matches!(v["status"].as_str(), Some("ahead" | "identical")))
            }
            Err(Error::Http(404 | 422, _)) => Ok(false),
            Err(e) => Err(e),
        }
    }
    async fn request_review(&self, r: &MrRef, users: &[String]) -> Result<()> {
        check(
            self.req(
                reqwest::Method::POST,
                &format!(
                    "/repos/{}/pulls/{}/requested_reviewers",
                    r.project, r.number
                ),
            )
            .json(&json!({"reviewers": users}))
            .send()
            .await,
        )
        .await
        .map(|_| ())
    }
    async fn set_viewed(&self, r: &MrRef, path: &str, viewed: bool) -> Result<()> {
        // GraphQL: needs the PR node id first.
        let gql = self.graphql_url();
        let q = json!({"query": "query($o:String!,$r:String!,$n:Int!){repository(owner:$o,name:$r){pullRequest(number:$n){id}}}",
            "variables": {"o": r.project.split('/').next(), "r": r.project.split('/').nth(1), "n": r.number}});
        let v: Value = check(
            self.http
                .post(&gql)
                .bearer_auth(&self.token)
                .json(&q)
                .send()
                .await,
        )
        .await?
        .json()
        .await
        .map_err(|e| Error::Offline(e.to_string()))?;
        let id = v
            .pointer("/data/repository/pullRequest/id")
            .and_then(|x| x.as_str())
            .ok_or(Error::Http(0, "no PR id".into()))?
            .to_string();
        let m = if viewed {
            "markFileAsViewed"
        } else {
            "unmarkFileAsViewed"
        };
        let q = json!({"query": format!("mutation($i:ID!,$p:String!){{{m}(input:{{pullRequestId:$i,path:$p}}){{clientMutationId}}}}"), "variables": {"i": id, "p": path}});
        check(
            self.http
                .post(&gql)
                .bearer_auth(&self.token)
                .json(&q)
                .send()
                .await,
        )
        .await
        .map(|_| ())
    }
    async fn list_open(&self, project: &str) -> Result<Vec<(u64, String)>> {
        let v: Vec<Value> = check(
            self.req(
                reqwest::Method::GET,
                &format!("/repos/{project}/pulls?state=open"),
            )
            .send()
            .await,
        )
        .await?
        .json()
        .await
        .map_err(|e| Error::Offline(e.to_string()))?;
        Ok(v.iter()
            .map(|p| {
                (
                    p["number"].as_u64().unwrap_or(0),
                    p["title"].as_str().unwrap_or("").to_string(),
                )
            })
            .collect())
    }
    async fn post_comment(&self, r: &MrRef, head_sha: &str, c: &NewComment) -> Result<()> {
        let (path, body) = match c {
            NewComment::General(b) => (
                format!("/repos/{}/issues/{}/comments", r.project, r.number),
                json!({"body": b}),
            ),
            NewComment::Inline(c) if c.is_file() => (
                format!("/repos/{}/pulls/{}/comments", r.project, r.number),
                json!({"commit_id": head_sha, "path": c.path, "subject_type": "file", "body": c.body}),
            ),
            NewComment::Inline(c) => {
                let side = if c.old_side { "LEFT" } else { "RIGHT" };
                let mut v = json!({"commit_id": head_sha, "path": c.path, "line": c.end_line, "side": side, "body": c.body});
                if c.start_line != c.end_line {
                    v["start_line"] = json!(c.start_line);
                    v["start_side"] = json!(side);
                }
                (
                    format!("/repos/{}/pulls/{}/comments", r.project, r.number),
                    v,
                )
            }
        };
        check(
            self.req(reqwest::Method::POST, &path)
                .json(&body)
                .send()
                .await,
        )
        .await
        .map(|_| ())
    }
    async fn reply(&self, r: &MrRef, thread: &str, body: &str) -> Result<()> {
        // the conversation tab has no nesting: a reply to it is a new conversation comment
        if thread.starts_with('i') {
            return self
                .post_comment(r, "", &NewComment::General(body.into()))
                .await;
        }
        check(
            self.req(
                reqwest::Method::POST,
                &format!(
                    "/repos/{}/pulls/{}/comments/{thread}/replies",
                    r.project, r.number
                ),
            )
            .json(&json!({"body": body}))
            .send()
            .await,
        )
        .await
        .map(|_| ())
    }
    async fn resolve(&self, _r: &MrRef, thread: &str, resolved: bool) -> Result<()> {
        // `thread` is the GraphQL review-thread node id here.
        let gql = if self.api.ends_with("/api/v3") {
            self.api.replace("/api/v3", "/api/graphql")
        } else {
            format!("{}/graphql", self.api)
        };
        let m = if resolved {
            "resolveReviewThread"
        } else {
            "unresolveReviewThread"
        };
        let q = json!({"query": format!("mutation($t:ID!){{{m}(input:{{threadId:$t}}){{thread{{id}}}}}}"), "variables": {"t": thread}});
        let v: Value = check(
            self.http
                .post(&gql)
                .bearer_auth(&self.token)
                .json(&q)
                .send()
                .await,
        )
        .await?
        .json()
        .await
        .map_err(|e| Error::Offline(e.to_string()))?;
        // GraphQL reports failures inside a 200 answer
        match v.pointer("/errors/0/message").and_then(|x| x.as_str()) {
            Some(m) => Err(Error::Http(200, m.chars().take(300).collect())),
            None => Ok(()),
        }
    }
    async fn react(&self, r: &MrRef, _thread: &str, comment: &str, emoji: &str) -> Result<()> {
        check(
            self.req(
                reqwest::Method::POST,
                &format!("{}/reactions", Self::comment_path(r, comment)),
            )
            .json(&json!({"content": emoji}))
            .send()
            .await,
        )
        .await
        .map(|_| ())
    }
    async fn my_reactions(
        &self,
        r: &MrRef,
        comments: &[String],
        emoji: &str,
    ) -> Result<Vec<String>> {
        let me = self.current_user().await?;
        let mut set = tokio::task::JoinSet::new();
        for c in comments.iter().take(100) {
            let (g, url, c, emoji, me) = (
                GitHub {
                    http: self.http.clone(),
                    api: self.api.clone(),
                    token: self.token.clone(),
                },
                format!("{}/reactions?per_page=100", Self::comment_path(r, c)),
                c.clone(),
                emoji.to_string(),
                me.clone(),
            );
            set.spawn(async move {
                let list: Vec<Value> = check(g.req(reqwest::Method::GET, &url).send().await)
                    .await?
                    .json()
                    .await
                    .map_err(|e| Error::Offline(e.to_string()))?;
                Ok::<_, Error>(
                    list.iter()
                        .any(|x| {
                            x["content"].as_str() == Some(emoji.as_str())
                                && x.pointer("/user/login").and_then(|l| l.as_str())
                                    == Some(me.as_str())
                        })
                        .then_some(c),
                )
            });
        }
        let mut out = vec![];
        while let Some(res) = set.join_next().await {
            if let Ok(Ok(Some(c))) = res {
                out.push(c);
            }
        }
        Ok(out)
    }
    async fn unreact(&self, r: &MrRef, _thread: &str, comment: &str, emoji: &str) -> Result<()> {
        let me = self.current_user().await?;
        let list: Vec<Value> = check(
            self.req(
                reqwest::Method::GET,
                &format!("{}/reactions?per_page=100", Self::comment_path(r, comment)),
            )
            .send()
            .await,
        )
        .await?
        .json()
        .await
        .map_err(|e| Error::Offline(e.to_string()))?;
        let mine = list
            .iter()
            .find(|x| {
                x["content"].as_str() == Some(emoji)
                    && x.pointer("/user/login").and_then(|l| l.as_str()) == Some(me.as_str())
            })
            .and_then(|x| x["id"].as_u64());
        let Some(id) = mine else {
            return Err(Error::Http(404, "you have not reacted with that".into()));
        };
        check(
            self.req(
                reqwest::Method::DELETE,
                &format!("{}/reactions/{id}", Self::comment_path(r, comment)),
            )
            .send()
            .await,
        )
        .await
        .map(|_| ())
    }
    async fn edit_comment(
        &self,
        r: &MrRef,
        _thread: &str,
        comment: &str,
        body: &str,
    ) -> Result<()> {
        check(
            self.req(reqwest::Method::PATCH, &Self::comment_path(r, comment))
                .json(&json!({"body": body}))
                .send()
                .await,
        )
        .await
        .map(|_| ())
    }
    async fn delete_comment(&self, r: &MrRef, _thread: &str, comment: &str) -> Result<()> {
        check(
            self.req(reqwest::Method::DELETE, &Self::comment_path(r, comment))
                .send()
                .await,
        )
        .await
        .map(|_| ())
    }
    async fn find_for_branch(&self, project: &str, branch: &str) -> Result<Option<u64>> {
        let owner = project.split('/').next().unwrap_or("");
        let v: Vec<Value> = check(
            self.req(
                reqwest::Method::GET,
                &format!("/repos/{project}/pulls?state=open&head={owner}:{branch}"),
            )
            .send()
            .await,
        )
        .await?
        .json()
        .await
        .map_err(|e| Error::Offline(e.to_string()))?;
        Ok(v.first().and_then(|p| p["number"].as_u64()))
    }
    async fn current_user(&self) -> Result<String> {
        let v: Value = check(self.req(reqwest::Method::GET, "/user").send().await)
            .await?
            .json()
            .await
            .map_err(|e| Error::Offline(e.to_string()))?;
        Ok(v["login"].as_str().unwrap_or("").to_string())
    }
    async fn my_reviews(
        &self,
        host: &str,
        role: Role,
        state: StateFilter,
    ) -> Result<Vec<RemoteMr>> {
        if self.token.is_empty() {
            return Err(Error::Unauthorized);
        }
        if role == Role::Reviewable {
            return self.reviewable(host, state).await;
        }
        let r = match role {
            Role::ReviewRequested => "review-requested:@me",
            Role::Authored => "author:@me",
            Role::Assigned => "assignee:@me",
            Role::Reviewable => "",
        };
        let st = match state {
            StateFilter::Open => "+is:open",
            StateFilter::Merged => "+is:merged",
            StateFilter::Closed => "+is:closed+is:unmerged",
            StateFilter::All => "",
        };
        let v: Value = check(
            self.req(
                reqwest::Method::GET,
                &format!("/search/issues?q=is:pr+{r}{st}&sort=updated&order=desc&per_page=50"),
            )
            .send()
            .await,
        )
        .await?
        .json()
        .await
        .map_err(|e| Error::Offline(e.to_string()))?;
        Ok(v["items"]
            .as_array()
            .cloned()
            .unwrap_or_default()
            .iter()
            .map(|i| search_row(i, host))
            .collect())
    }
}

/// One result of `/search/issues` (a pull request) as a listed row.
fn search_row(i: &Value, host: &str) -> RemoteMr {
    let merged = i
        .pointer("/pull_request/merged_at")
        .map(|m| !m.is_null())
        .unwrap_or(false);
    let state = if merged {
        "merged"
    } else if i["state"] == "open" {
        "open"
    } else {
        "closed"
    };
    let project = i["repository_url"]
        .as_str()
        .and_then(|u| u.split("/repos/").nth(1))
        .unwrap_or("")
        .to_string();
    RemoteMr {
        url: i["html_url"].as_str().unwrap_or("").into(),
        title: i["title"].as_str().unwrap_or("").into(),
        project,
        number: i["number"].as_u64().unwrap_or(0),
        author: i
            .pointer("/user/login")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .into(),
        state: state.into(),
        updated: i["updated_at"].as_str().unwrap_or("").into(),
        host: host.into(),
        kind: Kind::GitHub,
        author_avatar: i
            .pointer("/user/avatar_url")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .into(),
        assignees: people(&i["assignees"], "login"),
        reviewers: vec![],
        labels: i["labels"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|l| l["name"].as_str().map(String::from))
            .collect(),
        description: i["body"].as_str().unwrap_or("").into(),
        draft: i["draft"].as_bool() == Some(true),
    }
}
