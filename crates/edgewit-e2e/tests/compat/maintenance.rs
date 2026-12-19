//! `_flush`, `_forcemerge` and `_cache/clear`.
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/flush/>

use reqwest::StatusCode;
use rstest::rstest;
use serde_json::json;

use crate::{
    call::{call, ok, refused},
    index::{delete_index_quietly, put_index, unique_name},
};

#[rstest]
#[case::flush("POST", "_flush")]
#[case::flush_get("GET", "_flush?force=true&wait_if_ongoing=true")]
#[case::force_merge("POST", "_forcemerge?max_num_segments=1")]
#[case::clear_cache("POST", "_cache/clear?query=true&fielddata=true&request=true")]
#[tokio::test]
async fn an_index_operation_answers_its_shards_and_keeps_the_documents(
    #[case] method: &str,
    #[case] operation: &str,
) {
    let name = unique_name("maintenance");
    let body = json!({
        "settings": {"number_of_shards": 2, "number_of_replicas": 0},
        "mappings": {"properties": {"a": {"type": "long"}}},
    });
    assert_eq!(put_index(&name, Some(&body)).await.status(), StatusCode::OK);
    for id in 1..=3 {
        let (status, answer) = call(
            "PUT",
            &format!("/{name}/_doc/{id}?refresh=true"),
            Some(r#"{"a":1}"#),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{answer}");
    }

    let answer = ok(method, &format!("/{name}/{operation}"), None).await;
    let count = ok("GET", &format!("/{name}/_count"), None).await;

    delete_index_quietly(&name).await;
    assert_eq!(
        answer,
        json!({"_shards": {"total": 2, "successful": 2, "failed": 0}})
    );
    assert_eq!(count["count"], 3, "{count}");
}

#[rstest]
#[case::missing_index(
    "POST",
    "/maintenance-no-such-index/_flush",
    404,
    "index_not_found_exception",
    "no such index [maintenance-no-such-index]"
)]
#[case::unknown_parameter(
    "POST",
    "/_flush?foo=1",
    400,
    "illegal_argument_exception",
    "request [/_flush] contains unrecognized parameter: [foo]"
)]
#[case::bad_segments(
    "POST",
    "/_forcemerge?max_num_segments=x",
    400,
    "illegal_argument_exception",
    "Failed to parse int parameter [max_num_segments] with value [x]"
)]
#[tokio::test]
async fn an_index_operation_refuses_what_opensearch_refuses(
    #[case] method: &str,
    #[case] path: &str,
    #[case] status: u16,
    #[case] kind: &str,
    #[case] reason: &str,
) {
    let answer = refused(method, path, None).await;

    assert_eq!(answer, (status, kind.to_owned(), reason.to_owned()));
}
