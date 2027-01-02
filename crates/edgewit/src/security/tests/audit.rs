//! Audit logging (ADR 0076): which events the layer records, with the security plugin's categories and fields, and the
//! audit REST API.

use axum::http::StatusCode;
use edgewit_security::{
    apitoken,
    audit::{AuditConfig, Node},
};
use rstest::rstest;
use serde_json::{Value, json};
use tokio::sync::mpsc;

use super::{
    PASSWORD, as_login, as_user,
    fixture::{Fixture, fixture_with_tokens},
    indices,
};
use crate::security::audit::{Auditor, sink::Record};

mod bulk_items;

/// A server recording audit events into a queue, with `audit_yml` as `audit.yml` when given.
pub(super) fn audited(audit_yml: Option<&str>) -> (Fixture, mpsc::Receiver<Record>) {
    audited_with_tokens(audit_yml, apitoken::Settings::default())
}

/// [`audited`], with API keys under `tokens`.
pub(super) fn audited_with_tokens(
    audit_yml: Option<&str>,
    tokens: apitoken::Settings,
) -> (Fixture, mpsc::Receiver<Record>) {
    let (send, receive) = mpsc::channel(1000);
    let extra: Vec<(&str, String)> = audit_yml
        .map(|config| {
            (
                "audit.yml",
                format!("_meta:\n  type: audit\n  config_version: 2\nconfig:\n{config}"),
            )
        })
        .into_iter()
        .collect();
    let fixture = fixture_with_tokens(
        &extra,
        |config: AuditConfig| {
            let node = Node {
                id: "node-id".into(),
                name: "node-1".into(),
                host_address: "127.0.0.1".into(),
                host_name: "127.0.0.1".into(),
                cluster_name: "edgewit".into(),
            };
            Some(Auditor::new(config, node, Some(send)))
        },
        tokens,
    );
    (fixture, receive)
}

/// The events recorded so far.
pub(super) fn events(receive: &mut mpsc::Receiver<Record>) -> Vec<Value> {
    let mut events = Vec::new();
    while let Ok(record) = receive.try_recv() {
        events.push(record.event.into_value());
    }
    events
}

pub(super) fn categories(events: &[Value]) -> Vec<&str> {
    events
        .iter()
        .map(|event| event["audit_category"].as_str().unwrap_or_default())
        .collect()
}

