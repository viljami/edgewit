use rstest::rstest;

use super::finest_unit;
use crate::sql::{
    expression::{Expr, Step, Unit},
    parser::select_of,
};

#[rstest]
#[case::a_year("year(ts)", Some(Unit::Day))]
#[case::an_hour("hour(ts)", Some(Unit::Hour))]
#[case::a_minute("minute_of_day(ts)", Some(Unit::Minute))]
#[case::a_second("second(ts)", Some(Unit::Second))]
#[case::the_shortest_of_two("concat(year(ts), hour(ts))", Some(Unit::Hour))]
#[case::a_day_of_the_whole("upper(dayname(ts))", Some(Unit::Day))]
#[case::a_cast("cast(ts as date)", Some(Unit::Day))]
#[case::a_cast_to_text("cast(ts as string)", None)]
#[case::a_pattern_of_months("date_format(ts, '%Y-%m')", Some(Unit::Day))]
#[case::a_pattern_of_hours("date_format(ts, '%d %H')", Some(Unit::Hour))]
#[case::a_pattern_of_minutes("date_format(ts, '%H:%i')", Some(Unit::Minute))]
#[case::a_pattern_of_seconds("date_format(ts, '%T')", Some(Unit::Second))]
#[case::a_pattern_of_fractions("date_format(ts, '%T.%f')", Some(Unit::Microsecond))]
#[case::a_pattern_without_parts("date_format(ts, 'yyyy')", None)]
#[case::a_pattern_of_a_field("date_format(ts, k)", None)]
#[case::the_time_itself("ts", None)]
#[case::beside_a_day("if(year(ts) > 2000, ts, 0)", None)]
#[case::another_function("time(ts)", None)]
#[case::another_field("year(other)", Some(Unit::Year))]
fn the_shortest_unit_that_tells_times_apart(#[case] text: &str, #[case] expected: Option<Unit>) {
    let select = select_of(&format!("SELECT k FROM a GROUP BY {text}"));

    assert_eq!(finest_unit(&select.group[0], "ts"), expected);
}

#[rstest]
#[case::hours("5h", Some(Unit::Hour))]
#[case::years("1y", Some(Unit::Day))]
#[case::milliseconds("5ms", Some(Unit::Microsecond))]
#[case::a_number("5", None)]
fn a_span_is_as_fine_as_its_step(#[case] step: &str, #[case] expected: Option<Unit>) {
    let step = Step::read(step).unwrap_or_else(|| panic!("{step}"));

    let span = Expr::Span(Box::new(Expr::Field("ts".to_owned())), step);

    assert_eq!(finest_unit(&span, "ts"), expected);
}
