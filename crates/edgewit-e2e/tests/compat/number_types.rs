//! `half_float` and `scaled_float`, which keep fewer digits than they are given, as OpenSearch 3.10.1 answers them
//! (ADR 0176).
//! <https://docs.opensearch.org/3.10/field-types/supported-field-types/numeric/>

use insta::assert_json_snapshot;
use reqwest::StatusCode;
use rstest::rstest;
use serde_json::{Map, Value, json};

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, put_index, unique_name},
};

/// What the documents have in both fields, by id. Every one but the whole numbers is rounded by at least one of them.
const VALUES: [(&str, &str); 9] = [
    ("a", "1.005"),
    ("b", "79.99"),
    ("c", "\"3.14159\""),
    ("d", "-2.5"),
    ("e", "0.1"),
    ("f", "65504"),
    ("g", "2"),
    ("h", "0.00001"),
    ("i", "[7, 0.555]"),
];

/// An index with [`VALUES`] in `h`, a `half_float`, and `s`, a `scaled_float` of hundredths.
async fn index() -> String {
    let name = unique_name("number-types");
    let body = json!({
        "settings": {"number_of_shards": 1},
        "mappings": {"properties": {
            "h": {"type": "half_float"}, "s": {"type": "scaled_float", "scaling_factor": 100},
        }},
    });
    assert_eq!(put_index(&name, Some(&body)).await.status(), StatusCode::OK);
    let lines: Vec<String> = VALUES
        .iter()
        .map(|(id, value)| {
            format!("{{\"index\":{{\"_id\":\"{id}\"}}}}\n{{\"h\":{value},\"s\":{value}}}\n")
        })
        .collect();
    let path = format!("/{name}/_bulk?refresh=true");
    let written = ok("POST", &path, Some(&lines.concat())).await;
    assert_eq!(written["errors"], false, "{written}");
    name
}

async fn search(index: &str, body: &Value) -> (StatusCode, Value) {
    call(
        "POST",
        &format!("/{index}/_search?size=50"),
        Some(&body.to_string()),
    )
    .await
}

/// Per query, the ids it finds with their scores, or the shard's error.
async fn found(index: &str, queries: &[Value]) -> Value {
    let mut shown = Vec::new();
    for query in queries {
        let body = json!({"_source": false, "query": query});
        let (_, answer) = search(index, &body).await;
        let result = match answer["hits"]["hits"].as_array() {
            Some(hits) => {
                let mut hits: Vec<Value> = hits
                    .iter()
                    .map(|hit| json!([hit["_id"], hit["_score"]]))
                    .collect();
                hits.sort_by_key(|hit| hit[0].to_string());
                hits.into()
            }
            None => answer["error"]["root_cause"][0]["reason"].clone(),
        };
        shown.push(json!({"query": query, "found": result}));
    }
    shown.into()
}

#[rstest]
#[tokio::test]
async fn queries_round_as_the_field_does(#[values("h", "s")] field: &str) {
    let name = index().await;
    let queries = [
        json!({"term": {field: 79.99}}),
        json!({"term": {field: "79.99"}}),
        json!({"term": {field: 79.985}}),
        json!({"term": {field: 1.005}}),
        json!({"term": {field: 1.01}}),
        json!({"term": {field: 0}}),
        json!({"term": {field: "abc"}}),
        json!({"term": {field: 70000}}),
        json!({"terms": {field: [2, 0.1, "3.14"]}}),
        json!({"range": {field: {"gt": 0.1}}}),
        json!({"range": {field: {"gte": 0.1, "lt": 79.99}}}),
        json!({"range": {field: {"gt": 79.985, "lte": 79.994}}}),
        json!({"range": {field: {"gt": 79.97}}}),
        json!({"range": {field: {"lte": -2.5}}}),
        json!({"range": {field: {"gte": 65530}}}),
        json!({"range": {field: {"gte": "x"}}}),
        json!({"match": {field: "2"}}),
        json!({"exists": {"field": field}}),
        json!({"query_string": {"query": format!("{field}:[0 TO 3]")}}),
        json!({"query_string": {"query": format!("{field}:2")}}),
        json!({"prefix": {field: "2"}}),
    ];

    let shown = found(&name, &queries).await;

    assert_json_snapshot!(format!("queries_round_as_the_field_does@{field}"), shown);
    delete_index_quietly(&name).await;
}

/// Doc values give the number as it was rounded; `fields` gives a `half_float` as it was written.
#[tokio::test]
async fn values_show_as_they_are_kept() {
    let name = index().await;

    let mut shown = Map::new();
    for part in ["docvalue_fields", "fields"] {
        let body = json!({"_source": false, "sort": [{"s": "asc"}], part: ["h", "s"]});
        let (status, answer) = search(&name, &body).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        shown.insert(part.to_owned(), answer["hits"]["hits"].clone());
    }
    let mut shown = Value::Object(shown);
    for hits in shown.as_object_mut().unwrap().values_mut() {
        for hit in hits.as_array_mut().unwrap() {
            hit.as_object_mut().unwrap().remove("_index");
        }
    }

    assert_json_snapshot!(shown);
    delete_index_quietly(&name).await;
}

