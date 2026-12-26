use rstest::rstest;
use serde_json::{Value, json};

use super::Key;
use crate::{
    mapping::FieldType,
    sql::{
        SqlError,
        expression::{Bound, Context, Dialect, Expr, bind},
        kind::Kind,
        parser::select_of,
    },
};

/// The condition of `SELECT * FROM a WHERE {condition}`, its fields `n` a whole number, `f` a fraction, `k` a keyword and
/// `ts` a time.
fn bound(condition: &str) -> Bound {
    let filter = select_of(&format!("SELECT * FROM a WHERE {condition}")).filter;
    let kind = |name: &str| {
        Ok(match name {
            "n" => FieldType::Integer.into(),
            "f" => FieldType::Double.into(),
            "ts" => Kind::TIMESTAMP,
            _ => FieldType::Keyword.into(),
        })
    };
    bind(
        &filter.unwrap_or(Expr::Literal(Value::Null)),
        Dialect::Sql,
        &kind,
    )
    .unwrap_or_else(|error| panic!("{condition}: {error:?}"))
}

/// The keys of the two sides of `condition` on `row`.
fn keys(condition: &str, row: &Value) -> Option<[Result<Option<Key>, SqlError>; 2]> {
    let context = Context::new(Dialect::Sql);
    let read = |name: &str| row[name].clone();
    let (left, right) = bound(condition).sides()?;
    Some([left.key(&context, &read), right.key(&context, &read)])
}

#[rstest]
#[case::whole("n = 7", Key::Whole(7))]
#[case::a_whole_number_among_fractions("n = f", Key::Whole(7))]
#[case::a_fraction("f / 2 = 3.5", Key::Real(3.5_f64.to_bits()))]
#[case::a_zero_below_zero("f * 0 = -0.0", Key::Whole(0))]
#[case::text("k = 'a'", Key::Text("a".to_owned()))]
#[case::a_time("ts = timestamp('2024-01-31 10:15:30')", Key::Text("2024-01-31 10:15:30".to_owned()))]
fn sides_that_are_equal_have_the_same_key(#[case] condition: &str, #[case] expected: Key) {
    let row = json!({"n": 7, "f": 7.0, "k": "a", "ts": "2024-01-31 10:15:30"});

    let expected = Ok(Some(expected));
    assert_eq!(
        keys(condition, &row),
        Some([expected.clone(), expected]),
        "{condition}"
    );
}

#[test]
fn null_has_no_key() {
    let row = json!({"n": null});
    assert_eq!(keys("n = 1", &row).map(|[left, _]| left), Some(Ok(None)));
}

#[rstest]
#[case::another_comparison("n < 1")]
#[case::two("n = 1 OR n = 2")]
fn only_an_equality_has_sides(#[case] condition: &str) {
    assert!(bound(condition).sides().is_none());
}

#[test]
fn a_key_counts_its_text() {
    let empty = Key::Whole(1).size();
    assert_eq!(empty, size_of::<Key>());
    assert_eq!(Key::Real(1).size(), empty);
    assert_eq!(Key::Text("abc".to_owned()).size(), empty + 3);
}
