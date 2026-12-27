//! `api/securityconfig`. The texts are those OpenSearch 3.10.1 answers, but where a comment says otherwise.

use rstest::rstest;
use serde_json::{Map, Value, json};

use super::{Changed, Current, patch, put};
use crate::{authc::Given, rest::Reply};

/// What `change` makes of a configuration with a token's key and one section that Edgewit does not read.
fn changed(change: fn(Current<'_>, &Value) -> Changed, body: &Value) -> Result<Value, Reply> {
    let section = |key: &str| {
        json!({
            "http": {"anonymous_auth_enabled": false},
            "authc": {"id": {"order": 1, "signing_key": key}},
            "do_not_fail_on_forbidden": false,
        })
    };
    let given: Map<String, Value> = section("changeme").as_object().expect("sections").clone();
    let mut shown = section("**********");
    shown["kibana"] = json!({"index": ".kibana", "default_tenant": ""});
    shown["api_tokens"] = json!({"enabled": false});
    shown["hosts_resolver_mode"] = "ip-only".into();
    let given = Given(given);
    let current = Current {
        shown: &shown,
        given: &given,
    };
    let (next, reply) = change(current, body)?;
    assert_eq!((reply.status, &reply.body["status"]), (200, &json!("OK")));
    Ok(json!({"next": next, "message": reply.body["message"]}))
}

#[test]
fn a_put_replaces_everything_that_is_read() {
    let body = json!({"dynamic": {
        "authc": {"id": {"order": 2, "signing_key": "**********"}},
        "kibana": {"index": ".kibana"},
        "hosts_resolver_mode": "ip-only",
    }});
    let expected = json!({
        "next": {"authc": {"id": {"order": 2, "signing_key": "changeme"}}},
        "message": "'config' updated.",
    });
    assert_eq!(changed(put, &body), Ok(expected));
}

#[test]
fn every_section_that_is_read_is_taken() {
    let sections = json!({
        "http": {}, "authc": {}, "authz": {}, "disable_rest_auth": false, "do_not_fail_on_forbidden": true,
        "do_not_fail_on_forbidden_empty": true, "on_behalf_of": {},
    });
    let taken = changed(put, &json!({"dynamic": sections})).expect("a change");
    assert_eq!(taken["next"], sections);
}

#[test]
fn a_patch_changes_what_it_names() {
    let body = json!([
        {"op": "replace", "path": "/config/dynamic/do_not_fail_on_forbidden", "value": true},
        {"op": "remove", "path": "/config/dynamic/http"},
    ]);
    let expected = json!({
        "next": {
            "authc": {"id": {"order": 1, "signing_key": "changeme"}},
            "do_not_fail_on_forbidden": true,
        },
        "message": "Resource updated.",
    });
    assert_eq!(changed(patch, &body), Ok(expected));
}

#[rstest]
#[case::nothing(json!({}), json!({"reason": "Request body required for this action."}))]
#[case::unknown(
    json!({"foo": 1}),
    json!({"reason": "Invalid configuration", "invalid_keys": {"keys": "foo"}})
)]
#[case::a_number(
    json!({"dynamic": 3}),
    json!({"reason": "Wrong datatype", "dynamic": "Object expected"})
)]
#[case::a_text(json!("x"), json!({"reason": "Could not parse content of request."}))]
// The others are Edgewit's own.
#[case::the_dashboards_settings(
    json!({"dynamic": {"kibana": {"default_tenant": "x"}}}),
    json!({"reason": "kibana cannot be changed here: change it with PUT _plugins/_security/api/tenancy/config, or as security.dashboards.* in Edgewit's configuration"})
)]
#[case::the_api_keys(
    json!({"dynamic": {"api_tokens": {"enabled": true}}}),
    json!({"reason": "api_tokens cannot be changed here: change it as security.api_tokens.* in Edgewit's configuration"})
)]
#[case::one_that_is_not_read(
    json!({"dynamic": {"hosts_resolver_mode": "other"}}),
    json!({"reason": "hosts_resolver_mode cannot be changed here: Edgewit does not read it"})
)]
#[case::one_that_does_not_exist(
    json!({"dynamic": {"foo": null}}),
    json!({"reason": "foo cannot be changed here: Edgewit does not read it"})
)]
#[case::a_secret_that_is_not_there(
    json!({"dynamic": {"authc": {"new": {"signing_key": "**********"}}}}),
    json!({"reason": "authc.new.signing_key is hidden, and there is no secret in that place to keep: send the secret itself"})
)]
fn content_is_checked(#[case] body: Value, #[case] mut why: Value) {
    why["status"] = "error".into();
    let reply = changed(put, &body).expect_err("a refusal");
    assert_eq!((reply.status, reply.body), (400, why));
}

#[rstest]
#[case::nothing(json!([]), 400, json!({"status": "BAD_REQUEST", "message": "Wrong request body"}))]
#[case::the_same(
    json!([{"op": "replace", "path": "/config/dynamic/http/anonymous_auth_enabled", "value": false}]),
    200,
    json!({"status": "OK", "message": "No updates required"})
)]
#[case::beside_it(
    json!([{"op": "add", "path": "/foo", "value": 1}]),
    400,
    json!({"status": "error", "reason": "Invalid configuration", "invalid_keys": {"keys": "foo"}})
)]
#[case::nowhere(
    json!([{"op": "remove", "path": "/config/dynamic/foo"}]),
    400,
    json!({"status": "BAD_REQUEST", "message": "Error in JSON patch: no such path [/config/dynamic/foo]"})
)]
#[case::all_of_it(
    json!([{"op": "remove", "path": "/config"}]),
    400,
    json!({"status": "error", "reason": "Request body required for this action."})
)]
fn a_patch_is_checked(#[case] body: Value, #[case] status: u16, #[case] expected: Value) {
    let reply = changed(patch, &body).expect_err("a refusal");
    assert_eq!((reply.status, reply.body), (status, expected));
}
