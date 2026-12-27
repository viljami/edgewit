use rstest::rstest;
use serde_json::json;

use super::*;

/// `value` with `modifiers`, the first of which may be `re`.
fn tests(modifiers: &[&str], value: &Value) -> Result<Tests, Refused> {
    let mut tests = vec![Test::parse(value)?];
    for (at, name) in modifiers.iter().enumerate() {
        let changed = tests.into_iter().map(|test| test.modified(name, at == 0));
        tests = changed.collect::<Result<Vec<_>, _>>()?.concat();
    }
    Ok(tests)
}

#[rstest]
#[case::text(&[], json!("root"), json!("root"), true)]
#[case::text_of_a_number(&[], json!("5"), json!(5), true)]
#[case::number(&[], json!(5), json!(5.0), true)]
#[case::number_in_a_text(&[], json!(5), json!("5"), true)]
#[case::other_number(&[], json!(5), json!(6), false)]
#[case::number_of_words(&[], json!(5), json!("a 5"), false)]
#[case::flag(&[], json!(true), json!(true), true)]
#[case::flag_in_a_text(&[], json!(true), json!("true"), true)]
#[case::other_flag(&[], json!(true), json!(false), false)]
#[case::flag_is_no_number(&[], json!(true), json!(1), false)]
#[case::null(&[], json!(null), json!("x"), false)]
#[case::contains(&["contains"], json!("oo"), json!("root"), true)]
#[case::starts(&["startswith"], json!("ro"), json!("root"), true)]
#[case::starts_not(&["startswith"], json!("oo"), json!("root"), false)]
#[case::ends(&["endswith"], json!("ot"), json!("root"), true)]
#[case::ends_not(&["endswith"], json!("oo"), json!("root"), false)]
#[case::less(&["lt"], json!(5), json!(4), true)]
#[case::less_not(&["lt"], json!(5), json!(5), false)]
#[case::at_most(&["lte"], json!(5), json!(5), true)]
#[case::at_most_not(&["lte"], json!(5), json!(6), false)]
#[case::greater(&["gt"], json!(5), json!("6"), true)]
#[case::greater_not(&["gt"], json!(5), json!(5), false)]
#[case::at_least(&["gte"], json!(5), json!(5), true)]
#[case::at_least_not(&["gte"], json!(5), json!(4), false)]
#[case::compared_with_words(&["gte"], json!(5), json!("x"), false)]
#[case::network(&["cidr"], json!("192.0.2.0/24"), json!("192.0.2.255"), true)]
#[case::network_not(&["cidr"], json!("192.0.2.0/24"), json!("192.0.3.0"), false)]
#[case::network_bits(&["cidr"], json!("192.0.2.128/25"), json!("192.0.2.127"), false)]
#[case::everything(&["cidr"], json!("0.0.0.0/0"), json!("192.0.2.1"), true)]
#[case::one_address(&["cidr"], json!("192.0.2.1"), json!("192.0.2.1"), true)]
#[case::one_address_not(&["cidr"], json!("192.0.2.1"), json!("192.0.2.2"), false)]
#[case::network_6(&["cidr"], json!("2001:db8::/32"), json!("2001:db8::1"), true)]
#[case::network_6_not(&["cidr"], json!("2001:db8::/32"), json!("2001:db9::1"), false)]
#[case::other_family(&["cidr"], json!("::/0"), json!("192.0.2.1"), false)]
#[case::mapped(&["cidr"], json!("192.0.2.0/24"), json!("::ffff:192.0.2.1"), true)]
#[case::no_address(&["cidr"], json!("0.0.0.0/0"), json!("host"), false)]
#[case::base64(&["base64"], json!("foo bar"), json!("Zm9vIGJhcg=="), true)]
#[case::wide(&["wide", "base64"], json!("ping"), json!("cABpAG4AZwA="), true)]
#[case::offset_0(&["base64offset", "contains"], json!("foo bar"), json!("Zm9vIGJhciE="), true)]
#[case::offset_1(&["base64offset", "contains"], json!("foo bar"), json!("IWZvbyBiYXIh"), true)]
#[case::offset_2(&["base64offset", "contains"], json!("foo bar"), json!("ISFmb28gYmFyISE="), true)]
#[case::offset_not(&["base64offset", "contains"], json!("foo bar"), json!("Zm9vYmFy"), false)]
#[case::dash(&["windash", "contains"], json!(" -a"), json!("run /a now"), true)]
#[case::slash(&["windash", "contains"], json!(" /a"), json!("run -a now"), true)]
#[case::dash_kept(&["windash"], json!("run a-b -c"), json!("run a-b /c"), true)]
#[case::dash_in_a_word(&["windash"], json!("run a-b -c"), json!("run a/b /c"), false)]
fn matches(
    #[case] modifiers: &[&str],
    #[case] asked: Value,
    #[case] value: Value,
    #[case] expected: bool,
) {
    let tests = tests(modifiers, &asked).expect("a value");
    assert_eq!(tests.iter().any(|test| test.matches(&value)), expected);
}

