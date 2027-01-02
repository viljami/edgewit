//! The node and cluster APIs a one-node cluster answers: `GET /_nodes`, `GET` and `PUT /_cluster/settings`, and a
//! health wait that cannot be met while a replica is unassigned.
//! <https://docs.opensearch.org/3.10/api-reference/nodes-apis/nodes-info/>
//! <https://docs.opensearch.org/3.10/api-reference/cluster-api/cluster-settings/>

use edgewit_e2e::opensearch_version;
use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::{
    call::{call, ok, refused},
    index::{delete_index_quietly, put_index, unique_name},
};

/// The one node of a `_nodes` answer, after checking the header.
fn only_node(answer: &Value) -> &Value {
    assert_eq!(
        answer["_nodes"],
        json!({"total": 1, "successful": 1, "failed": 0}),
        "{answer}"
    );
    assert!(answer["cluster_name"].is_string(), "{answer}");
    let nodes = answer["nodes"].as_object().expect("nodes");
    assert_eq!(nodes.len(), 1, "{answer}");
    nodes.values().next().unwrap()
}

#[tokio::test]
async fn nodes_info_describes_the_node() {
    let all = ok("GET", "/_nodes", None).await;
    let http = ok("GET", "/_nodes/_local/http", None).await;
    let by_metric = ok("GET", "/_nodes/settings", None).await;
    let nobody = ok("GET", &format!("/_nodes/{}", unique_name("nobody")), None).await;

    let node = only_node(&all);
    assert_eq!(node["version"], json!(opensearch_version()), "{node}");
    for field in [
        "name",
        "transport_address",
        "host",
        "ip",
        "build_type",
        "build_hash",
    ] {
        assert!(node[field].is_string(), "{field} in {node}");
    }
    let roles: Vec<&str> = node["roles"]
        .as_array()
        .expect("roles")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(
        roles.contains(&"data") && roles.contains(&"cluster_manager"),
        "{node}"
    );
    assert!(node["http"]["publish_address"].is_string(), "{node}");
    assert!(
        node["http"]["max_content_length_in_bytes"].is_u64(),
        "{node}"
    );
    assert_eq!(
        node["settings"]["cluster"]["name"], all["cluster_name"],
        "{node}"
    );

    let http = only_node(&http);
    assert!(http["http"].is_object(), "{http}");
    assert!(http.get("settings").is_none(), "{http}");
    let by_metric = only_node(&by_metric);
    assert!(by_metric["settings"].is_object(), "{by_metric}");
    assert!(by_metric.get("http").is_none(), "{by_metric}");
    assert_eq!(nobody["_nodes"]["total"], 0, "{nobody}");
    assert_eq!(nobody["nodes"], json!({}), "{nobody}");
}

/// OpenSearch ignores a metric it does not know; with one name alone, the name is read as a node's.
#[tokio::test]
async fn nodes_info_ignores_an_unknown_metric() {
    let known_and_unknown = ok("GET", "/_nodes/_all/http,bogus", None).await;
    let unknown_alone = ok("GET", "/_nodes/http,bogus", None).await;

    let node = only_node(&known_and_unknown);
    assert!(node["http"].is_object(), "{node}");
    assert!(node.get("settings").is_none(), "{node}");
    assert_eq!(unknown_alone["_nodes"]["total"], 0, "{unknown_alone}");
}

