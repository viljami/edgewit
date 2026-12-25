//! `missing_bucket` and `missing_order` in the sources of a `composite`: documents without a value.
//! <https://docs.opensearch.org/3.10/aggregations/bucket/composite/>

use std::fmt::Write;

use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, put_index, unique_name},
};

const DOCUMENTS: [&str; 6] = [
    r#"{"k":"a","n":1,"d":"2024-01-01","b":true,"f":1.5}"#,
    r#"{"k":"b"}"#,
    r#"{"n":2,"d":"2024-01-02"}"#,
    r#"{"k":["a","b"],"n":2,"b":false}"#,
    "{}",
    r#"{"n":-3,"f":-1}"#,
];

/// Bodies of `composite`, each with a sum inside its buckets.
const REQUESTS: &[&str] = &[
    // One source, and the place of its missing values.
    r#"{"sources":[{"k":{"terms":{"field":"k","missing_bucket":true}}}]}"#,
    r#"{"sources":[{"k":{"terms":{"field":"k","missing_bucket":false}}}]}"#,
    r#"{"sources":[{"k":{"terms":{"field":"k","missing_bucket":"true"}}}]}"#,
    r#"{"sources":[{"k":{"terms":{"field":"k","missing_bucket":true,"order":"desc"}}}]}"#,
    r#"{"sources":[{"k":{"terms":{"field":"k","missing_bucket":true,"missing_order":"last"}}}]}"#,
    r#"{"sources":[{"k":{"terms":{"field":"k","missing_bucket":true,"missing_order":"first","order":"desc"}}}]}"#,
    r#"{"sources":[{"k":{"terms":{"field":"k","missing_bucket":true,"missing_order":"default"}}}]}"#,
    r#"{"sources":[{"k":{"terms":{"field":"k","missing_bucket":true,"missing_order":"LAST","order":"desc"}}}]}"#,
    // Every type.
    r#"{"sources":[{"n":{"terms":{"field":"n","missing_bucket":true}}}]}"#,
    r#"{"sources":[{"f":{"terms":{"field":"f","missing_bucket":true,"missing_order":"last"}}}]}"#,
    r#"{"sources":[{"b":{"terms":{"field":"b","missing_bucket":true}}}]}"#,
    r#"{"sources":[{"d":{"terms":{"field":"d","missing_bucket":true}}}]}"#,
    r#"{"sources":[{"n":{"histogram":{"field":"n","interval":2,"missing_bucket":true}}}]}"#,
    r#"{"sources":[{"d":{"date_histogram":{"field":"d","fixed_interval":"1d","missing_bucket":true}}}]}"#,
    r#"{"sources":[{"d":{"date_histogram":{"field":"d","calendar_interval":"month","format":"yyyy-MM","missing_bucket":true}}}]}"#,
    // Fields the index does not have.
    r#"{"sources":[{"z":{"terms":{"field":"nope","missing_bucket":true}}}]}"#,
    r#"{"sources":[{"z":{"terms":{"field":"nope"}}}]}"#,
    r#"{"sources":[{"z":{"histogram":{"field":"nope","interval":2,"missing_bucket":true}}}]}"#,
    r#"{"sources":[{"z":{"date_histogram":{"field":"nope","fixed_interval":"1d","missing_bucket":true}}}]}"#,
    // Several sources, and pages.
    r#"{"sources":[{"k":{"terms":{"field":"k","missing_bucket":true}}},{"n":{"histogram":{"field":"n","interval":2,"missing_bucket":true}}}]}"#,
    r#"{"sources":[{"k":{"terms":{"field":"k","missing_bucket":true}}},{"n":{"terms":{"field":"n"}}}]}"#,
    r#"{"sources":[{"k":{"terms":{"field":"k"}}},{"n":{"terms":{"field":"n","missing_bucket":true,"missing_order":"last"}}}]}"#,
    r#"{"sources":[{"z":{"terms":{"field":"nope","missing_bucket":true}}},{"k":{"terms":{"field":"k","missing_bucket":true}}}]}"#,
    r#"{"size":2,"sources":[{"k":{"terms":{"field":"k","missing_bucket":true}}},{"n":{"terms":{"field":"n","missing_bucket":true}}}]}"#,
    r#"{"size":2,"after":{"k":null,"n":null},"sources":[{"k":{"terms":{"field":"k","missing_bucket":true}}},{"n":{"terms":{"field":"n","missing_bucket":true}}}]}"#,
    r#"{"size":3,"after":{"k":null,"n":-3},"sources":[{"k":{"terms":{"field":"k","missing_bucket":true}}},{"n":{"terms":{"field":"n","missing_bucket":true}}}]}"#,
    r#"{"after":{"k":"a"},"sources":[{"k":{"terms":{"field":"k","missing_bucket":true,"missing_order":"last"}}}]}"#,
    r#"{"after":{"k":null},"sources":[{"k":{"terms":{"field":"k","missing_bucket":true,"missing_order":"last"}}}]}"#,
    r#"{"after":{"k":null},"sources":[{"k":{"terms":{"field":"k","missing_bucket":true,"order":"desc"}}}]}"#,
    // What is refused.
    r#"{"after":{"k":null},"sources":[{"k":{"terms":{"field":"k"}}}]}"#,
    r#"{"sources":[{"k":{"terms":{"field":"k","missing_order":"first"}}}]}"#,
    r#"{"sources":[{"k":{"terms":{"field":"k","missing_bucket":false,"missing_order":"last"}}}]}"#,
    r#"{"sources":[{"k":{"terms":{"field":"k","missing_bucket":true,"missing_order":"bad"}}}]}"#,
    r#"{"sources":[{"k":{"terms":{"field":"k","missing_bucket":true,"missing_order":1}}}]}"#,
    r#"{"sources":[{"k":{"terms":{"field":"k","missing_bucket":"yes"}}}]}"#,
    r#"{"sources":[{"k":{"terms":{"field":"k","missing_bucket":1}}}]}"#,
    r#"{"after":{},"sources":[{"k":{"terms":{"field":"k"}}}]}"#,
    r#"{"after":{"x":"a"},"sources":[{"k":{"terms":{"field":"k"}}}]}"#,
    r#"{"after":{"k":"a","x":1},"sources":[{"k":{"terms":{"field":"k"}}}]}"#,
    r#"{"after":{"x":"a"},"sources":[{"k":{"terms":{"field":"k","missing_order":"last"}}}]}"#,
    // `order` in any case.
    r#"{"sources":[{"k":{"terms":{"field":"k","order":"DESC"}}}]}"#,
    r#"{"sources":[{"k":{"terms":{"field":"k","order":"Asc"}}}]}"#,
    r#"{"sources":[{"k":{"terms":{"field":"k","order":"up"}}}]}"#,
    r#"{"sources":[{"k":{"terms":{"field":"k","order":1}}}]}"#,
    r#"{"sources":[{"k":{"terms":{"field":"k","order":null}}}]}"#,
    r#"{"sources":[{"k":{"histogram":{"field":"n","interval":2,"order":"up"}}}]}"#,
];

