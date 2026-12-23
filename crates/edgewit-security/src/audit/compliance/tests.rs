use rstest::rstest;
use serde_json::{Value, json};

use super::{Json, Operation, Watch, Written};
use crate::audit::{Category, Event, Node, Origin, config::from_value};

fn watch(compliance: &Value) -> Watch {
    Watch::new(
        &from_value(json!({"compliance": compliance}))
            .unwrap()
            .compliance,
    )
}

fn event() -> Event {
    Event::new(
        Category::ComplianceDocWrite,
        Some(Origin::Rest),
        None,
        &Node::default(),
        String::new(),
    )
}

fn field<'a>(event: &'a Event, key: &str) -> Option<&'a Value> {
    event.get(key)
}

#[rstest]
#[case::watched(json!({"write_watched_indices": ["logs-*"]}), "logs-1", "alice", true)]
#[case::not_watched(json!({"write_watched_indices": ["logs-*"]}), "users", "alice", false)]
#[case::ignored_by_default(json!({"write_watched_indices": ["*"]}), "logs-1", "kibanaserver", false)]
#[case::ignored_user(json!({"write_watched_indices": ["*"], "write_ignore_users": ["svc-*"]}), "logs-1", "svc-a", false)]
#[case::compliance_off(json!({"enabled": false, "write_watched_indices": ["*"]}), "logs-1", "alice", false)]
#[case::nothing_watched(json!({}), "logs-1", "alice", false)]
fn writes(
    #[case] compliance: Value,
    #[case] index: &str,
    #[case] user: &str,
    #[case] recorded: bool,
) {
    assert_eq!(watch(&compliance).writes(index, user), recorded);
}

#[rstest]
#[case::watched(json!({"read_watched_fields": {"users": ["email"]}}), "alice", true)]
#[case::nothing_watched(json!({}), "alice", false)]
#[case::ignored_user(json!({"read_watched_fields": {"users": ["email"]}, "read_ignore_users": ["alice"]}), "alice", false)]
fn reads(#[case] compliance: Value, #[case] user: &str, #[case] recorded: bool) {
    assert_eq!(watch(&compliance).reads(user), recorded);
}

#[test]
fn read_fields_are_flattened_and_filtered() {
    let watch = watch(
        &json!({"read_watched_fields": {"users*": ["email", "address.*", "tags[0]", "[\"a.b\"]", "e"]}}),
    );
    let source = Json::parse(
        r#"{"name": "A", "email": "a@example.com", "address": {"city": "Oulu", "zip": 90100},
            "tags": ["x", "y"], "a.b": true, "e": {}}"#,
    )
    .unwrap();
    assert_eq!(
        watch.read_fields("users-1", &source),
        [
            ("email", "a@example.com"),
            ("address.city", "Oulu"),
            ("address.zip", "90100"),
            ("tags[0]", "x"),
            ("[\"a.b\"]", "true"),
            ("e", "{}"),
        ]
        .map(|(name, value)| (name.to_owned(), value.to_owned()))
    );
    assert!(watch.read_fields("logs", &source).is_empty());
}

#[rstest]
#[case::values(false, r#"{"email":"a@example.com"}"#)]
#[case::names_only(true, r#"{"field_names":["email"]}"#)]
fn a_read_shows_the_watched_fields(#[case] metadata_only: bool, #[case] body: &str) {
    let watch = watch(
        &json!({"read_metadata_only": metadata_only, "read_watched_fields": {"users": ["email"]}}),
    );
    let mut event = event();
    watch.add_read(
        &mut event,
        "users",
        "1",
        &[("email".to_owned(), "a@example.com".to_owned())],
    );
    assert_eq!(field(&event, "audit_request_body"), Some(&json!(body)));
    assert_eq!(field(&event, "audit_trace_doc_id"), Some(&json!("1")));
    assert_eq!(
        field(&event, "audit_trace_indices"),
        Some(&json!(["users"]))
    );
    assert_eq!(
        field(&event, "audit_trace_resolved_indices"),
        Some(&json!(["users"]))
    );
    assert_eq!(field(&event, "audit_request_layer"), None);
}

const BEFORE: &str = r#"{"name": "a", "n": 1}"#;
const AFTER: &str = r#"{"name": "b", "n": 1}"#;

fn written(
    operation: Operation,
    before: Option<&'static str>,
    after: Option<&'static str>,
) -> Written<'static> {
    Written {
        index: "logs",
        shard: 2,
        id: "7",
        before,
        after,
        operation,
        version: Some(3),
    }
}

#[rstest]
#[case::source(json!({}), Operation::Update, Some(BEFORE), Some(AFTER), Some(r#"{"name":"b","n":1}"#), None, None)]
#[case::metadata_only(json!({"write_metadata_only": true}), Operation::Update, Some(BEFORE), Some(AFTER), None, None, None)]
#[case::diff(json!({"write_log_diffs": true}), Operation::Update, Some(BEFORE), Some(AFTER), None, Some(r#"[{"op":"replace","path":"/name","value":"b"}]"#), Some(false))]
#[case::created(json!({"write_log_diffs": true}), Operation::Create, None, Some(r#"{"a": 1}"#), None, Some(r#"[{"op":"add","path":"/a","value":1}]"#), Some(false))]
#[case::noop(json!({"write_log_diffs": true}), Operation::Update, Some(BEFORE), Some(BEFORE), None, None, Some(true))]
#[case::deleted_source(json!({}), Operation::Delete, Some(BEFORE), None, Some(r#"{"name":"a","n":1}"#), None, None)]
#[case::deleted_diff(json!({"write_log_diffs": true}), Operation::Delete, Some(BEFORE), None, None, Some(r#"[{"op":"remove","path":"/name","value":"a"},{"op":"remove","path":"/n","value":1}]"#), Some(false))]
fn a_write_shows_the_source_or_the_diff(
    #[case] compliance: Value,
    #[case] operation: Operation,
    #[case] before: Option<&'static str>,
    #[case] after: Option<&'static str>,
    #[case] body: Option<&str>,
    #[case] diff: Option<&str>,
    #[case] noop: Option<bool>,
) {
    let watch = watch(&compliance);
    let mut event = event();
    watch.add_write(&mut event, &written(operation, before, after));
    assert_eq!(
        field(&event, "audit_request_body"),
        body.map(|body| json!(body)).as_ref()
    );
    assert_eq!(
        field(&event, "audit_compliance_diff_content"),
        diff.map(|diff| json!(diff)).as_ref()
    );
    assert_eq!(
        field(&event, "audit_compliance_diff_is_noop"),
        noop.map(|noop| json!(noop)).as_ref()
    );
    assert_eq!(
        field(&event, "audit_compliance_operation"),
        Some(&json!(operation.name()))
    );
    assert_eq!(
        field(&event, "audit_compliance_doc_version"),
        Some(&json!(3))
    );
    assert_eq!(field(&event, "audit_trace_shard_id"), Some(&json!(2)));
    assert_eq!(field(&event, "audit_trace_doc_id"), Some(&json!("7")));
}
