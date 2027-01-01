use perusal_providers::{github::GitHub, gitlab::GitLab, *};
use serde_json::json;
use wiremock::matchers::{body_partial_json, header, method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn gh(s: &MockServer) -> GitHub {
    GitHub {
        http: reqwest::Client::new(),
        api: s.uri(),
        token: "t".into(),
    }
}
fn gl(s: &MockServer) -> GitLab {
    GitLab {
        http: reqwest::Client::new(),
        api: s.uri(),
        token: "t".into(),
    }
}
fn ghref() -> MrRef {
    MrRef {
        kind: Kind::GitHub,
        host: "h".into(),
        project: "o/r".into(),
        number: 3,
    }
}
fn glref() -> MrRef {
    MrRef {
        kind: Kind::GitLab,
        host: "h".into(),
        project: "g/p".into(),
        number: 4,
    }
}
fn sub(v: Verdict) -> Submission {
    Submission {
        head_sha: "abc".into(),
        summary: "sum".into(),
        verdict: v,
        comments: vec![InlineComment {
            path: "a.rs".into(),
            start_line: 2,
            end_line: 4,
            body: "hm".into(),
            start_other: 2,
            end_other: 3,
            old_side: false,
            old_path: None,
            end_pair: None,
        }],
        general: vec![],
    }
}

#[tokio::test]
async fn github_info_and_ci() {
    let s = MockServer::start().await;
    Mock::given(method("GET")).and(path("/repos/o/r/pulls/3")).and(header("authorization", "Bearer t"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"title":"T","state":"closed","merged":true,"user":{"login":"u"},"head":{"sha":"abc"},"base":{"ref":"main"},"html_url":"https://x"}))).mount(&s).await;
    Mock::given(method("GET")).and(path("/repos/o/r/commits/abc/check-runs"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"check_runs":[{"status":"completed","conclusion":"success"},{"status":"in_progress","conclusion":null}]}))).mount(&s).await;
    let g = gh(&s);
    let i = g.mr_info(&ghref()).await.unwrap();
    assert_eq!((i.state.as_str(), i.head_sha.as_str()), ("merged", "abc"));
    assert_eq!(g.ci(&ghref(), "abc").await.unwrap(), Ci::Running);
}
#[tokio::test]
async fn github_submit_is_one_review_call() {
    let s = MockServer::start().await;
    Mock::given(method("POST")).and(path("/repos/o/r/pulls/3/reviews")).and(body_partial_json(json!({"event":"REQUEST_CHANGES","commit_id":"abc","comments":[{"path":"a.rs","start_line":2,"line":4}]})))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({}))).expect(1).mount(&s).await;
    gh(&s)
        .submit(&ghref(), &sub(Verdict::RequestChanges))
        .await
        .unwrap();
}
#[tokio::test]
async fn github_threads_group_replies() {
    let s = MockServer::start().await;
    Mock::given(method("GET")).and(path("/repos/o/r/pulls/3/comments")).respond_with(ResponseTemplate::new(200).set_body_json(json!([
        {"id":1,"user":{"login":"a"},"body":"q","path":"x.rs","line":5},{"id":2,"in_reply_to_id":1,"user":{"login":"b"},"body":"a","path":"x.rs","line":5}]))).mount(&s).await;
    let t = gh(&s).threads(&ghref()).await.unwrap();
    assert_eq!(t.len(), 1);
    assert_eq!(t[0].comments.len(), 2);
    // general conversation on the PR is added as path-less threads
    Mock::given(method("GET"))
        .and(path("/repos/o/r/issues/3/comments"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!([{"id":9,"user":{"login":"c"},"body":"overall"}])),
        )
        .mount(&s)
        .await;
    let t = gh(&s).threads(&ghref()).await.unwrap();
    assert_eq!(t.len(), 2);
    assert!(t[1].path.is_none() && t[1].comments[0] == ("c".to_string(), "overall".to_string()));
}
#[tokio::test]
async fn mr_description_is_read() {
    let s = MockServer::start().await;
    Mock::given(method("GET")).and(path("/repos/o/r/pulls/3")).respond_with(ResponseTemplate::new(200).set_body_json(json!({"title":"T","state":"open","user":{"login":"u"},"head":{"sha":"a","ref":"feat"},"base":{"ref":"main"},"html_url":"x","body":"Why this exists"}))).mount(&s).await;
    let i = gh(&s).mr_info(&ghref()).await.unwrap();
    assert_eq!(
        (i.description.as_str(), i.source_ref.as_str()),
        ("Why this exists", "feat")
    );
}
#[tokio::test]
async fn errors_map() {
    let s = MockServer::start().await;
    Mock::given(path("/repos/o/r/pulls/3"))
        .respond_with(ResponseTemplate::new(401))
        .mount(&s)
        .await;
    assert!(matches!(
        gh(&s).mr_info(&ghref()).await,
        Err(Error::Unauthorized)
    ));
    let s2 = MockServer::start().await;
    Mock::given(path("/repos/o/r/pulls/3"))
        .respond_with(ResponseTemplate::new(429).insert_header("retry-after", "30"))
        .mount(&s2)
        .await;
    assert!(matches!(
        gh(&s2).mr_info(&ghref()).await,
        Err(Error::RateLimited(Some(30)))
    ));
    let dead = GitHub {
        http: reqwest::Client::new(),
        api: "http://127.0.0.1:1".into(),
        token: "t".into(),
    };
    assert!(matches!(
        dead.mr_info(&ghref()).await,
        Err(Error::Offline(_))
    ));
}
#[tokio::test]
async fn gitlab_submit_publishes() {
    let s = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/projects/g%2Fp/merge_requests/4"))
        .respond_with(ResponseTemplate::new(200).set_body_json(
            json!({"diff_refs":{"base_sha":"BASE","start_sha":"START","head_sha":"HEAD"}}),
        ))
        .mount(&s)
        .await;
    Mock::given(method("POST"))
        .and(path("/projects/g%2Fp/merge_requests/4/draft_notes"))
        .respond_with(ResponseTemplate::new(201).set_body_json(json!({"id":11})))
        .expect(2)
        .mount(&s)
        .await;
    Mock::given(method("POST"))
        .and(path(
            "/projects/g%2Fp/merge_requests/4/draft_notes/bulk_publish",
        ))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&s)
        .await;
    Mock::given(method("GET"))
        .and(path("/projects/g%2Fp/merge_requests/4/draft_notes"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([])))
        .mount(&s)
        .await;
    Mock::given(method("POST"))
        .and(path("/projects/g%2Fp/merge_requests/4/approve"))
        .respond_with(ResponseTemplate::new(201))
        .expect(1)
        .mount(&s)
        .await;
    gl(&s)
        .submit(&glref(), &sub(Verdict::Approve))
        .await
        .unwrap();
    // inline positions carry the MR's real diff refs, otherwise GitLab posts a plain MR thread
    let posted: Vec<serde_json::Value> = s
        .received_requests()
        .await
        .unwrap()
        .iter()
        .filter(|r| r.method.as_str() == "POST" && r.url.path().ends_with("/draft_notes"))
        .map(|r| serde_json::from_slice(&r.body).unwrap())
        .collect();
    let pos = &posted[0]["position"];
    assert_eq!(
        (
            pos["base_sha"].as_str(),
            pos["start_sha"].as_str(),
            pos["head_sha"].as_str(),
            pos["position_type"].as_str()
        ),
        (Some("BASE"), Some("START"), Some("HEAD"), Some("text"))
    );
    assert!(pos["new_line"].as_u64().is_some() && pos["old_path"].as_str().is_some());
    // a multi-line selection (lines 2-4) is sent as a range, not just its last line
    assert_eq!(
        (
            pos["new_line"].as_u64(),
            pos["line_range"]["start"]["line_code"].as_str().map(|_| 2),
            pos["line_range"]["end"]["line_code"].as_str().map(|_| 4)
        ),
        (Some(4), Some(2), Some(4))
    );
    assert!(
        pos["line_range"]["start"]["line_code"]
            .as_str()
            .unwrap()
            .ends_with("_2_2")
            && pos["line_range"]["end"]["line_code"]
                .as_str()
                .unwrap()
                .ends_with("_3_4")
    );
}
#[tokio::test]
async fn gitlab_failed_submit_leaves_nothing_half_posted() {
    let s = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/projects/g%2Fp/merge_requests/4"))
        .respond_with(ResponseTemplate::new(200).set_body_json(
            json!({"diff_refs":{"base_sha":"BASE","start_sha":"START","head_sha":"HEAD"}}),
        ))
        .mount(&s)
        .await;
    Mock::given(method("POST"))
        .and(path("/projects/g%2Fp/merge_requests/4/draft_notes"))
        .respond_with(ResponseTemplate::new(201).set_body_json(json!({"id":11})))
        .mount(&s)
        .await;
    Mock::given(method("POST"))
        .and(path(
            "/projects/g%2Fp/merge_requests/4/draft_notes/bulk_publish",
        ))
        .respond_with(ResponseTemplate::new(500))
        .mount(&s)
        .await;
    Mock::given(method("DELETE"))
        .and(path("/projects/g%2Fp/merge_requests/4/draft_notes/11"))
        .respond_with(ResponseTemplate::new(204))
        .expect(2)
        .mount(&s)
        .await;
    assert!(gl(&s)
        .submit(&glref(), &sub(Verdict::Comment))
        .await
        .is_err());
}
#[tokio::test]
async fn gitlab_ci_threads_and_degradation() {
    let s = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/projects/g%2Fp/merge_requests/4"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({"head_pipeline":{"status":"success"}})),
        )
        .mount(&s)
        .await;
    Mock::given(method("GET")).and(path("/projects/g%2Fp/merge_requests/4/discussions")).respond_with(ResponseTemplate::new(200).set_body_json(json!([
        {"id":"d1","individual_note":false,"notes":[{"author":{"username":"a"},"body":"x","resolved":true,"position":{"new_path":"f.rs","new_line":7}}]},
        {"id":"d2","individual_note":true,"notes":[{"author":{"username":"a"},"body":"hi"}]},
        {"id":"d3","individual_note":true,"notes":[{"author":{"username":"gitlab"},"body":"added 1 commit","system":true}]}]))).mount(&s).await;
    let g = gl(&s);
    assert_eq!(g.ci(&glref(), "").await.unwrap(), Ci::Passed);
    let t = g.threads(&glref()).await.unwrap();
    assert_eq!(
        t.len(),
        2,
        "inline thread plus the general note; system notes are skipped"
    );
    assert!(t[0].resolved);
    assert_eq!(t[0].line, Some(7));
    assert!(t[1].path.is_none() && t[1].comments[0].1 == "hi");
    assert!(matches!(
        g.set_viewed(&glref(), "f", true).await,
        Err(Error::Unsupported(_))
    ));
    assert!(matches!(
        g.submit(&glref(), &sub(Verdict::RequestChanges)).await,
        Err(Error::Unsupported(_))
    ));
}
#[tokio::test]
async fn device_flow() {
    let s = MockServer::start().await;
    Mock::given(path("/login/device/code")).respond_with(ResponseTemplate::new(200).set_body_json(json!({"device_code":"dc","user_code":"UC","verification_uri":"https://v","interval":0}))).mount(&s).await;
    Mock::given(path("/login/oauth/access_token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"access_token":"tok"})))
        .mount(&s)
        .await;
    let c = reqwest::Client::new();
    let d = auth::device_start(&c, &s.uri(), "cid").await.unwrap();
    assert_eq!(d.user_code, "UC");
    assert_eq!(
        auth::device_poll(&c, &s.uri(), "cid", &d, 3).await.unwrap(),
        "tok"
    );
}

#[tokio::test]
async fn thread_parity_github() {
    let s = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/repos/o/r/pulls/3/comments/9/replies"))
        .respond_with(ResponseTemplate::new(201))
        .expect(1)
        .mount(&s)
        .await;
    Mock::given(method("POST"))
        .and(path("/repos/o/r/pulls/comments/9/reactions"))
        .respond_with(ResponseTemplate::new(201))
        .expect(1)
        .mount(&s)
        .await;
    Mock::given(method("PATCH"))
        .and(path("/repos/o/r/pulls/comments/9"))
        .and(body_partial_json(json!({"body":"new"})))
        .respond_with(ResponseTemplate::new(200))
        .expect(1)
        .mount(&s)
        .await;
    Mock::given(method("DELETE"))
        .and(path("/repos/o/r/pulls/comments/9"))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&s)
        .await;
    Mock::given(method("POST"))
        .and(path("/graphql"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"data":{}})))
        .expect(1)
        .mount(&s)
        .await;
    Mock::given(method("GET"))
        .and(path("/repos/o/r/pulls"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([{"number":3,"title":"t"}])))
        .mount(&s)
        .await;
    let g = gh(&s);
    g.reply(&ghref(), "9", "hi").await.unwrap();
    g.react(&ghref(), "9", "9", "+1").await.unwrap();
    g.edit_comment(&ghref(), "9", "9", "new").await.unwrap();
    g.delete_comment(&ghref(), "9", "9").await.unwrap();
    g.resolve(&ghref(), "PRRT_x", true).await.unwrap();
    assert_eq!(g.find_for_branch("o/r", "feat").await.unwrap(), Some(3));
}
#[tokio::test]
async fn thread_parity_gitlab() {
    let s = MockServer::start().await;
    let b = "/projects/g%2Fp/merge_requests/4";
    Mock::given(method("POST"))
        .and(path(format!("{b}/discussions/d1/notes")))
        .respond_with(ResponseTemplate::new(201))
        .expect(1)
        .mount(&s)
        .await;
    Mock::given(method("PUT"))
        .and(path(format!("{b}/discussions/d1")))
        .and(body_partial_json(json!({"resolved":false})))
        .respond_with(ResponseTemplate::new(200))
        .expect(1)
        .mount(&s)
        .await;
    Mock::given(method("POST"))
        .and(path(format!("{b}/notes/5/award_emoji")))
        .respond_with(ResponseTemplate::new(201))
        .expect(1)
        .mount(&s)
        .await;
    Mock::given(method("PUT"))
        .and(path(format!("{b}/notes/5")))
        .respond_with(ResponseTemplate::new(200))
        .expect(1)
        .mount(&s)
        .await;
    Mock::given(method("DELETE"))
        .and(path(format!("{b}/notes/5")))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&s)
        .await;
    Mock::given(method("GET"))
        .and(path("/projects/g%2Fp/merge_requests"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([])))
        .mount(&s)
        .await;
    let g = gl(&s);
    g.reply(&glref(), "d1", "x").await.unwrap();
    g.resolve(&glref(), "d1", false).await.unwrap();
    g.react(&glref(), "d1", "5", "thumbsup").await.unwrap();
    g.edit_comment(&glref(), "d1", "5", "y").await.unwrap();
    g.delete_comment(&glref(), "d1", "5").await.unwrap();
    assert_eq!(g.find_for_branch("g/p", "feat").await.unwrap(), None);
}

