use rstest::rstest;

use super::*;

fn at() -> At<'static> {
    At {
        now: 1,
        node: "n",
        new_id: &|| Ok("new".to_owned()),
    }
}

fn is_known(name: &str) -> bool {
    name == "A" || name == "B"
}

/// Serves `a` and `b`.
fn registry() -> Registry {
    let mut registry = Registry::default();
    let tools = json!({"tools": [{"type": "A", "name": "a"}, {"type": "B", "name": "b"}]});
    let answer = registry.serve(&tools, &is_known, at()).unwrap();
    assert_eq!(answer, json!({"n": {"created": true}}));
    registry
}

fn names(registry: &Registry) -> Vec<&str> {
    registry
        .served
        .iter()
        .map(|(name, _)| name.as_str())
        .collect()
}

#[test]
fn tools_are_served_changed_and_removed() {
    let mut registry = registry();
    let changes = json!({"tools": [{"name": "a", "description": "x"}, {"name": "b"}]});
    let answer = registry.update_served(&changes, at()).unwrap();
    assert_eq!(answer, json!({"n": {"updated": true}}));
    let kept = registry.served.get("a").unwrap();
    assert_eq!(kept.description.as_deref(), Some("x"));
    let answer = registry.remove_served(&json!(["a"]), at()).unwrap();
    assert_eq!(answer, json!({"n": {"removed": true}}));
    assert_eq!(names(&registry), ["b"]);
}

const NONE: &str = "Validation Failed: 1: tools list can not be null;";

#[rstest]
#[case::nothing(json!({}), NONE)]
#[case::no_tools(json!({"tools": []}), NONE)]
#[case::no_type(json!({"tools": [{"name": "x"}]}), "type field required")]
#[case::no_name(json!({"tools": [{"type": "A"}]}), "Validation Failed: 1: tool name can not be null or blank;")]
#[case::a_blank_name(json!({"tools": [{"type": "A", "name": " "}]}), "Validation Failed: 1: tool name can not be null or blank;")]
#[case::another_type(json!({"tools": [{"type": "A", "name": "x"}, {"type": "C", "name": "y"}]}), "Validation Failed: 1: Unrecognized tool in request;")]
#[case::twice(json!({"tools": [{"type": "A", "name": "x"}, {"type": "A", "name": "x"}]}), "Validation Failed: 1: duplicate tool name: x found in the request;")]
#[case::taken(json!({"tools": [{"type": "A", "name": "x"}, {"type": "A", "name": "a"}]}), "Unable to register tool: a tool with the same name already exists.")]
fn no_tool_is_served(#[case] body: Value, #[case] why: &str) {
    let mut registry = registry();
    let refusal = registry.serve(&body, &is_known, at()).unwrap_err();
    assert_eq!((refusal.status, refusal.reason.as_str()), (400, why));
    assert_eq!(names(&registry), ["a", "b"]);
}

#[rstest]
#[case::no_name(json!({"tools": [{"description": "x"}]}), 400, "name field required")]
#[case::none_is_there(json!({"tools": [{"name": "x"}]}), 500, "Failed to update tools as none of them is found in index")]
#[case::one_is_missing(json!({"tools": [{"name": "a", "description": "x"}, {"name": "x"}]}), 500, "Failed to find one or more requested tools in system index")]
#[case::twice(json!({"tools": [{"name": "a"}, {"name": "a"}]}), 400, "Validation Failed: 1: duplicate tool name: a found in the request;")]
fn no_tool_changes(#[case] body: Value, #[case] status: u16, #[case] why: &str) {
    let mut registry = registry();
    let refusal = registry.update_served(&body, at()).unwrap_err();
    assert_eq!((refusal.status, refusal.reason.as_str()), (status, why));
    assert_eq!(registry.served.get("a").unwrap().description, None);
}

#[rstest]
#[case::no_list(json!({}), 400, "the names of the tools must be a list")]
#[case::nothing(json!([]), 400, NONE)]
#[case::none_is_there(json!(["x"]), 500, "Unable to remove tools as no tool in the request found in system index")]
#[case::one_is_missing(json!(["x", "a"]), 500, "Unable to remove tools as these tools: [x] are not found in system index")]
fn no_tool_is_removed(#[case] body: Value, #[case] status: u16, #[case] why: &str) {
    let mut registry = registry();
    let refusal = registry.remove_served(&body, at()).unwrap_err();
    assert_eq!((refusal.status, refusal.reason.as_str()), (status, why));
    assert_eq!(names(&registry), ["a", "b"]);
}
