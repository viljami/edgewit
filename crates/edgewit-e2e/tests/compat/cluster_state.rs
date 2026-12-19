//! `GET /_cluster/state[/{metric}[/{index}]]`.
//! <https://docs.opensearch.org/3.10/api-reference/cluster-api/cluster-state/>
//!
//! Other tests' indices may exist on the shared server, so only this test's own index is asserted.

use reqwest::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::{ok, refused},
    index::{delete_index_quietly, put_index, unique_name},
};

fn keys(value: &Value) -> Vec<&str> {
    let mut keys: Vec<&str> = value
        .as_object()
        .expect("object")
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    keys
}

#[rstest]
#[case::nothing("foo", &["cluster_name", "cluster_uuid"])]
#[case::version("version", &["cluster_name", "cluster_uuid", "state_uuid", "version"])]
#[case::manager(
    "master_node,cluster_manager_node",
    &["cluster_manager_node", "cluster_name", "cluster_uuid", "master_node"]
)]
#[case::nodes("nodes", &["cluster_name", "cluster_uuid", "nodes"])]
#[tokio::test]
async fn a_metric_selects_its_parts(#[case] metric: &str, #[case] expected: &[&str]) {
    let state = ok("GET", &format!("/_cluster/state/{metric}"), None).await;

    assert_eq!(keys(&state), expected, "{state}");
    if let Some(nodes) = state["nodes"].as_object() {
        for node in nodes.values() {
            assert_eq!(
                keys(node),
                ["attributes", "ephemeral_id", "name", "transport_address"],
                "{node}"
            );
        }
    }
}

#[tokio::test]
async fn the_metadata_and_routing_of_an_index() {
    let name = unique_name("cluster-state");
    let body = json!({
        "settings": {"number_of_shards": 2, "number_of_replicas": 0},
        "mappings": {"properties": {"a": {"type": "keyword"}}},
        "aliases": {format!("{name}-alias"): {}},
    });
    assert_eq!(put_index(&name, Some(&body)).await.status(), StatusCode::OK);

    let state = ok(
        "GET",
        &format!("/_cluster/state/metadata,routing_table,cluster_manager_node/{name}"),
        None,
    )
    .await;
    ok("POST", &format!("/{name}/_close"), None).await;
    let closed = ok(
        "GET",
        &format!("/_cluster/state/metadata,blocks/{name}"),
        None,
    )
    .await;

    delete_index_quietly(&name).await;
    let index = &state["metadata"]["indices"][&name];
    assert_eq!(index["state"], "open", "{index}");
    assert_eq!(
        index["mappings"]["_doc"]["properties"]["a"],
        json!({"type": "keyword"}),
        "{index}"
    );
    assert_eq!(
        index["aliases"],
        json!([format!("{name}-alias")]),
        "{index}"
    );
    assert_eq!(
        index["settings"]["index"]["number_of_shards"], "2",
        "{index}"
    );
    assert_eq!(
        index["primary_terms"].as_object().map(serde_json::Map::len),
        Some(2)
    );
    let shards = &state["routing_table"]["indices"][&name]["shards"];
    assert_eq!(keys(shards), ["0", "1"], "{shards}");
    for (number, copies) in shards.as_object().unwrap() {
        let [copy] = copies.as_array().unwrap().as_slice() else {
            panic!("one copy expected: {copies}");
        };
        assert_eq!(copy["state"], "STARTED", "{copy}");
        assert_eq!(copy["primary"], true, "{copy}");
        assert_eq!(copy["index"], name.as_str(), "{copy}");
        assert_eq!(copy["shard"].to_string(), *number, "{copy}");
        assert_eq!(copy["node"], state["cluster_manager_node"], "{copy}");
    }
    assert_eq!(
        closed["metadata"]["indices"][&name]["state"], "close",
        "{closed}"
    );
    assert_eq!(
        closed["blocks"]["indices"][&name]["4"]["description"], "index closed",
        "{closed}"
    );
}

#[tokio::test]
async fn a_missing_index_leaves_the_metadata_empty() {
    let state = ok(
        "GET",
        "/_cluster/state/metadata/cluster-state-no-such-index",
        None,
    )
    .await;

    assert_eq!(state["metadata"]["indices"], json!({}), "{state}");
}

#[tokio::test]
async fn an_unknown_parameter_is_refused() {
    let answer = refused("GET", "/_cluster/state?foo=1", None).await;

    assert_eq!(
        answer,
        (
            400,
            "illegal_argument_exception".to_owned(),
            "request [/_cluster/state] contains unrecognized parameter: [foo]".to_owned()
        )
    );
}
