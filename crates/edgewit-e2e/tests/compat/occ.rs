//! Optimistic concurrency: `if_seq_no` and `if_primary_term` on writes of one document and in `_bulk`, and
//! `retry_on_conflict` on updates.
//! <https://docs.opensearch.org/3.10/api-reference/document-apis/index-document/>

use reqwest::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, get_index, put_index, unique_name},
};

const PARTLY_SET: &str = "Validation Failed: 1: ifSeqNo is set, but primary term is [0];";
const TERM_ALONE: &str = "Validation Failed: 1: ifSeqNo is unassigned, but primary term is [1];";
const NOT_FOR_CREATE: &str = "Validation Failed: 1: create operations do not support compare and set. use index \
                              instead;";
const VALIDATION: &str = "action_request_validation_exception";
const ILLEGAL: &str = "illegal_argument_exception";

/// An index whose document `1` was written twice: it is at `_seq_no` 1 of primary term 1.
async fn index_with_a_rewritten_document() -> (String, String) {
    let name = unique_name("occ");
    let settings = json!({"settings": {"number_of_replicas": 0}});
    assert_eq!(put_index(&name, Some(&settings)).await.status(), 200);
    for n in 0..2 {
        let doc = json!({"n": n}).to_string();
        call("PUT", &format!("/{name}/_doc/1"), Some(&doc)).await;
    }
    let index = get_index(&name).await;
    let uuid = index["settings"]["index"]["uuid"].as_str().unwrap();
    (name, uuid.to_owned())
}

fn conflict(name: &str, uuid: &str, reason: &str) -> Value {
    json!({
        "type": "version_conflict_engine_exception", "reason": reason,
        "index": name, "shard": "0", "index_uuid": uuid,
    })
}

fn body(mut error: Value, status: u16) -> Value {
    let mut root = error.clone();
    root.as_object_mut().unwrap().remove("caused_by");
    error["root_cause"] = json!([root]);
    json!({"error": error, "status": status})
}

#[rstest]
#[case::index("PUT", "_doc", Some(r#"{"n":5}"#), "updated")]
#[case::delete("DELETE", "_doc", None, "deleted")]
#[case::update("POST", "_update", Some(r#"{"doc":{"n":5}}"#), "updated")]
#[tokio::test]
async fn a_write_needs_the_documents_current_seq_no_and_term(
    #[case] method: &str,
    #[case] api: &str,
    #[case] doc: Option<&str>,
    #[case] result: &str,
) {
    let (name, uuid) = index_with_a_rewritten_document().await;
    let write = |at: &str| {
        let path = format!("/{name}/{api}/1?{at}");
        async move { call(method, &path, doc).await }
    };

    let stale = write("if_seq_no=0&if_primary_term=1").await;
    let other_term = write("if_seq_no=1&if_primary_term=2").await;
    let current = write("if_seq_no=1&if_primary_term=1").await;
    delete_index_quietly(&name).await;

    let refused = |required: &str| {
        let reason = format!(
            "[1]: version conflict, required {required}. current document has seqNo [1] and primary term [1]"
        );
        (
            StatusCode::CONFLICT,
            body(conflict(&name, &uuid, &reason), 409),
        )
    };
    assert_eq!(stale, refused("seqNo [0], primary term [1]"));
    assert_eq!(other_term, refused("seqNo [1], primary term [2]"));
    assert_eq!(current.0, StatusCode::OK, "{}", current.1);
    assert_eq!(current.1["result"], result);
    assert_eq!(current.1["_seq_no"], 2);
}

#[rstest]
#[case::index("PUT", "_doc", Some(r#"{"n":5}"#))]
#[case::delete("DELETE", "_doc", None)]
#[tokio::test]
async fn a_write_that_expects_a_missing_document_conflicts(
    #[case] method: &str,
    #[case] api: &str,
    #[case] doc: Option<&str>,
) {
    let (name, uuid) = index_with_a_rewritten_document().await;
    let path = format!("/{name}/{api}/none?if_seq_no=0&if_primary_term=1");

    let answer = call(method, &path, doc).await;
    delete_index_quietly(&name).await;

    let reason =
        "[none]: version conflict, required seqNo [0], primary term [1]. but no document was found";
    let expected = body(conflict(&name, &uuid, reason), 409);
    assert_eq!(answer, (StatusCode::CONFLICT, expected));
}