#[tokio::test]
async fn empty_token_sends_no_authorization_header() {
    use wiremock::matchers::any;
    for gitlab in [false, true] {
        let s = MockServer::start().await;
        Mock::given(any()).respond_with(ResponseTemplate::new(200).set_body_json(json!({"title":"T","state":"open","user":{"login":"u"},"author":{"username":"u"},"head":{"sha":"abc"},"sha":"abc","base":{"ref":"main"},"target_branch":"main","html_url":"x","web_url":"x"}))).mount(&s).await;
        if gitlab {
            let g = GitLab {
                http: reqwest::Client::new(),
                api: s.uri(),
                token: String::new(),
            };
            g.mr_info(&glref()).await.unwrap();
        } else {
            let g = GitHub {
                http: reqwest::Client::new(),
                api: s.uri(),
                token: String::new(),
            };
            g.mr_info(&ghref()).await.unwrap();
        }
        let reqs = s.received_requests().await.unwrap();
        assert!(
            reqs.iter().all(|r| !r.headers.contains_key("authorization")
                && !r.headers.contains_key("private-token")),
            "a public request must be anonymous"
        );
    }
}

#[tokio::test]
async fn my_reviews_github_and_gitlab() {
    let s = MockServer::start().await;
    Mock::given(method("GET")).and(path("/search/issues")).respond_with(ResponseTemplate::new(200).set_body_json(json!({"items":[
        {"html_url":"https://github.com/o/r/pull/7","title":"A","number":7,"user":{"login":"bob"},"state":"open","pull_request":{"merged_at":null},"repository_url":"https://api.github.com/repos/o/r","updated_at":"2026-01-01T00:00:00Z"},
        {"html_url":"https://github.com/o/r/pull/6","title":"B","number":6,"user":{"login":"al"},"state":"closed","pull_request":{"merged_at":"2026-01-02"},"repository_url":"https://api.github.com/repos/o/r","updated_at":"x"}]}))).mount(&s).await;
    let g = GitHub {
        http: reqwest::Client::new(),
        api: s.uri(),
        token: "t".into(),
    };
    let l = g
        .my_reviews("github.com", Role::ReviewRequested, StateFilter::All)
        .await
        .unwrap();
    assert_eq!(
        (l[0].project.as_str(), l[0].state.as_str(), l[0].number),
        ("o/r", "open", 7)
    );
    assert_eq!(l[1].state, "merged");
    assert!(matches!(
        GitHub {
            http: reqwest::Client::new(),
            api: s.uri(),
            token: String::new()
        }
        .my_reviews("h", Role::Authored, StateFilter::Open)
        .await,
        Err(Error::Unauthorized)
    ));
    let s2 = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/user"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({"username":"me","login":"me"})),
        )
        .mount(&s2)
        .await;
    Mock::given(method("GET")).and(path("/merge_requests")).respond_with(ResponseTemplate::new(200).set_body_json(json!([{"web_url":"http://gl.corp/grp/sub/proj/-/merge_requests/3","title":"C","iid":3,"author":{"username":"zed"},"state":"opened","updated_at":"u"}]))).mount(&s2).await;
    let l = GitLab {
        http: reqwest::Client::new(),
        api: s2.uri(),
        token: "t".into(),
    }
    .my_reviews("gl.corp", Role::ReviewRequested, StateFilter::Open)
    .await
    .unwrap();
    assert_eq!(
        (l[0].project.as_str(), l[0].state.as_str(), l[0].number),
        ("grp/sub/proj", "open", 3)
    );
    assert_eq!(
        l[0].url, "https://gl.corp/grp/sub/proj/-/merge_requests/3",
        "http web_url from the instance is rewritten to https"
    );
    assert_eq!(
        ci_page(&Kind::GitHub, "https://github.com/o/r/pull/7"),
        "https://github.com/o/r/pull/7/checks"
    );
}

