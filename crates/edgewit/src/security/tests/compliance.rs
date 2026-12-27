//! Compliance audit logging (ADR 0076): `COMPLIANCE_DOC_WRITE` for the documents written in watched indices and
//! `COMPLIANCE_DOC_READ` for the watched fields of the documents read, with the plugin's fields.

use axum_test::TestServer;
use rstest::rstest;
use serde_json::{Value, json};

use super::{
    as_user,
    audit::{audited, categories, events},
    indices,
};

/// The `compliance` block of `audit.yml`, indented as its `config` holds it.
pub(super) fn compliance(lines: &[&str]) -> String {
    let mut text = String::from("  compliance:\n");
    for line in lines {
        text.push_str("    ");
        text.push_str(line);
        text.push('\n');
    }
    text
}

pub(super) async fn send(
    server: &TestServer,
    user: &str,
    method: &str,
    path: &str,
    body: Option<Value>,
) -> Value {
    let (name, value) = as_user(user);
    let request = match method {
        "PUT" => server.put(path),
        "POST" => server.post(path),
        "DELETE" => server.delete(path),
        "PATCH" => server.patch(path),
        _ => server.get(path),
    };
    let request = request.add_header(name, value);
    let response = match body {
        Some(body) => request.json(&body).await,
        None => request.await,
    };
    response.assert_status_success();
    response.json()
}

/// The recorded events of `category`.
pub(super) fn of(events: &[Value], category: &str) -> Vec<Value> {
    events
        .iter()
        .filter(|event| event["audit_category"] == category)
        .cloned()
        .collect()
}

pub(super) fn field<'a>(events: &'a [Value], key: &str) -> Vec<&'a Value> {
    events.iter().map(|event| &event[key]).collect()
}

#[tokio::test]
async fn writes_to_watched_indices_are_recorded_with_their_source() {
    let (fixture, mut receive) = audited(Some(&compliance(&["write_watched_indices: ['logs-*']"])));
    let server = &fixture.server;
    indices(server).await;
    send(
        server,
        "writer",
        "PUT",
        "/logs-a/_doc/1",
        Some(json!({"msg": "a"})),
    )
    .await;
    send(
        server,
        "writer",
        "POST",
        "/logs-a/_update/1",
        Some(json!({"doc": {"msg": "b"}})),
    )
    .await;
    send(server, "writer", "DELETE", "/logs-a/_doc/1", None).await;
    send(
        server,
        "admin",
        "PUT",
        "/secret/_doc/1",
        Some(json!({"msg": "s"})),
    )
    .await;
    let (name, value) = as_user("writer");
    server
        .post("/_bulk")
        .add_header(name, value)
        .text("{\"index\":{\"_index\":\"logs-a\",\"_id\":\"2\"}}\n{\"msg\":\"c\"}\n")
        .content_type("application/x-ndjson")
        .await
        .assert_status_ok();

    let writes = of(&events(&mut receive), "COMPLIANCE_DOC_WRITE");
    assert_eq!(
        field(&writes, "audit_compliance_operation"),
        ["CREATE", "UPDATE", "DELETE", "CREATE"]
    );
    assert_eq!(field(&writes, "audit_trace_doc_id"), ["1", "1", "1", "2"]);
    assert_eq!(field(&writes, "audit_compliance_doc_version"), [1, 2, 3, 1]);
    assert_eq!(
        field(&writes, "audit_request_body"),
        [
            r#"{"msg":"a"}"#,
            r#"{"msg":"b"}"#,
            r#"{"msg":"b"}"#,
            r#"{"msg":"c"}"#
        ]
    );
    let event = &writes[0];
    assert_eq!(event["audit_request_effective_user"], "writer");
    assert_eq!(event["audit_request_origin"], "REST");
    assert_eq!(event["audit_request_layer"], Value::Null);
    assert_eq!(event["audit_trace_indices"], json!(["logs-a"]));
    assert_eq!(event["audit_trace_resolved_indices"], json!(["logs-a"]));
    assert_eq!(event["audit_trace_shard_id"], 0);
    assert_eq!(event["audit_request_remote_address"], Value::Null);
}

#[rstest]
#[case::diffs(&["write_watched_indices: ['logs-*']", "write_log_diffs: true"], Some(r#"[{"op":"replace","path":"/msg","value":"b"}]"#), Value::Null)]
#[case::metadata_only(&["write_watched_indices: ['logs-*']", "write_metadata_only: true", "write_log_diffs: true"], None, Value::Null)]
#[tokio::test]
async fn an_update_shows_its_diff_or_nothing(
    #[case] lines: &[&str],
    #[case] diff: Option<&str>,
    #[case] body: Value,
) {
    let (fixture, mut receive) = audited(Some(&compliance(lines)));
    let server = &fixture.server;
    indices(server).await;
    send(
        server,
        "writer",
        "PUT",
        "/logs-a/_doc/1",
        Some(json!({"msg": "a"})),
    )
    .await;
    send(
        server,
        "writer",
        "PUT",
        "/logs-a/_doc/1",
        Some(json!({"msg": "b"})),
    )
    .await;

    let writes = of(&events(&mut receive), "COMPLIANCE_DOC_WRITE");
    assert_eq!(
        categories(&writes),
        ["COMPLIANCE_DOC_WRITE", "COMPLIANCE_DOC_WRITE"]
    );
    let update = &writes[1];
    assert_eq!(
        update["audit_compliance_diff_content"],
        diff.map_or(Value::Null, Value::from)
    );
    assert_eq!(update["audit_request_body"], body);
}

