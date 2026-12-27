//! Answers that come bit by bit (ADR 0375), in the form that OpenSearch 3.10.1 gives them.

use axum::{http::header, response::IntoResponse};
use rstest::{fixture, rstest};
use serde_json::{Value, json};

use crate::{
    MODELS,
    agents::{make, pumps, talker},
    setup::{App, reason},
};

const AGENTS: &str = "/_plugins/_ml/agents";
const OPENAI: &str = "openai/v1/chat/completions";

/// `answer` of a model as the events in which it comes: every text in two halves.
pub fn events(answer: &Value) -> impl IntoResponse + use<> {
    let choice = &answer["choices"][0];
    let delta = |delta: Value| json!({"choices": [{"delta": delta, "finish_reason": null}]});
    let mut parts = Vec::new();
    if let Some(text) = choice["message"]["content"].as_str() {
        let letters: Vec<char> = text.chars().collect();
        let halves = [&letters[..letters.len() / 2], &letters[letters.len() / 2..]];
        let halves = halves.map(|half| half.iter().collect::<String>());
        parts.extend(halves.map(|text| delta(json!({"content": text}))));
    }
    if let Some(calls) = choice["message"].get("tool_calls") {
        parts.push(delta(json!({"tool_calls": calls})));
    }
    parts.push(json!({"choices": [{"delta": {}, "finish_reason": choice["finish_reason"]}]}));
    parts.push(json!({"choices": [], "usage": answer["usage"]}));
    let events = parts.iter().map(|part| format!("data: {part}\n\n"));
    let events = events.collect::<String>() + "data: [DONE]\n\n";
    ([(header::CONTENT_TYPE, "text/event-stream")], events)
}

/// Two pumps and the model `chat`, in a cluster that streams.
#[fixture]
async fn open(#[future(awt)] pumps: App) -> App {
    let settings = json!({"transient": {"plugins.ml_commons.stream_enabled": true}});
    pumps.done("PUT /_cluster/settings", settings).await;
    pumps
}

/// The events that `path` answers with.
async fn told(app: &App, path: &str, parameters: Value) -> Vec<Value> {
    let request = app
        .server
        .post(path)
        .json(&json!({"parameters": parameters}));
    let answer = request.await;
    assert_eq!(answer.status_code(), 200, "{}", answer.text());
    assert_eq!(answer.header("content-type"), "text/event-stream");
    assert_eq!(answer.header("cache-control"), "no-cache");
    let text = answer.text();
    let events = text.split_terminator("\n\n");
    let read = |event: &str| serde_json::from_str(event.strip_prefix("data: ").expect("data"));
    events.map(|event| read(event).expect("JSON")).collect()
}

/// The parts of an event.
fn parts(event: &Value) -> &Vec<Value> {
    let parts = event["inference_results"][0]["output"].as_array();
    parts.unwrap_or_else(|| panic!("{event}"))
}

/// The texts of `events`. The last one, and only that, says that it is the last.
fn texts(events: &[Value]) -> Vec<&str> {
    let (last, all) = events.split_last().expect("events");
    let map = |event| &parts(event).last().expect("a part")["dataAsMap"];
    assert_eq!(map(last), &json!({"content": "", "is_last": true}));
    let texts = all.iter().map(|event| {
        assert_eq!(map(event)["is_last"], false, "{event}");
        map(event)["content"].as_str().expect("a text")
    });
    texts.collect()
}

fn asked(question: &str) -> Value {
    json!({"question": question, "system_prompt": "s", "_llm_interface": OPENAI})
}

#[rstest]
#[tokio::test]
async fn a_model_answers_bit_by_bit(#[future(awt)] open: App) {
    let path = format!("{MODELS}/chat/_predict/stream");
    let events = told(&open, &path, asked("hello")).await;
    assert_eq!(texts(&events), ["SAID ", "hello"]);
    let first = json!({"inference_results": [{"output": [
        {"name": "response", "dataAsMap": {"content": "SAID ", "is_last": false}},
    ]}]});
    assert_eq!(events[0], first);
    let heard = open.heard.lock().expect("a lock").clone();
    assert_eq!(heard[0].1["stream"], true);
    assert_eq!(heard[0].0["accept"], "text/event-stream");
    assert_eq!(heard[0].0["authorization"], "Bearer test-token");
}

#[rstest]
#[tokio::test]
async fn a_model_that_wants_a_tool_says_so(#[future(awt)] open: App) {
    let path = format!("{MODELS}/chat/_predict/stream");
    let events = told(&open, &path, asked("CALL find {}")).await;
    let texts = texts(&events);
    let read = |text| serde_json::from_str::<Value>(text).expect("JSON");
    assert_eq!(texts.len(), 2);
    assert_eq!(read(texts[0])[0]["function"]["name"], "find");
    let choice = &read(texts[1])["choices"][0];
    assert_eq!(choice["finish_reason"], "tool_calls");
    assert_eq!(choice["message"]["tool_calls"][0]["id"], "c1");
}

#[rstest]
#[tokio::test]
async fn what_goes_wrong_on_the_way_is_an_event(#[future(awt)] open: App) {
    let path = format!("{MODELS}/chat/_predict/stream");
    let mut other = asked("hello");
    other["_llm_interface"] = json!("nope");
    let events = told(&open, &path, other).await;
    assert_eq!(
        events,
        [json!({"error": "Unsupported llm interface: nope"})]
    );
    let shown = open.seen("/_plugins/_ml/stats/ml_failure_count").await;
    let nodes = shown["nodes"].as_object().expect("nodes");
    let counts: Vec<&Value> = nodes
        .values()
        .map(|node| &node["ml_failure_count"])
        .collect();
    assert_eq!(counts, [1]);
}

