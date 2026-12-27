use rstest::rstest;

use super::{frames::tests::frame, *};
use crate::{
    connector::Connector,
    predict::{input, plan},
};

fn asked(interface: Option<&str>, url: &str) -> Result<(Request, Reader), Refusal> {
    let connector = json!({"name": "c", "version": 1, "protocol": "http", "credential": {"key": "test-token"}, "actions": [{
        "action_type": "predict", "method": "POST", "url": url, "request_body": r#"{"q": "${parameters.q}"}"#,
    }]});
    let connector = Connector::read(&connector).unwrap();
    let mut parameters = json!({"q": "hi"});
    if let Some(interface) = interface {
        parameters["_llm_interface"] = interface.into();
    }
    let input = input("remote", &json!({"parameters": parameters})).unwrap();
    plan(&connector, &input).unwrap().streamed()
}

fn reader(interface: &str) -> Reader {
    asked(Some(interface), "https://x/converse").unwrap().1
}

#[rstest]
#[case::openai(
    OPENAI,
    "https://x/v1",
    "https://x/v1",
    json!({"q": "hi", "stream": true}),
    "text/event-stream"
)]
#[case::gemini(
    "gemini/v1beta/generateContent",
    "https://x/g?alt=sse",
    "https://x/g?alt=sse",
    json!({"q": "hi"}),
    "text/event-stream"
)]
#[case::bedrock(
    "bedrock/converse/claude",
    "https://x/model/m/converse",
    "https://x/model/m/converse-stream",
    json!({"q": "hi"}),
    "application/vnd.amazon.eventstream"
)]
#[case::bedrock_with_a_query(
    "bedrock/converse",
    "https://x/m/converse?a=/converse",
    "https://x/m/converse-stream?a=/converse",
    json!({"q": "hi"}),
    "application/vnd.amazon.eventstream"
)]
#[case::bedrock_that_streams_already(
    "bedrock/converse",
    "https://x/m/converse-stream",
    "https://x/m/converse-stream",
    json!({"q": "hi"}),
    "application/vnd.amazon.eventstream"
)]
fn a_server_is_asked_to_stream(
    #[case] interface: &str,
    #[case] url: &str,
    #[case] called: &str,
    #[case] body: Value,
    #[case] accepted: &str,
) {
    let (request, _) = asked(Some(interface), url).unwrap();
    assert_eq!(request.url, called);
    assert_eq!(serde_json::from_str::<Value>(&request.body).unwrap(), body);
    let accept = ("Accept".to_owned(), accepted.to_owned());
    assert!(request.headers.contains(&accept));
}

#[rstest]
#[case::none(None, "Unsupported llm interface: ")]
#[case::other(Some("nope"), "Unsupported llm interface: nope")]
fn a_model_says_how_it_streams(#[case] interface: Option<&str>, #[case] reason: &str) {
    let refusal = asked(interface, "https://x/").unwrap_err();
    assert_eq!((refusal.status, refusal.reason.as_str()), (400, reason));
}

/// `parts` as events.
fn events(parts: &[Value]) -> Vec<u8> {
    let events = parts.iter().map(|part| format!("data: {part}\n\n"));
    (events.collect::<String>() + "data: [DONE]\n\n").into_bytes()
}

fn openai(delta: &Value) -> Value {
    json!({"choices": [{"index": 0, "delta": delta, "finish_reason": null}]})
}

#[test]
fn openai_answers_in_bits() {
    let mut reader = reader(OPENAI);
    let said = reader
        .read(&events(&[
            openai(&json!({"role": "assistant", "content": ""})),
            openai(&json!({"content": "Hel"})),
            openai(&json!({"content": "lo"})),
            json!({"choices": [], "usage": {"total_tokens": 3}}),
        ]))
        .unwrap();
    assert_eq!(said, ["Hel", "lo"]);
    let (answer, is_call) = reader.finish();
    let wanted = json!({
        "choices": [{"message": {"role": "assistant", "content": "Hello"}, "finish_reason": "stop"}],
        "usage": {"total_tokens": 3},
    });
    assert_eq!((json!(answer), is_call), (wanted, false));
}

