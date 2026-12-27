//! `api/allowlist`. The texts are those OpenSearch 3.10.1 answers, but where a comment says otherwise.

use rstest::rstest;
use serde_json::{Value, json};

use super::{get, patch, put};
use crate::allowlist::{Allowlist, from_value};

fn current() -> Allowlist {
    from_value(json!({"enabled": false, "requests": {"/_cat/nodes": ["GET"]}})).expect("a list")
}

#[rstest]
#[case::both(
    json!({"enabled": true, "requests": {"/a": ["GET", "PUT"]}}),
    json!({"enabled": true, "requests": {"/a": ["GET", "PUT"]}})
)]
#[case::only_on(json!({"enabled": true}), json!({"enabled": true, "requests": {}}))]
#[case::only_requests(
    json!({"requests": {"/a": []}}),
    json!({"enabled": false, "requests": {"/a": []}})
)]
#[case::on_as_a_text(json!({"enabled": "True"}), json!({"enabled": true, "requests": {}}))]
#[case::off_as_a_text(json!({"enabled": "false"}), json!({"enabled": false, "requests": {}}))]
fn a_put_replaces_everything(#[case] body: Value, #[case] expected: Value) {
    let (list, reply) = put(&current(), &body).expect("a change");
    assert_eq!(get(&list).body, json!({"config": expected}));
    let told = json!({"status": "OK", "message": "'config' updated."});
    assert_eq!((reply.status, reply.body), (200, told));
}

#[rstest]
#[case::nothing(json!({}), json!({"reason": "Request body required for this action."}))]
#[case::no_object(json!([1]), json!({"reason": "Could not parse content of request."}))]
#[case::unknown(
    json!({"enabled": false, "foo": 1}),
    json!({"reason": "Invalid configuration", "invalid_keys": {"keys": "foo"}})
)]
#[case::a_number(
    json!({"enabled": 1}),
    json!({"reason": "Wrong datatype", "enabled": "Boolean expected"})
)]
#[case::another_text(
    json!({"enabled": "on"}),
    json!({"reason": "Wrong datatype", "enabled": "Boolean expected"})
)]
#[case::a_list(
    json!({"requests": []}),
    json!({"reason": "Wrong datatype", "requests": "Object expected"})
)]
#[case::no_method(
    json!({"requests": {"/a": [null]}}),
    json!({"reason": "`null` or blank values are not allowed as json array elements"})
)]
#[case::a_blank_method(
    json!({"requests": {"/a": ["GET", " "]}}),
    json!({"reason": "`null` or blank values are not allowed as json array elements"})
)]
// A 500 in OpenSearch.
#[case::small_letters(
    json!({"requests": {"/a": ["get"]}}),
    json!({"reason": "Could not parse content of request."})
)]
fn a_wrong_put_is_refused(#[case] body: Value, #[case] mut expected: Value) {
    expected["status"] = "error".into();
    let refused = put(&current(), &body).expect_err("refused");
    assert_eq!((refused.status, refused.body), (400, expected));
}

#[test]
fn a_patch_changes_a_part() {
    let body = json!([
        {"op": "add", "path": "/config/requests/~1_cat~1indices", "value": ["GET"]},
        // OpenSearch does not find a field that is `false`.
        {"op": "replace", "path": "/config/enabled", "value": true},
    ]);
    let (list, reply) = patch(&current(), &body).expect("a change");
    let requests = json!({"/_cat/nodes": ["GET"], "/_cat/indices": ["GET"]});
    let expected = json!({"config": {"enabled": true, "requests": requests}});
    assert_eq!(get(&list).body, expected);
    let told = json!({"status": "OK", "message": "Resource updated."});
    assert_eq!((reply.status, reply.body), (200, told));
}

#[rstest]
#[case::no_list(json!({}), 400, "Wrong request body")]
#[case::empty(json!([]), 400, "Wrong request body")]
#[case::the_same(
    json!([{"op": "add", "path": "/config/enabled", "value": false}]), 200, "No updates required"
)]
#[case::nowhere(
    json!([{"op": "remove", "path": "/other"}]), 400, "Error in JSON patch: no such path [/other]"
)]
// OpenSearch then has no allowlist.
#[case::all(json!([{"op": "remove", "path": "/config"}]), 400, "Wrong request body")]
fn a_patch_may_change_nothing(#[case] body: Value, #[case] status: u16, #[case] message: &str) {
    let refused = patch(&current(), &body).expect_err("no change");
    assert_eq!(refused.status, status);
    assert_eq!(refused.body["message"], message);
}

#[rstest]
#[case::a_wrong_value(
    json!([{"op": "replace", "path": "/config/enabled", "value": 3}]),
    json!({"status": "error", "reason": "Wrong datatype", "enabled": "Boolean expected"})
)]
// OpenSearch keeps a second list that has no effect.
#[case::another_list(
    json!([{"op": "add", "path": "/other", "value": {"enabled": true}}]),
    json!({"status": "error", "reason": "Invalid configuration", "invalid_keys": {"keys": "other"}})
)]
fn a_patched_list_is_checked(#[case] body: Value, #[case] expected: Value) {
    let refused = patch(&current(), &body).expect_err("refused");
    assert_eq!((refused.status, refused.body), (400, expected));
}
