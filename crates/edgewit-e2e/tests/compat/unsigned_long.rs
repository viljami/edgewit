//! `unsigned_long`, whole numbers up to 2^64 - 1, as OpenSearch 3.10.1 answers them (ADR 0178).
//! <https://docs.opensearch.org/3.10/field-types/supported-field-types/unsigned-long/>

use insta::assert_json_snapshot;
use reqwest::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, put_index, unique_name},
};

/// What the documents have, by id: numbers a `long` holds, numbers it does not, and fractions, which are cut.
const VALUES: [(&str, &str); 9] = [
    ("a", "0"),
    ("b", "42.7"),
    ("c", "\"7\""),
    ("d", "9223372036854775807"),
    ("e", "9223372036854775808"),
    ("f", "10000000000000000001"),
    ("g", "\"18446744073709551614\""),
    ("h", "18446744073709551615"),
    ("i", "18446744073709551615"),
];

/// An index with [`VALUES`] in `u`.
async fn index() -> String {
    let name = unique_name("unsigned-long");
    let body = json!({
        "settings": {"number_of_shards": 1},
        "mappings": {"properties": {"u": {"type": "unsigned_long"}}},
    });
    assert_eq!(put_index(&name, Some(&body)).await.status(), StatusCode::OK);
    let lines: Vec<String> = VALUES
        .iter()
        .map(|(id, value)| format!("{{\"index\":{{\"_id\":\"{id}\"}}}}\n{{\"u\":{value}}}\n"))
        .collect();
    let path = format!("/{name}/_bulk?refresh=true");
    let written = ok("POST", &path, Some(&lines.concat())).await;
    assert_eq!(written["errors"], false, "{written}");
    name
}

/// The answer to `body`: the ids of the hits, in order, with what else they show, or the shard's error.
async fn search(index: &str, body: &Value) -> Value {
    let path = format!("/{index}/_search?_source=false");
    let (_, answer) = call("POST", &path, Some(&body.to_string())).await;
    match answer["hits"]["hits"].as_array() {
        Some(hits) => hits
            .iter()
            .map(|hit| json!([hit["_id"], hit["_score"], hit["sort"], hit["fields"]["u"]]))
            .collect(),
        None => answer["error"]["root_cause"][0]["reason"].clone(),
    }
}

#[tokio::test]
async fn queries_compare_exactly() {
    let name = index().await;
    let mut shown = Vec::new();
    let values = [
        json!(0),
        json!(42),
        json!(42.0),
        json!(42.5),
        json!("42.5"),
        json!(9_223_372_036_854_775_807_u64),
        json!(9_223_372_036_854_775_808_u64),
        json!("18446744073709551614"),
        json!(1e19),
        json!(-1),
        json!("18446744073709551616"),
        json!("abc"),
        json!(true),
    ];
    for value in &values {
        let queries = [
            json!({"term": {"u": value}}),
            json!({"range": {"u": {"gt": value}}}),
            json!({"range": {"u": {"gte": value}}}),
            json!({"range": {"u": {"lt": value}}}),
            json!({"range": {"u": {"lte": value}}}),
        ];
        for query in queries {
            let mut found = search(&name, &json!({"query": query})).await;
            if let Some(hits) = found.as_array_mut() {
                hits.sort_by_key(|hit| hit[0].to_string());
                found = hits.iter().map(|hit| hit[0].clone()).collect();
            }
            shown.push(json!({"query": query, "found": found}));
        }
    }

    assert_json_snapshot!(shown);
    delete_index_quietly(&name).await;
}

#[tokio::test]
async fn sorts_and_pages_compare_exactly() {
    let name = index().await;
    let by = |entry: Value| json!({"sort": [entry, {"_doc": "asc"}], "docvalue_fields": ["u"]});
    let mut bodies = vec![
        by(json!({"u": "asc"})),
        by(json!({"u": "desc"})),
        by(json!({"u": {"order": "asc", "numeric_type": "double"}})),
        by(json!({"u": {"order": "asc", "missing": -5}})),
        by(json!({"u": {"order": "asc", "missing": "x"}})),
        by(json!({"nope": {"order": "asc", "unmapped_type": "unsigned_long"}})),
        json!({"sort": [{"u": "asc"}], "fields": ["u"]}),
    ];
    for after in [
        json!(9_223_372_036_854_775_807_u64),
        json!("18446744073709551614"),
        json!(1.5),
        json!(-1),
        json!("x"),
    ] {
        bodies.push(json!({"sort": [{"u": "asc"}], "search_after": [after]}));
    }

    let mut shown = Vec::new();
    for body in &bodies {
        shown.push(json!({"body": body, "found": search(&name, body).await}));
    }

    assert_json_snapshot!(shown);
    delete_index_quietly(&name).await;
}

#[rstest]
#[case::terms("terms", json!({"terms": {"field": "u", "size": 20}}))]
#[case::terms_by_key("terms_by_key", json!({"terms": {"field": "u", "order": {"_key": "desc"}}}))]
#[case::composite("composite", json!({"composite": {"sources": [{"n": {"terms": {"field": "u"}}}]}}))]
#[case::composite_descending(
    "composite_descending", json!({"composite": {"sources": [{"n": {"terms": {"field": "u", "order": "desc"}}}]}})
)]
#[case::composite_after("composite_after", json!({"composite": {
    "sources": [{"n": {"terms": {"field": "u"}}}], "after": {"n": 18_446_744_073_709_551_614_u64},
}}))]
#[case::partition(
    "partition",
    json!({"terms": {"field": "u", "size": 20, "include": {"partition": 1, "num_partitions": 3}}})
)]
#[case::count("count", json!({"value_count": {"field": "u"}}))]
#[tokio::test]
async fn buckets_have_exact_keys(#[case] test: &str, #[case] aggregation: Value) {
    let name = index().await;
    let body = json!({"size": 0, "aggs": {"a": aggregation}});
    let path = format!("/{name}/_search");

    let answer = ok("POST", &path, Some(&body.to_string())).await;

    assert_json_snapshot!(
        format!("buckets_have_exact_keys@{test}"),
        answer["aggregations"]["a"]
    );
    delete_index_quietly(&name).await;
}

#[rstest]
#[case::negative("-1")]
#[case::too_large("\"18446744073709551616\"")]
#[case::exponent("\"1e20\"")]
#[case::words("\"abc\"")]
#[case::space("\" 5\"")]
#[case::flag("true")]
#[tokio::test]
async fn values_that_do_not_fit(#[case] value: &str) {
    let name = index().await;
    let path = format!("/{name}/_doc/bad");

    let (status, answer) = call("PUT", &path, Some(&format!("{{\"u\":{value}}}"))).await;

    let shown = value.trim_matches('"');
    assert_eq!(status, StatusCode::BAD_REQUEST, "{answer}");
    assert_eq!(
        answer["error"]["reason"],
        format!(
            "failed to parse field [u] of type [unsigned_long] in document with id 'bad'. Preview of field's value: \
             '{shown}'"
        )
    );
    delete_index_quietly(&name).await;
}
