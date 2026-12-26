//! What a search may say about the answer that it wants, with the refusals of OpenSearch 3.10.1. It answers most of them
//! with a 500.

use rstest::rstest;
use serde_json::json;

use super::*;

fn read(given: &str) -> Result<Parameters, IndexError> {
    parse(&json_tree::parse(given).unwrap())
}

#[test]
fn all_of_them_are_read() {
    let given = r#"{
        "memory_id": "m", "llm_model": "gpt", "llm_question": 5, "system_prompt": "s", "user_instructions": "u",
        "llm_response_field": "f", "context_size": 2, "message_size": "3", "timeout": 60, "other": {"x": [1]}
    }"#;
    let text = |text: &str| Some(text.to_owned());
    let expected = Parameters {
        memory_id: text("m"),
        llm_model: text("gpt"),
        llm_question: text("5"),
        system_prompt: text("s"),
        user_instructions: text("u"),
        llm_response_field: text("f"),
        context_size: Some(2),
        message_size: Some(3),
        blocks: Vec::new(),
    };
    assert_eq!(read(given).unwrap(), expected);
}

#[test]
fn minus_one_is_no_number() {
    let given = read(r#"{"llm_question": "q", "context_size": -1, "message_size": -1}"#).unwrap();
    assert_eq!((given.context_size, given.message_size), (None, None));
}

#[test]
fn messages_have_texts_images_and_documents() {
    let given = json!({"llm_messages": [
        {"role": "user", "content": [
            {"type": "text", "text": "look"},
            {"image": {"format": "png", "data": "aGk="}},
            {"image": {"format": "png", "url": "http://x"}},
            {"other": 1},
        ]},
        {"role": "assistant", "content": [{"document": {"format": "pdf", "name": "n", "data": "aGk="}}]},
    ]});
    let image = |source| Block::Image {
        format: "png".to_owned(),
        source,
    };
    let expected = [
        Block::Text("look".to_owned()),
        image(Picture::Data("aGk=".to_owned())),
        image(Picture::Url("http://x".to_owned())),
        Block::Document(Document {
            format: "pdf".to_owned(),
            name: "n".to_owned(),
            data: "aGk=".to_owned(),
        }),
    ];
    assert_eq!(read(&given.to_string()).unwrap().blocks, expected);
}

#[test]
fn a_search_has_them_in_its_ext() {
    let read = |search: Value| Parameters::of(search.as_object().unwrap());
    let given = read(json!({"ext": {"generative_qa_parameters": {"llm_question": "q"}}}));
    assert_eq!(given.unwrap().unwrap().llm_question.as_deref(), Some("q"));
    assert_eq!(read(json!({"ext": {"rerank": {}}})).unwrap(), None);
    assert_eq!(read(json!({"size": 1})).unwrap(), None);
}

const NOTHING: &str = "At least one of llm_question or llm_messages must be provided.";

#[rstest]
#[case::nothing("{}", NOTHING)]
#[case::an_empty_question(r#"{"llm_question": ""}"#, NOTHING)]
#[case::no_messages(r#"{"llm_messages": []}"#, NOTHING)]
#[case::messages_that_say_nothing(
    r#"{"llm_messages": [{"role": "user", "content": [{"x": 1}]}]}"#,
    NOTHING
)]
#[case::no_role(r#"{"llm_messages": [{"content": []}]}"#, "message must have role.")]
#[case::no_content(
    r#"{"llm_messages": [{"role": "user"}]}"#,
    "message must have content."
)]
#[case::content_that_is_a_text(
    r#"{"llm_messages": [{"role": "user", "content": "x"}]}"#,
    "the content of a message must be a list"
)]
#[case::a_text_that_is_a_number(
    r#"{"llm_messages": [{"role": "user", "content": [{"text": 5}]}]}"#,
    "the text of a message must be a string"
)]
#[case::an_image_without_data(
    r#"{"llm_messages": [{"role": "user", "content": [{"image": {"format": "png"}}]}]}"#,
    "data or url not found in imageBlock."
)]
#[case::an_image_without_a_format(
    r#"{"llm_messages": [{"role": "user", "content": [{"image": {"url": "http://x"}}]}]}"#,
    "format not found in the image block."
)]
#[case::a_document_without_a_name(
    r#"{"llm_messages": [{"role": "user", "content": [{"document": {"format": "pdf"}}]}]}"#,
    "name not found in the document block."
)]
fn what_cannot_be_asked(#[case] given: &str, #[case] reason: &str) {
    let refused = read(given).unwrap_err();
    assert_eq!(refused.kind, ErrorKind::IllegalArgumentException);
    assert_eq!(refused.reason, reason);
}

#[rstest]
#[case::no_object(
    "5",
    ErrorKind::ParsingException,
    "Failed to parse object: expecting token of type [START_OBJECT] but found [VALUE_NUMBER]"
)]
#[case::messages_that_are_no_list(
    r#"{"llm_messages": {}}"#,
    ErrorKind::ParsingException,
    "Failed to parse object: expecting token of type [START_ARRAY] but found [START_OBJECT]"
)]
#[case::a_message_that_is_no_object(
    r#"{"llm_messages": [5]}"#,
    ErrorKind::XContentParseException,
    "[1:19] Expected [START_OBJECT], got VALUE_NUMBER"
)]
#[case::a_question_that_is_a_list(
    r#"{"llm_question": ["q"]}"#,
    ErrorKind::IllegalStateException,
    "Can't get text on a START_ARRAY at 1:18"
)]
#[case::a_size_that_is_a_word(
    r#"{"llm_question": "q", "context_size": "x"}"#,
    ErrorKind::NumberFormatException,
    "For input string: \"x\""
)]
#[case::a_timeout_that_is_a_word(
    r#"{"llm_question": "q", "timeout": "x"}"#,
    ErrorKind::NumberFormatException,
    "For input string: \"x\""
)]
fn what_cannot_be_read(#[case] given: &str, #[case] kind: ErrorKind, #[case] reason: &str) {
    let refused = read(given).unwrap_err();
    assert_eq!((refused.kind, refused.reason.as_str()), (kind, reason));
}
