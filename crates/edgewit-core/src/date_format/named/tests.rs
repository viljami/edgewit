//! What the built-in formats read and write, as OpenSearch 3.10.1 does. The compat tests compare all of them.

use rstest::rstest;

use super::{TABLE, named, snake};
use crate::{
    aggs::zone::Zone,
    date_format::{Fill, check, parse},
    date_render::{render, render_at},
};

/// 2020-02-03T10:20:30.500Z, a Monday.
const MONDAY: i64 = 1_580_725_230_500;

#[test]
fn every_format_reads_what_it_writes() {
    for (name, ..) in TABLE {
        let written = render(name, MONDAY);
        let read = parse(name, &written, Fill::Start).unwrap_or_else(|| panic!("{name} {written}"));
        assert_eq!(render(name, read), written, "{name}");
        assert_eq!(check(name), Ok(()), "{name}");
    }
}

#[test]
fn a_name_is_there_once() {
    let mut names: Vec<&str> = TABLE.iter().map(|(name, ..)| *name).collect();
    names.dedup();
    assert_eq!(names.len(), TABLE.len());
    assert!(names.is_sorted());
}

#[rstest]
#[case::camel("strictDateOptionalTime", "strict_date_optional_time")]
#[case::one_letter("basicTTimeNoMillis", "basic_t_time_no_millis")]
#[case::snake("date_hour", "date_hour")]
#[case::mixed("date_hourMinute", "date_hourMinute")]
fn names_in_both_spellings(#[case] name: &str, #[case] expected: &str) {
    assert_eq!(snake(name), expected);
}

#[test]
fn other_names_are_patterns() {
    assert!(named("date_hourMinute").is_none());
    assert!(named("yyyy").is_none());
}

#[rstest]
#[case::date("basic_date", "20200203", 1_580_688_000_000)]
#[case::ordinal("basic_ordinal_date", "2020034", 1_580_688_000_000)]
#[case::week("basic_week_date", "2020W061", 1_580_688_000_000)]
#[case::week_of_one_digit("week_date", "2020-W6-1", 1_580_688_000_000)]
#[case::monday_of_a_week("weekyear_week", "2020-W06", 1_580_688_000_000)]
#[case::monday_of_a_year("weekyear", "2020", 1_577_664_000_000)]
#[case::week_53("strict_week_date", "2020-W53-1", 1_609_113_600_000)]
#[case::week_53_is_the_next_years("weekyear_week", "2021-W53", 1_641_168_000_000)]
#[case::any_case("strict_week_date_time", "2020-w06-1t10:20:30.5z", MONDAY)]
#[case::time("time", "10:20:30.5Z", 37_230_500)]
#[case::one_digit("date_hour_minute", "2020-2-3T1:2", 1_580_691_720_000)]
#[case::offset("basic_date_time", "20200203T102030.5+0200", MONDAY - 7_200_000)]
#[case::offset_of_seconds("basic_date_time", "20200203T102030.5+02:00:30", MONDAY - 7_230_000)]
#[case::zone_name("basic_date_time", "20200203T102030.5Europe/Helsinki", MONDAY - 7_200_000)]
#[case::zone_name_and_offset("basic_date_time", "20200203T102030.5UTC+02:00", MONDAY - 7_200_000)]
#[case::offset_with_a_colon("rfc3339_lenient", "2020-02-03t10:20:30.5+02:00", MONDAY - 7_200_000)]
#[case::large_year("year", "12020", 317_147_356_800_000)]
#[case::large_year_with_a_sign("strict_year", "+12020", 317_147_356_800_000)]
#[case::negative_year("strict_year", "-0001", -62_198_755_200_000)]
#[case::day_past_the_month("strict_date", "2020-02-31", 1_583_107_200_000)]
#[case::day_zero("strict_date", "2020-02-00", 1_580_428_800_000)]
#[case::month_13("strict_date", "2020-13-01", 1_609_459_200_000)]
#[case::last_day("strict_date_hour", "2020-02-31T10", 1_582_970_400_000)]
#[case::midnight_at_the_end("strict_date_hour", "2020-02-03T24", 1_580_774_400_000)]
#[case::midnight_without_a_date("strict_hour", "24", 0)]
fn texts_that_are_dates(#[case] name: &str, #[case] text: &str, #[case] expected: i64) {
    assert_eq!(parse(name, text, Fill::Start), Some(expected));
}

