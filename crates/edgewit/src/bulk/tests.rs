use edgewit_core::shard::Written;
use rstest::rstest;

use super::*;

fn lines(chunks: &[&str]) -> Result<Lines, OpenSearchError> {
    let mut lines = Lines::new(Parser::new(Some("logs".to_owned())));
    for chunk in chunks {
        lines.chunk(chunk.as_bytes())?;
    }
    Ok(lines)
}

fn ids(operations: &[Operation]) -> Vec<&str> {
    operations
        .iter()
        .map(|operation| operation.id.as_deref().unwrap_or("?"))
        .collect()
}

#[test]
fn lines_may_span_chunks() {
    let lines = lines(&[
        "{\"index\":{\"_id\":\"1\"}}\n{\"a\"",
        ":1}\n{\"delete\":{\"_",
        "id\":\"2\"}}",
        "\n",
    ])
    .unwrap();
    let operations = lines.finish(false).unwrap();
    assert_eq!(ids(&operations), ["1", "2"]);
    assert_eq!(
        operations[0].payload,
        bulk::Payload::Source("{\"a\":1}".to_owned())
    );
}

#[test]
fn a_batch_is_full_at_its_operation_limit() {
    let body = (0..BATCH_OPERATIONS)
        .map(|id| format!("{{\"delete\":{{\"_id\":\"{id}\"}}}}"))
        .collect::<Vec<_>>()
        .join("\n")
        + "\n";
    let (head, tail) = body.split_at(body.len() - 30);
    let mut lines = lines(&[head]).unwrap();
    assert!(!lines.is_full());
    lines.chunk(tail.as_bytes()).unwrap();
    assert!(lines.is_full());
    assert_eq!(lines.take().len(), BATCH_OPERATIONS);
    assert!(!lines.is_full());
    assert_eq!(lines.finish(true).unwrap(), []);
}

#[rstest]
#[case::empty(&[], "parse_exception", "request body is required")]
#[case::unterminated(&["{\"delete\":{\"_id\":\"1\"}}\n{\"x\""], "illegal_argument_exception", "The bulk request must be terminated by a newline [\\n]")]
#[case::dropped_action(&["{\"index\":{}}\n"], "action_request_validation_exception", "Validation Failed: 1: no requests added;")]
#[case::blank(&["\n"], "action_request_validation_exception", "Validation Failed: 1: no requests added;")]
fn a_body_that_ends_badly_is_refused(
    #[case] chunks: &[&str],
    #[case] kind: &str,
    #[case] reason: &str,
) {
    let cause = lines(chunks).unwrap().finish(false).unwrap_err().cause();
    assert_eq!(
        (cause["type"].as_str(), cause["reason"].as_str()),
        (Some(kind), Some(reason))
    );
}

#[test]
fn no_requests_is_fine_once_a_batch_was_written() {
    assert_eq!(lines(&["\n"]).unwrap().finish(true).unwrap(), []);
}

#[test]
fn a_malformed_line_fails_the_request() {
    let error = lines(&["[1]\n"]).err().unwrap();
    assert_eq!(error.status(), StatusCode::BAD_REQUEST);
}

fn item(result: Result<Written, IndexError>) -> Item {
    Item {
        action: bulk::Action::Update,
        index: "logs".to_owned(),
        id: "1".to_owned(),
        copies: 1,
        result,
        seen: None,
    }
}

#[rstest]
#[case::created(Outcome::Created, Refresh::Yes, 201, true)]
#[case::noop(Outcome::Noop, Refresh::Yes, 200, false)]
#[case::not_found(Outcome::NotFound, Refresh::WaitFor, 404, false)]
fn items_show_the_outcome_and_its_status(
    #[case] outcome: Outcome,
    #[case] refresh: Refresh,
    #[case] status: u16,
    #[case] forced: bool,
) {
    let written = Written {
        outcome,
        version: 2,
        seq_no: 7,
        primary_term: 1,
        copies: u64::from(outcome != Outcome::Noop),
    };
    let rendered = render_item(item(Ok(written)), refresh);
    let fields = &rendered["update"];
    assert_eq!(fields["status"], status);
    assert_eq!(fields["result"], outcome.as_str());
    assert_eq!(
        fields["_shards"],
        json!({"total": 1, "successful": 1, "failed": 0})
    );
    assert_eq!(fields["_seq_no"], 7);
    assert_eq!(fields.get("forced_refresh").is_some(), forced);
}

#[test]
fn failed_items_carry_the_error_without_root_cause() {
    let error = IndexError::document_missing("1", "logs", "uuid");
    let rendered = render_item(item(Err(error)), Refresh::No);
    assert_eq!(
        rendered,
        json!({"update": {
            "_index": "logs",
            "_id": "1",
            "error": {
                "type": "document_missing_exception",
                "reason": "[1]: document missing",
                "index": "logs",
                "index_uuid": "uuid",
                "shard": "0",
            },
            "status": 404,
        }})
    );
}
