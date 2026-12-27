//! Java date patterns.

use std::fmt::Write;

use rstest::rstest;

use super::{Locale, Parsed, Pattern, PatternError, zoned};
use crate::{aggs::zone::Zone, date_format::Fill, moment::Moment};

#[rstest]
#[case(
    "yyyy-MM-dd'T'HH:mm:ss.SSSXXX",
    1_700_000_000_123,
    0,
    "2023-11-14T22:13:20.123Z"
)]
#[case(
    "yyyy-MM-dd'T'HH:mm:ss.SSSXXX",
    1_700_000_000_123,
    7_200_000,
    "2023-11-15T00:13:20.123+02:00"
)]
#[case("dd/MMM/yyyy:HH:mm:ss Z", 0, -25_200_000, "31/Dec/1969:17:00:00 -0700")]
#[case(
    "EEE, d MMMM yy hh:mm a",
    1_700_000_000_000,
    0,
    "Tue, 14 Nov 23 10:13 PM"
)]
fn dates_are_written_as_java_writes_them(
    #[case] pattern: &str,
    #[case] millis: i64,
    #[case] offset: i64,
    #[case] text: &str,
) {
    assert_eq!(
        Pattern::new(pattern)
            .unwrap()
            .format(millis, &Zone::Fixed(offset)),
        text
    );
}

#[rstest]
#[case(
    "dd/MMM/yyyy:HH:mm:ss Z",
    "10/Oct/2000:13:55:36 -0700",
    Some(Parsed::Offset(971_211_336_000, -25_200_000))
)]
#[case(
    "yyyy-MM-dd HH:mm:ss",
    "2026-07-01 12:00:00",
    Some(Parsed::Local(1_782_907_200_000))
)]
#[case(
    "yyyy-MM-dd'T'HH:mm:ss.SSSXXX",
    "2026-07-01T12:00:00.250Z",
    Some(Parsed::Offset(1_782_907_200_250, 0))
)]
#[case(
    "d.M.yyyy h:mm a",
    "1.7.2026 1:30 PM",
    Some(Parsed::Local(1_782_912_600_000))
)]
#[case("yyyy-MM-dd", "2026-02-30", None)]
#[case("yyyy-MM-dd", "2026-07-01 trailing", None)]
fn dates_are_read_as_java_reads_them(
    #[case] pattern: &str,
    #[case] text: &str,
    #[case] parsed: Option<Parsed>,
) {
    assert_eq!(Pattern::new(pattern).unwrap().parse(text), parsed);
}

/// What OpenSearch 3.10.1 reads with each pattern, alone and as the upper bound of a range.
#[test]
fn every_letter_is_read_as_opensearch_reads_it() {
    let cases: Vec<(String, String, Option<i64>, Option<i64>)> =
        serde_json::from_str(include_str!("read.json")).unwrap();
    let mut wrong = String::new();
    for (pattern, text, start, end) in cases {
        let Ok(read) = Pattern::compile(&pattern, Locale::ROOT) else {
            let _ = writeln!(wrong, "{pattern} is refused");
            continue;
        };
        let millis = |fill| read.read(&text, fill).map(|read| read.parsed.utc());
        let ours = (millis(Fill::Start), millis(Fill::End));
        if ours != (start, end) {
            let _ = writeln!(
                wrong,
                "{pattern} | {text} | {ours:?}, not {:?}",
                (start, end)
            );
        }
    }
    assert!(wrong.is_empty(), "{wrong}");
}

/// The 6th day of a week is no Friday and no Sunday. Java looks at the two in the order of a map with random hashes, so
/// OpenSearch refuses such a date after about three of four starts, and reads the number after the others.
#[rstest]
fn two_weekdays_have_to_be_one(
    #[values("E", "eee", "ccc")] letters: &str,
    #[values(("Fri", None), ("Sun", None), ("Sat", Some(1_720_224_000_000)))] day: (
        &str,
        Option<i64>,
    ),
) {
    let read = root(
        &format!("YYYY-ww-e {letters}"),
        &format!("2024-27-6 {}", day.0),
    );
    assert_eq!(read, day.1);
}

