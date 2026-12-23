use rstest::rstest;

use super::check;
use crate::{aggs::parse, json_tree};

/// What is wrong with ordering by `path` a `terms` that holds a `filter` `f` of a sum `s`, `filters` `g` and the
/// sum `s`, among other metrics.
fn wrong(path: &str) -> Option<String> {
    let text = r#"{"aggs": {"t": {"terms": {"field": "k"}, "aggs": {
        "f": {"filter": {"match_all": {}}, "aggs": {"s": {"sum": {"field": "n"}}}},
        "g": {"filters": {"filters": [{"match_all": {}}]}, "aggs": {"s": {"sum": {"field": "n"}}}},
        "s": {"sum": {"field": "n"}},
        "e": {"extended_stats": {"field": "n"}},
        "v": {"stats": {"field": "n"}},
        "r": {"percentile_ranks": {"field": "n", "values": [5, 10.5]}},
        "b": {"geo_bounds": {"field": "g"}}
    }}}}"#;
    let node = json_tree::parse(text).unwrap();
    let aggs = parse(node.fields().unwrap().first().unwrap()).unwrap();
    let order = crate::aggs::request::Order::Metric {
        path: path.to_owned(),
        ascending: true,
    };
    let error = check(&aggs[0].subs, &[order]).err()?;
    let cause = error.detail.unwrap().caused_by.unwrap().reason;
    assert_eq!(
        error.reason,
        format!("Invalid aggregation order path [{path}]. {cause}")
    );
    Some(cause)
}

#[rstest]
#[case::metric("s")]
#[case::single_bucket("f")]
#[case::metric_inside("f>s")]
#[case::count_inside("f>_count")]
#[case::count_property("f.doc_count")]
#[case::key_property("f[key]")]
#[case::its_value("s.value")]
#[case::one_of_the_stats("v.max")]
#[case::one_of_the_stats_in_brackets("v[count]")]
#[case::one_of_the_extended_stats("e.std_upper")]
#[case::a_rank("r.5")]
#[case::a_rank_in_brackets("r[10.5]")]
fn paths_to_one_value_order(#[case] path: &str) {
    assert_eq!(wrong(path), None);
}

#[rstest]
#[case::missing("x", "[x] either does not exist")]
#[case::missing_inside("f>x", "[x] either does not exist")]
#[case::count_of_its_own("_count", "[_count] either does not exist")]
#[case::many_buckets("g", "a metrics aggregation at the path end.")]
#[case::a_box("b", "a metrics aggregation at the path end.")]
#[case::a_side_of_a_box("b.top", "a metrics aggregation at the path end.")]
#[case::through_a_metric("s>x", "[s] is not single-bucket.")]
#[case::not_its_value("s.max", "change it to \"value\" (a la \"s.value\")")]
#[case::another_property(
    "f.count",
    "change it to \"doc_count\" (a la \"f.doc_count\") or \"key\"."
)]
#[case::no_name_of_several("v", "a metric name must be specified.")]
#[case::not_one_of_the_stats(
    "v.variance",
    "Unknown metric name [variance] on multi-value metrics aggregation [v]"
)]
#[case::another_rank("r.6", "Unknown metric name [6]")]
#[case::not_a_number("r.max", "Unknown metric name [max]")]
#[case::through_many_buckets("g>s", "[g] is not single-bucket.")]
fn other_paths_are_refused(#[case] path: &str, #[case] why: &str) {
    let got = wrong(path).unwrap();
    assert!(got.contains(why), "{got}");
}