#[rstest]
#[case::whole("ro+t", "root", true)]
#[case::not_a_part("oo", "root", false)]
#[case::either("a|root", "root", true)]
#[case::either_is_whole("ro|ot", "root", false)]
#[case::lines("a.*b", "a\nb", true)]
fn regexes(#[case] written: &str, #[case] value: &str, #[case] expected: bool) {
    let test = Test::regex(written).expect("a regular expression");
    assert_eq!(test.matches(&json!(value)), expected);
}

#[rstest]
#[case::contains("contains", "oo", "/.*oo.*/")]
#[case::contains_already("contains", ".*oo.*", "/.*oo.*/")]
#[case::contains_at_ends("contains", "^oo$", "/^oo$/")]
#[case::starts("startswith", "oo", "/oo.*/")]
#[case::ends("endswith", "oo", "/.*oo/")]
#[case::spaces_and_quotes("contains", r#"^a "\d$"#, r#"/^a_ws_\"\\d$/"#)]
fn modified_regexes(#[case] name: &str, #[case] written: &str, #[case] expected: &str) {
    let test = Test::regex(written).expect("a regular expression");
    let tests = test.modified(name, false).expect("a modifier");
    assert_eq!(tests[0].to_string(), expected);
}

#[rstest]
#[case::unknown(&["exists"], json!(true), "SigmaModifierError", "Unknown modifier exists")]
#[case::empty(&["contains"], json!(""), "SigmaValueError", "empty string")]
#[case::number(&["contains"], json!(5), "SigmaTypeError", "contains")]
#[case::text_compared(&["gt"], json!("5"), "SigmaTypeError", "gt")]
#[case::second_network(&["contains", "cidr"], json!("::1"), "SigmaValueError", "unmodified")]
#[case::second_regex(&["contains", "re"], json!("a"), "SigmaValueError", "unmodified")]
#[case::prefix(&["cidr"], json!("192.0.2.0/33"), "SigmaTypeError", "Invalid CIDR")]
#[case::prefix_6(&["cidr"], json!("::/129"), "SigmaTypeError", "Invalid CIDR")]
#[case::no_prefix(&["cidr"], json!("192.0.2.0/x"), "SigmaTypeError", "Invalid CIDR")]
#[case::no_address(&["cidr"], json!("host/8"), "SigmaTypeError", "Invalid CIDR")]
#[case::wildcards(&["base64"], json!("a*"), "SigmaValueError", "wildcards")]
#[case::many_dashes(&["windash"], json!("-a -b -c -d -e -f"), "SigmaValueError", "at most 5")]
#[case::object(&[], json!({"a": 1}), "SigmaValueError", "Unexpected Values")]
fn refusals(
    #[case] modifiers: &[&str],
    #[case] value: Value,
    #[case] kind: &str,
    #[case] reason: &str,
) {
    let refused = tests(modifiers, &value).expect_err("a refusal");
    assert_eq!(refused.0[0].0, kind);
    assert!(refused.0[0].1.contains(reason), "{refused:?}");
}

#[test]
fn five_dashes_are_every_mix() {
    let tests = tests(&["windash"], &json!("-a -b -c -d -e")).expect("a value");
    assert_eq!(tests.len(), 32);
}

#[test]
fn a_regular_expression_has_a_size() {
    let refused = Test::regex(r"(\w{500}){500}").expect_err("a refusal");
    assert_eq!(refused.0[0].0, "SigmaRegularExpressionError");
}
