//! Answers that a model gives out of the hits of a search (ADR 0350). The model server says how many messages it got.

use rstest::{fixture, rstest};
use serde_json::{Value, json};

use crate::setup::{App, app, reason};

const MEMORY: &str = "/_plugins/_ml/memory";

/// An index of two texts and the pipeline `answers`, which asks the model `chat`.
#[fixture]
async fn texts(#[future(awt)] app: App) -> App {
    let connector = json!({
        "name": "chat", "description": "Answers", "version": 1, "protocol": "http",
        "credential": {"key": "test-token"},
        "actions": [{
            "action_type": "predict", "method": "POST", "url": app.url.replace("/embeddings", "/chat"),
            "headers": {"Authorization": "Bearer ${credential.key}"},
            "request_body": "{\"model\": \"${parameters.model}\", \"messages\": ${parameters.messages}}",
        }],
    });
    app.model_of("chat", ("chat", connector)).await;
    let pipeline = json!({"response_processors": [{"retrieval_augmented_generation": {
        "model_id": "chat", "context_field_list": ["t"], "llm_model": "gpt", "system_prompt": "help",
        "user_instructions": "be \"short\"",
    }}]});
    app.done("PUT /_search/pipeline/answers", pipeline).await;
    for (id, text) in [("1", "a \"pump\"\nleaks"), ("2", "the pump hums")] {
        let request = format!("PUT /texts/_doc/{id}?refresh=true");
        let (status, answer) = app.call(&request, Some(json!({"t": text}))).await;
        assert_eq!(status, 201, "{answer}");
    }
    app
}

/// The status and the answer of a search that asks with `asked`.
async fn ask(app: &App, asked: Value) -> (u16, Value) {
    let search = json!({"sort": ["_doc"], "ext": {"generative_qa_parameters": asked}});
    app.call("POST /texts/_search?search_pipeline=answers", Some(search))
        .await
}

fn said(answer: &Value) -> &Value {
    &answer["ext"]["retrieval_augmented_generation"]
}

/// The messages that the server heard last.
fn heard(app: &App) -> Value {
    let heard = app.heard.lock().expect("a lock");
    heard.last().expect("a call").1.clone()
}

fn text(text: &str) -> Value {
    json!({"type": "text", "text": text})
}

#[rstest]
#[tokio::test]
async fn a_model_answers_out_of_the_hits(#[future(awt)] texts: App) {
    let (status, answer) = ask(&texts, json!({"llm_question": "Why?"})).await;
    assert_eq!(status, 200, "{answer}");
    assert_eq!(said(&answer), &json!({"answer": "2 messages"}));
    assert_eq!(answer["hits"]["hits"].as_array().map(Vec::len), Some(2));
    let expected = json!({"model": "gpt", "messages": [
        {"role": "system", "content": [text("help")]},
        {"role": "user", "content": [
            text("be \"short\""), text("SEARCH RESULT 1: a \"pump\"\nleaks"),
            text("SEARCH RESULT 2: the pump hums"), text("QUESTION: Why?\n"), text("ANSWER:"),
        ]},
    ]});
    assert_eq!(heard(&texts), expected);
}

#[rstest]
#[tokio::test]
async fn a_conversation_goes_on(#[future(awt)] texts: App) {
    let made = texts.done(&format!("POST {MEMORY}"), json!({})).await;
    let id = made["memory_id"].as_str().expect("an id");
    let mut ids = Vec::new();
    for (question, expected) in [
        ("one", "2 messages"),
        ("two", "4 messages"),
        ("three", "4 messages"),
    ] {
        let asked = json!({"llm_question": question, "memory_id": id, "message_size": 1});
        let (_, answer) = ask(&texts, asked).await;
        assert_eq!(said(&answer)["answer"], json!(expected), "{answer}");
        ids.push(said(&answer)["message_id"].clone());
        tokio::time::sleep(std::time::Duration::from_millis(2)).await;
    }
    // The last of the messages, not the first one as in OpenSearch.
    let messages = &heard(&texts)["messages"];
    assert_eq!(messages[1]["content"][3], text("two"));
    assert_eq!(
        messages[2],
        json!({"role": "assistant", "content": [text("4 messages")]})
    );
    let kept = texts.seen(&format!("{MEMORY}/{id}/messages")).await;
    let kept = kept["messages"].as_array().expect("messages");
    let kept_ids: Vec<Value> = kept.iter().map(|kept| kept["message_id"].clone()).collect();
    assert_eq!(kept_ids, ids);
    assert_eq!(kept[1]["input"], json!("two"));
    assert_eq!(kept[1]["response"], json!("4 messages"));
    assert_eq!(kept[1]["origin"], json!("retrieval_augmented_generation"));
    let contexts = r#"["a \"pump\"\nleaks","the pump hums"]"#;
    assert_eq!(kept[1]["additional_info"], json!({"metadata": contexts}));
}

#[rstest]
#[tokio::test]
async fn an_error_of_the_model_is_shown_and_not_kept(#[future(awt)] texts: App) {
    let made = texts.done(&format!("POST {MEMORY}"), json!({})).await;
    let id = made["memory_id"].as_str().expect("an id");
    let asked = json!({"llm_question": "too much", "memory_id": id});
    let (status, answer) = ask(&texts, asked).await;
    let expected = json!({"error": "That is too much."});
    assert_eq!((status, said(&answer)), (200, &expected));
    let kept = texts.seen(&format!("{MEMORY}/{id}/messages")).await;
    assert_eq!(kept, json!({"messages": []}));
}

const NOT_ASKED: &str = "generative_qa_parameters not found. Please provide ext.generative_qa_parameters to proceed. For more info, refer: https://opensearch.org/docs/latest/search-plugins/conversational-search/#step-6-use-the-pipeline-for-rag";

#[rstest]
#[case::nothing(json!({}), 400, "At least one of llm_question or llm_messages must be provided.")]
#[case::another_conversation(json!({"llm_question": "q", "memory_id": "nope"}), 404, "Memory [nope] not found")]
#[tokio::test]
async fn questions_without_an_answer(
    #[future(awt)] texts: App,
    #[case] asked: Value,
    #[case] status: u16,
    #[case] expected: &str,
) {
    let (got, answer) = ask(&texts, asked).await;
    assert_eq!((got, reason(&answer)), (status, expected));
}

#[rstest]
#[tokio::test]
async fn a_search_has_to_ask(#[future(awt)] texts: App) {
    let request = "POST /texts/_search?search_pipeline=answers";
    let (status, answer) = texts.call(request, Some(json!({}))).await;
    assert_eq!((status, reason(&answer)), (400, NOT_ASKED));
    // Without the pipeline nobody answers.
    let asked = json!({"ext": {"generative_qa_parameters": {"llm_question": "q"}}});
    let answer = texts.done("POST /texts/_search", asked).await;
    assert_eq!(answer.get("ext"), None);
}

/// OpenSearch says it with a 500, and refuses the pipeline too.
#[rstest]
#[tokio::test]
async fn a_cluster_can_go_without_answers(#[future(awt)] texts: App) {
    let off = json!({"persistent": {"plugins.ml_commons.rag_pipeline_feature_enabled": false}});
    texts.done("PUT /_cluster/settings", off).await;
    let (status, answer) = ask(&texts, json!({"llm_question": "q"})).await;
    let expected = "plugins.ml_commons.rag_pipeline_feature_enabled is not enabled.";
    assert_eq!((status, reason(&answer)), (400, expected));
    assert!(texts.heard.lock().expect("a lock").is_empty());
}
