use rstest::rstest;

use super::*;
use crate::{
    counts::Counts,
    usage::{NEURAL, Usage},
};

const MINUTE: i64 = 60_000;

fn on(changed: &[(&'static str, bool)]) -> BTreeSet<&'static str> {
    let is_on = |(name, default): &(&'static str, bool)| {
        let given = changed.iter().find(|(given, _)| given == name);
        given.map_or(*default, |(_, is_on)| *is_on)
    };
    let on = OPTIONS.into_iter().filter(is_on);
    on.map(|(name, _)| name).collect()
}

fn node(used: &[Usage], minute: i64) -> Map<String, Value> {
    let counts = Counts::default();
    counts.add(used, minute * MINUTE);
    counts.told(103 * MINUTE)
}

fn answer(names: &str, changed: &[(&'static str, bool)]) -> Value {
    let asked = Asked::new(names, on(changed)).expect("known names");
    let nodes = [
        ("n1".to_owned(), node(&[NEURAL], 100)),
        ("n2".to_owned(), node(&[NEURAL, NEURAL], 102)),
    ];
    let configured = BTreeMap::from([(INFO[0], 3)]);
    let info = info("3.10.1", &configured);
    Value::Object(asked.answer(info, nodes.into_iter().collect()))
}

#[test]
fn names_nest_by_their_dots() {
    assert_eq!(
        answer("neural_query_requests,Cluster_Version", &[]),
        json!({
            "info": {"cluster_version": "3.10.1"},
            "all_nodes": {"query": {"neural": {"neural_query_requests": 3}}},
            "nodes": {
                "n1": {"query": {"neural": {"neural_query_requests": 1}}},
                "n2": {"query": {"neural": {"neural_query_requests": 2}}},
            },
        })
    );
}

#[test]
fn all_nodes_have_the_sums_and_the_last_event_of_any() {
    let shown = answer(
        "neural_query_requests",
        &[(METADATA, true), (FLAT, true), (ABOUT, false)],
    );
    let told = |value: u64, minutes: u64| {
        json!({
            "query.neural.neural_query_requests": {
                "value": value, "stat_type": "timestamped_event_counter",
                "trailing_interval_value": value, "minutes_since_last_event": minutes,
            }
        })
    };
    assert_eq!(
        shown,
        json!({"all_nodes": told(3, 1), "nodes": {"n1": told(1, 3), "n2": told(2, 1)}})
    );
}

/// The share of the memory is that of one node.
#[rstest]
#[case::memory("sparse_memory_usage,sparse_memory_usage_percentage", &[(ABOUT, false)],
    json!({"all_nodes": {"memory.sparse.sparse_memory_usage": 0.0}}))]
#[case::no_metrics("sparse_memory_usage", &[(ABOUT, false), (METRICS, false)], json!({"all_nodes": {}}))]
#[case::only_info("text_chunking_processors,hybrid_fusion_enabled", &[(ALL_NODES, false)],
    json!({"info": {"processors.ingest.text_chunking_processors": 0, "query.hybrid.hybrid_fusion_enabled": false}}))]
fn options_leave_parts_out(
    #[case] names: &str,
    #[case] changed: &[(&'static str, bool)],
    #[case] expected: Value,
) {
    let changed = [changed, &[(FLAT, true), (NODES, false)]].concat();
    assert_eq!(answer(names, &changed), expected);
}

#[test]
fn everything_is_there_without_names() {
    let shown = answer(",", &[(FLAT, true)]);
    let count = |part: &Value| part.as_object().map_or(0, Map::len);
    assert_eq!(count(&shown["info"]), INFO.len() + 2);
    assert_eq!(count(&shown["all_nodes"]), EVENTS.len() + MEMORY.len() - 1);
    assert_eq!(count(&shown["nodes"]["n1"]), EVENTS.len() + MEMORY.len());
    assert_eq!(shown["info"][INFO[0]], json!(3));
}

#[test]
fn names_that_there_are_not_are_refused() {
    let refused = Asked::new("Nope,neural_query_requests,a", on(&[])).expect_err("refused");
    assert_eq!(refused.into_iter().collect::<Vec<_>>(), ["a", "nope"]);
}
