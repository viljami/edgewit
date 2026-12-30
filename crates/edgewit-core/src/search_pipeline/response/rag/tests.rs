//! `retrieval_augmented_generation` in a pipeline, as in OpenSearch 3.10.1, unless a test says something else.

use rstest::rstest;

use super::*;
use crate::{
    ingest::models::{Models, Request},
    search_pipeline::{Pipeline, State, Watch},
};

/// What was asked, and the answer of the search.
type Ran = (Vec<Request>, Result<Value, String>);

/// Runs a processor with these options for a search with `asked`, for a conversation that has one message and a model that
/// says `said`.
fn run(options: &Value, asked: &Value, said: &Value) -> Ran {
    let pipeline = json!({"response_processors": [{"retrieval_augmented_generation": options}]});
    let pipeline = Pipeline::parse("p", &pipeline, None).unwrap();
    let search = json!({"ext": {"generative_qa_parameters": asked}});
    let mut found = json!({"hits": {"hits": [
        {"_id": "1", "_source": {"t": "one", "n": 1.50, "l": ["x", null], "o": {"a": 1}}},
        {"_id": "2", "_source": {"t": "two", "n": 5, "l": [], "o": {}}},
    ]}});
    let mut models = Models::default();
    let state = State::default();
    let mut requests = Vec::new();
    let mut at = Some(0);
    while let Some(from) = at {
        let mut context = Context {
            state: &state,
            search: search.as_object().unwrap(),
            models: &mut models,
            used: &mut Vec::new(),
            watch: &mut Watch::default(),
        };
        at = match pipeline.after(&mut found, &mut context, from) {
            Ok(at) => at,
            Err(failed) => return (requests, Err(failed.reason)),
        };
        for request in models.requests() {
            let answer = match request.wish {
                Wish::History(_) => json!([{"input": "before", "response": "said"}]),
                Wish::Remembered => json!("message"),
                _ => json!({"inference_results": [{"output": [{"dataAsMap": said}]}]}),
            };
            requests.push(request.clone());
            models.answer(request, Ok(vec![answer]));
        }
    }
    (requests, Ok(found["ext"].take()))
}

fn options(more: &Value) -> Value {
    let mut options = json!({"model_id": "m", "context_field_list": ["t"], "llm_model": "gpt"});
    let more = more.as_object().unwrap().clone();
    options.as_object_mut().unwrap().extend(more);
    options
}

fn yes() -> Value {
    json!({"choices": [{"message": {"content": "yes"}}], "completion": "yes"})
}

/// The text that a model which takes one text is asked.
fn text(request: &Request) -> String {
    let body: Value = serde_json::from_str(&request.texts[0]).unwrap();
    body["parameters"]["inputs"].as_str().unwrap().to_owned()
}

#[test]
fn the_answer_goes_next_to_the_hits() {
    let (requests, answer) = run(&options(&json!({})), &json!({"llm_question": "q"}), &yes());
    let expected = json!({"retrieval_augmented_generation": {"answer": "yes"}});
    assert_eq!(answer, Ok(expected));
    assert_eq!(requests.len(), 1);
    assert_eq!(
        (requests[0].model.as_str(), &requests[0].wish),
        ("m", &Wish::Generated)
    );
}

#[test]
fn what_the_server_calls_an_error_goes_there_too() {
    let said = json!({"error": {"message": "too much"}});
    let asked = json!({"llm_question": "q", "memory_id": "c"});
    let (requests, answer) = run(&options(&json!({})), &asked, &said);
    let expected = json!({"retrieval_augmented_generation": {"error": "too much"}});
    assert_eq!(answer, Ok(expected));
    // Nothing of it stays in the conversation. OpenSearch fails here.
    assert_eq!(requests.len(), 2);
}

/// Each case is what the pipeline says, what the search says, and the text for the model.
#[rstest]
#[case::the_pipeline(json!({"system_prompt": "s", "user_instructions": "u"}), json!({}), "s\nu\nSEARCH RESULT 1: one\nSEARCH RESULT 2: two\nQUESTION: q\n")]
#[case::the_search(json!({"system_prompt": "s", "user_instructions": "u"}), json!({"system_prompt": "S", "user_instructions": ""}), "S\nSEARCH RESULT 1: one\nSEARCH RESULT 2: two\nQUESTION: q\n")]
#[case::fewer_hits(json!({"system_prompt": "s"}), json!({"context_size": 1}), "s\nSEARCH RESULT 1: one\nQUESTION: q\n")]
#[case::no_hits(json!({"system_prompt": "s"}), json!({"context_size": 0}), "s\nQUESTION: q\n")]
#[case::less_than_no_hits(json!({"system_prompt": "s"}), json!({"context_size": -2}), "s\nQUESTION: q\n")]
#[case::other_fields(json!({"system_prompt": "s", "context_field_list": ["n", "l", "o"]}), json!({}), "s\nSEARCH RESULT 1: 1.5\nSEARCH RESULT 2: [x, null]\nSEARCH RESULT 3: {a=1}\nSEARCH RESULT 4: 5\nSEARCH RESULT 5: []\nSEARCH RESULT 6: {}\nQUESTION: q\n")]
fn the_model_is_asked(#[case] pipeline: Value, #[case] mut search: Value, #[case] expected: &str) {
    search["llm_question"] = json!("q");
    search["llm_model"] = json!("bedrock/claude");
    let (requests, answer) = run(&options(&pipeline), &search, &yes());
    assert!(answer.is_ok(), "{answer:?}");
    assert_eq!(text(&requests[0]), expected);
}

