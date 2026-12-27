//! What is asked of each node of a cluster, and pages of its indices and shards (ADR 0397).

use http::{Method, StatusCode};
use serde_json::{Value, json};

use super::{Cluster, REPLICATED, secured};

/// The names of the nodes in `answer`, in order.
fn names(answer: &Value) -> Vec<&str> {
    let nodes = answer["nodes"].as_object().unwrap().values();
    let mut names: Vec<_> = nodes.map(|node| node["name"].as_str().unwrap()).collect();
    names.sort_unstable();
    names
}

#[tokio::test(flavor = "multi_thread")]
async fn each_node_answers_for_itself() {
    let cluster = Cluster::start().await;
    let at = cluster.logs(REPLICATED).await;

    let validated = "/logs/_validate/query";
    cluster.get(at, validated).await;
    cluster.get(at, validated).await;
    let usage = cluster.get(at, "/_nodes/usage/rest_actions").await;
    assert_eq!(
        usage["_nodes"],
        json!({"total": 4, "successful": 4, "failed": 0})
    );
    // Only the node that a client called counts it.
    let nodes = usage["nodes"].as_object().unwrap().values();
    let counts = nodes.filter_map(|node| node["rest_actions"].get("validate_query_action"));
    assert_eq!(counts.collect::<Vec<_>>(), [2], "{usage}");

    let vectors = cluster.get(at, "/_plugins/_knn/stats").await;
    assert_eq!(vectors["_nodes"], usage["_nodes"]);
    let named = "/_plugins/_knn/n1,n2/stats/hit_count";
    let named = cluster.get(at, named).await;
    let counts = named["nodes"].as_object().unwrap().values();
    assert_eq!(counts.collect::<Vec<_>>(), [&json!({"hit_count": 0}); 2]);
    let dangling = cluster.get(at, "/_dangling").await;
    assert_eq!(dangling["_nodes"], usage["_nodes"]);

    let path = "/_nodes/data:true/reload_secure_settings";
    let body = Some(r#"{"secure_settings_password": "changeme"}"#);
    let (_, reloaded) = cluster.call(at, Method::POST, path, body).await;
    assert_eq!(names(&reloaded), ["n1", "n2", "n3"]);
    for node in reloaded["nodes"].as_object().unwrap().values() {
        assert_eq!(node["reload_exception"]["type"], "security_exception");
    }
    let bad = cluster.call(at, Method::POST, path, Some("[]")).await;
    assert_eq!(bad.0, StatusCode::BAD_REQUEST, "{}", bad.1);

    let info = cluster.get(at, "/_nodes/n1,n2/info/http").await;
    assert_eq!(names(&info), ["n1", "n2"]);

    for (path, count) in [
        ("/_nodes/hot_threads?interval=10ms", 4),
        ("/_nodes/n1,n3/hot_threads?interval=10ms", 2),
        ("/_cluster/nodes/hot_threads?interval=10ms", 4),
        ("/_nodes/nothing/hot_threads?interval=10ms", 0),
    ] {
        let (status, text) = cluster.call(at, Method::GET, path, None).await;
        assert_eq!(status, StatusCode::OK, "{text}");
        let nodes = text.as_str().unwrap_or_default().matches("::: {").count();
        assert_eq!(nodes, count, "{path}: {text}");
    }
    let refused = cluster
        .call(at, Method::GET, "/_nodes/hot_threads?threads=x", None)
        .await;
    assert_eq!(refused.0, StatusCode::BAD_REQUEST);
}

#[tokio::test(flavor = "multi_thread")]
async fn analyzers_are_refreshed_on_every_copy() {
    let cluster = Cluster::start().await;
    let at = cluster.node("c1");
    let filter = json!({"type": "synonym", "synonyms": ["car, auto"], "updateable": true});
    let analyzer = json!({"tokenizer": "standard", "filter": ["later"]});
    let analysis = json!({"filter": {"later": filter}, "analyzer": {"find": analyzer}});
    let settings = json!({"number_of_shards": 3, "number_of_replicas": 1, "analysis": analysis});
    let body = json!({"settings": settings}).to_string();
    let (status, created) = cluster.call(at, Method::PUT, "/cars", Some(&body)).await;
    assert_eq!(status, StatusCode::OK, "{created}");
    let green = "/_cluster/health/cars?wait_for_status=green";
    cluster
        .wait(at, green, |health| health["status"] == "green")
        .await;

    let path = "/_plugins/_refresh_search_analyzers/cars";
    let expected = json!({
        "_shards": {"total": 6, "successful": 6, "failed": 0},
        "successful_refresh_details": [{"index": "cars", "refreshed_analyzers": ["find"]}],
    });
    for at in [at, cluster.node("n1")] {
        let answer = cluster.call(at, Method::POST, path, None).await;
        assert_eq!(answer, (StatusCode::OK, expected.clone()));
    }

    let page = cluster
        .get(at, "/_list/shards/cars?format=json&h=shard,prirep,state")
        .await;
    let rows: Vec<Value> = ["0", "1", "2"]
        .iter()
        .flat_map(|shard| {
            ["p", "r"].map(|copy| json!({"shard": shard, "prirep": copy, "state": "STARTED"}))
        })
        .collect();
    assert_eq!(page, json!({"next_token": null, "shards": rows}));
    let page = cluster
        .get(at, "/_list/indices?format=json&h=index,pri,health")
        .await;
    let row = json!({"index": "cars", "pri": "3", "health": "green"});
    assert_eq!(page, json!({"next_token": null, "indices": [row]}));
}

/// The certificates that the nodes show each other (ADR 0399). Only a node that is asked reads its own again.
#[tokio::test(flavor = "multi_thread")]
async fn an_administrator_sees_the_certificates_of_all_nodes() {
    let mut cluster = Cluster::start_as(secured::secured, Some(secured::login("admin"))).await;
    cluster.auth = Some(secured::login("uhura"));
    let path = "/_plugins/_security/api/certificates";

    let all = cluster.get(0, path).await;
    assert_eq!(names(&all), ["c1", "n1", "n2", "n3"]);
    for node in all["nodes"].as_object().unwrap().values() {
        let shown = &node["certificates"];
        assert_eq!(shown["http"], json!([]));
        let [authority, own] = shown["transport"].as_array().unwrap().as_slice() else {
            panic!("{shown}")
        };
        assert_eq!(authority["has_private_key"], false);
        assert_eq!(own["san"], "[[7, 127.0.0.1]]");
    }
    let one = cluster.get(0, &format!("{path}/n2?cert_type=http")).await;
    assert_eq!(names(&one), ["n2"]);

    let reload = "/_plugins/_security/api/ssl/transport/reloadcerts";
    let (status, answer) = cluster.call(1, Method::PUT, reload, None).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer, json!({"message": "updated transport certs"}));
    assert_eq!(names(&cluster.get(1, path).await).len(), 4);
}
