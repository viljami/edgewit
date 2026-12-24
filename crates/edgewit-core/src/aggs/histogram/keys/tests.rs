use rstest::rstest;
use serde_json::{Value, json};

use super::*;
use crate::{
    aggs::{plan, tests::agg},
    mapping::Mappings,
};

/// The keys of the buckets of `body` that a document with `ranges` in a field of the type `kind` is in, at most `most`.
fn keys(kind: &str, ranges: &[[End; 2]], body: &Value, most: usize) -> Vec<Key> {
    let mappings = json!({"properties": {"r": {"type": kind}}});
    let mut body = body.clone();
    body["field"] = json!("r");
    let name = if body.get("interval").is_some() {
        "histogram"
    } else {
        "date_histogram"
    };
    let agg = agg(name, &body).unwrap();
    let mappings = Mappings::parse(&mappings).unwrap();
    let plans = plan::resolve(std::slice::from_ref(&agg), &mappings, None).unwrap();
    let codes: Vec<String> = ranges
        .iter()
        .map(|range| range.map(End::code).concat())
        .collect();
    let texts = ranges::joined(codes.iter().map(String::as_str).collect());
    let values: Vec<Val> = texts
        .into_iter()
        .map(|text| Val::Text(text.into()))
        .collect();
    let mut found = Vec::new();
    each(&agg, &plans[0], &values, |key| {
        found.push(key);
        if found.len() < most {
            ControlFlow::Continue(())
        } else {
            ControlFlow::Break(())
        }
    });
    found
}

fn whole(low: i64, high: i64) -> [End; 2] {
    [low, high].map(End::Whole)
}

fn doubles(keys: &[f64]) -> Vec<Key> {
    keys.iter().copied().map(Key::Double).collect()
}

#[rstest]
#[case::one(&[whole(3, 4)], json!({}), &[0.0])]
#[case::from_edge_to_edge(&[whole(5, 10)], json!({}), &[5.0, 10.0])]
#[case::below_nothing(&[whole(-7, -5)], json!({}), &[-10.0, -5.0])]
#[case::once_where_two_meet(&[whole(1, 7), whole(6, 12)], json!({}), &[0.0, 5.0, 10.0])]
#[case::one_in_another(&[whole(0, 20), whole(1, 2), whole(19, 26)], json!({}), &[0.0, 5.0, 10.0, 15.0, 20.0, 25.0])]
#[case::apart(&[whole(0, 1), whole(20, 21)], json!({}), &[0.0, 20.0])]
#[case::offset(&[whole(3, 7)], json!({"offset": 2}), &[2.0, 7.0])]
#[case::hard_bounds(&[whole(i64::MIN, i64::MAX)], json!({"hard_bounds": {"min": 3, "max": 11}}), &[0.0, 5.0, 10.0])]
#[case::outside_hard_bounds(&[whole(20, 30)], json!({"hard_bounds": {"max": 11}}), &[])]
fn a_document_is_in_each_bucket_once(
    #[case] ranges: &[[End; 2]],
    #[case] mut body: Value,
    #[case] expected: &[f64],
) {
    body["interval"] = json!(5);
    assert_eq!(keys("long_range", ranges, &body, 100), doubles(expected));
}

#[test]
fn fractions_reach_buckets_too() {
    let ranges = [[0.4, 1.0].map(End::Fraction)];
    let found = keys("double_range", &ranges, &json!({"interval": 0.5}), 100);
    assert_eq!(found, doubles(&[0.0, 0.5, 1.0]));
}

#[rstest]
#[case::days(json!({"fixed_interval": "10ms"}), &[0, 10, 20])]
#[case::offset(json!({"fixed_interval": "10ms", "offset": 3}), &[-7, 3, 13, 23])]
#[case::hard_bounds(json!({"fixed_interval": "10ms", "hard_bounds": {"min": 12, "max": 19}}), &[10])]
fn ranges_of_dates_do_too(#[case] body: Value, #[case] expected: &[i64]) {
    let expected: Vec<Key> = expected.iter().copied().map(Key::Long).collect();
    assert_eq!(
        keys("date_range", &[whole(0, 15), whole(13, 25)], &body, 100),
        expected
    );
}

#[test]
fn no_key_comes_after_a_break() {
    let every = [whole(0, i64::MAX), whole(5, 9)];
    assert_eq!(
        keys("long_range", &every, &json!({"interval": 5}), 2),
        doubles(&[0.0, 5.0])
    );
    let two = [Key::Long(0), Key::Long(10)];
    assert_eq!(
        keys("date_range", &every, &json!({"fixed_interval": "10ms"}), 2),
        two
    );
}

/// A step of one is lost on numbers this large, so the walk ends where it stands.
#[test]
fn a_walk_that_gets_nowhere_ends() {
    let ranges = [[1e300, 2e300].map(End::Fraction)];
    let found = keys("double_range", &ranges, &json!({"interval": 5}), 100);
    assert_eq!(found, doubles(&[1e300]));
}