#[rstest]
#[tokio::test]
async fn aggregations_and_sorts_read_the_rounded_values(#[values("h", "s")] field: &str) {
    let name = index().await;
    let body = json!({
        "size": 4, "_source": false, "sort": [{field: "desc"}],
        "aggs": {
            "min": {"min": {"field": field}},
            "max": {"max": {"field": field}},
            "count": {"value_count": {"field": field}},
            "distinct": {"cardinality": {"field": field}},
            "terms": {"terms": {"field": field, "size": 20, "order": {"_key": "asc"}}},
            "histogram": {"histogram": {"field": field, "interval": 50, "min_doc_count": 1}},
            "range": {"range": {"field": field, "ranges": [{"from": 0.1, "to": 79.99}]}},
        },
    });
    let path = format!("/{name}/_search");

    let mut answer = ok("POST", &path, Some(&body.to_string())).await;

    for hit in answer["hits"]["hits"].as_array_mut().unwrap() {
        hit.as_object_mut().unwrap().remove("_index");
    }
    let shown = json!({"sorted": answer["hits"]["hits"], "aggregations": answer["aggregations"]});
    assert_json_snapshot!(
        format!("aggregations_and_sorts_read_the_rounded_values@{field}"),
        shown
    );
    delete_index_quietly(&name).await;
}

/// An index with one field, `f`.
fn with_field(field: &Value) -> String {
    json!({"mappings": {"properties": {"f": field}}}).to_string()
}

#[rstest]
#[case::missing(json!({"type": "scaled_float"}), "Field [scaling_factor] is required")]
#[case::zero(
    json!({"type": "scaled_float", "scaling_factor": 0}),
    "[scaling_factor] must be a positive number, got [0.0]"
)]
#[case::negative(
    json!({"type": "scaled_float", "scaling_factor": -1.5}),
    "[scaling_factor] must be a positive number, got [-1.5]"
)]
#[case::infinite(
    json!({"type": "scaled_float", "scaling_factor": "Infinity"}),
    "[scaling_factor] must be a positive number, got [Infinity]"
)]
#[case::no_number(json!({"type": "scaled_float", "scaling_factor": "ten"}), "For input string: \"ten\"")]
#[case::null(
    json!({"type": "scaled_float", "scaling_factor": null}),
    "[scaling_factor] on mapper [f] of type [scaled_float] must not have a [null] value"
)]
#[case::of_a_half_float(
    json!({"type": "half_float", "scaling_factor": 10}),
    "unknown parameter [scaling_factor] on mapper [f] of type [half_float]"
)]
#[tokio::test]
async fn factors_that_are_refused(#[case] field: Value, #[case] reason: &str) {
    let name = unique_name("number-types-refused");

    let (status, answer) = call("PUT", &format!("/{name}"), Some(&with_field(&field))).await;

    assert_eq!(status, StatusCode::BAD_REQUEST, "{answer}");
    let whole = format!("Failed to parse mapping [_doc]: {reason}");
    assert_eq!(answer["error"]["reason"], whole, "{answer}");
}

#[tokio::test]
async fn a_factor_shows_as_a_double_and_cannot_change() {
    let name = unique_name("number-types-factor");
    let mapping = |factor: Value| json!({"type": "scaled_float", "scaling_factor": factor});
    ok(
        "PUT",
        &format!("/{name}"),
        Some(&with_field(&mapping(json!("10")))),
    )
    .await;
    let path = format!("/{name}/_mapping");
    let update = |field: Value| json!({"properties": {"f": field}}).to_string();

    let shown = ok("GET", &path, None).await;
    ok("PUT", &path, Some(&update(mapping(json!(10.0))))).await;
    let (status, changed) = call("PUT", &path, Some(&update(mapping(json!(100))))).await;
    let (_, retyped) = call("PUT", &path, Some(&update(json!({"type": "half_float"})))).await;

    let field = &shown[&name]["mappings"]["properties"]["f"];
    assert_eq!(
        field.to_string(),
        r#"{"scaling_factor":10.0,"type":"scaled_float"}"#
    );
    assert_eq!(status, StatusCode::BAD_REQUEST, "{changed}");
    assert_eq!(
        changed["error"]["reason"],
        "Mapper for [f] conflicts with existing mapper:\n\tCannot update parameter [scaling_factor] from [10.0] to [100.0]"
    );
    assert_eq!(
        retyped["error"]["reason"],
        "mapper [f] cannot be changed from type [scaled_float] to [half_float]"
    );
    delete_index_quietly(&name).await;
}
