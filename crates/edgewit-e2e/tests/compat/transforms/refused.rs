//! The transforms that OpenSearch refuses, and its words for why.

use rstest::rstest;
use serde_json::{Value, json};

use super::{PREVIEW, sales, transform};
use crate::{call::refused, index::delete_index_quietly};

#[rstest]
#[case(json!({"schedule": null}), "Transform schedule is null")]
#[case(json!({"description": null}), "Transform description is null")]
#[case(json!({"source_index": null}), "Transform source index is null")]
#[case(json!({"target_index": null}), "Transform target index is null")]
#[case(json!({"page_size": null}), "Transform page size is null")]
#[case(json!({"groups": null}), "Groupings are Empty")]
#[case(json!({"page_size": 10_001}), "Page size must be between 1 and 10,000")]
#[case(json!({"page_size": 1001, "continuous": true}), "Page size must be between 1 and 1,000")]
#[case(json!({"foo": 1}), "Invalid field [foo] found in Transforms.")]
#[case(json!({"enabled": "x"}), "Failed to parse value [x] as only [true] or [false] are allowed.")]
#[case(json!({"aggregations": {"q": {"cardinality": {"field": "n"}}}}), "Unsupported aggregation [cardinality]")]
#[case(json!({"groups": [{}]}), "Dimension cannot be null")]
#[case(json!({"groups": [{"foo": {}}]}), "Invalid dimension type [foo] found in dimensions")]
#[case(json!({"groups": [{"terms": {}}]}), "Source field cannot be null")]
#[case(
    json!({"groups": [{"terms": {"source_field": ""}}]}),
    "Source and target field must not be empty"
)]
#[case(json!({"groups": [{"histogram": {"source_field": "n"}}]}), "Interval field must not be null")]
#[case(
    json!({"groups": [{"histogram": {"source_field": "n", "interval": 0}}]}),
    "Interval must be a positive decimal"
)]
#[case(
    json!({"groups": [{"date_histogram": {"source_field": "at"}}]}),
    "Must specify a fixed or calendar interval"
)]
#[case(
    json!({"groups": [{"date_histogram": {"source_field": "at", "fixed_interval": "1d", "foo": 1}}]}),
    "Invalid field [foo] found in date histogram"
)]
#[case(json!({"schedule": {"foo": {}}}), "Unknown schedule type foo")]
#[case(json!({"schedule": {}}), "Invalid schedule document object.")]
#[case(
    json!({"schedule": {"interval": {"period": 0, "unit": "Minutes"}}}),
    "Transform job schedule interval must be greater than 0"
)]
#[case(
    json!({"schedule": {"interval": {"period": 1, "unit": "Fort"}}}),
    "No enum constant java.time.temporal.ChronoUnit.FORT"
)]
#[case(
    json!({"schedule": {"cron": {"expression": "x", "timezone": "UTC"}}}),
    "Cron expression contains 1 parts but we expect one of [5]"
)]
#[tokio::test]
async fn a_transform_that_makes_no_sense_is_refused(#[case] changes: Value, #[case] reason: &str) {
    let body = transform("transform-refused", &changes);

    let refusal = refused("POST", PREVIEW, Some(&body)).await;

    let kind = "illegal_argument_exception".to_owned();
    assert_eq!(refusal, (400, kind, reason.to_owned()));
}

#[tokio::test]
async fn a_source_and_its_fields_have_to_fit() {
    let name = sales("transform-source").await;
    let status = |status: u16, reason: String| (status, "status_exception".to_owned(), reason);
    let terms = |field: &str| json!({"groups": [{"terms": {"source_field": field}}]});
    let histogram = json!({"groups": [{"histogram": {"source_field": "shop", "interval": 1}}]});
    for (changes, field, kind) in [
        (terms("zz"), "zz", "terms"),
        (terms("x"), "x", "terms"),
        (histogram, "shop", "histogram"),
    ] {
        let refusal = refused("POST", PREVIEW, Some(&transform(&name, &changes))).await;
        let reason =
            format!("Cannot find field [{field}] that can be grouped as [{kind}] in [{name}].");
        assert_eq!(refusal, status(400, reason));
    }

    let missing = transform("transform-nowhere", &json!({}));
    let refusal = refused("POST", PREVIEW, Some(&missing)).await;
    let reason = "No specified source index exist in the cluster".to_owned();
    assert_eq!(refusal, status(404, reason));

    delete_index_quietly(&name).await;
}

#[rstest]
#[case(None, "parse_exception", "request body is required")]
#[case(
    Some("{}"),
    "parsing_exception",
    "Failed to parse object: expecting token of type [FIELD_NAME] but found [END_OBJECT]"
)]
#[case(
    Some(r#"{"enabled":true}"#),
    "parsing_exception",
    "Failed to parse object: expecting token of type [START_OBJECT] but found [VALUE_BOOLEAN]"
)]
#[tokio::test]
async fn a_body_without_a_transform_is_refused(
    #[case] body: Option<&str>,
    #[case] kind: &str,
    #[case] reason: &str,
) {
    let refusal = refused("POST", PREVIEW, body).await;
    assert_eq!(refusal, (400, kind.to_owned(), reason.to_owned()));
}
