use rstest::rstest;
use serde_json::{Value, json};

use super::*;
use crate::check::plan;

fn workflow(nodes: &Value) -> Workflow {
    Workflow::parse(&json!({"nodes": nodes})).unwrap()
}

fn index(id: &str, configurations: &str) -> Value {
    json!({"id": id, "type": "create_index", "user_inputs": {"index_name": id, "configurations": configurations}})
}

fn group(name: &str) -> Value {
    json!({"id": "g", "type": "register_model_group", "user_inputs": {"name": name}})
}

fn tool(kind: &str) -> Value {
    json!({"id": "t", "type": "create_tool", "user_inputs": {"type": kind}})
}

fn made(old: &Value, new: &Value) -> Result<Again, Refusal> {
    let resources = [Resource {
        workflow_step_name: "create_index".to_owned(),
        workflow_step_id: "a".to_owned(),
        resource_type: "index_name".to_owned(),
        resource_id: "a".to_owned(),
    }];
    let planned = plan(&workflow(new), "w", 9).unwrap();
    again(planned, &workflow(old), &resources)
}

#[rstest]
#[case::a_new_node(json!([index("a", "{}")]), json!([index("a", "{}"), index("b", "{}")]), &["create_index"], true)]
#[case::a_changed_node(json!([index("a", "{}")]), json!([index("a", "{ }")]), &["update_index"], false)]
#[case::tools_come_again(json!([tool("x"), group("g")]), json!([tool("x"), group("g"), index("b", "")]), &["create_tool", "create_index"], false)]
#[case::a_changed_tool(json!([tool("x")]), json!([tool("y")]), &["create_tool"], false)]
fn only_what_is_new_is_done(
    #[case] old: Value,
    #[case] new: Value,
    #[case] steps: &[&str],
    #[case] is_kept: bool,
) {
    let again = made(&old, &new).unwrap();
    let names: Vec<&str> = again.planned.iter().map(|one| one.step.name).collect();
    assert_eq!(names, steps);
    let kept = again.kept.get("a").map(|outputs| json!(outputs));
    assert_eq!(kept, is_kept.then(|| json!({"index_name": "a"})));
}

#[rstest]
#[case::a_node_is_gone(json!([index("a", ""), index("b", "")]), json!([index("a", "")]), "Workflow Step deletion is not supported when reprovisioning a template.")]
#[case::it_cannot_change(json!([group("a")]), json!([group("b")]), "Workflow Step g does not support updates when reprovisioning.")]
#[case::nothing_changed(json!([tool("a")]), json!([tool("a")]), "Template does not contain any modifications")]
fn some_changes_are_refused(#[case] old: Value, #[case] new: Value, #[case] reason: &str) {
    assert_eq!(made(&old, &new).unwrap_err(), Refusal::bad(reason));
}
