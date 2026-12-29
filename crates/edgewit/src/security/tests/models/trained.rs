//! Algorithms that learn from rows (ADR 0484) read only what the caller may read.

use rstest::rstest;
use serde_json::{Value, json};

use super::super::teams::Teams;

const TRAIN: &str = "POST /_plugins/_ml/_train_predict/kmeans";

fn rows(index: &str, field: &str) -> Value {
    json!({"input_query": {"_source": [field]}, "input_index": [index]})
}

/// A node on which `ann` may read `logs` and `sums`, but not `private`.
async fn node() -> Teams {
    let teams = Teams::start().await;
    for index in ["private", "sums"] {
        let write = format!("PUT /{index}/_doc/1?refresh=true");
        teams.ok("admin", &write, Some(json!({"a": 1.5}))).await;
    }
    teams
}

#[tokio::test]
async fn an_index_that_may_be_read_can_be_learned_from() {
    let node = node().await;
    let answer = node.ok("ann", TRAIN, Some(rows("sums", "a"))).await;
    assert_eq!(
        answer["prediction_result"]["rows"][0]["values"][0]["value"],
        0
    );
    let everything = node.ok("admin", TRAIN, Some(rows("private", "a"))).await;
    assert_eq!(everything["status"], "COMPLETED");
}

#[rstest]
#[case::learn("POST /_plugins/_ml/_train_predict/kmeans")]
#[case::keep("POST /_plugins/_ml/_train/kmeans")]
#[tokio::test]
async fn an_index_that_may_not_be_read_cannot(#[case] request: &str) {
    let node = node().await;
    let (status, answer) = node.call("ann", request, Some(rows("private", "a"))).await;
    assert_eq!(status, 403, "{answer}");
    let reason = answer["error"]["reason"].as_str().unwrap_or_default();
    assert!(
        reason.starts_with("no permissions for [indices:data/read/search]"),
        "{reason}"
    );
    assert_eq!(answer["error"]["type"], "security_exception");
}

/// The body of an `_execute` about a change of `a` in `index`.
fn change(index: &str) -> Value {
    json!({"index_name": index, "attribute_field_names": ["a"], "time_field_name": "a", "start_time": 0, "end_time": 10,
        "min_time_interval": 1, "num_outputs": 1, "aggregations": [{"s": {"sum": {"field": "a"}}}]})
}

#[rstest]
#[case::may_be_read("sums", 200)]
#[case::may_not("private", 403)]
#[tokio::test]
async fn a_change_is_looked_for_only_where_the_caller_may_read(
    #[case] index: &str,
    #[case] expected: u16,
) {
    let node = node().await;
    let ask = "POST /_plugins/_ml/_execute/anomaly_localization";
    let (status, answer) = node.call("ann", ask, Some(change(index))).await;
    assert_eq!(status, expected, "{answer}");
}

#[rstest]
#[case::may_learn(&["cluster:admin/opensearch/ppl", "cluster:admin/opensearch/ml/trainAndPredict"], 200)]
#[case::may_not(&["cluster:admin/opensearch/ppl"], 403)]
#[tokio::test]
async fn a_query_learns_with_the_rights_of_the_caller(
    #[case] permissions: &[&str],
    #[case] expected: u16,
) {
    let node = node().await;
    let role = json!({"cluster_permissions": permissions,
        "index_permissions": [{"index_patterns": ["sums"], "allowed_actions": ["*"]}]});
    for (path, body) in [
        ("rolesmapping/worker", json!({"users": ["ann"]})),
        ("roles/learner", role),
        ("rolesmapping/learner", json!({"users": ["bob"]})),
    ] {
        let write = format!("PUT /_plugins/_security/api/{path}");
        node.ok("admin", &write, Some(body)).await;
    }
    let ask = |learn: &str| Some(json!({"query": format!("source=sums | fields a{learn}")}));
    node.ok("bob", "POST /_plugins/_ppl", ask("")).await;
    let query = ask(" | kmeans centroids=1");
    let (status, answer) = node.call("bob", "POST /_plugins/_ppl", query).await;
    assert_eq!(status, expected, "{answer}");
}
