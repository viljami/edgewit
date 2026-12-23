use serde_json::json;

use super::*;
use crate::{aggs::values::Val::Int, json_tree};

#[test]
fn each_value_counts_by_the_weight_of_its_document() {
    let mut shard = Weighted::default();
    shard.add(&[Int(10)], &[Int(3)]);
    shard.add(&[Int(4), Int(6)], &[Int(1)]);
    shard.add(&[Int(100)], &[]);
    shard.add(&[], &[Int(100)]);
    let mut all = Weighted::default();
    all.add(&[Int(0)], &[Int(3)]);
    all.merge(&shard);
    assert_eq!(all.shown(None), json!({"value": 5.0}));
    let format = Decimal::parse("0.00").unwrap();
    assert_eq!(
        all.shown(Some(&format)),
        json!({"value": 5.0, "value_as_string": "5.00"})
    );
    assert_eq!(
        Weighted::default().shown(Some(&format)),
        json!({"value": null})
    );
}

/// The aggregations of the `aggs` object `text`.
fn aggs(text: &str) -> Vec<Agg> {
    let node = json_tree::parse(&format!(r#"{{"aggs": {text}}}"#)).unwrap();
    crate::aggs::parse(node.fields().unwrap().first().unwrap()).unwrap()
}

#[test]
fn several_weights_in_a_document_fail_the_search_at_any_depth() {
    let mut weighted = Weighted::default();
    weighted.add(&[Int(1)], &[Int(1), Int(2)]);
    let mean = r#"{"weighted_avg": {"value": {"field": "n"}, "weight": {"field": "w"}}}"#;
    let top = aggs(&format!(r#"{{"m": {mean}}}"#));
    let inside = aggs(&format!(
        r#"{{"f": {{"filter": {{"match_all": {{}}}}, "aggs": {{"m": {mean}}}}}}}"#
    ));

    let mut all = Weighted::default();
    all.merge(&weighted);
    let error = check(&top, &[State::Weighted(all)]).unwrap_err();
    assert_eq!(error.kind, ErrorKind::AggregationExecutionException);
    let bucket = |weighted: Weighted| {
        State::Ranges(vec![crate::aggs::state::Bucket {
            count: 1,
            subs: vec![State::Weighted(weighted)],
        }])
    };
    assert!(check(&inside, &[bucket(weighted)]).is_err());
    assert!(check(&inside, &[bucket(Weighted::default())]).is_ok());
}

#[test]
fn an_ambiguous_document_without_values_is_fine() {
    let mut weighted = Weighted::default();
    weighted.add(&[], &[Int(1), Int(2)]);
    assert!(!weighted.is_ambiguous);
}
