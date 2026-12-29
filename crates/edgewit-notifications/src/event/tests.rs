use rstest::rstest;
use serde_json::{Value, json};

use super::Event;

/// A body with `source` and `message`.
fn body(source: &Value, message: &Value) -> Value {
    json!({"event_source": source, "channel_message": message})
}

/// The answers of OpenSearch 3.10.1.
#[rstest]
#[case::whole(
    json!({"title": "T", "reference_id": "r", "severity": "critical", "tags": ["a", 1]}),
    json!({"title": "T", "reference_id": "r", "severity": "critical", "tags": ["a", "1"]})
)]
#[case::least(
    json!({"title": "T", "reference_id": "r"}),
    json!({"title": "T", "reference_id": "r", "severity": "info", "tags": []})
)]
#[case::other_severity_and_field(
    json!({"title": "T", "reference_id": "r", "severity": "zz", "x": {"y": 1}}),
    json!({"title": "T", "reference_id": "r", "severity": "none", "tags": []})
)]
#[case::no_texts(
    json!({"title": 7, "reference_id": true, "severity": 5}),
    json!({"title": "7", "reference_id": "true", "severity": "none", "tags": []})
)]
fn an_event_is_shown_as_it_was_read(#[case] source: Value, #[case] shown: Value) {
    let event = Event::parse(&body(&source, &json!({"text_description": 8, "z": [1]})));
    let event = event.expect("an event");
    assert_eq!(event.source.render(), shown);
    assert_eq!(event.text, "8");
}

#[rstest]
#[case::null_title(json!({"title": null, "reference_id": "r"}), "Can't get text on a VALUE_NULL")]
#[case::object_title(json!({"title": {}, "reference_id": "r"}), "Can't get text on a START_OBJECT")]
#[case::tag(json!({"title": "T", "reference_id": "r", "tags": [[]]}), "Can't get text on a START_ARRAY")]
fn what_is_no_text_is_refused(#[case] source: Value, #[case] reason: &str) {
    let refusal = Event::parse(&body(&source, &json!({"text_description": "x"})));
    assert_eq!(refusal.expect_err("no text").reason, reason);
}

#[rstest]
#[case::fits("12", "123", None)]
#[case::title("123", "1", Some("event_source.title must be at most 2 characters"))]
#[case::title_of_wide_signs("🎈x", "1", Some("event_source.title must be at most 2 characters"))]
#[case::lines(
    "\n",
    "1",
    Some("event_source.title must not contain line breaks or control characters")
)]
#[case::text(
    "1",
    "1234",
    Some("channel_message.text_description must be at most 3 characters")
)]
fn only_short_plain_texts_are_sent(
    #[case] title: &str,
    #[case] text: &str,
    #[case] refused: Option<&str>,
) {
    let source = json!({"title": title, "reference_id": "r"});
    let event = Event::parse(&body(&source, &json!({"text_description": text})));
    let checked = event.expect("an event").check(2, 3);
    let reason = checked
        .as_ref()
        .err()
        .map(|refusal| refusal.reason.as_str());
    assert_eq!(reason, refused);
}

#[rstest]
#[case::html(json!({"text_description": "x", "html_description": "<b>"}), false)]
#[case::file(json!({"text_description": "x", "attachment": {"file_name": "a"}}), false)]
#[case::nothing(json!({"text_description": "x", "html_description": null}), true)]
fn a_message_is_only_text(#[case] message: Value, #[case] is_sent: bool) {
    let source = json!({"title": "T", "reference_id": "r"});
    let event = Event::parse(&body(&source, &message)).expect("an event");
    assert_eq!(event.check(99, 99).is_ok(), is_sent);
}

#[rstest]
#[case::unknown(json!({"a": 1}), "illegal_argument_exception", "Unexpected field a")]
#[case::no_object(
    json!([]),
    "parsing_exception",
    "Failed to parse object: expecting token of type [START_OBJECT] but found [START_ARRAY]"
)]
#[case::half(
    json!({"event_source": {"title": "T", "reference_id": "r"}}),
    "illegal_argument_exception",
    "channel_message is required"
)]
fn a_body_of_another_form_is_refused(
    #[case] body: Value,
    #[case] kind: &str,
    #[case] reason: &str,
) {
    let refusal = Event::parse(&body).expect_err("a refusal");
    assert_eq!((refusal.kind, refusal.reason.as_str()), (kind, reason));
}
