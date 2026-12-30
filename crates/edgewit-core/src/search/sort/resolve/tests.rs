use rstest::rstest;
use serde_json::json;

use super::*;

fn sorted_on(spec: &SortSpec) -> Result<SortField, IndexError> {
    let mappings: Mappings = Mappings::parse(&json!({"properties": {
        "k": {"type": "keyword"}, "n": {"type": "long"}, "i": {"type": "integer"},
        "d": {"type": "double"}, "f": {"type": "float"}, "u": {"type": "unsigned_long"}, "at": {"type": "date"}, "nanos": {"type": "date_nanos"},
        "ip": {"type": "ip"}, "g": {"type": "geo_point"}, "t": {"type": "text"},
        "o": {"properties": {"x": {"type": "long"}}}
    }}))
    .unwrap();
    let on = On {
        allows_unmapped: true,
        mappings: &mappings,
        index: "i",
        uuid: "u",
        meta: None,
        documents: true,
        masks: None,
    };
    on.field(spec)
}

#[rstest]
#[case::long("n", false, Missing::Last, Key::Long(i64::MAX))]
#[case::long_descending("n", true, Missing::Last, Key::Long(i64::MIN))]
#[case::long_first("n", false, Missing::First, Key::Long(i64::MIN))]
#[case::long_first_descending("n", true, Missing::First, Key::Long(i64::MAX))]
#[case::int("i", false, Missing::Last, Key::Long(i32::MAX.into()))]
#[case::int_descending("i", true, Missing::Last, Key::Long(i32::MIN.into()))]
#[case::double("d", false, Missing::Last, Key::Double(f64::INFINITY))]
#[case::double_descending("d", true, Missing::Last, Key::Double(f64::NEG_INFINITY))]
#[case::unsigned("u", false, Missing::Last, Key::Unsigned(u64::MAX))]
#[case::unsigned_descending("u", true, Missing::Last, Key::Unsigned(0))]
#[case::unsigned_of_a_number("u", false, Missing::As(json!(u64::MAX)), Key::Unsigned(u64::MAX))]
#[case::unsigned_of_a_string("u", false, Missing::As(json!("9223372036854775808")), Key::Unsigned(1 << 63))]
#[case::keyword("k", false, Missing::First, Key::Text(None))]
#[case::long_cuts_a_fraction("n", false, Missing::As(json!(-1.5)), Key::Long(-1))]
#[case::long_stops_at_the_end("n", false, Missing::As(json!(1e30)), Key::Long(i64::MAX))]
#[case::long_keeps_low_bits("n", false, Missing::As(json!(12_345_678_901_234_567_890_u64)), Key::Long(-6_101_065_172_474_983_726))]
#[case::int_keeps_low_bits("i", false, Missing::As(json!(3_000_000_000_i64)), Key::Long(-1_294_967_296))]
#[case::int_stops_at_the_end("i", false, Missing::As(json!(1e30)), Key::Long(i32::MAX.into()))]
#[case::int_of_a_string("i", false, Missing::As(json!("-7")), Key::Long(-7))]
#[case::float_narrows("f", false, Missing::As(json!(16_777_217)), Key::Double(16_777_216.0))]
#[case::float_of_a_string("f", false, Missing::As(json!("0.5")), Key::Double(0.5))]
#[case::double_of_a_string("d", false, Missing::As(json!(" 1.5f ")), Key::Double(1.5))]
#[case::keyword_text("k", false, Missing::As(json!("B")), Key::Text(Some("B".into())))]
#[case::keyword_number("k", false, Missing::As(json!(1e30)), Key::Text(Some("1.0E30".into())))]
#[case::keyword_boolean("k", false, Missing::As(json!(true)), Key::Text(Some("true".into())))]
fn a_missing_value_sorts_as(
    #[case] field: &str,
    #[case] descending: bool,
    #[case] missing: Missing,
    #[case] expected: Key,
) {
    let mut spec = SortSpec::new(field, descending);
    spec.missing = missing;
    assert_eq!(sorted_on(&spec).unwrap().missing, expected);
}

#[test]
fn a_missing_address_sorts_as_the_address() {
    let mut spec = SortSpec::new("ip", false);
    spec.missing = Missing::As(json!("10.0.0.1"));
    let field = sorted_on(&spec).unwrap();
    assert_eq!(field.render(&field.missing), json!("10.0.0.1"));
}

#[rstest]
#[case::long("n", json!("mm"), "For input string: \"mm\"")]
#[case::long_of_a_boolean("n", json!(true), "For input string: \"true\"")]
#[case::empty_long("n", json!(""), "For input string: \"\"")]
#[case::int_out_of_range("i", json!("3000000000"), "For input string: \"3000000000\"")]
#[case::double("d", json!("mm"), "For input string: \"mm\"")]
#[case::empty_double("d", json!(" "), "empty String")]
#[case::float("f", json!("mm"), "For input string: \"mm\"")]
fn a_missing_text_that_is_no_number_is_refused(
    #[case] field: &str,
    #[case] missing: Value,
    #[case] reason: &str,
) {
    let mut spec = SortSpec::new(field, false);
    spec.missing = Missing::As(missing);
    let err = sorted_on(&spec).unwrap_err();
    assert_eq!(
        (err.kind, err.reason.as_str()),
        (ErrorKind::NumberFormatException, reason)
    );
}

