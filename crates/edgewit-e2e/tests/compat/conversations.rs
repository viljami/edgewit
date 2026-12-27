//! `_plugins/_ml/memory`: conversations and their messages, and the search processors that answer questions out of hits.
//! <https://docs.opensearch.org/3.10/ml-commons-plugin/api/memory-apis/index/>

use insta::assert_json_snapshot;
use reqwest::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};
use tokio::time::{Duration, sleep};

use crate::{
    call::{call, ok},
    index::unique_name,
};

const API: &str = "/_plugins/_ml/memory";

/// Sends a request to the API: the answer, which is a good one.
async fn done(method: &str, path: &str, body: &Value) -> Value {
    let body = Some(body.to_string()).filter(|body| body != "null");
    ok(method, &format!("{API}{path}"), body.as_deref()).await
}

/// Begins a conversation: its id.
async fn begin(name: &str) -> String {
    let given = json!({"name": name, "application_type": "chat", "additional_info": {"a": "b"}});
    let made = done("POST", "", &given).await;
    made["memory_id"].as_str().expect("an id").to_owned()
}

/// Adds `message` to the conversation `id`, at a time of its own: the id of the message.
async fn say(id: &str, message: &Value) -> String {
    let made = done("POST", &format!("/{id}/messages"), message).await;
    sleep(Duration::from_millis(5)).await;
    made["message_id"].as_str().expect("an id").to_owned()
}

/// A question with its answer, and the two steps to it.
async fn discussed() -> (String, String) {
    let id = begin("pumps").await;
    let message = json!({
        "input": "How many?", "prompt_template": "p", "response": 2, "origin": "o",
        "additional_info": {"a": "b", "n": 5}, "other": {"y": 1}, "parent_message_id": "x",
    });
    let first = say(&id, &message).await;
    for (at, step) in [(2, "two"), (1, "one")] {
        let step = json!({"input": step, "parent_message_id": first, "trace_number": at});
        say(&id, &step).await;
    }
    say(&id, &json!({"input": "And now?", "trace_number": 3})).await;
    (id, first)
}

/// `answer` with words for the ids and the times.
fn shown(answer: &Value, ids: &[(&str, &str)]) -> Value {
    match answer {
        Value::String(text) => {
            let known = ids.iter().find(|(id, _)| id == text);
            known.map_or_else(|| answer.clone(), |(_, name)| json!(format!("[{name}]")))
        }
        Value::Array(values) => values.iter().map(|value| shown(value, ids)).collect(),
        Value::Object(fields) => {
            let fields = fields.iter().map(|(name, value)| {
                let value = match name.as_str() {
                    "create_time" | "updated_time" => json!("[time]"),
                    "message_id" if !ids.iter().any(|(id, _)| value == id) => json!("[another]"),
                    _ => shown(value, ids),
                };
                (name.clone(), value)
            });
            Value::Object(fields.collect())
        }
        other => other.clone(),
    }
}

