use rstest::rstest;
use serde_json::{Value, json};

use super::{End, Relation, Skips, joined, read, shown, split};
use crate::{fields::Indexed, mapping::FieldType};

const DATE: FieldType = FieldType::Date(None);

fn read_as(of: &FieldType, value: &Value) -> Result<String, (String, Skips)> {
    read(of, "r", value, true).map_err(|unfit| (unfit.why.reason, unfit.skips))
}

/// The range from `low` to `high` as it is indexed.
fn range(low: End, high: End) -> String {
    low.code() + &high.code()
}

#[rstest]
#[case::whole(&[i64::MIN, -5, -1, 0, 1, 5, i64::MAX].map(End::Whole))]
#[case::fractions(&[f64::NEG_INFINITY, -1.5, -1e-300, 0.0, 1e-300, 1.5, 2.0, f64::INFINITY].map(End::Fraction))]
#[case::addresses(&[0, 1, 255, 256, u128::MAX].map(End::Address))]
fn codes_sort_as_the_ends_do(#[case] ends: &[End]) {
    let codes: Vec<String> = ends.iter().map(|end| end.code()).collect();
    assert!(codes.is_sorted(), "{codes:?}");
    let lengths: Vec<usize> = codes.iter().map(String::len).collect();
    assert!(lengths.iter().all(|length| *length == lengths[0]));
}

#[rstest]
#[case::integer(FieldType::Integer, End::Whole(4), [End::Whole(5), End::Whole(3)])]
#[case::integer_goes_round(FieldType::Integer, End::Whole(2_147_483_647), [End::Whole(-2_147_483_648), End::Whole(2_147_483_646)])]
#[case::long(FieldType::Long, End::Whole(2_147_483_647), [End::Whole(2_147_483_648), End::Whole(2_147_483_646)])]
#[case::long_goes_round(FieldType::Long, End::Whole(i64::MIN), [End::Whole(-9_223_372_036_854_775_807), End::Whole(i64::MAX)])]
#[case::float(FieldType::Float, End::Fraction(1.0), [End::Fraction(1.000_000_119_209_289_6), End::Fraction(0.999_999_940_395_355_2)])]
#[case::double(FieldType::Double, End::Fraction(1.0), [End::Fraction(1.000_000_000_000_000_2), End::Fraction(0.999_999_999_999_999_9)])]
#[case::address(FieldType::Ip, End::Address(9), [End::Address(10), End::Address(8)])]
fn an_end_has_neighbours(#[case] of: FieldType, #[case] end: End, #[case] expected: [End; 2]) {
    let neighbours = [true, false].map(|above| end.next(&of, above));
    assert_eq!(neighbours, expected.map(Some));
}

#[test]
fn nothing_lies_past_the_addresses() {
    assert_eq!(End::Address(u128::MAX).next(&FieldType::Ip, true), None);
    assert_eq!(End::Address(0).next(&FieldType::Ip, false), None);
}

#[rstest]
#[case::whole(FieldType::Long, End::Whole(-7), "-7")]
#[case::float(FieldType::Float, End::Fraction(7.000_000_476_837_158), "7.0000005")]
#[case::double(
    FieldType::Double,
    End::Fraction(7.000_000_476_837_158),
    "7.000000476837158"
)]
#[case::infinite_float(FieldType::Float, End::Fraction(f64::INFINITY), "Infinity")]
#[case::ipv4(FieldType::Ip, End::Address(0xffff_0a00_0006), "/10.0.0.6")]
#[case::ipv6(FieldType::Ip, End::Address(0x1_0000), "/0:0:0:0:0:0:1:0")]
fn ends_are_shown_as_in_java(#[case] of: FieldType, #[case] end: End, #[case] expected: &str) {
    assert_eq!(end.shown(&of), expected);
}