#[rstest]
#[case::ignored_user(&["write_watched_indices: ['logs-*']", "write_ignore_users: [writer]"])]
#[case::not_watched(&["write_watched_indices: ['other']"])]
#[case::compliance_off(&["enabled: false", "write_watched_indices: ['logs-*']"])]
#[tokio::test]
async fn other_writes_are_not_recorded(#[case] lines: &[&str]) {
    let (fixture, mut receive) = audited(Some(&compliance(lines)));
    let server = &fixture.server;
    indices(server).await;
    send(
        server,
        "writer",
        "PUT",
        "/logs-a/_doc/1",
        Some(json!({"msg": "a"})),
    )
    .await;

    assert!(of(&events(&mut receive), "COMPLIANCE_DOC_WRITE").is_empty());
}

/// A server watching `msg` in `logs-*`, with document 1 of `logs-a` written and searchable.
async fn watched_reads(
    lines: &[&str],
) -> (
    super::fixture::Fixture,
    tokio::sync::mpsc::Receiver<crate::security::audit::sink::Record>,
) {
    let (fixture, mut receive) = audited(Some(&compliance(lines)));
    indices(&fixture.server).await;
    send(
        &fixture.server,
        "writer",
        "PUT",
        "/logs-a/_doc/1?refresh=true",
        Some(json!({"msg": "a", "n": 1})),
    )
    .await;
    events(&mut receive);
    (fixture, receive)
}

#[rstest]
#[case::get("GET", "/logs-a/_doc/1", None)]
#[case::search("POST", "/logs-a/_search", Some(json!({"query": {"match_all": {}}})))]
#[case::multi_get("POST", "/_mget", Some(json!({"docs": [{"_index": "logs-a", "_id": "1"}]})))]
#[tokio::test]
async fn reads_of_watched_fields_are_recorded(
    #[case] method: &str,
    #[case] path: &str,
    #[case] body: Option<Value>,
) {
    let (fixture, mut receive) = watched_reads(&["read_watched_fields: {'logs-*': [msg]}"]).await;
    send(&fixture.server, "reader", method, path, body).await;

    let reads = of(&events(&mut receive), "COMPLIANCE_DOC_READ");
    assert_eq!(categories(&reads), ["COMPLIANCE_DOC_READ"]);
    let event = &reads[0];
    assert_eq!(event["audit_request_body"], r#"{"msg":"a"}"#);
    assert_eq!(event["audit_trace_doc_id"], "1");
    assert_eq!(event["audit_trace_indices"], json!(["logs-a"]));
    assert_eq!(event["audit_trace_shard_id"], 0);
    assert_eq!(event["audit_request_effective_user"], "reader");
    assert_eq!(event["audit_request_layer"], Value::Null);
}

/// A search in the background is recorded once, when it finds the documents, whoever reads its result later.
#[tokio::test]
async fn a_search_in_the_background_is_recorded_once() {
    let (fixture, mut receive) = watched_reads(&["read_watched_fields: {'logs-*': [msg]}"]).await;
    let path = "/_plugins/_asynchronous_search";
    let query = "keep_on_completion=true&wait_for_completion_timeout=10s";
    let submit = format!("/logs-a{path}?{query}");

    let answer = send(&fixture.server, "admin", "POST", &submit, Some(json!({}))).await;
    let id = answer["id"].as_str().expect("an id");
    send(
        &fixture.server,
        "admin",
        "GET",
        &format!("{path}/{id}"),
        None,
    )
    .await;

    let reads = of(&events(&mut receive), "COMPLIANCE_DOC_READ");
    assert_eq!(categories(&reads), ["COMPLIANCE_DOC_READ"]);
    assert_eq!(reads[0]["audit_trace_doc_id"], "1");
    assert_eq!(reads[0]["audit_request_effective_user"], "admin");
}

#[rstest]
#[case::metadata_only(&["read_watched_fields: {'logs-*': [msg]}", "read_metadata_only: true"], Some(r#"{"field_names":["msg"]}"#))]
#[case::ignored_user(&["read_watched_fields: {'logs-*': [msg]}", "read_ignore_users: [reader]"], None)]
#[case::field_not_watched(&["read_watched_fields: {'logs-*': [other]}"], None)]
#[case::index_not_watched(&["read_watched_fields: {'other': [msg]}"], None)]
#[tokio::test]
async fn a_read_shows_names_only_or_nothing(#[case] lines: &[&str], #[case] body: Option<&str>) {
    let (fixture, mut receive) = watched_reads(lines).await;
    send(&fixture.server, "reader", "GET", "/logs-a/_doc/1", None).await;

    let reads = of(&events(&mut receive), "COMPLIANCE_DOC_READ");
    assert_eq!(
        field(&reads, "audit_request_body"),
        body.map(Value::from).iter().collect::<Vec<_>>()
    );
}

#[tokio::test]
async fn a_read_without_the_watched_fields_is_not_recorded() {
    let (fixture, mut receive) = watched_reads(&["read_watched_fields: {'logs-*': [msg]}"]).await;
    send(
        &fixture.server,
        "reader",
        "POST",
        "/logs-a/_search",
        Some(json!({"_source": ["n"]})),
    )
    .await;

    assert!(of(&events(&mut receive), "COMPLIANCE_DOC_READ").is_empty());
}