#[tokio::test]
async fn github_threads_carry_ids_and_resolved_state() {
    let s = MockServer::start().await;
    Mock::given(method("GET")).and(path("/repos/o/r/pulls/3/comments")).respond_with(ResponseTemplate::new(200).set_body_json(json!([
        {"id":1,"user":{"login":"a"},"body":"q","path":"x.rs","line":5},{"id":2,"in_reply_to_id":1,"user":{"login":"b"},"body":"a","path":"x.rs","line":5}]))).mount(&s).await;
    Mock::given(method("POST"))
        .and(path("/graphql"))
        .respond_with(ResponseTemplate::new(200).set_body_json(
            json!({"data":{"repository":{"pullRequest":{"reviewThreads":{"nodes":[
        {"id":"PRRT_1","isResolved":true,"comments":{"nodes":[{"databaseId":1}]}}]}}}}}),
        ))
        .mount(&s)
        .await;
    let t = gh(&s).threads(&ghref()).await.unwrap();
    assert_eq!(t[0].comment_ids, vec!["1", "2"]);
    assert!(t[0].resolved);
    assert_eq!(t[0].resolve_id(Kind::GitHub), Some("PRRT_1"));
}
#[tokio::test]
async fn github_threads_survive_graphql_failure() {
    let s = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/repos/o/r/pulls/3/comments"))
        .respond_with(ResponseTemplate::new(200).set_body_json(
            json!([{"id":1,"user":{"login":"a"},"body":"q","path":"x.rs","line":5}]),
        ))
        .mount(&s)
        .await;
    Mock::given(method("POST"))
        .and(path("/graphql"))
        .respond_with(ResponseTemplate::new(500))
        .mount(&s)
        .await;
    let t = gh(&s).threads(&ghref()).await.unwrap();
    assert_eq!(t.len(), 1);
    assert!(!t[0].resolved);
    assert_eq!(t[0].resolve_id(Kind::GitHub), None);
}