#[rstest]
#[tokio::test]
async fn a_model_streams_as_often_as_its_limit_lets(#[future(awt)] open: App) {
    let limit = json!({"rate_limiter": {"limit": "1", "unit": "DAYS"}});
    open.done(&format!("PUT {MODELS}/chat"), limit).await;
    let path = format!("{MODELS}/chat/_predict/stream");
    assert_eq!(told(&open, &path, asked("hello")).await.len(), 3);
    let events = told(&open, &path, asked("hello")).await;
    assert_eq!(
        events,
        [json!({"error": "Request is throttled at model level."})]
    );
}

#[rstest]
#[tokio::test]
async fn an_agent_answers_bit_by_bit(#[future(awt)] open: App) {
    talker(&open).await;
    let question = r#"CALL find {"index":"pumps","query":{"query":{"match":{"t":"hums"}}}}"#;
    let path = format!("{AGENTS}/talker/_execute/stream");
    let events = told(&open, &path, json!({"question": question})).await;
    let texts = texts(&events);
    // What the model wants, what the tool brings, and what the model says to that.
    assert_eq!(texts.len(), 4);
    assert!(texts[0].contains("\"find\""), "{}", texts[0]);
    assert!(texts[1].starts_with("{\"_id\":\"2\""), "{}", texts[1]);
    let answer = [texts[2], texts[3]].concat();
    assert_eq!(answer, format!("SAID {}", texts[1]));
    // Every event says where the answer is kept.
    let first = parts(&events[0]);
    for event in &events {
        assert_eq!(parts(event)[..2], first[..2]);
    }
    assert_eq!(
        (&first[0]["name"], &first[1]["name"]),
        (&json!("memory_id"), &json!("parent_interaction_id"))
    );
    let message = first[1]["result"].as_str().expect("an id");
    let kept = open
        .seen(&format!("/_plugins/_ml/memory/message/{message}"))
        .await;
    assert_eq!(kept["response"], json!(answer.trim_end()));
}

#[rstest]
#[tokio::test]
async fn an_agent_tells_the_tokens_at_the_end(#[future(awt)] open: App) {
    talker(&open).await;
    let path = format!("{AGENTS}/talker/_execute/stream");
    let asked = json!({"question": "one", "include_token_usage": true});
    let events = told(&open, &path, asked).await;
    assert_eq!(events.len(), 4);
    let usage = &parts(&events[2])[2];
    assert_eq!(usage["name"], "token_usage");
    assert_eq!(usage["dataAsMap"]["per_turn_usage"][0]["total_tokens"], 12);
}

#[rstest]
#[tokio::test]
async fn an_agent_that_gives_up_says_so(#[future(awt)] open: App) {
    talker(&open).await;
    let path = format!("{AGENTS}/talker/_execute/stream");
    let asked = json!({"question": "CALL ReadFromScratchPadTool {}", "max_iteration": 1});
    let events = told(&open, &path, asked).await;
    let texts = texts(&events);
    let last = texts.last().expect("a text");
    assert!(
        last.starts_with("Agent reached maximum iterations (1)"),
        "{last}"
    );
}

#[rstest]
#[tokio::test]
async fn an_agent_without_a_model_says_everything_at_the_end(#[future(awt)] open: App) {
    let agent = json!({"type": "flow", "tools": [{"type": "ListIndexTool"}]});
    make(&open, "lister", agent).await;
    let path = format!("{AGENTS}/lister/_execute/stream");
    let events = told(&open, &path, json!({"question": "x"})).await;
    assert_eq!(events.len(), 2);
    let found = parts(&events[0])[0]["result"].as_str().expect("a text");
    assert!(found.contains("pumps"), "{found}");
    assert_eq!(parts(&events[1])[0]["dataAsMap"]["is_last"], true);
}

#[rstest]
#[tokio::test]
async fn an_agent_that_fails_says_why_at_the_end(#[future(awt)] open: App) {
    let agent = json!({"type": "flow", "tools": [{"type": "SearchIndexTool"}]});
    make(&open, "finder", agent).await;
    let path = format!("{AGENTS}/finder/_execute/stream");
    let events = told(&open, &path, json!({"question": "x"})).await;
    assert_eq!(events.len(), 1);
    let map = &parts(&events[0])[0]["dataAsMap"];
    assert_eq!(map["is_last"], true);
    assert_ne!(map["content"], "");
}

#[rstest]
#[tokio::test]
async fn nothing_is_streamed_until_the_cluster_lets_it(#[future(awt)] pumps: App) {
    talker(&pumps).await;
    for path in [
        format!("{MODELS}/chat/_predict/stream"),
        format!("{AGENTS}/talker/_execute/stream"),
    ] {
        let body = json!({"parameters": asked("x")});
        let (status, answer) = pumps.call(&format!("POST {path}"), Some(body)).await;
        let why = "Streaming is currently disabled. To enable it, update the setting \
                   \"plugins.ml_commons.stream_enabled\" to true.";
        assert_eq!((status, reason(&answer)), (500, why));
    }
}

#[rstest]
#[case::model("models/nope/_predict", "Failed to find model")]
#[case::agent(
    "agents/nope/_execute",
    "Failed to find agent with the provided agent id: nope"
)]
#[tokio::test]
async fn what_is_not_there_does_not_answer(
    #[future(awt)] open: App,
    #[case] path: &str,
    #[case] why: &str,
) {
    let path = format!("POST /_plugins/_ml/{path}/stream");
    let (status, answer) = open
        .call(&path, Some(json!({"parameters": asked("x")})))
        .await;
    assert_eq!((status, reason(&answer)), (404, why));
}