#[rstest]
#[case::large_year_without_a_sign("strict_year", "12020")]
#[case::sign_too_much("strict_year", "+2020")]
#[case::year_zero_below("strict_year", "-0000")]
#[case::year_past_javas("year", "1000000000")]
#[case::instant_past_a_long("year", "999999999")]
#[case::strict_day("strict_date_hour_minute_second_fraction", "2020-02-31T10:20:30.5")]
#[case::strict_midnight("date_hour", "2020-02-03T24")]
#[case::past_midnight("strict_hour_minute", "24:01")]
#[case::day_32("strict_date_hour", "2020-02-32T10")]
#[case::month_13("strict_date_hour", "2020-13-01T10")]
#[case::day_0("strict_date_hour", "2020-02-00T10")]
#[case::day_of_the_year_0("ordinal_date", "2020-000")]
#[case::day_366("ordinal_date", "2021-366")]
#[case::week_0("week_date", "2020-W0-1")]
#[case::week_53("week_date", "2021-W53-1")]
#[case::week_54("weekyear_week", "2020-W54")]
#[case::weekday_8("week_date", "2020-W06-8")]
#[case::weekday_0("week_date", "2020-W06-0")]
#[case::case_matters("basic_date_time", "20200203t102030.5z")]
#[case::no_name("date_time", "2020-02-03T10:20:30.5Europe/Helsinki")]
#[case::no_seconds_in_the_offset("date_time", "2020-02-03T10:20:30.5+02:00:30")]
#[case::offset_without_a_colon("rfc3339_lenient", "2020-02-03T10:20:30+0200")]
#[case::hours_alone("rfc3339_lenient", "2020-02-03T10:20:30+02")]
#[case::offset_past_18_hours("date_time", "2020-02-03T10:20:30.5+18:01")]
#[case::offset_of_60_minutes("date_time", "2020-02-03T10:20:30.5+02:60")]
#[case::offset_of_60_seconds("basic_date_time", "20200203T102030.5+02:00:60")]
#[case::name_and_one_digit("basic_date_time", "20200203T102030.5UTC+2")]
#[case::unknown_zone("basic_date_time", "20200203T102030.5Mars")]
fn texts_that_are_not(#[case] name: &str, #[case] text: &str) {
    assert_eq!(parse(name, text, Fill::Start), None);
}

/// OpenSearch reads the upper end of a range with less care for the days of a month.
#[rstest]
#[case::day("basic_date", "20200203", Some(1_580_774_399_999))]
#[case::hour("date_hour", "2020-02-03T10", Some(1_580_727_599_999))]
#[case::minute("hour_minute", "10:20", Some(37_259_999))]
#[case::second("time_no_millis", "10:20:30Z", Some(37_230_999))]
#[case::fraction("time", "10:20:30.5Z", Some(37_230_500))]
#[case::month("year_month", "2020-02", Some(1_580_601_599_999))]
#[case::week("weekyear_week", "2020-W06", Some(1_580_774_399_999))]
#[case::last_day("date", "2020-02-31", Some(1_583_020_799_999))]
#[case::week_53("week_date", "2021-W53-1", None)]
fn ends(#[case] name: &str, #[case] text: &str, #[case] expected: Option<i64>) {
    assert_eq!(parse(name, text, Fill::End), expected);
}

#[rstest]
#[case::week("strict_basic_week_date_time", 0, "2020W061T102030.500Z")]
#[case::short_offset("basic_week_date_time", 7_200_000, "2020W061T122030.500+02")]
#[case::offset("date_time", -19_800_000, "2020-02-03T04:50:30.500-05:30")]
#[case::ordinal("ordinal_date", 0, "2020-034")]
#[case::no_zone("hour_minute_second_millis", 7_200_000, "12:20:30.500")]
#[case::camel_case("basicDate", 0, "20200203")]
#[case::seconds("epoch_second", 7_200_000, "1580725230.5")]
#[case::micros("epoch_micros", 0, "1580725230500000")]
fn dates_as_text(#[case] name: &str, #[case] offset: i64, #[case] expected: &str) {
    assert_eq!(render_at(name, MONDAY, &Zone::Fixed(offset)), expected);
}

#[rstest]
#[case::last_week_of_the_year_before(1_609_459_200_000, "2020-W53-5")]
#[case::first_week_of_the_year_after(1_577_750_400_000, "2020-W01-2")]
#[case::sunday(1_581_206_400_000, "2020-W06-7")]
#[case::negative_year(-99_999_999_999_999, "-1199-W07-4")]
fn weeks_belong_to_the_year_of_their_thursday(#[case] millis: i64, #[case] expected: &str) {
    assert_eq!(render("week_date", millis), expected);
}
