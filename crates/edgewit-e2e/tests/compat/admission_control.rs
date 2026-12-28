//! Admission control: the settings' refusals, and the numbers of a node. A busy node refuses work in Edgewit's own tests.
//! <https://docs.opensearch.org/3.10/tuning-your-cluster/availability-and-recovery/admission-control/>

use rstest::rstest;
use serde_json::{Value, json};

use crate::call::{ok, refused};

const WINDOW: &str = "node.resource.tracker.global_cpu_usage.window_duration";

#[rstest]
#[case::mode("admission_control.transport.mode", json!("enabled"), "Invalid AdmissionControlMode: enabled")]
#[case::mode_of_the_disk(
    "admission_control.transport.io_usage.mode_override",
    json!(true),
    "Invalid AdmissionControlMode: true"
)]
#[case::limit(
    "admission_control.search.cpu_usage.limit",
    json!("x"),
    "Failed to parse value [x] for setting [admission_control.search.cpu_usage.limit]"
)]
#[case::part_of_a_percent(
    "admission_control.indexing.io_usage.limit",
    json!(1.5),
    "Failed to parse value [1.5] for setting [admission_control.indexing.io_usage.limit]"
)]
#[case::window_without_a_unit(
    WINDOW,
    json!(200),
    "failed to parse setting [node.resource.tracker.global_cpu_usage.window_duration] with value [200] as a time value: unit is missing or unrecognized"
)]
#[case::window_below_zero(
    WINDOW,
    json!("-1"),
    "failed to parse value [-1] for setting [node.resource.tracker.global_cpu_usage.window_duration], must be >= [0ms]"
)]
#[tokio::test]
async fn a_value_that_cannot_be_is_refused(
    #[case] name: &str,
    #[case] value: Value,
    #[case] reason: &str,
) {
    let body = json!({"transient": {name: value}}).to_string();
    let expected = (
        400,
        "illegal_argument_exception".to_owned(),
        reason.to_owned(),
    );
    let refused = refused("PUT", "/_cluster/settings", Some(&body)).await;
    assert_eq!(refused, expected);
}

/// No test lets a node refuse work, so none is counted.
#[tokio::test]
async fn a_node_tells_what_it_refused() {
    let path = "/_nodes/stats/admission_control,resource_usage_stats";
    let answer = ok("GET", path, None).await;
    let (id, node) = answer["nodes"].as_object().unwrap().iter().next().unwrap();
    let nothing = json!({"transport": {"rejection_count": {}}});
    assert_eq!(node["admission_control"]["global_cpu_usage"], nothing);
    assert_eq!(node["admission_control"]["global_io_usage"], nothing);
    // Empty until the node has looked at itself for long enough.
    let used = &node["resource_usage_stats"];
    assert!(used.is_object());
    if let Some(used) = used.get(id) {
        assert!(used["timestamp"].is_u64());
        let io = &used["io_usage_stats"]["max_io_utilization_percent"];
        let shown = [
            &used["cpu_utilization_percent"],
            &used["memory_utilization_percent"],
            io,
        ];
        for percent in shown {
            let text = percent.as_str().unwrap();
            assert_eq!(text.split_once('.').unwrap().1.len(), 1, "{text}");
        }
    }
}
