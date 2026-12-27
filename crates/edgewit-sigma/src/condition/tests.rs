use rstest::rstest;
use serde_json::json;

use super::*;
use crate::{detection, log_type::Fields};

/// Parts that are named like the word they look for.
fn parts() -> Vec<(String, Expr)> {
    let part = |name: &str| {
        let part = detection::parse(&json!([name]), &Fields::new());
        (name.to_owned(), part.expect("a part"))
    };
    ["a", "b", "f_1", "f_2"].map(part).to_vec()
}

#[rstest]
#[case::one("a", r#""a""#)]
#[case::and("a and b", r#"("a") AND ("b")"#)]
#[case::and_first("a or b and f_1", r#"("a") OR (("b") AND ("f_1"))"#)]
#[case::parentheses("(a or b) and f_1", r#"(("a") OR ("b")) AND ("f_1")"#)]
#[case::not_first("not a and b", r#"((NOT "a")) AND ("b")"#)]
#[case::not_both("not (a and b)", r#"(((NOT "a") OR (NOT "b")))"#)]
#[case::not_not("not (not a)", r#"((("a")))"#)]
#[case::some("a and 1 of f_*", r#"("a") AND (("f_1") OR ("f_2"))"#)]
#[case::any("any of f_*", r#"("f_1") OR ("f_2")"#)]
#[case::all("all of f_*", r#"("f_1") AND ("f_2")"#)]
#[case::them("all of them", r#"("a") AND ("b") AND ("f_1") AND ("f_2")"#)]
fn conditions(#[case] written: &str, #[case] expected: &str) {
    let condition = parse(written, &parts()).expect("a condition");
    assert_eq!(condition.query(), expected);
}

#[rstest]
#[case::empty("", "cannot be read")]
#[case::unfinished("a and", "cannot be read")]
#[case::two("a b", "cannot be read")]
#[case::open("(a", "cannot be read")]
#[case::closed("a)", "cannot be read")]
#[case::of_nothing("1 of", "cannot be read")]
#[case::unknown("a and c", "Detection 'c' not defined in detections")]
#[case::unknown_pattern("1 of g_*", "Detection 'g_*' not defined in detections")]
#[case::counts("a | count() by user > 3", "not supported by Edgewit")]
#[case::deep(&format!("{}a", "not ".repeat(51)), "too deep")]
fn refusals(#[case] written: &str, #[case] reason: &str) {
    let refused = parse(written, &parts()).expect_err("a refusal");
    assert_eq!(refused.0[0].0, "SigmaConditionError");
    assert!(refused.0[0].1.contains(reason), "{refused:?}");
}

#[test]
fn a_condition_may_be_as_deep_as_fifty() {
    assert!(parse(&format!("{}a", "not ".repeat(49)), &parts()).is_ok());
}
