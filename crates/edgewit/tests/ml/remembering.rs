//! A language model for the memory of agents: it sums a conversation up as how long it is, finds a fact in each sentence of
//! the first message, and changes the facts that it knows when a new one begins with `UPD` or `DEL`.

use axum::{Json, extract::State, http::HeaderMap};
use serde_json::{Value, json};

use crate::setup::Heard;

/// The JSON that the prompt has for the model to read.
fn shown(prompt: &str) -> Value {
    let (_, rest) = prompt.split_once("```json\n").expect("JSON");
    let (shown, _) = rest.split_once("\n```").expect("the end of the JSON");
    serde_json::from_str(shown).expect("JSON")
}

fn facts(messages: &Value) -> Value {
    let said = messages[0]["content"][0]["text"].as_str().expect("a text");
    let facts = said.split('.').map(str::trim);
    let facts: Vec<_> = facts.filter(|fact| !fact.is_empty()).collect();
    json!({"facts": facts})
}

fn decisions(shown: &Value) -> Value {
    let facts = shown["retrieved_facts"].as_array().expect("facts").iter();
    let known = &shown["old_memory"][0]["id"];
    let decisions = facts.map(|fact| {
        let fact = fact.as_str().expect("a text");
        match (fact.strip_prefix("UPD "), fact.strip_prefix("DEL ")) {
            (Some(new), _) => json!({"event": "UPDATE", "id": known, "text": new}),
            (_, Some(_)) => json!({"event": "DELETE", "id": known}),
            _ => json!({"event": "ADD", "text": fact}),
        }
    });
    json!({"memory_decision": decisions.collect::<Vec<_>>()})
}

pub async fn remember(
    State(heard): State<Heard>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Json<Value> {
    let prompt = body["user"].as_str().expect("a prompt").to_owned();
    heard.lock().expect("a lock").push((headers, body));
    let shown = shown(&prompt);
    let said = if prompt.starts_with("Summarize") {
        format!("{} messages", shown.as_array().map_or(0, Vec::len))
    } else if prompt.contains("NOTHING USEFUL") {
        "I have no idea.".to_owned()
    } else if prompt.starts_with("Analyze the following old") {
        decisions(&shown).to_string()
    } else {
        facts(&shown).to_string()
    };
    Json(json!({"output": {"message": {"content": [{"text": said}]}}}))
}
