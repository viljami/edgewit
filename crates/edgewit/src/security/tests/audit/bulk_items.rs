//! What the audit log tells of the operations of a `_bulk`, as OpenSearch 3.10.1 recorded it, in the order of the
//! operations.

use serde_json::{Value, json};

use super::{
    super::{as_user, indices},
    audited, events,
};

const BODY: &str = r#"{"index":{"_index":"logs-a","_id":"1"}}
{"a": 1}
{"create":{"_index":"logs-a","_id":"2"}}
{"a":2}
{"update":{"_index":"logs-a","_id":"1"}}
{"doc":{"a":3}}
{"update":{"_index":"logs-a","_id":"1"}}
{"script":"ctx._source.a=4"}
{"delete":{"_index":"logs-a","_id":"2"}}
{"index":{"_index":"secret","_id":"1"}}
{"a":1}
{"index":{"_index":"secret","_id":"2"}}
{"a":1}
{"index":{"_index":"logs-a"}}
{"a":9}
"#;

/// The events of a `_bulk` of `writer` with `detail` in the audit configuration: the category, the request and what it
/// tells of a document.
async fn recorded(detail: &str) -> Vec<Value> {
    let config = format!(
        "  enabled: true\n  audit:\n    enable_transport: true\n    enable_rest: false\n    disabled_transport_categories: []\n{detail}"
    );
    let (fixture, mut receive) = audited(Some(&config));
    indices(&fixture.server).await;
    events(&mut receive);
    let (header, value) = as_user("writer");

    fixture
        .server
        .post("/_bulk")
        .add_header(header, value)
        .content_type("application/x-ndjson")
        .text(BODY)
        .await
        .assert_status_ok();

    let events = events(&mut receive);
    events
        .iter()
        .filter(|event| event["audit_request_privilege"] == "indices:data/write/bulk[s]")
        .map(|event| {
            assert_eq!(
                event["audit_trace_indices"],
                event["audit_trace_resolved_indices"]
            );
            json!([
                event["audit_category"].as_str().map(|name| &name[..7]),
                event["audit_transport_request_type"],
                event["audit_trace_indices"][0],
                event["audit_trace_doc_id"],
                event["audit_trace_shard_id"],
                event["audit_request_body"],
            ])
        })
        .collect()
}

#[tokio::test]
async fn each_operation_has_events_of_its_own() {
    let events = recorded("    resolve_bulk_requests: true\n").await;

    let script = r#"{"lang":"painless","source":"ctx._source.a=4"}"#;
    assert_eq!(
        Value::from(events),
        json!([
            ["GRANTED", "IndexRequest", "logs-a", "1", 0, r#"{"a":1}"#],
            ["GRANTED", "IndexRequest", "logs-a", "2", 0, r#"{"a":2}"#],
            ["GRANTED", "UpdateRequest", "logs-a", "1", 0, r#"{"a":3}"#],
            ["GRANTED", "UpdateRequest", "logs-a", "1", 0, script],
            ["GRANTED", "DeleteRequest", "logs-a", "2", 0, null],
            ["MISSING", "IndexRequest", "secret", "1", 0, r#"{"a":1}"#],
            ["MISSING", "IndexRequest", "secret", "2", 0, r#"{"a":1}"#],
            // Its id is made later, and its shard with it.
            [
                "GRANTED",
                "IndexRequest",
                "logs-a",
                null,
                null,
                r#"{"a":9}"#
            ],
        ])
    );
}

#[tokio::test]
async fn without_bodies_an_operation_shows_none() {
    let events = recorded("    resolve_bulk_requests: true\n    log_request_body: false\n").await;

    assert_eq!(events.len(), 8);
    assert!(events.iter().all(|event| event[5].is_null()), "{events:?}");
}

/// Two refused operations on one shard are one event.
#[tokio::test]
async fn otherwise_a_shard_has_one_event_when_it_is_refused() {
    let events = recorded("    log_request_body: false\n").await;

    assert_eq!(
        Value::from(events),
        json!([["MISSING", "BulkShardRequest", "secret", null, null, null]])
    );
}
