use rstest::rstest;
use serde_json::json;

use super::{Event, Node, Request, body_text};
use crate::audit::{Category, Origin, Rules, config::from_value};

fn node() -> Node {
    Node {
        id: "node-id".into(),
        name: "node-1".into(),
        host_address: "10.0.0.1".into(),
        host_name: "10.0.0.1".into(),
        cluster_name: "edgewit".into(),
    }
}

fn request(body: Option<&[u8]>) -> Request<'_> {
    Request {
        method: "POST",
        path: "/logs/_search",
        params: vec![("pretty".into(), "true".into())],
        headers: vec![
            ("authorization".into(), "Basic dGVzdDp0ZXN0".into()),
            ("user-agent".into(), "curl/8".into()),
            ("x-tag".into(), "a".into()),
            ("x-tag".into(), "b".into()),
        ],
        remote: Some("192.0.2.7".into()),
        body,
    }
}

#[test]
fn rest_event_has_the_plugins_fields() {
    let rules = Rules::new(from_value(json!({})).unwrap());
    let mut event = Event::new(
        Category::FailedLogin,
        Some(Origin::Rest),
        Some(Origin::Rest),
        &node(),
        "2026-12-21T06:10:12.123+00:00".into(),
    );
    event.add_rest_request(&request(Some(br#"{ "query": {"match_all": {}} }"#)), &rules);
    event.set("audit_request_effective_user", "alice");
    assert_eq!(
        event.into_value(),
        json!({
            "audit_format_version": 4,
            "audit_category": "FAILED_LOGIN",
            "@timestamp": "2026-12-21T06:10:12.123+00:00",
            "audit_node_id": "node-id",
            "audit_node_name": "node-1",
            "audit_node_host_address": "10.0.0.1",
            "audit_node_host_name": "10.0.0.1",
            "audit_cluster_name": "edgewit",
            "audit_request_origin": "REST",
            "audit_request_layer": "REST",
            "audit_request_remote_address": "192.0.2.7",
            "audit_rest_request_path": "/logs/_search",
            "audit_rest_request_method": "POST",
            "audit_rest_request_params": {"pretty": "true"},
            "audit_rest_request_headers": {"user-agent": ["curl/8"], "x-tag": ["a", "b"]},
            "audit_request_user_agent": "curl/8",
            "audit_request_body": r#"{"query":{"match_all":{}}}"#,
            "audit_request_effective_user": "alice",
        })
    );
}

#[test]
fn transport_event_names_privilege_indices_and_user() {
    let rules = Rules::new(from_value(json!({})).unwrap());
    let mut event = Event::new(
        Category::MissingPrivileges,
        Some(Origin::Rest),
        Some(Origin::Transport),
        &node(),
        "t".into(),
    );
    event.add_transport_request(&request(Some(b"{}")), &rules);
    event.add_user("alice", &["b".to_owned(), "a".to_owned()], "basic");
    event.add_privilege("indices:data/read/search", Some("SearchRequest"));
    event.add_indices(&["logs-*".to_owned()], &["logs-1".to_owned()], &rules);
    let value = event.into_value();
    assert_eq!(value["audit_request_layer"], "TRANSPORT");
    assert_eq!(value["audit_request_privilege"], "indices:data/read/search");
    assert_eq!(value["audit_transport_request_type"], "SearchRequest");
    assert_eq!(value["audit_trace_indices"], json!(["logs-*"]));
    assert_eq!(value["audit_trace_resolved_indices"], json!(["logs-1"]));
    assert_eq!(value["audit_request_user_roles"], json!(["a", "b"]));
    assert_eq!(value["audit_request_auth_method"], "basic");
    assert_eq!(value.get("audit_rest_request_path"), None);
}

#[test]
fn body_is_left_out_without_log_request_body() {
    let rules = Rules::new(from_value(json!({"audit": {"log_request_body": false}})).unwrap());
    let mut event = Event::new(
        Category::FailedLogin,
        Some(Origin::Rest),
        Some(Origin::Rest),
        &node(),
        "t".into(),
    );
    event.add_rest_request(&request(Some(b"{}")), &rules);
    assert_eq!(event.get("audit_request_body"), None);
}

#[test]
fn passwords_on_user_endpoints_are_hidden() {
    assert_eq!(
        body_text(
            "/_plugins/_security/api/internalusers/bob",
            br#"{"password": "changeme"}"#
        ),
        "__SENSITIVE__"
    );
    assert_eq!(
        body_text(
            "/_opendistro/_security/api/account",
            br#"{"current_password": "x"}"#
        ),
        "__SENSITIVE__"
    );
    assert_eq!(
        body_text(
            "/_plugins/_security/api/roles/r",
            br#"{"description": "password"}"#
        ),
        r#"{"description":"password"}"#
    );
}

#[test]
fn ndjson_body_is_kept_as_text() {
    let body = b"{\"index\":{}}\n{\"a\":1}\n";
    assert_eq!(body_text("/_bulk", body), "{\"index\":{}}\n{\"a\":1}\n");
}

/// Edgewit hides the login of a remote reindex, which the plugin writes into its log.
#[test]
fn a_remote_reindex_is_shown_without_its_login() {
    let body = json!({"source": {"index": "a", "remote": {"host": "http://h:9200", "username": "u",
        "password": "changeme", "headers": {"x-token": "test-token"}}}, "dest": {"index": "b"}});
    let shown = body_text("/_reindex", body.to_string().as_bytes());
    assert!(shown.contains(r#""username":"u""#), "{shown}");
    assert!(
        !shown.contains("changeme") && !shown.contains("test-token"),
        "{shown}"
    );
    let cut = r#"{"source":{"remote":{"password":"changeme""#;
    assert_eq!(body_text("/_reindex", cut.as_bytes()), "__SENSITIVE__");
}

#[rstest]
#[case::its_own(Some("{\"a\":1}"), Some("{\"a\":1}"))]
#[case::none_for_a_delete(None, None)]
fn an_item_shows_its_own_body(#[case] own: Option<&str>, #[case] shown: Option<&str>) {
    let mut event = Event::new(
        Category::GrantedPrivileges,
        Some(Origin::Rest),
        Some(Origin::Transport),
        &node(),
        "2026-12-21T06:10:12.123+00:00".into(),
    );
    event.set("audit_request_body", "the whole bulk");

    event.set_body(own.map(str::to_owned));

    assert_eq!(
        event.into_value().get("audit_request_body").cloned(),
        shown.map(serde_json::Value::from)
    );
}
