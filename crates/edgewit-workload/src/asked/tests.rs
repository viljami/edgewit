use rstest::rstest;
use serde_json::{Value, json};

use super::Asked;
use crate::{group::Mode, limits::Resource};

/// What OpenSearch 3.10.1 with its workload management plugin answers, unless a case says otherwise.
#[rstest]
#[case::array(json!([]), "Expected START_OBJECT token but found [null]")]
#[case::field(json!({"foo": 1}), "foo is not a valid field in WorkloadGroup")]
#[case::list(json!({"foo": [1]}), "foo is not a valid field in WorkloadGroup")]
#[case::object(json!({"foo": {}}), "foo is not a valid object in WorkloadGroup")]
#[case::mode(json!({"resiliency_mode": "hard"}), "Invalid value for WorkloadGroupMode: hard")]
#[case::resource(json!({"resource_limits": {"disk": 0.5}}), "Unknown resource type: [disk]")]
#[case::share_of_text(json!({"resource_limits": {"cpu": "x"}}), "For input string: \"x\"")]
#[case::no_share(
    json!({"resource_limits": {"cpu": null}}),
    "parsing error encountered for the field 'resource_limits'"
)]
// OpenSearch fails with a 500 here.
#[case::no_limits(
    json!({"resource_limits": 3}),
    "parsing error encountered for the field 'resource_limits'"
)]
#[case::large_share(
    json!({"resource_limits": {"cpu": 1.5}}),
    "resource value should be greater than 0 and less or equal to 1.0"
)]
#[case::zero_share(
    json!({"resource_limits": {"cpu": 0}}),
    "resource value should be greater than 0 and less or equal to 1.0"
)]
#[case::setting(json!({"settings": {"x": 1}}), "Unknown WLM setting: x")]
#[case::unset_setting(json!({"settings": {"x": null}}), "Unknown WLM setting: x")]
#[case::settings_of_text(
    json!({"settings": "x"}),
    "Failed to parse object: expecting token of type [START_OBJECT] but found [VALUE_STRING]"
)]
#[case::throttling_of_a_number(
    json!({"throttling": 3}),
    "Failed to parse object: expecting token of type [START_OBJECT] but found [VALUE_NUMBER]"
)]
#[case::throttling_of_a_flag(
    json!({"throttling": true}),
    "Failed to parse object: expecting token of type [START_OBJECT] but found [VALUE_BOOLEAN]"
)]
fn a_body_that_describes_no_group_is_refused(#[case] body: Value, #[case] reason: &str) {
    let refused = Asked::read(&body).map_err(|refused| refused.reason);
    assert_eq!(refused, Err(reason.to_owned()));
}

#[test]
fn numbers_may_be_text_and_the_mode_in_capitals() {
    let body = json!({
        "name": 3, "resiliency_mode": "SOFT", "resource_limits": {"cpu": "0.10", "memory": 1}, "_id": "mine",
        "updated_at": 5, "settings": {"search": {"max_buckets": 5}}, "throttling": {"node_limit": "3", "by": null},
    });
    let asked = Asked::read(&body).expect("a group");
    let text = |text: &str| Some(text.to_owned());
    let expected = Asked {
        name: text("3"),
        mode: Some(Mode::Soft),
        limits: Some([(Resource::Cpu, 0.1), (Resource::Memory, 1.0)].into()),
        settings: Some([("search.max_buckets".to_owned(), text("5"))].into()),
        throttling: Some(
            [
                ("by".to_owned(), None),
                ("node_limit".to_owned(), text("3")),
            ]
            .into(),
        ),
    };
    assert_eq!(asked, expected);
}

/// `null` leaves a part as it is, but clears the settings and the throttling.
#[test]
fn nothing_is_asked_with_null() {
    let body = json!({
        "name": null, "resiliency_mode": null, "resource_limits": null, "settings": null, "throttling": null, "x": null,
    });
    let expected = Asked {
        settings: Some([].into()),
        throttling: Some([].into()),
        ..Asked::default()
    };
    assert_eq!(Asked::read(&body), Ok(expected));
}
