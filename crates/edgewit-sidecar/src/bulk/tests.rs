use rstest::rstest;
use serde_json::json;

use super::*;

fn doc(id: &str) -> Doc {
    Doc::new(id.to_owned(), br#"{"a": 1}"#).unwrap()
}

#[test]
fn a_document_is_its_json_object_on_one_line() {
    let doc = Doc::new("s:1".to_owned(), b"{\n  \"msg\": \"a\\nb\",\n  \"n\": 2\n}").unwrap();
    assert_eq!(doc.id, "s:1");
    assert_eq!(doc.source, r#"{"msg":"a\nb","n":2}"#);
}

#[rstest]
#[case::array(b"[1, 2]", "the message is not a JSON object")]
#[case::number(b"42", "the message is not a JSON object")]
#[case::text(b"hello", "the message is not JSON: expected value at line 1 column 1")]
#[case::empty(
    b"",
    "the message is not JSON: EOF while parsing a value at line 1 column 0"
)]
fn a_message_that_is_not_a_json_object_is_rejected(#[case] payload: &[u8], #[case] reason: &str) {
    assert_eq!(Doc::new("s:1".to_owned(), payload), Err(reason.to_owned()));
}

#[test]
fn the_body_creates_each_document_with_its_id() {
    let (first, second) = (doc("s:1"), doc("s:2"));
    assert_eq!(
        body("logs", &[&first, &second]),
        "{\"create\":{\"_id\":\"s:1\",\"_index\":\"logs\"}}\n{\"a\":1}\n\
         {\"create\":{\"_id\":\"s:2\",\"_index\":\"logs\"}}\n{\"a\":1}\n"
    );
}

#[test]
fn each_item_is_delivered_retried_or_rejected() {
    let item = |status: u64, error: &str| json!({"create": {"_index": "logs", "status": status, "error": {"type": error, "reason": "why"}}});
    let answer_body = json!({"took": 1, "errors": true, "items": [
        {"create": {"_index": "logs", "_id": "s:1", "status": 201, "result": "created"}},
        {"create": {"_index": "logs", "_id": "s:2", "status": 200, "result": "updated"}},
        item(409, "version_conflict_engine_exception"),
        item(404, "index_not_found_exception"),
        item(429, "es_rejected_execution_exception"),
        item(503, "unavailable_shards_exception"),
        item(400, "strict_dynamic_mapping_exception"),
        item(400, "mapper_parsing_exception"),
    ]});
    assert_eq!(
        answer(200, answer_body.to_string().as_bytes(), 8),
        Answer::Items(vec![
            Outcome::Delivered,
            Outcome::Delivered,
            Outcome::Delivered,
            Outcome::Retry("404 index_not_found_exception: why".to_owned()),
            Outcome::Retry("429 es_rejected_execution_exception: why".to_owned()),
            Outcome::Retry("503 unavailable_shards_exception: why".to_owned()),
            Outcome::Rejected("400 strict_dynamic_mapping_exception: why".to_owned()),
            Outcome::Rejected("400 mapper_parsing_exception: why".to_owned()),
        ])
    );
}

#[rstest]
#[case::bad_request(400)]
#[case::too_large(413)]
fn a_refused_request_is_split(#[case] status: u16) {
    let error = json!({"error": {"type": "illegal_argument_exception", "reason": "bad line"}, "status": status});
    assert_eq!(
        answer(status, error.to_string().as_bytes(), 2),
        Answer::Split(format!("HTTP {status}: bad line"))
    );
}

#[rstest]
#[case::unauthorized(401, b"" as &[u8], "HTTP 401: ")]
#[case::forbidden(403, b"no", "HTTP 403: no")]
#[case::too_many_requests(429, b"busy", "HTTP 429: busy")]
#[case::recovering(
    503,
    br#"{"error":{"reason":"recovering"},"status":503}"#,
    "HTTP 503: recovering"
)]
#[case::bad_gateway(502, b"proxy", "HTTP 502: proxy")]
fn any_other_request_failure_is_retried(
    #[case] status: u16,
    #[case] body: &[u8],
    #[case] reason: &str,
) {
    assert_eq!(answer(status, body, 1), Answer::RetryAll(reason.to_owned()));
}

#[test]
fn an_answer_with_another_number_of_items_is_retried() {
    let answer_body = json!({"errors": false, "items": [{"create": {"status": 201}}]});
    assert_eq!(
        answer(200, answer_body.to_string().as_bytes(), 2),
        Answer::RetryAll("the answer has 1 items for 2 documents".to_owned())
    );
}

#[test]
fn an_answer_that_is_not_json_is_retried() {
    assert_eq!(
        answer(200, b"<html>", 1),
        Answer::RetryAll("the answer is not JSON".to_owned())
    );
}
