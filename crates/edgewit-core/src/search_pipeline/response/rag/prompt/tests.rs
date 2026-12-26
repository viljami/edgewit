//! What a model is asked, as OpenSearch 3.10.1 asks it, unless a test says something else.

use rstest::rstest;

use super::*;
use crate::search::generative::Document;

fn exchange(question: &str, answer: &str) -> Exchange {
    let text = |text: &str| Some(text.to_owned()).filter(|text| !text.is_empty());
    Exchange {
        question: text(question),
        answer: text(answer),
    }
}

/// A question about two hits.
fn prompt<'a>(contexts: &'a [String], history: &'a [Exchange], blocks: &'a [Block]) -> Prompt<'a> {
    Prompt {
        system: Some("help".to_owned()),
        instructions: Some("be short".to_owned()),
        contexts,
        history,
        question: Some("why?"),
        blocks,
    }
}

fn hits() -> [String; 2] {
    ["one".to_owned(), "two".to_owned()]
}

/// The messages with their texts, each after who says it.
fn told(messages: &str) -> Vec<(String, Vec<String>)> {
    let messages: Vec<Value> = serde_json::from_str(messages).unwrap();
    let text = |part: &Value| part["text"].as_str().unwrap().to_owned();
    messages
        .iter()
        .map(|message| {
            let parts = message["content"].as_array().unwrap().iter().map(text);
            (
                message["role"].as_str().unwrap().to_owned(),
                parts.collect(),
            )
        })
        .collect()
}

fn said(role: &str, parts: &[&str]) -> (String, Vec<String>) {
    let parts = parts.iter().map(|part| (*part).to_owned()).collect();
    (role.to_owned(), parts)
}

#[test]
fn the_hits_come_before_the_question() {
    let hits = hits();
    let messages = prompt(&hits, &[], &[]).messages(Form::OpenAi);
    let expected = [
        said("system", &["help"]),
        said(
            "user",
            &[
                "be short",
                "SEARCH RESULT 1: one",
                "SEARCH RESULT 2: two",
                "QUESTION: why?\n",
                "ANSWER:",
            ],
        ),
    ];
    assert_eq!(told(&messages), expected);
}

#[test]
fn a_model_is_told_something_when_nobody_else_does() {
    let quiet = || Prompt {
        system: None,
        instructions: None,
        ..prompt(&[], &[], &[])
    };
    let messages = quiet().messages(Form::OpenAi);
    let expected = [said("user", &[INSTRUCTIONS, "QUESTION: why?\n", "ANSWER:"])];
    assert_eq!(told(&messages), expected);
    assert_eq!(quiet().text(), format!("{INSTRUCTIONS}\nQUESTION: why?\n"));
    let only_told = Prompt {
        system: Some("help".to_owned()),
        ..quiet()
    };
    let messages = only_told.messages(Form::OpenAi);
    let expected = [
        said("system", &["help"]),
        said("user", &["QUESTION: why?\n", "ANSWER:"]),
    ];
    assert_eq!(told(&messages), expected);
}

/// OpenSearch begins with the last of them.
#[test]
fn what_was_said_before_comes_with_the_oldest_first() {
    let hits = hits();
    let history = [exchange("q1", "a1"), exchange("q2", "a2")];
    let messages = prompt(&hits, &history, &[]).messages(Form::Converse);
    let expected = [
        said("system", &["help"]),
        said(
            "user",
            &[
                "be short",
                "SEARCH RESULT 1: one",
                "SEARCH RESULT 2: two",
                "q1",
            ],
        ),
        said("assistant", &["a1"]),
        said("user", &["q2"]),
        said("assistant", &["a2"]),
        said("user", &["QUESTION: why?\n", "ANSWER:"]),
    ];
    assert_eq!(told(&messages), expected);
}

#[test]
fn a_message_can_lack_its_question_or_its_answer() {
    let history = [exchange("", "a1"), exchange("q2", "")];
    let messages = prompt(&[], &history, &[]).messages(Form::OpenAi);
    let expected = [
        said("system", &["help"]),
        said("user", &["be short"]),
        said("assistant", &["a1"]),
        said("user", &["q2", "QUESTION: why?\n", "ANSWER:"]),
    ];
    assert_eq!(told(&messages), expected);
}

/// OpenSearch writes a backslash and an `n` between the lines.
#[test]
fn a_model_can_get_all_in_one_text() {
    let hits = hits();
    let history = [exchange("q \"1\"", "a1")];
    assert_eq!(
        prompt(&hits, &history, &[]).text(),
        "help\nbe short\nSEARCH RESULT 1: one\nSEARCH RESULT 2: two\nuser: q \"1\"\nassistant: a1\nQUESTION: why?\n"
    );
}

fn blocks() -> [Block; 4] {
    let image = |source| Block::Image {
        format: "png".to_owned(),
        source,
    };
    [
        Block::Text("look".to_owned()),
        image(Picture::Data("aGk=".to_owned())),
        image(Picture::Url("http://x".to_owned())),
        Block::Document(Document {
            format: "pdf".to_owned(),
            name: "n".to_owned(),
            data: "aGk=".to_owned(),
        }),
    ]
}

#[rstest]
#[case::openai(Form::OpenAi, json!([
    {"type": "text", "text": "be short"},
    {"type": "text", "text": "look"},
    {"type": "image_url", "image_url": {"url": "data:image/png;base64,aGk="}},
    {"type": "image_url", "image_url": {"url": "http://x"}},
]))]
#[case::converse(Form::Converse, json!([
    {"text": "be short"},
    {"text": "look"},
    {"image": {"format": "png", "source": {"bytes": "aGk="}}},
    {"document": {"format": "pdf", "name": "n", "source": {"bytes": "aGk="}}},
]))]
fn blocks_take_the_place_of_the_question(#[case] form: Form, #[case] expected: Value) {
    let blocks = blocks();
    let messages = prompt(&[], &[], &blocks).messages(form);
    let messages: Value = serde_json::from_str(&messages).unwrap();
    assert_eq!(messages[1], json!({"role": "user", "content": expected}));
}

/// OpenSearch asks `null` there.
#[test]
fn a_text_has_the_texts_of_the_blocks() {
    let text = prompt(&[], &[], &blocks()).text();
    assert_eq!(text, "help\nbe short\nlook\n");
}

#[test]
fn a_conversation_has_the_messages() {
    let messages = json!([{"input": "q", "response": "a", "origin": "o"}, {"response": null}]);
    assert_eq!(
        Exchange::all(&messages),
        [exchange("q", "a"), exchange("", "")]
    );
}
