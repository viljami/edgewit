//! What the settings that say how copies are spread over the nodes take.
//! <https://docs.opensearch.org/3.10/install-and-configure/configuring-opensearch/cluster-settings/>

use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::{ok, refused},
    cluster_settings::{lock, set},
};

const PREFIX: &str = "cluster.routing.allocation";

#[rstest]
#[case::weight_of_a_copy(
    "balance.shard",
    "-1",
    "Failed to parse value [-1] for setting [{}] must be >= 0.0"
)]
#[case::no_number("balance.index", "x", "Failed to parse value [x] for setting [{}]")]
#[case::threshold(
    "balance.threshold",
    "-0.1",
    "Failed to parse value [-0.1] for setting [{}] must be >= 0.0"
)]
#[case::primaries_of_an_index(
    "balance.prefer_primary",
    "x",
    "Failed to parse value [x] as only [true] or [false] are allowed."
)]
#[case::primaries(
    "rebalance.primary.enable",
    "x",
    "Failed to parse value [x] as only [true] or [false] are allowed."
)]
#[case::buffer(
    "rebalance.primary.buffer",
    "-1",
    "Failed to parse value [-1] for setting [{}] must be >= 0.0"
)]
#[case::penalty(
    "primary_constraint.threshold",
    "-1",
    "Failed to parse value [-1] for setting [{}] must be >= 0"
)]
#[case::when(
    "allow_rebalance",
    "x",
    "Illegal value for {\n  \"key\" : \"cluster.routing.allocation.allow_rebalance\",\n  \"properties\" : [\n    \"Dynamic\",\n    \"NodeScope\"\n  ],\n  \"is_group_setting\" : false,\n  \"default\" : \"indices_all_active\"\n}: x"
)]
#[case::how_many(
    "cluster_concurrent_rebalance",
    "-2",
    "Failed to parse value [-2] for setting [{}] must be >= -1"
)]
#[case::first(
    "shard_movement_strategy",
    "x",
    "Illegal allocation.shard_movement_strategy value [X]"
)]
#[case::primary_first(
    "move.primary_first",
    "x",
    "Failed to parse value [x] as only [true] or [false] are allowed."
)]
#[case::copies(
    "node_concurrent_recoveries",
    "-1",
    "Failed to parse value [-1] for setting [{}] must be >= 0"
)]
#[case::copies_taken(
    "node_concurrent_incoming_recoveries",
    "-1",
    "Failed to parse value [-1] for setting [{}] must be >= 0"
)]
#[case::copies_sent(
    "node_concurrent_outgoing_recoveries",
    "-1",
    "Failed to parse value [-1] for setting [{}] must be >= 0"
)]
#[case::copies_in_the_cluster(
    "cluster_concurrent_recoveries",
    "-2",
    "Failed to parse value [-2] for setting [{}] must be >= -1"
)]
#[case::one_host(
    "same_shard.host",
    "x",
    "Failed to parse value [x] as only [true] or [false] are allowed."
)]
#[case::zones(
    "awareness.balance",
    "x",
    "Failed to parse value [x] as only [true] or [false] are allowed."
)]
#[case::delay(
    "unassigned.node_left.delayed_timeout",
    "-1",
    "failed to parse value [-1] for setting [{}], must be >= [0ms]"
)]
#[case::delay_without_a_unit(
    "unassigned.node_left.delayed_timeout",
    "x",
    "failed to parse setting [{}] with value [x] as a time value: unit is missing or unrecognized"
)]
#[tokio::test]
async fn a_setting_refuses(#[case] name: &str, #[case] value: &str, #[case] reason: &str) {
    let name = format!("{PREFIX}.{name}");
    let body = json!({"transient": {(name.clone()): value}}).to_string();
    let answer = refused("PUT", "/_cluster/settings", Some(&body)).await;
    let expected = "illegal_argument_exception".to_owned();
    assert_eq!(answer, (400, expected, reason.replace("{}", &name)));
}

