//! Scroll: `?scroll=` on `_search`, `/_search/scroll` for the next page and `DELETE /_search/scroll`.
//! <https://docs.opensearch.org/3.10/api-reference/search-apis/scroll/>

use reqwest::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::{call, ok, refused},
    index::{delete_index_quietly, put_index, unique_name},
};

/// A fresh index on `shards` shards holding documents `1` to `count`, each with `n` its number, refreshed.
async fn numbered(prefix: &str, shards: u32, count: u32) -> String {
    let name = unique_name(prefix);
    let body = json!({
        "settings": {"number_of_shards": shards, "number_of_replicas": 0},
        "mappings": {"properties": {"n": {"type": "long"}, "t": {"type": "text"}}},
    });
    assert_eq!(put_index(&name, Some(&body)).await.status(), StatusCode::OK);
    for n in 1..=count {
        let source = json!({"n": n, "t": format!("word {n}")}).to_string();
        let (status, answer) = call("PUT", &format!("/{name}/_doc/{n}"), Some(&source)).await;
        assert_eq!(status, StatusCode::CREATED, "{answer}");
    }
    ok("POST", &format!("/{name}/_refresh"), None).await;
    name
}

fn ids(page: &Value) -> Vec<String> {
    page["hits"]["hits"]
        .as_array()
        .expect("hits")
        .iter()
        .map(|hit| hit["_id"].as_str().expect("_id").to_owned())
        .collect()
}

fn next(id: &Value) -> String {
    json!({"scroll": "1m", "scroll_id": id}).to_string()
}

#[tokio::test]
async fn a_scroll_pages_through_every_hit_in_sort_order_then_is_freed() {
    let name = numbered("scroll-pages", 2, 7).await;
    let search = json!({"size": 3, "sort": [{"n": "asc"}]}).to_string();

    let first = ok("POST", &format!("/{name}/_search?scroll=1m"), Some(&search)).await;
    let id = first["_scroll_id"].clone();
    let second = ok("POST", "/_search/scroll", Some(&next(&id))).await;
    let third = ok("POST", "/_search/scroll", Some(&next(&id))).await;
    let last = ok("POST", "/_search/scroll", Some(&next(&id))).await;
    let cleared = ok(
        "DELETE",
        "/_search/scroll",
        Some(&json!({"scroll_id": [id]}).to_string()),
    )
    .await;
    let (status, gone) = call("POST", "/_search/scroll", Some(&next(&id))).await;

    delete_index_quietly(&name).await;
    assert!(id.is_string(), "{first}");
    assert_eq!(ids(&first), ["1", "2", "3"], "{first}");
    assert_eq!(
        first["hits"]["total"],
        json!({"value": 7, "relation": "eq"})
    );
    assert_eq!(first["hits"]["hits"][0]["sort"], json!([1]), "{first}");
    assert_eq!(ids(&second), ["4", "5", "6"], "{second}");
    assert_eq!(second["hits"]["hits"][2]["sort"], json!([6]), "{second}");
    assert_eq!(ids(&third), ["7"], "{third}");
    assert_eq!(ids(&last), Vec::<String>::new(), "{last}");
    assert_eq!(last["_scroll_id"], id);
    assert_eq!(cleared, json!({"succeeded": true, "num_freed": 2}));
    assert_eq!(status, StatusCode::NOT_FOUND, "{gone}");
    assert_eq!(gone["error"]["type"], "search_phase_execution_exception");
    assert_eq!(gone["error"]["reason"], "all shards failed");
    assert_eq!(
        gone["error"]["root_cause"][0]["type"],
        "search_context_missing_exception"
    );
    let reason = gone["error"]["root_cause"][0]["reason"]
        .as_str()
        .unwrap_or_default();
    assert!(
        reason.starts_with("No search context found for id ["),
        "{gone}"
    );
}

