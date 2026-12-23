//! Ingest pipelines in a cluster (ADR 0157): the node a client asks runs them before it knows where a document goes, so
//! they choose its index, id and routing, as on a single node.

use http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use serde_json::{Value, json};

use super::{
    Cluster, REPLICATED,
    secured::{login, secured},
};

/// Moves a document where its `to`, `id` and `route` say, and refuses one whose `n` is no number.
const MOVE: &str = r#"{"processors":[
    {"set":{"field":"_index","value":"{{to}}","ignore_empty_value":true}},
    {"set":{"field":"_id","value":"{{id}}","ignore_empty_value":true}},
    {"set":{"field":"_routing","value":"{{route}}","ignore_empty_value":true}},
    {"convert":{"field":"n","type":"long"}}
]}"#;

async fn ok(cluster: &Cluster, at: usize, request: &str, body: Option<&str>) -> Value {
    let (method, path) = request.split_once(' ').expect("a method and a path");
    let method = Method::from_bytes(method.as_bytes()).expect("a method");
    let (status, answer) = cluster.call(at, method, path, body).await;
    assert!(status.is_success(), "{request}: {answer}");
    answer
}

/// The pipelines `move` and `gone`, which drops every document.
async fn pipelines(cluster: &Cluster, at: usize) {
    ok(cluster, at, "PUT /_ingest/pipeline/move", Some(MOVE)).await;
    let gone = Some(r#"{"processors":[{"drop":{}}]}"#);
    ok(cluster, at, "PUT /_ingest/pipeline/gone", gone).await;
}

/// Every node finds document `path` with `source`.
async fn found(cluster: &Cluster, path: &str, source: &Value) {
    for at in 0..cluster.nodes.len() {
        let answer = cluster.get(at, path).await;
        assert_eq!(answer["_source"], *source, "{path} at {at}: {answer}");
    }
}

async fn missing(cluster: &Cluster, index: &str) {
    let (status, _) = cluster
        .call(0, Method::HEAD, &format!("/{index}"), None)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{index} exists");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_pipeline_chooses_the_index_the_id_and_the_routing_of_a_document() {
    let cluster = Cluster::start().await;
    let at = cluster.node("c1");
    pipelines(&cluster, at).await;

    // By the client's id and by one the pipeline gives, from a node without shards and from one with some.
    for (at, request, id) in [
        (at, "PUT /inbox/_doc/a?pipeline=move&routing=old", "a b/1"),
        (at, "PUT /inbox/_create/b?pipeline=move", "2"),
        (cluster.node("n1"), "POST /inbox/_doc?pipeline=move", "3"),
        (cluster.node("n2"), "POST /inbox/_doc?pipeline=move", "4"),
    ] {
        let source = json!({"to": "out-1", "id": id, "route": "r", "n": 1});
        let answer = ok(&cluster, at, request, Some(&source.to_string())).await;
        assert_eq!(answer["_index"], "out-1", "{request}: {answer}");
        assert_eq!(answer["_id"], id, "{request}: {answer}");
        assert_eq!(answer["result"], "created", "{request}: {answer}");
        let path = id.replace(' ', "%20").replace('/', "%2F");
        found(&cluster, &format!("/out-1/_doc/{path}?routing=r"), &source).await;
    }

    // Without an `_id` a document is new, so the id its pipeline gives must be free.
    let again = Some(r#"{"to":"out-1","id":"3","route":"r","n":2}"#);
    let (status, answer) = cluster
        .call(at, Method::POST, "/inbox/_doc?pipeline=move", again)
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{answer}");

    let named = "PUT /inbox/_doc/d?pipeline=gone";
    let answer = ok(&cluster, at, named, Some("{}")).await;
    assert_eq!(answer["result"], "noop", "{answer}");
    assert_eq!(answer["_id"], "d", "{answer}");
    for (request, body, reason) in [
        (
            "/inbox/_doc/e?pipeline=move",
            r#"{"n":"x"}"#,
            "unable to convert [x] to long",
        ),
        (
            "/inbox/_doc/e?pipeline=move",
            r#"{"n":1,"to":"Bad"}"#,
            "must be lowercase",
        ),
        (
            "/inbox/_doc/e?pipeline=nope",
            "{}",
            "pipeline with id [nope] does not exist",
        ),
        (
            "/inbox/_doc/e?pipeline=nope&refresh=x",
            "{}",
            "Unknown value for refresh: [x]",
        ),
    ] {
        let (status, answer) = cluster.call(at, Method::PUT, request, Some(body)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{request}: {answer}");
        let said = answer["error"]["reason"].as_str().unwrap_or_default();
        assert!(said.contains(reason), "{request}: {answer}");
    }
    missing(&cluster, "inbox").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_bulk_and_a_reindex_write_each_document_where_its_pipeline_moves_it() {
    let cluster = Cluster::start().await;
    let at = cluster.logs(REPLICATED).await;
    pipelines(&cluster, at).await;

    let lines = [
        json!({"index": {"_id": "1"}}),
        json!({"to": "out-1", "id": "x", "route": "r", "n": 1}),
        json!({"index": {"_id": "2", "pipeline": "gone"}}),
        json!({"n": 2}),
        json!({"create": {}}),
        json!({"n": "x"}),
        json!({"delete": {"_index": "logs", "_id": "9"}}),
        json!({"index": {"_index": "logs", "_id": "8", "pipeline": "_none"}}),
        json!({"n": 80, "to": "out-1"}),
        json!({"index": {}}),
        json!({"to": "Bad", "n": 1}),
        json!({"index": {}}),
        json!({"to": "logs", "id": "y".repeat(513), "n": 1}),
        json!({"create": {}}),
        json!({"to": "out-2", "n": 1}),
    ];
    let body = lines.map(|line| line.to_string()).join("\n") + "\n";
    let request = "POST /inbox/_bulk?pipeline=move&routing=old&refresh=true";
    let answer = ok(&cluster, at, request, Some(&body)).await;
    let items = answer["items"].as_array().expect("items");
    let said: Vec<(&str, u64)> = items
        .iter()
        .map(|item| {
            let item = item.as_object().and_then(|item| item.values().next());
            let item = item.expect("an item");
            let index = item["_index"].as_str().expect("an index");
            (index, item["status"].as_u64().expect("a status"))
        })
        .collect();
    let wanted = [
        ("out-1", 201),
        ("inbox", 200),
        ("inbox", 400),
        ("logs", 404),
        ("logs", 201),
        ("Bad", 400),
        ("logs", 400),
        ("out-2", 201),
    ];
    assert_eq!(said, wanted, "{answer}");
    assert_eq!(answer["errors"], true, "{answer}");
    assert!(answer["ingest_took"].is_u64(), "{answer}");
    let moved = json!({"to": "out-1", "id": "x", "route": "r", "n": 1});
    found(&cluster, "/out-1/_doc/x?routing=r", &moved).await;
    let kept = json!({"n": 80, "to": "out-1"});
    found(&cluster, "/logs/_doc/8?routing=old", &kept).await;
    missing(&cluster, "inbox").await;

    let by_tag = Some(r#"{"processors":[{"set":{"field":"_index","value":"tag-{{tag}}"}}]}"#);
    ok(&cluster, at, "PUT /_ingest/pipeline/by-tag", by_tag).await;
    let copy = r#"{"source":{"index":"logs","query":{"exists":{"field":"tag"}}},"dest":{"index":"copy","pipeline":"by-tag"}}"#;
    let answer = ok(&cluster, at, "POST /_reindex?refresh=true", Some(copy)).await;
    assert_eq!(answer["created"], 10, "{answer}");
    for (index, count) in [("tag-t0", 4), ("tag-t1", 3), ("tag-t2", 3)] {
        ok(&cluster, at, &format!("POST /{index}/_refresh"), None).await;
        let answer = cluster.get(at, &format!("/{index}/_count")).await;
        assert_eq!(answer["count"], count, "{index}: {answer}");
    }
}

/// Only a node says that the pipelines of a write ran, and the answer names where the document went.
#[tokio::test(flavor = "multi_thread")]
async fn a_client_cannot_skip_a_pipeline() {
    let cluster = Cluster::start().await;
    let at = cluster.node("c1");
    pipelines(&cluster, at).await;
    let mut headers = HeaderMap::new();
    let json = HeaderValue::from_static("application/json");
    headers.insert(header::CONTENT_TYPE, json);
    headers.insert("x-edgewit-ingested", HeaderValue::from_static("true"));
    for name in ["c1", "n1", "n2", "n3"] {
        let reply = cluster
            .client
            .send(
                &cluster.nodes[cluster.node(name)].http.to_string(),
                Method::PUT,
                "/inbox/_doc/a?pipeline=move",
                &headers,
                format!(r#"{{"to":"out-1","id":"{name}","n":1}}"#).into(),
                super::SETTLE,
            )
            .await
            .expect("an answer");
        assert_eq!(reply.status, StatusCode::CREATED, "{name}");
        let location = &reply.headers[header::LOCATION];
        assert_eq!(location, &format!("/out-1/_doc/{name}"));
    }
    missing(&cluster, "inbox").await;
}

/// An operation whose source is an empty line fails alone.
#[tokio::test(flavor = "multi_thread")]
async fn an_empty_source_in_a_bulk_leaves_the_next_operation_alone() {
    let cluster = Cluster::start().await;
    let at = cluster.logs(REPLICATED).await;
    let body = concat!(
        "{\"index\":{\"_id\":\"a\"}}\n\n",
        "{\"index\":{\"_id\":\"b\"}}\n{\"n\":1}\n",
    );
    let answer = ok(&cluster, at, "POST /logs/_bulk", Some(body)).await;
    let items = answer["items"].as_array().expect("items");
    let statuses: Vec<&Value> = items.iter().map(|item| &item["index"]["status"]).collect();
    assert_eq!(statuses, [400, 201], "{answer}");
    found(&cluster, "/logs/_doc/b", &json!({"n": 1})).await;
}

/// Every way to write asks for the right to write where the document goes, on every node that runs a pipeline.
#[tokio::test(flavor = "multi_thread")]
async fn a_pipeline_moves_a_document_only_where_its_user_may_write() {
    let mut cluster = Cluster::start_as(secured, Some(login("admin"))).await;
    cluster.auth = Some(login("uhura"));
    let at = cluster.node("c1");
    pipelines(&cluster, at).await;
    let inbox = Some(r#"{"settings":{"number_of_shards":3,"number_of_replicas":0}}"#);
    ok(&cluster, at, "PUT /inbox", inbox).await;
    let lines: Vec<String> = (0..6)
        .flat_map(|n| {
            [
                json!({"index": {"_id": n.to_string()}}),
                json!({"to": "secret", "n": n}),
            ]
        })
        .map(|line| line.to_string() + "\n")
        .collect();
    let lines = lines.concat();
    let plain = "POST /inbox/_bulk?refresh=true";
    let answer = ok(&cluster, at, plain, Some(&lines)).await;
    assert_eq!(answer["errors"], false, "{answer}");

    let secret = r#"{"to":"secret","n":1}"#;
    for (method, path) in [
        (Method::PUT, "/inbox/_doc/a?pipeline=move"),
        (Method::POST, "/inbox/_doc?pipeline=move"),
    ] {
        let (status, answer) = cluster.call(at, method, path, Some(secret)).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{path}: {answer}");
    }
    let moving = "POST /inbox/_bulk?pipeline=move";
    let answer = ok(&cluster, at, moving, Some(&lines)).await;
    for item in answer["items"].as_array().expect("items") {
        assert_eq!(item["index"]["status"], 403, "{answer}");
    }
    let copy = Some(r#"{"source":{"index":"inbox"},"dest":{"index":"open-1","pipeline":"move"}}"#);
    let (_, answer) = cluster.call(at, Method::POST, "/_reindex", copy).await;
    assert_eq!(answer["created"], 0, "{answer}");
    let failures = answer["failures"].as_array().expect("failures");
    assert!(!failures.is_empty(), "{answer}");
    for failure in failures {
        assert_eq!(failure["status"], 403, "{answer}");
    }

    let open = Some(r#"{"to":"open-2","n":1}"#);
    let answer = ok(&cluster, at, "PUT /inbox/_doc/b?pipeline=move", open).await;
    assert_eq!(answer["_index"], "open-2", "{answer}");
    cluster.auth = Some(login("admin"));
    missing(&cluster, "secret").await;
}
