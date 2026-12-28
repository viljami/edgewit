use rstest::rstest;
use serde_json::{Value, json};

use super::{Metric, Viewer, index_of, indices, record, search, value};

#[test]
fn the_top_searches_of_a_time_are_searched_for() {
    let shown = search(&Viewer::Everything, Metric::Cpu, (1, 2), None, true);
    let expected = json!({
        "size": 500,
        "timeout": "10s",
        "query": {"bool": {"filter": [
            {"range": {"timestamp": {"gte": 1, "lte": 2}}}, {"term": {"top_n_query.cpu": true}},
        ]}},
        "sort": [{"measurements.cpu.number": "desc"}],
    });
    assert_eq!(shown, expected);
}

#[test]
fn one_search_is_found_by_its_id_among_those_the_user_sees() {
    let viewer = Viewer::Name("ann".to_owned());
    let shown = search(&viewer, Metric::Latency, (1, 2), Some("i"), false);
    let filters = &shown["query"]["bool"]["filter"];
    assert_eq!(filters[1], json!({"term": {"id": "i"}}));
    assert_eq!(filters[2], json!({"term": {"username": "ann"}}));
    let left_out = json!(["task_resource_usages", "source", "phase_latency_map"]);
    assert_eq!(shown["_source"]["excludes"], left_out);
}

#[test]
fn a_record_does_not_say_what_it_was_a_top_one_of() {
    let hit = json!({"_id": "i", "_source": {"id": "i", "top_n_query": {"cpu": true}}});
    assert_eq!(record(hit), json!({"id": "i"}));
}

#[rstest]
#[case::alone(json!({"number": 9, "count": 1, "aggregationType": "NONE"}), 9)]
#[case::group(json!({"number": 9, "count": 2, "aggregationType": "AVERAGE"}), 4)]
#[case::nothing(json!(null), 0)]
fn a_group_costs_what_it_does_on_average(#[case] measured: Value, #[case] expected: u64) {
    let shown = json!({"measurements": {"cpu": measured}});
    assert_eq!(value(&shown, Metric::Cpu), expected);
}

/// 2026-12-28T12:00:00Z, and the days before it.
const NOON: i64 = 1_798_459_200_000;
const DAY: i64 = 86_400_000;

#[rstest]
#[case::an_hour(NOON - 3_600_000, 7, &[0])]
#[case::over_midnight(NOON - DAY, 7, &[1, 0])]
#[case::longer_than_kept(0, 2, &[2, 1, 0])]
#[case::later(NOON + 1, 7, &[])]
fn there_is_an_index_for_each_day(#[case] first: i64, #[case] kept: i64, #[case] ago: &[i64]) {
    let expected: Vec<String> = ago.iter().map(|days| index_of(NOON - days * DAY)).collect();
    assert_eq!(indices(first, NOON, kept), expected);
}
