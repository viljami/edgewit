use rstest::rstest;

use crate::sql::expression::{Dialect, tests::answer};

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
