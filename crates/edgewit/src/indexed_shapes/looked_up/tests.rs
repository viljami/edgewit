//! How the values of a `terms` query are read, and how many documents may have them.

use axum::{
    Json, Router,
    body::Bytes,
    extract::{Path, RawQuery},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use axum_test::TestServer;
use rstest::rstest;
use serde_json::{Value, json};

use crate::indexed_shapes::layer;

/// An index's name is how many documents it has, and `_` and its window when it has one of its own. Each search of it
/// gives one hit, whose value tells how it was asked for.
fn server() -> TestServer {
    let search = async |Path(index): Path<String>,
                        RawQuery(url): RawQuery,
                        headers: HeaderMap,
                        body: Bytes|
           -> Response {
        if !headers.contains_key("x-caller") {
            return (StatusCode::UNAUTHORIZED, "who?").into_response();
        }
        let refused = |kind: &str, reason: String| {
            let cause = json!({"type": kind, "reason": reason});
            let error = json!({"type": "all", "reason": "all", "root_cause": [cause]});
            (StatusCode::BAD_REQUEST, Json(json!({"error": error}))).into_response()
        };
        let asked: Value = serde_json::from_slice(&body).unwrap();
        let (size, query) = (asked["size"].as_u64().unwrap(), &asked["query"]);
        assert_eq!(asked["track_total_hits"], true);
        let (total, window) = index.split_once('_').unwrap_or((&index, "10000"));
        let Ok(total) = total.parse::<u64>() else {
            return refused("index_not_found_exception", "none".to_owned());
        };
        if size > window.parse().unwrap() {
            let why = format!(
                "Result window is too large, from + size must be less than or equal to: [{window}] but was [{size}]."
            );
            return refused("illegal_argument_exception", why);
        }
        let from = format!("{size} {query} {}", url.unwrap_or_default());
        let hit = json!({"_source": {"p": from}});
        Json(json!({"hits": {"total": {"value": total}, "hits": [hit]}})).into_response()
    };
    let document =
        async |Path((index, id)): Path<(String, String)>, RawQuery(url): RawQuery| -> Json<Value> {
            let from = format!("{index}/{id}?{}", url.unwrap_or_default());
            Json(json!({"_source": {"p": [from, 2]}}))
        };
    let router = Router::new()
        .route("/{index}/_search", post(search))
        .route("/{index}/_doc/{id}", get(document))
        .fallback(async |body: Bytes| body);
    TestServer::new(layer(router, std::sync::Arc::default()))
}

/// What a `_count` is given for a lookup with `params`.
async fn given(params: Value) -> Value {
    let body = json!({"query": {"terms": {"k": params}}});
    let request = server().post("/_count").add_header("x-caller", "kirk");
    let answer = request.text(body.to_string()).await;
    answer.assert_status_ok();
    let filled: Value = serde_json::from_str(&answer.text()).unwrap();
    filled["query"]["terms"]["k"].clone()
}

#[rstest]
#[case::plain(json!({"index": "5", "id": "1", "path": "p"}), json!(["5/1?", 2]))]
#[case::routed(json!({"index": "5", "id": "a/b", "path": "p", "routing": "r&s", "store": true}), json!(["5/a/b?routing=r%26s", 2]))]
#[tokio::test]
async fn the_values_of_a_document(#[case] params: Value, #[case] values: Value) {
    assert_eq!(given(params).await["_edgewit_shape"], values);
}

fn by_query(index: &str, more: &Value) -> Value {
    let mut all = json!({"index": index, "path": "p", "query": {"match_all": {}}});
    for (name, value) in more.as_object().unwrap() {
        all[name] = value.clone();
    }
    all
}

#[rstest]
#[case::plain("5", json!({}), "10000 {\"match_all\":{}} ")]
#[case::routed("5", json!({"routing": "r&s"}), "10000 {\"match_all\":{}} routing=r%26s")]
#[case::smaller_window("5_7", json!({}), "7 {\"match_all\":{}} ")]
#[case::as_many_as_the_window("7_7", json!({}), "7 {\"match_all\":{}} ")]
#[case::as_many_as_most_windows("10000", json!({}), "10000 {\"match_all\":{}} ")]
#[case::larger_window("10001_20000", json!({}), "10001 {\"match_all\":{}} ")]
#[case::as_many_as_terms_may_have("65536_99999", json!({}), "65536 {\"match_all\":{}} ")]
#[tokio::test]
async fn the_values_of_the_hits(#[case] index: &str, #[case] more: Value, #[case] value: &str) {
    let filled = given(by_query(index, &more)).await;
    assert_eq!(filled["_edgewit_shape"], json!([value]));
}

#[rstest]
#[case::smaller_window("8_7", 8, 7)]
#[case::far_more_than_a_smaller_window("20000_7", 20_000, 7)]
#[case::usual_window("10001", 10_001, 10_000)]
#[case::larger_window("20001_20000", 20_001, 20_000)]
#[case::more_than_terms_may_have("65537_99999", 65_537, 65_536)]
#[tokio::test]
async fn too_many_hits(#[case] index: &str, #[case] total: u32, #[case] limit: u32) {
    let why = format!(
        "Terms lookup subquery total hits [{total}] exceed fetch limit [{limit}]; filter may be incomplete."
    );
    let filled = given(by_query(index, &json!({}))).await;
    assert_eq!(
        filled["_edgewit_refused"],
        json!(["illegal_argument_exception", why])
    );
}

/// The inner lookup is read first, and its values are in the query that the outer one searches with.
#[tokio::test]
async fn a_lookup_in_the_query_of_another() {
    let inner = json!({"terms": {"x": {"index": "5", "id": "1", "path": "p"}}});
    let filled = given(by_query("5", &json!({"query": inner}))).await;
    let asked = filled["_edgewit_shape"][0].as_str().unwrap();
    assert!(asked.contains("\"_edgewit_shape\":[\"5/1?\",2]"), "{asked}");
}

#[rstest]
#[case::no_index(by_query("none", &json!({})), &["index_not_found_exception", "no such index [none]", "none", "_na_"])]
#[case::two_indices(by_query("5,6", &json!({})), &["index_not_found_exception", "no such index [5,6]", "5,6", "_na_", "index_or_alias"])]
#[case::empty_id(json!({"index": "5", "id": "", "path": "p"}), &["action_request_validation_exception", "Validation Failed: 1: id is missing;"])]
#[tokio::test]
async fn why_there_are_none(#[case] params: Value, #[case] why: &[&str]) {
    assert_eq!(given(params).await["_edgewit_refused"], json!(why));
}

#[tokio::test]
async fn a_caller_who_is_not_known_gets_the_answer_of_the_search() {
    let body = json!({"query": {"terms": {"k": by_query("5", &json!({}))}}}).to_string();
    let answer = server().post("/_search").text(body).await;
    answer.assert_status(StatusCode::UNAUTHORIZED);
    answer.assert_text("who?");
}
