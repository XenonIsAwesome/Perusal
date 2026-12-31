//! Live check against a real GitLab (e.g. a local gitlab-ce container). Ignored by default.
//! PERUSAL_LIVE_GITLAB_API=http://127.0.0.1:8929/api/v4 PERUSAL_LIVE_GITLAB_TOKEN=... PERUSAL_LIVE_GITLAB_MR=group/project!1 \
//!   PERUSAL_LIVE_GITLAB_PATH=file.txt cargo test -p perusal-providers --test gitlab_live -- --ignored
use perusal_providers::{gitlab::GitLab, *};

#[tokio::test]
#[ignore]
async fn multiline_comments_are_accepted_by_a_real_gitlab() {
    let env = |k: &str| std::env::var(k).unwrap_or_else(|_| panic!("{k} not set"));
    let (api, token, mr, file) = (
        env("PERUSAL_LIVE_GITLAB_API"),
        env("PERUSAL_LIVE_GITLAB_TOKEN"),
        env("PERUSAL_LIVE_GITLAB_MR"),
        env("PERUSAL_LIVE_GITLAB_PATH"),
    );
    let (project, number) = mr.split_once('!').unwrap();
    let gl = GitLab {
        http: reqwest::Client::new(),
        api,
        token,
    };
    let r = MrRef {
        kind: Kind::GitLab,
        host: "local".into(),
        project: project.into(),
        number: number.parse().unwrap(),
    };
    let info = gl.mr_info(&r).await.unwrap();
    let c = |s, e, so, eo, old| InlineComment {
        path: file.clone(),
        start_line: s,
        end_line: e,
        body: format!("live {s}-{e} old={old}"),
        start_other: so,
        end_other: eo,
        old_side: old,
        old_path: None,
        end_pair: None,
    };
    let sub = Submission {
        head_sha: info.head_sha,
        summary: String::new(),
        verdict: Verdict::Comment,
        general: vec![],
        comments: vec![
            c(3, 3, 3, 3, false),
            c(2, 4, 2, 4, false),
            c(5, 7, 5, 7, false),
        ],
    };
    gl.submit(&r, &sub).await.unwrap();
}
