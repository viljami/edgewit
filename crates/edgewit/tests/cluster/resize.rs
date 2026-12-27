//! `_clone`, `_split` and `_shrink` in a cluster (ADR 0151): the node asked copies the documents of every node, and
//! every node has the new index as its request describes it.

use http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use serde_json::{Value, json};

use super::{Cluster, REPLICATED, SETTLE};

async fn ok(cluster: &Cluster, at: usize, request: &str, body: Option<&str>) -> Value {
    let (method, path) = request.split_once(' ').expect("a method and a path");
    let method = Method::from_bytes(method.as_bytes()).expect("a method");
    let (status, answer) = cluster.call(at, method, path, body).await;
    assert!(status.is_success(), "{request}: {answer}");
    answer
}

/// `logs` with a pipeline that marks each document, a routed document that no search finds yet, and no more writes.
async fn finished(cluster: &Cluster) {
    let at = cluster.logs(REPLICATED).await;
    let pipeline = r#"{"processors":[{"set":{"field":"tag","value":"marked"}}]}"#;
    ok(cluster, at, "PUT /_ingest/pipeline/mark", Some(pipeline)).await;
    let routed = Some(r#"{"n":100,"tag":"late"}"#);
    ok(cluster, at, "PUT /logs/_doc/late?routing=r", routed).await;
    let marks = Some(r#"{"index.default_pipeline":"mark"}"#);
    ok(cluster, at, "PUT /logs/_settings", marks).await;
    ok(cluster, at, "PUT /logs/_block/write", None).await;
    let template = r#"{"index_patterns":["new-*"],"template":{"aliases":{"from-template":{}}}}"#;
    ok(cluster, at, "PUT /_index_template/new", Some(template)).await;
}

/// The 11 documents of [`finished`] are in `index` as they were, whichever node is asked.
async fn check(cluster: &Cluster, index: &str, shards: &str) {
    for at in 0..cluster.nodes.len() {
        let count = cluster.get(at, &format!("/{index}/_count")).await;
        assert_eq!(count["count"], 11, "{index} at {at}: {count}");
        assert_eq!(count["_shards"]["failed"], 0, "{index} at {at}: {count}");
        let late = cluster
            .get(at, &format!("/{index}/_doc/late?routing=r"))
            .await;
        assert_eq!(late["_source"], json!({"n": 100, "tag": "late"}), "{late}");
        let shown = &cluster.get(at, &format!("/{index}")).await[index];
        let settings = &shown["settings"]["index"];
        assert_eq!(settings["number_of_shards"], shards, "{shown}");
        assert_eq!(settings["default_pipeline"], "mark", "{shown}");
        assert_eq!(settings["blocks"], json!({"write": "true"}), "{shown}");
        assert_eq!(shown["aliases"], json!({}), "{shown}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_index_has_the_documents_of_every_node() {
    let cluster = Cluster::start().await;
    finished(&cluster).await;

    let six = Some(r#"{"settings":{"index.number_of_shards":6}}"#);
    let follower = cluster.follower().await;
    let answer = ok(&cluster, follower, "POST /logs/_split/new-split", six).await;
    assert_eq!(answer["index"], "new-split", "{answer}");
    check(&cluster, "new-split", "6").await;

    let at = cluster.node("c1");
    let request = "PUT /new-split/_shrink/new-shrunk?wait_for_completion=false";
    let started = ok(&cluster, at, request, None).await;
    let task = started["task"].as_str().expect("a task");
    let request = format!("GET /_tasks/{task}?wait_for_completion=true&timeout=60s");
    let done = ok(&cluster, at, &request, None).await;
    assert_eq!(done["response"]["index"], "new-shrunk", "{done}");
    check(&cluster, "new-shrunk", "1").await;
}

/// A copy that cannot read a shard would miss its documents, so it leaves nothing.
#[tokio::test(flavor = "multi_thread")]
async fn a_shard_that_is_away_stops_the_copy() {
    let cluster = Cluster::start().await;
    let at = cluster.node("c1");
    let nowhere = json!({"settings": {
        "number_of_replicas": 0,
        "index.blocks.write": true,
        "index.routing.allocation.require._name": "nowhere",
    }});
    let create = "PUT /held?wait_for_active_shards=0";
    ok(&cluster, at, create, Some(&nowhere.to_string())).await;

    let anywhere = r#"{"settings":{"index.routing.allocation.require._name":null}}"#;
    let (status, answer) = cluster
        .call(at, Method::POST, "/held/_clone/copy", Some(anywhere))
        .await;

    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{answer}");
    for at in 0..cluster.nodes.len() {
        let (status, _) = cluster.call(at, Method::HEAD, "/copy", None).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{at}: {answer}");
    }
}

/// A field that the mappings leave out of `_source` is searched on every copy of a new index too (ADR 0365), but not on
/// the copy of a client's `_reindex`, whatever its headers say.
#[tokio::test(flavor = "multi_thread")]
async fn only_a_resize_copies_what_the_mappings_leave_out() {
    let cluster = Cluster::start().await;
    let at = cluster.node("c1");
    let cut = r#"{"settings":{"number_of_shards":3,"number_of_replicas":1},
        "mappings":{"_source":{"excludes":["k"]},"properties":{"k":{"type":"keyword"}}}}"#;
    ok(&cluster, at, "PUT /cut", Some(cut)).await;
    for n in 0..9 {
        let document = json!({"k": "left out", "n": n}).to_string();
        ok(&cluster, at, &format!("PUT /cut/_doc/{n}"), Some(&document)).await;
    }
    ok(&cluster, at, "POST /cut/_refresh", None).await;

    let mut headers = HeaderMap::new();
    let json = HeaderValue::from_static("application/json");
    headers.insert(header::CONTENT_TYPE, json);
    headers.insert("x-edgewit-whole", HeaderValue::from_static("true"));
    let copy = r#"{"source":{"index":"cut"},"dest":{"index":"copy"}}"#;
    let node = cluster.nodes[at].http.to_string();
    let path = "/_reindex?refresh=true";
    let sent = cluster
        .client
        .send(&node, Method::POST, path, &headers, copy.into(), SETTLE);
    let reply = sent.await.expect("an answer");
    assert_eq!(reply.status, StatusCode::OK, "{:?}", reply.body);
    ok(&cluster, at, "PUT /cut/_block/write", None).await;
    ok(&cluster, at, "PUT /cut/_clone/clone", None).await;

    for (index, found) in [("cut", 9), ("clone", 9), ("copy", 0)] {
        let green = format!("/_cluster/health/{index}?wait_for_status=green&timeout=30s");
        assert_eq!(cluster.get(at, &green).await["status"], "green", "{index}");
        for preference in ["_primary", "_replica"] {
            let path = format!("/{index}/_search?q=k:%22left%20out%22&preference={preference}");
            let answer = cluster.get(at, &path).await;
            assert_eq!(
                answer["hits"]["total"]["value"], found,
                "{index} at {at}: {answer}"
            );
        }
        let document = cluster.get(at, &format!("/{index}/_doc/4")).await;
        assert_eq!(document["_source"], json!({"n": 4}), "{document}");
    }
}
