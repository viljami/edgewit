use rstest::rstest;

use serde_json::Value;

use super::Node;
use crate::sql::{
    SqlError,
    expression::{
        Context, Dialect, bind,
        tests::{answer, field_kind, read, rows},
    },
    rows::cell,
};

#[rstest]
#[case::a_number_as_a_condition(
    "n and b",
    "and function expected {[BOOLEAN,BOOLEAN]}, but got [INTEGER,BOOLEAN]"
)]
#[case::a_number_denied("not n", "not function expected {[BOOLEAN]}, but got [INTEGER]")]
#[case::a_number_in_a_case(
    "case when n then 1 end",
    "invalid to get booleanValue from value of type INTEGER"
)]
#[case::no_argument(
    "last_day()",
    "last_day function expected {[STRING],[TIME],[DATE],[TIMESTAMP]}, but got []"
)]
#[case::a_type_unheard_of("cast(k as nothing)", "Unsupported cast type nothing")]
#[case::a_mode_unheard_of("week(ts,9)", "mode:9 is invalid, please use mode value between 0-7")]
#[case::text_that_is_no_date(
    "date('nope')",
    "date:nope in unsupported format, please use 'yyyy-MM-dd'"
)]
#[case::a_date_moved_from_no_date(
    "date_add('nope', interval 1 day)",
    "date:nope in unsupported format, please use 'yyyy-MM-dd'"
)]
#[case::text_that_is_no_number("cast('x' as int)", "For input string: \"x\"")]
#[case::past_64_bits("9223372036854775807 + 1", "long overflow")]
#[case::past_32_bits("2147483647 + n", "integer overflow")]
fn sql_refuses(#[case] text: &str, #[case] details: &str) {
    assert_eq!(answer(text, Dialect::Sql).1, details);
}

/// The values of `text` on each of the rows, and whether it looks its value up among all constants at once.
fn looked_up(text: &str) -> (Result<Vec<Value>, SqlError>, bool) {
    let context = Context::new(Dialect::Sql);
    let expr = read(text, Dialect::Sql).unwrap_or_else(|at| panic!("{text} at {at}"));
    let bound =
        bind(&expr, Dialect::Sql, &field_kind).unwrap_or_else(|error| panic!("{text}: {error:?}"));
    let on = |row: &Value| {
        bound.evaluate(&context, &|name| match (field_kind(name), row.get(name)) {
            (Ok(kind), Some(value)) => cell(&kind, value),
            _ => Value::Null,
        })
    };
    let values = rows().iter().map(on).collect();
    (values, matches!(bound.node, Node::Among(..)))
}

/// Many constants give what a few do.
#[rstest]
#[case::whole("n", "2, 5", "9", true)]
#[case::a_fraction("f", "1.5, 9", "7.5", true)]
#[case::text("upper(k)", "'A', 'c'", "'x'", true)]
#[case::a_time(
    "ts",
    "'2024-01-31 10:15:30', '2023-12-31'",
    "'2001-01-01 00:00:00'",
    true
)]
#[case::null("n", "2, NULL", "9", true)]
#[case::null_among_texts("k", "'a', cast(NULL AS string)", "'x'", true)]
#[case::constants_of_two_types("n", "2, 1.0", "9", false)]
#[case::no_constant("n", "2, n + 0", "9", false)]
fn a_long_list_is_looked_up_at_once(
    #[case] value: &str,
    #[case] list: &str,
    #[case] other: &str,
    #[case] at_once: bool,
) {
    let of = |count: usize| {
        looked_up(&format!(
            "{value} in ({list}{})",
            format!(", {other}").repeat(count)
        ))
    };

    let (few, among) = of(14);
    assert!(!among, "{value}");
    assert!(few.is_ok(), "{few:?}");
    assert_eq!(of(15), (few, at_once));
}
