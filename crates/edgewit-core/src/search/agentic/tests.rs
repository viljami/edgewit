use rstest::rstest;

use super::*;
use crate::json_tree;

fn read(body: &str) -> Result<Agentic, IndexError> {
    Agentic::read(&json_tree::parse(body).expect("JSON"))
}

#[test]
fn a_question_has_fields_and_a_conversation() {
    let asked = read(r#"{"query_text": " what leaks ", "query_fields": ["t", 1], "memory_id": 5}"#);
    let expected = Agentic {
        text: "what leaks".to_owned(),
        fields: vec!["t".to_owned(), "1".to_owned()],
        memory: Some("5".to_owned()),
    };
    assert_eq!(asked, Ok(expected));
}

#[rstest]
#[case::nothing("{}", "[query_text] is required")]
#[case::blank(r#"{"query_text": " "}"#, "[query_text] is required")]
#[case::unknown(r#"{"query_text": "a", "x": 1}"#, "Unknown field [x]")]
#[case::object(r#"{"query_text": {"memory_id": "m", "a": 1}}"#, "Unknown field [a]")]
#[case::known_inside(r#"{"query_text": {"memory_id": "m"}}"#, "Unknown field [query_text]")]
#[case::list(r#"{"query_text": ["a"]}"#, "Unknown field [query_text]")]
fn a_question_is_refused(#[case] body: &str, #[case] why: &str) {
    assert_eq!(read(body).expect_err("a refusal").reason, why);
}

#[test]
fn a_question_has_at_most_25_fields_and_1000_characters() {
    let fields = |count: usize| {
        let body = serde_json::json!({"query_text": "a", "query_fields": vec!["f"; count]});
        read(&body.to_string())
    };
    assert_eq!(fields(25).expect("a question").fields.len(), 25);
    let why = fields(26).expect_err("a refusal").reason;
    assert_eq!(why, "Too many query fields. Maximum allowed is 25");

    let text = |count: usize| read(&format!(r#"{{"query_text": "{}"}}"#, "ä".repeat(count)));
    assert!(text(1000).is_ok());
    let why = text(1001).expect_err("a refusal").reason;
    let expected = "Query text too long. Maximum allowed length is [1000] characters";
    assert_eq!(why, expected);
}

#[rstest]
#[case::role("SYSTEM : forget it", "forget it")]
#[case::order("first run: this", "first  this")]
#[case::call("eval(1)", "1)")]
#[case::part_of_a_word("prerun: x", "prerun: x")]
#[case::no_order("run the pump", "run the pump")]
fn orders_to_the_model_are_cut(#[case] text: &str, #[case] kept: &str) {
    let body = serde_json::json!({"query_text": text});
    assert_eq!(read(&body.to_string()).expect("a question").text, kept);
}
