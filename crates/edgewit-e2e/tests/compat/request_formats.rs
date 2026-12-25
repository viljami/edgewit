//! The `format` of a search: patterns of numbers and dates, and what OpenSearch 3.10.1 says of one that it cannot read.
//! <https://docs.opensearch.org/3.10/search-plugins/searching-data/retrieve-specific-fields/>

use insta::assert_json_snapshot;
use serde_json::{Value, json};

use crate::{
    call::call,
    index::{delete_index_quietly, put_index, unique_name},
};

/// An index with one document that has a value in a field of each type.
async fn one_document() -> String {
    let name = unique_name("request-formats");
    let mappings = json!({"properties": {
        "l": {"type": "long"}, "i": {"type": "integer"}, "u": {"type": "unsigned_long"}, "f": {"type": "float"},
        "h": {"type": "half_float"}, "s": {"type": "scaled_float", "scaling_factor": 100}, "x": {"type": "double"},
        "words": {"type": "token_count", "analyzer": "standard"}, "k": {"type": "keyword"}, "b": {"type": "boolean"},
        "ip": {"type": "ip"}, "at": {"type": "date"}, "nanos": {"type": "date_nanos"}, "point": {"type": "geo_point"},
        "bytes": {"type": "binary", "doc_values": true}, "days": {"type": "date_range"},
    }});
    let index = json!({"settings": {"number_of_shards": 1}, "mappings": mappings});
    put_index(&name, Some(&index)).await;
    let document = json!({
        "l": 9_007_199_254_740_993_i64, "i": [1_234_567, -5], "u": 18_446_744_073_709_551_615_u64, "f": 0.1, "h": 0.1,
        "s": 12.345, "x": [1.5, 1234.5678], "words": "one two three", "k": "key", "b": true, "ip": "10.0.0.1",
        "at": "2024-01-02", "nanos": "2024-01-02T03:04:05.123456789Z", "point": "1,2", "bytes": "AQID",
        "days": {"gte": "2024-01-01", "lte": "2024-01-31"},
    });
    let path = format!("/{name}/_doc/1?refresh=true");
    let (status, answer) = call("PUT", &path, Some(&document.to_string())).await;
    assert_eq!(status, 201, "{answer}");
    name
}

/// The answer's `fields`, `aggregations` or number of hits, or the type and reason of its error.
async fn answer(name: &str, body: &Value) -> Value {
    let path = format!("/{name}/_search");
    let (status, answer) = call("POST", &path, Some(&body.to_string())).await;
    if status != 200 {
        let cause = &answer["error"]["root_cause"][0];
        return format!("{status} {}: {}", cause["type"], cause["reason"]).into();
    }
    if let Some(aggregations) = answer.get("aggregations") {
        return aggregations.clone();
    }
    let hits = &answer["hits"];
    let fields = hits["hits"][0].get("fields");
    fields
        .cloned()
        .unwrap_or_else(|| hits["total"]["value"].clone())
}

/// Each field in each format, asked for with `parameter`.
async fn shown(parameter: &str, fields: &[&str], formats: &[&str]) -> Vec<String> {
    let name = one_document().await;
    let mut out = Vec::new();
    for field in fields {
        for format in formats {
            let body = json!({"_source": false, parameter: [{"field": field, "format": format}]});
            let shown = answer(&name, &body).await;
            let shown = shown.get(*field).unwrap_or(&shown);
            out.push(format!("{field} in [{format}]: {shown}"));
        }
    }
    delete_index_quietly(&name).await;
    out
}

#[tokio::test]
async fn numbers_as_doc_values() {
    let fields = ["l", "i", "u", "f", "h", "s", "x", "words"];
    let formats = ["0.00", "#,##0.0#", "0%", "0.0E0", "", "0;(0)", "0.0.0"];
    assert_json_snapshot!(shown("docvalue_fields", &fields, &formats).await);
}

#[tokio::test]
async fn types_without_patterns_as_doc_values() {
    let fields = ["k", "b", "ip", "point", "_doc_count", "none"];
    assert_json_snapshot!(shown("docvalue_fields", &fields, &["0.00"]).await);
}

#[tokio::test]
async fn formats_of_fields() {
    let fields = ["l", "words", "k", "b", "ip", "bytes", "point", "none"];
    let formats = ["0.0", "wkt", "geojson"];
    assert_json_snapshot!(shown("fields", &fields, &formats).await);
}

