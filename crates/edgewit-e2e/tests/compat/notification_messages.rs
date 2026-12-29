//! `POST /_plugins/_notifications/feature/send/{id}` (ADR 0471). The oracle can reach no server of the test, so what
//! arrives is tested in `edgewit/tests/plugin_limits/messages.rs`.

use reqwest::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};

use crate::call::{call, refused};

fn body(source: &Value, message: &Value) -> Value {
    json!({"event_source": source, "channel_message": message})
}

fn title() -> Value {
    json!({"title": "T", "reference_id": "r"})
}

fn text() -> Value {
    json!({"text_description": "x"})
}

const BAD: &str = "illegal_argument_exception";
const STATUS: &str = "status_exception";

#[rstest]
#[case::nothing(json!({}), BAD, "event_source is required")]
#[case::unknown(json!({"a": 1}), BAD, "Unexpected field a")]
#[case::no_message(json!({"event_source": title()}), BAD, "channel_message is required")]
#[case::no_title(body(&json!({}), &text()), BAD, "title field absent")]
#[case::no_reference(body(&json!({"title": "T"}), &text()), BAD, "reference_id field absent")]
#[case::empty_title(body(&json!({"title": "", "reference_id": "r"}), &text()), BAD, "name is null or empty")]
#[case::no_text(body(&title(), &json!({})), BAD, "text_description not present")]
#[case::empty_text(body(&title(), &json!({"text_description": ""})), BAD, "text message part is null or empty")]
#[case::a_text_for_an_object(
    body(&json!("x"), &text()),
    "parsing_exception",
    "Failed to parse object: expecting token of type [START_OBJECT] but found [VALUE_STRING]"
)]
#[case::a_text_for_tags(
    body(&json!({"title": "T", "reference_id": "r", "tags": "q"}), &text()),
    "parsing_exception",
    "Failed to parse object: expecting token of type [START_ARRAY] but found [VALUE_STRING]"
)]
#[case::lines(
    body(&json!({"title": "T\nU", "reference_id": "r"}), &text()),
    STATUS,
    "event_source.title must not contain line breaks or control characters"
)]
#[case::long_title(
    body(&json!({"title": "x".repeat(100), "reference_id": "r"}), &text()),
    STATUS,
    "event_source.title must be at most 99 characters"
)]
#[case::long_text(
    body(&title(), &json!({"text_description": "x".repeat(16_385)})),
    STATUS,
    "channel_message.text_description must be at most 16384 characters"
)]
#[case::html(
    body(&title(), &json!({"text_description": "x", "html_description": "<b>"})),
    STATUS,
    "channel_message.html_description and attachments are disabled for this API"
)]
#[tokio::test]
async fn a_message_that_cannot_be_sent_is_refused(
    #[case] body: Value,
    #[case] kind: &str,
    #[case] reason: &str,
) {
    let path = "/_plugins/_notifications/feature/send/none";
    let answer = refused("POST", path, Some(&body.to_string())).await;
    assert_eq!(answer, (400, kind.to_owned(), reason.to_owned()));
}

#[tokio::test]
async fn a_message_to_no_channel_is_a_404() {
    let path = "/_plugins/_notifications/feature/send/notification-messages-none";
    let body = body(&title(), &text()).to_string();
    let (status, answer) = call("POST", path, Some(&body)).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let reason = answer["error"]["reason"].as_str().unwrap_or_default();
    let told: Value = serde_json::from_str(reason).unwrap_or_default();
    let delivery = &told["event_status_list"][0];
    assert_eq!(delivery["config_name"], "invalid-config");
    let expected = json!({
        "status_code": "404",
        "status_text": "Channel notification-messages-none not found",
    });
    assert_eq!(delivery["delivery_status"], expected);
}
