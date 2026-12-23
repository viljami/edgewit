use rstest::rstest;

use super::{Failure, Lang, Script, Val, parse};
use crate::{error::IndexError, json_tree};

fn script(body: &serde_json::Value) -> Result<Script, IndexError> {
    parse(
        "bucket_script",
        &json_tree::parse(&body.to_string()).unwrap(),
    )
}

/// What `source` gives for `a` = 10.5, `b` = 4 (doubles, as every bucket value is) and a param `k` = 3, a whole number.
fn run(source: &str, lang: &str) -> Result<Val, Failure> {
    let body = serde_json::json!({
        "source": source, "lang": lang, "params": {"k": 3, "yes": true, "none": null}
    });
    let vars = [("a", 10.5), ("b", 4.0), ("_value", 3.0)];
    let vars = vars.map(|(name, value)| (name.to_owned(), Val::Num(value)));
    script(&body).unwrap().run(vars.to_vec(), &[])
}

#[rstest]
#[case::grafana("params.a * 2", 21.0)]
#[case::precedence("params.a + params.b * 2 - 1", 17.5)]
#[case::from_the_left("params.a - params.b - 1", 5.5)]
#[case::parentheses("(params.a + params.b) / 2", 7.25)]
#[case::signs_and_return("return -params.b % 3 + +1;", 0.0)]
#[case::double_suffix("1.5d * 2", 3.0)]
#[case::exponents("1.5e+1 + 2e-1 + 1e1", 25.2)]
#[case::timeline_single_path("_value * params.b", 12.0)]
#[case::brackets("params['a'] + params[\"b\"]", 14.5)]
#[case::whole_numbers_mix_with_doubles("5 / 2 * params.b", 8.0)]
#[case::choice("params.a > params.b ? 1.5 : 2.5", 1.5)]
#[case::nested_choices("params.b < 1 ? 1.0 : params.b < 5 ? 2.0 : 3.0", 2.0)]
#[case::if_and_else("if (params.a <= 10.5) { return params.b } else { return 1.0; }", 4.0)]
#[case::if_and_the_rest("if (params.a < 10.5) return 1.0; return params.b;", 4.0)]
#[case::if_in_if(
    "if (params.yes) { if (params.a > 1) { return 7.0 } return 8.0 } return 9.0",
    7.0
)]
#[case::max("Math.max(params.a, 11) + Math.min(params.b, 5)", 15.0)]
#[case::powers("Math.pow(params.b, 2) + Math.sqrt(params.b) + Math.cbrt(8.0)", 20.0)]
#[case::logarithms("Math.log10(1000) + Math.log(Math.exp(2.0))", 5.0)]
#[case::rounding("Math.floor(params.a) + Math.ceil(params.a)", 21.0)]
#[case::signs("Math.signum(-params.a) + Math.abs(-params.a) + Math.signum(0.0)", 9.5)]
fn numbers_of_painless(#[case] source: &str, #[case] expected: f64) {
    let Ok(Val::Num(value)) = run(source, "painless") else {
        panic!("{source} gives no double");
    };
    assert!((value - expected).abs() < 1e-9, "{source}: {value}");
}

#[test]
fn a_double_divides_by_zero() {
    let expected = Ok(Val::Num(f64::INFINITY));
    assert_eq!(run("params.a / 0", "painless"), expected);
}

#[rstest]
#[case::division("7 / 2", 3)]
#[case::remainder("-7 % 3", -1)]
#[case::whole_params("params.k / 2 + params.k * 2 - 1", 6)]
#[case::round_gives_a_whole_number("Math.round(params.a) / 2", 5)]
#[case::round_of_a_negative_half("Math.round(-2.5)", -2)]
#[case::max_of_whole_numbers("Math.max(1, params.k) + Math.min(1, params.k)", 4)]
#[case::abs_of_a_whole_number("Math.abs(-params.k) / 2", 1)]
#[case::long_suffix("5L / 2", 2)]
fn whole_numbers_stay_whole_in_painless(#[case] source: &str, #[case] expected: i64) {
    assert_eq!(run(source, "painless"), Ok(Val::Int(expected)), "{source}");
}

#[rstest]
#[case::greater("params.a > 10.5", false)]
#[case::at_least("params.a >= 10.5", true)]
#[case::less("params.b < 4", false)]
#[case::at_most("params.b <= 4", true)]
#[case::equal_across_kinds("params.b == 4", true)]
#[case::not_equal("params.b != 4", false)]
#[case::strictly_equal("params.b === 4 && params.b !== 5", true)]
#[case::and_binds_before_or("true || false && false", true)]
#[case::and_needs_both("params.a > 1 && params.b > 5", false)]
#[case::or_needs_one("params.a > 100 || params.b == 4", true)]
#[case::not("!(params.a < 100)", false)]
#[case::boolean_param("params.yes == true", true)]
#[case::a_boolean_is_no_number("params.yes == 1", false)]
#[case::null_param("params.none == null && params.missing == null", true)]
#[case::a_value_is_not_null("params.a != null", true)]
#[case::the_second_side_waits("params.none != null && params.none > 1", false)]
#[case::the_second_side_of_or_waits("params.none == null || params.none > 1", true)]
#[case::not_a_number("Double.isNaN(params.a - params.a) || Double.isNaN(0.0 / 0.0)", true)]
fn conditions_of_painless(#[case] source: &str, #[case] expected: bool) {
    assert_eq!(run(source, "painless"), Ok(Val::Bool(expected)), "{source}");
}