#[rstest]
#[case::closed(FieldType::Integer, json!({"gte": 1, "lte": 5}), [End::Whole(1), End::Whole(5)])]
#[case::exclusive(FieldType::Integer, json!({"gt": 1, "lt": 5}), [End::Whole(2), End::Whole(4)])]
#[case::open(FieldType::Integer, json!({}), [End::Whole(-2_147_483_648), End::Whole(2_147_483_647)])]
#[case::null_is_open(FieldType::Integer, json!({"gte": null, "lte": 5}), [End::Whole(-2_147_483_648), End::Whole(5)])]
#[case::open_long(FieldType::Long, json!({"gte": 1}), [End::Whole(1), End::Whole(i64::MAX)])]
#[case::open_double(FieldType::Double, json!({"lte": 1}), [End::Fraction(f64::NEG_INFINITY), End::Fraction(1.0)])]
#[case::open_address(FieldType::Ip, json!({"lte": "::9"}), [End::Address(0), End::Address(9)])]
#[case::from_an_address(FieldType::Ip, json!({"gte": "::9"}), [End::Address(9), End::Address(u128::MAX)])]
#[case::one_value(FieldType::Integer, json!({"gte": 5, "lte": 5}), [End::Whole(5), End::Whole(5)])]
#[case::coerced(FieldType::Integer, json!({"gte": "1.7"}), [End::Whole(1), End::Whole(2_147_483_647)])]
#[case::day(DATE, json!({"gte": "1970-01-02", "lte": "1970-01-03"}), [End::Whole(86_400_000), End::Whole(172_800_000)])]
#[case::block(FieldType::Ip, json!("10.0.0.7/8"), [End::Address(0xffff_0a00_0000), End::Address(0xffff_0aff_ffff)])]
#[case::whole_block(FieldType::Ip, json!("10.0.0.7/32"), [End::Address(0xffff_0a00_0007), End::Address(0xffff_0a00_0007)])]
#[case::ipv6_block(FieldType::Ip, json!("::1/128"), [End::Address(1), End::Address(1)])]
fn documents_give_ranges(#[case] of: FieldType, #[case] value: Value, #[case] ends: [End; 2]) {
    let [low, high] = ends;
    assert_eq!(read_as(&of, &value), Ok(range(low, high)));
}

#[rstest]
#[case::reversed(FieldType::Integer, json!({"gte": 5, "lte": 4}), "min value (5) is greater than max value (4)", Skips::Silently)]
#[case::nothing_between(FieldType::Integer, json!({"gt": 4, "lt": 5}), "min value (5) is greater than max value (4)", Skips::Silently)]
#[case::reversed_addresses(FieldType::Ip, json!({"gte": "::2", "lte": "::1"}), "min value cannot be greater than max value for InetAddressRange field", Skips::Silently)]
#[case::number(FieldType::Integer, json!(5), "error parsing field [r], expected an object but got r", Skips::Silently)]
#[case::text(DATE, json!("2020-01-01"), "error parsing field [r], expected an object but got r", Skips::Silently)]
#[case::letters(FieldType::Integer, json!({"gte": "a"}), "For input string: \"a\"", Skips::Named)]
#[case::unknown(FieldType::Integer, json!({"from": 1}), "error parsing field [r], with unknown parameter [from]", Skips::Not)]
#[case::two_starts(FieldType::Integer, json!({"gt": 1, "gte": 1}), "error parsing field [r], invalid lower bound (gt/gte)", Skips::Not)]
#[case::two_ends(FieldType::Integer, json!({"lt": 1, "lte": 1}), "error parsing field [r], invalid upper bound (lt/lte)", Skips::Not)]
#[case::now(DATE, json!({"gte": "now"}), "could not read the current timestamp", Skips::Not)]
#[case::no_date(DATE, json!({"gte": ""}), "cannot parse empty date", Skips::Not)]
#[case::no_address(FieldType::Ip, json!({"gte": "x"}), "'x' is not an IP string literal.", Skips::Named)]
#[case::spaced_address(FieldType::Ip, json!({"gte": " ::1"}), "' ::1' is not an IP string literal.", Skips::Named)]
#[case::past_the_last(FieldType::Ip, json!({"gt": "ffff:ffff:ffff:ffff:ffff:ffff:ffff:ffff"}), "Overflow: there is no greater InetAddress than ffff:ffff:ffff:ffff:ffff:ffff:ffff:ffff", Skips::Not)]
#[case::before_the_first(FieldType::Ip, json!({"lt": "::"}), "Underflow: there is no smaller InetAddress than 0:0:0:0:0:0:0:0", Skips::Not)]
#[case::no_block(FieldType::Ip, json!("10.0.0.1"), "Expected [ip/prefix] but was [10.0.0.1]", Skips::Named)]
#[case::two_slashes(FieldType::Ip, json!("10.0.0.0/8/9"), "Expected [ip/prefix] but was [10.0.0.0/8/9]", Skips::Named)]
#[case::long_prefix(FieldType::Ip, json!("10.0.0.0/33"), "Illegal prefix length [33] in [10.0.0.0/33]. Must be 0-32 for IPv4 ranges, 0-128 for IPv6 ranges", Skips::Named)]
#[case::longest_prefix(FieldType::Ip, json!("::/129"), "Illegal prefix length [129] in [::/129]. Must be 0-32 for IPv4 ranges, 0-128 for IPv6 ranges", Skips::Named)]
fn values_that_are_no_range_are_refused(
    #[case] of: FieldType,
    #[case] value: Value,
    #[case] why: &str,
    #[case] skips: Skips,
) {
    assert_eq!(read_as(&of, &value), Err((why.to_owned(), skips)));
}