/// What OpenSearch 3.10.1 writes with each pattern in UTC, and its Java 25 in other zones.
#[test]
fn every_letter_is_written_as_opensearch_writes_it() {
    let cases: Vec<(String, i64, u32, String, String)> =
        serde_json::from_str(include_str!("write.json")).unwrap();
    let mut wrong = String::new();
    for (pattern, millis, nanos, zone, text) in cases {
        let zone = match zone.as_str() {
            "+01:02:03" => Zone::Fixed(3_723_000),
            id => Zone::parse(id).unwrap(),
        };
        let ours = Pattern::compile(&pattern, Locale::ROOT)
            .map(|pattern| pattern.write(Moment { millis, nanos }, &zone));
        if ours.as_ref() != Ok(&text) {
            let _ = writeln!(wrong, "{pattern} | {millis} | {ours:?}, not {text}");
        }
    }
    assert!(wrong.is_empty(), "{wrong}");
}

/// Epoch milliseconds of `text` read with `pattern` as a mapping reads it; `None` when it does not match.
fn root(pattern: &str, text: &str) -> Option<i64> {
    Pattern::compile(pattern, Locale::ROOT)
        .unwrap()
        .parse(text)
        .map(Parsed::utc)
}

// Every case below was read by OpenSearch 3.10.1 from a date field with that `format`.
#[rstest]
#[case::names_in_their_case("MMM d, yyyy", "May 6, 2025", Some(1_746_489_600_000))]
#[case::lower_case_name("MMM d, yyyy", "may 6, 2025", None)]
#[case::single_letter_any_width("MMM d, yyyy", "May 006, 2025", Some(1_746_489_600_000))]
#[case::four_letter_year_exactly("yyyy-MM-dd", "12025-05-06", None)]
#[case::doubled_letter_two_digits("yyyy-MM-dd", "2025-5-06", None)]
#[case::two_digit_year("yy-MM-dd", "99-05-06", Some(4_081_708_800_000))]
#[case::no_year_is_1970("MM-dd", "05-06", Some(10_800_000_000))]
#[case::half_day_hour_without_marker("yyyy-MM-dd h:mm", "2025-05-06 1:04", Some(1_746_489_600_000))]
#[case::half_day_hour_over_twelve("yyyy-MM-dd h:mm", "2025-05-06 13:04", None)]
#[case::optional_left_out("yyyy-MM-dd[ HH:mm[:ss]]", "2025-05-06", Some(1_746_489_600_000))]
#[case::optional_inner_left_out(
    "yyyy-MM-dd[ HH:mm[:ss]]",
    "2025-05-06 13:04",
    Some(1_746_536_640_000)
)]
#[case::optional_partly_given("yyyy-MM-dd[ HH:mm[:ss]]", "2025-05-06 13", None)]
#[case::offset_z(
    "yyyy-MM-dd HH:mm Z",
    "2025-05-06 13:04 +0200",
    Some(1_746_529_440_000)
)]
#[case::offset_z_no_colon("yyyy-MM-dd HH:mm Z", "2025-05-06 13:04 +02:00", None)]
#[case::offset_z_no_zulu("yyyy-MM-dd HH:mm Z", "2025-05-06 13:04 Z", None)]
#[case::offset_xxx(
    "yyyy-MM-dd HH:mm XXX",
    "2025-05-06 13:04 +02:00",
    Some(1_746_529_440_000)
)]
#[case::offset_xxx_zulu("yyyy-MM-dd HH:mm XXX", "2025-05-06 13:04 Z", Some(1_746_536_640_000))]
#[case::offset_xxx_no_compact("yyyy-MM-dd HH:mm XXX", "2025-05-06 13:04 +0200", None)]
#[case::offset_x_hours("yyyy-MM-dd HH:mm X", "2025-05-06 13:04 +02", Some(1_746_529_440_000))]
#[case::offset_x_minutes(
    "yyyy-MM-dd HH:mm X",
    "2025-05-06 13:04 +0230",
    Some(1_746_527_640_000)
)]
#[case::offset_zzzzz("yyyy-MM-dd ZZZZZ", "2025-05-06 +02:00", Some(1_746_482_400_000))]
#[case::offset_xxx_lower_no_zulu("yyyy-MM-dd xxx", "2025-05-06 Z", None)]
#[case::adjacent_numbers(
    "yyyyMMdd'T'HHmmss.SSS",
    "20250506T130405.123",
    Some(1_746_536_645_123)
)]
#[case::fraction_exact_width("yyyyMMdd'T'HHmmss.SSS", "20250506T130405.12", None)]
#[case::variable_year_before_fixed("yMMdd", "20250506", Some(1_746_489_600_000))]
#[case::day_name_not_checked(
    "EEE, dd MMM yyyy HH:mm:ss Z",
    "Mon, 06 May 2025 13:04:05 +0000",
    Some(1_746_536_645_000)
)]
#[case::full_name_is_short("MMMM d yyyy", "September 6 2025", None)]
#[case::marker_in_its_case("dd/MM/yyyy a hh", "06/05/2025 pm 01", None)]
#[case::marker("dd/MM/yyyy a hh", "06/05/2025 PM 01", Some(1_746_536_400_000))]
#[case::day_of_year("D yyyy", "126 2025", Some(1_746_489_600_000))]
#[case::year_with_a_sign("yyyy-MM-dd", "+12020-01-02", Some(317_147_443_200_000))]
#[case::week("YYYY-ww", "2020-06", Some(1_580_688_000_000))]
#[case::week_of_one_digit("YYYY-w", "2020-6", Some(1_580_688_000_000))]
#[case::weekday("YYYY-'W'ww-e", "2020-W06-3", Some(1_580_860_800_000))]
#[case::five_letter_year("yyyyy-MM-dd", "02025-05-06", Some(1_746_489_600_000))]
fn dates_are_read_as_mappings_read_them(
    #[case] pattern: &str,
    #[case] text: &str,
    #[case] millis: Option<i64>,
) {
    assert_eq!(root(pattern, text), millis, "{pattern} {text}");
}

