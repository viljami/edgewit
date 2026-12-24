//! `missing_bucket` and `missing_order` in the sources of a `composite`: documents without a value.
//! <https://docs.opensearch.org/3.10/aggregations/bucket/composite/>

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
];

/// The buckets of an answer in one line, or its error.
fn shown(status: StatusCode, answer: &Value) -> String {
    if status != StatusCode::OK {
        let error = &answer["error"];
        let cause = &error["root_cause"][0];
        return format!("{status} {}: {}", cause["type"], cause["reason"]);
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
