//! Aliases of data streams (ADR 0159), which OpenSearch 3.10.1 refuses. The shapes of the answers are those of indices with
//! the stream's name in place of the index's, as Elasticsearch documents them.

use std::sync::Arc;

use axum_test::TestServer;
use edgewit_core::{catalog::Catalog, engine::Engine};
use http::{Method, StatusCode};
use rstest::rstest;
use serde_json::{Value, json};
use tempfile::TempDir;

/// A node with the streams `web-a` (one document, `k: x`) and `web-b` (one, `k: y`), whose template gives every backing
/// index the alias `all`, and the index `plain`.
struct Node {
    server: TestServer,
    _dirs: (TempDir, TempDir),
}

impl Node {
    async fn start() -> Self {
        let (data, repo) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let catalog = Arc::new(Catalog::open(data.path()).unwrap());
        let engine = Engine::new(catalog, data.path(), 15 << 20);
        engine.recover().unwrap();
        engine.repositories().allow(vec![repo.path().to_owned()]);
        let node = Self {
            server: TestServer::new(edgewit::app(Arc::new(engine))),
            _dirs: (data, repo),
        };
        let template = json!({
            "index_patterns": ["web-*"], "data_stream": {}, "template": {"aliases": {"all": {}}},
        });
        node.ok("PUT /_index_template/web", template).await;
        for (stream, k) in [("web-a", "x"), ("web-b", "y")] {
            let path = format!("PUT /{stream}/_create/1?refresh=true");
            node.ok(&path, json!({"@timestamp": 1, "k": k})).await;
        }
        node.ok("PUT /plain", json!({})).await;
        node
    }

    /// The answer to `request`, a method and a path, with `body` unless it is `null`.
    async fn call(&self, request: &str, body: Value) -> (StatusCode, Value) {
        let (method, path) = request.split_once(' ').unwrap();
        let request = self.server.method(Method::try_from(method).unwrap(), path);
        let answer = match body {
            Value::Null => request.await,
            body => request.json(&body).await,
        };
        (answer.status_code(), answer.json())
    }

    async fn ok(&self, request: &str, body: Value) -> Value {
        let (status, answer) = self.call(request, body).await;
        assert!(status.is_success(), "{request}: {status} {answer}");
        answer
    }

    async fn get(&self, path: &str) -> Value {
        self.ok(&format!("GET {path}"), Value::Null).await
    }

    /// The status and the reason of a refused `request`.
    async fn refused(&self, request: &str, body: Value) -> (u16, String) {
        let (status, answer) = self.call(request, body).await;
        let reason = answer["error"]["reason"].as_str();
        let reason = reason.unwrap_or_else(|| answer["error"].as_str().unwrap_or_default());
        (status.as_u16(), reason.to_owned())
    }

    async fn count(&self, target: &str) -> Value {
        self.get(&format!("/{target}/_count")).await["count"].clone()
    }
}

fn add(index: &str, alias: &str, extra: &Value) -> Value {
    let mut fields = json!({"index": index, "alias": alias});
    for (key, value) in extra.as_object().into_iter().flatten() {
        fields[key] = value.clone();
    }
    json!({"actions": [{"add": fields}]})
}

#[tokio::test]
async fn an_alias_reads_the_whole_stream_and_stays_after_a_rollover() {
    let node = Node::start().await;
    let filter = json!({"filter": {"term": {"k.keyword": "x"}}});
    node.ok("POST /_aliases", add("web-a", "logs", &json!({})))
        .await;
    node.ok("PUT /web-b/_alias/logs", json!({})).await;
    node.ok("POST /_aliases", add("web-a", "some", &filter))
        .await;
    node.ok("POST /web-a/_rollover", Value::Null).await;
    for k in ["x", "z"] {
        let document = json!({"@timestamp": 2, "k": k});
        node.ok("POST /web-a/_doc?refresh=true", document).await;
    }
    assert_eq!(node.count("logs").await, 4);
    assert_eq!(node.count("some").await, 2);

    let shown = json!({
        "web-a": {"aliases": {"logs": {}, "some": filter}},
        "web-b": {"aliases": {"logs": {}}},
    });
    assert_eq!(node.get("/_alias/logs,some").await, shown);
    assert_eq!(node.get("/web-*/_alias").await, {
        let mut with_index = shown.clone();
        with_index[".ds-web-a-000001"] = json!({"aliases": {"all": {}}});
        with_index[".ds-web-a-000002"] = json!({"aliases": {"all": {}}});
        with_index[".ds-web-b-000001"] = json!({"aliases": {"all": {}}});
        with_index
    });
    let rows = node.get("/_cat/aliases/logs?format=json").await;
    let rows = rows.as_array().unwrap().iter().map(|row| &row["index"]);
    assert_eq!(rows.collect::<Vec<_>>(), ["web-a", "web-b"]);
    let resolved = node.get("/_resolve/index/logs").await;
    let expected = json!([{"name": "logs", "indices": ["web-a", "web-b"]}]);
    assert_eq!(resolved["aliases"], expected);
}

