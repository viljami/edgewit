//! Edgewit-only document behavior: writes never create an index (spec §5, Q13), `_update` has no scripts, and
//! documents survive restarts, a clean one replaying nothing (spec §3 D2, D7).

use reqwest::{Method, StatusCode};
use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    index::{delete_index_quietly, put_index, unique_name},
    node::Node,
};
use edgewit_e2e::base_url;

async fn send(method: Method, path: &str, body: Option<&str>) -> (StatusCode, Value) {
    let mut request = reqwest::Client::new().request(method, format!("{}{path}", base_url()));
    if let Some(body) = body {
        request = request
            .header("content-type", "application/json")
            .body(body.to_owned());
    }
    let response = request.send().await.unwrap();
    let status = response.status();
    (status, response.json().await.unwrap_or(Value::Null))
}

#[rstest]
#[case::put_doc(Method::PUT, "_doc/1", Some(r#"{"a":1}"#))]
#[case::post_doc(Method::POST, "_doc", Some(r#"{"a":1}"#))]
#[case::create(Method::PUT, "_create/1", Some(r#"{"a":1}"#))]
#[case::update(
    Method::POST,
    "_update/1",
    Some(r#"{"doc":{"a":1},"doc_as_upsert":true}"#)
)]
#[case::delete(Method::DELETE, "_doc/1", None)]
#[tokio::test]
async fn writes_to_a_missing_index_never_create_it(
    #[case] method: Method,
    #[case] route: &str,
    #[case] body: Option<&str>,
) {
    let name = unique_name("docs-no-auto-create");
    let (status, answer) = send(method, &format!("/{name}/{route}"), body).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{answer}");
    assert_eq!(answer["error"]["type"], "index_not_found_exception");
    assert_eq!(answer["error"]["reason"], format!("no such index [{name}]"));
    let (status, _) = send(Method::HEAD, &format!("/{name}"), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "the index was created");
}

#[tokio::test]
async fn update_refuses_scripts() {
    let name = unique_name("docs-script");
    let body = json!({"settings": {"number_of_replicas": 0}, "mappings": {"properties": {"n": {"type": "long"}}}});
    assert_eq!(put_index(&name, Some(&body)).await.status(), StatusCode::OK);
    send(Method::PUT, &format!("/{name}/_doc/1"), Some(r#"{"n":1}"#)).await;

    let script = r#"{"script":{"source":"ctx._source.n += 1"}}"#;
    let (status, answer) = send(Method::POST, &format!("/{name}/_update/1"), Some(script)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{answer}");
    assert_eq!(answer["error"]["type"], "illegal_argument_exception");
    let (_, doc) = send(Method::GET, &format!("/{name}/_doc/1"), None).await;
    assert_eq!(doc["_source"], json!({"n": 1}));
    delete_index_quietly(&name).await;
}

#[rstest]
#[case::clean_restart(false)]
#[case::kill_9(true)]
#[tokio::test]
async fn documents_survive_restart(#[case] kill: bool) {
    let mut node = Node::start("docs-restart").await;
    let mappings = json!({"properties": {"k": {"type": "keyword"}, "n": {"type": "long"}}});
    // No scheduled refresh, so what follows the explicit `_refresh` is only in the WAL when the node goes down.
    let settings = json!({"refresh_interval": "-1"});
    node.ok(
        Method::PUT,
        "/a",
        Some(&json!({"settings": settings, "mappings": mappings})),
    )
    .await;
    for n in 0..50 {
        let doc = json!({"k": format!("doc-{n}"), "n": n});
        let (status, _) = node
            .send(Method::PUT, &format!("/a/_doc/{n}"), Some(&doc))
            .await;
        assert_eq!(status, StatusCode::CREATED);
    }
    node.ok(Method::POST, "/a/_refresh", None).await;
    node.ok(
        Method::POST,
        "/a/_update/1",
        Some(&json!({"doc": {"k": "changed"}})),
    )
    .await;
    node.ok(Method::DELETE, "/a/_doc/2", None).await;
    let before = node.ok(Method::GET, "/a/_doc/1", None).await;

    node.restart(kill).await;

    assert_eq!(node.ok(Method::GET, "/a/_doc/1", None).await, before);
    assert_eq!(before["_source"], json!({"k": "changed", "n": 1}));
    let (status, _) = node.send(Method::GET, "/a/_doc/2", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let last = node.ok(Method::GET, "/a/_doc/49", None).await;
    assert_eq!(last["_source"], json!({"k": "doc-49", "n": 49}));
    let (status, next) = node
        .send(Method::PUT, "/a/_doc/new", Some(&json!({"n": 1})))
        .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(next["_seq_no"], 52, "seq_no continues after the restart");
    let replayed = node.container.logs().await.contains("replaying");
    assert_eq!(
        replayed, kill,
        "a clean stop commits, so only kill -9 replays (D7)"
    );
}