// As OpenSearch 3.10.1 shows them in `value_as_string`.
#[rstest]
#[case::short_names("MMMM EEEE MMM EEE a", 1_757_170_800_000, "Sep Sat Sep Sat PM")]
#[case::offsets("ZZZZZ xxx x Z X", 1_757_170_800_000, "Z +00:00 +00 +0000 Z")]
#[case::optional_written("yyyy-MM-dd[ HH:mm]", 1_746_536_640_000, "2025-05-06 13:04")]
#[case::single_letters("y-M-d H:m:s", 1_746_493_445_000, "2025-5-6 1:4:5")]
fn dates_are_written_as_mappings_write_them(
    #[case] pattern: &str,
    #[case] millis: i64,
    #[case] text: &str,
) {
    let pattern = Pattern::compile(pattern, Locale::ROOT).unwrap();
    assert_eq!(pattern.format(millis, &Zone::UTC), text);
}

#[rstest]
#[case::unknown("yyyy-bb", PatternError::Invalid("Unknown pattern letter: b".to_owned()))]
#[case::too_many("ddd", PatternError::Invalid("Too many pattern letters: d".to_owned()))]
#[case::reserved("yyyy#", PatternError::Invalid("Pattern includes reserved character: '#'".to_owned()))]
#[case::unopened(
    "yyyy]",
    PatternError::Invalid("Pattern invalid as it contains ] without previous [".to_owned())
)]
#[case::fraction(
    "SSSSSSSSSS",
    PatternError::Invalid("Minimum width must be from 0 to 9 inclusive but was 10".to_owned())
)]
#[case::one_v("V", PatternError::Invalid("Pattern letter count must be 2: V".to_owned()))]
#[case::two_o("OO", PatternError::Invalid("Pattern letter count must be 1 or 4: O".to_owned()))]
#[case::two_c("cc", PatternError::Invalid("Invalid pattern \"cc\"".to_owned()))]
#[case::twenty_digits(
    "yyyyyyyyyyyyyyyyyyyy",
    PatternError::Invalid("The minimum width must be from 1 to 19 inclusive but was 20".to_owned())
)]
#[case::zone_name("yyyy zzzz", PatternError::Unsupported)]
#[case::zone_without_a_season("yyyy v", PatternError::Unsupported)]
#[case::part_of_a_day("yyyy h B", PatternError::Unsupported)]
fn patterns_java_refuses_or_edgewit_lacks(#[case] pattern: &str, #[case] error: PatternError) {
    assert_eq!(Pattern::compile(pattern, Locale::ROOT), Err(error));
}

