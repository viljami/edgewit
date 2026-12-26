use rstest::rstest;

use super::*;

/// The value of `text` where `a` is 2 and `b` is 0.5.
fn value(text: &str) -> f64 {
    let expression = Expression::parse(text).expect("an expression");
    expression.value(|place| match expression.names()[place].as_str() {
        "a" => 2.0,
        "b" => 0.5,
        _ => f64::NAN,
    })
}

#[rstest]
#[case("1 + 2 * 3", 7.0)]
#[case("(1 + 2) * 3", 9.0)]
#[case("10 - 4 - 3", 3.0)]
#[case("7 % 4 / 2", 1.5)]
#[case("a * a + b", 4.5)]
#[case("-a + +b", -1.5)]
#[case("1.5e2 + .5", 150.5)]
#[case("2E-1", 0.2)]
#[case("2e+3", 2000.0)]
#[case("0x1F + 017", 46.0)]
#[case("a // two\n + 1 /* one */", 3.0)]
#[case("a < 2 ? 1 : 3", 3.0)]
#[case("a <= 2 ? 1 : 3", 1.0)]
#[case("(a > 2) + (a >= 2) * 10", 10.0)]
#[case("(a < 1) + (1 < a) * 10 + (a > 1) * 100 + (1 > a) * 1000", 110.0)]
#[case("(a == 2) + (a != 2) * 10", 1.0)]
#[case::half_is_no("b ? 1 : 2", 2.0)]
#[case("!a + !0 * 10", 10.0)]
#[case("(a && b) + (a || b) * 10", 10.0)]
#[case("(a && 1) + (0 || 0) * 10", 1.0)]
#[case("(6 & 3) + (6 | 3) * 10 + (6 ^ 3) * 100", 572.0)]
#[case("~5", -6.0)]
#[case("1 << 4 | 1", 17.0)]
#[case("-16 >> 2", -4.0)]
#[case("-1 >>> 60", 15.0)]
#[case::the_lower_bits_say_how_far("1 << 65", 2.0)]
#[case::whole_numbers_lose_their_upper_bits("0x100000001 ? 5 : 6", 5.0)]
#[case::whole_numbers_whose_lower_bits_are_zero("0x100000000 ? 5 : 6", 6.0)]
#[case::bits_are_whole_numbers("0x100000000 | 0 ? 5 : 6", 6.0)]
#[case::other_numbers_stop_at_the_end("4294967296.0 ? 5 : 6", 5.0)]
#[case("max(a, b) + min(a, b) * 10", 7.0)]
#[case("logn(2, 8)", 3.0)]
#[case("pow(a, 3) + sqrt(16) + abs(-1)", 13.0)]
#[case("ln(exp(1)) + log10(100)", 3.0)]
#[case("floor(1.5) + ceil(1.5) * 10", 21.0)]
#[case("atan2(0, 1) + sin(0) + cos(0)", 1.0)]
#[case("haversinMeters(0, 0, 0, 180)", std::f64::consts::PI * 6_371_008.771_4)]
#[case("haversinMeters(90, 7, 0, 100)", std::f64::consts::FRAC_PI_2 * 6_371_008.771_4)]
#[case("haversinMeters(10, 20, 30, 50)", 3_821_541.249_082_533_6)]
fn expressions_have_the_values_of_lucene(#[case] text: &str, #[case] expected: f64) {
    let found = value(text);
    assert!(
        (found - expected).abs() <= expected.abs() * 1e-12,
        "{text} is {found}"
    );
}

#[rstest]
#[case("max(0 / 0.0, 1)")]
#[case("max(1, 0 / 0.0)")]
#[case("min(0 / 0.0, 1)")]
#[case("min(1, 0 / 0.0)")]
fn what_is_no_number_stays_none(#[case] text: &str) {
    assert!(value(text).is_nan());
}

#[test]
fn names_are_listed_once_and_may_be_paths() {
    let text = "a + doc[\"p\"].value * a + _x.count() + doc['price'].value";
    let expression = Expression::parse(text).expect("one");
    let names = ["a", "doc['p'].value", "_x.count()", "doc['price'].value"];
    assert_eq!(expression.names(), names);
}

#[rstest]
#[case::no_end("a * ", "unexpected end of expression.")]
#[case::too_much("a b", "unexpected character 'b'.")]
#[case::a_letter("a + é", "unexpected character 'é'.")]
#[case::no_bracket("(a", "unexpected end of expression.")]
#[case::no_other_way("a ? 1", "unexpected end of expression.")]
#[case::an_open_path("a[1", "a [ is not closed.")]
#[case::no_exponent("1e", "unexpected character 'e'.")]
#[case::only_the_sign_of_one("1e+", "unexpected character 'e'.")]
#[case::no_function_without_values("zz()", "Unrecognized function call (zz).")]
#[case::a_path_with_values("a.b(1)", "Unrecognized function call (a.b).")]
#[case::no_function("zz(1)", "Unrecognized function call (zz).")]
#[case::too_few_values(
    "max(1)",
    "Expected (2) arguments for function call (max), but found (1)."
)]
#[case::no_number("08", "[8] is not a number.")]
#[case::a_dot(".", "[.] is not a number.")]
#[case::a_wrong_dot("1.2.3", "unexpected character '.'.")]
fn what_is_no_expression_is_refused(#[case] text: &str, #[case] why: &str) {
    let refusal = Expression::parse(text).expect_err("a refusal");
    assert_eq!(
        (refusal.kind, refusal.reason.as_str()),
        ("script_exception", "compile error")
    );
    let cause = refusal.cause.expect("a cause");
    assert_eq!(cause.reason, format!("Invalid expression '{text}': {why}"));
}

#[test]
fn expressions_with_other_functions_differ() {
    let parsed = |text: &str| Expression::parse(text).expect("an expression");
    assert_eq!(parsed("sin(1)"), parsed("sin( 1 )"));
    assert_ne!(parsed("sin(1)"), parsed("cos(1)"));
}

#[test]
fn how_deep_an_expression_is_has_an_end() {
    let nested = |depth: usize| format!("{}1{}", "(".repeat(depth), ")".repeat(depth));
    assert!(Expression::parse(&nested(99)).is_ok());
    assert!(Expression::parse(&nested(100)).is_err());
    assert!(Expression::parse(&nested(5000)).is_err());
    assert!(Expression::parse(&"1 + ".repeat(300).replace("+ ", "+ (")).is_err());
    // A long one is not deep.
    let long = vec!["(1)"; 1000].join(" + ");
    assert!(Expression::parse(&long).is_ok());
}