/// A scroll reads every hit, so its total is exact past the 10,000 where a search stops counting.
#[rstest]
#[case::by_default("{}")]
#[case::asked_for(r#"{"track_total_hits":true}"#)]
#[tokio::test]
async fn a_scroll_counts_every_hit(#[case] body: &str) {
    let name = numbered("scroll-total", 1, 0).await;
    let lines = "{\"index\":{}}\n{\"n\":1}\n".repeat(10_050);
    ok("POST", &format!("/{name}/_bulk?refresh=true"), Some(&lines)).await;

    let first = ok("POST", &format!("/{name}/_search?scroll=1m"), Some(body)).await;
    let second = ok("POST", "/_search/scroll", Some(&next(&first["_scroll_id"]))).await;

    delete_index_quietly(&name).await;
    let total = json!({"value": 10_050, "relation": "eq"});
    assert_eq!(first["hits"]["total"], total);
    assert_eq!(second["hits"]["total"], total);
}

#[tokio::test]
async fn a_scroll_without_a_sort_pages_by_score_and_shows_no_sort() {
    let name = numbered("scroll-score", 1, 3).await;
    let search = json!({"size": 2, "query": {"match": {"t": "word"}}, "aggs": {"m": {"max": {"field": "n"}}}});

    let first = ok(
        "POST",
        &format!("/{name}/_search?scroll=1m"),
        Some(&search.to_string()),
    )
    .await;
    let second = ok("POST", "/_search/scroll", Some(&next(&first["_scroll_id"]))).await;
    ok(
        "DELETE",
        "/_search/scroll",
        Some(&json!({"scroll_id": first["_scroll_id"]}).to_string()),
    )
    .await;

    delete_index_quietly(&name).await;
    assert_eq!(first["aggregations"], json!({"m": {"value": 3.0}}));
    assert!(second.get("aggregations").is_none(), "{second}");
    let mut seen = ids(&first);
    seen.extend(ids(&second));
    seen.sort();
    assert_eq!(seen, ["1", "2", "3"]);
    for hit in first["hits"]["hits"].as_array().expect("hits") {
        assert!(hit.get("sort").is_none(), "{hit}");
        assert!(hit["_score"].is_number(), "{hit}");
    }
}

