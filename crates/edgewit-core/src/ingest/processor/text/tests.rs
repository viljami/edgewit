//! `gsub`.

use rstest::rstest;
use serde_json::{Value, json};

use super::super::tests::{refusal, run};

#[rstest]
#[case::group("(\\d)", "<$1>", json!(["a1b2", "x"]), json!(["a<1>b<2>", "x"]))]
#[case::named("(?<n>\\d)", "${n}!", json!("a1"), json!("a1!"))]
#[case::escaped_dollar("\\.", "\\$", json!("a.b"), json!("a$b"))]
#[case::two_digit_group_beyond_count("(a)", "$10", json!("a"), json!("a0"))]
fn gsub_replaces_with_java_replacement_syntax(
    #[case] pattern: &str,
    #[case] replacement: &str,
    #[case] value: Value,
    #[case] expected: Value,
) {
    let out = run(
        &json!({"gsub": {"field": "a", "pattern": pattern, "replacement": replacement}}),
        &json!({"a": value}),
    );
    assert_eq!(out, Ok(json!({"a": expected})));
}

#[test]
fn gsub_refuses_a_pattern_that_does_not_compile() {
    assert!(
        refusal(&json!({"gsub": {"field": "a", "pattern": "(", "replacement": "x"}}))
            .starts_with("[pattern] Invalid regex pattern.")
    );
}

#[test]
fn gsub_refuses_a_replacement_that_grows_a_value_past_the_limit() {
    // A short input with a long replacement over many matches would otherwise build an unbounded string and
    // exhaust memory, so an over-limit gsub must be refused rather than grown.
    let input = "a".repeat(80);
    let replacement = "X".repeat(1_000_000); // overshoots the 64 MiB cap without landing on it exactly
    let reason = run(
        &json!({"gsub": {"field": "a", "pattern": "a", "replacement": replacement}}),
        &json!({"a": input}),
    )
    .expect_err("an over-limit gsub must be refused, not grown without bound");
    assert!(reason.contains("67108864"), "{reason}");
}