#[tokio::test]
async fn an_update_of_a_missing_document_says_so_and_a_current_noop_stays_one() {
    let (name, uuid) = index_with_a_rewritten_document().await;
    let update = |id: &str| format!("/{name}/_update/{id}?if_seq_no=1&if_primary_term=1");

    let missing = call("POST", &update("none"), Some(r#"{"doc":{"n":5}}"#)).await;
    let noop = ok("POST", &update("1"), Some(r#"{"doc":{"n":1}}"#)).await;
    delete_index_quietly(&name).await;

    let error = json!({
        "type": "document_missing_exception", "reason": "[none]: document missing",
        "index": name, "shard": "0", "index_uuid": uuid,
    });
    assert_eq!(missing, (StatusCode::NOT_FOUND, body(error, 404)));
    assert_eq!(
        (&noop["result"], &noop["_seq_no"]),
        (&json!("noop"), &json!(1))
    );
}

#[rstest]
#[case::no_term("PUT", "_doc/1?if_seq_no=1", VALIDATION, PARTLY_SET, None)]
#[case::zero_term(
    "PUT",
    "_doc/1?if_seq_no=1&if_primary_term=0",
    VALIDATION,
    PARTLY_SET,
    None
)]
#[case::term_alone("PUT", "_doc/1?if_primary_term=1", VALIDATION, TERM_ALONE, None)]
#[case::negative_seq_no(
    "PUT",
    "_doc/1?if_seq_no=-1&if_primary_term=1",
    ILLEGAL,
    "sequence numbers must be non negative. got [-1].",
    None
)]
#[case::negative_term(
    "PUT",
    "_doc/1?if_seq_no=1&if_primary_term=-1",
    ILLEGAL,
    "primary term must be non negative. got [-1]",
    None
)]
#[case::word(
    "PUT",
    "_doc/1?if_seq_no=a&if_primary_term=1",
    ILLEGAL,
    "Failed to parse long parameter [if_seq_no] with value [a]",
    Some("For input string: \"a\"")
)]
#[case::term_word(
    "PUT",
    "_doc/1?if_seq_no=1&if_primary_term=",
    ILLEGAL,
    "Failed to parse long parameter [if_primary_term] with value []",
    Some("For input string: \"\"")
)]
#[case::create(
    "PUT",
    "_create/2?if_seq_no=1&if_primary_term=1",
    VALIDATION,
    NOT_FOR_CREATE,
    None
)]
#[case::generated_id(
    "POST",
    "_doc?if_seq_no=1&if_primary_term=1",
    VALIDATION,
    NOT_FOR_CREATE,
    None
)]
#[case::delete_no_term("DELETE", "_doc/1?if_seq_no=1", VALIDATION, PARTLY_SET, None)]
#[case::update_no_term("POST", "_update/1?if_seq_no=1", VALIDATION, PARTLY_SET, None)]
#[case::update_with_retries(
    "POST",
    "_update/1?if_seq_no=1&if_primary_term=1&retry_on_conflict=3",
    VALIDATION,
    "Validation Failed: 1: compare and write operations can not be retried;",
    None
)]
#[case::retries_word(
    "POST",
    "_update/1?retry_on_conflict=a",
    ILLEGAL,
    "Failed to parse int parameter [retry_on_conflict] with value [a]",
    Some("For input string: \"a\"")
)]
#[case::retries_of_an_index_request(
    "PUT",
    "_doc/1?retry_on_conflict=1",
    ILLEGAL,
    "request [/{index}/_doc/1] contains unrecognized parameter: [retry_on_conflict]",
    None
)]
#[tokio::test]
async fn a_bad_condition_is_refused(
    #[case] method: &str,
    #[case] path: &str,
    #[case] kind: &str,
    #[case] reason: &str,
    #[case] caused_by: Option<&str>,
) {
    let (name, _) = index_with_a_rewritten_document().await;
    let doc = (method != "DELETE").then_some(r#"{"doc":{"n":5}}"#);

    let answer = call(method, &format!("/{name}/{path}"), doc).await;
    delete_index_quietly(&name).await;

    let mut error = json!({"type": kind, "reason": reason.replace("{index}", &name)});
    if let Some(cause) = caused_by {
        error["caused_by"] = json!({"type": "number_format_exception", "reason": cause});
    }
    assert_eq!(answer, (StatusCode::BAD_REQUEST, body(error, 400)));
}

/// OpenSearch takes the condition in an update's body too, where it wins over the URL's.
#[rstest]
#[case::upsert(
    json!({"doc": {"n": 5}, "upsert": {"n": 6}}), VALIDATION,
    "Validation Failed: 1: upsert requests don't support `if_seq_no` and `if_primary_term`;", None
)]
#[case::doc_as_upsert(
    json!({"doc": {"n": 5}, "doc_as_upsert": true}), VALIDATION,
    "Validation Failed: 1: compare and write operations can not be used with upsert;", None
)]
#[case::upsert_without_doc(
    json!({"upsert": {"n": 6}}), VALIDATION,
    "Validation Failed: 1: upsert requests don't support `if_seq_no` and `if_primary_term`;2: script or doc is missing;",
    None
)]
#[case::negative(
    json!({"doc": {"n": 5}, "if_seq_no": -1}), "x_content_parse_exception",
    "[1:28] [UpdateRequest] failed to parse field [if_seq_no]", Some("sequence numbers must be non negative. got [-1].")
)]
#[case::word(
    json!({"doc": {"n": 5}, "if_seq_no": "x"}), "x_content_parse_exception",
    "[1:28] [UpdateRequest] failed to parse field [if_seq_no]", Some("For input string: \"x\"")
)]
#[case::object(
    json!({"doc": {"n": 5}, "if_seq_no": {}}), "x_content_parse_exception",
    "[1:28] [UpdateRequest] if_seq_no doesn't support values of type: START_OBJECT", None
)]
#[tokio::test]
async fn a_conditional_updates_body_is_checked(
    #[case] update: Value,
    #[case] kind: &str,
    #[case] reason: &str,
    #[case] caused_by: Option<&str>,
) {
    let (name, _) = index_with_a_rewritten_document().await;
    let path = format!("/{name}/_update/1?if_seq_no=1&if_primary_term=1");

    let answer = call("POST", &path, Some(&update.to_string())).await;
    delete_index_quietly(&name).await;

    let mut error = json!({"type": kind, "reason": reason});
    if let Some(cause) = caused_by {
        error["caused_by"] = json!({"type": ILLEGAL, "reason": cause});
    }
    assert_eq!(answer, (StatusCode::BAD_REQUEST, body(error, 400)));
}

