use rstest::rstest;
use serde_json::{Value, json};

use super::Instant;
use crate::sql::kind::Kind;

#[rstest]
#[case::the_first(Instant::of_micros(0), json!("1970-01-01 00:00:00"))]
#[case::before(Instant::of_micros(-1), json!("1969-12-31 23:59:59.999999"))]
#[case::a_day(Instant::of_days(31), json!("1970-02-01 00:00:00"))]
#[case::a_month(Instant::of_months(13), json!("1971-02-01 00:00:00"))]
#[case::a_month_before(Instant::of_months(-1), json!("1969-12-01 00:00:00"))]
fn a_time_is_made_from_its_distance(#[case] found: Option<Instant>, #[case] expected: Value) {
    assert_eq!(found.map(Instant::json), Some(expected));
}

#[rstest]
#[case::later(1_706_745_600_000_000, 19_754, 649)]
#[case::earlier(-86_400_000_000, -1, -1)]
fn a_time_has_its_distance(#[case] micros: i64, #[case] days: i64, #[case] months: i64) {
    let found = Instant::of_micros(micros);

    let found = found.map(|at| (at.micros(), at.days(), at.months()));

    assert_eq!(found, Some((micros, days, months)));
}

#[test]
fn a_time_too_far_away_is_none() {
    assert_eq!(Instant::of_days(i64::MAX), None);
    assert_eq!(Instant::of_months(i64::MAX / 2), None);
}

#[test]
fn a_date_is_its_midnight() {
    let found = Instant::read(&Kind::Date, json!("2024-01-02"));

    assert_eq!(found.map(Instant::json), Some(json!("2024-01-02 00:00:00")));
}