#[tokio::test]
async fn a_scroll_reads_the_index_as_it_was_when_it_opened() {
    let name = numbered("scroll-snapshot", 1, 2).await;
    let search = json!({"size": 1, "sort": ["n"]}).to_string();

    let first = ok("POST", &format!("/{name}/_search?scroll=1m"), Some(&search)).await;
    let (status, answer) = call(
        "PUT",
        &format!("/{name}/_doc/3?refresh=true"),
        Some(r#"{"n":3}"#),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{answer}");
    let second = ok("POST", "/_search/scroll", Some(&next(&first["_scroll_id"]))).await;
    let third = ok("POST", "/_search/scroll", Some(&next(&first["_scroll_id"]))).await;
    ok(
        "DELETE",
        "/_search/scroll",
        Some(&json!({"scroll_id": first["_scroll_id"]}).to_string()),
    )
    .await;

    delete_index_quietly(&name).await;
    assert_eq!(second["hits"]["total"]["value"], 2, "{second}");
    assert_eq!(ids(&second), ["2"]);
    assert_eq!(ids(&third), Vec::<String>::new(), "{third}");
}

#[tokio::test]
async fn a_next_page_takes_its_id_from_the_url_and_without_a_keep_alive_has_no_id() {
    let name = numbered("scroll-no-keep", 2, 3).await;
    let search = json!({"size": 1, "sort": ["n"]}).to_string();

    let first = ok("POST", &format!("/{name}/_search?scroll=1m"), Some(&search)).await;
    let id = first["_scroll_id"].as_str().unwrap_or_default().to_owned();
    let by_url = ok(
        "GET",
        &format!("/_search/scroll?scroll=1m&scroll_id={id}"),
        None,
    )
    .await;
    let body = json!({"scroll_id": id}).to_string();
    let without_keep_alive = ok("POST", "/_search/scroll", Some(&body)).await;
    ok("DELETE", "/_search/scroll", Some(&body)).await;

    delete_index_quietly(&name).await;
    assert_eq!(ids(&by_url), ["2"], "{by_url}");
    assert_eq!(by_url["_scroll_id"], json!(id));
    assert_eq!(ids(&without_keep_alive), ["3"], "{without_keep_alive}");
    assert!(
        without_keep_alive.get("_scroll_id").is_none(),
        "{without_keep_alive}"
    );
}

#[rstest]
#[case::from(
    "POST",
    "?scroll=1m",
    r#"{"from":1}"#,
    400,
    "action_request_validation_exception",
    "Validation Failed: 1: using [from] is not allowed in a scroll context;"
)]
#[case::size_zero(
    "POST",
    "?scroll=1m",
    r#"{"size":0}"#,
    400,
    "action_request_validation_exception",
    "Validation Failed: 1: [size] cannot be [0] in a scroll context;"
)]
#[case::no_total(
    "POST",
    "?scroll=1m",
    r#"{"track_total_hits":false}"#,
    400,
    "action_request_validation_exception",
    "Validation Failed: 1: disabling [track_total_hits] is not allowed in a scroll context;"
)]
#[case::counted_up_to(
    "POST",
    "?scroll=1m",
    r#"{"track_total_hits":5}"#,
    400,
    "action_request_validation_exception",
    "Validation Failed: 1: disabling [track_total_hits] is not allowed in a scroll context;"
)]
#[case::no_total_in_the_url(
    "POST",
    "?scroll=1m&track_total_hits=false",
    "{}",
    400,
    "action_request_validation_exception",
    "Validation Failed: 1: disabling [track_total_hits] is not allowed in a scroll context;"
)]
#[case::search_after(
    "POST",
    "?scroll=1m",
    r#"{"sort":["n"],"search_after":[1]}"#,
    500,
    "search_phase_execution_exception",
    "all shards failed"
)]
#[case::keep_alive_too_long(
    "POST",
    "?scroll=2d",
    "{}",
    400,
    "search_phase_execution_exception",
    "all shards failed"
)]
#[case::keep_alive_not_a_time(
    "POST",
    "?scroll=abc",
    "{}",
    400,
    "illegal_argument_exception",
    "failed to parse setting [scroll] with value [abc] as a time value: unit is missing or unrecognized"
)]
#[tokio::test]
async fn a_scroll_refuses_what_opensearch_refuses(
    #[case] method: &str,
    #[case] query: &str,
    #[case] body: &str,
    #[case] status: u16,
    #[case] kind: &str,
    #[case] reason: &str,
) {
    let name = numbered("scroll-refused", 1, 1).await;

    let answer = refused(method, &format!("/{name}/_search{query}"), Some(body)).await;

    delete_index_quietly(&name).await;
    assert_eq!(answer, (status, kind.to_owned(), reason.to_owned()));
}

#[rstest]
#[case::no_id(
    "POST",
    "/_search/scroll",
    "{}",
    "action_request_validation_exception",
    "Validation Failed: 1: scrollId is missing;"
)]
#[case::bad_id(
    "POST",
    "/_search/scroll",
    r#"{"scroll_id":"garbage"}"#,
    "illegal_argument_exception",
    "Cannot parse scroll id"
)]
#[case::clear_none(
    "DELETE",
    "/_search/scroll",
    "",
    "action_request_validation_exception",
    "Validation Failed: 1: no scroll ids specified;"
)]
#[case::clear_bad(
    "DELETE",
    "/_search/scroll",
    r#"{"scroll_id":"garbage"}"#,
    "illegal_argument_exception",
    "Cannot parse scroll id"
)]
#[tokio::test]
async fn a_scroll_id_that_is_missing_or_malformed_is_refused(
    #[case] method: &str,
    #[case] path: &str,
    #[case] body: &str,
    #[case] kind: &str,
    #[case] reason: &str,
) {
    let body = (!body.is_empty()).then_some(body);

    let answer = refused(method, path, body).await;

    assert_eq!(answer, (400, kind.to_owned(), reason.to_owned()));
}