#[test]
fn openai_calls_tools_in_bits() {
    let mut reader = reader(OPENAI);
    let begin = json!([{"index": 0, "id": "c1", "type": "function", "function": {"name": "find", "arguments": ""}}]);
    let end = json!([{"index": 0, "function": {"arguments": "{\"a\":1}"}}]);
    let other = json!([{"index": 1, "id": "c2", "function": {"name": "list"}}]);
    let calls = [&begin, &end, &other];
    let parts = calls.map(|calls| openai(&json!({"tool_calls": calls})));
    let said = reader.read(&events(&parts)).unwrap();
    assert_eq!(said, calls.map(Value::to_string));
    let (answer, is_call) = reader.finish();
    let call = |id: &str, name: &str, input: &str| json!({"id": id, "type": "function", "function": {"name": name, "arguments": input}});
    let calls = [call("c1", "find", r#"{"a":1}"#), call("c2", "list", "{}")];
    let wanted = json!({"choices": [
        {"message": {"role": "assistant", "tool_calls": calls}, "finish_reason": "tool_calls"},
    ]});
    assert_eq!((json!(answer), is_call), (wanted, true));
}

#[test]
fn what_was_said_before_a_call_stays() {
    let mut reader = reader(OPENAI);
    let call = json!([{"id": "c1", "function": {"name": "find", "arguments": "{}"}}]);
    let parts = [
        openai(&json!({"content": "Let me see"})),
        openai(&json!({"tool_calls": call})),
    ];
    reader.read(&events(&parts)).unwrap();
    let (answer, _) = reader.finish();
    let message = &answer["choices"][0]["message"];
    assert_eq!(message["content"], "Let me see");
    assert_eq!(message["tool_calls"][0]["id"], "c1");
}

#[test]
fn an_error_ends_an_answer() {
    let told = events(&[json!({"error": null}), json!({"error": {"message": "no"}})]);
    let refusal = reader(OPENAI).read(&told).unwrap_err();
    assert_eq!(refusal.status, 500);
    let wanted = r#"Error from remote service: {"error":{"message":"no"}}"#;
    assert_eq!(refusal.reason, wanted);
}

#[test]
fn gemini_answers_in_bits() {
    let mut reader = reader("gemini/v1beta/generatecontent");
    let part = |parts: Value| json!({"candidates": [{"content": {"parts": parts}}], "usageMetadata": {"totalTokenCount": 4}});
    let call = json!({"name": "find", "args": {"a": 1}});
    let told = events(&[
        part(json!([{"text": "Hel"}, {"text": "lo"}])),
        part(json!([{"functionCall": call}])),
        part(json!([{"functionCall": {"name": "list"}}])),
    ]);
    let said = reader.read(&told).unwrap();
    let list = r#"{"name":"list"}"#;
    assert_eq!(said, ["Hel", "lo", &call.to_string(), list]);
    let (answer, is_call) = reader.finish();
    let parts = json!([
        {"text": "Hello"}, {"functionCall": call}, {"functionCall": {"name": "list", "args": {}}},
    ]);
    let wanted = json!({
        "candidates": [{"content": {"role": "model", "parts": parts}, "finishReason": "STOP"}],
        "usageMetadata": {"totalTokenCount": 4},
    });
    assert_eq!((json!(answer), is_call), (wanted, true));
}

fn bedrock(event: &str, part: &Value) -> Vec<u8> {
    frame(&[(":event-type", event)], &part.to_string())
}

#[test]
fn bedrock_answers_in_bits() {
    let mut reader = reader("bedrock/converse/claude");
    let delta = |index: u32, delta: Value| {
        bedrock(
            "contentBlockDelta",
            &json!({"contentBlockIndex": index, "delta": delta}),
        )
    };
    let start =
        json!({"contentBlockIndex": 1, "start": {"toolUse": {"name": "find", "toolUseId": "t1"}}});
    let told = [
        bedrock("messageStart", &json!({"role": "assistant"})),
        delta(0, json!({"text": "Hel"})),
        delta(0, json!({"text": "lo"})),
        bedrock("contentBlockStart", &start),
        delta(1, json!({"toolUse": {"input": "{\"a\""}})),
        delta(1, json!({"toolUse": {"input": ":1}"}})),
        bedrock("messageStop", &json!({"stopReason": "tool_use"})),
        bedrock("metadata", &json!({"usage": {"totalTokens": 5}})),
    ];
    let said = reader.read(&told.concat()).unwrap();
    assert_eq!(said, ["Hel", "lo", "{\"a\"", ":1}"]);
    let (answer, is_call) = reader.finish();
    let content = json!([
        {"text": "Hello"}, {"toolUse": {"toolUseId": "t1", "name": "find", "input": {"a": 1}}},
    ]);
    let wanted = json!({
        "output": {"message": {"role": "assistant", "content": content}}, "stopReason": "tool_use",
        "usage": {"totalTokens": 5},
    });
    assert_eq!((json!(answer), is_call), (wanted, true));
}

#[test]
fn bedrock_ends_a_turn() {
    let mut reader = reader("bedrock/converse");
    let part = json!({"delta": {"text": "Hi"}});
    reader.read(&bedrock("contentBlockDelta", &part)).unwrap();
    let (answer, is_call) = reader.finish();
    let wanted = json!({
        "output": {"message": {"role": "assistant", "content": [{"text": "Hi"}]}}, "stopReason": "end_turn",
    });
    assert_eq!((json!(answer), is_call), (wanted, false));
}

#[rstest]
#[case::too_many("throttlingException", 429)]
#[case::wrong("validationException", 400)]
#[case::broken("internalServerException", 500)]
fn bedrock_says_what_went_wrong(#[case] kind: &str, #[case] status: u16) {
    let told = |payload| frame(&[(":exception-type", kind)], payload);
    let refusal = reader("bedrock/converse").read(&told(r#"{"message":"slow down"}"#));
    let wanted = Refusal::status(status, "Error from remote service: slow down");
    assert_eq!(refusal, Err(wanted));
    let refusal = reader("bedrock/converse").read(&told("")).unwrap_err();
    assert!(refusal.reason.ends_with(kind));
}
