use rstest::rstest;
use serde::Serialize;
use serde_json::json;

use super::*;
use crate::interface::Interface;

fn read_json(interface: Option<Interface>, answer: Value) -> Result<Reply, Refusal> {
    let mut params = Params::new();
    if let Some(interface) = interface {
        interface.configure(&mut params);
    }
    read(&params, &serde_json::from_value(answer).unwrap())
}

fn openai(message: impl Serialize, end: &str) -> Value {
    json!({"choices": [{"message": message, "finish_reason": end}]})
}

fn claude(content: impl Serialize, end: &str) -> Value {
    json!({"output": {"message": {"role": "assistant", "content": content}}, "stopReason": end})
}

#[rstest]
#[case::openai(Interface::OpenAi, openai(json!({"content": "Yes"}), "stop"))]
#[case::claude(Interface::Claude, claude(json!([{"text": "Yes"}]), "end_turn"))]
#[case::gemini(Interface::Gemini, json!({"candidates": [{"content": {"parts": [{"text": "Yes"}]}, "finishReason": "STOP"}]}))]
#[case::deepseek_with_an_answer_inside(
    Interface::DeepSeek,
    claude(json!([{"text": r#"{"stop_reason":"end_turn","message":{"content":[{"text":"Yes"}]}}"#}]), "end_turn")
)]
#[case::deepseek_with_words(Interface::DeepSeek, claude(json!([{"text": "Yes"}]), "end_turn"))]
fn a_model_answers(#[case] interface: Interface, #[case] answer: Value) {
    let reply = read_json(Some(interface), answer.clone()).unwrap();
    assert_eq!(reply.said, answer.to_string());
    assert_eq!((reply.answer.as_deref(), reply.call), (Some("Yes"), None));
}

#[rstest]
#[case::openai(
    Interface::OpenAi,
    openai(json!({"content": null, "tool_calls": [
        {"id": "c1", "function": {"name": "find", "arguments": "{\"a\":1}"}},
        {"id": "c2", "function": {"name": "other", "arguments": "{}"}},
    ]}), "tool_calls"),
    "c1",
    json!({"content": null, "tool_calls": [{"id": "c1", "function": {"name": "find", "arguments": "{\"a\":1}"}}]})
)]
#[case::claude_that_thinks_aloud(
    Interface::Claude,
    claude(json!([
        {"text": "I look"},
        {"toolUse": {"toolUseId": "c1", "name": "find", "input": {"a": 1}}},
        {"toolUse": {"toolUseId": "c2", "name": "other", "input": {}}},
    ]), "tool_use"),
    "c1",
    json!({"role": "assistant", "content": [
        {"text": "I look"}, {"toolUse": {"toolUseId": "c1", "name": "find", "input": {"a": 1}}},
    ]})
)]
#[case::gemini(
    Interface::Gemini,
    json!({"candidates": [{"content": {"role": "model", "parts": [
        {"functionCall": {"name": "find", "args": {"a": 1}}}, {"functionCall": {"name": "other", "args": {}}},
    ]}, "finishReason": "STOP"}]}),
    "find",
    json!({"role": "model", "parts": [{"functionCall": {"name": "find", "args": {"a": 1}}}]})
)]
#[case::deepseek(
    Interface::DeepSeek,
    claude(json!([
        {"text": r#"{"stop_reason":"tool_use","tool_calls":[{"id":"c1","tool_name":"find","input":{"a":1}}]}"#},
        {"reasoningContent": {"text": "hm"}},
    ]), "end_turn"),
    "c1",
    json!({"role": "assistant", "content": [
        {"text": r#"{"stop_reason":"tool_use","tool_calls":[{"id":"c1","tool_name":"find","input":{"a":1}}]}"#},
    ]})
)]
fn a_model_calls_a_tool(
    #[case] interface: Interface,
    #[case] answer: Value,
    #[case] id: &str,
    #[case] message: Value,
) {
    let reply = read_json(Some(interface), answer.clone()).unwrap();
    assert_eq!((reply.answer, reply.said), (None, answer.to_string()));
    let call = reply.call.unwrap();
    assert_eq!((call.tool.as_str(), call.id.as_str()), ("find", id));
    assert_eq!(call.input, r#"{"a":1}"#);
    let kept: Value = serde_json::from_str(&call.message.unwrap()).unwrap();
    assert_eq!(kept, message);
}

#[test]
fn a_message_can_be_written_from_a_template() {
    let mut params = Params::new();
    Interface::OpenAi.configure(&mut params);
    params.remove(CALL_MESSAGE);
    params.insert(
        CALL_TEMPLATE.to_owned(),
        "calls: ${_interactions.tool_calls}".to_owned(),
    );
    let call = json!({"id": "c1", "function": {"name": "find", "arguments": "{}"}});
    let answer = openai(json!({"content": null, "tool_calls": [call]}), "tool_calls");
    let reply = read(&params, answer.as_object().unwrap()).unwrap();
    let message = reply.call.unwrap().message.unwrap();
    assert_eq!(message, format!("calls: [{call}]"));
    params.remove(CALL_TEMPLATE);
    let reply = read(&params, answer.as_object().unwrap()).unwrap();
    assert_eq!(reply.call.unwrap().message, None);
}

#[test]
fn a_call_beside_an_answer_that_ended_is_no_call() {
    let call = json!([{"id": "c1", "function": {"name": "find", "arguments": "{}"}}]);
    let answer = openai(json!({"content": "Yes", "tool_calls": call}), "stop");
    let reply = read_json(Some(Interface::OpenAi), answer).unwrap();
    assert_eq!((reply.answer.as_deref(), reply.call), (Some("Yes"), None));
}

#[test]
fn an_answer_with_nothing_is_refused() {
    let refusal = read_json(Some(Interface::OpenAi), json!({"x": 1, "y": 2})).unwrap_err();
    assert_eq!(refusal.status, 500);
    assert_eq!(refusal.kind, "path_not_found_exception");
    assert_eq!(
        refusal.reason,
        "No results for path: $.choices[0].message.content"
    );
}

const CALL: &str = r#"{"thought":"hm","action":"find","action_input":{"a":1}}"#;

#[rstest]
#[case::json(CALL.to_owned())]
#[case::fenced(format!("Sure:\n```json\n{CALL}\n```\nI wait."))]
#[case::a_fence_that_stays_open(format!("```json\n{CALL}"))]
#[case::among_words(format!("I {{think}} so: {CALL} and wait"))]
fn a_model_writes_a_call(#[case] text: String) {
    let reply = read_json(None, json!({"response": text})).unwrap();
    assert_eq!((reply.thought.as_str(), reply.answer), ("hm", None));
    assert_eq!(reply.said, CALL);
    let call = reply.call.unwrap();
    assert_eq!(
        (call.tool.as_str(), call.input.as_str()),
        ("find", r#"{"a":1}"#)
    );
}

#[rstest]
#[case::words(json!({"response": "Yes"}), "Yes")]
#[case::a_final_answer(json!({"response": r#"{"thought":"hm","final_answer":"Yes"}"#}), "Yes")]
#[case::fields(json!({"thought": "hm", "final_answer": "Yes"}), "Yes")]
#[case::another_object_among_words(json!({"response": r#"See {"a":1}"#}), r#"See {"a":1}"#)]
#[case::only_another_object(json!({"response": r#"{"a": 1}"#}), r#"{"a": 1}"#)]
#[case::no_text(json!({"response": {"a": 1}}), r#"{"a":1}"#)]
#[case::other_fields(json!({"a": 1, "b": 2}), r#"{"a":1,"b":2}"#)]
fn a_model_writes_an_answer(#[case] said: Value, #[case] answer: &str) {
    let reply = read_json(None, said).unwrap();
    assert_eq!((reply.answer.as_deref(), reply.call), (Some(answer), None));
}

#[test]
fn an_action_that_is_null_is_none() {
    let reply = read_json(None, json!({"action": null, "final_answer": "Yes"})).unwrap();
    assert_eq!((reply.answer.as_deref(), reply.call), (Some("Yes"), None));
}

#[test]
fn a_response_beside_other_fields_is_not_all_of_the_answer() {
    let answer = json!({"response": "Yes", "action": "find", "action_input": "a"});
    let reply = read_json(None, answer).unwrap();
    let call = reply.call.unwrap();
    assert_eq!((call.tool.as_str(), call.input.as_str()), ("find", "a"));
}