#[tokio::test]
async fn gitlab_device_flow() {
    let s = MockServer::start().await;
    Mock::given(method("POST")).and(path("/oauth/authorize_device")).respond_with(ResponseTemplate::new(200).set_body_json(json!({"device_code":"DC","user_code":"UC","verification_uri":"https://gl/oauth/device","verification_uri_complete":"https://gl/oauth/device?user_code=UC","interval":1}))).mount(&s).await;
    Mock::given(method("POST"))
        .and(path("/oauth/token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"access_token":"gltok"})))
        .mount(&s)
        .await;
    let c = reqwest::Client::new();
    let d = auth::device_start_for(&c, &s.uri(), "cid", true)
        .await
        .unwrap();
    assert_eq!(d.user_code, "UC");
    assert!(d.verification_uri.contains("user_code=UC"));
    assert_eq!(
        auth::device_poll_for(&c, &s.uri(), "cid", &d, 3, true)
            .await
            .unwrap(),
        "gltok"
    );
    let bad = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(
            ResponseTemplate::new(400).set_body_json(
                json!({"error":"invalid_client","error_description":"unknown client"}),
            ),
        )
        .mount(&bad)
        .await;
    assert!(auth::device_start_for(&c, &bad.uri(), "x", true)
        .await
        .unwrap_err()
        .contains("invalid_client"));
}

#[tokio::test]
async fn removed_line_comments_use_the_old_side() {
    let s = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/repos/o/r/pulls/3/reviews"))
        .and(body_partial_json(
            json!({"comments":[{"path":"a.rs","line":7,"side":"LEFT"}]}),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({})))
        .expect(1)
        .mount(&s)
        .await;
    let c = InlineComment {
        path: "a.rs".into(),
        start_line: 7,
        end_line: 7,
        body: "why removed?".into(),
        start_other: 7,
        end_other: 7,
        old_side: true,
        old_path: None,
        end_pair: None,
    };
    gh(&s)
        .submit(
            &ghref(),
            &Submission {
                head_sha: "abc".into(),
                summary: String::new(),
                verdict: Verdict::Comment,
                comments: vec![c],
                general: vec![],
            },
        )
        .await
        .unwrap();
    let g = MockServer::start().await;
    let b = "/projects/g%2Fp/merge_requests/4";
    Mock::given(method("GET"))
        .and(path(b))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(
                json!({"diff_refs":{"base_sha":"b","start_sha":"s","head_sha":"h"}}),
            ),
        )
        .mount(&g)
        .await;
    Mock::given(method("POST"))
        .and(path(format!("{b}/draft_notes")))
        .and(body_partial_json(json!({"position":{"old_line":7}})))
        .respond_with(ResponseTemplate::new(201).set_body_json(json!({"id":1})))
        .expect(1)
        .mount(&g)
        .await;
    Mock::given(method("POST"))
        .and(path(format!("{b}/draft_notes/bulk_publish")))
        .respond_with(ResponseTemplate::new(204))
        .mount(&g)
        .await;
    Mock::given(method("GET"))
        .and(path("/projects/g%2Fp/merge_requests/4/draft_notes"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([])))
        .mount(&g)
        .await;
    let c = InlineComment {
        path: "a.rs".into(),
        start_line: 7,
        end_line: 7,
        body: "why removed?".into(),
        start_other: 7,
        end_other: 7,
        old_side: true,
        old_path: None,
        end_pair: None,
    };
    gl(&g)
        .submit(
            &glref(),
            &Submission {
                head_sha: "h".into(),
                summary: String::new(),
                verdict: Verdict::Comment,
                comments: vec![c],
                general: vec![],
            },
        )
        .await
        .unwrap();
}
#[tokio::test]
async fn github_resolved_threads_paged_and_failure_tolerant() {
    let s = MockServer::start().await;
    Mock::given(method("GET")).and(path("/repos/o/r/pulls/3/comments")).respond_with(ResponseTemplate::new(200).set_body_json(json!([
        {"id":1,"user":{"login":"a"},"body":"q","path":"x.rs","line":5},{"id":2,"user":{"login":"a"},"body":"r","path":"x.rs","line":6},{"id":3,"user":{"login":"a"},"body":"s","path":"x.rs","line":7}]))).mount(&s).await;
    // page 2 is only served when the cursor from page 1 is sent back
    Mock::given(method("POST")).and(path("/graphql")).and(wiremock::matchers::body_string_contains("\"c\":\"cur1\"")).respond_with(ResponseTemplate::new(200).set_body_json(json!({"data":{"repository":{"pullRequest":{"reviewThreads":{
        "pageInfo":{"hasNextPage":false,"endCursor":null},"nodes":[{"isResolved":true,"comments":{"nodes":[{"databaseId":3}]}}]}}}}}))).mount(&s).await;
    Mock::given(method("POST")).and(path("/graphql")).respond_with(ResponseTemplate::new(200).set_body_json(json!({"data":{"repository":{"pullRequest":{"reviewThreads":{
        "pageInfo":{"hasNextPage":true,"endCursor":"cur1"},"nodes":[{"isResolved":true,"comments":{"nodes":[{"databaseId":1}]}},{"isResolved":false,"comments":{"nodes":[{"databaseId":2}]}}]}}}}}))).mount(&s).await;
    let t = gh(&s).threads(&ghref()).await.unwrap();
    assert_eq!(
        t.iter().map(|x| x.resolved).collect::<Vec<_>>(),
        vec![true, false, true]
    );
    // a failing GraphQL endpoint keeps the threads, just unresolved
    let s2 = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/repos/o/r/pulls/3/comments"))
        .respond_with(ResponseTemplate::new(200).set_body_json(
            json!([{"id":1,"user":{"login":"a"},"body":"q","path":"x.rs","line":5}]),
        ))
        .mount(&s2)
        .await;
    Mock::given(method("POST"))
        .and(path("/graphql"))
        .respond_with(ResponseTemplate::new(500))
        .mount(&s2)
        .await;
    let t = gh(&s2).threads(&ghref()).await.unwrap();
    assert_eq!(t.len(), 1);
    assert!(!t[0].resolved);
}
#[tokio::test]
async fn gitlab_thread_resolution_rules() {
    let s = MockServer::start().await;
    Mock::given(method("GET")).and(path("/projects/g%2Fp/merge_requests/4/discussions")).respond_with(ResponseTemplate::new(200).set_body_json(json!([
        {"id":"all","notes":[{"author":{"username":"a"},"body":"x","resolvable":true,"resolved":true},{"author":{"username":"b"},"body":"y","resolvable":true,"resolved":true}]},
        {"id":"mixed","notes":[{"author":{"username":"a"},"body":"x","resolvable":true,"resolved":true},{"author":{"username":"b"},"body":"y","resolvable":true,"resolved":false}]},
        {"id":"plain","notes":[{"author":{"username":"a"},"body":"x","resolvable":false,"resolved":false}]},
        {"id":"sys","notes":[{"author":{"username":"gitlab"},"body":"merged","system":true,"resolvable":true,"resolved":true}]}]))).mount(&s).await;
    let t = gl(&s).threads(&glref()).await.unwrap();
    assert_eq!(t.len(), 3, "the system-note-only discussion is dropped");
    assert_eq!(
        t.iter()
            .map(|x| (x.id.as_str(), x.resolved))
            .collect::<Vec<_>>(),
        vec![("all", true), ("mixed", false), ("plain", false)]
    );
}
#[tokio::test]
async fn github_general_comments_are_threads() {
    let s = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/repos/o/r/issues/3/comments"))
        .and(body_partial_json(json!({"body":"overall"})))
        .respond_with(ResponseTemplate::new(201).set_body_json(json!({})))
        .expect(1)
        .mount(&s)
        .await;
    // only general comments: no empty review is created
    let only = Submission {
        head_sha: "abc".into(),
        summary: String::new(),
        verdict: Verdict::Comment,
        comments: vec![],
        general: vec!["overall".into()],
    };
    gh(&s).submit(&ghref(), &only).await.unwrap();
}
#[tokio::test]
async fn gitlab_general_comments_are_unpositioned_draft_notes() {
    let s = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/projects/g%2Fp/merge_requests/4"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({})))
        .mount(&s)
        .await;
    Mock::given(method("POST"))
        .and(path("/projects/g%2Fp/merge_requests/4/draft_notes"))
        .and(body_partial_json(json!({"note":"overall"})))
        .respond_with(ResponseTemplate::new(201).set_body_json(json!({"id":5})))
        .expect(1)
        .mount(&s)
        .await;
    Mock::given(method("POST"))
        .and(path(
            "/projects/g%2Fp/merge_requests/4/draft_notes/bulk_publish",
        ))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&s)
        .await;
    Mock::given(method("GET"))
        .and(path("/projects/g%2Fp/merge_requests/4/draft_notes"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([])))
        .mount(&s)
        .await;
    let only = Submission {
        head_sha: "abc".into(),
        summary: String::new(),
        verdict: Verdict::Comment,
        comments: vec![],
        general: vec!["overall".into()],
    };
    gl(&s).submit(&glref(), &only).await.unwrap();
}
#[tokio::test]
async fn github_my_reviews_carries_people_labels_and_text() {
    let s = MockServer::start().await;
    Mock::given(method("GET")).and(path("/search/issues")).respond_with(ResponseTemplate::new(200).set_body_json(json!({"items":[{"html_url":"https://x/o/r/pull/1","title":"T","number":1,"state":"open","repository_url":"https://api/repos/o/r","updated_at":"2024","user":{"login":"al","avatar_url":"https://a/al.png"},
        "assignees":[{"login":"bo","avatar_url":"https://a/bo.png"}],"labels":[{"name":"bug"}],"body":"overview text","draft":true}]}))).mount(&s).await;
    let l = gh(&s)
        .my_reviews("github.com", Role::Authored, StateFilter::Open)
        .await
        .unwrap();
    assert_eq!(
        (
            l[0].author_avatar.as_str(),
            l[0].assignees[0].login.as_str(),
            l[0].labels[0].as_str(),
            l[0].description.as_str(),
            l[0].draft
        ),
        ("https://a/al.png", "bo", "bug", "overview text", true)
    );
}
#[tokio::test]
async fn gitlab_threads_carry_avatars() {
    let s = MockServer::start().await;
    Mock::given(method("GET")).and(path("/projects/g%2Fp/merge_requests/4/discussions")).respond_with(ResponseTemplate::new(200).set_body_json(json!([{"id":"d","notes":[{"system":false,"body":"hi","author":{"username":"u","avatar_url":"https://a/u.png"}}]}]))).mount(&s).await;
    let t = gl(&s).threads(&glref()).await.unwrap();
    assert_eq!(t[0].avatars, vec!["https://a/u.png".to_string()]);
}
#[tokio::test]
async fn github_reviewable_lists_pulls_of_repos_you_can_push_to() {
    let s = MockServer::start().await;
    Mock::given(method("GET")).and(path("/user/repos")).respond_with(ResponseTemplate::new(200).set_body_json(json!([
        {"full_name":"o/rw","permissions":{"push":true}}, {"full_name":"o/ro","permissions":{"push":false}}, {"full_name":"o/old","archived":true,"permissions":{"push":true}}]))).mount(&s).await;
    Mock::given(method("GET")).and(path("/repos/o/rw/pulls")).and(query_param("per_page", "100")).respond_with(ResponseTemplate::new(200).set_body_json(json!([
        {"html_url":"https://x/o/rw/pull/1","title":"A","number":1,"state":"open","merged_at":null,"updated_at":"2026","user":{"login":"al"},"assignees":[],"labels":[{"name":"bug"}],"body":"b","draft":false,"requested_reviewers":[{"login":"me"}]}]))).expect(1).mount(&s).await;
    let l = gh(&s)
        .my_reviews("github.com", Role::Reviewable, StateFilter::Open)
        .await
        .unwrap();
    assert_eq!(l.len(), 1);
    assert_eq!(
        (
            l[0].project.as_str(),
            l[0].reviewers[0].login.as_str(),
            l[0].labels[0].as_str()
        ),
        ("o/rw", "me", "bug")
    );
}
#[tokio::test]
async fn gitlab_reviewable_lists_mrs_of_projects_with_developer_access() {
    let s = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/projects"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([{"id":7},{"id":8}])))
        .mount(&s)
        .await;
    for id in [7, 8] {
        Mock::given(method("GET")).and(path(format!("/projects/{id}/merge_requests"))).and(query_param("per_page", "100")).respond_with(ResponseTemplate::new(if id == 8 { 403 } else { 200 }).set_body_json(json!([
            {"web_url":"https://h/g/p/-/merge_requests/3","iid":3,"title":"T","state":"opened","updated_at":"2026","author":{"username":"u"},"assignees":[],"reviewers":[],"labels":["x"],"description":"","draft":false}]))).mount(&s).await;
    }
    let l = gl(&s)
        .my_reviews("h", Role::Reviewable, StateFilter::Open)
        .await
        .unwrap();
    assert_eq!(l.len(), 1);
    assert_eq!((l[0].project.as_str(), l[0].number), ("g/p", 3));
}
#[tokio::test]
async fn github_reviewable_errors_when_every_repo_fails() {
    let s = MockServer::start().await;
    Mock::given(method("GET")).and(path("/user/repos")).respond_with(ResponseTemplate::new(200).set_body_json(json!([{"full_name":"o/a","permissions":{"push":true}},{"full_name":"o/b","permissions":{"push":true}}]))).mount(&s).await;
    Mock::given(method("GET"))
        .and(path("/repos/o/a/pulls"))
        .respond_with(ResponseTemplate::new(429).insert_header("retry-after", "30"))
        .mount(&s)
        .await;
    Mock::given(method("GET"))
        .and(path("/repos/o/b/pulls"))
        .respond_with(ResponseTemplate::new(429).insert_header("retry-after", "30"))
        .mount(&s)
        .await;
    assert!(matches!(
        gh(&s)
            .my_reviews("github.com", Role::Reviewable, StateFilter::Open)
            .await,
        Err(Error::RateLimited(Some(30)))
    ));
}
#[tokio::test]
async fn github_reviewable_keeps_results_when_only_some_repos_fail() {
    let s = MockServer::start().await;
    Mock::given(method("GET")).and(path("/user/repos")).respond_with(ResponseTemplate::new(200).set_body_json(json!([{"full_name":"o/a","permissions":{"push":true}},{"full_name":"o/b","permissions":{"push":true}}]))).mount(&s).await;
    Mock::given(method("GET")).and(path("/repos/o/a/pulls")).respond_with(ResponseTemplate::new(200).set_body_json(json!([{"html_url":"https://x/o/a/pull/1","title":"A","number":1,"state":"open","merged_at":null,"updated_at":"2026","user":{"login":"u"},"assignees":[],"labels":[],"body":"","draft":false}]))).mount(&s).await;
    Mock::given(method("GET"))
        .and(path("/repos/o/b/pulls"))
        .respond_with(ResponseTemplate::new(500))
        .mount(&s)
        .await;
    assert_eq!(
        gh(&s)
            .my_reviews("github.com", Role::Reviewable, StateFilter::Open)
            .await
            .unwrap()
            .len(),
        1
    );
}
#[tokio::test]
async fn github_reviewable_adds_review_requests_from_outside_the_repo_list() {
    let s = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/user/repos"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!([{"full_name":"o/a","permissions":{"push":true}}])),
        )
        .mount(&s)
        .await;
    let pr = |n: u64, repo: &str| json!({"html_url":format!("https://x/{repo}/pull/{n}"),"title":"T","number":n,"state":"open","merged_at":null,"updated_at":"2026","user":{"login":"u"},"assignees":[],"labels":[],"body":"","draft":false});
    Mock::given(method("GET"))
        .and(path("/repos/o/a/pulls"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([pr(1, "o/a")])))
        .mount(&s)
        .await;
    // the search finds the same pull request again plus one in a repository that is not in the list
    let mut dup = pr(1, "o/a");
    dup["repository_url"] = json!("https://api/repos/o/a");
    let mut extra = pr(9, "z/other");
    extra["repository_url"] = json!("https://api/repos/z/other");
    Mock::given(method("GET"))
        .and(path("/search/issues"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"items":[dup, extra]})))
        .mount(&s)
        .await;
    let l = gh(&s)
        .my_reviews("github.com", Role::Reviewable, StateFilter::Open)
        .await
        .unwrap();
    assert_eq!(
        l.iter()
            .map(|m| (m.project.as_str(), m.number))
            .collect::<Vec<_>>(),
        vec![("o/a", 1), ("z/other", 9)]
    );
}
#[tokio::test]
async fn github_review_request_search_covers_merged_and_reports_failure() {
    let s = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/user/repos"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([])))
        .mount(&s)
        .await;
    let item = json!({"html_url":"https://x/z/o/pull/4","title":"M","number":4,"state":"closed","pull_request":{"merged_at":"2026"},"updated_at":"2026","user":{"login":"u"},"assignees":[],"labels":[],"repository_url":"https://api/repos/z/o"});
    Mock::given(method("GET"))
        .and(path("/search/issues"))
        .and(wiremock::matchers::query_param(
            "q",
            "is:pr review-requested:@me is:merged",
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"items":[item]})))
        .expect(1)
        .mount(&s)
        .await;
    let l = gh(&s)
        .my_reviews("github.com", Role::Reviewable, StateFilter::Merged)
        .await
        .unwrap();
    assert_eq!((l[0].number, l[0].state.as_str()), (4, "merged"));
    // with nothing else to show, a failed search is an error and not an empty list
    let f = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/user/repos"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([])))
        .mount(&f)
        .await;
    Mock::given(method("GET"))
        .and(path("/search/issues"))
        .respond_with(ResponseTemplate::new(429).insert_header("retry-after", "9"))
        .mount(&f)
        .await;
    assert!(matches!(
        gh(&f)
            .my_reviews("github.com", Role::Reviewable, StateFilter::Open)
            .await,
        Err(Error::RateLimited(Some(9)))
    ));
}
#[tokio::test]
async fn gitlab_reviewable_errors_when_every_project_fails() {
    let s = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/projects"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([{"id":7},{"id":8}])))
        .mount(&s)
        .await;
    for id in [7, 8] {
        Mock::given(method("GET"))
            .and(path(format!("/projects/{id}/merge_requests")))
            .respond_with(ResponseTemplate::new(401))
            .mount(&s)
            .await;
    }
    assert!(matches!(
        gl(&s)
            .my_reviews("h", Role::Reviewable, StateFilter::Open)
            .await,
        Err(Error::Unauthorized)
    ));
}

