//! The texts are those OpenSearch 3.10.1 answers.

use rstest::rstest;
use serde_json::{Value, json};

use super::*;

fn current() -> NodesDn {
    let entry = |names: &[&str]| Entry {
        nodes_dn: names.iter().map(|&name| name.to_owned()).collect(),
    };
    [
        ("a".to_owned(), entry(&["CN=a", "CN=*.x.com"])),
        ("b".to_owned(), entry(&[])),
    ]
    .into()
}

fn message(status: u16, name: &str, message: &str) -> (u16, Value) {
    (status, json!({"status": name, "message": message}))
}

fn answer(reply: Reply) -> (u16, Value) {
    (reply.status, reply.body)
}

#[test]
fn the_entries_are_shown() {
    let (current, fixed) = (current(), ["CN=node".to_owned()]);
    let (a, b) = (
        json!({"nodes_dn": ["CN=a", "CN=*.x.com"]}),
        json!({"nodes_dn": []}),
    );
    let own = json!({"nodes_dn": ["CN=node"]});
    let all = json!({"a": a, "b": b});
    assert_eq!(answer(get(&current, None, None)), (200, all));
    let all = json!({"a": a, "b": b, FIXED: own});
    assert_eq!(answer(get(&current, None, Some(&fixed))), (200, all));
    assert_eq!(
        answer(get(&current, Some("a"), None)),
        (200, json!({"a": a}))
    );
    let one = json!({"a": a, FIXED: own});
    assert_eq!(answer(get(&current, Some("a"), Some(&fixed))), (200, one));
    for name in ["zz", FIXED] {
        let missing = message(404, "NOT_FOUND", &format!("nodesdn '{name}' not found."));
        assert_eq!(answer(get(&current, Some(name), Some(&fixed))), missing);
    }
}

#[test]
fn an_entry_is_created_replaced_and_deleted() {
    let current = current();
    let (next, reply) = put(&current, "c", &json!({"nodes_dn": ["q", 1, true]})).unwrap();
    assert_eq!(answer(reply), message(201, "CREATED", "'c' created."));
    assert_eq!(next["c"].nodes_dn, ["q", "1", "true"]);
    assert_eq!(next.len(), 3);
    let (next, reply) = put(&next, "c", &json!({"nodes_dn": []})).unwrap();
    assert_eq!(answer(reply), message(200, "OK", "'c' updated."));
    assert_eq!(next["c"], Entry::default());
    let (next, reply) = delete(&next, "c").unwrap();
    assert_eq!(answer(reply), message(200, "OK", "'c' deleted."));
    assert_eq!(next, current);
    let missing = message(404, "NOT_FOUND", "nodesdn 'c' not found.");
    assert_eq!(answer(delete(&next, "c").unwrap_err()), missing);
}

#[test]
fn the_names_of_the_configuration_stay() {
    let (current, body) = (current(), json!({"nodes_dn": ["CN=a"]}));
    let add = json!([{"op": "add", "path": format!("/{FIXED}"), "value": body}]);
    for refused in [
        put(&current, FIXED, &body),
        delete(&current, FIXED),
        patch(&current, None, &add),
    ] {
        let expected = format!("Resource '{FIXED}' is read-only.");
        assert_eq!(
            answer(refused.unwrap_err()),
            message(403, "FORBIDDEN", &expected)
        );
    }
}