#[rstest]
#[case::three_digits_in_a_row("yyyyDDD", "2025126", Some(1_746_489_600_000))]
#[case::day_of_year_of_three_digits("DDD yyyy", "26 2025", None)]
#[case::day_of_year_of_two_digits("DD yyyy", "126 2025", Some(1_746_489_600_000))]
#[case::week_of_three_digits("YYYY-w", "2020-006", None)]
#[case::one_weekday("YYYY-ww-e", "2020-06-03", None)]
fn numbers_have_their_letters_width(
    #[case] pattern: &str,
    #[case] text: &str,
    #[case] millis: Option<i64>,
) {
    assert_eq!(root(pattern, text), millis);
}

/// The locale of a tag as a mapping gives it.
fn locale(tag: &str) -> Locale {
    Locale::of(&super::tag(tag).unwrap())
}

// As OpenSearch 3.10.1 shows them in `docvalue_fields`.
#[rstest]
#[case::root("", "Aug Aug Sun Sun PM")]
#[case::unknown("zzz", "Aug Aug Sun Sun PM")]
#[case::no_language("_FI", "Aug Aug Sun Sun PM")]
#[case::french("fr", "août août dim. dimanche PM")]
#[case::country("fr-CA", "août août dim. dimanche p.m.")]
#[case::country_like_its_language("fr-FR", "août août dim. dimanche PM")]
#[case::british("en-GB", "Aug August Sun Sunday pm")]
#[case::japanese("ja", "8月 8月 日 日曜日 午後")]
#[case::variant("ca-ES-valencia", "d’ag. d’agost dg. diumenge p.\u{a0}m.")]
fn names_are_those_of_the_locale(#[case] tag: &str, #[case] shown: &str) {
    let pattern = Pattern::compile("MMM MMMM EEE EEEE a", locale(tag)).unwrap();
    // 2024-08-04T12:00:00Z
    assert_eq!(pattern.format(1_722_772_800_000, &Zone::UTC), shown);
}

#[rstest]
#[case::short("fr", "d MMM yyyy", "4 août 2024", true)]
#[case::long("fr", "d MMMM yyyy", "4 février 2024", true)]
#[case::its_case("fr", "d MMMM yyyy", "4 Février 2024", false)]
#[case::other_width("fr", "d MMMM yyyy", "4 févr. 2024", false)]
#[case::english("fr", "d MMMM yyyy", "4 February 2024", false)]
#[case::weekday("de", "EEEE d.M.yyyy", "Sonntag 4.8.2024", true)]
#[case::half("ja", "yyyy-M-d a h", "2024-8-4 午後 3", true)]
#[case::half_of_the_root("ja", "yyyy-M-d a h", "2024-8-4 PM 3", false)]
fn names_are_read_in_the_locale(
    #[case] tag: &str,
    #[case] pattern: &str,
    #[case] text: &str,
    #[case] is_read: bool,
) {
    let pattern = Pattern::compile(pattern, locale(tag)).unwrap();
    assert_eq!(pattern.parse(text).is_some(), is_read);
}

