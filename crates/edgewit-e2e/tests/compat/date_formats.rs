//! Java date patterns in a date field's `format`, as OpenSearch 3.10.1 reads, searches and shows them.
//! <https://docs.opensearch.org/3.10/field-types/supported-field-types/date/#custom-formats>

use reqwest::StatusCode;
use rstest::rstest;
use serde_json::json;

use crate::{
    call::{call, ok, refused},
    index::{delete_index_quietly, put_index, unique_name},
    rejection::refused_create_root_cause,
};

const FORMAT: &str = "yyyy/MM/dd HH:mm:ss Z||dd.MM.yyyy||epoch_millis";

/// A fresh index whose `d` has [`FORMAT`], with three documents, one in each of its formats.
async fn index_with_custom_dates() -> String {
    let name = unique_name("date-formats");
    let body = json!({
        "settings": {"number_of_shards": 1, "number_of_replicas": 0},
        "mappings": {"properties": {"d": {"type": "date", "format": FORMAT}}},
    });
    assert_eq!(put_index(&name, Some(&body)).await.status(), StatusCode::OK);
    let bulk = r#"{"index":{"_id":"1"}}
{"d":"2025/05/26 13:04:05 +0200"}
{"index":{"_id":"2"}}
{"d":"06.05.2025"}
{"index":{"_id":"3"}}
{"d":1746536645000}
"#;
    let answer = ok("POST", &format!("/{name}/_bulk?refresh=true"), Some(bulk)).await;
    assert_eq!(answer["errors"], false, "{answer}");
    name
}

#[tokio::test]
async fn custom_formats_are_kept_and_read() {
    let index = index_with_custom_dates().await;

    let mapping = ok("GET", &format!("/{index}/_mapping"), None).await;
    let range = ok(
        "POST",
        &format!("/{index}/_search"),
        Some(r#"{"query":{"range":{"d":{"gte":"06.05.2025","lt":"26.05.2025"}}}}"#),
    )
    .await;
    let aggs = ok(
        "POST",
        &format!("/{index}/_search"),
        Some(
            r#"{"size":0,"aggs":{"first":{"min":{"field":"d"}},"last":{"max":{"field":"d"}},
                "days":{"date_histogram":{"field":"d","calendar_interval":"month"}}}}"#,
        ),
    )
    .await;
    let fields = ok(
        "POST",
        &format!("/{index}/_search"),
        Some(r#"{"query":{"ids":{"values":["1"]}},"fields":[{"field":"d","format":"dd.MM.yyyy HH:mm"}],"_source":false}"#),
    )
    .await;

    delete_index_quietly(&index).await;
    assert_eq!(
        mapping[&index]["mappings"]["properties"]["d"],
        json!({"type": "date", "format": FORMAT})
    );
    let mut ids: Vec<&str> = range["hits"]["hits"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|hit| hit["_id"].as_str())
        .collect();
    ids.sort_unstable();
    assert_eq!(ids, ["2", "3"], "{range}");
    assert_eq!(
        aggs["aggregations"]["first"]["value_as_string"],
        "2025/05/06 00:00:00 +0000"
    );
    assert_eq!(
        aggs["aggregations"]["last"]["value_as_string"],
        "2025/05/26 11:04:05 +0000"
    );
    assert_eq!(
        aggs["aggregations"]["days"]["buckets"],
        json!([{"key_as_string": "2025/05/01 00:00:00 +0000", "key": 1_746_057_600_000_i64, "doc_count": 3}])
    );
    assert_eq!(
        fields["hits"]["hits"][0]["fields"]["d"],
        json!(["26.05.2025 11:04"])
    );
}

#[rstest]
#[case::single_digit_day("6.5.2025")]
#[case::colon_offset("2025/05/26 13:04:05 +02:00")]
#[case::other_format("2025-05-26")]
#[tokio::test]
async fn a_date_in_none_of_the_formats_is_refused(#[case] value: &str) {
    let index = index_with_custom_dates().await;

    let body = json!({"d": value}).to_string();
    let (status, kind, _) = refused("PUT", &format!("/{index}/_doc/x"), Some(&body)).await;

    delete_index_quietly(&index).await;
    assert_eq!(status, 400, "{value}");
    assert_eq!(kind, "mapper_parsing_exception", "{value}");
}

#[rstest]
#[case::unknown_letter("yyyy-bb", "Invalid format: [yyyy-bb]: Unknown pattern letter: b")]
#[case::too_many_letters(
    "dd.MM.yyyy||HHH",
    "Invalid format: [HHH]: Too many pattern letters: H"
)]
#[case::reserved(
    "yyyy#",
    "Invalid format: [yyyy#]: Pattern includes reserved character: '#'"
)]
#[case::open_literal(
    "yyyy'T",
    "Invalid format: [yyyy'T]: Pattern ends with an incomplete string literal: yyyy'T"
)]
#[case::empty_part(
    "yyyy||",
    "Cannot have empty element in multi date format pattern: yyyy||"
)]
#[case::empty("", "No date pattern provided")]
#[tokio::test]
async fn invalid_patterns_are_refused_on_create(#[case] format: &str, #[case] reason: &str) {
    let body = json!({"mappings": {"properties": {"d": {"type": "date", "format": format}}}});
    let root_cause = refused_create_root_cause("bad-date-format", &body.to_string()).await;

    assert_eq!(
        root_cause.error_type, "mapper_parsing_exception",
        "{format}"
    );
    assert_eq!(
        root_cause.reason,
        format!("Failed to parse mapping [_doc]: Error parsing [format] on field [d]: {reason}")
    );
}

#[tokio::test]
async fn invalid_patterns_are_refused_by_put_mapping() {
    let name = unique_name("bad-date-mapping");
    assert_eq!(put_index(&name, None).await.status(), StatusCode::OK);

    let body = r#"{"properties":{"d":{"type":"date","format":"yyyy-bb"}}}"#;
    let (status, answer) = call("PUT", &format!("/{name}/_mapping"), Some(body)).await;

    delete_index_quietly(&name).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{answer}");
    assert_eq!(
        answer["error"]["root_cause"][0],
        json!({
            "type": "illegal_argument_exception",
            "reason": "Error parsing [format] on field [d]: Invalid format: [yyyy-bb]: Unknown pattern letter: b"
        })
    );
}