#[rstest]
#[case::arithmetic_on_null("params.none + 1", Failure::Null)]
#[case::comparison_with_null("params.missing > 1", Failure::Null)]
#[case::number_as_condition("params.a ? 1 : 0", Failure::Type)]
#[case::null_as_condition("params.none && true", Failure::Null)]
#[case::boolean_as_number("params.yes + 1", Failure::Type)]
#[case::whole_division_by_zero("params.k / 0", Failure::Zero)]
#[case::whole_remainder_by_zero("1 % 0", Failure::Zero)]
fn a_script_stops_where_painless_does(#[case] source: &str, #[case] failure: Failure) {
    assert_eq!(run(source, "painless"), Err(failure), "{source}");
}

#[rstest]
#[case::nothing("")]
#[case::an_if_that_is_false("if (params.a < 1) { return 1 }")]
#[case::null("null")]
fn a_script_may_give_nothing(#[case] source: &str) {
    assert_eq!(run(source, "painless"), Ok(Val::Null), "{source}");
}

#[rstest]
#[case::bare_names("a * b", 42.0)]
#[case::params_too("params.a * k", 31.5)]
#[case::every_number_is_a_double("1 / 2 + k / 2", 2.0)]
#[case::a_condition_is_one("(a > 1) + (a < 1)", 1.0)]
#[case::a_number_decides("b ? 5 : 6", 5.0)]
#[case::not("!b", 0.0)]
#[case::an_unknown_name_is_zero("a + unknown", 10.5)]
#[case::functions("max(a, 11) + ln(exp(1)) + sqrt(b)", 14.0)]
fn expressions_are_doubles_throughout(#[case] source: &str, #[case] expected: f64) {
    assert_eq!(
        run(source, "expression"),
        Ok(Val::Num(expected)),
        "{source}"
    );
}

#[test]
fn moving_functions_run_on_values() {
    let run = |source: &str, values: &[f64]| {
        let script = script(&source.into()).unwrap();
        script.run(Vec::new(), values).unwrap().number().unwrap()
    };
    let deviation = "MovingFunctions.stdDev(values, MovingFunctions.unweightedAvg(values))";
    let values = [2.0, 4.0, 4.0, 4.0, 5.0, 5.0, 7.0, 9.0];
    assert!((run(deviation, &values) - 2.0).abs() < 1e-9);
    assert!(run("MovingFunctions.max(values)", &[]).is_nan());
}

#[rstest]
#[case::method_call("params.a.size()")]
#[case::unknown_function("MovingFunctions.holt(values, 0.5, 0.5)")]
#[case::moving_function_of_something_else("MovingFunctions.max(1)")]
#[case::unknown_math("Math.sin(1)")]
#[case::missing_argument("Math.max(1)")]
#[case::declaration("double x = 1; return x")]
#[case::bare_name("a > 1")]
#[case::unfinished("params.a +")]
#[case::unbalanced("(params.a")]
#[case::choice_without_else("true ? 1")]
#[case::code_after_return("return 1; return 2")]
#[case::an_if_that_goes_on("if (true) { if (false) { return 1 } } return 2")]
#[case::a_word_that_starts_as_if("iffy (1)")]
#[case::unquoted_key("params[a]")]
fn other_painless_is_refused(#[case] source: &str) {
    let err = script(&source.into()).unwrap_err();
    assert!(
        err.reason.contains("is not supported by Edgewit"),
        "{}",
        err.reason
    );
}

/// Reading and running a script are recursive, so a script a request sends must not go as deep as it likes.
#[rstest]
#[case::parentheses("(", "1", ")")]
#[case::signs("-", "1", "")]
#[case::terms("1+", "1", "")]
#[case::choices("true ? 1 : ", "1", "")]
#[case::blocks("if (true) {", "return 1", "}")]
#[case::calls("Math.abs(", "1", ")")]
fn a_script_is_bounded(#[case] open: &str, #[case] middle: &str, #[case] close: &str) {
    let nested = |count: usize| format!("{}{middle}{}", open.repeat(count), close.repeat(count));
    assert!(script(&nested(10).into()).is_ok());
    let err = script(&nested(20_000).into()).unwrap_err();
    assert!(err.reason.contains("is not supported by Edgewit"));
}

#[test]
fn an_object_script_brings_its_params() {
    let body = serde_json::json!({
        "source": "params.a * params.k", "lang": "painless", "params": {"k": 3, "x": 0.5}
    });
    let script = script(&body).unwrap();
    assert_eq!(script.lang, Lang::Painless);
    assert_eq!(script.params["x"], Val::Num(0.5));
    let vars = vec![("a".to_owned(), Val::Num(2.0))];
    assert_eq!(script.run(vars, &[]), Ok(Val::Num(6.0)));
}

#[rstest]
#[case::another_language(serde_json::json!({"source": "1", "lang": "mustache"}))]
#[case::a_stored_script(serde_json::json!({"id": "mine"}))]
#[case::no_source(serde_json::json!({"params": {}}))]
#[case::a_text_param(serde_json::json!({"source": "1", "params": {"a": "x"}}))]
#[case::a_number(serde_json::json!(1))]
fn other_script_bodies_are_refused(#[case] body: serde_json::Value) {
    let err = script(&body).unwrap_err();
    assert!(err.reason.contains("is not supported by Edgewit"));
}

#[test]
fn a_script_without_a_body_is_painless() {
    let script = Script::painless("params.a / 2 > 1").expect("a script");
    let vars = vec![("a".to_owned(), Val::Num(3.0))];
    assert_eq!(script.run(vars, &[]), Ok(Val::Bool(true)));
    assert_eq!(Script::painless("new Date()"), None);
}
