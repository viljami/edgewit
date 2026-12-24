use jiff::civil::{date, time};
use rstest::rstest;
use serde_json::json;

use super::{super::value::Val, Step};
use crate::{
    mapping::FieldType,
    sql::{
        SqlError,
        expression::{Context, Dialect, Expr, bind},
        kind::Kind,
    },
};

fn start(step: &str, value: impl Into<Val>) -> Val {
    let step = Step::read(step).unwrap_or_else(|| panic!("{step}"));
    step.start(&value.into())
}

/// The answers of OpenSearch 3.10, but for the units shorter than a second.
#[rstest]
#[case::hours("12h", "2024-02-29T12:00:00")]
#[case::hours_that_do_not_divide_a_day("5h", "2024-02-29T22:00:00")]
#[case::minutes("30m", "2024-02-29T23:30:00")]
#[case::seconds("10s", "2024-02-29T23:59:50")]
#[case::tenths("1ds", "2024-02-29T23:59:59.1")]
#[case::hundredths("2cs", "2024-02-29T23:59:59.12")]
#[case::milliseconds("100ms", "2024-02-29T23:59:59.1")]
#[case::microseconds("500us", "2024-02-29T23:59:59.1235")]
#[case::a_number_is_milliseconds("5", "2024-02-29T23:59:59.12")]
#[case::days("3d", "2024-02-29T00:00:00")]
#[case::a_week_starts_on_monday("1w", "2024-02-26T00:00:00")]
#[case::weeks("2weeks", "2024-02-26T00:00:00")]
#[case::a_month("1M", "2024-02-01T00:00:00")]
#[case::months("5mon", "2023-10-01T00:00:00")]
#[case::quarters("1q", "2024-01-01T00:00:00")]
#[case::years("5y", "2020-01-01T00:00:00")]
fn a_time_goes_to_the_start_of_its_step(#[case] step: &str, #[case] expected: &str) {
    let at = date(2024, 2, 29).at(23, 59, 59, 123_600_000);

    assert_eq!(
        start(step, at),
        Val::Stamp(expected.parse().unwrap_or_default())
    );
}

#[rstest]
#[case::weeks("2w", "1969-12-29T00:00:00", "1969-12-29T00:00:00")]
#[case::days("7d", "1969-12-31T01:00:00", "1969-12-25T00:00:00")]
#[case::months("5mon", "1969-12-31T01:00:00", "1969-08-01T00:00:00")]
#[case::hours("5h", "1969-12-31T23:00:00", "1969-12-31T19:00:00")]
fn steps_before_1970_go_back_too(#[case] step: &str, #[case] at: &str, #[case] expected: &str) {
    let at: jiff::civil::DateTime = at.parse().unwrap_or_default();

    assert_eq!(
        start(step, at),
        Val::Stamp(expected.parse().unwrap_or_default())
    );
}

#[test]
fn dates_and_times_of_day_keep_their_type() {
    assert_eq!(
        start("1month", date(2024, 2, 29)),
        Val::Date(date(2024, 2, 1))
    );
    assert_eq!(
        start("1h", time(10, 15, 30, 0)),
        Val::Time(time(10, 0, 0, 0))
    );
}

#[rstest]
#[case::whole("2", Val::Whole(-3), Val::Whole(-4))]
#[case::a_fraction_of_a_whole_number("1.5", Val::Whole(2), Val::Real(1.5))]
#[case::below_zero("1.5", Val::Whole(-4), Val::Real(-4.5))]
#[case::a_fraction("2", Val::Real(2.5), Val::Real(2.0))]
#[case::nothing("2", Val::Null, Val::Null)]
#[case::past_64_bits("10", Val::Whole(i64::MIN), Val::Null)]
fn a_number_goes_to_the_start_of_its_step(
    #[case] step: &str,
    #[case] at: Val,
    #[case] expected: Val,
) {
    assert_eq!(start(step, at), expected);
}

#[rstest]
#[case::another_unit("1zz")]
#[case::a_part_of_a_unit("1.5h")]
#[case::no_number("h")]
fn other_steps_do_not_read(#[case] text: &str) {
    assert_eq!(Step::read(text), None);
}

#[rstest]
#[case::whole("n", "2", Ok(FieldType::Integer.into()))]
#[case::a_fraction_of_a_whole_number("n", "0.5", Ok(FieldType::Double.into()))]
#[case::a_fraction("f", "2", Ok(FieldType::Double.into()))]
#[case::a_time("ts", "1h", Ok(Kind::TIMESTAMP))]
#[case::a_text("k", "2", Err("A span is of numbers or times, but got [STRING]"))]
#[case::a_unit_of_a_number("n", "1h", Err("A span is of numbers or times, but got [INTEGER]"))]
#[case::nothing("n", "0", Err("/ by zero"))]
fn a_span_has_the_type_of_its_value(
    #[case] name: &str,
    #[case] step: &str,
    #[case] expected: Result<Kind, &str>,
) {
    let step = Step::read(step).unwrap_or_else(|| panic!("{step}"));
    let expr = Expr::Span(Box::new(Expr::Field(name.to_owned())), step);

    let found = bind(&expr, Dialect::Ppl, &|name| match name {
        "n" => Ok(FieldType::Integer.into()),
        "f" => Ok(FieldType::Double.into()),
        "ts" => Ok(Kind::TIMESTAMP),
        "k" => Ok(FieldType::Keyword.into()),
        other => Err(SqlError::unknown_field(other)),
    });

    let kind = found.as_ref().map(|bound| bound.kind.clone());
    assert_eq!(kind.map_err(|error| error.details.as_str()), expected);
    if let (Ok(bound), "n") = (&found, name) {
        let value = bound.evaluate(&Context::new(Dialect::Ppl), &|_| json!(5));
        assert_eq!(
            value.map(|value| value.as_f64()),
            Ok(Some(if bound.kind.is_whole() { 4.0 } else { 5.0 }))
        );
    }
}
