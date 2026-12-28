use rstest::rstest;

use super::*;

fn template() -> Template {
    let body = json!({
        "name": " n ", "description": "d", "use_case": "U", "ui_metadata": {"a": 1},
        "version": {"template": "1.0.0", "compatibility": ["2.12.0", "3.0.0-rc1"]},
        "workflows": {"provision": {"nodes": [{"id": "a", "type": "noop"}]}},
        // What the API shows can be sent back.
        "created_time": 5, "last_updated_time": 5, "last_provisioned_time": 5, "user": {},
    });
    Template::parse(&body).unwrap()
}

#[test]
fn a_template_is_shown_as_it_is() {
    let mut template = template();
    template.last_provisioned_time = Some(7);
    let node = json!({"id": "a", "type": "noop", "previous_node_inputs": {}, "user_inputs": {}});
    let shown = json!({
        "name": "n", "description": "d", "use_case": "U", "ui_metadata": {"a": 1},
        "version": {"template": "1.0.0", "compatibility": ["2.12.0", "3.0.0-rc1"]},
        "workflows": {"provision": {"user_params": {}, "nodes": [node], "edges": []}},
        "created_time": 0, "last_updated_time": 0, "last_provisioned_time": 7,
    });
    assert_eq!(template.show(), shown);
    let small = Template::parse(&json!({"name": "n", "ui_metadata": {}}))
        .unwrap()
        .show();
    let names: Vec<&String> = small.as_object().unwrap().keys().collect();
    let kept = [
        "created_time",
        "description",
        "last_updated_time",
        "name",
        "use_case",
        "workflows",
    ];
    assert_eq!(names, kept);
}

#[rstest]
#[case::no_name(json!({}), "A template object requires a name.")]
#[case::no_object(json!([]), "IOException: template content invalid for specified Content-Type.")]
#[case::another_field(json!({"name": "n", "x": 1}), "Unable to parse field [x] in a template object.")]
#[case::two_numbers(json!({"name": "n", "version": {"template": "1.0"}}), "IOException: template content invalid for specified Content-Type.")]
#[case::no_numbers(json!({"name": "n", "version": {"compatibility": ["a.b.c"]}}), "IOException: template content invalid for specified Content-Type.")]
#[case::another_version(json!({"name": "n", "version": {"x": "1.0.0"}}), "Unable to parse field [version] in a version object.")]
fn some_templates_are_refused(#[case] body: Value, #[case] reason: &str) {
    assert_eq!(Template::parse(&body).unwrap_err(), Refusal::bad(reason));
}

#[test]
fn single_fields_can_change() {
    let body = json!({"name": " ", "description": "new", "version": {"template": "2.0.0"}});
    let changed = template().changed(&body).unwrap();
    assert_eq!(
        (changed.name.as_str(), changed.description.as_str()),
        ("n", "new")
    );
    let version = json!({"template": "2.0.0", "compatibility": ["2.12.0", "3.0.0-rc1"]});
    assert_eq!(json!(changed.version), version);
    let other = json!({"version": {"compatibility": ["3.1.0"]}});
    let version = json!({"template": "1.0.0", "compatibility": ["3.1.0"]});
    assert_eq!(json!(template().changed(&other).unwrap().version), version);
    let refusal = template().changed(&json!({"workflows": {}})).unwrap_err();
    let reason = "You can not update the field [workflows] without updating the whole template.";
    assert_eq!(refusal, Refusal::bad(reason));
}
