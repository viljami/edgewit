use rstest::rstest;
use serde_json::{Value, json};

use super::{Pipeline, within};
use crate::ingest::geo::Databases;

fn set() -> Value {
    json!({"set": {"field": "a", "value": 1}})
}

fn failing(handlers: &Value) -> Value {
    json!({"set": {"field": "a", "value": 1, "on_failure": handlers}})
}

#[rstest]
#[case::none(json!({"processors": []}), 0)]
#[case::a_list(json!({"processors": [set(), set()]}), 2)]
#[case::one_on_each_object(json!({"processors": [{"foreach": {"field": "x", "processor": set()}}]}), 1)]
#[case::one_that_may_fail(json!({"processors": [failing(&json!([set(), set()])), set()]}), 4)]
#[case::one_that_may_fail_twice(json!({"processors": [failing(&json!([failing(&json!([set()]))]))]}), 3)]
#[case::a_pipeline_that_may_fail(json!({"processors": [set()], "on_failure": [set(), set()]}), 3)]
fn the_processors_of_a_pipeline_are_counted_as_opensearch_counts_them(
    #[case] body: Value,
    #[case] expected: usize,
) {
    let pipeline = Pipeline::parse("p", &body, &Databases::default()).unwrap();
    assert_eq!(pipeline.processors(), expected);
}

#[test]
fn a_pipeline_has_as_many_processors_as_the_limit() {
    assert!(within(2, 2).is_ok());
    assert_eq!(
        within(3, 2).unwrap_err().reason,
        "Cannot use more than the maximum processors allowed. Number of processors being configured is [3] which \
         exceeds the maximum allowed configuration of [2] processors."
    );
}
