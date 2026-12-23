//! `index.mapping.ignore_conflicts` (ADR 0163), which OpenSearch does not have: a document keeps the fields that fit the
//! mapping when others do not.

use std::sync::Arc;

use axum::http::StatusCode;
use axum_test::TestServer;
use edgewit_core::{catalog::Catalog, engine::Engine};
use rstest::rstest;
use serde_json::{Value, json};
use tempfile::TempDir;

/// A server with the index `logs`, which ignores conflicts.
async fn logs() -> (TempDir, TestServer) {
    let data = tempfile::tempdir().unwrap();
    let engine = Engine::new(
        Arc::new(Catalog::open(data.path()).unwrap()),
        data.path(),
        15 << 20,
    );
    engine.recover().unwrap();
    let server = TestServer::new(edgewit::app(Arc::new(engine)));
    let index = json!({
        "settings": {"index.mapping.ignore_conflicts": true},
        "mappings": {"properties": {
            "level": {"type": "keyword"},
            "code": {"type": "long"},
            "words": {"type": "text", "fields": {"n": {"type": "long"}}},
            "user": {"properties": {"name": {"type": "keyword"}, "age": {"type": "long"}}},
            "items": {"type": "nested", "properties": {"x": {"type": "long"}, "y": {"type": "long"}}},
        }}
    });
    server.put("/logs").json(&index).await.assert_status_ok();
    (data, server)
}

async fn write(server: &TestServer, document: &Value) -> (StatusCode, Value) {
    let answer = server.put("/logs/_doc/1?refresh=true").json(document).await;
    (answer.status_code(), answer.json())
}

async fn count(server: &TestServer, query: &Value) -> Value {
    let answer = server
        .post("/logs/_count")
        .json(&json!({ "query": query }))
        .await;
    answer.json::<Value>()["count"].clone()
}

