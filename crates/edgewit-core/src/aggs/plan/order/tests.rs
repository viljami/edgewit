use rstest::rstest;

use super::check;
use crate::{aggs::parse, json_tree};

/// What is wrong with ordering by `path` a `terms` that holds a `filter` `f` of a sum `s`, `filters` `g` and the
/// sum `s`.
fn wrong(path: &str) -> Option<String> {
    let text = r#"{"aggs": {"t": {"terms": {"field": "k"}, "aggs": {
        "f": {"filter": {"match_all": {}}, "aggs": {"s": {"sum": {"field": "n"}}}},
        "g": {"filters": {"filters": [{"match_all": {}}]}, "aggs": {"s": {"sum": {"field": "n"}}}},
        "s": {"sum": {"field": "n"}}
    }}}}"#;
    let node = json_tree::parse(text).unwrap();
    let aggs = parse(node.fields().unwrap().first().unwrap()).unwrap();
    let order = crate::aggs::request::Order::Metric {
        path: path.to_owned(),
        ascending: true,
    };
    let error = check(&aggs[0], &[order]).err()?;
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
fn paths_to_one_value_order(#[case] path: &str) {
    assert_eq!(wrong(path), None);
}

#[rstest]
#[case::missing("x", "[x] either does not exist")]
#[case::missing_inside("f>x", "[x] either does not exist")]
#[case::count_of_its_own("_count", "[_count] either does not exist")]
#[case::many_buckets("g", "a metrics aggregation at the path end.")]
#[case::through_many_buckets("g>s", "[g] is not single-bucket.")]
fn other_paths_are_refused(#[case] path: &str, #[case] why: &str) {
    let got = wrong(path).unwrap();
    assert!(got.contains(why), "{got}");
}
