use std::cmp::Ordering;

use rstest::rstest;
use serde_json::{Value, json};

use super::Val;
use crate::{breaker, mapping::FieldType, sql::kind::Kind};

#[rstest]
#[case::a_timestamp(Kind::TIMESTAMP, json!("2024-01-31 10:15:30.5"), json!("2024-01-31 10:15:30.5"))]
#[case::no_timestamp(Kind::TIMESTAMP, json!("then"), Value::Null)]
#[case::a_float_keeps_its_digits(FieldType::Float.into(), json!(0.100_000_001), json!(0.1))]
#[case::a_double(FieldType::Double.into(), json!(0.100_000_001), json!(0.100_000_001))]
fn values_are_read_and_shown(#[case] kind: Kind, #[case] given: Value, #[case] shown: Value) {
    assert_eq!(Val::read(&kind, given).json(&kind), shown);
}

#[rstest]
#[case::whole_and_real(Val::Whole(2), Val::Real(1.5), Some(Ordering::Greater))]
#[case::large_wholes(Val::Whole(i64::MAX), Val::Whole(i64::MAX - 1), Some(Ordering::Greater))]
#[case::texts("a".into(), "b".into(), Some(Ordering::Less))]
#[case::text_and_number("1".into(), Val::Whole(1), None)]
#[case::null(Val::Null, Val::Null, None)]
fn values_compare_within_a_type(
    #[case] left: Val,
    #[case] right: Val,
    #[case] order: Option<Ordering>,
) {
    assert_eq!(left.compare(&right), order);
}

#[test]
fn a_real_that_is_no_number_is_null() {
    assert_eq!(
        [f64::NAN, f64::INFINITY, 1.5].map(Val::real),
        [Val::Null, Val::Null, Val::Real(1.5)]
    );
}

#[rstest]
#[case::a_number(Val::Whole(1), 0)]
#[case::a_text(Val::from("abc"), 3)]
#[case::a_list(Val::Other(json!([1])), breaker::size_of(&json!([1])))]
fn a_value_has_a_size(#[case] value: Val, #[case] expected: usize) {
    assert_eq!(value.size(), expected);
}
