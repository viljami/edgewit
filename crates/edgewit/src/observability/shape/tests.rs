use rstest::rstest;
use serde_json::{Value, json};

use super::*;
use crate::error::OpenSearchError;

fn parse(body: &str) -> Result<Given, IndexError> {
    Given::parse(body.as_bytes(), Some("path".to_owned()))
}

#[rstest]
#[case::an_id_in_the_path(r#"{"timestamp": {"name": "t"}}"#, "path", "timestamp")]
#[case::an_id_in_the_body(r#"{"timestamp": {"name": "t"}, "objectId": 5}"#, "5", "timestamp")]
#[case::the_first_object_counts(
    r#"{"x": {}, "savedQuery": {"name": "t"}, "timestamp": 7}"#,
    "path",
    "savedQuery"
)]
fn a_body_names_an_object(#[case] body: &str, #[case] id: &str, #[case] kind: &'static str) {
    let given = parse(body).unwrap();
    let content = json!({"name": "t"});
    let id = Some(id.to_owned());
    assert_eq!(given, Given { id, kind, content });
}

/// Every part of an object is kept, texts as they are and other plain values as texts. What is unknown is dropped.
#[rstest]
#[case::notebook(
    "notebook",
    json!({"name": "a", "dateCreated": "b", "dateModified": "c", "backend": "d", "paragraphs": [{
        "output": [{"result": "e", "outputType": "f", "execution_time": "g"}],
        "input": {"inputText": "h", "inputType": "i"}, "dateCreated": "j", "dateModified": "k", "id": "l",
    }]})
)]
#[case::query(
    "savedQuery",
    json!({"name": "a", "description": "b", "query": "c",
        "selected_date_range": {"start": "d", "end": "e", "text": "f"},
        "selected_timestamp": {"name": "g", "type": "h"},
        "selected_fields": {"text": "i", "tokens": [{"name": "j", "type": "k"}]}})
)]
#[case::visualization(
    "savedVisualization",
    json!({"name": "a", "description": "b", "query": "c", "type": "d",
        "selected_date_range": {"start": "e", "end": "f", "text": "g"},
        "selected_timestamp": {"name": "h", "type": "i"},
        "selected_fields": {"text": "j", "tokens": []}, "application_id": "k", "user_configs": "l",
        "sub_type": "m", "metric_type": "n", "units_of_measure": "o"})
)]
#[case::panel(
    "operationalPanel",
    json!({"name": "a", "visualizations": [{"id": "b", "savedVisualizationId": "c", "x": 1, "y": 2, "w": 3, "h": 4}],
        "timeRange": {"to": "d", "from": "e"}, "queryFilter": {"query": "f", "language": "g"},
        "applicationId": "h"})
)]
#[case::application(
    "application",
    json!({"name": "a", "description": "b", "baseQuery": "c", "servicesEntities": ["d"],
        "traceGroups": ["e", "f"], "panelId": "g", "availabilityVisId": "h"})
)]
#[case::timestamp("timestamp", json!({"name": "a", "index": "b", "type": "c", "dsl_type": "d"}))]
fn all_parts_are_kept(#[case] kind: &str, #[case] content: Value) {
    let mut more = content.clone();
    more["other"] = json!({"name": 1});
    let given = parse(&json!({kind: more}).to_string()).unwrap();
    assert_eq!((given.kind, given.content), (kind, content));
}

#[rstest]
#[case::nothing("", ("parse_exception", "request body is required"))]
#[case::no_object("{}", ("illegal_argument_exception", "Object type field absent"))]
#[case::unknown(r#"{"x": 1}"#, ("illegal_argument_exception", "Object type field absent"))]
#[case::labels(
    r#"{"savedVisualization": {"selected_labels": [{}]}}"#,
    ("illegal_argument_exception", "labels field absent")
)]
#[case::a_part_that_is_needed(
    r#"{"savedQuery": {"selected_timestamp": {"name": "a"}}}"#,
    ("illegal_argument_exception", "type field absent")
)]
fn a_body_without_an_object_is_refused(#[case] body: &str, #[case] expected: (&str, &str)) {
    let error = OpenSearchError::from(parse(body).unwrap_err());
    assert_eq!(error.said(), expected);
}

#[test]
fn a_document_tells_its_type() {
    let kept = json!({"tenant": "", "timestamp": {}});
    assert_eq!(type_of(&kept), Some("timestamp"));
    assert_eq!(type_of(&json!({"tenant": ""})), None);
}