#[test]
fn a_missing_text_that_is_no_address_is_refused() {
    let mut spec = SortSpec::new("ip", false);
    spec.missing = Missing::As(json!("mm"));
    let err = sorted_on(&spec).unwrap_err();
    assert_eq!(err.reason, "'mm' is not an IP string literal.");
}

#[rstest]
#[case::long_as_double("n", NumericType::Double, SortKind::Double)]
#[case::double_as_long("d", NumericType::Long, SortKind::Long)]
#[case::int_as_date("i", NumericType::Date, SortKind::Long)]
#[case::date_as_nanoseconds("at", NumericType::DateNanos, SortKind::Long)]
fn numeric_type_changes_the_kind(
    #[case] field: &str,
    #[case] numeric_type: NumericType,
    #[case] expected: SortKind,
) {
    let mut spec = SortSpec::new(field, false);
    spec.numeric_type = Some(numeric_type);
    assert_eq!(sorted_on(&spec).unwrap().kind, expected);
}

#[rstest]
#[case::as_they_are("at", None, Unit::Millis, Unit::Millis)]
#[case::nanos_as_they_are("nanos", None, Unit::Nanos, Unit::Nanos)]
#[case::nanos_as_longs("nanos", Some(NumericType::Long), Unit::Nanos, Unit::Nanos)]
#[case::nanos_as_dates("nanos", Some(NumericType::Date), Unit::Nanos, Unit::Millis)]
#[case::nanos_as_doubles("nanos", Some(NumericType::Double), Unit::Nanos, Unit::Millis)]
#[case::dates_as_nanos("at", Some(NumericType::DateNanos), Unit::Millis, Unit::Nanos)]
fn numeric_type_says_what_a_date_counts(
    #[case] field: &str,
    #[case] numeric_type: Option<NumericType>,
    #[case] stored: Unit,
    #[case] wanted: Unit,
) {
    let mut spec = SortSpec::new(field, false);
    spec.numeric_type = numeric_type;
    let dates = sorted_on(&spec).unwrap().dates.unwrap();
    assert_eq!((dates.stored, dates.wanted), (stored, wanted));
}

#[rstest]
#[case::long("long", SortKind::Long)]
#[case::short("short", SortKind::Int)]
#[case::float("float", SortKind::Float)]
#[case::keyword("keyword", SortKind::Keyword)]
#[case::ip("ip", SortKind::Ip)]
fn unmapped_type_gives_the_kind_of_a_field_the_index_lacks(
    #[case] name: &str,
    #[case] expected: SortKind,
) {
    for field in ["nope", "o"] {
        let mut spec = SortSpec::new(field, false);
        spec.unmapped_type = Some(name.to_owned());
        assert_eq!(sorted_on(&spec).unwrap().kind, expected);
    }
}

#[rstest]
#[case::none(None, "No mapping found for [nope] in order to sort on")]
#[case::unknown(Some("bogus"), "No mapper found for type [bogus]")]
#[case::object(
    Some("object"),
    "[unmapped_type] cannot be [object], which has no values to sort by"
)]
#[case::text(
    Some("text"),
    "Text fields are not optimised for operations that require per-document field data like aggregations and \
     sorting, so these operations are disabled by default. Please use a keyword field instead. Alternatively, set \
     fielddata=true on [__anonymous_text] in order to load field data by uninverting the inverted index. Note that \
     this can use significant memory."
)]
#[case::geo_point(
    Some("geo_point"),
    "can't sort on geo_point field without using specific sorting feature, like geo_distance"
)]
fn an_unmapped_field_is_refused(#[case] unmapped_type: Option<&str>, #[case] reason: &str) {
    let mut spec = SortSpec::new("nope", false);
    spec.unmapped_type = unmapped_type.map(str::to_owned);
    assert_eq!(sorted_on(&spec).unwrap_err().reason, reason);
}

#[rstest]
#[case::mode_of_keywords(
    "k",
    Some(SortMode::Avg),
    None,
    "we only support AVG, MEDIAN and SUM on number based fields"
)]
#[case::mode_of_the_index(
    "_index",
    Some(SortMode::Sum),
    None,
    "we only support AVG, MEDIAN and SUM on number based fields"
)]
#[case::median_of_points(
    "g",
    Some(SortMode::Median),
    Some(NumericType::Long),
    "we only support AVG, MEDIAN and SUM on number based fields"
)]
#[case::numeric_type_of_addresses(
    "ip",
    None,
    Some(NumericType::Long),
    "[numeric_type] option cannot be set on a non-numeric field, got ip"
)]
#[case::nanoseconds_of_numbers(
    "n",
    None,
    Some(NumericType::DateNanos),
    "trying to convert a known date time formatter to a nanosecond one, wrong field used?"
)]
fn a_parameter_that_does_not_fit_the_field_is_refused(
    #[case] field: &str,
    #[case] mode: Option<SortMode>,
    #[case] numeric_type: Option<NumericType>,
    #[case] reason: &str,
) {
    let mut spec = SortSpec::new(field, false);
    spec.mode = mode;
    spec.numeric_type = numeric_type;
    assert_eq!(sorted_on(&spec).unwrap_err().reason, reason);
}

#[test]
fn min_and_max_fit_every_field() {
    for field in ["k", "ip", "n", "_index"] {
        let mut spec = SortSpec::new(field, false);
        spec.mode = Some(SortMode::Max);
        assert!(sorted_on(&spec).is_ok(), "{field}");
    }
}
