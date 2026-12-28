//! Trained models of vectors in a cluster (ADR 0442): any node takes the request, and the fields of every node know the model.

use std::collections::BTreeMap;

use http::{Method, StatusCode};
use serde_json::{Value, json};

use super::{Cluster, secured};

const PATH: &str = "/_plugins/_knn/models";

fn index(field: &Value, shards: usize) -> String {
    let settings = json!({"index.knn": true, "number_of_shards": shards, "number_of_replicas": 0});
    json!({"settings": settings, "mappings": {"properties": {"v": field}}}).to_string()
}

fn training(index: &str) -> String {
    let body = json!({
        "training_index": index, "training_field": "v", "dimension": 2, "mode": "in_memory",
        "space_type": "innerproduct",
    });
    body.to_string()
}

#[tokio::test(flavor = "multi_thread")]
async fn every_node_knows_a_trained_model() {
    let mut cluster = Cluster::start_as(secured::secured, Some(secured::login("admin"))).await;
    let follower = cluster.follower().await;
    let plain = json!({"type": "knn_vector", "dimension": 2});
    for name in ["open-vectors", "closed-vectors"] {
        let path = format!("/{name}");
        let body = index(&plain, 1);
        let made = cluster.call(follower, Method::PUT, &path, Some(&body));
        assert_eq!(made.await.0, StatusCode::OK);
        for at in 0..5 {
            let path = format!("/{name}/_doc/{at}?refresh=true");
            let body = json!({"v": [at, 1]}).to_string();
            let (status, answer) = cluster
                .call(follower, Method::PUT, &path, Some(&body))
                .await;
            assert_eq!(status, StatusCode::CREATED, "{answer}");
        }
    }
    let waiting = index(&json!({"type": "knn_vector", "model_id": "m"}), 3);
    let made = cluster.call(follower, Method::PUT, "/open-use", Some(&waiting));
    assert_eq!(made.await.0, StatusCode::OK);

    // Who trains needs the right to read the vectors.
    cluster.auth = Some(secured::login("uhura"));
    let train = format!("{PATH}/m/_train");
    let closed = training("closed-vectors");
    let (status, answer) = cluster
        .call(follower, Method::POST, &train, Some(&closed))
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{answer}");
    let open = training("open-vectors");
    let (status, answer) = cluster
        .call(follower, Method::POST, &train, Some(&open))
        .await;
    assert_eq!((status, answer), (StatusCode::OK, json!({"model_id": "m"})));

    let path = format!("{PATH}/m");
    for at in 0..cluster.nodes.len() {
        let is_known = |model: &Value| model["state"] == "created";
        cluster.wait(at, &path, is_known).await;
    }
    // Each document is on a shard of its own node, which knows how long its vectors are.
    for at in 0..12 {
        let path = format!("/open-use/_doc/{at}?refresh=true");
        let body = json!({"v": [at, 1]}).to_string();
        let node = at % cluster.nodes.len();
        let (status, answer) = cluster.call(node, Method::PUT, &path, Some(&body)).await;
        assert_eq!(status, StatusCode::CREATED, "{answer}");
    }
    let query = json!({"query": {"knn": {"v": {"vector": [1, 0], "k": 1}}}, "size": 1}).to_string();
    let search = "/open-use/_search";
    let (_, near) = cluster
        .call(follower, Method::POST, search, Some(&query))
        .await;
    assert_eq!(near["hits"]["hits"][0]["_id"], "11", "{near}");
    assert_eq!(near["hits"]["hits"][0]["_score"], 12.0, "{near}");

    // A search of the models shows nothing of other indices.
    let lookup = json!({"index": "closed-vectors", "id": "1", "path": "v"});
    for (query, expected) in [
        (json!({"match_all": {}}), StatusCode::OK),
        (
            json!({"terms": {"model_id": lookup}}),
            StatusCode::FORBIDDEN,
        ),
    ] {
        let body = json!({"query": query}).to_string();
        let path = format!("{PATH}/_search");
        let asked = cluster.call(follower, Method::POST, &path, Some(&body));
        assert_eq!(asked.await.0, expected, "{body}");
    }

    cluster.auth = Some(secured::login("kirk"));
    for (method, path) in [
        (Method::GET, &path),
        (Method::DELETE, &path),
        (Method::POST, &train),
    ] {
        let (status, _) = cluster.call(follower, method, path, Some(&open)).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
    }

    cluster.auth = Some(secured::login("admin"));
    let counts = "/_plugins/_knn/stats/model_index_status,training_requests";
    let is_copied = |told: &Value| told["model_index_status"] == "GREEN";
    cluster.wait(follower, counts, is_copied).await;
    let told = cluster.get(follower, counts).await;
    let nodes = told["nodes"].as_object().unwrap().values();
    let trained = nodes
        .filter_map(|node| node["training_requests"].as_u64())
        .sum::<u64>();
    assert_eq!(trained, 1, "{told}");
    let (status, answer) = cluster.call(follower, Method::DELETE, &path, None).await;
    assert_eq!(status, StatusCode::CONFLICT, "{answer}");
    let (status, _) = cluster
        .call(follower, Method::DELETE, "/open-use", None)
        .await;
    assert_eq!(status, StatusCode::OK);
    let (status, answer) = cluster.call(follower, Method::DELETE, &path, None).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let (status, _) = cluster.call(follower, Method::GET, &path, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test(flavor = "multi_thread")]
async fn only_data_nodes_can_be_preferred() {
    let cluster = Cluster::start().await;
    let follower = cluster.follower().await;
    let field = json!({"type": "knn_vector", "dimension": 2});
    let body = index(&field, 1);
    let made = cluster.call(follower, Method::PUT, "/open-vectors", Some(&body));
    assert_eq!(made.await.0, StatusCode::OK);
    let open = training("open-vectors");
    let nodes = cluster.get(follower, "/_nodes").await;
    let nodes = nodes["nodes"].as_object().unwrap().iter();
    let ids = nodes.map(|(id, node)| (node["name"].as_str().unwrap().to_owned(), id.clone()));
    let ids: BTreeMap<String, String> = ids.collect();
    for (name, expected) in [
        ("c1", StatusCode::BAD_REQUEST),
        ("nobody", StatusCode::BAD_REQUEST),
        ("n1", StatusCode::OK),
    ] {
        let node = ids.get(name).map_or(name, String::as_str);
        let path = format!("{PATH}/of-{name}/_train?preference={node}");
        let (status, answer) = cluster
            .call(follower, Method::POST, &path, Some(&open))
            .await;
        assert_eq!(status, expected, "{name}: {answer}");
    }
}