#[rstest]
#[case::wrong_password(Some(("reader", "wrong-password")), "reader")]
#[case::unknown_user(Some(("nobody", PASSWORD)), "nobody")]
#[case::no_credentials(None, "<NONE>")]
#[tokio::test]
async fn failed_logins_are_recorded(#[case] login: Option<(&str, &str)>, #[case] user: &str) {
    let (fixture, mut receive) = audited(None);
    let mut request = fixture
        .server
        .post("/logs-a/_search?pretty")
        .json(&json!({"size": 1}));
    if let Some((name, password)) = login {
        let (header, value) = as_login(name, password);
        request = request.add_header(header, value);
    }

    request.await.assert_status(StatusCode::UNAUTHORIZED);

    let events = events(&mut receive);
    assert_eq!(categories(&events), ["FAILED_LOGIN"]);
    let event = &events[0];
    assert_eq!(event["audit_request_effective_user"], user);
    assert_eq!(event["audit_request_layer"], "REST");
    assert_eq!(event["audit_request_origin"], "REST");
    assert_eq!(event["audit_rest_request_method"], "POST");
    assert_eq!(event["audit_rest_request_path"], "/logs-a/_search");
    assert_eq!(event["audit_rest_request_params"], json!({"pretty": ""}));
    assert_eq!(event["audit_request_body"], r#"{"size":1}"#);
    assert_eq!(event["audit_request_effective_user_is_admin"], false);
    assert_eq!(event["audit_format_version"], 4);
    assert_eq!(event["audit_node_name"], "node-1");
    assert_eq!(event["audit_cluster_name"], "edgewit");
    assert!(
        event["audit_rest_request_headers"]
            .get("authorization")
            .is_none(),
        "{event}"
    );
}

#[tokio::test]
async fn a_refused_request_is_recorded_with_its_privilege_and_indices() {
    let (fixture, mut receive) = audited(None);
    indices(&fixture.server).await;
    events(&mut receive);
    let (header, value) = as_user("reader");

    fixture
        .server
        .post("/secret/_search")
        .add_header(header, value)
        .json(&json!({"query": {"match_all": {}}}))
        .await
        .assert_status(StatusCode::FORBIDDEN);

    let events = events(&mut receive);
    assert_eq!(categories(&events), ["MISSING_PRIVILEGES"]);
    let event = &events[0];
    assert_eq!(event["audit_request_layer"], "TRANSPORT");
    assert_eq!(event["audit_request_origin"], "REST");
    assert_eq!(event["audit_request_privilege"], "indices:data/read/search");
    assert_eq!(event["audit_transport_request_type"], "SearchRequest");
    assert_eq!(event["audit_trace_indices"], json!(["secret"]));
    assert_eq!(event["audit_trace_resolved_indices"], json!(["secret"]));
    assert_eq!(event["audit_request_effective_user"], "reader");
    assert_eq!(event["audit_request_user_roles"], json!(["logs_reader"]));
    assert_eq!(event["audit_request_auth_method"], "basic");
    assert_eq!(event["audit_request_body"], r#"{"query":{"match_all":{}}}"#);
}

#[tokio::test]
async fn granted_requests_and_logins_are_off_by_default_but_index_events_are_on() {
    let (fixture, mut receive) = audited(None);

    indices(&fixture.server).await;
    let (header, value) = as_user("reader");
    fixture
        .server
        .get("/logs-a/_search")
        .add_header(header, value)
        .await
        .assert_status_ok();

    let events = events(&mut receive);
    assert_eq!(categories(&events), ["INDEX_EVENT", "INDEX_EVENT"]);
    assert_eq!(events[0]["audit_request_privilege"], "indices:admin/create");
    assert_eq!(events[0]["audit_trace_indices"], json!(["logs-a"]));
    assert_eq!(
        events[0]["audit_transport_request_type"],
        "CreateIndexRequest"
    );
    assert_eq!(events[0]["audit_request_effective_user"], "admin");
}

#[tokio::test]
async fn with_every_category_on_a_search_is_authenticated_and_granted() {
    let (fixture, mut receive) = audited(Some("  audit:\n    disabled_categories: [NONE]\n"));
    let (header, value) = as_user("reader");

    fixture
        .server
        .post("/logs-*/_search")
        .add_header(header, value)
        .json(&json!({"size": 0}))
        .await
        .assert_status_ok();

    let events = events(&mut receive);
    assert_eq!(categories(&events), ["AUTHENTICATED", "GRANTED_PRIVILEGES"]);
    assert_eq!(events[0]["audit_request_layer"], "REST");
    assert_eq!(events[0]["audit_request_body"], r#"{"size":0}"#);
    assert_eq!(
        events[1]["audit_request_privilege"],
        "indices:data/read/search"
    );
    assert_eq!(events[1]["audit_trace_indices"], json!(["logs-*"]));
    assert_eq!(events[1]["audit_request_body"], r#"{"size":0}"#);
}

#[tokio::test]
async fn a_refused_bulk_item_is_recorded_on_its_own() {
    let (fixture, mut receive) = audited(None);
    indices(&fixture.server).await;
    events(&mut receive);
    let (header, value) = as_user("writer");
    let body = "{\"index\":{\"_index\":\"logs-a\"}}\n{\"msg\":\"a\"}\n{\"index\":{\"_index\":\"secret\"}}\n{\"msg\":\"b\"}\n";

    fixture
        .server
        .post("/_bulk")
        .add_header(header, value)
        .content_type("application/x-ndjson")
        .text(body)
        .await
        .assert_status_ok();

    let events = events(&mut receive);
    assert_eq!(categories(&events), ["MISSING_PRIVILEGES"]);
    assert_eq!(
        events[0]["audit_request_privilege"],
        "indices:data/write/bulk[s]"
    );
    assert_eq!(
        events[0]["audit_transport_request_type"],
        "BulkShardRequest"
    );
    assert_eq!(events[0]["audit_trace_indices"], json!(["secret"]));
    assert_eq!(events[0]["audit_request_body"], body);
}

#[tokio::test]
async fn a_refused_move_by_a_pipeline_is_recorded() {
    let (fixture, mut receive) = audited(None);
    indices(&fixture.server).await;
    let (header, value) = as_user("admin");
    fixture
        .server
        .put("/_ingest/pipeline/move")
        .add_header(header, value)
        .json(&json!({"processors": [{"set": {"field": "_index", "value": "secret"}}]}))
        .await
        .assert_status_ok();
    events(&mut receive);
    let (header, value) = as_user("writer");

    fixture
        .server
        .put("/logs-a/_doc/1?pipeline=move")
        .add_header(header, value)
        .json(&json!({"msg": "a"}))
        .await
        .assert_status(StatusCode::FORBIDDEN);

    let events = events(&mut receive);
    assert_eq!(categories(&events), ["MISSING_PRIVILEGES"]);
    assert_eq!(events[0]["audit_trace_indices"], json!(["secret"]));
}

#[rstest]
#[case::ignored_user("  audit:\n    ignore_users: [reader]\n")]
#[case::ignored_request("  audit:\n    ignore_requests: ['indices:data/read/*']\n")]
#[case::transport_off("  audit:\n    enable_transport: false\n")]
#[case::audit_off("  enabled: false\n")]
#[tokio::test]
async fn audit_yml_filters_events(#[case] config: &str) {
    let (fixture, mut receive) = audited(Some(config));
    let (header, value) = as_user("reader");

    fixture
        .server
        .get("/secret/_search")
        .add_header(header, value)
        .await
        .assert_status(StatusCode::FORBIDDEN);

    assert_eq!(events(&mut receive), Vec::<Value>::new());
}

#[tokio::test]
async fn the_audit_api_shows_and_changes_the_configuration() {
    let (fixture, mut receive) = audited(None);
    let (header, value) = as_user("admin");

    let shown: Value = fixture
        .server
        .get("/_plugins/_security/api/audit")
        .add_header(header.clone(), value.clone())
        .await
        .json();
    assert_eq!(shown["_readonly"], json!([]));
    assert_eq!(
        shown["config"]["audit"]["ignore_users"],
        json!(["kibanaserver"])
    );

    let mut config = shown["config"].clone();
    config["audit"]["disabled_categories"] = json!(["FAILED_LOGIN"]);
    let changed = fixture
        .server
        .put("/_plugins/_security/api/audit/config")
        .add_header(header.clone(), value.clone())
        .json(&config)
        .await;
    changed.assert_status_ok();
    assert_eq!(
        changed.json::<Value>(),
        json!({"status": "OK", "message": "'config' updated."})
    );
    events(&mut receive);

    let (bad, password) = as_login("reader", "wrong-password");
    fixture
        .server
        .get("/")
        .add_header(bad, password)
        .await
        .assert_status(StatusCode::UNAUTHORIZED);
    assert_eq!(events(&mut receive), Vec::<Value>::new());

    let patched = fixture
        .server
        .patch("/_plugins/_security/api/audit")
        .add_header(header.clone(), value.clone())
        .json(&json!([{"op": "replace", "path": "/config/enabled", "value": false}]))
        .await;
    patched.assert_status_ok();
    let shown: Value = fixture
        .server
        .get("/_plugins/_security/api/audit")
        .add_header(header, value)
        .await
        .json();
    assert_eq!(shown["config"]["enabled"], false);
    assert_eq!(
        shown["config"]["audit"]["disabled_categories"],
        json!(["FAILED_LOGIN"])
    );
}

#[tokio::test]
async fn the_audit_api_needs_rest_api_access_and_records_the_refusal() {
    let (fixture, mut receive) = audited(None);
    let (header, value) = as_user("reader");

    let refused = fixture
        .server
        .get("/_plugins/_security/api/audit")
        .add_header(header, value)
        .await;

    refused.assert_status(StatusCode::FORBIDDEN);
    let events = events(&mut receive);
    assert_eq!(categories(&events), ["MISSING_PRIVILEGES"]);
    assert_eq!(events[0]["audit_request_layer"], "REST");
    assert_eq!(
        events[0]["audit_request_privilege"],
        "No permission to access REST API: User reader with Security roles [logs_reader] does not have any role privileged for admin access"
    );
}

#[rstest]
#[case::post("POST", "/_plugins/_security/api/audit", 501)]
#[case::delete("DELETE", "/_plugins/_security/api/audit", 501)]
#[case::put_without_config("PUT", "/_plugins/_security/api/audit", 400)]
#[tokio::test]
async fn the_audit_api_answers_other_methods_as_the_plugin(
    #[case] method: &str,
    #[case] path: &str,
    #[case] status: u16,
) {
    let (fixture, _receive) = audited(None);
    let (header, value) = as_user("admin");
    let method = axum::http::Method::from_bytes(method.as_bytes()).expect("method");

    let response = fixture
        .server
        .method(method, path)
        .add_header(header, value)
        .json(&json!({}))
        .await;

    assert_eq!(response.status_code().as_u16(), status);
}