#[tokio::test]
async fn writes_go_to_the_stream_the_alias_names() {
    let node = Node::start().await;
    let document = json!({"@timestamp": 2});
    node.ok("PUT /web-a/_alias/logs", json!({})).await;
    let (status, reason) = node.refused("POST /logs/_doc", document.clone()).await;
    assert_eq!(status, 400);
    assert!(
        reason.starts_with("no write index is defined for alias [logs]"),
        "{reason}"
    );

    let writes = json!({"is_write_index": true});
    node.ok("POST /_aliases", add("web-a", "logs", &writes))
        .await;
    node.ok("PUT /web-b/_alias/logs", json!({})).await;
    let rolled = node.ok("POST /logs/_rollover", Value::Null).await;
    assert_eq!(rolled["new_index"], ".ds-web-a-000002");
    let written = node.ok("POST /logs/_doc", document.clone()).await;
    assert_eq!(written["_index"], ".ds-web-a-000002");
    let written = node.ok("PUT /logs/_create/7", document.clone()).await;
    assert_eq!(written["_index"], ".ds-web-a-000002");

    let only_create = "only write ops with an op_type of create are allowed in data streams";
    for (request, body) in [
        ("PUT /logs/_doc/8", document.clone()),
        ("POST /logs/_update/7", json!({"doc": {}})),
        ("DELETE /logs/_doc/7", Value::Null),
    ] {
        let refused = node.refused(request, body).await;
        assert_eq!(refused, (400, only_create.to_owned()), "{request}");
    }
    let (status, _) = node.refused("GET /logs/_doc/7", Value::Null).await;
    assert_eq!(status, 404);

    let (status, reason) = node
        .refused("POST /_aliases", add("web-b", "logs", &writes))
        .await;
    let two = "alias [logs] has more than one write index [web-a,web-b]";
    assert_eq!((status, reason.as_str()), (500, two));

    // In one request, the writes move to the other stream.
    let moved = json!({"actions": [
        {"remove": {"index": "web-a", "alias": "logs"}},
        {"add": {"index": "web-b", "alias": "logs", "is_write_index": true}},
    ]});
    node.ok("POST /_aliases", moved).await;
    let written = node.ok("POST /logs/_doc", document).await;
    assert_eq!(written["_index"], ".ds-web-b-000001");
}

#[rstest]
#[case::delete("DELETE /web-a/_alias/logs", Value::Null)]
#[case::action("POST /_aliases", json!({"actions": [{"remove": {"index": "web-a", "alias": "logs"}}]}))]
#[case::wildcard("DELETE /*/_alias/lo*", Value::Null)]
#[case::all("DELETE /_all/_alias/logs", Value::Null)]
#[tokio::test]
async fn an_alias_goes_from_every_backing_index(#[case] request: &str, #[case] body: Value) {
    let node = Node::start().await;
    node.ok("PUT /web-a/_alias/logs", json!({})).await;
    node.ok("POST /web-a/_rollover", Value::Null).await;
    node.ok(request, body.clone()).await;
    let (status, _) = node.refused("GET /_alias/logs", Value::Null).await;
    assert_eq!(status, 404);
    let (status, _) = node.refused(request, body).await;
    assert_eq!(status, 404);
    // The template's stays.
    assert_eq!(node.count("all").await, 2);
    node.ok("POST /web-a/_rollover", Value::Null).await;
    let (status, _) = node.refused("GET /_alias/logs", Value::Null).await;
    assert_eq!(status, 404);
}

/// OpenSearch cannot take the alias of a template from a stream.
#[tokio::test]
async fn a_stream_loses_an_alias_of_its_template_by_name_only() {
    let node = Node::start().await;
    let (status, _) = node.refused("DELETE /web-*/_alias/all", Value::Null).await;
    assert_eq!(status, 404);
    node.ok("DELETE /web-a/_alias/all", Value::Null).await;
    assert_eq!(node.count("all").await, 1);
}

