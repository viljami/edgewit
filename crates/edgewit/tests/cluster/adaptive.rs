//! Adaptive replica selection in a cluster (ADR 0210): the node that coordinates searches learns how fast each node
//! answers, says so in its statistics, and stops choosing by it when it is told to.

use http::{Method, StatusCode};
use serde_json::{Value, json};

use super::{Cluster, ten_documents};

#[tokio::test(flavor = "multi_thread")]
async fn a_node_learns_how_fast_the_others_answer() {
    let cluster = Cluster::start().await;
    let at = cluster.node("c1");
    let settings = json!({"settings": {"number_of_shards": 1, "number_of_replicas": 2}});
    let (status, created) = cluster
        .call(at, Method::PUT, "/logs", Some(&settings.to_string()))
        .await;
    assert_eq!(status, StatusCode::OK, "{created}");
    let green = |health: &Value| health["status"] == "green";
    cluster.wait(at, "/_cluster/health", green).await;
    let bulk = "/logs/_bulk?refresh=true";
    cluster
        .call(at, Method::POST, bulk, Some(&ten_documents()))
        .await;

    let known = "/_nodes/_local/stats/adaptive_selection";
    let learned = |stats: &Value| -> Vec<Value> {
        let nodes = stats["nodes"].as_object().expect("nodes");
        let node = nodes.values().next().expect("this node");
        let section = node["adaptive_selection"].as_object();
        section.expect("a section").values().cloned().collect()
    };
    assert_eq!(learned(&cluster.get(at, known).await), [json!(null); 0]);
    for asked in 1..=3 {
        let found = cluster.get(at, "/logs/_search").await;
        assert_eq!(found["hits"]["total"]["value"], 10, "{found}");
        // Each search goes to a node nothing is known about, while there is one.
        let learned = learned(&cluster.get(at, known).await);
        assert_eq!(learned.len(), asked, "{learned:?}");
    }
    for node in learned(&cluster.get(at, known).await) {
        assert_eq!(node["outgoing_searches"], 0, "{node}");
        assert_eq!(node["avg_queue_size"], 0, "{node}");
        let (service, response) = (&node["avg_service_time_ns"], &node["avg_response_time_ns"]);
        assert!(service.as_u64() > Some(0), "{node}");
        assert!(response.as_u64() >= service.as_u64(), "{node}");
        assert!(node["rank"].is_string(), "{node}");
    }

    let off = json!({"transient": {"cluster.routing.use_adaptive_replica_selection": false}});
    let (status, answer) = cluster
        .call(
            at,
            Method::PUT,
            "/_cluster/settings",
            Some(&off.to_string()),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let found = cluster.get(at, "/logs/_search").await;
    assert_eq!(found["hits"]["total"]["value"], 10, "{found}");
}

/// `_only_nodes` takes ids, names, patterns and attributes; a shard none of them holds is refused as OpenSearch does.
#[tokio::test(flavor = "multi_thread")]
async fn only_the_nodes_a_search_names_are_read() {
    let place = ("node.attr.place".to_owned(), "at-{name}".to_owned());
    let cluster = Cluster::start_with(|_| vec![place]).await;
    let index = r#"{"settings":{"number_of_shards":1,"number_of_replicas":1,
        "index.routing.allocation.include._name":"n1,n2"}}"#;
    let at = cluster.logs(index).await;
    let nodes = cluster.get(at, "/_nodes/place:at-n2").await;
    let ids: Vec<&String> = nodes["nodes"].as_object().expect("nodes").keys().collect();
    let [id] = ids[..] else {
        panic!("one node: {nodes}");
    };

    for named in [id, "n2", "n3,n2", "*2", "place:at-n2", "n1,n2", "_all"] {
        let path = format!("/logs/_search?preference=_only_nodes:{named}");
        let found = cluster.get(at, &path).await;
        assert_eq!(found["hits"]["total"]["value"], 10, "{named}: {found}");
    }
    for named in ["n3", "nope", "place:at-n3"] {
        let path = format!("/logs/_search?preference=_only_nodes:{named}");
        let (status, refused) = cluster.call(at, Method::GET, &path, None).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");
        let reason = format!("no data nodes with criteria [{named}] found for shard: [logs][0]");
        assert_eq!(refused["error"]["reason"], reason);
    }
}