#[tokio::test]
async fn remove_own_reaction() {
    let s = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/user"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({"login":"me","username":"me"})),
        )
        .mount(&s)
        .await;
    Mock::given(method("GET")).and(path("/repos/o/r/pulls/comments/9/reactions")).respond_with(ResponseTemplate::new(200).set_body_json(json!([
        {"id":1,"content":"+1","user":{"login":"other"}},{"id":2,"content":"+1","user":{"login":"me"}}]))).mount(&s).await;
    Mock::given(method("DELETE"))
        .and(path("/repos/o/r/pulls/comments/9/reactions/2"))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&s)
        .await;
    gh(&s).unreact(&ghref(), "9", "9", "+1").await.unwrap();
    assert!(matches!(
        gh(&s).unreact(&ghref(), "9", "9", "heart").await,
        Err(Error::Http(404, _))
    ));
    let g = MockServer::start().await;
    let b = "/projects/g%2Fp/merge_requests/4";
    Mock::given(method("GET"))
        .and(path("/user"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"username":"me"})))
        .mount(&g)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("{b}/notes/5/award_emoji")))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!([{"id":7,"name":"thumbsup","user":{"username":"me"}}])),
        )
        .mount(&g)
        .await;
    Mock::given(method("DELETE"))
        .and(path(format!("{b}/notes/5/award_emoji/7")))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&g)
        .await;
    gl(&g)
        .unreact(&glref(), "d", "5", "thumbsup")
        .await
        .unwrap();
}