#[rstest]
#[case::text_for_a_number(json!({"level": "warn", "code": "E17"}), &["code"])]
#[case::value_for_an_object(json!({"level": "warn", "user": "kirk"}), &["user"])]
#[case::object_for_a_value(json!({"level": "warn", "code": {"a": 1}}), &["code"])]
#[case::two_fields(json!({"level": "warn", "user": {"name": "kirk", "age": "old"}, "code": "x"}), &["code", "user.age"])]
#[case::none(json!({"level": "warn", "code": 5}), &[])]
#[tokio::test]
async fn a_document_keeps_the_fields_that_fit(#[case] document: Value, #[case] ignored: &[&str]) {
    let (_data, server) = logs().await;

    let (status, answer) = write(&server, &document).await;

    assert_eq!(status, StatusCode::CREATED, "{answer}");
    let query = json!({"query": {"term": {"level": "warn"}}});
    let found: Value = server.post("/logs/_search").json(&query).await.json();
    let read: Value = server.get("/logs/_doc/1").await.json();
    for hit in [&found["hits"]["hits"][0], &read] {
        let mut names: Vec<&str> = hit["_ignored"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        names.sort_unstable();
        assert_eq!(names, ignored);
        assert_eq!(hit["_source"], document);
    }
    for name in ignored {
        assert_eq!(
            count(&server, &json!({"term": {"_ignored": name}})).await,
            1
        );
        assert_eq!(count(&server, &json!({"exists": {"field": name}})).await, 0);
    }
}

/// One conflict takes the field's other values with it, and whatever is under it.
#[tokio::test]
async fn every_value_of_the_field_is_left_out() {
    let (_data, server) = logs().await;
    let document = json!({
        "code": [5, "x"],
        "user": [{"name": "kirk", "age": 30}, "spock"],
        "items": [{"x": 1, "y": 1}, {"x": "one", "y": 2}],
    });
    let (status, answer) = write(&server, &document).await;
    assert_eq!(status, StatusCode::CREATED, "{answer}");
    let nested = |query: Value| json!({"nested": {"path": "items", "query": query}});

    for (query, expected) in [
        (json!({"term": {"code": 5}}), 0),
        (json!({"term": {"user.name": "kirk"}}), 0),
        (json!({"range": {"user.age": {"gte": 0}}}), 0),
        (nested(json!({"term": {"items.x": 1}})), 0),
        (nested(json!({"term": {"items.y": 2}})), 1),
        (json!({"terms": {"_ignored": ["user"]}}), 1),
        (json!({"terms": {"_ignored": ["user.name", "items"]}}), 0),
    ] {
        assert_eq!(count(&server, &query).await, expected, "{query}");
    }
}

/// The objects of a `nested` field are none when one of its values is no object.
#[tokio::test]
async fn a_nested_field_that_conflicts_has_no_objects() {
    let (_data, server) = logs().await;
    let nested = json!({"nested": {"path": "items", "query": {"match_all": {}}}});

    write(&server, &json!({"items": [{"x": 1}]})).await;
    assert_eq!(count(&server, &nested).await, 1);

    write(&server, &json!({"items": [{"x": 1}, 2]})).await;
    assert_eq!(count(&server, &nested).await, 0);
}

/// The first value of a new field decides its type, and the document's later ones conflict with it.
#[tokio::test]
async fn a_new_field_takes_the_type_of_its_first_value() {
    let (_data, server) = logs().await;

    let (status, answer) = write(&server, &json!({"new": [1, {"a": 2}], "other": true})).await;

    assert_eq!(status, StatusCode::CREATED, "{answer}");
    let mapping: Value = server.get("/logs/_mapping").await.json();
    assert_eq!(
        mapping["logs"]["mappings"]["properties"]["new"],
        json!({"type": "long"})
    );
    assert_eq!(
        count(&server, &json!({"term": {"_ignored": "new"}})).await,
        1
    );
    assert_eq!(count(&server, &json!({"term": {"other": true}})).await, 1);
}

#[rstest]
#[case::metadata(json!({"_id": "x"}), "failed to parse field [_id] of type [_id] in document with id '1'. Preview of field's value: 'x'")]
#[case::sub_field(json!({"words": "abc"}), "failed to parse field [words.n] of type [long] in document with id '1'. Preview of field's value: 'abc'")]
#[tokio::test]
async fn what_is_still_refused(#[case] document: Value, #[case] reason: &str) {
    let (_data, server) = logs().await;

    let (status, answer) = write(&server, &document).await;

    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(answer["error"]["reason"], reason);
}

/// With both settings, a list keeps the values that fit, and only the rest conflicts.
#[tokio::test]
async fn ignore_malformed_goes_first() {
    let (_data, server) = logs().await;
    let both = json!({"settings": {"index.mapping": {"ignore_conflicts": true, "ignore_malformed": true}},
        "mappings": {"properties": {"n": {"type": "long"}, "user": {"properties": {"name": {"type": "keyword"}}}}}});
    server.put("/both").json(&both).await.assert_status_ok();

    server
        .put("/both/_doc/1?refresh=true")
        .json(&json!({"n": [1, "x"], "user": "kirk"}))
        .await
        .assert_status(StatusCode::CREATED);

    let search = json!({"query": {"term": {"n": 1}}});
    let found: Value = server.post("/both/_search").json(&search).await.json();
    let mut names = found["hits"]["hits"][0]["_ignored"].clone();
    names.as_array_mut().unwrap().sort_by_key(Value::to_string);
    assert_eq!(names, json!(["n", "user"]));
}

#[tokio::test]
async fn the_setting_changes_while_the_index_is_closed() {
    let (_data, server) = logs().await;
    let off = json!({"index.mapping.ignore_conflicts": false});
    let conflict = json!({"code": "x"});
    let shown = async || {
        let answer: Value = server.get("/logs/_settings").await.json();
        answer["logs"]["settings"]["index"]["mapping"].clone()
    };
    assert_eq!(shown().await, json!({"ignore_conflicts": "true"}));

    let open = server.put("/logs/_settings").json(&off).await;
    assert_eq!(open.status_code(), StatusCode::BAD_REQUEST);

    server.post("/logs/_close").await.assert_status_ok();
    server
        .put("/logs/_settings")
        .json(&off)
        .await
        .assert_status_ok();
    server.post("/logs/_open").await.assert_status_ok();
    assert_eq!(shown().await, json!({"ignore_conflicts": "false"}));
    assert_eq!(write(&server, &conflict).await.0, StatusCode::BAD_REQUEST);

    let bad = json!({"settings": {"index.mapping.ignore_conflicts": "maybe"}});
    let answer = server.put("/bad").json(&bad).await;
    assert_eq!(answer.status_code(), StatusCode::BAD_REQUEST);
    assert_eq!(
        answer.json::<Value>()["error"]["reason"],
        "Failed to parse value [maybe] as only [true] or [false] are allowed."
    );
}