#[tokio::test]
async fn the_condition_in_an_updates_body_wins_over_the_url() {
    let (name, uuid) = index_with_a_rewritten_document().await;
    let path = format!("/{name}/_update/1?if_seq_no=1&if_primary_term=1");

    let answer = call("POST", &path, Some(r#"{"doc":{"n":5},"if_seq_no":0}"#)).await;
    delete_index_quietly(&name).await;

    let reason = "[1]: version conflict, required seqNo [0], primary term [1]. current document has seqNo [1] and \
                  primary term [1]";
    let expected = body(conflict(&name, &uuid, reason), 409);
    assert_eq!(answer, (StatusCode::CONFLICT, expected));
}

#[tokio::test]
async fn each_bulk_action_has_its_own_condition() {
    let (name, uuid) = index_with_a_rewritten_document().await;
    let bulk = concat!(
        r#"{"index":{"_id":"1","if_seq_no":0,"if_primary_term":1}}"#,
        "\n",
        r#"{"n":5}"#,
        "\n",
        r#"{"index":{"_id":"1","if_seq_no":"1","if_primary_term":"1"}}"#,
        "\n",
        r#"{"n":6}"#,
        "\n",
        r#"{"update":{"_id":"1","if_seq_no":1,"if_primary_term":1}}"#,
        "\n",
        r#"{"doc":{"n":7}}"#,
        "\n",
        r#"{"update":{"_id":"1","if_seq_no":2,"if_primary_term":1}}"#,
        "\n",
        r#"{"doc":{"n":8}}"#,
        "\n",
        r#"{"update":{"_id":"none","if_seq_no":2,"if_primary_term":1}}"#,
        "\n",
        r#"{"doc":{"n":8}}"#,
        "\n",
        r#"{"delete":{"_id":"1","if_seq_no":1,"if_primary_term":1}}"#,
        "\n",
        r#"{"delete":{"_id":"none","if_seq_no":1,"if_primary_term":1}}"#,
        "\n",
        r#"{"delete":{"_id":"1","if_seq_no":3,"if_primary_term":1}}"#,
        "\n",
    );

    let answer = ok("POST", &format!("/{name}/_bulk"), Some(bulk)).await;
    delete_index_quietly(&name).await;

    let stale = |required: u64, current: u64| {
        let reason = format!(
            "[1]: version conflict, required seqNo [{required}], primary term [1]. current document has seqNo \
             [{current}] and primary term [1]"
        );
        (409, conflict(&name, &uuid, &reason))
    };
    let none =
        "[none]: version conflict, required seqNo [1], primary term [1]. but no document was found";
    let expected = [
        stale(0, 1),
        (200, Value::Null),
        stale(1, 2),
        (200, Value::Null),
        (
            404,
            json!({
                "type": "document_missing_exception", "reason": "[none]: document missing",
                "index": name, "shard": "0", "index_uuid": uuid,
            }),
        ),
        stale(1, 3),
        (409, conflict(&name, &uuid, none)),
        (200, Value::Null),
    ];
    let items = answer["items"].as_array().unwrap();
    assert_eq!(items.len(), expected.len(), "{answer}");
    for (item, (status, error)) in items.iter().zip(&expected) {
        let result = item.as_object().unwrap().values().next().unwrap();
        assert_eq!(
            (&result["status"], &result["error"]),
            (&json!(status), error)
        );
    }
}

#[rstest]
#[case::no_term(
    r#"{"index":{"_id":"1","if_seq_no":1}}"#,
    r#"{"n":5}"#,
    VALIDATION,
    PARTLY_SET
)]
#[case::term_alone(
    r#"{"index":{"_id":"1","if_primary_term":1}}"#,
    r#"{"n":5}"#,
    VALIDATION,
    TERM_ALONE
)]
#[case::create(
    r#"{"create":{"_id":"1","if_seq_no":1,"if_primary_term":1}}"#,
    r#"{"n":5}"#,
    VALIDATION,
    NOT_FOR_CREATE
)]
#[case::negative(
    r#"{"index":{"_id":"1","if_seq_no":-1,"if_primary_term":1}}"#,
    r#"{"n":5}"#,
    ILLEGAL,
    "sequence numbers must be non negative. got [-1]."
)]
#[case::word(
    r#"{"index":{"_id":"1","if_seq_no":"x","if_primary_term":1}}"#,
    r#"{"n":5}"#,
    ILLEGAL,
    "For input string: \"x\""
)]
#[case::update_with_retries(
    r#"{"update":{"_id":"1","if_seq_no":1,"if_primary_term":1,"retry_on_conflict":3}}"#,
    r#"{"doc":{"n":5}}"#,
    VALIDATION,
    "Validation Failed: 1: compare and write operations can not be retried;"
)]
#[case::update_upsert(
    r#"{"update":{"_id":"1","if_seq_no":1,"if_primary_term":1}}"#,
    r#"{"doc":{"n":5},"doc_as_upsert":true}"#,
    VALIDATION,
    "Validation Failed: 1: compare and write operations can not be used with upsert;"
)]
#[tokio::test]
async fn a_bad_condition_refuses_the_whole_bulk(
    #[case] action: &str,
    #[case] source: &str,
    #[case] kind: &str,
    #[case] reason: &str,
) {
    let (name, _) = index_with_a_rewritten_document().await;
    let bulk = format!("{action}\n{source}\n");

    let answer = call("POST", &format!("/{name}/_bulk"), Some(&bulk)).await;
    let seq_no = ok("GET", &format!("/{name}/_doc/1"), None).await["_seq_no"].clone();
    delete_index_quietly(&name).await;

    let expected = body(json!({"type": kind, "reason": reason}), 400);
    assert_eq!(answer, (StatusCode::BAD_REQUEST, expected));
    assert_eq!(seq_no, 1);
}

