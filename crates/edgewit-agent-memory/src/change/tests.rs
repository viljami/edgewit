use rstest::rstest;
use serde_json::{Value, json};

use super::{show, update};
use crate::kind::Kind;

#[rstest]
#[case::a_conversation(
    Kind::Sessions, json!({"summary": "tea", "owner_id": "bob"}), json!({"summary": "tea", "owner_id": "bob"})
)]
#[case::what_was_said(
    Kind::Working, json!({"infer": true, "session_id": "s", "parameters": {}, "tags": null}),
    json!({"infer": true})
)]
#[case::a_fact(
    Kind::LongTerm, json!({"memory": "tea", "memory_embedding": [1], "memory_container_id": "box"}),
    json!({"memory": "tea", "memory_embedding": [1]})
)]
#[case::a_change(
    Kind::History, json!({"action": "ADD", "last_updated_time": 1}), json!({"action": "ADD"})
)]
fn a_memory_is_shown(#[case] kind: Kind, #[case] document: Value, #[case] expected: Value) {
    assert_eq!(show(kind, &document), expected);
}

fn old() -> Value {
    json!({"last_updated_time": 1, "memory": "tea", "memory_embedding": [1]})
}

#[rstest]
#[case::the_text_of_a_fact(
    Kind::LongTerm, json!({"memory": "coffee", "strategy_id": "z"}),
    json!({"last_updated_time": 7, "memory": "coffee"})
)]
#[case::the_tags_of_a_fact(
    Kind::LongTerm, json!({"tags": {"a": "1"}}),
    json!({"last_updated_time": 1, "memory": "tea", "tags": {"a": "1"}})
)]
#[case::the_messages(
    Kind::Working, json!({"messages": [], "metadata": {}}),
    json!({"last_updated_time": 7, "memory": "tea", "messages": [], "metadata": {}})
)]
#[case::the_summary(
    Kind::Sessions, json!({"summary": "s", "agents": {}}),
    json!({"last_updated_time": 7, "memory": "tea", "summary": "s", "agents": {}})
)]
#[case::pinned_for_as_long_as_it_was(
    Kind::Sessions, json!({"pinned": true}),
    json!({"last_updated_time": 1, "memory": "tea", "pinned": true})
)]
#[case::a_pinned_fact(
    Kind::LongTerm, json!({"pinned": false}),
    json!({"last_updated_time": 1, "memory": "tea", "pinned": false})
)]
#[case::nothing_that_can_change(
    Kind::Sessions, json!({"namespace": {}}), json!({"last_updated_time": 1, "memory": "tea"})
)]
fn a_memory_changes(#[case] kind: Kind, #[case] body: Value, #[case] expected: Value) {
    assert_eq!(update(kind, old(), &body, true, 7), Ok(expected));
}

#[rstest]
#[case::to_nothing(Kind::LongTerm, json!({}), 400, "Text cannot be null or empty")]
#[case::history(Kind::History, json!({"action": "x"}), 404, "Can't update memory history")]
#[case::pinned_words(
    Kind::Working, json!({"pinned": true}), 400,
    "pinned field is not supported for working memory type. To preserve a conversation, pin the session instead."
)]
fn a_change_that_cannot_be(
    #[case] kind: Kind,
    #[case] body: Value,
    #[case] status: u16,
    #[case] reason: &str,
) {
    let refused = update(kind, old(), &body, true, 7).expect_err("no change");
    assert_eq!((refused.status, refused.reason.as_str()), (status, reason));
}

#[test]
fn nothing_is_pinned_where_all_memories_stay() {
    let refused = update(Kind::Sessions, old(), &json!({"pinned": true}), false, 7);
    assert_eq!(refused, Err(crate::retention::disabled("pinned")));
    let changed = update(Kind::Sessions, old(), &json!({"summary": "s"}), false, 7);
    assert!(changed.is_ok(), "{changed:?}");
}
