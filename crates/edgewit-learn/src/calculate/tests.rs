use rstest::rstest;
use serde_json::{Value, json};

use super::Request;

fn run(body: &Value) -> Result<f64, (u16, String)> {
    let done = Request::read(body).and_then(|request| request.run());
    done.map_err(|fault| (fault.status, fault.reason))
}

#[rstest]
#[case("sum", 6.5)]
#[case("max", 3.0)]
#[case("min", 1.0)]
fn numbers_become_one(#[case] operation: &str, #[case] expected: f64) {
    let found = run(&json!({"operation": operation, "input_data": [2.5, 1, 3], "more": {}}));

    assert!(found.is_ok_and(|found| (found - expected).abs() < f64::EPSILON));
}

#[rstest]
#[case::another(json!({"operation": "SUM", "input_data": [1]}), "can't support this operation")]
#[case::none(json!({"input_data": [1]}), "wrong operation")]
#[case::no_data(json!({"operation": "sum"}), "empty input data")]
#[case::empty(json!({"operation": "sum", "input_data": []}), "empty input data")]
#[case::a_text(json!({"operation": "sum", "input_data": ["1"]}), "Double value passed as String")]
#[case::nothing(json!({"operation": "sum", "input_data": [null]}),
    "Current token (VALUE_NULL) not numeric, cannot use numeric value accessors")]
#[case::no_list(json!({"operation": "sum", "input_data": 1}),
    "Failed to parse object: expecting token of type [START_ARRAY] but found [VALUE_NUMBER]")]
#[case::a_list(json!([1]), "Failed to parse object: expecting token of type [START_OBJECT] but found [START_ARRAY]")]
fn it_is_refused(#[case] body: Value, #[case] reason: &str) {
    assert_eq!(run(&body), Err((400, reason.to_owned())));
}