#[tokio::test]
async fn cluster_settings_are_set_shown_and_removed() {
    let _settings = crate::cluster_settings::lock().await;
    let set = ok(
        "PUT",
        "/_cluster/settings",
        Some(r#"{"transient":{"search.max_buckets":20000}}"#),
    )
    .await;
    let shown = ok("GET", "/_cluster/settings?flat_settings=true", None).await;
    let removed = ok(
        "PUT",
        "/_cluster/settings",
        Some(r#"{"transient":{"search":{"max_buckets":null}}}"#),
    )
    .await;
    let after = ok("GET", "/_cluster/settings", None).await;
    let unknown = refused(
        "PUT",
        "/_cluster/settings",
        Some(r#"{"persistent":{"edgewit.no_such_setting":1}}"#),
    )
    .await;

    assert_eq!(
        set,
        json!({"acknowledged": true, "persistent": {}, "transient": {"search": {"max_buckets": "20000"}}})
    );
    assert_eq!(shown["transient"]["search.max_buckets"], "20000", "{shown}");
    assert_eq!(
        removed,
        json!({"acknowledged": true, "persistent": {}, "transient": {}})
    );
    assert!(after["transient"].get("search").is_none(), "{after}");
    assert_eq!(
        unknown,
        (
            400,
            "settings_exception".to_owned(),
            "persistent setting [edgewit.no_such_setting], not recognized".to_owned()
        )
    );
}

/// Those of the security plugin are there while security is off too. One of them is kept for good or not at all.
#[tokio::test]
async fn settings_of_security_are_known_without_it() {
    const LIFTS: &str = "plugins.security.dfm_empty_overrides_all";
    const BLOCKS: &str = "plugins.security.dls.write_blocked";
    let set = |section: &str, name: &str, value: Value| {
        let body = json!({section: {name: value}}).to_string();
        async move { call("PUT", "/_cluster/settings", Some(&body)).await }
    };
    let all = "/_cluster/settings?include_defaults=true&flat_settings=true";

    let (_, shown) = call("GET", all, None).await;
    let refused = [
        set("transient", LIFTS, json!(true)).await,
        set("transient", LIFTS, Value::Null).await,
    ];
    let taken = [
        set("persistent", LIFTS, json!(true)).await,
        set("persistent", LIFTS, Value::Null).await,
        set("transient", BLOCKS, json!(true)).await,
        set("transient", BLOCKS, Value::Null).await,
    ];

    for name in [LIFTS, BLOCKS] {
        assert_eq!(shown["defaults"][name], "false");
    }
    for (status, answer) in refused {
        assert_eq!(status, StatusCode::BAD_REQUEST);
        let error = &answer["error"];
        assert_eq!(error["type"], "illegal_argument_exception");
        assert_eq!(
            error["reason"],
            format!("sensitive setting [{LIFTS}] must be updated using persistent settings")
        );
    }
    for (status, answer) in taken {
        assert_eq!(status, StatusCode::OK, "{answer}");
    }
}

/// One node cannot assign a replica, so a wait for green ends with the timeout: 408 and `timed_out`.
#[tokio::test]
async fn waiting_for_green_times_out_while_a_replica_is_unassigned() {
    let name = unique_name("health-replica");
    let body = json!({"settings": {"number_of_replicas": 1}});
    assert_eq!(put_index(&name, Some(&body)).await.status(), StatusCode::OK);

    // Of this index alone: another test may be creating one, whose shards are not started yet.
    let path = format!("/_cluster/health/{name}?wait_for_status=green&timeout=1s");
    let (status, health) = call("GET", &path, None).await;

    delete_index_quietly(&name).await;
    assert_eq!(status, StatusCode::REQUEST_TIMEOUT, "{health}");
    assert_eq!(health["timed_out"], true, "{health}");
    assert_eq!(health["status"], "yellow", "{health}");
    assert!(
        health["unassigned_shards"].as_u64().unwrap() >= 1,
        "{health}"
    );
}

/// A value a setting does not take is refused with OpenSearch's wording, which differs by the kind of setting.
#[rstest::rstest]
#[case::boolean(
    r#"{"persistent":{"action.destructive_requires_name":"yes"}}"#,
    "Failed to parse value [yes] as only [true] or [false] are allowed."
)]
#[case::below_minimum(
    r#"{"persistent":{"cluster.max_shards_per_node":0}}"#,
    "Failed to parse value [0] for setting [cluster.max_shards_per_node] must be >= 1"
)]
#[case::not_a_number(
    r#"{"persistent":{"search.max_buckets":"many"}}"#,
    "Failed to parse value [many] for setting [search.max_buckets]"
)]
#[case::allocation(
    r#"{"persistent":{"cluster.routing.allocation.enable":"some"}}"#,
    "Illegal allocation.enable value [SOME]"
)]
#[case::rebalance(
    r#"{"persistent":{"cluster.routing.rebalance.enable":"x"}}"#,
    "Illegal rebalance.enable value [X]"
)]
#[case::time(
    r#"{"persistent":{"search.default_search_timeout":"zz"}}"#,
    "failed to parse setting [search.default_search_timeout] with value [zz] as a time value: unit is missing or unrecognized"
)]
#[tokio::test]
async fn a_value_a_setting_does_not_take_is_refused(#[case] body: &str, #[case] reason: &str) {
    assert_eq!(
        refused("PUT", "/_cluster/settings", Some(body)).await,
        (
            400,
            "illegal_argument_exception".to_owned(),
            reason.to_owned()
        )
    );
}
