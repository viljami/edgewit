use rstest::rstest;
use serde_json::json;

use super::*;
use crate::{steps, workflow::Workflow};

fn node(value: &Value) -> Node {
    let workflow = Workflow::parse(&json!({"nodes": [value]}));
    workflow.unwrap().nodes.remove(0)
}

fn outputs(value: &Value) -> Outputs {
    serde_json::from_value(value.clone()).unwrap()
}

/// What `step` gets for `node` when the nodes `before` it had their outputs.
fn gathered(step: &str, value: &Value, before: &Value) -> Result<Value, Refusal> {
    let (node, before) = (node(value), outputs(before));
    let shared = Texts::from_iter([("name".to_owned(), "shared".to_owned())]);
    let params = Texts::from_iter([("who".to_owned(), "a\"b".to_owned())]);
    let sources = Sources {
        workflow: "w",
        node: &node,
        before: &before,
        shared: &shared,
        params: &params,
    };
    sources.gather(steps::find(step)?).map(Value::from)
}

fn pipeline(id: &str, configurations: &str) -> Value {
    json!({"id": "n", "type": "create_ingest_pipeline", "user_inputs": {"pipeline_id": id, "configurations": configurations}})
}

#[rstest]
#[case::a_parameter("${{who}} ${{ who }}", "a\"b a\"b")]
#[case::an_output("x-${{ i.index_name }}", "x-made")]
#[case::unknown_ones("${{none}} ${{i.none}} ${{j.a}}", "${{none}} ${{i.none}} ${{j.a}}")]
#[case::one_inside_another("${{ ${{who}}", "${{ a\"b")]
#[case::without_an_end("${{who}} ${{who", "a\"b ${{who")]
fn texts_are_filled_in(#[case] text: &str, #[case] filled: &str) {
    let before = json!({"i": {"index_name": "made"}});
    let inputs = gathered("create_ingest_pipeline", &pipeline(text, ""), &before);
    assert_eq!(inputs.unwrap()["pipeline_id"], filled);
}

#[test]
fn what_is_filled_into_json_stays_json() {
    let node = pipeline("p", r#"{"a": "${{who}}"}"#);
    let inputs = gathered("create_ingest_pipeline", &node, &json!({})).unwrap();
    assert_eq!(inputs["configurations"], r#"{"a": "a\"b"}"#);
}

#[test]
fn maps_and_lists_are_filled_in() {
    let node = json!({"id": "n", "type": "create_connector", "user_inputs": {
        "description": "d", "version": 1, "protocol": "http", "credential": {"key": "${{who}}"}, "parameters": {},
        "actions": [{"url": "${{who}}"}],
    }});
    let inputs = gathered("create_connector", &node, &json!({})).unwrap();
    assert_eq!(inputs["credential"], json!({"key": "a\"b"}));
    assert_eq!(inputs["actions"], json!([{"url": "a\"b"}]));
    assert_eq!(inputs["name"], "shared");
}

#[test]
fn an_input_comes_from_the_node_that_is_named_first() {
    let mut node = json!({"id": "n", "type": "deploy_model", "user_inputs": {"model_id": "own"}});
    let before = json!({"a": {"model_id": "a"}, "b": {"model_id": "b"}});
    let model = |node: &Value| gathered("deploy_model", node, &before).unwrap()["model_id"].clone();
    assert_eq!(model(&node), "own");
    node["previous_node_inputs"] = json!({"b": "model_id"});
    assert_eq!(model(&node), "b");
    let bare = json!({"id": "n", "type": "deploy_model"});
    assert_eq!(model(&bare), "a");
}

#[test]
fn a_missing_input_is_named() {
    let node = json!({"id": "n", "type": "create_index"});
    let refusal = gathered("create_index", &node, &json!({})).unwrap_err();
    let reason = "Missing required inputs [index_name, configurations] in workflow [w] node [n]";
    assert_eq!(refusal, Refusal::bad(reason));
}

#[test]
fn tools_have_an_order() {
    let before = json!({"a": {"tools": {"type": "A"}}, "b": {"tools": {"type": "B"}}, "c": {"tools": {"type": "C"}}});
    let mut node = json!({
        "id": "n", "type": "register_agent",
        "previous_node_inputs": {"a": "tools", "b": "tools", "c": "model_id"},
        "user_inputs": {"name": "x", "type": "flow"},
    });
    let tools = |node: &Value| gathered("register_agent", node, &before).unwrap()["tools"].clone();
    assert_eq!(tools(&node), json!([{"type": "A"}, {"type": "B"}]));
    node["user_inputs"]["tools_order"] = json!(["b"]);
    assert_eq!(tools(&node), json!([{"type": "B"}, {"type": "A"}]));
}
