use rstest::rstest;

use super::*;
use crate::{error::ErrorKind, json_tree};

fn parsed(text: &str) -> Result<Vec<Agg>, IndexError> {
    let node = json_tree::parse(text).unwrap();
    let field = node.fields().unwrap().first().unwrap().clone();
    parse(&field)
}

#[test]
fn aggregations_nest_with_their_sources() {
    let aggs = parsed(r#"{"aggs": {"t": {"terms": {"field": "k"}, "aggs": {"m": {"avg": {"field": "n", "missing": 0}}}}}}"#)
        .unwrap();
    assert_eq!(aggs[0].name, "t");
    assert_eq!(aggs[0].subs[0].kind, AggKind::Metric(Metric::Avg));
    assert_eq!(aggs[0].subs[0].source.missing, Some(serde_json::json!(0)));
}

#[rstest]
#[case::unknown_type(
    r#"{"aggs": {"a": {"nope": {}}}}"#,
    ErrorKind::ParsingException,
    "Unknown aggregation type [nope]"
)]
#[case::two_types(
    r#"{"aggs": {"a": {"avg": {"field": "n"}, "max": {"field": "n"}}}}"#,
    ErrorKind::ParsingException,
    "Found two aggregation type definitions in [a]: [avg] and [max]"
)]
#[case::no_type(
    r#"{"aggs": {"a": {}}}"#,
    ErrorKind::ParsingException,
    "Missing definition for aggregation [a]"
)]
#[case::not_an_object(
    r#"{"aggs": []}"#,
    ErrorKind::ParsingException,
    "Unknown key for a START_ARRAY in [aggs]."
)]
#[case::metric_with_subs(
    r#"{"aggs": {"a": {"avg": {"field": "n"}, "aggs": {"b": {"max": {"field": "n"}}}}}}"#,
    ErrorKind::AggregationInitializationException,
    "Aggregator [a] of type [avg] cannot accept sub-aggregations"
)]
fn bad_definitions_are_refused(#[case] text: &str, #[case] kind: ErrorKind, #[case] reason: &str) {
    let error = parsed(text).unwrap_err();
    assert_eq!((error.kind, error.reason.as_str()), (kind, reason));
}
