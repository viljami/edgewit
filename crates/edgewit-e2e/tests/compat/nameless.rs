//! Requests in a form that few clients use: `_open` and `_close` without an index, `_flush/synced` and `_setting`.
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/>

use reqwest::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, put_index, unique_name},
    ism_listed::told,
};

#[rstest]
#[case::open("/_open", "Validation Failed: 1: index is missing;")]
#[case::close("/_close", "Validation Failed: 1: index is missing;")]
#[case::unknown_parameter(
    "/_close?nope=1",
    "request [/_close] contains unrecognized parameter: [nope]"
)]
#[tokio::test]
async fn a_request_that_opens_or_closes_no_index_is_refused(
    #[case] path: &str,
    #[case] reason: &str,
) {
    let (status, answer) = call("POST", path, None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(told(&answer["error"])["reason"], reason);
}

/// An index of two shards without copies.
async fn index(name: &str) -> String {
    let index = unique_name(name);
    let body = json!({"settings": {"number_of_shards": 2, "number_of_replicas": 0}});
    put_index(&index, Some(&body)).await;
    index
}

#[rstest]
#[tokio::test]
async fn a_synced_flush_counts_the_copies(#[values("GET", "POST")] method: &str) {
    let index = index("synced-flush").await;
    let answer = ok(method, &format!("/{index}/_flush/synced"), None).await;
    let counts = json!({"total": 2, "successful": 2, "failed": 0});
    assert_eq!(answer["_shards"], counts, "{answer}");
    let (status, answer) = call(method, &format!("/{index}/_flush/synced?force=true"), None).await;
    let reason =
        format!("request [/{index}/_flush/synced] contains unrecognized parameter: [force]");
    let refused = (status, &told(&answer["error"])["reason"]);
    assert_eq!(refused, (StatusCode::BAD_REQUEST, &json!(reason)));
    delete_index_quietly(&index).await;
}

#[tokio::test]
async fn a_setting_is_read_by_name_in_the_singular() {
    let index = index("setting").await;
    let name = "index.number_of_shards";
    let one: Value = ok("GET", &format!("/{index}/_setting/{name}"), None).await;
    let expected = json!({"settings": {"index": {"number_of_shards": "2"}}});
    assert_eq!(one[&index], expected, "{one}");
    assert_eq!(
        one,
        ok("GET", &format!("/{index}/_settings/{name}"), None).await
    );
    delete_index_quietly(&index).await;
}
