//! Small parts of the answers of a single node that depend on one condition each.

mod common;

use axum::http::Method;
use common::{AppServer, server};
use rstest::rstest;
use serde_json::{Value, json};

/// The status of the answer to `request`, a method and a path, and its body.
async fn call(server: &AppServer, request: &str, body: Value) -> (u16, Value) {
    let (method, path) = request.split_once(' ').unwrap();
    let request = server.method(Method::try_from(method).unwrap(), path);
    let answer = match body {
        Value::Null => request.await,
        body => request.json(&body).await,
    };
    let body = serde_json::from_slice(answer.as_bytes()).unwrap_or_default();
    (answer.status_code().as_u16(), body)
}

async fn ok(server: &AppServer, request: &str, body: Value) -> Value {
    let (status, answer) = call(server, request, body).await;
    assert!(status < 300, "{request}: {status} {answer}");
    answer
}

#[rstest]
#[case::in_order(json!({"index.sort.field": "n"}), true)]
#[case::as_they_came(json!({}), false)]
#[tokio::test]
async fn a_segment_shows_the_order_of_its_documents(
    server: AppServer,
    #[case] settings: Value,
    #[case] sorted: bool,
) {
    let mappings = json!({"properties": {"n": {"type": "long"}}});
    let body = json!({"settings": settings, "mappings": mappings});
    ok(&server, "PUT /i", body).await;
    ok(&server, "PUT /i/_doc/1?refresh=true", json!({"n": 1})).await;
    let shown = ok(&server, "GET /i/_segments", Value::Null).await;
    let segments = &shown["indices"]["i"]["shards"]["0"][0]["segments"];
    let segments = segments.as_object().expect("segments");
    assert!(!segments.is_empty());
    for segment in segments.values() {
        assert_eq!(segment.get("sort").is_some(), sorted, "{segment}");
    }
}

#[rstest]
#[tokio::test]
async fn a_new_index_recovered_no_bytes(server: AppServer) {
    ok(&server, "PUT /i/_doc/1?refresh=true", json!({"n": 1})).await;
    let path = "GET /_cat/recovery/i?format=json&bytes=b&h=type,files_total,bytes_total";
    let shown = ok(&server, path, Value::Null).await;
    assert_eq!(
        shown,
        json!([{"type": "empty_store", "files_total": "0", "bytes_total": "0"}])
    );
}

#[rstest]
#[case::every_index("/_all", 200)]
#[case::an_index("/i", 200)]
#[case::not_there("/j", 404)]
#[case::a_path_of_the_api("/_nope", 400)]
#[case::an_unknown_parameter("/i?nope=1", 400)]
#[tokio::test]
async fn whether_an_index_is_there(server: AppServer, #[case] path: &str, #[case] status: u16) {
    ok(&server, "PUT /i", json!({})).await;
    assert_eq!(
        call(&server, &format!("HEAD {path}"), Value::Null).await.0,
        status
    );
}

#[rstest]
#[case::none("", 200)]
#[case::a_task("node:1", 200)]
#[case::no_task("nope", 400)]
#[tokio::test]
async fn tasks_are_listed_by_their_parent(
    server: AppServer,
    #[case] parent: &str,
    #[case] status: u16,
) {
    let request = format!("GET /_tasks?parent_task_id={parent}");
    let (found, answer) = call(&server, &request, Value::Null).await;
    assert_eq!(found, status, "{answer}");
}

#[rstest]
#[case::by_a_field(json!([{"n": "asc"}]), true)]
#[case::by_nothing(json!([]), false)]
#[tokio::test]
async fn a_scroll_shows_the_values_it_sorts_by(
    server: AppServer,
    #[case] sort: Value,
    #[case] shown: bool,
) {
    for id in 1..=2 {
        let request = format!("PUT /i/_doc/{id}?refresh=true");
        ok(&server, &request, json!({"n": id})).await;
    }
    let body = json!({"size": 1, "sort": sort});
    let first = ok(&server, "POST /i/_search?scroll=1m", body).await;
    let body = json!({"scroll": "1m", "scroll_id": first["_scroll_id"]});
    let second = ok(&server, "POST /_search/scroll", body).await;
    for page in [first, second] {
        let hit = &page["hits"]["hits"][0];
        assert_eq!(hit.get("sort").is_some(), shown, "{page}");
        assert_eq!(hit["_score"].is_null(), shown, "{page}");
    }
}

#[rstest]
#[tokio::test]
async fn an_upload_without_a_body_is_not_counted(server: AppServer) {
    let upload = "POST /_plugins/geospatial/geojson/_upload";
    let stats = "GET /_plugins/geospatial/_upload/stats";
    assert_eq!(call(&server, upload, Value::Null).await.0, 400);
    let shown = ok(&server, stats, Value::Null).await;
    assert_eq!(shown["total"]["request_count"], 0);
    assert_eq!(call(&server, upload, json!({})).await.0, 400);
    let shown = ok(&server, stats, Value::Null).await;
    assert_eq!(shown["total"]["request_count"], 1);
}

#[rstest]
#[case::by_its_id("PUT /i/_doc/1", 409)]
#[case::without_an_id("POST /i/_doc", 400)]
#[case::only_when_it_is_new("PUT /i/_create/1", 400)]
#[tokio::test]
async fn a_condition_needs_a_document_that_may_be_there(
    server: AppServer,
    #[case] request: &str,
    #[case] status: u16,
) {
    ok(&server, "PUT /i", json!({})).await;
    let request = format!("{request}?if_seq_no=5&if_primary_term=1");
    let (found, answer) = call(&server, &request, json!({"n": 1})).await;
    assert_eq!(found, status, "{answer}");
}

#[rstest]
#[case::of_any_attribute("/_cluster/routing/awareness/weights")]
#[case::of_one_attribute("/_cluster/routing/awareness/zone/weights")]
#[tokio::test]
async fn weights_that_are_not_set_cannot_be_deleted(server: AppServer, #[case] path: &str) {
    let (status, answer) = call(&server, &format!("DELETE {path}"), json!({"_version": -1})).await;
    assert_eq!(status, 404, "{answer}");
    assert_eq!(answer["error"]["type"], "resource_not_found_exception");
}