/// The buckets of an answer in one line, or its error.
pub fn shown(status: StatusCode, answer: &Value) -> String {
    if status != StatusCode::OK {
        let error = &answer["error"];
        let cause = &error["root_cause"][0];
        let mut line = format!(
            "{status} {}: {} < {}",
            cause["type"], cause["reason"], error["type"]
        );
        // The error of a shard repeats itself below; that of the body has its cause two levels down.
        let why = &error["caused_by"]["caused_by"];
        if error["type"] == "x_content_parse_exception" && why.is_object() {
            write!(line, " < {}: {}", why["type"], why["reason"]).unwrap();
        }
        return line;
    }
    let found = &answer["aggregations"]["c"];
    let buckets = found["buckets"].as_array().into_iter().flatten();
    let buckets: Vec<String> = buckets
        .map(|bucket| {
            let (key, sum) = (&bucket["key"], &bucket["s"]["value"]);
            format!("{key} {} {sum}", bucket["doc_count"])
        })
        .collect();
    format!("{} | after {}", buckets.join(", "), found["after_key"])
}

#[tokio::test]
async fn documents_without_a_value_have_a_bucket() {
    let index = unique_name("composite-missing");
    let body = json!({"mappings": {"properties": {
        "k": {"type": "keyword"}, "n": {"type": "integer"}, "d": {"type": "date"}, "b": {"type": "boolean"},
        "f": {"type": "double"},
    }}});
    assert_eq!(
        put_index(&index, Some(&body)).await.status(),
        StatusCode::OK
    );
    let bulk: String = DOCUMENTS
        .iter()
        .flat_map(|source| ["{\"index\":{}}\n", source, "\n"])
        .collect();
    let answer = ok("POST", &format!("/{index}/_bulk?refresh=true"), Some(&bulk)).await;
    assert_eq!(answer["errors"], false, "{answer}");

    let mut lines = Vec::new();
    for request in REQUESTS {
        let body = format!(
            r#"{{"size":0,"aggs":{{"c":{{"composite":{request},"aggs":{{"s":{{"sum":{{"field":"f"}}}}}}}}}}}}"#
        );
        let (status, answer) = call("POST", &format!("/{index}/_search"), Some(&body)).await;
        lines.push(format!("{request}\n  {}", shown(status, &answer)));
    }
    delete_index_quietly(&index).await;

    insta::assert_snapshot!(lines.join("\n"));
}