#[tokio::test]
async fn a_conversation_is_begun_and_changed() {
    let id = begin("first").await;
    let one = format!("/{id}");
    let answer = done("GET", &one, &Value::Null).await;
    assert_eq!(answer["create_time"], answer["updated_time"]);
    assert_json_snapshot!("a_conversation", shown(&answer, &[(&id, "id")]));
    let change = json!({"name": "second", "additional_info": {"c": 1}, "create_time": 5});
    let changed = done("PUT", &one, &change).await;
    assert_eq!(changed["result"], "updated");
    assert_eq!(changed["_index"], ".plugins-ml-memory-meta");
    let answer = done("GET", &one, &Value::Null).await;
    assert_ne!(answer["create_time"], answer["updated_time"]);
    assert_json_snapshot!("a_changed_conversation", shown(&answer, &[(&id, "id")]));
    let gone = done("DELETE", &one, &Value::Null).await;
    assert_eq!(gone, json!({"success": true}));
    let (status, _) = call("GET", &format!("{API}{one}"), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_conversation_that_changes_comes_first() {
    let first = begin("a").await;
    sleep(Duration::from_millis(5)).await;
    let second = begin("b").await;
    // Other tests begin conversations too.
    let order = async || {
        let list = done("GET", "?max_results=200", &Value::Null).await;
        let list = list["memories"].as_array().expect("a list").clone();
        let at = |id: &str| list.iter().position(|one| one["memory_id"] == id);
        (
            at(&first).expect("the first"),
            at(&second).expect("the second"),
        )
    };
    let (a, b) = order().await;
    assert!(b < a);
    sleep(Duration::from_millis(5)).await;
    say(&first, &json!({"input": "q"})).await;
    let (a, b) = order().await;
    assert!(a < b);
}

#[tokio::test]
async fn messages_come_in_their_order() {
    let (id, first) = discussed().await;
    let ids = [(id.as_str(), "id"), (first.as_str(), "first")];
    let messages = done("GET", &format!("/{id}/messages"), &Value::Null).await;
    assert_json_snapshot!("messages", shown(&messages, &ids));
    let page = format!("/{id}/messages?max_results=1&next_token=1");
    let page = done("GET", &page, &Value::Null).await;
    assert_eq!(page["next_token"], 2);
    assert_eq!(page["messages"][0]["input"], "And now?");
}

#[tokio::test]
async fn an_answer_has_the_steps_to_it() {
    let (id, first) = discussed().await;
    let ids = [(id.as_str(), "id"), (first.as_str(), "first")];
    let traces = done("GET", &format!("/message/{first}/traces"), &Value::Null).await;
    assert_json_snapshot!("traces", shown(&traces, &ids));
}

#[tokio::test]
async fn an_answer_changes() {
    let (id, first) = discussed().await;
    let one = format!("/message/{first}");
    let change = json!({"response": "Three", "input": "other", "additional_info": {"c": "d"}});
    let changed = done("PUT", &one, &change).await;
    assert_eq!(changed["result"], "updated");
    let answer = done("GET", &one, &Value::Null).await;
    let ids = [(id.as_str(), "id"), (first.as_str(), "first")];
    assert_json_snapshot!("a_changed_message", shown(&answer, &ids));
}

#[tokio::test]
async fn what_was_said_is_searched() {
    let (id, first) = discussed().await;
    let ids = |found: &Value| {
        let hits = found["hits"]["hits"].as_array().expect("hits").iter();
        hits.map(|hit| hit["_id"].clone()).collect::<Vec<_>>()
    };
    let search = json!({"query": {"match": {"input": "many"}}});
    let found = done("POST", &format!("/{id}/_search"), &search).await;
    assert_eq!(ids(&found), [json!(first)]);
    assert_eq!(found["hits"]["hits"][0]["_version"], 1);
    let search = json!({"query": {"ids": {"values": [id, first]}}});
    let found = done("GET", "/_search", &search).await;
    assert_eq!(ids(&found), [json!(id)]);
    let all = done("GET", &format!("/{id}/_search"), &json!({"size": 0})).await;
    assert_eq!(all["hits"]["total"]["value"], 4);
}

const EMPTY: &str = "At least one of the following parameters must be non-empty: input, prompt_template, response, origin, additional_info";

#[rstest]
#[case::no_change("PUT", "/ID", json!(null), "Failed to update conversation: Request body is empty")]
#[case::no_message("POST", "/ID/messages", json!(null), "request body is required")]
#[case::an_empty_message("POST", "/ID/messages", json!({}), EMPTY)]
#[case::a_blank_message("POST", "/ID/messages", json!({"input": " "}), EMPTY)]
#[case::a_place_that_is_a_text("POST", "/ID/messages", json!({"input": "x", "trace_number": "1"}), "Integer value passed as String")]
#[case::no_change_of_a_message("PUT", "/message/ID", json!(null), "Failed to update interaction: Request body is empty")]
#[case::no_conversations("GET", "?max_results=0", json!(null), "Validation Failed: 1: Can't list 0 or negative conversations;")]
#[case::a_page_that_is_a_word("GET", "?max_results=x", json!(null), "For input string: \"x\"")]
#[case::no_messages("GET", "/ID/messages?max_results=0", json!(null), "Validation Failed: 1: The number of interactions to retrieve must be positive;")]
#[case::a_page_before_the_first("GET", "/ID/messages?next_token=-1", json!(null), "Validation Failed: 1: The starting position must be nonnegative;")]
#[case::no_traces("GET", "/message/ID/traces?max_results=0", json!(null), "Validation Failed: 1: The number of traces to retrieve must be positive;")]
#[case::no_search("POST", "/_search", json!(null), "request body or source parameter is required")]
#[case::no_search_of_messages("POST", "/ID/_search", json!(null), "request body or source parameter is required")]
#[tokio::test]
async fn what_is_refused(
    #[case] method: &str,
    #[case] path: &str,
    #[case] body: Value,
    #[case] expected: &str,
) {
    let path = format!("{API}{}", path.replace("ID", &begin("refused").await));
    let body = Some(body.to_string()).filter(|body| body != "null");
    let (status, answer) = call(method, &path, body.as_deref()).await;
    let reason = answer["error"]["reason"].as_str();
    assert_eq!((status.as_u16(), reason), (400, Some(expected)));
}

#[rstest]
#[case::no_fields(json!({"response_processors": [{"retrieval_augmented_generation": {"model_id": "m"}}]}), "[context_field_list] required property is missing")]
#[case::an_empty_list(json!({"response_processors": [{"retrieval_augmented_generation": {"model_id": "m", "context_field_list": []}}]}), "[context_field_list] required property can't be empty.")]
#[case::a_text_for_a_list(json!({"response_processors": [{"retrieval_augmented_generation": {"model_id": "m", "context_field_list": "a"}}]}), "[context_field_list] property isn't a list, but of type [java.lang.String]")]
#[case::another_option(json!({"response_processors": [{"retrieval_augmented_generation": {"model_id": "m", "context_field_list": ["a"], "x": 1}}]}), "processor [retrieval_augmented_generation] doesn't support one or more provided configuration parameters: [x]")]
#[case::rewriting_without_a_model(json!({"request_processors": [{"question_rewrite": {}}]}), "[model_id] required property is missing")]
#[tokio::test]
async fn processors_that_are_refused(#[case] pipeline: Value, #[case] expected: &str) {
    let path = format!("/_search/pipeline/{}", unique_name("answers"));
    let (status, answer) = call("PUT", &path, Some(&pipeline.to_string())).await;
    let reason = answer["error"]["reason"].as_str();
    assert_eq!((status.as_u16(), reason), (400, Some(expected)));
}

/// The search fails before the model, which is not there, is asked.
#[rstest]
#[case::nothing(json!({}), "generative_qa_parameters not found. Please provide ext.generative_qa_parameters to proceed. For more info, refer: https://opensearch.org/docs/latest/search-plugins/conversational-search/#step-6-use-the-pipeline-for-rag")]
#[case::no_question(json!({"ext": {"generative_qa_parameters": {}}}), "At least one of llm_question or llm_messages must be provided.")]
#[case::no_name_of_a_model(json!({"ext": {"generative_qa_parameters": {"llm_question": "q"}}}), "llm_model cannot be null.")]
#[case::a_blank_conversation(json!({"ext": {"generative_qa_parameters": {"llm_question": "q", "llm_model": "g", "memory_id": " "}}}), "Empty conversation_id is not allowed.")]
#[case::a_size_that_is_a_word(json!({"ext": {"generative_qa_parameters": {"llm_question": "q", "context_size": "x"}}}), "For input string: \"x\"")]
#[tokio::test]
async fn questions_that_are_refused(#[case] mut search: Value, #[case] expected: &str) {
    let index = unique_name("answers");
    ok("PUT", &format!("/{index}"), None).await;
    search["search_pipeline"] = json!({"response_processors": [
        {"retrieval_augmented_generation": {"model_id": "nope", "context_field_list": ["a"]}},
    ]});
    let path = format!("/{index}/_search");
    let (status, answer) = call("POST", &path, Some(&search.to_string())).await;
    let reason = answer["error"]["reason"].as_str();
    assert_eq!((status.as_u16(), reason), (400, Some(expected)), "{answer}");
}
