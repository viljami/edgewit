use rstest::rstest;

use super::*;

#[rstest]
#[case::standard(json!({"standard": {"mean": 1.0, "standard_deviation": 2.0}}), 4.0, 1.5)]
#[case::from_zero(json!({"min_max": {"minimum": 0.0, "maximum": 4.0}}), 1.0, 0.25)]
#[case::min_max(json!({"min_max": {"minimum": 1.0, "maximum": 5.0}}), 2.0, 0.25)]
fn scores_are_brought_to_a_scale(#[case] body: Value, #[case] score: f32, #[case] expected: f32) {
    let normalizer = Normalizer::parse(&body).expect("a normalizer");
    assert!((normalizer.apply(score) - expected).abs() < 1e-6);
    assert_eq!(normalizer.render(), body);
}

#[rstest]
#[case::none(json!({}), "A feature normalizer needs [standard] or [min_max]")]
#[case::two(json!({"standard": {}, "min_max": {}}), "Multiple feature normalizers detected ")]
#[case::no_deviation(json!({"standard": {"mean": 1}}), "Standard Deviation Must Be Positive.  You passed: 0.0")]
#[case::below_zero(json!({"min_max": {"minimum": -1}}), "Minimum -1.0 must be positive")]
#[case::nothing_between(
    json!({"min_max": {"minimum": 2, "maximum": 2}}), "Minimum 2.0 must be smaller than than maximum"
)]
fn scales_that_cannot_be_are_refused(#[case] body: Value, #[case] reason: &str) {
    assert_eq!(
        Normalizer::parse(&body).expect_err("a refusal").reason,
        reason
    );
}