/// The best document of each bucket, that of the documents without a value included.
#[tokio::test]
async fn top_hits_of_documents_without_a_value() {
    let index = unique_name("composite-top");
    assert_eq!(put_index(&index, None).await.status(), StatusCode::OK);
    for (id, source) in [
        ("1", r#"{"n":1}"#),
        ("2", r#"{"n":2,"m":5}"#),
        ("3", "{}"),
        ("4", r#"{"m":5}"#),
    ] {
        let path = format!("/{index}/_doc/{id}?refresh=true");
        let (status, answer) = call("PUT", &path, Some(source)).await;
        assert_eq!(status, StatusCode::CREATED, "{answer}");
    }
    let body = json!({"size": 0, "aggs": {"c": {
        "composite": {"sources": [
            {"n": {"terms": {"field": "n", "missing_bucket": true}}},
            {"m": {"histogram": {"field": "m", "interval": 5, "missing_bucket": true}}},
        ]},
        "aggs": {"t": {"top_hits": {"_source": false}}},
    }}})
    .to_string();

    let answer = ok("POST", &format!("/{index}/_search"), Some(&body)).await;
    delete_index_quietly(&index).await;

    let buckets = answer["aggregations"]["c"]["buckets"].as_array().unwrap();
    let ids: Vec<Value> = buckets
        .iter()
        .map(|bucket| json!([bucket["key"], bucket["t"]["hits"]["hits"][0]["_id"]]))
        .collect();
    assert_eq!(
        json!(ids),
        json!([
            [{"n": null, "m": null}, "3"],
            [{"n": null, "m": 5.0}, "4"],
            [{"n": 1, "m": null}, "1"],
            [{"n": 2, "m": 5.0}, "2"],
        ])
    );
}

/// `_index` is no stored value, but every document has it.
#[tokio::test]
async fn an_index_name_is_never_missing() {
    let index = unique_name("composite-index");
    assert_eq!(put_index(&index, None).await.status(), StatusCode::OK);
    let path = format!("/{index}/_doc/1?refresh=true");
    let (status, _) = call("PUT", &path, Some("{}")).await;
    assert_eq!(status, StatusCode::CREATED);
    let source = json!({"i": {"terms": {"field": "_index", "missing_bucket": true}}});
    let body = json!({"size": 0, "aggs": {"c": {"composite": {"sources": [source]}}}}).to_string();

    let answer = ok("POST", &format!("/{index}/_search"), Some(&body)).await;
    delete_index_quietly(&index).await;

    assert_eq!(
        answer["aggregations"]["c"]["buckets"],
        json!([{"key": {"i": index}, "doc_count": 1}])
    );
}