#[tokio::test]
async fn which_comments_i_reacted_to() {
    let s = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/user"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({"login":"me","username":"me"})),
        )
        .mount(&s)
        .await;
    Mock::given(method("GET"))
        .and(path("/repos/o/r/pulls/comments/1/reactions"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!([{"id":1,"content":"+1","user":{"login":"me"}}])),
        )
        .mount(&s)
        .await;
    Mock::given(method("GET")).and(path("/repos/o/r/pulls/comments/2/reactions")).respond_with(ResponseTemplate::new(200).set_body_json(json!([{"id":2,"content":"+1","user":{"login":"other"}},{"id":3,"content":"heart","user":{"login":"me"}}]))).mount(&s).await;
    let got = gh(&s)
        .my_reactions(&ghref(), &["1".into(), "2".into()], "+1")
        .await
        .unwrap();
    assert_eq!(got, vec!["1".to_string()]);
    let g = MockServer::start().await;
    let b = "/projects/g%2Fp/merge_requests/4";
    Mock::given(method("GET"))
        .and(path("/user"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"username":"me"})))
        .mount(&g)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("{b}/notes/5/award_emoji")))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!([{"id":7,"name":"thumbsup","user":{"username":"me"}}])),
        )
        .mount(&g)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("{b}/notes/6/award_emoji")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!([])))
        .mount(&g)
        .await;
    let got = gl(&g)
        .my_reactions(&glref(), &["5".into(), "6".into()], "thumbsup")
        .await
        .unwrap();
    assert_eq!(got, vec!["5".to_string()]);
}
#[test]
fn gitlab_multiline_range_ends_carry_only_line_code_and_type() {
    use perusal_providers::gitlab::gitlab_position;
    let some = |s: &str| Some(s.to_string());
    for old_side in [false, true] {
        let c = InlineComment {
            path: "a.rs".into(),
            start_line: 2,
            end_line: 4,
            body: "x".into(),
            start_other: 2,
            end_other: 3,
            old_side,
            old_path: None,
            end_pair: None,
        };
        let p = gitlab_position(&c, &some("B"), "H", &some("S"));
        for end in ["start", "end"] {
            let e = p["position"]["line_range"][end].as_object().unwrap();
            // extra keys make GitLab 16.x answer "position: must be a valid json schema"
            assert_eq!(
                e.keys()
                    .map(|k| k.as_str())
                    .collect::<std::collections::BTreeSet<_>>(),
                ["line_code", "type"].into_iter().collect()
            );
        }
    }
}
#[test]
fn gitlab_position_names_the_old_path_and_both_lines_of_an_unchanged_line() {
    use perusal_providers::gitlab::gitlab_position;
    let some = |s: &str| Some(s.to_string());
    let mut c = InlineComment {
        path: "b.rs".into(),
        start_line: 7,
        end_line: 7,
        body: "x".into(),
        start_other: 6,
        end_other: 6,
        old_side: false,
        old_path: some("a.rs"),
        end_pair: Some((6, 7)),
    };
    for old_side in [false, true] {
        c.old_side = old_side;
        let p = gitlab_position(&c, &some("B"), "H", &some("S"))["position"].clone();
        assert_eq!(
            (p["old_path"].as_str(), p["new_path"].as_str()),
            (Some("a.rs"), Some("b.rs"))
        );
        assert_eq!(
            (p["old_line"].as_u64(), p["new_line"].as_u64()),
            (Some(6), Some(7)),
            "old_side {old_side}"
        );
    }
    // added and removed lines carry their own side only
    c.end_pair = None;
    c.old_side = false;
    let p = gitlab_position(&c, &some("B"), "H", &some("S"))["position"].clone();
    assert!(p["old_line"].is_null() && p["new_line"] == 7);
}
#[tokio::test]
async fn github_multiline_comment_sends_start_and_end() {
    let s = MockServer::start().await;
    Mock::given(method("POST")).and(path("/repos/o/r/pulls/3/reviews")).and(body_partial_json(json!({"comments":[{"path":"a.rs","start_line":2,"line":4,"start_side":"RIGHT","side":"RIGHT"}]})))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({}))).expect(1).mount(&s).await;
    let c = InlineComment {
        path: "a.rs".into(),
        start_line: 2,
        end_line: 4,
        body: "x".into(),
        start_other: 2,
        end_other: 3,
        old_side: false,
        old_path: None,
        end_pair: None,
    };
    gh(&s)
        .submit(
            &ghref(),
            &Submission {
                head_sha: "abc".into(),
                summary: String::new(),
                verdict: Verdict::Comment,
                comments: vec![c],
                general: vec![],
            },
        )
        .await
        .unwrap();
}

