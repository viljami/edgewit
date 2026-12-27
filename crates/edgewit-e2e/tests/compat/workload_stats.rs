//! `GET /_wlm/stats` and `GET /_list/wlm_stats`: what the nodes counted of the workload groups. Making groups needs a plugin
//! that OpenSearch's default distribution lacks, so there is only the group of the searches without one.
//! <https://docs.opensearch.org/3.10/tuning-your-cluster/availability-and-recovery/workload-management/workload-management-stats-api/>

use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::{ok, refused},
    response::get,
};

const GROUP: &str = "DEFAULT_WORKLOAD_GROUP";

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

#[rstest]
#[case::all("/_wlm/stats")]
#[case::of_a_group("/_wlm/stats/DEFAULT_WORKLOAD_GROUP")]
#[case::on_a_node("/_wlm/_local/stats")]
#[case::of_a_group_on_a_node("/_wlm/_local/stats/DEFAULT_WORKLOAD_GROUP")]
#[tokio::test]
async fn a_node_tells_what_it_counted(#[case] path: &str) {
    let mut answer = ok("GET", path, None).await;
    let answer = answer.as_object_mut().unwrap();
    assert!(answer.remove("cluster_name").unwrap().is_string());
    let nodes = json!({"total": 1, "successful": 1, "failed": 0});
    assert_eq!(answer.remove("_nodes"), Some(nodes));
    let counted: Vec<&Value> = answer.values().collect();
    let [node] = counted.as_slice() else {
        panic!("one node expected: {counted:?}");
    };
    let resource = json!({"current_usage": null, "cancellations": null, "rejections": null});
    let expected = json!({
        "total_completions": null, "total_rejections": null, "total_cancellations": null, "total_throttled": null,
        "total_would_throttle": null, "cpu": resource, "memory": resource,
    });
    assert_eq!(names(&node["workload_groups"][GROUP]), expected);
}

#[tokio::test]
async fn a_node_does_not_know_a_group_that_there_is_not() {
    let answer = ok("GET", "/_wlm/stats/nope", None).await;
    let nodes = &answer["_nodes"];
    assert_eq!(
        (&nodes["successful"], &nodes["failed"]),
        (&json!(0), &json!(1))
    );
    let cause = json!({"type": "resource_not_found_exception", "reason": "WorkloadGroup with id nope does not exist"});
    assert_eq!(nodes["failures"][0]["caused_by"], cause);
}

#[rstest]
#[case::size("size=0", "Invalid value for 'size'. Allowed range: 1 to 100")]
#[case::sort(
    "sort=x",
    "Invalid value for 'sort'. Allowed: 'node_id', 'workload_group'"
)]
#[case::order("order=x", "Invalid value for 'order'. Allowed: 'asc', 'desc'")]
#[tokio::test]
async fn a_page_that_cannot_be_is_refused(
    #[case] query: &str,
    #[case] reason: &str,
    #[values("/_wlm/stats", "/_list/wlm_stats")] path: &str,
) {
    let expected = (400, "parse_exception".to_owned(), reason.to_owned());
    let path = format!("{path}?{query}");
    assert_eq!(refused("GET", &path, None).await, expected);
}

/// The cells of the lines of a table.
async fn table(path: &str) -> Vec<Vec<String>> {
    let text = get(path).await.text().await.unwrap();
    let cells = |line: &str| line.split_whitespace().map(str::to_owned).collect();
    text.lines().map(cells).collect()
}

#[tokio::test]
async fn the_counts_are_a_table() {
    let path = "/_list/wlm_stats/_local/stats/DEFAULT_WORKLOAD_GROUP?v&format=text";
    let lines = table(path).await;
    let names = "NODE_ID | WORKLOAD_GROUP_ID | TOTAL_COMPLETIONS | TOTAL_REJECTIONS | TOTAL_CANCELLATIONS | \
                 TOTAL_THROTTLED | TOTAL_WOULD_THROTTLE | CPU_USAGE | MEMORY_USAGE";
    assert_eq!(lines[0].join(" "), names);
    assert_eq!((lines[1].len(), lines[1][2].as_str()), (17, GROUP));
    assert_eq!(
        lines[2].join(" "),
        "No more pages available | - | - | - | - | - | - | - | -"
    );
}
