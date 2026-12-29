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
    for (name, expected) in [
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
