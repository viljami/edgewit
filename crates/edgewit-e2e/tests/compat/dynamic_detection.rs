//! `date_detection`, `dynamic_date_formats` and `numeric_detection`, as OpenSearch 3.10.1 types new string fields
//! with them.
//! <https://docs.opensearch.org/3.10/mappings/#dynamic-mapping-settings>

use reqwest::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, put_index, unique_name},
    rejection::refused_create_root_cause,
};

/// The mappings of a fresh index created with `mappings`, after `document` was indexed into it.
async fn mapped(mappings: Value, document: &Value) -> Value {
    let name = unique_name("detection");
    let body = json!({"settings": {"number_of_replicas": 0}, "mappings": mappings});
    assert_eq!(put_index(&name, Some(&body)).await.status(), StatusCode::OK);
    let (status, answer) = call(
        "PUT",
        &format!("/{name}/_doc/1?refresh=true"),
        Some(&document.to_string()),
    )
    .await;
    let mapping = ok("GET", &format!("/{name}/_mapping"), None).await;
    delete_index_quietly(&name).await;
    assert_eq!(status, StatusCode::CREATED, "{answer}");
    mapping[&name]["mappings"].clone()
}

fn text() -> Value {
    json!({"type": "text", "fields": {"keyword": {"type": "keyword", "ignore_above": 256}}})
}

#[tokio::test]
async fn default_detection_knows_two_date_formats() {
    let mappings = mapped(
        json!({}),
        &json!({"slashes": "2025/05/26", "iso": "2025-05-26", "zoned": "2025/05/26 13:04:05 +0200", "year": "2025", "n": "5"}),
    )
    .await;

    assert_eq!(
        mappings,
        json!({"properties": {
            "iso": {"type": "date"},
            "n": text(),
            "slashes": {"type": "date", "format": "yyyy/MM/dd HH:mm:ss||yyyy/MM/dd||epoch_millis", "print_format": "yyyy/MM/dd HH:mm:ss"},
            "year": text(),
            "zoned": text(),
        }})
    );
}

#[tokio::test]
async fn numeric_detection_maps_numbers_in_strings() {
    let mappings = mapped(
        json!({"numeric_detection": true}),
        &json!({"count": "42", "price": "19.99", "spaced": " 5", "hex": "0x10", "day": "2025-05-26"}),
    )
    .await;

    assert_eq!(
        mappings,
        json!({"numeric_detection": true, "properties": {
            "count": {"type": "long"},
            "day": {"type": "date"},
            "hex": text(),
            "price": {"type": "float"},
            "spaced": {"type": "float"},
        }})
    );
}

#[tokio::test]
async fn a_refused_document_maps_nothing() {
    let name = unique_name("detection-refused");
    let body =
        json!({"settings": {"number_of_replicas": 0}, "mappings": {"numeric_detection": true}});
    assert_eq!(put_index(&name, Some(&body)).await.status(), StatusCode::OK);

    let (status, answer) = call(
        "PUT",
        &format!("/{name}/_doc/1"),
        Some(r#"{"k":"Infinity"}"#),
    )
    .await;
    let mapping = ok("GET", &format!("/{name}/_mapping"), None).await;

    delete_index_quietly(&name).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{answer}");
    assert_eq!(answer["error"]["type"], "mapper_parsing_exception");
    assert_eq!(
        mapping[&name]["mappings"],
        json!({"numeric_detection": true})
    );
}

#[tokio::test]
async fn date_detection_can_be_turned_off_or_given_formats() {
    let off = mapped(
        json!({"date_detection": false}),
        &json!({"d": "2025-05-26"}),
    )
    .await;
    let custom = mapped(
        json!({"dynamic_date_formats": ["MM/dd/yyyy", "dd-MM-yyyy"]}),
        &json!({"us": "05/26/2025", "eu": "26-05-2025", "iso": "2025-05-26"}),
    )
    .await;

    assert_eq!(
        off,
        json!({"date_detection": false, "properties": {"d": text()}})
    );
    assert_eq!(
        custom,
        json!({"dynamic_date_formats": ["MM/dd/yyyy", "dd-MM-yyyy"], "properties": {
            "eu": {"type": "date", "format": "dd-MM-yyyy", "print_format": "dd-MM-yyyy"},
            "iso": text(),
            "us": {"type": "date", "format": "MM/dd/yyyy", "print_format": "MM/dd/yyyy"},
        }})
    );
}

#[tokio::test]
async fn put_mapping_turns_numeric_detection_on() {
    let name = unique_name("detection-put");
    assert_eq!(put_index(&name, None).await.status(), StatusCode::OK);

    let (status, answer) = call(
        "PUT",
        &format!("/{name}/_mapping"),
        Some(r#"{"numeric_detection":true}"#),
    )
    .await;
    let (written, _) = call("PUT", &format!("/{name}/_doc/1"), Some(r#"{"n":"7"}"#)).await;
    let mapping = ok("GET", &format!("/{name}/_mapping"), None).await;

    delete_index_quietly(&name).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(written, StatusCode::CREATED);
    assert_eq!(
        mapping[&name]["mappings"],
        json!({"numeric_detection": true, "properties": {"n": {"type": "long"}}})
    );
}

#[rstest]
#[case::not_boolean(
    r#"{"mappings":{"numeric_detection":"yes"}}"#,
    "Failed to parse mapping [_doc]: Could not convert [numeric_detection] to boolean"
)]
#[case::invalid_format(
    r#"{"mappings":{"dynamic_date_formats":["yyyy-bb"]}}"#,
    "Failed to parse mapping [_doc]: Invalid format: [yyyy-bb]: Unknown pattern letter: b"
)]
#[case::epoch(
    r#"{"mappings":{"dynamic_date_formats":["epoch_millis"]}}"#,
    "Epoch [epoch_millis] is not supported as dynamic date format"
)]
#[tokio::test]
async fn bad_detection_settings_are_refused(#[case] body: &str, #[case] reason: &str) {
    let root_cause = refused_create_root_cause("bad-detection", body).await;

    assert_eq!(root_cause.error_type, "mapper_parsing_exception", "{body}");
    assert_eq!(root_cause.reason, reason);
}