#[rstest]
#[case(json!({}), json!({"reason": "Request body required for this action."}))]
#[case(json!(null), json!({"reason": "Could not parse content of request."}))]
#[case(json!({"nodes_dn": "CN=a"}), json!({"reason": "Wrong datatype", "nodes_dn": "Array expected"}))]
#[case(json!({"nodes_dn": null}), json!({"reason": "Wrong datatype", "nodes_dn": "Array expected"}))]
#[case(
    json!({"nodes_dn": ["CN=a", null]}),
    json!({"reason": "`null` or blank values are not allowed as json array elements"})
)]
#[case(
    json!({"nodes_dn": [" "]}),
    json!({"reason": "`null` or blank values are not allowed as json array elements"})
)]
#[case(json!({"nodes_dn": [["x"]]}), json!({"reason": "Could not parse content of request."}))]
#[case(
    json!({"nodes_dn": ["x"], "z": 1, "y": 2}),
    json!({"reason": "Invalid configuration", "invalid_keys": {"keys": "y,z"}})
)]
#[case(
    json!({"z": 1}),
    json!({
        "reason": "Invalid configuration",
        "invalid_keys": {"keys": "z"},
        "missing_mandatory_keys": {"keys": "nodes_dn"},
    })
)]
fn a_wrong_entry_is_refused(#[case] body: Value, #[case] mut expected: Value) {
    expected["status"] = "error".into();
    let refused = put(&current(), "c", &body).unwrap_err();
    assert_eq!(answer(refused), (400, expected.clone()));
    let add = json!([{"op": "add", "path": "/c", "value": body}]);
    let refused = patch(&current(), None, &add).unwrap_err();
    assert_eq!(answer(refused), (400, expected));
}

#[test]
fn a_patch_changes_one_entry_or_several() {
    let current = current();
    let one = json!([{"op": "add", "path": "/nodes_dn/-", "value": "m"}]);
    let (next, reply) = patch(&current, Some("a"), &one).unwrap();
    assert_eq!(answer(reply), message(200, "OK", "'a' updated."));
    assert_eq!(next["a"].nodes_dn, ["CN=a", "CN=*.x.com", "m"]);
    assert_eq!(next["b"], current["b"]);
    let several = json!([
        {"op": "remove", "path": "/a"},
        {"op": "add", "path": "/d", "value": {"nodes_dn": ["CN=d"]}},
    ]);
    let (next, reply) = patch(&current, None, &several).unwrap();
    assert_eq!(answer(reply), message(200, "OK", "Resource updated."));
    let names: Vec<&String> = next.keys().collect();
    assert_eq!(names, ["b", "d"]);
    assert_eq!(next["d"].nodes_dn, ["CN=d"]);
}

/// `nodes_dn.yml` may hold an entry that the API would refuse to change.
#[test]
fn a_patch_leaves_a_read_only_entry_as_it_is() {
    let mut current = current();
    current.insert(FIXED.to_owned(), current["b"].clone());
    let remove = json!([{"op": "remove", "path": "/a"}]);
    let (next, _) = patch(&current, None, &remove).unwrap();
    let names: Vec<&String> = next.keys().collect();
    assert_eq!(names, [FIXED, "b"]);
}

#[rstest]
#[case(None, json!({}), message(400, "BAD_REQUEST", "Wrong request body"))]
#[case(None, json!([]), message(400, "BAD_REQUEST", "Wrong request body"))]
#[case(None, json!([{"op": "replace", "path": "", "value": 1}]), message(400, "BAD_REQUEST", "Wrong request body"))]
#[case(
    None,
    json!([{"op": "add", "path": "/b", "value": {"nodes_dn": []}}]),
    message(200, "OK", "No updates required")
)]
#[case(
    Some("zz"),
    json!([{"op": "add", "path": "/nodes_dn", "value": ["n"]}]),
    message(404, "NOT_FOUND", "nodesdn 'zz' not found.")
)]
#[case(
    Some("a"),
    json!([{"op": "remove", "path": "/nodes_dn"}]),
    (400, json!({"status": "error", "reason": "Request body required for this action."}))
)]
#[case(
    Some("a"),
    json!([{"op": "add", "path": "/k", "value": 1}]),
    (400, json!({"status": "error", "reason": "Invalid configuration", "invalid_keys": {"keys": "k"}}))
)]
fn a_patch_without_a_result_is_refused(
    #[case] name: Option<&str>,
    #[case] body: Value,
    #[case] expected: (u16, Value),
) {
    assert_eq!(
        answer(patch(&current(), name, &body).unwrap_err()),
        expected
    );
}