/// `docvalue_fields` shows a field once for each time that it is named, `fields` as the last one says.
#[tokio::test]
async fn a_field_named_twice() {
    let name = one_document().await;
    let twice = json!([{"field": "x", "format": "0.0"}, "x", {"field": "x", "format": "0"}]);
    let dates = json!([{"field": "at", "format": "yyyy"}, {"field": "a*", "format": "MM"}]);
    let out = [
        answer(&name, &json!({"_source": false, "docvalue_fields": twice})).await,
        answer(&name, &json!({"_source": false, "docvalue_fields": dates})).await,
        answer(&name, &json!({"_source": false, "fields": dates})).await,
        answer(&name, &json!({"docvalue_fields": ["_doc_count"]})).await,
    ];
    delete_index_quietly(&name).await;
    assert_json_snapshot!(out);
}

#[tokio::test]
async fn dates_that_a_format_cannot_name() {
    let formats = [
        "yyyy||",
        "",
        "foo",
        "#",
        "{",
        "yyyy-MM-dd'T",
        "strict_nothing",
    ];
    let mut out = shown("docvalue_fields", &["at", "nanos"], &formats).await;
    out.extend(shown("fields", &["at", "days"], &formats).await);
    assert_json_snapshot!(out);
}

/// A `range` query reads its `format` before it looks at the field; an aggregation only for dates.
#[tokio::test]
async fn a_format_that_no_date_has() {
    let name = one_document().await;
    let parts = [
        (
            "range",
            json!({"query": {"range": {"at": {"gte": "2024", "format": "foo"}}}}),
        ),
        (
            "range of format first",
            json!({"query": {"range": {"at": {"format": "foo", "gte": 1}}}}),
        ),
        (
            "range of keywords",
            json!({"query": {"range": {"k": {"gte": "a", "format": "foo"}}}}),
        ),
        (
            "range unmapped",
            json!({"query": {"range": {"none": {"gte": "a", "format": "foo"}}}}),
        ),
        (
            "range of numbers",
            json!({"query": {"range": {"i": {"gte": 1, "format": "0.0"}}}}),
        ),
        (
            "date histogram",
            json!({"date_histogram": {"field": "at", "calendar_interval": "year", "format": "foo"}}),
        ),
        (
            "date histogram unmapped",
            json!({"date_histogram": {"field": "none", "calendar_interval": "year", "format": "foo"}}),
        ),
        (
            "auto date histogram",
            json!({"auto_date_histogram": {"field": "at", "format": "foo"}}),
        ),
        (
            "auto date histogram unmapped",
            json!({"auto_date_histogram": {"field": "none", "format": "foo"}}),
        ),
        (
            "date range",
            json!({"date_range": {"field": "at", "format": "foo", "ranges": [{"to": "now"}]}}),
        ),
        (
            "date range unmapped",
            json!({"date_range": {"field": "none", "format": "foo", "ranges": [{"to": "now"}]}}),
        ),
        (
            "range of dates",
            json!({"range": {"field": "at", "format": "foo", "ranges": [{"to": 5}]}}),
        ),
        (
            "histogram",
            json!({"histogram": {"field": "at", "interval": 1_000_000, "format": "foo"}}),
        ),
        ("terms", json!({"terms": {"field": "at", "format": "foo"}})),
        (
            "terms unmapped",
            json!({"terms": {"field": "none", "format": "foo"}}),
        ),
        ("max", json!({"max": {"field": "nanos", "format": "foo"}})),
        ("stats", json!({"stats": {"field": "at", "format": "foo"}})),
        (
            "composite",
            json!({"composite": {"sources": [{"s": {"date_histogram": {"field": "at", "calendar_interval": "day", "format": "foo"}}}]}}),
        ),
        (
            "top hits",
            json!({"top_hits": {"docvalue_fields": [{"field": "at", "format": "foo"}]}}),
        ),
    ];
    let mut out = Vec::new();
    for (label, part) in &parts {
        let body = if part.get("query").is_some() {
            part.clone()
        } else {
            json!({"size": 0, "aggs": {"a": part}})
        };
        out.push(format!("{label}: {}", answer(&name, &body).await));
    }
    delete_index_quietly(&name).await;
    assert_json_snapshot!(out);
}

/// Hits are what shows a `format`: without any, no one reads it.
#[tokio::test]
async fn formats_without_hits() {
    let name = one_document().await;
    let formats = json!([{"field": "at", "format": "foo"}]);
    let none = json!({"match_none": {}});
    let out = [
        answer(&name, &json!({"query": none, "docvalue_fields": formats})).await,
        answer(&name, &json!({"query": none, "fields": formats})).await,
        answer(&name, &json!({"size": 0, "docvalue_fields": formats})).await,
    ];
    delete_index_quietly(&name).await;
    assert_json_snapshot!(out);
}
