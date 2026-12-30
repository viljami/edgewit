use rstest::rstest;

use super::{read, unquoted};

/// Wednesday, May 15, 2024, 10:20:30.
const NOW: i64 = 1_715_768_430_000;
/// Sunday, May 19, 2024.
const SUNDAY: i64 = 1_716_076_800_000;

#[rstest]
#[case::now("now", "now")]
#[case::called("NOW()", "now")]
#[case::a_day_ago("-1d", "now-1d")]
#[case::one("-d", "now-1d")]
#[case::hours_ahead("+12hrs", "now+12h")]
#[case::minutes("-5m", "now-5m")]
#[case::months("-5mon", "now-5M")]
#[case::years("-2years", "now-2y")]
#[case::quarters("-2q", "now-6M")]
#[case::this_day("@d", "now/d")]
#[case::that_day("-1d@day", "now-1d/d")]
#[case::and_on("-1d@d+3h", "now-1d/d+3h")]
#[case::this_quarter("@q", "now/M-1M")]
#[case::that_quarter("-1mon@q", "now-1M/M")]
#[case::sunday("@w", "now/w-1d")]
#[case::sunday_by_number("@w0", "now/w-1d")]
#[case::sunday_again("@w7", "now/w-1d")]
#[case::monday("@w1", "now/w")]
#[case::today("@W3", "now/w+2d")]
#[case::last_thursday("@w4", "now/w-4d")]
#[case::american("05/14/2024:08:00:00", "2024-05-14T08:00:00")]
#[case::iso("2024-05-14T08:00:00Z", "2024-05-14T08:00:00Z")]
#[case::spaced("2024-05-14 08:00:00", "2024-05-14T08:00:00")]
#[case::date("2024-05-14", "2024-05-14")]
fn times_become_date_math(#[case] text: &str, #[case] expected: &str) {
    assert_eq!(read(text, NOW).as_deref(), Ok(expected));
}

#[rstest]
#[case::sunday("@w0", "now/w+6d")]
#[case::monday("@w1", "now/w")]
#[case::saturday("@w6", "now/w+5d")]
#[case::after_a_step("-1d@w0", "now-1d/w-1d")]
fn a_week_begins_on_sunday(#[case] text: &str, #[case] expected: &str) {
    assert_eq!(read(text, SUNDAY).as_deref(), Ok(expected));
}

#[rstest]
#[case::seconds("1715768430", "1715768430000")]
#[case::parts("1715768430.25", "1715768430250")]
#[case::past_milliseconds("1.23456", "1234")]
#[case::before_1970("-1", "-1000")]
#[case::steps("-1d@d", "now-1d/d")]
#[case::now("now", "now")]
fn numbers_are_seconds(#[case] text: &str, #[case] expected: &str) {
    assert_eq!(unquoted(text, NOW).as_deref(), Ok(expected));
}

#[rstest]
#[case::word(
    "yesterday",
    "[yesterday] is no time: expected one such as [-1d@d], [now] or [2026-01-31 12:00:00]"
)]
#[case::unit("-1x", "Unsupported unit alias: x")]
#[case::snap("@w8", "Unsupported unit alias: w8")]
#[case::no_unit("-1", "Unsupported unit alias: ")]
#[case::character("-1d d", "Unexpected character ' ' in the time [-1d d]")]
#[case::count("-99999999999d", "The time [-99999999999d] is too far away")]
#[case::quarters("-999999999q", "The time [-999999999q] is too far away")]
#[case::years("-99999y", "The time [-99999y] is too far away")]
fn it_is_no_time(#[case] text: &str, #[case] why: &str) {
    assert_eq!(read(text, NOW), Err(why.to_owned()));
}

#[test]
fn a_number_that_is_too_large_is_no_time() {
    let text = "99999999999999999999";

    let why = format!("[{text}] is too large for a time");
    assert_eq!(unquoted(text, NOW), Err(why));
}
