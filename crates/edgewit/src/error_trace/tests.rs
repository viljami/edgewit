use rstest::rstest;
use serde_json::{Value, json};

use super::add;

#[rstest]
#[case::plain(json!({"type": "illegal_argument_exception", "reason": "no"}), "IllegalArgumentException[no]")]
#[case::prefixed(json!({"type": "parse_exception", "reason": "no"}), "OpenSearchParseException[no]")]
#[case::missing_index(
    json!({"type": "index_not_found_exception", "reason": "no such index [a]", "index": "a", "index_uuid": "_na_"}),
    "[a] IndexNotFoundException[no such index [a]]"
)]
#[case::index(json!({"type": "a_b", "reason": "no", "index": "a", "index_uuid": "u"}), "[a/u] AB[no]")]
#[case::shard(
    json!({"type": "a_b", "reason": "no", "index": "a", "index_uuid": "u", "shard": "0"}), "[a/u][[a][0]] AB[no]"
)]
#[case::causes(
    json!({"type": "a", "reason": "1", "caused_by": {"type": "b", "reason": "2", "caused_by": {"type": "c", "reason": "3"}}}),
    "A[1]; nested: B[2]; nested: C[3];"
)]
fn the_line_of_an_error(#[case] error: Value, #[case] line: &str) {
    let mut answer = json!({"error": error, "status": 400});
    assert!(add(&mut answer));
    assert_eq!(answer["error"]["stack_trace"], line);
}

#[test]
fn every_error_in_an_answer_has_one() {
    let one = json!({"type": "a", "reason": "1"});
    let mut answer = json!({"responses": [{"took": 1}, {"error": {
        "type": "b", "reason": "2", "root_cause": [one], "caused_by": one, "failed_shards": [{"shard": 0, "reason": one}],
    }}]});
    assert!(add(&mut answer));
    let error = &answer["responses"][1]["error"];
    for found in [
        &error["root_cause"][0],
        &error["caused_by"],
        &error["failed_shards"][0]["reason"],
    ] {
        assert_eq!(found["stack_trace"], "A[1]");
    }
    assert!(error["failed_shards"][0].get("stack_trace").is_none());
}

#[rstest]
#[case::no_error(json!({"hits": []}))]
#[case::a_document(json!({"_source": {"error": {"type": "a", "reason": "b"}}}))]
#[case::a_text(json!({"error": "no handler found", "status": 400}))]
fn answers_that_stay(#[case] answer: Value) {
    let mut found = answer.clone();
    assert!(!add(&mut found));
    assert_eq!(found, answer);
}

#[test]
fn two_errors_in_a_list_are_found() {
    let error = json!({"error": {"type": "a", "reason": "1"}});
    assert!(add(&mut json!([error, error])));
    assert!(!add(&mut json!([{"took": 1}, {"took": 2}])));
}
