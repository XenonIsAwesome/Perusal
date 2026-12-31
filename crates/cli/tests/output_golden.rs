//! Golden tests for the human output of the output layer: tables, documents, footers, errors, colour.
mod common;
use common::assert_golden;
use perusal_cli::error::{CliError, Code};
use perusal_cli::output::{buffered, Col, Options, Paint, Row};
use perusal_cli::row;
use serde_json::json;

fn cols() -> Vec<Col> {
    fn status(s: &str) -> Paint {
        match s {
            "added" => Paint::Green,
            "deleted" => Paint::Red,
            _ => Paint::Plain,
        }
    }
    vec![
        Col::new("status", "STATUS").paint(status),
        Col::new("path", "PATH"),
        Col::new("additions", "+ADD").right(),
        Col::new("deletions", "-DEL").right(),
        Col::new("viewed", "VIEWED"),
    ]
}

fn rows() -> Vec<Row> {
    vec![
        row! {"status" => "modified", "path" => "services/invoice/engine.rs", "additions" => 312, "deletions" => 188, "viewed" => true},
        row! {"status" => "added", "path" => "services/invoice/queue.rs", "additions" => 204, "deletions" => 0, "viewed" => false},
        row! {"status" => "deleted", "path" => "old.rs", "additions" => 0, "deletions" => 9, "viewed" => false},
    ]
}

fn human() -> Options {
    Options::default()
}

#[test]
fn table_is_aligned_without_colour() {
    let (mut o, out, err) = buffered(human(), "files");
    o.rows(cols(), rows());
    o.finish().unwrap();
    assert_golden("table_plain", &out.text());
    assert_eq!(err.text(), "");
}

#[test]
fn table_with_colour_pads_on_plain_text() {
    let (mut o, out, _) = buffered(
        Options {
            color: true,
            ..human()
        },
        "files",
    );
    o.rows(cols(), rows());
    o.finish().unwrap();
    assert_golden("table_colour", &out.text());
}

#[test]
fn paging_footer_and_fields() {
    let (mut o, out, _) = buffered(
        Options {
            limit: Some(2),
            offset: 0,
            ..human()
        },
        "files",
    );
    o.rows(cols(), rows());
    o.finish().unwrap();
    assert_golden("table_paged", &out.text());

    let (mut o, out, _) = buffered(
        Options {
            fields: Some(vec!["path".into(), "additions".into()]),
            offset: 1,
            ..human()
        },
        "files",
    );
    o.rows(cols(), rows());
    o.finish().unwrap();
    assert_golden("table_fields_offset", &out.text());
}

#[test]
fn count_prints_only_the_number() {
    let (mut o, out, _) = buffered(
        Options {
            count: true,
            limit: Some(1),
            ..human()
        },
        "files",
    );
    o.rows(cols(), rows());
    o.finish().unwrap();
    assert_eq!(out.text(), "3\n");
}

#[test]
fn empty_list_prints_nothing_on_stdout() {
    let (mut o, out, err) = buffered(human(), "files");
    o.rows(cols(), vec![]);
    o.finish().unwrap();
    assert_eq!(
        (out.text().as_str(), err.text().as_str()),
        ("", "no results\n")
    );
}

#[test]
fn document_hints_and_warnings_go_to_stderr() {
    let (mut o, out, err) = buffered(human(), "review open");
    o.doc(
        json!({"id": 14}),
        "opened review #14  Migrate invoice engine",
    );
    o.warn("anchor_not_in_diff", "line 99 is not part of the diff");
    o.hint("perusal-cli files summary");
    o.progress("indexing 3,412 files");
    o.finish().unwrap();
    assert_golden("doc_stdout", &out.text());
    assert_golden("doc_stderr", &err.text());
}

#[test]
fn quiet_drops_progress_and_hints_but_keeps_data_and_warnings() {
    let (mut o, out, err) = buffered(
        Options {
            quiet: true,
            ..human()
        },
        "x",
    );
    o.doc(json!({}), "data");
    o.warn("w", "careful");
    o.hint("next thing");
    o.progress("working");
    o.finish().unwrap();
    assert_eq!(out.text(), "data\n");
    assert_eq!(err.text(), "warning[w] careful\n");
}

#[test]
fn errors_name_the_code_and_the_next_command() {
    let (mut o, out, err) = buffered(human(), "submit");
    o.fail(&CliError::new(Code::HeadMoved, "The request has new commits since this review was pinned (9f3c2a1 -> c71d0be). Nothing was posted.").hint("perusal-cli review update"));
    assert_eq!(out.text(), "");
    assert_golden("error_human", &err.text());

    let (mut o, _, err) = buffered(
        Options {
            err_color: true,
            ..human()
        },
        "files",
    );
    o.fail(
        &CliError::invalid_input("filter: unknown field 'bogus'")
            .hint("accepted fields:\n  additions\n  deletions"),
    );
    assert_golden("error_human_colour_multiline_hint", &err.text());
}

#[test]
fn unknown_field_is_invalid_input_and_lists_the_choices() {
    let (mut o, _, _) = buffered(
        Options {
            fields: Some(vec!["nope".into()]),
            ..human()
        },
        "files",
    );
    o.rows(cols(), rows());
    let e = o.finish().unwrap_err();
    assert_eq!(e.code, Code::InvalidInput);
    assert!(e
        .hint
        .unwrap()
        .contains("available: status, path, additions, deletions, viewed"));
}

#[test]
fn events_print_one_line_each_in_human_mode() {
    let (mut o, out, _) = buffered(human(), "watch");
    o.event(
        json!({"event": "new_commits"}),
        "10:02:11  #14  new commits",
    )
    .unwrap();
    o.event(json!({"event": "merged"}), "10:15:03  #16  merged")
        .unwrap();
    o.finish().unwrap();
    assert_eq!(
        out.text(),
        "10:02:11  #14  new commits\n10:15:03  #16  merged\n"
    );
}
