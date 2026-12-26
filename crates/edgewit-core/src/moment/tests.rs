use rstest::rstest;

use super::{Moment, Unit, nanos_of};
use crate::{aggs::zone::Zone, date_format, date_math, date_render::render_moment, java_time::iso};

const LAST: i64 = 9_223_372_036_854;

fn at(millis: i64, nanos: u32) -> Moment {
    Moment { millis, nanos }
}

#[rstest]
#[case::epoch(at(0, 0), 0)]
#[case::past_the_millisecond(at(1_580_725_230_123, 456_789), 1_580_725_230_123_456_789)]
#[case::last(at(LAST, 775_807), i64::MAX)]
fn nanoseconds_since_1970(#[case] moment: Moment, #[case] nanos: i64) {
    assert_eq!(Unit::Nanos.count(moment).unwrap(), nanos);
    assert_eq!(Unit::Nanos.moment(nanos), moment);
    assert_eq!(Unit::Millis.count(moment).unwrap(), moment.millis);
    assert_eq!(Unit::Millis.moment(moment.millis), at(moment.millis, 0));
}

#[rstest]
#[case::before(at(-1, 999_999), "date[1969-12-31T23:59:59.999999999Z] is before the epoch in 1970 and cannot be stored in nanosecond resolution")]
#[case::one_too_many(
    at(LAST, 775_808),
    "date[2262-04-11T23:47:16.854775808Z] is after 2262-04-11T23:47:16.854775807 and cannot be stored in nanosecond resolution"
)]
#[case::far(
    at(32_503_680_000_000, 0),
    "date[3000-01-01T00:00:00Z] is after 2262-04-11T23:47:16.854775807 and cannot be stored in nanosecond resolution"
)]
fn moments_nanoseconds_do_not_reach(#[case] moment: Moment, #[case] reason: &str) {
    assert_eq!(moment.in_nanos().unwrap_err().reason, reason);
}

#[test]
fn milliseconds_as_nanoseconds() {
    assert_eq!(nanos_of(0).unwrap(), 0);
    assert_eq!(nanos_of(LAST).unwrap(), LAST * 1_000_000);
    assert_eq!(
        nanos_of(-1).unwrap_err().reason,
        "milliSeconds [-1] are before the epoch in 1970 and cannot be converted to nanoseconds"
    );
    assert_eq!(
        nanos_of(LAST + 1).unwrap_err().reason,
        "milliSeconds [9223372036855] are after 2262-04-11T23:47:16.854775807 and cannot be converted to nanoseconds"
    );
}

#[rstest]
#[case(at(0, 0), "1970-01-01T00:00:00Z")]
#[case(at(120, 0), "1970-01-01T00:00:00.120Z")]
#[case(at(120, 400_000), "1970-01-01T00:00:00.120400Z")]
#[case(at(0, 1), "1970-01-01T00:00:00.000000001Z")]
fn as_java_shows_an_instant(#[case] moment: Moment, #[case] text: &str) {
    assert_eq!(iso(moment), text);
}

// Every expectation below is what OpenSearch 3.10.1 answers.
#[rstest]
#[case("strict_date_optional_time", "2020-02-03T10:20:30.123Z")]
#[case("strict_date_optional_time_nanos", "2020-02-03T10:20:30.123456789Z")]
#[case("strict_date_time", "2020-02-03T10:20:30.123456789Z")]
#[case("date_time", "2020-02-03T10:20:30.123Z")]
#[case("epoch_second", "1580725230.123456789")]
#[case("epoch_millis", "1580725230123.456789")]
#[case("epoch_micros", "1580725230123456.789")]
#[case("yyyy.SSSSSS", "2020.123456")]
fn formats_write_the_digits_they_have(#[case] format: &str, #[case] text: &str) {
    let moment = at(1_580_725_230_123, 456_789);
    assert_eq!(render_moment(format, moment, &Zone::UTC), text);
}

#[test]
fn epochs_have_no_leading_zeros() {
    assert_eq!(
        render_moment("epoch_micros", at(0, 500_000), &Zone::UTC),
        "500"
    );
    assert_eq!(
        render_moment("epoch_millis", at(0, 500_000), &Zone::UTC),
        "0.5"
    );
}

#[rstest]
#[case::exact("2020-01-01T00:00:00.1005Z", false, at(1_577_836_800_100, 500_000))]
#[case::end_of_the_day("2020-01-01", true, at(1_577_923_199_999, 999_999))]
#[case::moved("2020-01-01T00:00:00.1005Z||-1s", true, at(1_577_836_799_100, 500_000))]
#[case::rounded_down("2020-01-01T00:00:00.1005Z||/s", false, at(1_577_836_800_000, 0))]
#[case::rounded_up("2020-01-01T00:00:00.1005Z||/s", true, at(1_577_836_800_999, 999_999))]
#[case::now("now", true, at(5, 0))]
fn date_math_keeps_the_nanoseconds(
    #[case] expr: &str,
    #[case] round_up: bool,
    #[case] expected: Moment,
) {
    let format = "strict_date_optional_time||epoch_millis";
    let moment = date_math::moment(expr, format, 5, round_up, &Zone::UTC);
    assert_eq!(moment.unwrap(), expected);
}

#[test]
fn a_number_is_read_as_its_text() {
    let read = |value| date_format::moment("epoch_millis", &value);
    assert_eq!(read(serde_json::json!(1.5)), Some(at(1, 500_000)));
    assert_eq!(read(serde_json::json!("1.5")), Some(at(1, 500_000)));
    assert_eq!(read(serde_json::json!(true)), None);
}
