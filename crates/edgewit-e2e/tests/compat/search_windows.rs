//! The index settings that limit what one search may ask for.
//! <https://docs.opensearch.org/3.10/install-and-configure/configuring-opensearch/index-settings/>

use reqwest::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::call,
    index::{delete_index_quietly, put_index, unique_name},
};

/// An index with a document and low limits.
async fn index() -> String {
    let index = unique_name("windows");
    let body = json!({
        "settings": {
            "max_result_window": 20,
            "max_inner_result_window": 5,
            "max_docvalue_fields_search": 2,
            "max_slices_per_scroll": 3,
            "max_slices_per_pit": 4,
        },
        "mappings": {"properties": {
            "n": {"type": "integer"}, "o": {"type": "nested", "properties": {"x": {"type": "integer"}}},
        }},
    });
    let created = put_index(&index, Some(&body)).await;
    assert_eq!(created.status(), StatusCode::OK);
    let doc = Some(r#"{"n": 1, "o": [{"x": 1}]}"#);
    call("PUT", &format!("/{index}/_doc/1?refresh=true"), doc).await;
    index
}

fn rescored(window: u64) -> Value {
    json!({"rescore": {"window_size": window, "query": {"rescore_query": {"match_all": {}}}}})
}

fn inner(size: u64) -> Value {
    let hits = json!({"size": size});
    json!({"query": {"nested": {"path": "o", "query": {"match_all": {}}, "inner_hits": hits}}})
}

fn top(size: u64) -> Value {
    let hits = json!({"h": {"top_hits": {"size": size, "from": 1}}});
    json!({"aggs": {"n": {"terms": {"field": "n"}, "aggs": hits}}})
}

fn slice(max: u64) -> Value {
    json!({"slice": {"id": 0, "max": max}})
}

/// What fits the limit is answered, and one more is refused with the setting that says so.
#[rstest]
#[case::hits("", json!({"size": 20}), json!({"size": 20, "from": 1}))]
#[case::a_scroll("?scroll=1m", json!({"size": 20}), json!({"size": 21}))]
#[case::rescored("", rescored(20), rescored(21))]
#[case::inner_hits("", inner(5), inner(6))]
#[case::top_hits("", top(4), top(5))]
#[case::docvalue_fields("", json!({"docvalue_fields": ["n", "a"]}), json!({"docvalue_fields": ["n", "a", "b"]}))]
#[case::slices("?scroll=1m", slice(3), slice(4))]
#[tokio::test]
async fn a_search_stays_in_its_window(#[case] url: &str, #[case] fits: Value, #[case] more: Value) {
    let index = index().await;
    let path = format!("/{index}/_search{url}");

    let (fitting, answer) = call("POST", &path, Some(&fits.to_string())).await;
    let (status, refused) = call("POST", &path, Some(&more.to_string())).await;

    delete_index_quietly(&index).await;
    assert_eq!(fitting, StatusCode::OK, "{answer}");
    let root = &refused["error"]["root_cause"][0];
    insta::with_settings!({snapshot_suffix => std::thread::current().name().unwrap_or_default().rsplit("::").next().unwrap_or_default().to_owned()}, {
        insta::assert_json_snapshot!(json!([status.as_u16(), root["type"], root["reason"]]));
    });
}

/// The slices of a point in time have a limit of their own, and another status.
#[tokio::test]
async fn slices_of_a_point_in_time() {
    let index = index().await;
    let path = format!("/{index}/_search/point_in_time?keep_alive=1m");
    let (_, opened) = call("POST", &path, None).await;
    let mut statuses = Vec::new();
    for max in [4, 5] {
        let mut body = slice(max);
        body["pit"] = json!({"id": opened["pit_id"]});
        let (status, answer) = call("POST", "/_search", Some(&body.to_string())).await;
        statuses.push((status, answer["error"]["root_cause"][0]["reason"].clone()));
    }

    let id = json!({"pit_id": [opened["pit_id"]]}).to_string();
    call("DELETE", "/_search/point_in_time", Some(&id)).await;
    delete_index_quietly(&index).await;
    assert_eq!(statuses[0], (StatusCode::OK, Value::Null));
    assert_eq!(
        statuses[1],
        (
            StatusCode::TOO_MANY_REQUESTS,
            json!(
                "The number of slices [5] is too large. It must be less than [4]. This limit can be set by changing \
                 the [index.max_slices_per_pit] index level setting."
            )
        )
    );
}

/// `max_rescore_window` follows `max_result_window` until it is set.
#[tokio::test]
async fn a_limit_changes_on_an_open_index() {
    let index = index().await;
    let search = format!("/{index}/_search");
    let mut statuses = Vec::new();
    for (settings, body) in [
        (json!({}), rescored(20)),
        (json!({"max_rescore_window": 7}), rescored(8)),
        (json!({"max_rescore_window": null}), rescored(8)),
        (json!({"max_result_window": 30}), rescored(30)),
        (json!({"max_result_window": null}), json!({"size": 10_000})),
        (json!({"max_result_window": 0}), json!({"size": 10_001})),
    ] {
        let settings = json!({"index": settings}).to_string();
        let (set, _) = call("PUT", &format!("/{index}/_settings"), Some(&settings)).await;
        let (found, _) = call("POST", &search, Some(&body.to_string())).await;
        statuses.push((set.as_u16(), found.as_u16()));
    }

    delete_index_quietly(&index).await;
    // OpenSearch refuses an empty change of settings.
    assert_eq!(
        statuses,
        [
            (400, 200),
            (200, 400),
            (200, 200),
            (200, 200),
            (200, 200),
            (400, 400)
        ]
    );
}
