//! `POST /_plugins/_refresh_search_analyzers/{index}`: which analyzers read their files again. That they see a changed file is
//! tested on Edgewit alone, because a test cannot write to OpenSearch's configuration.
//! <https://docs.opensearch.org/3.10/im-plugin/refresh-analyzer/>

use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::{call, ok, refused},
    index::{delete_index_quietly, put_index, unique_name},
};

const PATH: &str = "/_plugins/_refresh_search_analyzers";

/// The answer to a refresh of `expr`, its lists in order.
async fn refreshed(expr: &str) -> Value {
    let mut answer = ok("POST", &format!("{PATH}/{expr}"), None).await;
    let details = answer["successful_refresh_details"].as_array_mut().unwrap();
    details.sort_by_key(|detail| detail["index"].to_string());
    for detail in details {
        let names = detail["refreshed_analyzers"].as_array_mut().unwrap();
        names.sort_by_key(Value::to_string);
    }
    answer
}

#[tokio::test]
async fn updateable_analyzers_are_refreshed() {
    let prefix = unique_name("refreshed");
    let (with, without) = (format!("{prefix}-a"), format!("{prefix}-b"));
    let filter = |updateable: bool| json!({"type": "synonym", "synonyms": ["car, auto"], "updateable": updateable});
    let analyzer = |filters: &[&str]| json!({"tokenizer": "standard", "filter": filters});
    let analysis = json!({
        "filter": {"later": filter(true), "once": filter(false)},
        "analyzer": {
            "one": analyzer(&["lowercase", "later"]),
            "two": analyzer(&["later", "once"]),
            "three": analyzer(&["once"]),
        },
    });
    let settings = json!({"number_of_shards": 2, "number_of_replicas": 1, "analysis": analysis});
    put_index(&with, Some(&json!({"settings": settings}))).await;
    put_index(
        &without,
        Some(&json!({"settings": {"number_of_replicas": 0}})),
    )
    .await;

    let expected = json!({
        "_shards": {"total": 5, "successful": 3, "failed": 0},
        "successful_refresh_details": [
            {"index": with, "refreshed_analyzers": ["one", "two"]},
            {"index": without, "refreshed_analyzers": []},
        ],
    });
    assert_eq!(refreshed(&format!("{prefix}*")).await, expected);

    ok("POST", &format!("/{without}/_close"), None).await;
    let answer = refreshed(&format!("{prefix}*")).await;
    let expected = json!({"total": 4, "successful": 2, "failed": 0});
    assert_eq!(answer["_shards"], expected);
    let closed = refused("POST", &format!("{PATH}/{without}"), None).await;
    let expected = (
        400,
        "index_closed_exception".to_owned(),
        "closed".to_owned(),
    );
    assert_eq!(closed, expected);
    delete_index_quietly(&with).await;
    delete_index_quietly(&without).await;
}

#[rstest]
#[case::no_index("", 400, "illegal_argument_exception", "Missing indices")]
#[case::missing(
    "/nothing",
    404,
    "index_not_found_exception",
    "no such index [nothing]"
)]
#[case::parameter(
    "/nothing?expand_wildcards=all",
    400,
    "illegal_argument_exception",
    "request [/_plugins/_refresh_search_analyzers/nothing] contains unrecognized parameter: [expand_wildcards]"
)]
#[tokio::test]
async fn a_refresh_of_nothing_is_refused(
    #[case] path: &str,
    #[case] status: u16,
    #[case] kind: &str,
    #[case] reason: &str,
) {
    let expected = (status, kind.to_owned(), reason.to_owned());
    assert_eq!(
        refused("POST", &format!("{PATH}{path}"), None).await,
        expected
    );
}

#[tokio::test]
async fn a_refresh_is_a_post() {
    let (status, _) = call("GET", &format!("{PATH}/logs"), None).await;
    assert_eq!(status.as_u16(), 405);
}
