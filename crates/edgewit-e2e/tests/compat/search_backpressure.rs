//! Search backpressure: the settings' refusals, and the numbers of a node. A search is stopped in Edgewit's own tests.
//! <https://docs.opensearch.org/3.10/tuning-your-cluster/availability-and-recovery/search-backpressure/>

use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::{ok, refused},
    cluster_settings::{lock, set},
};

const MODE: &str = "search_backpressure.mode";

#[rstest]
#[case::mode("mode", json!("enabled"), "Invalid SearchBackpressureMode: enabled")]
#[case::ratio_of_zero("cancellation_ratio", json!(0), "search_backpressure.cancellation_ratio must be > 0")]
#[case::ratio_above_one(
    "search_task.cancellation_ratio",
    json!(1.5),
    "search_backpressure.search_task.cancellation_ratio must be <= 1.0"
)]
#[case::rate(
    "search_shard_task.cancellation_rate",
    json!(-1),
    "search_backpressure.search_shard_task.cancellation_rate must be > 0"
)]
#[case::burst(
    "cancellation_burst",
    json!(0.5),
    "Failed to parse value [0.5] for setting [search_backpressure.cancellation_burst] must be >= 1.0"
)]
#[case::endless_burst(
    "cancellation_burst",
    json!("Infinity"),
    "Failed to parse value [Infinity] for setting [search_backpressure.cancellation_burst] must be <= 1.7976931348623157E308"
)]
#[case::breaches(
    "node_duress.num_successive_breaches",
    json!(0),
    "Failed to parse value [0] for setting [search_backpressure.node_duress.num_successive_breaches] must be >= 1"
)]
#[case::share_above_one(
    "node_duress.cpu_threshold",
    json!(1.5),
    "Failed to parse value [1.5] for setting [search_backpressure.node_duress.cpu_threshold] must be <= 1.0"
)]
#[case::share_below_zero(
    "search_task.heap_percent_threshold",
    json!(-1),
    "Failed to parse value [-1] for setting [search_backpressure.search_task.heap_percent_threshold] must be >= 0.0"
)]
#[case::no_number(
    "search_task.cancellation_rate",
    json!("x"),
    "Failed to parse value [x] for setting [search_backpressure.search_task.cancellation_rate]"
)]
#[case::time(
    "search_shard_task.elapsed_time_millis_threshold",
    json!(-1),
    "Failed to parse value [-1] for setting [search_backpressure.search_shard_task.elapsed_time_millis_threshold] must be >= 0"
)]
#[case::window(
    "search_task.heap_moving_average_window_size",
    json!(0),
    "Failed to parse value [0] for setting [search_backpressure.search_task.heap_moving_average_window_size] must be >= 1"
)]
#[tokio::test]
async fn a_value_that_cannot_be_is_refused(
    #[case] name: &str,
    #[case] value: Value,
    #[case] reason: &str,
) {
    let name = format!("search_backpressure.{name}");
    let body = json!({"transient": {name: value}}).to_string();
    let expected = (
        400,
        "illegal_argument_exception".to_owned(),
        reason.to_owned(),
    );
    let refused = refused("PUT", "/_cluster/settings", Some(&body)).await;
    assert_eq!(refused, expected);
}

/// The names at every depth.
fn names(value: &Value) -> Value {
    match value {
        Value::Object(inner) => inner
            .iter()
            .map(|(name, value)| (name.clone(), names(value)))
            .collect(),
        _ => Value::Null,
    }
}

#[tokio::test]
async fn a_node_tells_what_it_stopped() {
    let _lock = lock().await;
    set(MODE, &json!("Enforced")).await;
    let answer = ok("GET", "/_nodes/stats/search_backpressure", None).await;
    set(MODE, &Value::Null).await;
    let nodes = answer["nodes"].as_object().unwrap();
    let numbers = &nodes.values().next().unwrap()["search_backpressure"];
    assert_eq!(numbers["mode"], "enforced");
    let times =
        json!({"cancellation_count": null, "current_max_millis": null, "current_avg_millis": null});
    let task = json!({
        "resource_tracker_stats": {
            "cpu_usage_tracker": times,
            "elapsed_time_tracker": times,
            "heap_usage_tracker": {
                "cancellation_count": null, "current_max_bytes": null, "current_avg_bytes": null, "rolling_avg_bytes": null,
            },
        },
        "completion_count": null,
        "cancellation_stats": {"cancellation_count": null, "cancellation_limit_reached_count": null},
    });
    let expected = json!({"search_task": task, "search_shard_task": task, "mode": null});
    assert_eq!(names(numbers), expected);
}
