use jiff::civil::{DateTime, date};
use rstest::rstest;

use super::Unit;

fn at(text: &str) -> DateTime {
    text.parse().unwrap_or_default()
}

#[rstest]
#[case::a_month_ends_early(Unit::Month, "2024-01-31T10:00", 1, Some("2024-02-29T10:00"))]
#[case::a_leap_year_ends_early(Unit::Year, "2024-02-29T10:00", 1, Some("2025-02-28T10:00"))]
#[case::a_quarter_back(Unit::Quarter, "2024-01-31T10:00", -1, Some("2023-10-31T10:00"))]
#[case::a_microsecond(
    Unit::Microsecond,
    "2024-01-31T10:00",
    1,
    Some("2024-01-31T10:00:00.000001")
)]
#[case::past_the_last_year(Unit::Year, "2024-01-31T10:00", 9000, None)]
#[case::past_any_count(Unit::Quarter, "2024-01-31T10:00", i64::MAX, None)]
fn units_after(
    #[case] unit: Unit,
    #[case] start: &str,
    #[case] count: i64,
    #[case] end: Option<&str>,
) {
    assert_eq!(unit.after(at(start), count), end.map(at));
}

#[rstest]
#[case::a_month_less_a_minute(Unit::Month, "2024-02-15T11:59", 0)]
#[case::a_month(Unit::Month, "2024-02-15T12:00", 1)]
#[case::back_less_than_a_month(Unit::Month, "2023-12-15T12:01", 0)]
#[case::back_a_month(Unit::Month, "2023-12-15T12:00", -1)]
#[case::two_quarters(Unit::Quarter, "2024-09-15T12:00", 2)]
#[case::a_year_less_a_day(Unit::Year, "2025-01-14T12:00", 0)]
#[case::a_year(Unit::Year, "2025-01-15T12:00", 1)]
#[case::two_weeks(Unit::Week, "2024-02-03T12:00", 2)]
#[case::minutes_back(Unit::Minute, "2024-01-15T11:58:30", -1)]
fn whole_units_between(#[case] unit: Unit, #[case] end: &str, #[case] count: i64) {
    let start = date(2024, 1, 15).at(12, 0, 0, 0);

    assert_eq!(unit.between(start, at(end)), count);
}

#[test]
fn units_are_named_in_any_case() {
    assert_eq!(Unit::named("Week"), Some(Unit::Week));
    assert_eq!(Unit::named("DAY_HOUR"), None);
}