#[test]
fn a_conversation_is_read_and_goes_on() {
    let given = options(&json!({"system_prompt": "\"s\"", "user_instructions": "u"}));
    let asked = json!({
        "llm_question": "q", "memory_id": "c", "message_size": 3, "llm_model": "bedrock/x", "system_prompt": "S",
    });
    let (requests, answer) = run(&given, &asked, &yes());
    let expected =
        json!({"retrieval_augmented_generation": {"answer": "yes", "message_id": "message"}});
    assert_eq!(answer, Ok(expected));
    let [history, asked, kept] = requests.as_slice() else {
        panic!("{requests:?}");
    };
    assert_eq!(
        (history.model.as_str(), &history.wish),
        ("c", &Wish::History(3))
    );
    let expected = "S\nu\nSEARCH RESULT 1: one\nSEARCH RESULT 2: two\nuser: before\nassistant: said\nQUESTION: q\n";
    assert_eq!(text(asked), expected);
    assert_eq!((kept.model.as_str(), &kept.wish), ("c", &Wish::Remembered));
    let kept: Value = serde_json::from_str(&kept.texts[0]).unwrap();
    // The prompts are those of the pipeline, as they are there: OpenSearch escapes the quotes.
    let expected = json!({
        "input": "q",
        "prompt_template": r#"[{"content":"\"s\"","role":"system"},{"content":"u","role":"user"}]"#,
        "response": "yes",
        "origin": "retrieval_augmented_generation",
        "additional_info": {"metadata": r#"["one","two"]"#},
    });
    assert_eq!(kept, expected);
}

#[test]
fn ten_earlier_messages_are_read_when_the_search_does_not_say_it() {
    let asked = json!({"llm_question": "q", "memory_id": "c"});
    let (requests, _) = run(&options(&json!({})), &asked, &yes());
    assert_eq!(requests[0].wish, Wish::History(10));
}

#[rstest]
#[case::a_blank_conversation(json!({"memory_id": " "}), "Empty conversation_id is not allowed.")]
#[case::no_messages(json!({"memory_id": "c", "message_size": 0}), "Validation Failed: 1: The number of interactions to retrieve must be positive;")]
#[case::less_than_no_messages(json!({"memory_id": "c", "message_size": -5}), "Validation Failed: 1: The number of interactions to retrieve must be positive;")]
fn what_cannot_be_asked(#[case] mut asked: Value, #[case] reason: &str) {
    asked["llm_question"] = json!("q");
    let (requests, answer) = run(&options(&json!({})), &asked, &yes());
    assert_eq!((requests, answer), (Vec::new(), Err(reason.to_owned())));
}

#[test]
fn a_model_needs_a_name() {
    let options = json!({"model_id": "m", "context_field_list": ["t"]});
    let (_, answer) = run(&options, &json!({"llm_question": "q"}), &yes());
    assert_eq!(answer, Err("llm_model cannot be null.".to_owned()));
}

#[test]
fn a_hit_needs_all_fields() {
    let given = options(&json!({"context_field_list": ["o.a"]}));
    let (_, answer) = run(&given, &json!({"llm_question": "q"}), &yes());
    let reason = answer.unwrap_err();
    let start = r#"Context o.a not found in search hit {"_id":"1","#;
    assert!(reason.starts_with(start), "{reason}");
}

#[rstest]
#[case::no_model(json!({"context_field_list": ["t"]}), "[model_id] required property is missing")]
#[case::no_fields(json!({"model_id": "m"}), "[context_field_list] required property is missing")]
#[case::an_empty_list(json!({"model_id": "m", "context_field_list": []}), "[context_field_list] required property can't be empty.")]
#[case::another_option(json!({"model_id": "m", "context_field_list": ["t"], "x": 1}), "processor [retrieval_augmented_generation] doesn't support one or more provided configuration parameters: [x]")]
fn options_that_are_refused(#[case] options: Value, #[case] reason: &str) {
    let pipeline = json!({"response_processors": [{"retrieval_augmented_generation": options}]});
    let refused = Pipeline::parse("p", &pipeline, None).unwrap_err();
    assert_eq!(refused.reason, reason);
}
