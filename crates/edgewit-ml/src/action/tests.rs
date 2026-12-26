use rstest::rstest;
use serde_json::json;

use super::*;

fn action(changes: &Value) -> Value {
    let mut action = json!({"action_type": "predict", "method": "POST", "url": "https://api.openai.com/v1/embeddings"});
    for (name, value) in changes.as_object().unwrap() {
        action[name] = value.clone();
    }
    action
}

#[test]
fn an_action_is_shown_as_it_was_written() {
    let written = action(&json!({
        "headers": {"Authorization": "Bearer ${credential.key}", "X-User": "${parameters.user}"},
        "request_body": "{}",
        "pre_process_function": "connector.pre_process.openai.embedding",
        "post_process_function": "connector.post_process.openai.embedding",
        "name": "my-action_1",
    }));
    let mut shown = written.clone();
    shown["action_type"] = json!("PREDICT");
    assert_eq!(json!(Action::read(&written).unwrap()), shown);
}

#[rstest]
#[case::no_type(json!({"action_type": null, "url": null}), "action type can't be null")]
#[case::no_url(json!({"url": null, "method": null}), "url can't be null")]
#[case::no_method(json!({"method": null, "name": "a b"}), "method can't be null")]
#[case::unknown_type(
    json!({"action_type": "zork"}),
    "No enum constant org.opensearch.ml.common.connector.ConnectorAction.ActionType.ZORK"
)]
#[case::name(
    json!({"name": "a b"}),
    "Action name contains invalid characters. Only alphanumeric characters, hyphens, and underscores are allowed"
)]
#[case::empty_name(
    json!({"name": ""}),
    "Action name contains invalid characters. Only alphanumeric characters, hyphens, and underscores are allowed"
)]
#[case::long_name(json!({"name": "a".repeat(65)}), "Action name exceeds maximum length of 64 characters")]
#[case::control(json!({"name": "a\nb"}), "Action name must not contain control characters")]
#[case::type_as_a_name(
    json!({"name": "Execute"}),
    "name can't be one of action type [PREDICT, EXECUTE, BATCH_PREDICT, CANCEL_BATCH_PREDICT, BATCH_PREDICT_STATUS]"
)]
#[case::script_before(
    json!({"pre_process_function": "return 1;"}),
    "[pre_process_function] is not one of the built-in functions, such as [connector.pre_process.default.embedding]: \
     Edgewit runs no Painless scripts"
)]
#[case::script_after(
    json!({"post_process_function": "connector.pre_process.openai.embedding"}),
    "[post_process_function] is not one of the built-in functions, such as \
     [connector.post_process.default.embedding]: Edgewit runs no Painless scripts"
)]
#[case::signed_by_the_call(
    json!({"headers": {"Authorization": "${parameters.key}"}}),
    "Header 'Authorization' cannot use ${parameters.*} placeholders for security reasons. Use ${credential.*} instead."
)]
#[case::structured(json!({"supports_structured_output": true}), "[supports_structured_output] is not supported by Edgewit")]
fn an_action_that_cannot_be_used_is_refused(#[case] changes: Value, #[case] reason: &str) {
    assert_eq!(Action::read(&action(&changes)), Err(Refusal::bad(reason)));
}

#[test]
fn a_name_may_have_64_characters() {
    let written = action(&json!({"name": "a".repeat(64)}));
    assert!(Action::read(&written).is_ok());
}
