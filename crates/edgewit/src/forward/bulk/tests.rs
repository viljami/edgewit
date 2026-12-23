use edgewit_core::{
    changes::Change,
    wal::{Op, Record},
};
use rstest::rstest;
use serde_json::{Value, json};

use super::{Batch, Verdict, batches, judge, refused_whole, version};
use crate::forward::store::State;

fn change(shard: u32, seq_no: u64, id: &str, source: Option<&str>) -> Change {
    let op = if source.is_some() {
        Op::Index
    } else {
        Op::Delete
    };
    let record = Record {
        seq_no,
        op,
        id: id.to_owned(),
        version: 1,
        source: source.map(str::to_owned),
        routing: None,
    };
    Change { shard, record }
}

#[test]
fn a_version_grows_with_each_write_and_past_a_failover() {
    assert_eq!(version(1, 0), 0);
    assert_eq!(version(1, 41), 41);
    assert!(version(2, 3) > version(1, 1_000_000_000));
    assert!(version(3, 0) > version(2, 1_000_000_000));
}

#[test]
fn a_page_becomes_bulks_of_at_most_the_batch_size_in_order() {
    let mut routed = change(1, 7, "b", Some(r#"{"n":2}"#));
    routed.record.routing = Some("r".to_owned());
    let changes = [
        change(0, 4, "a", Some(r#"{"n":1}"#)),
        routed,
        change(0, 5, "c", None),
    ];
    let lines = |values: &[Value]| {
        values
            .iter()
            .map(|value| value.to_string() + "\n")
            .collect::<String>()
    };
    let first = lines(&[
        json!({"index": {"_index": "to", "_id": "a", "version": 4, "version_type": "external_gte"}}),
        json!({"n": 1}),
        json!({"index": {"_index": "to", "_id": "b", "version": (1_u64 << 40) | 7, "version_type": "external_gte",
                         "routing": "r"}}),
        json!({"n": 2}),
    ]);
    let second = lines(&[
        json!({"delete": {"_index": "to", "_id": "c", "version": 5, "version_type": "external_gte"}}),
    ]);
    let expected = [(first, 2), (second, 1)].map(|(body, operations)| Batch { body, operations });
    assert_eq!(batches(&changes, &[1, 2], "to", 2), expected);
}

/// A document is stored as it was sent. The target would read what follows a line break as an action of its own.
#[test]
fn a_document_with_line_breaks_stays_on_its_line() {
    let changes = [change(
        0,
        0,
        "a",
        Some("\r\n{\n  \"text\": \"a\\nb\"\r\n}\n"),
    )];
    let batch = &batches(&changes, &[1], "to", 10)[0];
    let lines: Vec<&str> = batch.body.split_terminator('\n').collect();
    assert_eq!((lines.len(), batch.operations), (2, 1), "{lines:?}");
    let source: Value = serde_json::from_str(lines[1]).expect("a document");
    assert_eq!(source, json!({"text": "a\nb"}));
}

#[test]
fn large_documents_get_bulks_of_their_own() {
    let large = json!({"text": "x".repeat(6 << 20)}).to_string();
    let changes = [
        change(0, 0, "a", Some(&large)),
        change(0, 1, "b", Some(&large)),
        change(0, 2, "c", Some("{}")),
    ];
    let operations: Vec<usize> = batches(&changes, &[1], "to", 1000)
        .iter()
        .map(|batch| batch.operations)
        .collect();
    assert_eq!(operations, [1, 2]);
}

fn item(status: u16, kind: &str) -> Value {
    json!({"index": {"_id": "a", "status": status, "error": {"type": kind, "reason": "why",
        "caused_by": {"type": "x", "reason": "because"}}}})
}

#[rstest]
#[case::a_mapping_conflict(400, "mapper_parsing_exception", true)]
#[case::a_newer_document(409, "version_conflict_engine_exception", true)]
#[case::a_missing_index(404, "index_not_found_exception", false)]
#[case::a_blocked_index(403, "cluster_block_exception", false)]
#[case::a_full_queue(429, "rejected_execution_exception", false)]
#[case::a_missing_shard(503, "unavailable_shards_exception", false)]
fn only_the_documents_own_faults_are_for_good(
    #[case] status: u16,
    #[case] kind: &str,
    #[case] for_good: bool,
) {
    let taken = json!({"index": {"_id": "b", "status": 201}});
    let failure = match judge(&json!({"items": [taken, item(status, kind)]}), 2) {
        Verdict::Taken {
            refused: 1,
            first: Some(failure),
        } if for_good => {
            assert_eq!(failure.state, State::Stopped);
            failure
        }
        Verdict::Later(failure) if !for_good => {
            assert_eq!(failure.state, State::Retrying);
            failure
        }
        other => panic!("{other:?}"),
    };
    assert_eq!(
        (failure.kind.as_str(), failure.reason.as_str()),
        (kind, "why: because")
    );
    assert_eq!(failure.id.as_deref(), Some("a"));
}

#[test]
fn deleting_what_the_target_never_had_is_fine() {
    let answer = json!({"items": [{"delete": {"_id": "a", "status": 404, "result": "not_found"}}]});
    let taken = Verdict::Taken {
        refused: 0,
        first: None,
    };
    assert_eq!(judge(&answer, 1), taken);
}

#[test]
fn an_answer_without_every_item_is_not_trusted() {
    assert!(matches!(judge(&json!({"items": []}), 1), Verdict::Later(_)));
    assert!(matches!(judge(&Value::Null, 1), Verdict::Later(_)));
}

#[test]
fn a_refused_request_shows_its_error_or_its_status() {
    let body =
        json!({"error": {"type": "security_exception", "reason": "no permissions"}, "status": 403});
    let failure = refused_whole(403, body.to_string().as_bytes());
    assert_eq!(failure.kind, "security_exception");
    assert_eq!(
        refused_whole(401, b"Unauthorized").reason,
        "the target answered HTTP 401"
    );
}