/// `thg 1` is January, and the start of the names of the last three months.
#[test]
fn the_longest_name_is_read() {
    let pattern = Pattern::compile("d MMM yyyy", locale("vi")).unwrap();
    let months = [1, 10, 11, 12].map(|month| {
        let millis = pattern.parse(&format!("2 thg {month} 2024")).unwrap().utc();
        Pattern::new("M").unwrap().format(millis, &Zone::UTC)
    });
    assert_eq!(months, ["1", "10", "11", "12"]);
}

// As OpenSearch 3.10.1 shows them.
#[rstest]
#[case::monday_of_four_days("fr-FR", "2023-52-7 2020-53-5 2024-52-7 2024-01-1")]
#[case::sunday_of_one_day("fr", "2024-01-1 2021-01-6 2025-01-1 2024-01-2")]
#[case::sunday_of_one_day_here("en-US", "2024-01-1 2021-01-6 2025-01-1 2024-01-2")]
#[case::saturday("ar-EG", "2024-01-2 2021-01-7 2025-01-2 2024-01-3")]
#[case::monday_of_one_day("tr-TR", "2023-53-7 2021-01-5 2024-52-7 2024-01-1")]
fn weeks_are_those_of_the_country(#[case] tag: &str, #[case] shown: &str) {
    let pattern = Pattern::compile("YYYY-ww-e", locale(tag)).unwrap();
    let days = Pattern::new("yyyy-MM-dd").unwrap();
    let weeks = ["2023-12-31", "2021-01-01", "2024-12-29", "2024-01-01"].map(|day| {
        let millis = days.parse(day).unwrap().utc();
        let week = pattern.format(millis, &Zone::UTC);
        assert_eq!(pattern.parse(&week).unwrap().utc(), millis, "{week}");
        week
    });
    assert_eq!(weeks.join(" "), shown);
}

#[rstest]
#[case::sunday("en-US", "2024-02", Some("2024-01-07"))]
#[case::monday("de-DE", "2024-02", Some("2024-01-08"))]
#[case::saturday("ar-EG", "2024-02", Some("2024-01-06"))]
#[case::past_the_last("en-US", "2024-53", Some("2024-12-29"))]
#[case::no_week("en-US", "2024-54", None)]
fn a_week_is_its_first_day(#[case] tag: &str, #[case] week: &str, #[case] day: Option<&str>) {
    let pattern = Pattern::compile("YYYY-ww", locale(tag)).unwrap();
    let days = Pattern::new("yyyy-MM-dd").unwrap();
    let read = pattern
        .parse(week)
        .map(|parsed| days.format(parsed.utc(), &Zone::UTC));
    assert_eq!(read.as_deref(), day);
}

/// Java knows a zone's short names in every language, Edgewit those in English.
#[rstest]
#[case::root("und", true)]
#[case::english("en-GB", true)]
#[case::finnish("fi", false)]
fn short_zone_names_are_english(#[case] tag: &str, #[case] is_read: bool) {
    assert_eq!(Pattern::compile("z", locale(tag)).is_ok(), is_read);
}

/// Java writes `EEST`; Edgewit has no such names to write.
#[test]
fn a_zone_without_a_name_is_written_as_its_offset() {
    let written = Pattern::compile("z VV", Locale::ROOT)
        .unwrap()
        .format(1_746_493_445_000, &Zone::parse("Europe/Helsinki").unwrap());

    assert_eq!(written, "GMT+03:00 Europe/Helsinki");
}

#[rstest]
#[case::utc("1970-01-01T00:00:01.234Z", Some(1234))]
#[case::offset("1970-01-01T01:00:01+01:00", Some(1000))]
#[case::no_offset("1970-01-01T00:00:01", None)]
#[case::no_time("1970-01-01", None)]
#[case::space("1970-01-01 00:00:01Z", None)]
#[case::text("T", None)]
fn a_time_with_an_offset_is_read(#[case] text: &str, #[case] millis: Option<i64>) {
    assert_eq!(zoned(text), millis);
}
