//! `GET|POST /_cluster/allocation/explain` on a node outside a cluster (ADR 0059): the node holds every primary,
//! and a replica can go nowhere, as the `same_shard` decider says.

mod common;

use axum::http::StatusCode;
use common::{AppServer, server};
use rstest::rstest;
use serde_json::{Value, json};

async fn index(server: &AppServer, replicas: u32) {
    server
        .put("/logs")
        .json(&json!({"settings": {"number_of_shards": 1, "number_of_replicas": replicas}}))
        .await
        .assert_status_ok();
}

#[rstest]
#[tokio::test]
async fn the_first_unassigned_replica_is_explained_by_default(server: AppServer) {
    index(&server, 1).await;
    let body: Value = server.get("/_cluster/allocation/explain").await.json();
    assert_eq!(body["index"], "logs", "{body}");
    assert_eq!(body["shard"], 0);
    assert_eq!(body["primary"], false);
    assert_eq!(body["current_state"], "unassigned");
    assert_eq!(body["unassigned_info"]["reason"], "INDEX_CREATED");
    assert_eq!(body["can_allocate"], "no");
    assert_eq!(
        body["allocate_explanation"],
        "cannot allocate because allocation is not permitted to any of the nodes"
    );
    let nodes = body["node_allocation_decisions"].as_array().unwrap();
    assert_eq!(nodes.len(), 1, "{body}");
    assert_eq!(nodes[0]["node_decision"], "no");
    let deciders = nodes[0]["deciders"].as_array().unwrap();
    assert_eq!(deciders.len(), 1, "only the deciders that say no: {body}");
    assert_eq!(deciders[0]["decider"], "same_shard");
    assert_eq!(deciders[0]["decision"], "NO");
    let explanation = deciders[0]["explanation"].as_str().unwrap();
    assert!(
        explanation.starts_with(
            "a copy of this shard is already allocated to this node [[logs][0], node["
        ),
        "{explanation}"
    );
}

#[rstest]
#[tokio::test]
async fn yes_decisions_are_listed_when_asked_for(server: AppServer) {
    index(&server, 1).await;
    let body: Value = server
        .get("/_cluster/allocation/explain?include_yes_decisions=true")
        .await
        .json();
    let deciders = body["node_allocation_decisions"][0]["deciders"]
        .as_array()
        .unwrap();
    let names: Vec<&str> = deciders
        .iter()
        .filter_map(|decider| decider["decider"].as_str())
        .collect();
    assert_eq!(
        names,
        [
            "replica_after_primary_active",
            "enable",
            "same_shard",
            "filter",
            "disk_threshold",
            "shards_limit",
            "awareness"
        ]
    );
}

#[rstest]
#[tokio::test]
async fn a_started_primary_may_remain(server: AppServer) {
    index(&server, 1).await;
    let body: Value = server
        .post("/_cluster/allocation/explain")
        .json(&json!({"index": "logs", "shard": 0, "primary": true}))
        .await
        .json();
    assert_eq!(body["current_state"], "started", "{body}");
    assert_eq!(body["current_node"]["weight_ranking"], 1);
    assert_eq!(body["can_remain_on_current_node"], "yes");
    assert_eq!(body["can_rebalance_cluster"], "no");
    assert_eq!(
        body["can_rebalance_cluster_decisions"][0]["explanation"],
        "the cluster has unassigned shards and cluster setting [cluster.routing.allocation.allow_rebalance] is set \
         to [indices_all_active]"
    );
    assert_eq!(body["can_rebalance_to_other_node"], "no");
    assert_eq!(body["rebalance_explanation"], "rebalancing is not allowed");
    assert_eq!(body["node_allocation_decisions"], json!([]));
}

#[rstest]
#[case::nothing_unassigned(
    None,
    "illegal_argument_exception",
    "unable to find any unassigned shards to explain [ClusterAllocationExplainRequest[useAnyUnassignedShard=true,\
     includeYesDecisions?=false]"
)]
#[case::no_replica(
    Some(json!({"index": "logs", "shard": 0, "primary": false})),
    "illegal_argument_exception",
    "unable to find any shards to explain [ClusterAllocationExplainRequest[index=logs,shard=0,primary?=false,\
     includeYesDecisions?=false] in the routing table"
)]
#[case::missing_fields(
    Some(json!({"index": "logs"})),
    "action_request_validation_exception",
    "Validation Failed: 1: shard must be specified;2: primary must be specified;"
)]
#[case::unknown_field(
    Some(json!({"index": "logs", "shards": 0})),
    "x_content_parse_exception",
    "[cluster/allocation/explain] unknown field [shards]"
)]
#[tokio::test]
async fn what_cannot_be_explained_is_a_400(
    server: AppServer,
    #[case] request: Option<Value>,
    #[case] kind: &str,
    #[case] reason: &str,
) {
    index(&server, 0).await;
    let call = server.post("/_cluster/allocation/explain");
    let call = match request {
        Some(request) => call.json(&request),
        None => call,
    };
    let response = call.expect_failure().await;
    response.assert_status(StatusCode::BAD_REQUEST);
    let body: Value = response.json();
    assert_eq!(body["error"]["type"], kind, "{body}");
    assert_eq!(body["error"]["reason"], reason, "{body}");
}

#[rstest]
#[tokio::test]
async fn a_missing_index_is_a_404(server: AppServer) {
    let response = server
        .post("/_cluster/allocation/explain")
        .json(&json!({"index": "missing", "shard": 0, "primary": true}))
        .expect_failure()
        .await;
    response.assert_status(StatusCode::NOT_FOUND);
    let body: Value = response.json();
    assert_eq!(body["error"]["type"], "index_not_found_exception", "{body}");
}