#[test]
fn a_mapped_ipv4_address_has_no_block() {
    let refused = read_as(&FieldType::Ip, &json!("::ffff:10.0.0.0/104"));
    let (why, _) = refused.unwrap_err();
    assert!(
        why.starts_with("CIDR notation is not allowed with IPv6-mapped IPv4 address"),
        "{why}"
    );
}

#[test]
fn without_coercion_an_end_is_a_whole_number() {
    let strict = |value: Value| read(&FieldType::Integer, "r", &value, false).is_ok();
    assert!(strict(json!({"gte": 1})));
    assert!(!strict(json!({"gte": 1.5})));
    assert!(!strict(json!({"gte": "1"})));
}

#[rstest]
#[case::ends(FieldType::Integer, json!({"gte": 1, "lt": 5}), Some(json!({"gte": "1", "lt": "5"})))]
#[case::null(FieldType::Integer, json!({"gte": 1, "lt": null}), Some(json!({"gte": "1"})))]
#[case::unreadable(FieldType::Integer, json!({"gte": "a"}), None)]
#[case::block(FieldType::Ip, json!("0:0::1/64"), Some(json!("::1/64")))]
#[case::no_block(FieldType::Ip, json!("::1"), None)]
#[case::number(FieldType::Integer, json!(1), None)]
fn fields_show_what_a_document_gave(
    #[case] of: FieldType,
    #[case] value: Value,
    #[case] expected: Option<Value>,
) {
    let show = |end: &Indexed| match end {
        Indexed::Long(number) => number.to_string().into(),
        _ => Value::Null,
    };
    assert_eq!(shown(&of, &value, &show), expected);
}

/// Against the range from 10 to 20.
#[rstest]
#[case::before(1, 9, [false, false, false])]
#[case::up_to_its_start(1, 10, [true, false, false])]
#[case::from_its_end(20, 30, [true, false, false])]
#[case::after(21, 30, [false, false, false])]
#[case::inside(11, 19, [true, true, false])]
#[case::same(10, 20, [true, true, true])]
#[case::around(9, 21, [true, false, true])]
#[case::from_its_start(10, 21, [true, false, true])]
#[case::to_its_end(9, 20, [true, false, true])]
#[case::over_its_start(9, 19, [true, false, false])]
#[case::over_its_end(11, 21, [true, false, false])]
fn ranges_lie_to_each_other(#[case] low: i64, #[case] high: i64, #[case] expected: [bool; 3]) {
    let asked = [10, 20].map(|end| End::Whole(end).code());
    let asked = asked.each_ref().map(String::as_bytes);
    let far = range(End::Whole(-50), End::Whole(-40));
    let own = range(End::Whole(low), End::Whole(high));
    let ranges = joined(vec![&own, &far]);
    let relations = [Relation::Intersects, Relation::Within, Relation::Contains];
    let holds = relations.map(|relation| relation.holds(ranges[0].as_bytes(), asked));
    assert_eq!(holds, expected);
}

#[test]
fn the_ranges_of_a_document_are_in_order_and_each_once() {
    assert_eq!(joined(vec!["34", "12", "34"]), ["1234"]);
}

#[rstest]
#[case::one_text(2000, &[64_000])]
#[case::two_texts(2001, &[64_000, 32])]
fn many_ranges_fill_several_texts(#[case] count: i64, #[case] expected: &[usize]) {
    let ranges: Vec<String> = (0..count)
        .map(|at| range(End::Whole(at), End::Whole(at)))
        .collect();
    let texts = joined(ranges.iter().map(String::as_str).collect());
    let lengths: Vec<usize> = texts.iter().map(String::len).collect();
    assert_eq!(lengths, expected);
    assert_eq!(texts.concat(), ranges.concat());
}

#[rstest]
#[case::whole(FieldType::Long, End::Whole(i64::MIN), End::Whole(-1))]
#[case::dates(FieldType::Date(None), End::Whole(0), End::Whole(i64::MAX))]
#[case::fractions(FieldType::Double, End::Fraction(-1.5), End::Fraction(0.25))]
#[case::no_ends(
    FieldType::Float,
    End::Fraction(f64::NEG_INFINITY),
    End::Fraction(f64::INFINITY)
)]
#[case::addresses(FieldType::Ip, End::Address(7), End::Address(u128::MAX))]
fn ranges_are_read_as_they_were_written(
    #[case] of: FieldType,
    #[case] low: End,
    #[case] high: End,
) {
    let texts = joined(vec![&range(low, high), &range(high, high)]);
    let read: Vec<[End; 2]> = split(&texts[0], &of).collect();
    assert_eq!(read, [[low, high], [high, high]]);
}

#[test]
fn a_broken_text_has_the_ranges_before_the_break() {
    let text = range(End::Whole(1), End::Whole(2)) + "80";
    let read: Vec<[End; 2]> = split(&text, &FieldType::Long).collect();
    assert_eq!(read, [[End::Whole(1), End::Whole(2)]]);
}
