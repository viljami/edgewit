use edgewit_core::error::{ErrorKind, IndexError};

use super::*;

#[test]
fn a_script_that_stopped_is_told_in_full() {
    let cause = IndexError::illegal_argument("no");
    let error = IndexError::of(ErrorKind::ScriptException, "runtime error").with_caused_by(cause);
    let told: serde_json::Value = serde_json::from_str(&told(error)).unwrap();
    let expected = serde_json::json!({
        "type": "script_exception",
        "reason": "runtime error",
        "caused_by": {"type": "illegal_argument_exception", "reason": "no"},
    });
    assert_eq!(told, expected);
}

#[test]
fn of_other_errors_the_reason_is_told() {
    assert_eq!(told(IndexError::illegal_argument("no")), "no");
}