#[tokio::test]
async fn github_single_comments_and_conversation_ids() {
    let s = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/repos/o/r/pulls/3/comments"))
        .and(body_partial_json(
            json!({"commit_id":"abc","path":"a.rs","start_line":2,"line":4,"side":"RIGHT"}),
        ))
        .respond_with(ResponseTemplate::new(201).set_body_json(json!({"id":1})))
        .expect(1)
        .mount(&s)
        .await;
    Mock::given(method("POST"))
        .and(path("/repos/o/r/issues/3/comments"))
        .and(body_partial_json(json!({"body":"overall"})))
        .respond_with(ResponseTemplate::new(201).set_body_json(json!({"id":2})))
        .expect(2)
        .mount(&s)
        .await;
    Mock::given(method("PATCH"))
        .and(path("/repos/o/r/issues/comments/9"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({})))
        .expect(1)
        .mount(&s)
        .await;
    let g = gh(&s);
    g.post_comment(
        &ghref(),
        "abc",
        &NewComment::Inline(sub(Verdict::Comment).comments[0].clone()),
    )
    .await
    .unwrap();
    g.post_comment(&ghref(), "abc", &NewComment::General("overall".into()))
        .await
        .unwrap();
    g.reply(&ghref(), "i9", "overall").await.unwrap();
    g.edit_comment(&ghref(), "i9", "i9", "new").await.unwrap();
}
#[tokio::test]
async fn gitlab_single_comment_is_a_discussion_not_a_draft_note() {
    let s = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/projects/g%2Fp/merge_requests/4"))
        .respond_with(ResponseTemplate::new(200).set_body_json(
            json!({"diff_refs":{"base_sha":"BASE","start_sha":"START","head_sha":"HEAD"}}),
        ))
        .mount(&s)
        .await;
    Mock::given(method("POST"))
        .and(path("/projects/g%2Fp/merge_requests/4/discussions"))
        .and(body_partial_json(
            json!({"body":"hm","position":{"base_sha":"BASE","head_sha":"abc","new_path":"a.rs"}}),
        ))
        .respond_with(ResponseTemplate::new(201).set_body_json(json!({"id":"d"})))
        .expect(1)
        .mount(&s)
        .await;
    gl(&s)
        .post_comment(
            &glref(),
            "abc",
            &NewComment::Inline(sub(Verdict::Comment).comments[0].clone()),
        )
        .await
        .unwrap();
}

// ---- comments on a whole file

fn with_file_comment(v: Verdict) -> Submission {
    let mut s = sub(v);
    s.comments
        .push(InlineComment::on_file("b.rs", None, "whole".into()));
    s
}

/// GitHub's one review call takes no file comment: a pending review gets it over GraphQL, then is submitted.
#[tokio::test]
async fn github_file_comments_go_through_a_pending_review() {
    let s = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/repos/o/r/pulls/3/reviews"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({"id": 7, "node_id": "PRR_7"})),
        )
        .expect(1)
        .mount(&s)
        .await;
    Mock::given(method("POST"))
        .and(path("/graphql"))
        .and(body_partial_json(
            json!({"variables": {"r": "PRR_7", "p": "b.rs", "b": "whole"}}),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(
            json!({"data": {"addPullRequestReviewThread": {"thread": {"id": "T"}}}}),
        ))
        .expect(1)
        .mount(&s)
        .await;
    Mock::given(method("POST"))
        .and(path("/repos/o/r/pulls/3/reviews/7/events"))
        .and(body_partial_json(
            json!({"event": "APPROVE", "body": "sum"}),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({})))
        .expect(1)
        .mount(&s)
        .await;
    gh(&s)
        .submit(&ghref(), &with_file_comment(Verdict::Approve))
        .await
        .unwrap();
    // the pending review was created without an event, and with the line comment only
    let first = &s.received_requests().await.unwrap()[0];
    let body: serde_json::Value = serde_json::from_slice(&first.body).unwrap();
    assert!(body.get("event").is_none(), "{body}");
    assert_eq!(body["comments"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn github_refused_file_comment_deletes_the_pending_review() {
    let s = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/repos/o/r/pulls/3/reviews"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({"id": 7, "node_id": "PRR_7"})),
        )
        .mount(&s)
        .await;
    Mock::given(method("POST"))
        .and(path("/graphql"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({"errors": [{"message": "nope"}]})),
        )
        .mount(&s)
        .await;
    Mock::given(method("DELETE"))
        .and(path("/repos/o/r/pulls/3/reviews/7"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({})))
        .expect(1)
        .mount(&s)
        .await;
    let e = gh(&s)
        .submit(&ghref(), &with_file_comment(Verdict::Comment))
        .await
        .unwrap_err();
    assert!(e.to_string().contains("nope"), "{e}");
}

#[tokio::test]
async fn single_file_comments_name_no_line() {
    let s = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/repos/o/r/pulls/3/comments"))
        .and(body_partial_json(
            json!({"path": "b.rs", "subject_type": "file", "body": "whole", "commit_id": "abc"}),
        ))
        .respond_with(ResponseTemplate::new(201).set_body_json(json!({"id": 1})))
        .expect(1)
        .mount(&s)
        .await;
    let c = NewComment::Inline(InlineComment::on_file("b.rs", None, "whole".into()));
    gh(&s).post_comment(&ghref(), "abc", &c).await.unwrap();

    let pos = perusal_providers::gitlab::gitlab_position(
        &InlineComment::on_file("b.rs", Some("a.rs".into()), "whole".into()),
        &Some("B".into()),
        "H",
        &Some("S".into()),
    );
    assert_eq!(pos["position"]["position_type"], "file");
    assert_eq!(pos["position"]["old_path"], "a.rs");
    assert_eq!(pos["position"]["new_path"], "b.rs");
    assert!(pos["position"].get("new_line").is_none());
}

/// A GitLab older than file comments refuses the position: the comment goes as a thread that names the file.
#[tokio::test]
async fn gitlab_without_file_positions_names_the_file_instead() {
    let s = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(MRP))
        .respond_with(ResponseTemplate::new(200).set_body_json(
            json!({"diff_refs":{"base_sha":"BASE","start_sha":"START","head_sha":"HEAD"}}),
        ))
        .mount(&s)
        .await;
    Mock::given(method("POST"))
        .and(path(format!("{MRP}/discussions")))
        .and(body_partial_json(
            json!({"position":{"position_type":"file"}}),
        ))
        .respond_with(ResponseTemplate::new(400).set_body_json(json!({"error":"position_type"})))
        .expect(1)
        .mount(&s)
        .await;
    Mock::given(method("POST"))
        .and(path(format!("{MRP}/discussions")))
        .and(body_partial_json(json!({"body":"**b.rs**: whole"})))
        .respond_with(ResponseTemplate::new(201).set_body_json(json!({"id":"d"})))
        .expect(1)
        .mount(&s)
        .await;
    let c = NewComment::Inline(InlineComment::on_file("b.rs", None, "whole".into()));
    gl(&s).post_comment(&glref(), "abc", &c).await.unwrap();
}

// ---- publishing only part of a review, file-level threads, old-side ranges

const MRP: &str = "/projects/g%2Fp/merge_requests/4";

/// Draft notes get ids 1, 2, 3, ... in the order they are posted.
async fn numbered_drafts(s: &MockServer) {
    let next = std::sync::atomic::AtomicU64::new(1);
    Mock::given(method("POST"))
        .and(path(format!("{MRP}/draft_notes")))
        .respond_with(move |_: &wiremock::Request| {
            let id = next.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            ResponseTemplate::new(201).set_body_json(json!({ "id": id }))
        })
        .mount(s)
        .await;
    Mock::given(method("GET"))
        .and(path(MRP))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(
                json!({"diff_refs":{"base_sha":"B","start_sha":"S","head_sha":"H"}}),
            ),
        )
        .mount(s)
        .await;
}

async fn answer(s: &MockServer, verb: &str, p: String, status: u16, body: serde_json::Value) {
    Mock::given(method(verb))
        .and(path(p))
        .respond_with(ResponseTemplate::new(status).set_body_json(body))
        .mount(s)
        .await;
}

