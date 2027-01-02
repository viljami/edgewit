use rstest::rstest;
use serde_json::json;

use super::*;

/// Scores between 1 and 5 of a query whose scores are bounded by 2 and 4.
#[rstest]
#[case::apply_least("apply", 1.0, LEAST)]
#[case::apply_below("apply", 1.75, 0.25)]
#[case::apply_within("apply", 3.0, 0.5)]
#[case::clip_below("clip", 1.0, LEAST)]
#[case::clip_at_the_lower("clip", 2.0, LEAST)]
#[case::clip_within("clip", 2.5, 0.25)]
#[case::clip_above("clip", 5.0, 1.0)]
#[case::ignore("ignore", 2.0, 0.25)]
fn a_bound_changes_a_score(#[case] mode: &str, #[case] score: f32, #[case] expected: f32) {
    let parameters = json!({
        "lower_bounds": [{"mode": mode, "min_score": 2.0}],
        "upper_bounds": [{"mode": mode, "max_score": 4.0}],
    });
    let bounds = Bounds::parse(parameters.as_object().unwrap()).unwrap();
    let normalized = bounds.of(0).normalized(score, 1.0, 5.0);
    assert!((normalized - expected).abs() < 1e-6, "{normalized}");
}
