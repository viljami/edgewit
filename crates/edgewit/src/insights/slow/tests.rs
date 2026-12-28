use rstest::rstest;
use serde_json::{Value, json};

use super::total;

#[rstest]
#[case::all(json!({"hits": {"total": {"value": 2, "relation": "eq"}}}), Some((2, false)))]
#[case::at_least(json!({"hits": {"total": {"value": 9, "relation": "gte"}}}), Some((9, true)))]
#[case::uncounted(json!({"hits": {"hits": []}}), None)]
#[case::of_a_count(json!({"count": 7}), Some((7, false)))]
fn the_matches_are_those_of_the_answer(
    #[case] answer: Value,
    #[case] expected: Option<(u64, bool)>,
) {
    assert_eq!(total(&answer), expected);
}
