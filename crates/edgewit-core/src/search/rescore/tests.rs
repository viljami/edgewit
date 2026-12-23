use rstest::rstest;
use serde_json::{Value, json};

use super::{Mode, Rescore, needed, parse};
use crate::{error::IndexError, json_tree};

fn parsed(rescore: &Value) -> Result<Vec<Rescore>, IndexError> {
    let body = json_tree::parse(&json!({"rescore": rescore}).to_string()).unwrap();
    parse(&body.fields().unwrap()[0])
}

fn rescorer(window: &Value) -> Value {
    json!({"window_size": window, "query": {"rescore_query": {"match_all": {}}}})
}

#[rstest]
#[case(Mode::Avg, 3.0, "avg")]
#[case(Mode::Max, 4.0, "max")]
#[case(Mode::Min, 2.0, "min")]
#[case(Mode::Total, 6.0, "sum")]
#[case(Mode::Multiply, 8.0, "product")]
fn two_scores_become_one(#[case] mode: Mode, #[case] expected: f32, #[case] name: &str) {
    assert!((mode.join(2.0, 4.0) - expected).abs() < f32::EPSILON);
    assert!((mode.join(4.0, 2.0) - expected).abs() < f32::EPSILON);
    assert_eq!(mode.name(), name);
}

#[rstest]
#[case(json!(7), 7)]
#[case(json!("7"), 7)]
#[case(json!(7.9), 7)]
#[case(json!(-1), -1)]
fn a_window_is_a_whole_number(#[case] given: Value, #[case] window: i64) {
    assert_eq!(parsed(&rescorer(&given)).unwrap()[0].window, window);
}

#[rstest]
#[case(json!(true), "Unknown key for a VALUE_BOOLEAN in [window_size].")]
#[case(json!(3_000_000_000_i64), "For input string: \"3000000000\"")]
fn another_window_is_refused(#[case] given: Value, #[case] reason: &str) {
    assert_eq!(parsed(&rescorer(&given)).unwrap_err().reason, reason);
}

/// A shard finds as many hits as the largest window, but none for a search that shows none.
#[test]
fn a_shard_finds_the_hits_of_every_window() {
    let rescores = parsed(&json!([rescorer(&json!(5)), rescorer(&json!(20))])).unwrap();

    assert_eq!(needed(&rescores, 10), 20);
    assert_eq!(needed(&rescores, 30), 30);
    assert_eq!(needed(&rescores, 0), 0);
    assert_eq!(needed(&[], 10), 10);
}