#[tokio::test]
async fn a_copy_weighs_something() {
    let body = json!({"transient": {(format!("{PREFIX}.balance")): {"shard": 0, "index": "0.0"}}});
    let answer = refused("PUT", "/_cluster/settings", Some(&body.to_string())).await;
    let reason = "Balance factors [cluster.routing.allocation.balance.index] and \
                  [cluster.routing.allocation.balance.shard] must sum to a value greater than zero but was [0.0]";
    let expected = "illegal_argument_exception".to_owned();
    assert_eq!(answer, (400, expected, reason.to_owned()));
}

/// On one node none of them moves a copy.
#[rstest]
#[case::always("allow_rebalance", json!("ALWAYS"), "ALWAYS")]
#[case::another_spelling("allow_rebalance", json!("indicesPrimariesActive"), "indicesPrimariesActive")]
#[case::no_limit("cluster_concurrent_rebalance", json!(-1), "-1")]
#[case::first("shard_movement_strategy", json!("PRIMARY_FIRST"), "PRIMARY_FIRST")]
#[case::weight("balance.shard", json!(2.5), "2.5")]
#[case::primaries("balance.prefer_primary", json!(true), "true")]
#[case::delay("unassigned.node_left.delayed_timeout", json!("30s"), "30s")]
#[tokio::test]
async fn a_setting_is_kept_as_written(
    #[case] name: &str,
    #[case] value: Value,
    #[case] shown: &str,
) {
    let _alone = lock().await;
    let name = format!("{PREFIX}.{name}");
    set(&name, &value).await;
    let settings = ok("GET", "/_cluster/settings?flat_settings=true", None).await;
    set(&name, &Value::Null).await;
    assert_eq!(settings["persistent"][&name], shown);
}

#[tokio::test]
async fn the_defaults_are_those_of_opensearch() {
    let path = "/_cluster/settings?include_defaults=true&flat_settings=true";
    let defaults = &ok("GET", path, None).await["defaults"];
    assert_eq!(defaults["indices.replication.max_bytes_per_sec"], "-1b");
    for (name, expected) in [
        ("cluster_concurrent_recoveries", "-1"),
        ("balance.shard", "0.45"),
        ("balance.index", "0.55"),
        ("balance.threshold", "1.0"),
        ("primary_constraint.threshold", "10"),
        ("rebalance.primary.buffer", "0.1"),
        ("same_shard.host", "false"),
        ("move.primary_first", "false"),
        ("awareness.balance", "false"),
    ] {
        assert_eq!(defaults[format!("{PREFIX}.{name}")], expected, "{name}");
    }
}

#[rstest]
#[case::no_unit(
    "5",
    "failed to parse setting [{}] with value [5] as a size in bytes: unit is missing or unrecognized"
)]
#[case::below_zero(
    "-2mb",
    "failed to parse setting [{}] with value [-2mb] as a size in bytes"
)]
#[case::a_part(
    "1.5mb",
    "Failed to parse bytes value [1.5mb]. Fractional bytes values have been deprecated since Legacy 6.2. Use \
     non-fractional bytes values instead: found for setting [{}]"
)]
#[tokio::test]
async fn a_speed_is_a_size(
    #[values("recovery", "replication")] of: &str,
    #[case] value: &str,
    #[case] reason: &str,
) {
    let rate = format!("indices.{of}.max_bytes_per_sec");
    let body = json!({"persistent": {(rate.clone()): value}}).to_string();
    let (status, kind, said) = refused("PUT", "/_cluster/settings", Some(&body)).await;
    assert_eq!(
        (status, kind.as_str(), said),
        (
            400,
            "illegal_argument_exception",
            reason.replace("{}", &rate)
        )
    );
}

/// One setting is the default of two.
#[tokio::test]
async fn how_many_copies_are_made_at_once() {
    let _turn = lock().await;
    let name = |which: &str| format!("{PREFIX}.node_concurrent_{which}recoveries");
    set(&name(""), &json!(3)).await;
    set(&name("incoming_"), &json!(5)).await;
    let shown = ok(
        "GET",
        "/_cluster/settings?include_defaults&flat_settings",
        None,
    )
    .await;
    assert_eq!(shown["persistent"][name("")], "3");
    assert_eq!(shown["persistent"][name("incoming_")], "5");
    assert_eq!(shown["defaults"][name("outgoing_")], "3");
    set(&name(""), &Value::Null).await;
    set(&name("incoming_"), &Value::Null).await;
}
