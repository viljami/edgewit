//! Java date patterns.

use rstest::rstest;

use super::{Names, Parsed, Pattern, PatternError};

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
    "Tue, 14 November 23 10:13 PM"
)]
fn dates_are_written_as_java_writes_them(
    #[case] pattern: &str,
    #[case] millis: i64,
    #[case] offset: i64,
    #[case] text: &str,
) {
    assert_eq!(Pattern::new(pattern).unwrap().format(millis, offset), text);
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

#[rstest]
#[case::quarter("yyyy QQQ")]
#[case::week_year("YYYY")]
#[case::week("ww")]
#[case::weekday("e")]
fn letters_edgewit_does_not_handle_are_refused(#[case] pattern: &str) {
    assert!(Pattern::new(pattern).is_none());
}

/// Epoch milliseconds of `text` read with `pattern` as a mapping reads it; `None` when it does not match.
fn root(pattern: &str, text: &str) -> Option<i64> {
    Pattern::compile(pattern, Names::Root)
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
    let pattern = Pattern::compile(pattern, Names::Root).unwrap();
    assert_eq!(pattern.format(millis, 0), text);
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
#[case::weeks_of_one_letter_years("Y-w", PatternError::Unsupported)]
#[case::era("yyyy G", PatternError::Unsupported)]
#[case::zone_name("yyyy z", PatternError::Unsupported)]
fn patterns_java_refuses_or_edgewit_lacks(#[case] pattern: &str, #[case] error: PatternError) {
    assert_eq!(Pattern::compile(pattern, Names::Root), Err(error));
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

#[rstest]
#[case("am", 1)]
#[case("Am", 1)]
#[case("AM", 1)]
#[case("pm", 13)]
#[case("PM", 13)]
fn ingest_reads_half_days_in_any_case(#[case] half: &str, #[case] hour: i64) {
    let pattern = Pattern::compile("yyyy-MM-dd hh a", Names::English).unwrap();
    let read = pattern.parse(&format!("1970-01-01 01 {half}"));
    assert_eq!(read.unwrap().utc(), hour * 3_600_000);
}
