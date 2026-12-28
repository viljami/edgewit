use rstest::rstest;
use serde_json::{Value, json};

use super::*;

fn plan_of(workflow: &Value) -> Result<Vec<Planned>, Refusal> {
    plan(&Workflow::parse(workflow).unwrap(), "w", 2)
}

#[test]
fn a_plan_has_the_steps_in_their_order() {
    let planned = plan_of(&json!({"nodes": [
        {"id": "b", "type": "deploy_model", "previous_node_inputs": {"a": "model_id"}},
        {"id": "a", "type": "register_remote_model", "user_inputs": {"name": "m", "connector_id": "c", "node_timeout": "3s"}},
    ]}));
    let planned: Vec<_> = planned
        .unwrap()
        .iter()
        .map(|one| (one.node.id.clone(), one.step.name, one.timeout.as_secs()))
        .collect();
    assert_eq!(
        planned,
        [
            ("a".to_owned(), "register_remote_model", 3),
            ("b".to_owned(), "deploy_model", 15)
        ]
    );
}

#[rstest]
#[case::too_many(
    json!([{"id": "a", "type": "noop"}, {"id": "b", "type": "noop"}, {"id": "c", "type": "noop"}]),
    400,
    "Workflow w has 3 nodes, which exceeds the maximum of 2. Change the setting [plugins.flow_framework.max_workflow_steps] to increase this."
)]
#[case::denied(
    json!([{"id": "a", "type": "delete_index"}]),
    403,
    "The step type [delete_index] for node [a] can not be used in a workflow."
)]
#[case::unknown(json!([{"id": "a", "type": "nix"}]), 501, "Workflow step type [nix] is not implemented.")]
#[case::without_inputs(
    json!([{"id": "a", "type": "create_index"}]),
    400,
    "Invalid workflow, node [a] missing the following required inputs : [index_name, configurations]"
)]
#[case::from_a_step_that_does_not_bring_it(
    json!([{"id": "a", "type": "noop"}, {"id": "b", "type": "deploy_model", "previous_node_inputs": {"a": "model_id"}}]),
    400,
    "Invalid workflow, node [b] missing the following required inputs : [model_id]"
)]
#[case::for_no_time(
    json!([{"id": "a", "type": "noop", "user_inputs": {"node_timeout": "x"}}]),
    400,
    "failed to parse setting [a.user_inputs.node_timeout] with value [x] as a time value: unit is missing or unrecognized"
)]
fn some_cannot_be_carried_out(#[case] nodes: Value, #[case] status: u16, #[case] reason: &str) {
    let workflow = json!({"nodes": nodes});
    assert_eq!(
        plan_of(&workflow).unwrap_err(),
        Refusal::new(status, reason)
    );
    let template = json!({"name": "t", "workflows": {"other": workflow}});
    let template = Template::parse(&template).unwrap();
    assert_eq!(check(&template, "w", 2).unwrap_err().reason, reason);
}
