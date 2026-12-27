use rstest::rstest;
use serde_json::{Value, json};

use super::{Entry, Message, new_session, write};
use crate::config::Config;

fn entry(body: &Value) -> Entry {
    Entry::read(body).expect("an entry")
}

fn config(value: &Value) -> Config {
    Config::read(Some(value), &|| "0a1b2c3d".to_owned()).expect("a configuration")
}

fn said(text: &str) -> Value {
    json!({"role": "user", "content": [{"type": "text", "text": text}]})
}

#[test]
fn what_was_said_is_kept() {
    let body = json!({
        "messages": [said("hi")], "message_id": "4", "namespace": {"user": "bob", "session_id": "s"},
        "infer": true, "tags": {"n": 1}, "metadata": {"m": true}, "parameters": {"p": {"q": 1}},
        "checkpoint_id": "c", "binary_data": "AQ==", "structured_data": {"a": 1},
        "structured_data_blob": {"b": 2}, "other": 1,
    });
    let expected = json!({
        "memory_container_id": "box", "payload_type": "conversational", "messages": [said("hi")],
        "message_id": 4, "namespace": {"user": "bob", "session_id": "s"}, "namespace_size": 2,
        "session_id": "s", "infer": true, "tags": {"n": "1"}, "metadata": {"m": "true"},
        "parameters": {"p": {"q": 1}}, "checkpoint_id": "c", "binary_data": "AQ==",
        "structured_data": {"a": 1}, "structured_data_blob": {"b": 2}, "owner_id": "bob",
        "created_time": 7, "last_updated_time": 7,
    });
    assert_eq!(entry(&body).document("box", Some("bob"), 7), expected);
}

#[test]
fn a_conversation_can_be_named_as_one() {
    let entry = entry(&json!({"payload_type": "Conversational"}));
    assert_eq!(
        entry.document("box", None, 7)["payload_type"],
        "conversational"
    );
}

#[test]
fn nothing_is_kept_for_what_nobody_said() {
    let body = json!({"payload_type": "DATA", "namespace": {}, "tags": {}, "metadata": {}, "parameters": {}});
    let expected = json!({
        "memory_container_id": "box", "payload_type": "data", "infer": false, "created_time": 7,
        "last_updated_time": 7,
    });
    assert_eq!(entry(&body).document("box", None, 7), expected);
}

#[rstest]
#[case::no_role(json!({"messages": [{"content": []}]}), "Message must have role and content")]
#[case::no_content(json!({"messages": [{"role": "user"}]}), "Message must have role and content")]
#[case::a_part_that_is_a_text(
    json!({"messages": [{"role": "user", "content": ["x"]}]}), "[content] must be an object"
)]
#[case::another_type(
    json!({"payload_type": "zz"}),
    "Invalid working memory type: zz. Must be one of: CONVERSATIONAL, DATA"
)]
#[case::nothing_to_learn_from(
    json!({"infer": true}), "No messages provided when inferring memory"
)]
#[case::pinned(
    json!({"pinned": false}),
    "pinned field is not supported for working memory type. To preserve a conversation, pin the session instead."
)]
#[case::a_word_for_a_number(json!({"message_id": "x"}), "For input string: \"x\"")]
fn an_entry_that_cannot_be(#[case] body: Value, #[case] reason: &str) {
    let refused = Entry::read(&body).expect_err("no entry");
    assert_eq!((refused.status, refused.reason.as_str()), (400, reason));
}

#[rstest]
#[case::said_nowhere(json!({}), json!({"llm_id": "l"}), true)]
#[case::in_a_conversation(json!({"namespace": {"session_id": "s"}}), json!({"llm_id": "l"}), false)]
#[case::data(json!({"payload_type": "data"}), json!({"llm_id": "l"}), false)]
#[case::without_a_model(json!({}), json!({}), false)]
#[case::without_sessions(json!({}), json!({"llm_id": "l", "disable_session": true}), false)]
fn what_is_said_begins_a_conversation(
    #[case] body: Value,
    #[case] container: Value,
    #[case] expected: bool,
) {
    assert_eq!(entry(&body).begins_session(&config(&container)), expected);
}

#[test]
fn an_entry_can_say_where_an_answer_has_its_text() {
    let container = config(&json!({"parameters": {"llm_result_path": "$.a", "x": 1}}));
    let entry = entry(&json!({"parameters": {"llm_result_path": "$.b"}}));
    let parameters = Value::from(entry.configure(container).parameters);
    assert_eq!(parameters, json!({"llm_result_path": "$.b", "x": 1}));
}

#[test]
fn a_conversation_has_a_document() {
    let full = entry(&json!({"namespace": {"user": "bob"}})).session_document(
        "box",
        Some("bob"),
        Some("tea"),
        7,
    );
    let expected = json!({
        "memory_container_id": "box", "namespace": {"user": "bob"}, "owner_id": "bob", "summary": "tea",
        "created_time": 7, "last_updated_time": 7,
    });
    assert_eq!(full, expected);
    let bare = entry(&json!({})).session_document("box", None, None, 7);
    let expected = json!({"memory_container_id": "box", "created_time": 7, "last_updated_time": 7});
    assert_eq!(bare, expected);
}

#[test]
fn a_model_reads_who_speaks_first() {
    let messages = [Message::of_user("a \"b\""), Message::of_user("c")];
    let expected = r#"[{"role":"user","content":[{"text":"a \"b\"","type":"text"}]},{"role":"user","content":[{"text":"c","type":"text"}]}]"#;
    assert_eq!(write(messages.iter()), expected);
}

#[test]
fn a_session_can_begin_with_what_is_known() {
    let body = json!({
        "session_id": "s", "summary": 3, "metadata": {"m": {"n": 1}}, "agents": {"a": 1}, "additional_info": {"b": [2]},
        "namespace": {"user": "bob", "n": 1}, "owner_id": "me", "other": 1,
    });
    let (id, document) = new_session(&body, "box", Some("bob"), 7).expect("a session");
    assert_eq!(id.as_deref(), Some("s"));
    assert_eq!(
        document,
        json!({
            "memory_container_id": "box", "owner_id": "bob", "created_time": 7, "last_updated_time": 7,
            "summary": "3", "metadata": {"m": {"n": 1}}, "agents": {"a": 1}, "additional_info": {"b": [2]},
            "namespace": {"user": "bob", "n": "1"},
        })
    );
}

#[rstest]
#[case::nothing(json!({}), json!({}))]
#[case::a_blank_id(json!({"session_id": " "}), json!({}))]
#[case::no_objects(json!({"metadata": "x", "namespace": "x"}), json!({"metadata": {}, "namespace": {}}))]
fn a_session_can_begin_with_little(#[case] body: Value, #[case] mut expected: Value) {
    let (id, document) = new_session(&body, "box", None, 7).expect("a session");
    assert_eq!(id, None);
    for (name, value) in [
        ("memory_container_id", json!("box")),
        ("created_time", json!(7)),
        ("last_updated_time", json!(7)),
    ] {
        expected[name] = value;
    }
    assert_eq!(document, expected);
}