/// With enough retries every parallel update of one document lands; without, each either lands or is a 409. A
/// server that runs a document's updates one after the other, as Edgewit does, has no conflicts to answer.
#[rstest]
#[case::url_with_retries("20", false, true)]
#[case::bulk_with_retries("20", true, true)]
#[case::url_without_retries("0", false, false)]
#[tokio::test]
async fn parallel_updates_of_one_document_lose_nothing(
    #[case] retries: &str,
    #[case] in_bulk: bool,
    #[case] all_land: bool,
) {
    let (name, _) = index_with_a_rewritten_document().await;
    let mut updates = tokio::task::JoinSet::new();
    for n in 0..20 {
        let doc = json!({"doc": {format!("f{n}"): n}});
        let (path, body) = if in_bulk {
            let action = json!({"update": {"_id": "1", "retry_on_conflict": retries}});
            (format!("/{name}/_bulk"), format!("{action}\n{doc}\n"))
        } else {
            let path = format!("/{name}/_update/1?retry_on_conflict={retries}");
            (path, doc.to_string())
        };
        updates.spawn(async move {
            let (status, answer) = call("POST", &path, Some(&body)).await;
            let status = answer["items"][0]["update"]["status"]
                .as_u64()
                .unwrap_or(status.as_u16().into());
            (n, status)
        });
    }

    let answers = updates.join_all().await;
    let stored = ok("GET", &format!("/{name}/_doc/1"), None).await["_source"].clone();
    delete_index_quietly(&name).await;

    for (n, status) in answers {
        assert!(
            status == 200 || (status == 409 && !all_land),
            "update {n}: {status}"
        );
        let kept = stored.get(format!("f{n}")).is_some();
        assert_eq!(kept, status == 200, "update {n}: {status}, {stored}");
    }
}
