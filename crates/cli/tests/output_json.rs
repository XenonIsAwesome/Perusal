//! JSON snapshot tests for the envelope (`--json`) and the line formats (`--jsonl`).
mod common;
use common::assert_snapshot;
use perusal_cli::error::{CliError, Code};
use perusal_cli::output::{buffered, Col, Format, Options, Row, SharedBuf};
use perusal_cli::row;
use serde_json::{json, Value};

fn opts(format: Format) -> Options {
    Options {
        format,
        ..Options::default()
    }
}
fn cols() -> Vec<Col> {
    vec![
        Col::new("path", "PATH"),
        Col::new("additions", "+ADD").right(),
        Col::new("batch", "BATCH"),
    ]
}
fn rows() -> Vec<Row> {
    (1..=5)
        .map(|i| row! {"path" => format!("src/f{i}.rs"), "additions" => i * 10, "batch" => i})
        .collect()
}
fn doc(b: &SharedBuf) -> Value {
    serde_json::from_str(&b.text())
        .unwrap_or_else(|e| panic!("stdout is not one JSON document ({e}): {}", b.text()))
}

#[test]
fn rows_envelope_with_review_page_warnings_and_hints() {
    let (mut o, out, err) = buffered(
        Options {
            limit: Some(2),
            offset: 1,
            ..opts(Format::Json)
        },
        "files",
    );
    o.set_review(14, "git.acme.dev/platform/billing!482", "9f3c2a1");
    o.rows(cols(), rows());
    o.warn("anchor_not_in_diff", "line 99 is not part of the diff");
    o.hint("perusal-cli diff src/f2.rs");
    o.finish().unwrap();
    assert_snapshot("rows_page", &doc(&out));
    assert_eq!(
        err.text(),
        "",
        "JSON mode keeps warnings inside the envelope, stderr stays empty"
    );
}

#[test]
fn last_page_has_no_next_offset() {
    let (mut o, out, _) = buffered(
        Options {
            limit: Some(10),
            ..opts(Format::Json)
        },
        "files",
    );
    o.rows(cols(), rows());
    o.finish().unwrap();
    let d = doc(&out);
    assert_eq!(
        d["page"],
        json!({"total": 5, "offset": 0, "limit": 10, "next_offset": null})
    );
}

#[test]
fn fields_select_and_order_the_keys() {
    let (mut o, out, _) = buffered(
        Options {
            fields: Some(vec!["batch".into(), "path".into()]),
            limit: Some(1),
            ..opts(Format::Json)
        },
        "files",
    );
    o.rows(cols(), rows());
    o.finish().unwrap();
    let d = doc(&out);
    assert_eq!(d["data"], json!([{"batch": 1, "path": "src/f1.rs"}]));
    assert_eq!(
        serde_json::to_string(&d["data"][0]).unwrap(),
        r#"{"batch":1,"path":"src/f1.rs"}"#,
        "key order follows --fields"
    );
}

#[test]
fn count_envelope() {
    let (mut o, out, _) = buffered(
        Options {
            count: true,
            limit: Some(1),
            ..opts(Format::Json)
        },
        "files",
    );
    o.rows(cols(), rows());
    o.finish().unwrap();
    assert_snapshot("count", &doc(&out));
}

#[test]
fn document_envelope() {
    let (mut o, out, _) = buffered(opts(Format::Json), "review show");
    o.set_review(14, "git.acme.dev/platform/billing!482", "9f3c2a1");
    o.doc(
        json!({"title": "Migrate invoice engine", "files": 3412, "viewed": 0}),
        "human text is not used",
    );
    o.finish().unwrap();
    assert_snapshot("doc", &doc(&out));
}

#[test]
fn error_envelope_matches_the_design() {
    let (mut o, out, err) = buffered(opts(Format::Json), "submit");
    o.fail(&CliError::new(Code::HeadMoved, "The request has new commits since this review was pinned (9f3c2a1 -> c71d0be). Nothing was posted.").hint("perusal-cli review update"));
    assert_snapshot("error_head_moved", &doc(&out));
    assert_eq!(err.text(), "");
}

#[test]
fn rate_limit_error_carries_retry_after_and_is_retryable() {
    let (mut o, out, _) = buffered(opts(Format::Json), "mr list");
    o.fail(&CliError::new(Code::RateLimited, "rate limited, retry in 42s").retry_after(Some(42)));
    let d = doc(&out);
    assert_eq!(d["ok"], false);
    assert_eq!(d["error"]["exit"], 5);
    assert_eq!(d["error"]["retry_after"], 42);
    assert_eq!(d["error"]["retryable"], true);
    assert_eq!(d["error"]["hint"], Value::Null);
}

#[test]
fn every_envelope_has_the_schema_keys_in_order() {
    let (mut o, out, _) = buffered(opts(Format::Json), "x");
    o.doc(json!(1), "");
    o.finish().unwrap();
    let keys: Vec<String> = doc(&out).as_object().unwrap().keys().cloned().collect();
    assert_eq!(
        keys,
        ["schema", "ok", "command", "data", "warnings", "hints"]
    );
}

#[test]
fn json_is_compact_when_piped_and_indented_on_a_terminal() {
    let (mut o, out, _) = buffered(opts(Format::Json), "x");
    o.doc(json!({"a": 1}), "");
    o.finish().unwrap();
    assert_eq!(out.text().lines().count(), 1);
    let (mut o, out, _) = buffered(
        Options {
            pretty: true,
            ..opts(Format::Json)
        },
        "x",
    );
    o.doc(json!({"a": 1}), "");
    o.finish().unwrap();
    assert!(out.text().lines().count() > 3);
}

#[test]
fn jsonl_prints_one_row_per_line_and_warnings_to_stderr() {
    let (mut o, out, err) = buffered(
        Options {
            limit: Some(2),
            ..opts(Format::Jsonl)
        },
        "files",
    );
    o.rows(cols(), rows());
    o.warn("w", "careful");
    o.finish().unwrap();
    let lines: Vec<Value> = out
        .text()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(
        lines,
        vec![
            json!({"path": "src/f1.rs", "additions": 10, "batch": 1}),
            json!({"path": "src/f2.rs", "additions": 20, "batch": 2})
        ]
    );
    assert_eq!(err.text(), "warning[w] careful\n");
}

#[test]
fn jsonl_events_stream_immediately() {
    let (mut o, out, _) = buffered(opts(Format::Jsonl), "watch");
    o.event(
        json!({"event": "ci_failed", "review": 14}),
        "ignored in jsonl",
    )
    .unwrap();
    assert_eq!(
        out.text(),
        "{\"event\":\"ci_failed\",\"review\":14}\n",
        "printed before finish()"
    );
    o.finish().unwrap();
    assert_eq!(out.text().lines().count(), 1);
}

#[test]
fn json_events_are_collected_into_data() {
    let (mut o, out, _) = buffered(opts(Format::Json), "watch");
    o.event(json!({"event": "a"}), "").unwrap();
    o.event(json!({"event": "b"}), "").unwrap();
    o.finish().unwrap();
    assert_eq!(doc(&out)["data"], json!([{"event": "a"}, {"event": "b"}]));
}

#[test]
fn jsonl_error_is_one_envelope_line() {
    let (mut o, out, _) = buffered(opts(Format::Jsonl), "files");
    o.fail(&CliError::not_found("no such file"));
    let d: Value = serde_json::from_str(out.text().trim_end()).unwrap();
    assert_eq!(
        (
            d["ok"].clone(),
            d["error"]["code"].clone(),
            d["error"]["exit"].clone()
        ),
        (json!(false), json!("not_found"), json!(3))
    );
}