/// The notes of the request: an old one, then (after the first read) the given new ones.
async fn notes_grow(s: &MockServer, posted: &[&str]) {
    let note = |id: u64, body: &str| json!({"id": format!("d{id}"), "notes": [{"id": id, "author": {"username": "a"}, "body": body}]});
    let before = vec![note(1, "sum")];
    let mut after = before.clone();
    after.extend(
        posted
            .iter()
            .enumerate()
            .map(|(i, b)| note(10 + i as u64, b)),
    );
    Mock::given(method("GET"))
        .and(path(format!("{MRP}/discussions")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!(before)))
        .up_to_n_times(1)
        .with_priority(1)
        .mount(s)
        .await;
    answer(s, "GET", format!("{MRP}/discussions"), 200, json!(after)).await;
}

/// One inline comment ("hm"), the summary ("sum") and two general comments.
fn four_parts(v: Verdict) -> Submission {
    let mut s = sub(v);
    s.general = vec!["one".into(), "two".into()];
    s
}

async fn submit_err(s: &MockServer, v: Verdict) -> Error {
    gl(s).submit(&glref(), &four_parts(v)).await.unwrap_err()
}

#[tokio::test]
async fn gitlab_notes_left_as_drafts_after_a_successful_publish_are_reported() {
    let s = MockServer::start().await;
    numbered_drafts(&s).await;
    answer(
        &s,
        "POST",
        format!("{MRP}/draft_notes/bulk_publish"),
        204,
        json!({}),
    )
    .await;
    // GitLab answered 204 but kept the inline note (1) and the last general one (4)
    answer(
        &s,
        "GET",
        format!("{MRP}/draft_notes"),
        200,
        json!([{"id": 1}, {"id": 4}, {"id": 99}]),
    )
    .await;
    for id in [1, 4] {
        Mock::given(method("DELETE"))
            .and(path(format!("{MRP}/draft_notes/{id}")))
            .respond_with(ResponseTemplate::new(204))
            .with_priority(1)
            .expect(1)
            .mount(&s)
            .await;
    }
    Mock::given(method("POST"))
        .and(path(format!("{MRP}/approve")))
        .respond_with(ResponseTemplate::new(201))
        .expect(0)
        .mount(&s)
        .await;
    match submit_err(&s, Verdict::Approve).await {
        Error::Partial { published, cause } => {
            assert_eq!(
                published,
                Published {
                    comments: vec![],
                    summary: true,
                    general: vec![0],
                    unknown: false
                }
            );
            assert!(cause.contains("could not place 2 of 4"), "{cause}");
            assert!(cause.contains("not approved"), "{cause}");
        }
        e => panic!("{e:?}"),
    }
}

#[tokio::test]
async fn gitlab_publish_that_fails_part_way_says_what_went_out() {
    let s = MockServer::start().await;
    numbered_drafts(&s).await;
    // three of four are posted, then GitLab fails and keeps all four drafts
    notes_grow(&s, &["hm", "sum", "one"]).await;
    answer(
        &s,
        "POST",
        format!("{MRP}/draft_notes/bulk_publish"),
        500,
        json!({}),
    )
    .await;
    Mock::given(method("DELETE"))
        .respond_with(ResponseTemplate::new(204))
        .expect(4)
        .mount(&s)
        .await;
    match submit_err(&s, Verdict::Comment).await {
        Error::Partial { published, cause } => {
            assert_eq!(
                published,
                Published {
                    comments: vec![0],
                    summary: true,
                    general: vec![0],
                    unknown: false
                }
            );
            assert!(cause.contains("500"), "{cause}");
        }
        e => panic!("{e:?}"),
    }
}

#[tokio::test]
async fn gitlab_publish_failure_with_nothing_posted_or_everything_posted() {
    // nothing went out: the plain error
    let s = MockServer::start().await;
    numbered_drafts(&s).await;
    notes_grow(&s, &[]).await;
    answer(
        &s,
        "POST",
        format!("{MRP}/draft_notes/bulk_publish"),
        500,
        json!({}),
    )
    .await;
    assert!(matches!(
        submit_err(&s, Verdict::Comment).await,
        Error::Http(500, _)
    ));
    // all went out and only the answer was bad: that is a success
    let s = MockServer::start().await;
    numbered_drafts(&s).await;
    notes_grow(&s, &["hm", "sum", "one", "two"]).await;
    answer(
        &s,
        "POST",
        format!("{MRP}/draft_notes/bulk_publish"),
        502,
        json!({}),
    )
    .await;
    gl(&s)
        .submit(&glref(), &four_parts(Verdict::Comment))
        .await
        .unwrap();
    // the notes cannot be read: a server error may have posted anything, a refusal posted nothing
    for (status, partial) in [(500, true), (422, false)] {
        let s = MockServer::start().await;
        numbered_drafts(&s).await;
        answer(
            &s,
            "POST",
            format!("{MRP}/draft_notes/bulk_publish"),
            status,
            json!({}),
        )
        .await;
        let e = submit_err(&s, Verdict::Comment).await;
        assert_eq!(
            matches!(&e, Error::Partial { published, .. } if published.unknown),
            partial,
            "{status}: {e:?}"
        );
    }
}

#[tokio::test]
async fn gitlab_kept_notes_that_cannot_be_checked_are_not_success() {
    let s = MockServer::start().await;
    numbered_drafts(&s).await;
    answer(
        &s,
        "POST",
        format!("{MRP}/draft_notes/bulk_publish"),
        204,
        json!({}),
    )
    .await;
    answer(&s, "GET", format!("{MRP}/draft_notes"), 429, json!({})).await;
    Mock::given(method("POST"))
        .and(path(format!("{MRP}/approve")))
        .respond_with(ResponseTemplate::new(201))
        .expect(0)
        .mount(&s)
        .await;
    match submit_err(&s, Verdict::Approve).await {
        Error::Partial { published, cause } => {
            assert!(published.unknown);
            assert!(cause.contains("not approved"), "{cause}");
        }
        e => panic!("{e:?}"),
    }
}

#[tokio::test]
async fn gitlab_old_side_ranges_pair_each_line_with_the_new_side() {
    let mut c = sub(Verdict::Comment).comments.remove(0);
    (c.old_side, c.start_line, c.end_line) = (true, 28, 29);
    (c.start_other, c.end_other) = (28, 28);
    let pos = perusal_providers::gitlab::gitlab_position(&c, &None, "H", &None);
    let code = |k: &str| {
        pos["position"]["line_range"][k]["line_code"]
            .as_str()
            .unwrap()
            .split_once('_')
            .unwrap()
            .1
            .to_string()
    };
    // what GitLab itself gives for these removed lines
    assert_eq!(
        (code("start"), code("end")),
        ("28_28".into(), "29_28".into())
    );
}

#[tokio::test]
async fn file_level_threads_are_told_apart_from_outdated_ones() {
    let s = MockServer::start().await;
    let note = |id: u64, kind: &str| {
        json!({"id": format!("d{id}"), "notes": [{"id": id, "author": {"username": "a"}, "body": "b",
            "position": {"position_type": kind, "new_path": "a.rs", "new_line": null, "old_line": null}}]})
    };
    answer(
        &s,
        "GET",
        format!("{MRP}/discussions"),
        200,
        json!([note(1, "file"), note(2, "image"), note(3, "text")]),
    )
    .await;
    let t = gl(&s).threads(&glref()).await.unwrap();
    assert_eq!(
        t.iter().map(|t| t.file_level).collect::<Vec<_>>(),
        [true, true, false]
    );
    let s = MockServer::start().await;
    let c = |id: u64, kind: &str| json!({"id": id, "path": "a.rs", "line": null, "subject_type": kind, "user": {"login": "a"}, "body": "b"});
    answer(
        &s,
        "GET",
        "/repos/o/r/pulls/3/comments".into(),
        200,
        json!([c(1, "file"), c(2, "line")]),
    )
    .await;
    let t = gh(&s).threads(&ghref()).await.unwrap();
    assert_eq!(
        t.iter().map(|t| t.file_level).collect::<Vec<_>>(),
        [true, false]
    );
}
