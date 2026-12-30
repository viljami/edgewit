use rstest::rstest;
use serde_json::json;

use super::*;

fn one(filter: &Value) -> Result<Filter, Refusal> {
    read(filter.as_object().unwrap(), "t1").map(Filter::One)
}

fn taken(filter: &Filter, keys: &Value) -> Vec<bool> {
    let keys = keys.as_array().unwrap().iter();
    let taken = keys.map(|key| filter.takes(None, &json!({"key": key})).unwrap());
    taken.collect()
}

#[rstest]
#[case::include(json!({"include": ["a"]}), json!(["a", "b"]), &[true, false])]
#[case::exclude(json!({"exclude": ["a"]}), json!(["a", "b"]), &[false, true])]
#[case::regex(json!({"include": "[ab]", "exclude": "b"}), json!(["a", "b", "c"]), &[true, false, false])]
#[case::numbers(json!({"include": [200, 404]}), json!([200, 500, 404]), &[true, false, true])]
#[case::a_regex_says_nothing_of_numbers(json!({"include": "a"}), json!([1]), &[true])]
#[case::partition(
    json!({"include": {"partition": 0, "num_partitions": 2}}),
    json!(["a", "b", "c"]),
    &[false, false, false]
)]
fn a_filter_takes_keys(#[case] filter: Value, #[case] keys: Value, #[case] expected: &[bool]) {
    let filter = one(&filter).unwrap();
    assert_eq!(taken(&filter, &keys), expected);
}

#[test]
fn a_named_bucket_has_its_name_as_key() {
    let filter = one(&json!({"include": ["err"]})).unwrap();
    assert_eq!(filter.takes(Some("err"), &json!({})), Ok(true));
    assert_eq!(filter.takes(Some("ok"), &json!({})), Ok(false));
}

#[rstest]
#[case::set(json!({"include": ["a", "1"]}))]
#[case::both(json!({"include": "[ab]", "exclude": "b"}))]
#[case::partition(json!({"include": {"partition": 0, "num_partitions": 2}}))]
fn a_filter_is_shown_as_it_was_given(#[case] filter: Value) {
    let shown = one(&filter).unwrap().render();
    assert_eq!(shown, ("filter", filter));
}

#[rstest]
#[case::every_source(json!({"h": "a", "n": 1}), true)]
#[case::one_is_left_out(json!({"h": "a", "n": 2}), false)]
#[case::the_other_is(json!({"h": "b", "n": 1}), false)]
#[case::a_source_without_filter(json!({"h": "a", "n": 1, "zz": 1}), false)]
fn every_source_of_a_composite_has_to_fit(#[case] key: Value, #[case] expected: bool) {
    let read = |filter: Value| read(filter.as_object().unwrap(), "t1").unwrap();
    let filter = Filter::Sources(BTreeMap::from([
        ("h".to_owned(), read(json!({"include": ["a"]}))),
        ("n".to_owned(), read(json!({"exclude": [2]}))),
    ]));
    assert_eq!(filter.takes(None, &json!({"key": key})), Ok(expected));
    let shown = json!({"h": {"include": ["a"]}, "n": {"exclude": ["2"]}});
    assert_eq!(filter.render(), ("composite_agg_filter", shown));
}

#[rstest]
#[case::fraction(json!({"include": [2]}), json!(2.5),
    "Object is not comparable. Please use one of String, Long or Double type.")]
#[case::list(json!({"include": ["a"]}), json!(["a", "b"]),
    "Object is not comparable. Please use one of String, Long or Double type.")]
fn a_key_of_another_kind_is_an_error(
    #[case] filter: Value,
    #[case] key: Value,
    #[case] reason: &str,
) {
    let filter = one(&filter).unwrap();
    assert_eq!(
        filter.takes(None, &json!({"key": key})),
        Err(reason.to_owned())
    );
}

#[test]
fn sources_need_a_composite_aggregation() {
    let filter = Filter::Sources(BTreeMap::new());
    let reason = "[composite_agg_filter] is for a composite aggregation".to_owned();
    assert_eq!(filter.takes(None, &json!({"key": "a"})), Err(reason));
}

#[rstest]
#[case::nothing(json!({}), "A filter needs [include] or [exclude]")]
#[case::unknown(json!({"zz": 1}), "Unknown key for a FIELD_NAME in [t1]: [zz].")]
#[case::number(json!({"include": 5}), "Unrecognized token for an include [VALUE_NUMBER]")]
#[case::object(json!({"exclude": {}}), "Unrecognized token for an exclude [START_OBJECT]")]
#[case::mixed(
    json!({"include": ["a"], "exclude": "b"}),
    "Cannot mix a set-based include with a regex-based method"
)]
fn a_filter_that_cannot_be_used_is_refused(#[case] filter: Value, #[case] reason: &str) {
    let refusal = one(&filter).unwrap_err();
    assert_eq!((refusal.status, refusal.reason.as_str()), (400, reason));
}
