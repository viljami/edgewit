//! `POST /{index}/_delete_by_query`, as OpenSearch 3.10.1 answers it.
//! <https://docs.opensearch.org/3.10/api-reference/document-apis/delete-by-query/>

use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::{
    call::{call, ok, refused},
    index::{delete_index_quietly, put_index, unique_name},
};

/// An index with documents 1 to 5: `s` is `a` for 1 to 3 and `b` for 4 and 5, `x` is the id.
pub(crate) async fn index_with_documents(prefix: &str) -> String {
    let name = unique_name(prefix);
    let body = json!({
        "settings": {"number_of_replicas": 0},
        "mappings": {"properties": {"x": {"type": "long"}, "s": {"type": "keyword"}}},
    });
    assert_eq!(put_index(&name, Some(&body)).await.status(), StatusCode::OK);
    let bulk = (1..=5)
        .map(|x| {
            let s = if x <= 3 { "a" } else { "b" };
            let action = json!({"index": {"_id": x.to_string()}});
            format!("{action}\n{}\n", json!({"x": x, "s": s}))
        })
        .collect::<Vec<_>>()
        .concat();
    let (status, body) = call("POST", &format!("/{name}/_bulk?refresh=true"), Some(&bulk)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    name
}

/// The counters of a by query or reindex answer, without `took`.
pub(crate) fn counters(answer: &Value) -> Value {
    let mut answer = answer.clone();
    assert!(answer["took"].is_u64(), "{answer}");
    answer.as_object_mut().unwrap().remove("took");
    answer
}

fn deleted(total: u64, batches: u64) -> Value {
    json!({
        "timed_out": false, "total": total, "deleted": total, "batches": batches, "version_conflicts": 0,
        "noops": 0, "retries": {"bulk": 0, "search": 0}, "throttled_millis": 0, "requests_per_second": -1.0,
        "throttled_until_millis": 0, "failures": [],
    })
}

pub(crate) async fn ids(index: &str) -> Vec<String> {
    let found = ok(
        "POST",
        &format!("/{index}/_search"),
        Some(r#"{"sort":[{"x":"asc"}]}"#),
    )
    .await;
    found["hits"]["hits"]
        .as_array()
        .unwrap()
        .iter()
        .map(|hit| hit["_id"].as_str().unwrap().to_owned())
        .collect()
}

#[tokio::test]
async fn delete_by_query_deletes_what_the_query_matches() {
    let index = index_with_documents("dbq").await;

    let by_term = ok(
        "POST",
        &format!("/{index}/_delete_by_query?refresh=true"),
        Some(r#"{"query":{"term":{"s":"a"}}}"#),
    )
    .await;
    let after_term = ids(&index).await;
    let none = ok(
        "POST",
        &format!("/{index}/_delete_by_query"),
        Some(r#"{"query":{"term":{"s":"a"}}}"#),
    )
    .await;
    let limited = ok(
        "POST",
        &format!("/{index}/_delete_by_query?refresh=true&conflicts=proceed&slices=auto"),
        Some(r#"{"max_docs":1,"query":{"range":{"x":{"gte":4}}}}"#),
    )
    .await;
    let after_limited = ids(&index).await;
    let gone = call("GET", &format!("/{index}/_doc/1"), None).await;

    delete_index_quietly(&index).await;
    assert_eq!(counters(&by_term), deleted(3, 1));
    assert_eq!(after_term, ["4", "5"]);
    assert_eq!(counters(&none), deleted(0, 0));
    assert_eq!(counters(&limited), deleted(1, 1));
    assert_eq!(after_limited.len(), 1, "{after_limited:?}");
    assert_eq!(gone.0, StatusCode::NOT_FOUND, "{}", gone.1);
}

#[tokio::test]
async fn delete_by_query_goes_through_aliases_and_lists() {
    let index = index_with_documents("dbq-alias").await;
    let other = index_with_documents("dbq-other").await;
    let alias = format!("{index}-only-b");
    ok(
        "PUT",
        &format!("/{index}/_alias/{alias}"),
        Some(r#"{"filter":{"term":{"s":"b"}}}"#),
    )
    .await;

    let through_alias = ok(
        "POST",
        &format!("/{alias}/_delete_by_query?refresh=true"),
        Some(r#"{"query":{"match_all":{}}}"#),
    )
    .await;
    let left = ids(&index).await;
    let both = ok(
        "POST",
        &format!("/{index},{other}/_delete_by_query?refresh=true"),
        Some(r#"{"query":{"range":{"x":{"lte":2}}}}"#),
    )
    .await;
    let left_other = ids(&other).await;

    delete_index_quietly(&index).await;
    delete_index_quietly(&other).await;
    assert_eq!(counters(&through_alias), deleted(2, 1));
    assert_eq!(left, ["1", "2", "3"]);
    assert_eq!(counters(&both)["deleted"], 4, "{both}");
    assert_eq!(left_other, ["3", "4", "5"]);
}

#[tokio::test]
async fn delete_by_query_refuses_what_opensearch_refuses() {
    let index = index_with_documents("dbq-refused").await;
    let path = format!("/{index}/_delete_by_query");
    let all = Some(r#"{"query":{"match_all":{}}}"#);
    let missing = unique_name("dbq-missing");

    let cases = [
        (
            refused("POST", &path, None).await,
            (
                400,
                "action_request_validation_exception",
                "Validation Failed: 1: query is missing;".to_owned(),
            ),
        ),
        (
            refused("POST", &path, Some("{}")).await,
            (
                400,
                "action_request_validation_exception",
                "Validation Failed: 1: query is missing;".to_owned(),
            ),
        ),
        (
            refused("POST", &path, Some(r#"{"query":{"nope":{}}}"#)).await,
            (400, "parsing_exception", "unknown query [nope]".to_owned()),
        ),
        (
            refused(
                "POST",
                &path,
                Some(r#"{"max_docs":0,"query":{"match_all":{}}}"#),
            )
            .await,
            (
                400,
                "illegal_argument_exception",
                "[max_docs] should be >= [slices]".to_owned(),
            ),
        ),
        (
            refused("POST", &format!("{path}?conflicts=x"), all).await,
            (
                400,
                "illegal_argument_exception",
                "conflicts may only be \"proceed\" or \"abort\" but was [x]".to_owned(),
            ),
        ),
        (
            refused("POST", &format!("{path}?bogus=1"), all).await,
            (
                400,
                "illegal_argument_exception",
                format!("request [{path}] contains unrecognized parameter: [bogus]"),
            ),
        ),
        (
            refused("POST", &format!("/{missing}/_delete_by_query"), all).await,
            (
                404,
                "index_not_found_exception",
                format!("no such index [{missing}]"),
            ),
        ),
        (
            refused("POST", &path, Some(r#"{"query":{"term":{"x":"zz"}}}"#)).await,
            (
                400,
                "search_phase_execution_exception",
                "all shards failed".to_owned(),
            ),
        ),
    ];
    let count = ok("GET", &format!("/{index}/_count"), None).await;

    delete_index_quietly(&index).await;
    for (got, (code, kind, reason)) in cases {
        assert_eq!(got, (code, kind.to_owned(), reason));
    }
    assert_eq!(count["count"], 5, "nothing was deleted: {count}");
}
