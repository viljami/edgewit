//! Aggregations over numbers that a `double` does not hold exactly, as OpenSearch 3.10.1 answers them (ADR 0368).
//! <https://docs.opensearch.org/3.10/mappings/supported-field-types/unsigned-long/>

use insta::assert_json_snapshot;
use serde_json::{Value, json};

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, unique_name},
};

/// Twenty documents: `long` from 2^53 + 1 on, `unsigned` small and close to its end in turn.
async fn numbers() -> String {
    let index = unique_name("very-large");
    let body = json!({
        "settings": {"number_of_shards": 1, "number_of_replicas": 0},
        "mappings": {"properties": {"long": {"type": "long"}, "unsigned": {"type": "unsigned_long"}}},
    });
    ok("PUT", &format!("/{index}"), Some(&body.to_string())).await;
    let line = |at: u64| {
        let unsigned = if at.is_multiple_of(2) {
            at
        } else {
            u64::MAX - 100 + at
        };
        let document = json!({"long": 9_007_199_254_740_993 + at, "unsigned": unsigned});
        format!("{{\"index\":{{}}}}\n{document}\n")
    };
    let lines = (0..20).map(line).collect::<Vec<_>>().concat();
    let path = format!("/{index}/_bulk?refresh=true");
    assert_eq!(ok("POST", &path, Some(&lines)).await["errors"], false);
    index
}

/// The answers to each of `aggregations`, beside it.
async fn answers(aggregations: Vec<Value>) -> Vec<Value> {
    let index = numbers().await;
    let mut found = Vec::new();
    for asked in aggregations {
        let body = json!({"size": 0, "aggs": {"a": asked}}).to_string();
        let (_, mut answer) = call("POST", &format!("/{index}/_search"), Some(&body)).await;
        let answer = match answer.get("error") {
            Some(error) => error["caused_by"].clone(),
            None => answer["aggregations"]["a"].take(),
        };
        found.push(json!({"asked": asked, "answer": answer}));
    }
    delete_index_quietly(&index).await;
    found
}

#[tokio::test]
async fn a_histogram_goes_on_from_the_last_key() {
    let histogram = |histogram: Value| {
        let mut histogram = histogram;
        histogram["field"] = json!("long");
        json!({"histogram": histogram})
    };
    let bounds = json!({"min": 9_007_199_254_740_990_u64, "max": 9_007_199_254_741_040_u64});
    let asked = vec![
        histogram(json!({"interval": 1})),
        histogram(json!({"interval": 1, "min_doc_count": 1})),
        histogram(json!({"interval": 3})),
        histogram(json!({"interval": 5, "extended_bounds": bounds})),
        histogram(json!({"interval": 5, "format": "0.0"})),
    ];
    assert_json_snapshot!("histograms", answers(asked).await);
}

#[tokio::test]
async fn an_unsigned_long_has_texts() {
    let of = |kind: &str, options: Value| {
        let mut options = options;
        options["field"] = json!("unsigned");
        json!({kind: options})
    };
    let pattern = json!({"format": "#,##0.0"});
    let mut asked = Vec::new();
    for kind in ["min", "max", "avg", "sum", "stats"] {
        asked.push(of(kind, json!({})));
        asked.push(of(kind, pattern.clone()));
    }
    asked.extend([
        of("extended_stats", json!({})),
        of("histogram", json!({"interval": 1e19})),
        of("histogram", json!({"interval": 1e19, "format": "0"})),
        of("terms", json!({"size": 2})),
        of(
            "terms",
            json!({"size": 2, "format": "0.0", "order": {"_key": "desc"}}),
        ),
        of("range", json!({"ranges": [{"to": 5}, {"from": 1e19}]})),
        of(
            "range",
            json!({"ranges": [{"to": 5}, {"from": 1e19}], "format": "0.0"}),
        ),
        json!({"filter": {"term": {"long": 1}}, "aggs": {
            "none": of("max", json!({})), "nothing": of("stats", json!({})),
        }}),
        json!({"sum": {"field": "long", "format": "#,##0.###"}}),
        json!({"terms": {"field": "long", "size": 2, "format": "0.0"}}),
    ]);
    assert_json_snapshot!("texts", answers(asked).await);
}