/// An index can move to a stream behind its alias: both are read, and the stream takes the writes.
#[tokio::test]
async fn an_alias_names_an_index_and_a_stream() {
    let node = Node::start().await;
    let document = json!({"@timestamp": 1, "k": "old"});
    node.ok("PUT /plain/_doc/1?refresh=true", document.clone())
        .await;
    node.ok("PUT /plain/_alias/logs", json!({"is_write_index": true}))
        .await;
    let moved = json!({"actions": [
        {"add": {"index": "plain", "alias": "logs", "is_write_index": false}},
        {"add": {"index": "web-a", "alias": "logs", "is_write_index": true}},
    ]});
    node.ok("POST /_aliases", moved).await;
    let written = node.ok("POST /logs/_doc?refresh=true", document).await;
    assert_eq!(written["_index"], ".ds-web-a-000001");
    assert_eq!(node.count("logs").await, 3);
    let shown = json!({
        "plain": {"aliases": {"logs": {"is_write_index": false}}},
        "web-a": {"aliases": {"logs": {"is_write_index": true}}},
    });
    assert_eq!(node.get("/_alias/logs").await, shown);
}

/// With a wildcard, as in OpenSearch, the indices get the alias; streams do only when no index matches.
#[tokio::test]
async fn a_wildcard_prefers_indices() {
    let node = Node::start().await;
    node.ok("PUT /web-*/_alias/web-every", json!({})).await;
    assert_eq!(node.count("web-every").await, 2);
    // An alias that the wildcard matches does not stand for the backing indices.
    node.ok("PUT /web-*/_alias/again", json!({})).await;
    assert_eq!(node.count("again").await, 2);
    node.ok("PUT /_all/_alias/indices", json!({})).await;
    let shown = node.get("/_alias/indices").await;
    assert_eq!(shown, json!({"plain": {"aliases": {"indices": {}}}}));
}

#[rstest]
#[case::routing(
    add("web-a", "x", &json!({"routing": "1"})), 400,
    "alias [x] of the data streams [web-a] cannot have a routing")]
#[case::a_backing_index(
    add(".ds-web-a-000001", "x", &json!({})), 400,
    "The provided expressions [.ds-web-a-000001] match a backing index belonging to data stream [web-a]. Data streams \
     and their backing indices don't support aliases.")]
#[case::the_name_of_a_stream(
    add("web-a", "web-b", &json!({})), 500,
    "index, alias, and data stream names need to be unique, but the following duplicates were found [web-b (alias of \
     [.ds-web-a-000001/UUID]) conflicts with data stream]")]
#[case::the_name_of_an_index(
    add("web-a", "plain", &json!({})), 400,
    "Invalid alias name [plain], an index exists with the same name as the alias")]
#[case::remove_index(
    json!({"actions": [{"remove_index": {"index": "web-a"}}]}), 404, "no such index [web-a]")]
#[tokio::test]
async fn refusals(#[case] body: Value, #[case] status: u16, #[case] reason: &str) {
    let node = Node::start().await;
    let state = node.get("/_cluster/state/metadata").await;
    let uuid = &state["metadata"]["indices"][".ds-web-a-000001"]["settings"]["index"]["uuid"];
    let reason = reason.replace("UUID", uuid.as_str().unwrap());
    assert_eq!(node.refused("POST /_aliases", body).await, (status, reason));
    let (status, _) = node.refused("GET /_alias/x", Value::Null).await;
    assert_eq!(status, 404);
}

#[rstest]
#[case::with_aliases(json!({}), json!({"web-a": {"aliases": {"logs": {"is_write_index": true}}}}))]
#[case::without(json!({"include_aliases": false}), Value::Null)]
#[tokio::test]
async fn a_restored_stream_has_its_aliases(#[case] body: Value, #[case] expected: Value) {
    let node = Node::start().await;
    let writes = json!({"is_write_index": true});
    node.ok("PUT /web-a/_alias/logs", writes).await;
    node.ok("POST /web-a/_rollover", Value::Null).await;
    let repository = json!({"type": "fs", "settings": {"location": "b"}});
    node.ok("PUT /_snapshot/b", repository).await;
    let snapshot = "/_snapshot/b/s";
    let wait = "wait_for_completion=true";
    let of = json!({"indices": "web-a"});
    node.ok(&format!("PUT {snapshot}?{wait}"), of).await;
    node.ok("DELETE /_data_stream/web-a", Value::Null).await;
    node.ok(&format!("POST {snapshot}/_restore?{wait}"), body)
        .await;
    let (_, shown) = node.call("GET /_alias/logs", Value::Null).await;
    if expected.is_null() {
        assert_eq!(shown["status"], 404, "{shown}");
    } else {
        assert_eq!(shown, expected);
        let written = node.ok("POST /logs/_doc", json!({"@timestamp": 5})).await;
        assert_eq!(written["_index"], ".ds-web-a-000002");
    }
}
