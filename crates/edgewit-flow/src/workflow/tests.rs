use rstest::rstest;

use super::*;

fn node(inputs: &Value) -> Result<Node, Refusal> {
    let node = json!({"id": 1, "type": "noop", "user_inputs": inputs});
    let mut workflow = Workflow::parse(&json!({"nodes": [node]}))?;
    Ok(workflow.nodes.remove(0))
}

#[rstest]
#[case::texts(json!({"a": "x", "b": 1.5, "c": true}), json!({"a": "x", "b": 1.5, "c": true}))]
#[case::json(json!({"configurations": {"a": [1]}}), json!({"configurations": "{\"a\":[1]}"}))]
#[case::a_map(json!({"parameters": {"a": 1}}), json!({"parameters": {"a": "1"}}))]
#[case::a_list(
    json!({"actions": [{"headers": {"n": 1}, "list": [1, "a"], "url": "u"}]}),
    json!({"actions": [{"headers": {"n": "1"}, "list": "[1, \"a\"]", "url": "u"}]})
)]
#[case::an_order(json!({"tools_order": ["a", 1]}), json!({"tools_order": ["a", "1"]}))]
#[case::as_they_are(
    json!({"processors": [1], "guardrails": {"a": {"b": 1}}}),
    json!({"processors": [1], "guardrails": {"a": {"b": 1}}})
)]
fn inputs_are_kept_as_in_opensearch(#[case] inputs: Value, #[case] kept: Value) {
    assert_eq!(json!(node(&inputs).unwrap().user_inputs), kept);
}

#[rstest]
#[case::nothing(json!({"a": null}), "Unable to parse field [a] in a node object.")]
#[case::a_map_in_a_map(json!({"a": {"b": {"c": 1}}}), "IOException: template content invalid for specified Content-Type.")]
#[case::a_list_of_texts(json!({"a": ["b"]}), "IOException: template content invalid for specified Content-Type.")]
fn some_inputs_are_refused(#[case] inputs: Value, #[case] reason: &str) {
    assert_eq!(node(&inputs).unwrap_err(), Refusal::bad(reason));
}

#[rstest]
#[case::no_node(json!({"nodes": []}), "A workflow must have at least one node.")]
#[case::half_a_node(json!({"nodes": [{"id": "a"}]}), "An node object requires both an id and type field.")]
#[case::another_field(json!({"nodes": [{"id": "a", "type": "b", "x": 1}]}), "Unable to parse field [x] in a node object.")]
#[case::half_an_edge(json!({"edges": [{"source": "a"}]}), "An edge object requires both a source and dest field.")]
#[case::another_field_of_an_edge(json!({"edges": [{"x": "a"}]}), "Unable to parse field [x] in an edge object.")]
fn some_workflows_are_refused(#[case] workflow: Value, #[case] reason: &str) {
    assert_eq!(
        Workflow::parse(&workflow).unwrap_err(),
        Refusal::bad(reason)
    );
}

#[test]
fn a_node_comes_after_those_that_it_takes_from() {
    let nodes = json!([
        {"id": "a", "type": "noop"},
        {"id": "b", "type": "noop", "previous_node_inputs": {"a": "x", "c": "y"}},
        {"id": "c", "type": "noop"},
    ]);
    let workflow =
        json!({"nodes": nodes, "edges": [{"source": "c", "dest": "b"}], "user_params": {"p": 1}});
    let workflow = Workflow::parse(&workflow).unwrap();
    assert_eq!(workflow.before("b").collect::<Vec<_>>(), ["c", "a"]);
    assert_eq!(workflow.before("a").count(), 0);
    let shown = workflow.show();
    assert_eq!(shown["user_params"], json!({"p": "1"}));
    assert_eq!(
        shown["edges"],
        json!([{"source": "c", "dest": "b"}, {"source": "a", "dest": "b"}])
    );
}

#[test]
fn credentials_are_not_shown() {
    let inputs = json!({
        "credential": {"key": "test-token"},
        "model": {"model_id": "m", "credential": {"key": "test-token"}},
        "llm": "no json",
    });
    let node = node(&inputs).unwrap();
    assert_eq!(node.user_inputs["credential"]["key"], "test-token");
    let shown = node.show();
    let left = json!({"model": "{\"model_id\":\"m\"}", "llm": "no json"});
    assert_eq!(shown["user_inputs"], left);
}
