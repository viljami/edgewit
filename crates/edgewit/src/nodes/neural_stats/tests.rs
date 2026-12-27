use rstest::rstest;

use super::*;

const ONE: &str = "JZY8yeYPSGKEjxZN0oMOEw";

/// Names and patterns are passed over, as in OpenSearch.
#[rstest]
#[case::id(ONE, Some(ONE))]
#[case::among_others("_local,JZY8yeYPSGKEjxZN0oMOEw,node-1", Some(ONE))]
#[case::two(
    "JZY8yeYPSGKEjxZN0oMOEw,aaaaaaaaaaaaaaaaaaaa-_",
    Some("JZY8yeYPSGKEjxZN0oMOEw,aaaaaaaaaaaaaaaaaaaa-_")
)]
#[case::of_edgewit("AaK4xtijfMRMbrEbC9eJ", Some("AaK4xtijfMRMbrEbC9eJ"))]
#[case::another_length("AaK4xtijfMRMbrEbC9eJ1", None)]
#[case::name("node-1", None)]
#[case::another_sign("JZY8yeYPSGKEjxZN0oMOE*", None)]
fn only_what_can_be_an_id_names_a_node(#[case] nodes: &str, #[case] expected: Option<&str>) {
    assert_eq!(ids(nodes).as_deref(), expected);
}

#[test]
fn what_all_nodes_said_becomes_one_answer() {
    let uri = Uri::from_static("/_plugins/_neural/stats/neural_query_requests?include_info=false");
    let name = "query.neural.neural_query_requests";
    let told = |count: u64| json!({name: {"value": count, "trailing_interval_value": 0, "minutes_since_last_event": 0}});
    let told = json!({
        "_nodes": {"total": 1}, "cluster_name": "c", "info": {}, "nodes": {"a": told(1), "b": told(2)},
    });
    let one = |count: u64| json!({"query": {"neural": {"neural_query_requests": count}}});
    let joined = joined(&uri, "neural_query_requests", told).expect("an answer");
    assert_eq!(
        joined,
        json!({
            "_nodes": {"total": 1}, "cluster_name": "c",
            "all_nodes": one(3), "nodes": {"a": one(1), "b": one(2)},
        })
    );
}
