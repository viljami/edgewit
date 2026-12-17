//! `cardinality` and its `precision_threshold`: exact up to the threshold (3000 by default), an estimate past it.
//! <https://docs.opensearch.org/3.10/aggregations/metric/cardinality/>
//!
//! OpenSearch and Edgewit estimate from sketches of the same size but correct their raw estimates differently
//! (ADR 0020), so an estimate is checked against its error bound here, not against a snapshot.

use std::fmt::Write as _;

use serde_json::{Value, json};

use crate::transcript::Transcript;

/// Distinct values loaded: fewer than the default threshold's exact limit (3072), more than threshold 100's (192).
const DISTINCT: u64 = 2_000;

/// The value of `cardinality` on `field` with `precision_threshold` set to `threshold` when given.
async fn cardinality(t: &mut Transcript, field: &str, threshold: Option<i64>) -> (u64, Value) {
    let mut agg = json!({"field": field});
    if let Some(threshold) = threshold {
        agg["precision_threshold"] = threshold.into();
    }
    let body = json!({"size": 0, "aggs": {"c": {"cardinality": agg}}});
    let response = t
        .send("POST", "/{index}/_search", Some(&body.to_string()))
        .await;
    let value = response["aggregations"]["c"]["value"].as_u64().unwrap_or(0);
    (value, response)
}

#[tokio::test]
async fn cardinality_is_exact_up_to_its_precision_threshold_and_estimated_past_it() {
    let mapping = json!({
        "settings": {"number_of_shards": 2, "number_of_replicas": 0},
        "mappings": {"dynamic": "strict", "properties": {"k": {"type": "keyword"}, "n": {"type": "long"}}},
    });
    let mut t = Transcript::create("cardinality-threshold", &mapping).await;
    let mut bulk = String::new();
    for n in 0..DISTINCT {
        // Every value twice, so the count is of distinct values, not documents.
        for _ in 0..2 {
            writeln!(
                bulk,
                "{{\"index\":{{}}}}\n{{\"k\":\"value-{n}\",\"n\":{}}}",
                n * 7
            )
            .unwrap();
        }
    }
    t.setup("POST", "/{index}/_bulk?refresh=true", &bulk).await;
    for field in ["k", "n"] {
        // The default threshold (3000) and an explicit one above the count: exact.
        for threshold in [None, Some(2_000)] {
            let (value, response) = cardinality(&mut t, field, threshold).await;
            assert_eq!(value, DISTINCT, "{field} {threshold:?}: {response}");
        }
        // Threshold 100: a sketch of 2^10 registers, a standard error of 1.04 / 32 (3.25%). Allow four of them.
        let (value, response) = cardinality(&mut t, field, Some(100)).await;
        let error = value.abs_diff(DISTINCT) * 100 / DISTINCT;
        assert!(error <= 13, "{field} estimate off by {error}%: {response}");
    }
    // A negative threshold is refused.
    let body = json!({"size": 0, "aggs": {"c": {"cardinality": {"field": "k", "precision_threshold": -1}}}});
    t.send("POST", "/{index}/_search", Some(&body.to_string()))
        .await;
    let steps = t.finish().await;
    assert_eq!(
        steps.as_array().unwrap().last().unwrap()["status"],
        400,
        "{steps}"
    );
}
