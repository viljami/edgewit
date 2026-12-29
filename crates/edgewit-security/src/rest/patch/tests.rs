//! JSON Patch with add, replace and remove.

use rstest::rstest;
use serde_json::{Value, json};

use super::{apply, parse};

fn patched(document: Value, patch: &Value) -> Result<Value, String> {
    let mut document = document;
    apply(&mut document, &parse(patch)?)?;
    Ok(document)
}

#[rstest]
#[case::replace_field(json!([{"op": "replace", "path": "/backend_roles", "value": ["x"]}]), json!({"backend_roles": ["x"], "description": "d"}))]
#[case::add_field(json!([{"op": "add", "path": "/hosts", "value": []}]), json!({"backend_roles": ["a"], "description": "d", "hosts": []}))]
#[case::remove_field(json!([{"op": "remove", "path": "/description"}]), json!({"backend_roles": ["a"]}))]
#[case::append(json!([{"op": "add", "path": "/backend_roles/-", "value": "b"}]), json!({"backend_roles": ["a", "b"], "description": "d"}))]
#[case::insert(json!([{"op": "add", "path": "/backend_roles/0", "value": "z"}]), json!({"backend_roles": ["z", "a"], "description": "d"}))]
#[case::remove_item(json!([{"op": "remove", "path": "/backend_roles/0"}]), json!({"backend_roles": [], "description": "d"}))]
#[case::remove_what_is_not_there(json!([{"op": "remove", "path": "/nope"}]), json!({"backend_roles": ["a"], "description": "d"}))]
#[case::in_order(json!([{"op": "add", "path": "/x", "value": 1}, {"op": "remove", "path": "/x"}]), json!({"backend_roles": ["a"], "description": "d"}))]
fn operations_change_the_document(#[case] patch: Value, #[case] expected: Value) {
    let document = json!({"backend_roles": ["a"], "description": "d"});

    assert_eq!(patched(document, &patch), Ok(expected));
}

#[test]
fn escaped_tokens_name_keys_with_slashes_and_tildes() {
    let patch = json!([{"op": "add", "path": "/a~1b~0c", "value": true}]);

    assert_eq!(patched(json!({}), &patch), Ok(json!({"a/b~c": true})));
}

#[rstest]
#[case::not_an_array(json!({"op": "add"}), "Wrong request body")]
#[case::no_operations(json!([]), "Wrong request body")]
#[case::move_unsupported(json!([{"op": "move", "from": "/a", "path": "/b"}]), "Unsupported patch operation: move. Supported are: add,replace,remove")]
#[case::missing_value(json!([{"op": "add", "path": "/a"}]), "Error in JSON patch: missing field \"value\"")]
#[case::relative_path(json!([{"op": "remove", "path": "a"}]), "invalid path [a]")]
#[case::replace_missing(json!([{"op": "replace", "path": "/nope", "value": 1}]), "Error in JSON patch: no such path [/nope]")]
#[case::remove_missing(json!([{"op": "remove", "path": "/x/y"}]), "no such path")]
#[case::index_out_of_range(json!([{"op": "remove", "path": "/list/3"}]), "array index out of range")]
fn bad_patches_are_refused(#[case] patch: Value, #[case] message: &str) {
    let err = patched(json!({"list": [1]}), &patch).expect_err("refused");

    assert!(err.contains(message), "{err}");
}
